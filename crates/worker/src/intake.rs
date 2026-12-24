//! Keeps `program_intakes` (migration 20261224000001) current: the stored
//! form of [`mazimi_core::intake`], read by the view `current_programs`.
//!
//! Runs at start and every five minutes, and reads only rows that are new,
//! were written since they were last read, were read by other rules, or
//! whose stored timeline ends soon. What changes with the clock needs no
//! run: the view picks the entry of `now()`.

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use mazimi_core::{
    intake::{Evidence, RAW_KEYS, RULES_VERSION},
    models::Program,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

const BATCH: i64 = 500;
/// Days a stored timeline looks ahead, and how many may be left before it is
/// computed again.
const HORIZON_DAYS: u64 = 60;
const RENEW_DAYS: i64 = 30;
/// Longest text field read, in characters: a stated period is near the top.
const FIELD_CHARS: usize = 4000;

/// The rows to read, by id, as [`Program`]s with the fields
/// [`Evidence::of`] uses.
fn stale_sql() -> String {
    let raw: Vec<String> = RAW_KEYS
        .iter()
        .map(|key| format!("'{key}', left(p.raw_payload->>'{key}', {FIELD_CHARS})"))
        .collect();
    format!(
        "SELECT p.id, jsonb_strip_nulls(jsonb_build_object(
             'id', p.id, 'program_type', p.program_type, 'source_type', p.source_type,
             'source_id', p.source_id, 'title', p.title, 'provider_name', p.provider_name,
             'summary', left(p.summary, {FIELD_CHARS}),
             'application_method', left(p.application_method, {FIELD_CHARS}),
             'program_status', p.program_status, 'is_active', p.is_active,
             'application_start_at', p.application_start_at,
             'application_end_at', p.application_end_at,
             'deadline_at', p.deadline_at, 'benefit_valid_until', p.benefit_valid_until,
             'created_at', p.created_at, 'updated_at', p.updated_at,
             'raw_payload', jsonb_build_object({raw}, 'detail', jsonb_build_object(
                 '신청방법', left(p.raw_payload->'detail'->>'신청방법', {FIELD_CHARS})))))
         FROM programs p LEFT JOIN program_intakes i ON i.program_id = p.id
         WHERE p.is_active AND p.program_type <> 'corporate_benefit'
           AND p.program_status NOT IN ('closed', 'review_required')
           AND ($2::uuid IS NULL OR p.id > $2)
           AND (i.program_id IS NULL OR i.rules_version <> $1 OR p.updated_at >= i.computed_at
                OR i.computed_until < $3
                OR (i.src_status, i.src_start_at, i.src_end_at, i.src_deadline_at, i.src_valid_until)
                   IS DISTINCT FROM (p.program_status::text, p.application_start_at,
                       p.application_end_at, p.deadline_at, p.benefit_valid_until))
         ORDER BY p.id LIMIT {BATCH}",
        raw = raw.join(", ")
    )
}

/// Reads every stale row once. Returns how many were written.
pub async fn refresh(pool: &PgPool, now: DateTime<Utc>) -> Result<usize> {
    let sql = stale_sql();
    let mut after: Option<Uuid> = None;
    let mut written = 0;
    loop {
        // The database's clock, taken before the read: a row written while
        // the batch is computed is read again next time.
        let read_at: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(pool)
            .await?;
        let rows: Vec<(Uuid, Value)> = sqlx::query_as(&sql)
            .bind(RULES_VERSION)
            .bind(after)
            .bind(now + Duration::days(RENEW_DAYS))
            .fetch_all(pool)
            .await
            .context("intake inputs query failed")?;
        let Some((last, _)) = rows.last() else {
            return Ok(written);
        };
        after = Some(*last);
        let timelines = rows
            .into_iter()
            .map(|(_, row)| {
                let program: Program =
                    serde_json::from_value(row).context("intake row is not a programme")?;
                Ok(stored(&program, now))
            })
            .collect::<Result<Vec<Value>>>()?;
        written += timelines.len();
        write(pool, timelines, now, read_at).await?;
    }
}

