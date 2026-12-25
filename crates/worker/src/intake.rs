//! Keeps `program_intakes` (migration 20261224000001) current: the stored
//! form of [`mazimi_core::intake`], read by the view `current_programs`.
//!
//! Runs at start and every five minutes, and reads only rows that are new,
//! were written since they were last read, were read by other rules, or
//! whose stored timeline ends soon. What changes with the clock needs no
//! run: the view picks the entry of `now()`.

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, Duration, Utc};
use mazimi_core::{
    copies,
    intake::{Evidence, RAW_KEYS, RULES_VERSION},
    models::Program,
};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

const BATCH: i64 = 500;
/// Days a stored timeline looks ahead, and how many may be left before it is
/// computed again.
const HORIZON_DAYS: u64 = 60;
const RENEW_DAYS: i64 = 30;
/// Longest wait for another run's batch, and longest pause of a batch before
/// the database ends it and frees the lock.
pub(crate) const LOCK_WAIT: &str = "30s";
const IDLE_LIMIT: &str = "60s";
/// Longest text field read, in characters: a stated period is near the top.
const FIELD_CHARS: usize = 4000;

/// Programmes to read again (`computed_at` is the `updated_at` of the row
/// that was read, not a time of reading), at most [`BATCH`] after `$2`.
fn stale_sql() -> String {
    format!(
        "SELECT p.id FROM programs p LEFT JOIN program_intakes i ON i.program_id = p.id
         WHERE {PUBLISHED_SQL}
           AND ($2::uuid IS NULL OR p.id > $2)
           AND (i.program_id IS NULL OR i.rules_version <> $1 OR p.updated_at <> i.computed_at
                OR i.computed_until < $3
                OR (i.src_status, i.src_start_at, i.src_end_at, i.src_deadline_at, i.src_valid_until)
                   IS DISTINCT FROM (p.program_status::text, p.application_start_at,
                       p.application_end_at, p.deadline_at, p.benefit_valid_until))
         ORDER BY p.id LIMIT {BATCH}"
    )
}

/// The rows a timeline is stored for.
const PUBLISHED_SQL: &str = "p.is_active AND p.program_type <> 'corporate_benefit' \
     AND p.program_status NOT IN ('closed', 'review_required')";

/// Whether an operator corrected when the row takes applications.
const CORRECTED_SQL: &str = "EXISTS (SELECT 1 FROM program_ai_field_overrides o \
     WHERE o.program_id = p.id AND o.origin = 'operator' AND o.field IN \
     ('application_start_at', 'application_end_at', 'deadline_at', 'benefit_valid_until', \
      'program_status'))";

/// The rows `$1` as [`Program`]s with the fields [`Evidence::of`] uses. Of a
/// corrected row only the columns count: the source's text and the reviewed
/// rounds are what the operator corrected.
fn rows_sql() -> String {
    let raw: Vec<String> = RAW_KEYS
        .iter()
        .map(|key| format!("'{key}', left(p.raw_payload->>'{key}', {FIELD_CHARS})"))
        .collect();
    format!(
        "SELECT p.id, {PUBLISHED_SQL}, c.corrected, jsonb_strip_nulls(jsonb_build_object(
             'id', p.id, 'program_type', p.program_type, 'source_type', p.source_type,
             'source_id', CASE WHEN NOT c.corrected THEN p.source_id END,
             'title', p.title, 'provider_name', p.provider_name,
             'summary', CASE WHEN NOT c.corrected THEN left(p.summary, {FIELD_CHARS}) END,
             'application_method',
                 CASE WHEN NOT c.corrected THEN left(p.application_method, {FIELD_CHARS}) END,
             'program_status', p.program_status, 'is_active', p.is_active,
             'application_start_at', p.application_start_at,
             'application_end_at', p.application_end_at,
             'deadline_at', p.deadline_at, 'benefit_valid_until', p.benefit_valid_until,
             'created_at', p.created_at, 'updated_at', p.updated_at,
             'raw_payload', CASE WHEN NOT c.corrected THEN
                 jsonb_build_object({raw}, 'detail', jsonb_build_object(
                     '신청방법', left(p.raw_payload->'detail'->>'신청방법', {FIELD_CHARS}))) END))
         FROM programs p CROSS JOIN LATERAL (SELECT {CORRECTED_SQL} AS corrected) c
         WHERE p.id = ANY($1)",
        raw = raw.join(", ")
    )
}

