//! Whether Apple and Google still accept our push credentials.
//!
//! Expo takes a push and reports a refused credential only in its receipt, so
//! every send looks fine while no phone of that platform gets anything. The
//! receipts are read from `expo_push_tickets` after each receipt check.

use crate::operations::{self, EventCommand, Severity};
use anyhow::Result;
use chrono::{DateTime, Utc};
use serde_json::json;
use sqlx::PgPool;

const FINGERPRINT: &str = "push_credentials";

/// A platform is broken from its first refused push until a later push to
/// the same platform arrives: Apple and Google have separate credentials, so
/// a good push to one proves nothing about the other. Only when the phone is
/// gone, and its platform with it, does any good push count.
const BROKEN_SQL: &str = "
    WITH receipts AS MATERIALIZED (
        SELECT coalesce(p.platform, 'unknown') AS platform, t.status, t.error_detail,
               t.created_at, t.checked_at
        FROM expo_push_tickets t
        LEFT JOIN push_tokens p ON p.token = t.expo_token
        WHERE t.status IN ('ok', 'error')
    ), good AS MATERIALIZED (
        SELECT platform, max(created_at) AS last FROM receipts WHERE status = 'ok' GROUP BY 1
    )
    SELECT r.platform, r.error_detail, count(*), max(r.checked_at)
    FROM receipts r
    WHERE r.error_detail IN ('InvalidCredentials', 'MismatchSenderId')
      AND NOT EXISTS (SELECT 1 FROM good
                      WHERE (good.platform = r.platform OR r.platform = 'unknown')
                        AND good.last > r.created_at)
    GROUP BY 1, 2 ORDER BY 1, 2";

/// Whether every platform the incident names has a good receipt. Receipts are
/// deleted after 30 days (`privacy_retention`), so no refusal left does not
/// mean that pushes arrive; and a receipt that is still there is newer than a
/// refusal that is gone.
const ARRIVES_SQL: &str = "
    SELECT NOT EXISTS (
        SELECT 1 FROM operational_events e,
               jsonb_to_recordset(e.details -> 'refused') AS refused(platform text)
        WHERE e.fingerprint = $1
          AND NOT EXISTS (
              SELECT 1 FROM expo_push_tickets t
              LEFT JOIN push_tokens p ON p.token = t.expo_token
              WHERE t.status = 'ok'
                AND (refused.platform IN ('unknown', p.platform))))";