/// One `program_intakes` row.
fn stored(p: &Program, now: DateTime<Utc>) -> Value {
    let entries = Evidence::of(p).timeline(now, HORIZON_DAYS).0;
    let list = |value: &dyn Fn(&mazimi_core::intake::Intake) -> Value| -> Value {
        entries.iter().map(|(_, intake)| value(intake)).collect()
    };
    json!({
        "program_id": p.id,
        "from_at": entries.iter().map(|(from, _)| *from).collect::<Vec<_>>(),
        "phases": list(&|i| json!(i.phase.as_str())),
        "opens_at": list(&|i| json!(i.opens_at)),
        "closes_at": list(&|i| json!(i.closes_at)),
        "bases": list(&|i| json!(i.basis.map(|basis| basis.as_str()))),
        "rolling": list(&|i| json!(i.rolling)),
        "src_status": p.program_status,
        "src_start_at": p.application_start_at,
        "src_end_at": p.application_end_at,
        "src_deadline_at": p.deadline_at,
        "src_valid_until": p.benefit_valid_until,
    })
}

async fn write(
    pool: &PgPool,
    rows: Vec<Value>,
    now: DateTime<Utc>,
    read_at: DateTime<Utc>,
) -> Result<()> {
    // A programme deleted since the read is skipped by the join, not an error.
    sqlx::query(
        "INSERT INTO program_intakes
           (program_id, from_at, phases, opens_at, closes_at, bases, rolling, src_status,
            src_start_at, src_end_at, src_deadline_at, src_valid_until,
            rules_version, computed_until, computed_at)
         SELECT x.program_id, x.from_at, x.phases, x.opens_at, x.closes_at, x.bases, x.rolling,
                x.src_status, x.src_start_at, x.src_end_at, x.src_deadline_at, x.src_valid_until,
                $2, $3, $4
         FROM jsonb_to_recordset($1) AS x(program_id uuid, from_at timestamptz[], phases text[],
              opens_at timestamptz[], closes_at timestamptz[], bases text[], rolling boolean[],
              src_status text, src_start_at timestamptz, src_end_at timestamptz,
              src_deadline_at timestamptz, src_valid_until timestamptz)
         JOIN programs p ON p.id = x.program_id
         ON CONFLICT (program_id) DO UPDATE SET
           from_at = EXCLUDED.from_at, phases = EXCLUDED.phases, opens_at = EXCLUDED.opens_at,
           closes_at = EXCLUDED.closes_at, bases = EXCLUDED.bases, rolling = EXCLUDED.rolling,
           src_status = EXCLUDED.src_status, src_start_at = EXCLUDED.src_start_at,
           src_end_at = EXCLUDED.src_end_at, src_deadline_at = EXCLUDED.src_deadline_at,
           src_valid_until = EXCLUDED.src_valid_until, rules_version = EXCLUDED.rules_version,
           computed_until = EXCLUDED.computed_until, computed_at = EXCLUDED.computed_at",
    )
    .bind(Value::Array(rows))
    .bind(RULES_VERSION)
    .bind(now + Duration::days(HORIZON_DAYS as i64))
    .bind(read_at)
    .execute(pool)
    .await
    .context("intake upsert failed")?;
    Ok(())
}