/// The copies of each programme ([`copies::find`]) among the published rows
/// and, where a source publishes none under that name and provider, its row
/// whose dated intake ended last, this year or the year before: 온통청년
/// retires a round's row with the round, and that end is what a silent copy
/// must not deny. After the new year it still tells that 상시 was not true.
async fn programmes(db: &mut PgConnection, now: DateTime<Utc>) -> Result<HashMap<Uuid, Vec<Uuid>>> {
    let since = mazimi_core::seoul_date(now).year() - 1;
    let rows: Vec<copies::Row> = sqlx::query_as(&format!(
        "WITH own AS (
             SELECT p.id, p.source_type, p.source_id, p.title, p.provider_name, p.regions,
                    p.region_districts, p.university_id
               FROM programs p WHERE {PUBLISHED_SQL})
         SELECT * FROM own
         UNION ALL
         (SELECT DISTINCT ON (p.source_type, p.title, p.provider_name, p.regions)
                 p.id, p.source_type, p.source_id, p.title, p.provider_name, p.regions,
                 p.region_districts, p.university_id
            FROM programs p
           WHERE p.program_type <> 'corporate_benefit' AND p.program_status = 'closed'
             AND p.retirement_reason = 'expired'
             AND p.application_end_at >= make_timestamptz($1, 1, 1, 0, 0, 0, 'Asia/Seoul')
             AND p.application_end_at <= $2
             AND NOT EXISTS (SELECT 1 FROM own WHERE own.source_type = p.source_type
                   AND own.title = p.title
                   AND own.provider_name IS NOT DISTINCT FROM p.provider_name)
           ORDER BY p.source_type, p.title, p.provider_name, p.regions,
                    p.application_end_at DESC, p.id)"
    ))
    .bind(since)
    .bind(now)
    .fetch_all(db)
    .await
    .context("intake copies query failed")?;
    let mut members: HashMap<usize, Vec<Uuid>> = HashMap::new();
    let found = copies::find(&rows);
    for (id, programme) in &found {
        members.entry(*programme).or_default().push(*id);
    }
    Ok(found
        .iter()
        .map(|(id, programme)| (*id, members[programme].clone()))
        .collect())
}

/// A transaction that takes the lock on `program_intakes`, with its limits
/// (as SET LOCAL: for this transaction only).
pub(crate) async fn begin(
    pool: &PgPool,
    lock_wait: &str,
) -> Result<Transaction<'static, Postgres>> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "SELECT set_config('lock_timeout', $1, true),
                set_config('idle_in_transaction_session_timeout', $2, true)",
    )
    .bind(lock_wait)
    .bind(IDLE_LIMIT)
    .execute(&mut *tx)
    .await
    .context("intake timeouts failed")?;
    Ok(tx)
}

/// Reads every stale row, and the other rows of its programme, once.
/// Returns how many were written.
///
/// Two runs may overlap (the worker starts two): each batch is read and
/// written under one lock, so the later run waits and finds only the rows
/// still stale. It must not skip, expiry reads what is stored after it.
///
/// A run waits [`LOCK_WAIT`] at most and then fails, so a frozen holder
/// stops neither the refresh nor the expiry after it.
pub async fn refresh(pool: &PgPool, now: DateTime<Utc>) -> Result<usize> {
    refresh_within(pool, now, LOCK_WAIT).await
}

