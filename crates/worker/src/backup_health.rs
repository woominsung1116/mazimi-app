//! How old the last good backup is. `scripts/backup.sh` runs on the host and
//! reports each backup here (`ops-notify backup`); the worker watches the age,
//! so a timer that never fires is noticed as well as one that fails.

use crate::operations::{self, EventCommand, Severity};
use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use sqlx::PgPool;

const HOST: &str = "host:backup";
const OFFSITE: &str = "host:offsite_backup";
/// A daily backup plus the hours a slow or repeated run may take.
const STALE_AFTER_HOURS: i64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offsite {
    Copied,
    Failed,
    Off,
}

impl Offsite {
    fn status(self) -> &'static str {
        match self {
            Self::Copied => "success",
            Self::Failed => "failed",
            Self::Off => "disabled",
        }
    }
}

/// A backup was just written on the host; `offsite` is what became of its copy.
pub async fn record(pool: &PgPool, offsite: Offsite) -> Result<()> {
    for (name, status) in [(HOST, "success"), (OFFSITE, offsite.status())] {
        sqlx::query(
            "INSERT INTO worker_daily_jobs (job_name, status, last_attempt_at, last_success_at)
             VALUES ($1, $2, now(), CASE WHEN $2 = 'success' THEN now() END)
             ON CONFLICT (job_name) DO UPDATE SET status = excluded.status, last_attempt_at = now(),
                 last_success_at = coalesce(excluded.last_success_at, worker_daily_jobs.last_success_at)",
        )
        .bind(name)
        .bind(status)
        .execute(pool)
        .await?;
    }
    check(pool, Utc::now()).await
}

type Report = (String, Option<DateTime<Utc>>);

async fn report(pool: &PgPool, name: &str) -> Result<Option<Report>> {
    Ok(
        sqlx::query_as("SELECT status, last_success_at FROM worker_daily_jobs WHERE job_name = $1")
            .bind(name)
            .fetch_optional(pool)
            .await?,
    )
}

/// Opens `backup_stale:<name>` while the last good backup, or the last good
/// copy off the host, is too old. A host that never reported opens nothing;
/// the daily summary says so.
pub async fn check(pool: &PgPool, now: DateTime<Utc>) -> Result<()> {
    for (name, what) in [(HOST, "DB 백업"), (OFFSITE, "서버 밖 백업")] {
        let Some((status, last)) = report(pool, name).await? else {
            continue;
        };
        let off = status == "disabled";
        crate::daily::report_disabled(pool, name, off, last).await?;
        let fingerprint = format!("backup_stale:{name}");
        if off || last.is_some_and(|last| now - last <= Duration::hours(STALE_AFTER_HOURS)) {
            operations::resolve_event(pool, &fingerprint, None, Some("a recent backup exists"))
                .await?;
            continue;
        }
        let message = match last {
            Some(last) => format!(
                "{what}이 {STALE_AFTER_HOURS}시간 넘게 성공하지 못했습니다(마지막 성공: {}).",
                crate::digest::kst(last)
            ),
            None => format!("{what}이 아직 한 번도 성공하지 못했습니다."),
        };
        operations::record_event(
            pool,
            &EventCommand {
                fingerprint: &fingerprint,
                severity: Severity::Error,
                component: "backup",
                event_type: "backup_stale",
                subject_type: None,
                subject_id: None,
                message: &message,
                details: json!({ "last_success_at": last, "last_status": status }),
            },
        )
        .await?;
    }
    Ok(())
}

/// The two lines of the daily summary.
pub async fn digest_text(pool: &PgPool) -> Result<String> {
    let mut text = String::new();
    for (name, what) in [(HOST, "DB 백업"), (OFFSITE, "서버 밖 백업")] {
        let state = match report(pool, name).await? {
            None => "보고 없음(서버의 백업 타이머를 확인하세요)".to_string(),
            Some((status, None)) if status == "disabled" => "꺼짐(설정 없음)".to_string(),
            Some((status, last)) => format!(
                "마지막 성공 {}{}",
                last.map_or("없음".to_string(), crate::digest::kst),
                match status.as_str() {
                    "disabled" => " · 지금은 꺼짐",
                    "failed" => " · 마지막 시도 실패",
                    _ => "",
                }
            ),
        };
        text.push_str(&format!("- {what}: {state}\n"));
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn open(pool: &PgPool, fingerprint: &str) -> bool {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM operational_events WHERE fingerprint = $1 AND status = 'open')",
        )
        .bind(fingerprint)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn an_old_or_missing_copy_is_reported_until_a_good_one() {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .expect("isolated test database is required");
        let clear = || async {
            sqlx::query("DELETE FROM worker_daily_jobs WHERE job_name LIKE 'host:%'")
                .execute(&pool)
                .await
                .unwrap();
            sqlx::query("DELETE FROM operational_events WHERE fingerprint LIKE '%:host:%'")
                .execute(&pool)
                .await
                .unwrap();
        };
        clear().await;
        let (host, offsite, lost) = (
            "backup_stale:host:backup",
            "backup_stale:host:offsite_backup",
            "job_disabled:host:offsite_backup",
        );

        // Never reported: no incident, but the summary says it.
        check(&pool, Utc::now()).await.unwrap();
        assert!(!open(&pool, host).await);
        assert_eq!(
            digest_text(&pool)
                .await
                .unwrap()
                .matches("보고 없음")
                .count(),
            2
        );

        // Off from the start is a choice.
        record(&pool, Offsite::Off).await.unwrap();
        assert!(!open(&pool, offsite).await && !open(&pool, lost).await);
        assert!(digest_text(&pool)
            .await
            .unwrap()
            .contains("서버 밖 백업: 꺼짐"));

        // On, and it never worked.
        record(&pool, Offsite::Failed).await.unwrap();
        assert!(open(&pool, offsite).await && !open(&pool, host).await);
        assert!(digest_text(&pool)
            .await
            .unwrap()
            .contains("마지막 성공 없음 · 마지막 시도 실패"));

        record(&pool, Offsite::Copied).await.unwrap();
        assert!(!open(&pool, offsite).await);
        // One failure after a good copy waits for the next daily run.
        record(&pool, Offsite::Failed).await.unwrap();
        assert!(!open(&pool, offsite).await);
        // The timer stops altogether: both grow old.
        check(&pool, Utc::now() + Duration::hours(31))
            .await
            .unwrap();
        assert!(open(&pool, offsite).await && open(&pool, host).await);

        // The setting is lost after copies were made.
        record(&pool, Offsite::Off).await.unwrap();
        assert!(!open(&pool, offsite).await && !open(&pool, host).await);
        assert!(open(&pool, lost).await);
        // On again closes it; that is not a person's answer, so the next loss
        // is told as well.
        record(&pool, Offsite::Copied).await.unwrap();
        assert!(!open(&pool, lost).await);
        record(&pool, Offsite::Off).await.unwrap();
        assert!(open(&pool, lost).await);
        clear().await;
        pool.close().await;
    }
}