/// [`refresh`] as a scheduled job: a failure keeps the stored timelines and
/// is tried again five minutes later.
pub async fn refresh_scheduled(pool: &PgPool) {
    match refresh(pool, Utc::now()).await {
        Ok(0) => {}
        Ok(written) => tracing::info!(written, "programme intakes refreshed"),
        Err(error) => tracing::error!(
            error = %crate::error_safety::persisted_error(&error),
            "programme intake refresh failed; stored intakes kept"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mazimi_core::intake::{held_until, is_business_period, stated_business_period};

    type Shown = (
        String,
        String,
        Option<DateTime<Utc>>,
        Option<DateTime<Utc>>,
        Option<DateTime<Utc>>,
    );

    async fn pool() -> PgPool {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        PgPool::connect(&url).await.unwrap()
    }

    async fn insert(pool: &PgPool, status: &str, summary: &str, days: Option<(i64, i64)>) -> Uuid {
        let at = |days: i64| Utc::now() + Duration::days(days);
        sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,summary,program_status,
                 is_active,regions,application_start_at,application_end_at,raw_payload)
             VALUES ('policy','national_welfare','intake-' || gen_random_uuid(),'이용 사업',$1,$2,true,
                 '{}',$3,$4,'{}') RETURNING id",
        )
        .bind(summary)
        .bind(status)
        .bind(days.map(|(start, _)| at(start)))
        .bind(days.map(|(_, end)| at(end)))
        .fetch_one(pool)
        .await
        .unwrap()
    }

    async fn shown(pool: &PgPool, id: Uuid) -> Option<Shown> {
        sqlx::query_as(
            "SELECT intake_phase, program_status, application_start_at, application_end_at, deadline_at
             FROM current_programs WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(pool)
        .await
        .unwrap()
    }

    async fn delete(pool: &PgPool, ids: &[Uuid]) {
        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(ids)
            .execute(pool)
            .await
            .unwrap();
    }

    /// The view closes a row by its text, opens and closes by the clock
    /// without a refresh, and reads the row's own columns again as soon as
    /// they change.
    #[tokio::test]
    async fn the_view_follows_the_clock_and_the_row() {
        let pool = pool().await;
        let closed = insert(
            &pool,
            "active",
            "(모집기간: '25.5.4.(월) ~ '25.5.20.(수))",
            None,
        )
        .await;
        let dated = insert(&pool, "active", "", Some((10, 20))).await;
        refresh(&pool, Utc::now()).await.unwrap();
        let by_text = shown(&pool, closed).await.unwrap();
        let upcoming = shown(&pool, dated).await.unwrap();
        // Fifteen days later, by moving the stored timeline back.
        sqlx::query(
            "UPDATE program_intakes SET from_at =
                 ARRAY(SELECT x - interval '15 days' FROM unnest(from_at) WITH ORDINALITY u(x, n) ORDER BY n)
             WHERE program_id = $1",
        )
        .bind(dated)
        .execute(&pool)
        .await
        .unwrap();
        let open = shown(&pool, dated).await.unwrap();
        // The source moves the end: the stored entry no longer speaks of it.
        let end: DateTime<Utc> = sqlx::query_scalar(
            "UPDATE programs SET application_start_at = NULL, application_end_at = now() + interval '3 days'
             WHERE id = $1 RETURNING application_end_at",
        )
        .bind(dated)
        .fetch_one(&pool)
        .await
        .unwrap();
        let moved = shown(&pool, dated).await.unwrap();
        delete(&pool, &[closed, dated]).await;
        assert_eq!(
            (by_text.0.as_str(), by_text.1.as_str()),
            ("closed", "closed")
        );
        assert_eq!(by_text.3, Some("2025-05-20T14:59:59Z".parse().unwrap()));
        assert_eq!(
            (upcoming.0.as_str(), upcoming.1.as_str()),
            ("upcoming", "upcoming")
        );
        assert_eq!((open.0.as_str(), open.1.as_str()), ("open", "active"));
        assert_eq!(
            moved,
            ("open".into(), "active".into(), None, Some(end), None)
        );
    }

    /// Over the new year a business year stays and an intake of its own ends,
    /// read by the worker or not; expiry agrees with the view.
    #[tokio::test]
    async fn a_business_year_is_held_and_expiry_agrees() {
        let pool = pool().await;
        // The SQL function and the rule in core answer alike.
        let year = ("2026-01-01", "2026-12-31");
        let march = ("2026-03-01", "2026-12-31");
        for (kind, (start, end), business, at, held) in [
            ("policy", year, None, "2026-12-31T15:10:00Z", true),
            ("policy", year, None, "2027-04-30T14:59:59Z", true),
            ("policy", year, None, "2027-04-30T15:00:00Z", false),
            (
                "policy",
                ("2025-01-01", "2026-12-31"),
                None,
                "2026-12-31T15:10:00Z",
                true,
            ),
            ("policy", march, Some(march), "2026-12-31T15:10:00Z", true),
            ("policy", march, Some(year), "2026-12-31T15:10:00Z", false),
            ("policy", march, None, "2026-12-31T15:10:00Z", false),
            (
                "policy",
                ("2026-01-01", "2026-12-30"),
                None,
                "2026-12-31T15:10:00Z",
                false,
            ),
            (
                "corporate_benefit",
                year,
                None,
                "2026-12-31T15:10:00Z",
                false,
            ),
        ] {
            let at: DateTime<Utc> = at.parse().unwrap();
            let day = |text: &str| text.parse::<chrono::NaiveDate>().unwrap();
            let raw = business.map_or(serde_json::json!({}), |(from, to)| {
                serde_json::json!({
                    "bizPrdBgngYmd": from.replace('-', ""), "bizPrdEndYmd": to.replace('-', "")
                })
            });
            let sql: bool = sqlx::query_scalar(
                "SELECT intake_is_held($1, ($2 || ' 00:00+09')::timestamptz,
                     ($3 || ' 23:59:59+09')::timestamptz, $4, $5)",
            )
            .bind(kind)
            .bind(start)
            .bind(end)
            .bind(&raw)
            .bind(at)
            .fetch_one(&pool)
            .await
            .unwrap();
            let core = kind != "corporate_benefit"
                && is_business_period(day(start), day(end), stated_business_period(&raw))
                && at < held_until(day(end));
            assert_eq!((sql, core), (held, held), "{kind} {start} {end} {raw} {at}");
        }
        let ended = insert(&pool, "active", "", Some((-30, -1))).await;
        let kept = insert(&pool, "active", "", Some((-30, -1))).await;
        refresh(&pool, Utc::now()).await.unwrap();
        sqlx::query(
            "UPDATE program_intakes SET phases = ARRAY['unknown'], from_at = from_at[1:1], \
             opens_at = ARRAY[NULL::timestamptz], closes_at = ARRAY[NULL::timestamptz], \
             bases = ARRAY[NULL::text], rolling = ARRAY[false] WHERE program_id = $1",
        )
        .bind(kept)
        .execute(&pool)
        .await
        .unwrap();
        let before = (shown(&pool, ended).await, shown(&pool, kept).await);
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SELECT expire_all_programs()")
            .execute(&mut *tx)
            .await
            .unwrap();
        let active: Vec<bool> = sqlx::query_scalar(
            "SELECT is_active FROM programs WHERE id = ANY($1) ORDER BY array_position($1, id)",
        )
        .bind(vec![ended, kept])
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        tx.rollback().await.unwrap();
        delete(&pool, &[ended, kept]).await;
        assert_eq!(before.0, None);
        assert_eq!(
            before.1,
            Some(("unknown".into(), "active".into(), None, None, None))
        );
        assert_eq!(active, [false, true]);
    }

    /// Only a row written since is read again.
    #[tokio::test]
    async fn only_changed_rows_are_read_again() {
        let pool = pool().await;
        let id = insert(&pool, "active", "", None).await;
        let computed = || async {
            sqlx::query_scalar::<_, DateTime<Utc>>(
                "SELECT computed_at FROM program_intakes WHERE program_id = $1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        };
        refresh(&pool, Utc::now()).await.unwrap();
        let first = computed().await;
        refresh(&pool, Utc::now()).await.unwrap();
        let unchanged = computed().await;
        sqlx::query("UPDATE programs SET summary = '모집기간: 2025.5.4. ~ 2025.5.20.', updated_at = now() WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        refresh(&pool, Utc::now()).await.unwrap();
        let phase = shown(&pool, id).await.unwrap().0;
        delete(&pool, &[id]).await;
        assert_eq!(first, unchanged);
        assert_eq!(phase, "closed");
    }
}