async fn refresh_within(pool: &PgPool, now: DateTime<Utc>, lock_wait: &str) -> Result<usize> {
    let (stale_sql, rows_sql) = (stale_sql(), rows_sql());
    let mut programmes_of: Option<HashMap<Uuid, Vec<Uuid>>> = None;
    let mut after: Option<Uuid> = None;
    let mut written = 0;
    loop {
        let mut tx = begin(pool, lock_wait).await?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('program_intakes'))")
            .execute(&mut *tx)
            .await
            .context("intake lock failed")?;
        let stale: Vec<Uuid> = sqlx::query_scalar(&stale_sql)
            .bind(RULES_VERSION)
            .bind(after)
            .bind(now + Duration::days(RENEW_DAYS))
            .fetch_all(&mut *tx)
            .await
            .context("stale intakes query failed")?;
        let Some(last) = stale.last() else {
            return Ok(written);
        };
        after = Some(*last);
        let copies = match &mut programmes_of {
            Some(known) => known,
            none => none.insert(programmes(&mut tx, now).await?),
        };
        let ids: HashSet<Uuid> = stale
            .iter()
            .flat_map(|id| copies.get(id).into_iter().flatten().chain([id]))
            .copied()
            .collect();
        let rows: Vec<(Uuid, bool, bool, Value)> = sqlx::query_as(&rows_sql)
            .bind(ids.into_iter().collect::<Vec<_>>())
            .fetch_all(&mut *tx)
            .await
            .context("intake inputs query failed")?;
        let mut read = HashMap::new();
        for (id, published, corrected, row) in rows {
            let program: Program =
                serde_json::from_value(row).context("intake row is not a programme")?;
            read.insert(id, (published, Evidence::of(&program), program, corrected));
        }
        let timelines: Vec<Value> = read
            .iter()
            .filter(|(_, (published, ..))| *published)
            .map(|(id, (_, own, program, corrected))| {
                let others = copies.get(id).into_iter().flatten();
                let others = others.filter(|other| *other != id && !corrected);
                let others = others.filter_map(|other| Some(read.get(other)?.1.clone()));
                stored(program, own.clone().with_copies(others.collect()), now)
            })
            .collect();
        let count = timelines.len();
        write(&mut tx, timelines, now).await?;
        tx.commit().await?;
        written += count;
    }
}

/// One `program_intakes` row.
fn stored(p: &Program, evidence: Evidence, now: DateTime<Utc>) -> Value {
    let entries = evidence.timeline(now, HORIZON_DAYS).0;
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
        // The version of the row that was read, not a clock: a write that
        // began before the read and committed after it has an older time.
        "computed_at": p.updated_at,
    })
}