pub async fn check(pool: &PgPool) -> Result<()> {
    let broken: Vec<(String, String, i64, Option<DateTime<Utc>>)> =
        sqlx::query_as(BROKEN_SQL).fetch_all(pool).await?;
    let Some(newest) = broken.iter().filter_map(|row| row.3).max() else {
        let arrives: bool = sqlx::query_scalar(ARRIVES_SQL)
            .bind(FINGERPRINT)
            .fetch_one(pool)
            .await?;
        if arrives {
            operations::resolve_event(pool, FINGERPRINT, None, Some("pushes arrive again")).await?;
        }
        return Ok(());
    };
    // The same refusals are read every time; only a new one is an occurrence,
    // or an incident a person closed would open again by itself.
    let known: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT last_occurred_at FROM operational_events WHERE fingerprint = $1",
    )
    .bind(FINGERPRINT)
    .fetch_optional(pool)
    .await?;
    if known.is_some_and(|known| newest <= known) {
        return Ok(());
    }
    let list: Vec<String> = broken
        .iter()
        .map(|(platform, error, count, _)| format!("{platform} {error} {count}건"))
        .collect();
    operations::record_event(
        pool,
        &EventCommand {
            fingerprint: FINGERPRINT,
            severity: Severity::Error,
            component: "notifications",
            event_type: "push_credentials_refused",
            subject_type: None,
            subject_id: None,
            message: &format!(
                "푸시 인증 정보가 거절되어 알림이 도착하지 않습니다({}). Expo 프로젝트의 APNs 키와 FCM 서비스 계정을 확인하세요.",
                list.join(", ")
            ),
            details: json!({ "refused": broken.iter().map(|(platform, error, count, _)| json!({
                "platform": platform, "error": error, "count": count,
            })).collect::<Vec<_>>() }),
        },
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[tokio::test]
    async fn a_refused_credential_is_open_until_that_platform_receives_again() {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .expect("isolated test database is required");
        let clear = || async {
            for sql in [
                "DELETE FROM expo_push_tickets",
                "DELETE FROM operational_events WHERE fingerprint = 'push_credentials'",
            ] {
                sqlx::query(sql).execute(&pool).await.unwrap();
            }
        };
        clear().await;
        let user = Uuid::new_v4();
        sqlx::query("INSERT INTO users (id, email) VALUES ($1, $2)")
            .bind(user)
            .bind(format!("{user}@example.test"))
            .execute(&pool)
            .await
            .unwrap();
        for platform in ["ios", "android"] {
            sqlx::query("INSERT INTO push_tokens (user_id, token, platform) VALUES ($1, $2, $3)")
                .bind(user)
                .bind(format!("{platform}-{user}"))
                .bind(platform)
                .execute(&pool)
                .await
                .unwrap();
        }
        // `minutes`: how long from now the push was sent and its receipt read.
        let receipt = |platform: &'static str, error: Option<&'static str>, minutes: i32| {
            let pool = pool.clone();
            async move {
                sqlx::query("INSERT INTO expo_push_tickets (ticket_id, user_id, expo_token, status, error_detail, created_at, checked_at)
                     VALUES ($1, $2, $3, CASE WHEN $4::text IS NULL THEN 'ok' ELSE 'error' END, $4,
                             now() + make_interval(mins => $5), now() + make_interval(mins => $5))")
                    .bind(Uuid::new_v4().to_string()).bind(user).bind(format!("{platform}-{user}"))
                    .bind(error).bind(minutes).execute(&pool).await.unwrap();
                check(&pool).await.unwrap();
                sqlx::query_as::<_, (String, i32)>("SELECT status, occurrence_count FROM operational_events WHERE fingerprint = 'push_credentials'")
                    .fetch_optional(&pool).await.unwrap()
            }
        };
        let open = |count| Some(("open".to_string(), count));

        assert_eq!(receipt("ios", None, -9).await, None);
        assert_eq!(receipt("ios", Some("MessageTooBig"), -8).await, None);
        assert_eq!(receipt("ios", Some("InvalidCredentials"), 1).await, open(1));
        // Read again without a new refusal: not another occurrence.
        sqlx::query("UPDATE operational_events SET last_occurred_at = now() + interval '1 minute' WHERE fingerprint = 'push_credentials'")
            .execute(&pool).await.unwrap();
        check(&pool).await.unwrap();
        // The other platform works; Apple's credential is still refused.
        assert_eq!(receipt("android", None, 2).await, open(1));
        assert_eq!(receipt("ios", Some("InvalidCredentials"), 3).await, open(2));
        // Nothing was sent for 30 days: the refusals are deleted, not repaired.
        sqlx::query("DELETE FROM expo_push_tickets")
            .execute(&pool)
            .await
            .unwrap();
        check(&pool).await.unwrap();
        assert_eq!(receipt("android", None, 3).await, open(2));
        assert_eq!(
            receipt("ios", None, 4).await,
            Some(("resolved".to_string(), 2))
        );

        // 60,000 receipts, 20,000 of them refused: this took 54 seconds when
        // each refusal looked for its own good receipt.
        sqlx::query("INSERT INTO expo_push_tickets (ticket_id, user_id, expo_token, status, error_detail, created_at, checked_at)
             SELECT 'many-' || n, $1, 'ios-' || $1::text, CASE WHEN n % 3 = 0 THEN 'error' ELSE 'ok' END,
                    CASE WHEN n % 3 = 0 THEN 'InvalidCredentials' END,
                    now() - interval '1 day' - make_interval(secs => n), now()
             FROM generate_series(1, 60000) n")
            .bind(user).execute(&pool).await.unwrap();
        let started = std::time::Instant::now();
        check(&pool).await.unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(5));

        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        clear().await;
        pool.close().await;
    }
}