async fn write(db: &mut PgConnection, rows: Vec<Value>, now: DateTime<Utc>) -> Result<()> {
    // A programme deleted since the read is skipped by the join, not an error.
    sqlx::query(
        "INSERT INTO program_intakes
           (program_id, from_at, phases, opens_at, closes_at, bases, rolling, src_status,
            src_start_at, src_end_at, src_deadline_at, src_valid_until,
            rules_version, computed_until, computed_at)
         SELECT x.program_id, x.from_at, x.phases, x.opens_at, x.closes_at, x.bases, x.rolling,
                x.src_status, x.src_start_at, x.src_end_at, x.src_deadline_at, x.src_valid_until,
                $2, $3, x.computed_at
         FROM jsonb_to_recordset($1) AS x(program_id uuid, from_at timestamptz[], phases text[],
              opens_at timestamptz[], closes_at timestamptz[], bases text[], rolling boolean[],
              src_status text, src_start_at timestamptz, src_end_at timestamptz,
              src_deadline_at timestamptz, src_valid_until timestamptz,
              computed_at timestamptz)
         JOIN programs p ON p.id = x.program_id
         ORDER BY x.program_id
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
    .execute(db)
    .await
    .context("intake upsert failed")?;
    Ok(())
}

/// [`refresh`] as a scheduled job: a failure keeps the stored timelines and
/// is tried again five minutes later. Members see old dates meanwhile, so an
/// incident is open until a refresh works.
pub async fn refresh_scheduled(pool: &PgPool) {
    use crate::operations::{record_event, resolve_event, EventCommand, Severity};
    let reported = match refresh(pool, Utc::now()).await {
        Ok(written) => {
            if written > 0 {
                tracing::info!(written, "programme intakes refreshed");
            }
            resolve_event(
                pool,
                "job:intake_refresh",
                None,
                Some("the refresh works again"),
            )
            .await
            .map(|_| ())
        }
        Err(error) => {
            tracing::error!(
                error = %crate::error_safety::persisted_error(&error),
                "programme intake refresh failed; stored intakes kept"
            );
            record_event(
                pool,
                &EventCommand {
                    fingerprint: "job:intake_refresh",
                    severity: Severity::Error,
                    component: "scheduler",
                    event_type: "intake_refresh_failed",
                    subject_type: None,
                    subject_id: None,
                    message: "접수 기간을 새로 계산하지 못했습니다. 앱에는 이전 기간이 보입니다.",
                    details: serde_json::json!({}),
                },
            )
            .await
            .map(|_| ())
        }
    };
    if let Err(error) = reported {
        tracing::error!(error = %crate::error_safety::persisted_error(&error), "intake refresh incident not stored");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mazimi_core::intake::{held_until, is_business_period, stated_business_period};
    use sqlx::{postgres::PgConnectOptions, Connection, Executor};

    type Shown = (
        String,
        String,
        Option<DateTime<Utc>>,
        Option<DateTime<Utc>>,
        Option<DateTime<Utc>>,
    );

    /// A migrated database for one test: a refresh reads every row. The name
    /// is new each time (`#[sqlx::test]` takes the test's own name, which two
    /// checkouts on one server share).
    struct Database {
        pool: PgPool,
        name: String,
    }

    impl Database {
        fn server() -> PgConnectOptions {
            std::env::var("TEST_DATABASE_URL")
                .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into())
                .parse()
                .unwrap()
        }

        async fn new() -> Self {
            let name = format!("intake_test_{}", Uuid::new_v4().simple());
            let mut server = PgConnection::connect_with(&Self::server()).await.unwrap();
            server
                .execute(format!("CREATE DATABASE {name}").as_str())
                .await
                .unwrap();
            let pool = PgPool::connect_with(Self::server().database(&name))
                .await
                .unwrap();
            let db = Self { pool, name };
            sqlx::migrate!("../../infra/migrations")
                .run(&db.pool)
                .await
                .unwrap();
            db
        }
    }

    impl Drop for Database {
        /// Also when the test panics, so on a thread with its own runtime.
        fn drop(&mut self) {
            let sql = format!("DROP DATABASE {} WITH (FORCE)", self.name);
            let dropped = std::thread::spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(async {
                        let mut server = PgConnection::connect_with(&Self::server()).await?;
                        server.execute(sql.as_str()).await
                    })
            })
            .join();
            if !matches!(dropped, Ok(Ok(_))) {
                eprintln!("test database {} was not dropped", self.name);
            }
        }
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
             FROM catalogue_programs WHERE id = $1",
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
        let db = Database::new().await;
        let pool = db.pool.clone();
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
        // The open catalogue, which every older reader uses, has no closed row.
        let listed: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM current_programs WHERE id = ANY($1)")
                .bind(vec![closed, dated])
                .fetch_all(&pool)
                .await
                .unwrap();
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
        assert_eq!(listed, [dated]);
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

    /// An operator's window stands against the notice's own text.
    #[tokio::test]
    async fn a_corrected_window_is_not_read_from_the_notice() {
        let db = Database::new().await;
        let pool = db.pool.clone();
        let text = "(모집기간: '25.5.4.(월) ~ '25.5.20.(수))";
        let id = insert(&pool, "active", text, None).await;
        refresh(&pool, Utc::now()).await.unwrap();
        let by_text = shown(&pool, id).await.unwrap().0;
        sqlx::query(
            "INSERT INTO program_ai_field_overrides
                 (program_id, field, origin, operator_value, source_value)
             VALUES ($1, 'application_end_at', 'operator', to_jsonb(now() + interval '20 days'),
                     'null')",
        )
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("UPDATE programs SET application_end_at = now() WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        refresh(&pool, Utc::now()).await.unwrap();
        let corrected = shown(&pool, id).await.unwrap().0;
        assert_eq!((by_text.as_str(), corrected.as_str()), ("closed", "open"));
    }

    /// Over the new year a business year stays and an intake of its own ends,
    /// read by the worker or not; expiry agrees with the view.
    #[tokio::test]
    async fn a_business_year_is_held_and_expiry_agrees() {
        let db = Database::new().await;
        let pool = db.pool.clone();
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
            // What a restored duplicate and the duplicate targets ask.
            let unexpired: bool = sqlx::query_scalar(&format!(
                "SELECT {} FROM (SELECT $1 AS program_type,
                     ($2 || ' 00:00+09')::timestamptz AS application_start_at,
                     ($3 || ' 23:59:59+09')::timestamptz AS application_end_at,
                     NULL::timestamptz AS deadline_at, NULL::timestamptz AS benefit_valid_until,
                     $4::jsonb AS raw_payload) p",
                mazimi_core::intake::unexpired_sql("p", "$5")
            ))
            .bind(kind)
            .bind(start)
            .bind(end)
            .bind(&raw)
            .bind(at)
            .fetch_one(&pool)
            .await
            .unwrap();
            assert_eq!(
                unexpired,
                held || mazimi_core::seoul_date(at) <= day(end),
                "{kind} {start} {end} {raw} {at}"
            );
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
        let db = Database::new().await;
        let pool = db.pool.clone();
        let id = insert(&pool, "active", "", None).await;
        refresh(&pool, Utc::now()).await.unwrap();
        let unchanged = refresh(&pool, Utc::now()).await.unwrap();
        sqlx::query("UPDATE programs SET summary = '모집기간: 2025.5.4. ~ 2025.5.20.', updated_at = now() WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let changed = refresh(&pool, Utc::now()).await.unwrap();
        let phase = shown(&pool, id).await.unwrap().0;
        delete(&pool, &[id]).await;
        assert_eq!((unchanged, changed), (0, 1));
        assert_eq!(phase, "closed");
    }

    /// A text written before a refresh reads and committed after it is read
    /// by the next one.
    #[tokio::test]
    async fn a_text_written_during_a_refresh_is_read_by_the_next() {
        let db = Database::new().await;
        let pool = db.pool.clone();
        let id = insert(&pool, "active", "", None).await;
        let mut writer = pool.begin().await.unwrap();
        sqlx::query("UPDATE programs SET summary = '모집기간: 2025.5.4. ~ 2025.5.20.', updated_at = now() WHERE id = $1")
            .bind(id)
            .execute(&mut *writer)
            .await
            .unwrap();
        refresh(&pool, Utc::now()).await.unwrap();
        writer.commit().await.unwrap();
        refresh(&pool, Utc::now()).await.unwrap();
        assert_eq!(shown(&pool, id).await.unwrap().0, "closed");
    }

    /// A run that cannot get the lock gives up and keeps what is stored; the
    /// next one reads the row.
    #[tokio::test]
    async fn a_refresh_gives_up_while_the_lock_is_held() {
        let db = Database::new().await;
        let pool = db.pool.clone();
        let id = insert(&pool, "active", "", None).await;
        refresh(&pool, Utc::now()).await.unwrap();
        sqlx::query("UPDATE programs SET summary = '모집기간: 2025.5.4. ~ 2025.5.20.', updated_at = now() WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let mut holder = pool.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('program_intakes'))")
            .execute(&mut *holder)
            .await
            .unwrap();
        let blocked = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            refresh_within(&pool, Utc::now(), "200ms"),
        )
        .await
        .expect("the run gives up by itself");
        let kept = shown(&pool, id).await.unwrap().0;
        holder.rollback().await.unwrap();
        refresh(&pool, Utc::now()).await.unwrap();
        let error = format!("{:#}", blocked.unwrap_err());
        assert!(error.contains("lock timeout"), "{error}");
        assert_eq!(kept, "unknown");
        assert_eq!(shown(&pool, id).await.unwrap().0, "closed");
    }

    /// A detail that changes while a refresh holds the row it read is still
    /// marked for the next one.
    #[tokio::test]
    async fn a_detail_written_during_a_refresh_is_read_by_the_next() {
        let db = Database::new().await;
        let pool = db.pool.clone();
        let id = insert(&pool, "active", "", None).await;
        let source_id: String = sqlx::query_scalar("SELECT source_id FROM programs WHERE id = $1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        refresh(&pool, Utc::now()).await.unwrap();
        // A refresh that has read the row and not yet written it.
        let mut batch = pool.begin().await.unwrap();
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('program_intakes'))")
            .execute(&mut *batch)
            .await
            .unwrap();
        let writer = tokio::spawn({
            let pool = pool.clone();
            let payload = json!({"detail": {"신청방법": "모집기간: 2025.5.4. ~ 2025.5.20."}});
            async move {
                crate::pipeline::sync_side_detail(&pool, "national_welfare", &payload, &source_id)
                    .await
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        sqlx::query("UPDATE program_intakes SET rules_version = $2 WHERE program_id = $1")
            .bind(id)
            .bind(RULES_VERSION)
            .execute(&mut *batch)
            .await
            .unwrap();
        batch.commit().await.unwrap();
        writer.await.unwrap().unwrap();
        assert_eq!(refresh(&pool, Utc::now()).await.unwrap(), 1);
    }

    /// The worker starts two refreshes at once: neither fails, and each row
    /// is written by one of them.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn two_refreshes_at_once_share_the_rows() {
        let db = Database::new().await;
        let pool = db.pool.clone();
        // The migrations' own rows.
        refresh(&pool, Utc::now()).await.unwrap();
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,program_status,
                 is_active,regions,raw_payload)
             SELECT 'policy','national_welfare','intake-' || gen_random_uuid(),'동시 사업 ' || n,
                 'active',true,'{}','{}' FROM generate_series(1, 1200) n RETURNING id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let now = Utc::now();
        let run = || {
            let pool = pool.clone();
            tokio::spawn(async move { refresh(&pool, now).await })
        };
        let (one, two) = (run(), run());
        let (one, two) = (one.await.unwrap(), two.await.unwrap());
        let left: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM programs p WHERE p.id = ANY($1)
             AND NOT EXISTS (SELECT 1 FROM program_intakes i WHERE i.program_id = p.id)",
        )
        .bind(&ids)
        .fetch_one(&pool)
        .await
        .unwrap();
        delete(&pool, &ids).await;
        assert_eq!((one.unwrap() + two.unwrap(), left), (ids.len(), 0));
    }

    /// 예비창업패키지 (2026-12-24): 온통청년's dated row is over and retired,
    /// 보조금24's says "공고 확인". The copy closes with it, in one region it
    /// does not, and a new dated round opens it again without its own change.
    #[tokio::test]
    async fn a_dated_round_of_one_copy_closes_and_opens_the_silent_one() {
        let db = Database::new().await;
        let pool = db.pool.clone();
        let title = format!("창업패키지 {}", Uuid::new_v4().simple());
        let insert = |source: &'static str, regions: &'static str, days: Option<(i64, i64)>| {
            let (pool, title) = (pool.clone(), title.clone());
            async move {
                let over = days.is_some_and(|(_, end)| end < 0);
                sqlx::query_scalar::<_, Uuid>(
                    "INSERT INTO programs(program_type,source_type,source_id,title,provider_name,
                         program_status,is_active,retirement_reason,regions,
                         application_start_at,application_end_at,raw_payload)
                     VALUES ('policy',$1,'intake-' || gen_random_uuid(),$2,'중소벤처기업부',
                         CASE WHEN $3 THEN 'closed' ELSE 'active' END, NOT $3,
                         CASE WHEN $3 THEN 'expired' END, $4::text[],
                         now() + $5 * interval '1 day', now() + $6 * interval '1 day', '{}')
                     RETURNING id",
                )
                .bind(source)
                .bind(title)
                .bind(over)
                .bind(regions)
                .bind(days.map(|d| d.0 as f64))
                .bind(days.map(|d| d.1 as f64))
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        let silent = insert("gov_benefits", "{}", None).await;
        let regional = insert("local_welfare", "{busan}", None).await;
        // Yesterday is last year on the first of January: then nothing flows.
        let over = insert("youth_center", "{}", Some((-20, -1))).await;
        let same_year = mazimi_core::seoul_date(Utc::now() - Duration::days(1)).year()
            == mazimi_core::seoul_date(Utc::now()).year();
        refresh(&pool, Utc::now()).await.unwrap();
        let after_round = shown(&pool, silent).await.unwrap().0;
        let elsewhere = shown(&pool, regional).await.unwrap().0;
        let next = insert("youth_center", "{}", Some((-1, 30))).await;
        refresh(&pool, Utc::now()).await.unwrap();
        let reopened = shown(&pool, silent).await.unwrap().0;
        delete(&pool, &[silent, regional, over, next]).await;
        assert_eq!(after_round, if same_year { "closed" } else { "unknown" });
        assert_eq!(elsewhere, "unknown");
        assert_eq!(reopened, "unknown");
    }

    /// A copy marked only 상시 stays closed with the dated copy's round until
    /// the year ends and is unknown after it, also when it is read from
    /// nothing in the new year. It never turns open again.
    #[tokio::test]
    async fn a_standing_badge_stays_doubted_after_new_year() {
        let db = Database::new().await;
        let pool = db.pool.clone();
        let title = format!("상시 표기 {}", Uuid::new_v4().simple());
        let mut ids = vec![];
        for (source, status, end) in [
            ("youth_center", "always_open", None),
            ("gov_benefits", "closed", Some("2026-11-20 23:59:59+09")),
        ] {
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO programs(program_type,source_type,source_id,title,provider_name,
                     program_status,is_active,retirement_reason,regions,application_end_at,raw_payload)
                 VALUES ('policy',$1,'intake-' || gen_random_uuid(),$2,'중소벤처기업부',$3,
                     $4::timestamptz IS NULL, CASE WHEN $4 IS NOT NULL THEN 'expired' END,'{}',
                     $4::timestamptz,'{}')
                 RETURNING id",
            )
            .bind(source)
            .bind(&title)
            .bind(status)
            .bind(end)
            .fetch_one(&pool)
            .await
            .unwrap();
            ids.push(id);
        }
        let mut phases = vec![];
        for clock in [
            "2026-12-31T23:00:00+09:00",
            "2027-01-01T00:00:00+09:00",
            "2027-01-02T12:00:00+09:00",
            "2027-01-31T12:00:00+09:00",
        ] {
            let clock: DateTime<Utc> = clock.parse().unwrap();
            sqlx::query("DELETE FROM program_intakes WHERE program_id = $1")
                .bind(ids[0])
                .execute(&pool)
                .await
                .unwrap();
            refresh(&pool, clock).await.unwrap();
            let phase: String = sqlx::query_scalar(
                "SELECT phases[width_bucket($2, from_at)] FROM program_intakes WHERE program_id = $1",
            )
            .bind(ids[0])
            .bind(clock)
            .fetch_one(&pool)
            .await
            .unwrap();
            phases.push(phase);
        }
        delete(&pool, &ids).await;
        assert_eq!(phases, ["closed", "unknown", "unknown", "unknown"]);
    }

    /// The views give effective dates; `programs` holds what the source gave,
    /// which the intake is read from. No statement may copy one to the other.
    #[test]
    fn no_statement_stores_a_views_dates_in_programs() {
        let mut files = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/.."
        ))];
        let mut found = 0;
        while let Some(path) = files.pop() {
            if path.is_dir() {
                files.extend(std::fs::read_dir(path).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if path.extension().is_none_or(|x| x != "rs" && x != "sql") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for (at, _) in text.match_indices("UPDATE programs") {
                let statement = text[at..].split('"').next().unwrap();
                if !statement.contains("current_programs")
                    && !statement.contains("catalogue_programs")
                {
                    continue;
                }
                found += 1;
                let set = statement.split(" FROM ").next().unwrap();
                for column in ["application_", "deadline_at", "benefit_valid_until"] {
                    assert!(!set.contains(column), "{}: {statement}", path.display());
                }
            }
        }
        assert!(
            found > 0,
            "the opening step of data_maintenance reads the view"
        );
    }
}
