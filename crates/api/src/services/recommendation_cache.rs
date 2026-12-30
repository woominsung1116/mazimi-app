//! The catalogue a recommendation list is decided over, read once per change
//! instead of once per request (audit 2026-12-09 #4: Supabase egress).
//!
//! A [`Snapshot`] holds every `current_programs` row with what the list reads
//! about it (decision columns, the audience class, the youth_fit tier, the
//! latest rule, condition and applicant reviews, code overrides), each with a
//! hash the database computes over exactly those inputs ([`ROW_HASH_SQL`]): a
//! sync that rewrites identical values or only a view counter changes no
//! hash, an ingestion, review or rule change does.
//!
//! Requests never read the catalogue. They are served from the last snapshot;
//! one background task ([`spawn`]) compares the hashes and reads the rows that
//! differ. It looks when a request finds the snapshot unchecked for
//! [`CacheConfig::check_interval`], at the next opening or closing, after an
//! admin correction ([`corrected`]) and at least every [`HEARTBEAT`]. Before
//! the first snapshot a request waits a few seconds ([`await_first`]) and is
//! then answered 503. The rows are never read whole a second time: a second
//! copy beside the first is the most memory this process ever needs.
//!
//! How old may a list be? What depends on the clock (opening, closing, ages)
//! or on the member (profile, saved rows) is decided per request, and a row
//! that is no longer current is taken out of the served page before it is
//! sent (`recommendations::preview_page`). What is left is a new row or a
//! changed condition of an open one: the check interval plus the time of one
//! check while people use the lists, [`HEARTBEAT`] for the first request
//! after a quiet period. While checks fail the last snapshot stays.
//!
//! Members' results are cached per (profile, scope, request, generation,
//! Seoul day) until the earliest moment a row of the snapshot opens or
//! closes, and never longer than [`RESULT_MAX_AGE`] ([`ResultCache`]): a
//! profile change is a new key, an official condition change a new
//! generation. The cache is bounded by entries and by an estimated byte
//! budget and evicts the least recently used list first.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, NaiveDate, Utc};
use mazimi_core::applicant_review::ReviewEffect;
use mazimi_core::audience;
use mazimi_core::condition_review::overrides::CodeOverride;
use mazimi_core::models::{CheckEvidence, EligibilityRule};
use uuid::Uuid;

use super::condition_reviews::ReviewFacts;
use super::recommendations::CatalogueRow;

/// Cache knobs, read once from the environment. Experiment values: none of
/// them changes what a list shows, only how fresh a cached read may be.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CacheConfig {
    /// `RECOMMENDATION_CACHE_CHECK_SECS` (default 30): how long a snapshot is
    /// served before a request asks for a check. 0 (tests) checks in every
    /// request, which then waits for it; nothing runs in the background.
    pub check_interval: Duration,
    /// `RECOMMENDATION_CACHE_MAX_AGE_SECS` (default 1800): a listed row's
    /// display text and evidence are read again after this long, which bounds
    /// what the hashes do not cover ([`Hydration`]).
    pub max_age: Duration,
    /// `RECOMMENDATION_RESULT_CACHE_ENTRIES` (default 500; 0 turns the result
    /// cache off): cached lists kept at once.
    pub result_entries: usize,
    /// `RECOMMENDATION_RESULT_CACHE_BYTES` (default 64 MiB): the estimated
    /// size ([`Weight`]) of the cached lists together.
    pub result_bytes: usize,
}

impl CacheConfig {
    fn from_env() -> Self {
        let secs = |name: &str, default: u64| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(default)
        };
        // Tests share one database across cases that insert rows between
        // calls: every call reads the hashes.
        let check_default = if cfg!(test) { 0 } else { 30 };
        Self {
            check_interval: Duration::from_secs(secs(
                "RECOMMENDATION_CACHE_CHECK_SECS",
                check_default,
            )),
            max_age: Duration::from_secs(secs("RECOMMENDATION_CACHE_MAX_AGE_SECS", 1800)),
            result_entries: secs("RECOMMENDATION_RESULT_CACHE_ENTRIES", 500) as usize,
            result_bytes: secs("RECOMMENDATION_RESULT_CACHE_BYTES", 64 << 20) as usize,
        }
    }

    pub(crate) fn current() -> &'static Self {
        static CONFIG: LazyLock<CacheConfig> = LazyLock::new(CacheConfig::from_env);
        &CONFIG
    }
}

/// One catalogue row as the list decides it.
pub(crate) struct SnapshotRow {
    pub row: CatalogueRow,
    /// [`audience::classify`] of the row's audience text, read once. The
    /// text itself is dropped after classification.
    pub audience: audience::Audience,
    /// The special group its source marks it for.
    pub marks: mazimi_core::special_group::Marks,
    /// When the row takes applications, read once.
    pub schedule: mazimi_core::intake::Schedule,
    /// The database's hash of every input of this row ([`ROW_HASH_SQL`]).
    pub hash: String,
}

impl SnapshotRow {
    pub(crate) fn of(mut row: CatalogueRow, hash: String) -> Self {
        let audience = audience::classify(&row.facts(None).audience);
        let marks = mazimi_core::special_group::Marks::of(
            &audience,
            row.facts(None).tier(),
            std::mem::take(&mut row.marked_people),
            std::mem::take(&mut row.marked_households),
            row.child_until,
        );
        row.gate.drop_text();
        // The hash leaves the sync clock out, so a kept row must not show it.
        row.program.last_synced_at = None;
        row.program.updated_at = row.program.created_at;
        let schedule = mazimi_core::intake::Schedule::of(&row.program);
        Self {
            row,
            audience,
            marks,
            schedule,
            hash,
        }
    }
}

/// Display text and citations of a listed row, read on first listing.
#[derive(Debug, Clone)]
pub(crate) struct Hydration {
    pub read: Instant,
    pub application_method: Option<String>,
    pub submission_documents: Option<String>,
    pub screening_method: Option<String>,
    pub summary: Option<String>,
    pub evidence: Vec<CheckEvidence>,
}

/// The catalogue at one generation.
pub(crate) struct Snapshot {
    /// Increases with every rebuild in this process: the result cache key.
    pub generation: u64,
    /// Rows in catalogue order (earliest deadline first, then id), so ties
    /// of the ranking keep the order a full read gave.
    pub rows: Vec<Arc<SnapshotRow>>,
    pub index: HashMap<Uuid, usize>,
    /// The rows another source also publishes, by programme
    /// ([`mazimi_core::copies::find`]).
    pub copies: HashMap<Uuid, usize>,
    /// The marks of the rows for children whose copy is for younger ones
    /// ([`younger_children`]).
    pub younger: HashMap<Uuid, mazimi_core::special_group::Marks>,
    pub rules: HashMap<Uuid, Arc<EligibilityRule>>,
    pub reviews: HashMap<Uuid, Arc<ReviewFacts>>,
    pub overrides: HashMap<Uuid, Arc<Vec<CodeOverride>>>,
    pub applicant: HashMap<Uuid, ReviewEffect>,
    pub hydration: Mutex<HashMap<Uuid, Arc<Hydration>>>,
}

impl Snapshot {
    pub(crate) fn row(&self, id: Uuid) -> Option<&SnapshotRow> {
        self.index.get(&id).map(|&i| &*self.rows[i])
    }

    /// How long a list computed at `now` holds: until a row opens or
    /// closes ([`Self::next_boundary`]), and at most [`RESULT_MAX_AGE`],
    /// which bounds what depends on the clock without being a boundary (a
    /// 상시모집 confirmation ageing past its TTL).
    pub(crate) fn valid_until(&self, now: DateTime<Utc>) -> DateTime<Utc> {
        let cap = now + RESULT_MAX_AGE;
        self.next_boundary(now).map_or(cap, |at| at.min(cap))
    }

    /// The earliest moment after `now` a row of the snapshot opens or
    /// closes: a list computed at `now` holds until then.
    pub(crate) fn next_boundary(&self, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
        self.rows
            .iter()
            .flat_map(|r| {
                r.schedule
                    .moments()
                    .into_iter()
                    .chain(r.row.program.application_start_at)
                    .chain(r.row.program.effective_deadline())
            })
            .filter(|at| *at > now)
            .min()
    }
}

struct State {
    /// The last snapshot and when it was last found to be the catalogue.
    current: RwLock<Option<(Arc<Snapshot>, Instant)>>,
    /// One check at a time.
    checking: tokio::sync::Mutex<()>,
    generation: AtomicU64,
    /// Wakes the background task.
    wanted: tokio::sync::Notify,
    /// Counts [`corrected`] calls: a check that began before one is no answer
    /// to it.
    corrections: AtomicU64,
}

static STATE: LazyLock<State> = LazyLock::new(|| State {
    current: RwLock::new(None),
    checking: tokio::sync::Mutex::new(()),
    generation: AtomicU64::new(0),
    wanted: tokio::sync::Notify::new(),
    corrections: AtomicU64::new(0),
});

fn current() -> Option<(Arc<Snapshot>, Instant)> {
    STATE.current.read().expect("snapshot lock").clone()
}

/// The longest time between two checks nobody asked for.
const HEARTBEAT: Duration = Duration::from_secs(600);

/// The tables [`ROW_HASH_SQL`] reads. A test compares them with the plan of
/// the check.
const INPUTS: &[&str] = &[
    "benefit_feed_items",
    "benefit_feeds",
    "benefit_source_domains",
    "brands",
    "eligibility_rules",
    "program_applicant_reviews",
    "program_benefit_signals",
    "program_brands",
    "program_condition_reviews",
    "program_intakes",
    "program_reach",
    "program_youth_fit",
    "programs",
    "withheld_program_sources",
];

/// Row writes to [`INPUTS`] so far, from the statistics PostgreSQL keeps: the
/// hashes of 16,000 rows take the production database about nine seconds,
/// this a few milliseconds. The count follows a commit within seconds and
/// also counts writes that change nothing, so an equal count means no change.
const WRITES_SQL: &str = "SELECT COALESCE(sum(n_tup_ins + n_tup_upd + n_tup_del), 0)::bigint \
     FROM pg_stat_user_tables WHERE schemaname = 'public' AND relname = ANY($1)";

/// Every input of one catalogue row, hashed by the database (no row text
/// leaves it): the list's columns ([`super::recommendations::catalogue_columns`])
/// without the sync clock (`last_synced_at`, `updated_at`), the reviewed
/// text fields, the latest rule and the row's condition and applicant
/// reviews: everything a list decides by. `cat` is the catalogue read with `review_text`.
const ROW_HASH_SQL: &str = "md5(concat_ws('|', \
     (to_jsonb(cat) - 'last_synced_at' - 'updated_at')::text, \
     (SELECT e::text FROM eligibility_rules e \
       WHERE e.program_id = cat.id ORDER BY e.version DESC LIMIT 1), \
     (SELECT r::text FROM program_condition_reviews r \
       WHERE r.source_type = cat.source_type AND r.source_id = cat.source_id), \
     (SELECT a::text FROM program_applicant_reviews a \
       WHERE a.source_type = cat.source_type AND a.source_id = cat.source_id)))";

fn catalogue_cte() -> String {
    format!(
        "WITH cat AS (SELECT {columns}, {hashed} AS review_text FROM current_programs)",
        columns = super::recommendations::catalogue_columns(),
        hashed = mazimi_core::condition_review::hashed_projection_sql(""),
    )
}

/// The rows that differ from the ones known by id (`$1`) and hash (`$2`):
/// their hash now, NULL for a row that is gone. The known hashes go to the
/// database, so an unchanged catalogue sends nothing back (egress).
fn changes_sql() -> String {
    format!(
        "{cte}, hashed AS MATERIALIZED (SELECT cat.id, {ROW_HASH_SQL} AS hash FROM cat) \
         SELECT COALESCE(hashed.id, known.id), hashed.hash FROM hashed \
           FULL JOIN unnest($1::uuid[], $2::text[]) AS known(id, hash) ON known.id = hashed.id \
          WHERE hashed.hash IS DISTINCT FROM known.hash",
        cte = catalogue_cte()
    )
}

/// The snapshot for this request: the last one, whatever its age. The
/// background task is told when it is due a check. Before the first one the
/// answer is 503. `connection` is read only with a check interval of 0.
pub(crate) async fn snapshot(
    connection: &mut sqlx::PgConnection,
) -> Result<Arc<Snapshot>, (axum::http::StatusCode, axum::Json<serde_json::Value>)> {
    let config = CacheConfig::current();
    if config.check_interval.is_zero() {
        let _checking = STATE.checking.lock().await;
        return check(connection)
            .await
            .map_err(crate::errors::internal_error);
    }
    let Some((snapshot, checked)) = current() else {
        return Err(crate::errors::busy(
            "the first catalogue snapshot is not read yet",
        ));
    };
    want_check(checked);
    Ok(snapshot)
}

/// How long a list waits for the first snapshot of the process.
pub(crate) const FIRST_SNAPSHOT_WAIT: Duration = Duration::from_secs(5);

/// Wait for the first snapshot of the process, which takes seconds after a
/// restart. Call it before a connection is taken: the check needs one.
pub(crate) async fn await_first(pool: &sqlx::PgPool) {
    if keeps_answers() {
        at_hand(pool, FIRST_SNAPSHOT_WAIT).await;
    }
}

/// Tell the background task when the snapshot is due a check.
fn want_check(checked: Instant) {
    if checked.elapsed() >= CacheConfig::current().check_interval {
        STATE.wanted.notify_one();
    }
}

/// The last snapshot, for the lists to browse, which are right without it but
/// for the viewer's own answers. Before the first one of the process it waits
/// up to `wait` for the background task (holding no connection), then gives
/// `None`: a public list never answers 503 for want of a snapshot.
pub(crate) async fn at_hand(pool: &sqlx::PgPool, wait: Duration) -> Option<Arc<Snapshot>> {
    if CacheConfig::current().check_interval.is_zero() {
        let mut connection = pool.acquire().await.ok()?;
        return snapshot(&mut connection).await.ok();
    }
    let started = Instant::now();
    loop {
        if let Some((snapshot, checked)) = current() {
            want_check(checked);
            return Some(snapshot);
        }
        if started.elapsed() >= wait || gave_up() {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// An admin changed the catalogue, or a request met a row that is gone: check
/// now.
pub(crate) fn corrected() {
    STATE.corrections.fetch_add(1, Relaxed);
    STATE.wanted.notify_one();
}

/// Whether answers about the catalogue may be kept: not in the tests that
/// check it in every request.
pub(crate) fn keeps_answers() -> bool {
    !CacheConfig::current().check_interval.is_zero()
}

/// The next moment after `now` at which a programme opens or closes; `None`
/// before the first snapshot.
pub(crate) fn next_change(now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let (snapshot, checked) = current()?;
    want_check(checked);
    Some(
        snapshot
            .next_boundary(now)
            .unwrap_or(DateTime::<Utc>::MAX_UTC),
    )
}

/// What the background task knew at its last full check.
struct Checked {
    writes: i64,
    corrections: u64,
    at: DateTime<Utc>,
    since: Instant,
}

/// Keep the snapshot up to date until `pool` closes.
pub(crate) fn spawn(pool: sqlx::PgPool) {
    let config = CacheConfig::current();
    if config.check_interval.is_zero() {
        return;
    }
    BEGAN.get_or_init(Instant::now);
    tokio::spawn(async move {
        let mut last: Option<Checked> = None;
        let mut failures = 0u32;
        loop {
            if let Err(error) = refresh(&pool, &mut last).await {
                if matches!(error, sqlx::Error::PoolClosed) {
                    return;
                }
                failures += 1;
                tracing::error!(
                    error = %error,
                    failures,
                    unchecked_secs = current().map(|(_, checked)| checked.elapsed().as_secs()),
                    "recommendation catalogue check failed; the last snapshot stays in use"
                );
                tokio::time::sleep(Duration::from_secs(5 << (failures - 1).min(3))).await;
                continue;
            }
            failures = 0;
            let now = Utc::now();
            let boundary = current()
                .and_then(|(snapshot, _)| snapshot.next_boundary(now))
                // The database's clock decides: a moment later by ours.
                .and_then(|at| (at - now + chrono::TimeDelta::seconds(2)).to_std().ok())
                .unwrap_or(HEARTBEAT);
            let rest = tokio::time::sleep(boundary.min(HEARTBEAT));
            tokio::pin!(rest);
            loop {
                tokio::select! {
                    () = &mut rest => break,
                    () = STATE.wanted.notified() => {
                        let due = current()
                            .is_none_or(|(_, checked)| checked.elapsed() >= config.check_interval);
                        let corrections = STATE.corrections.load(Relaxed);
                        if due || last.as_ref().is_none_or(|l| l.corrections != corrections) {
                            break;
                        }
                    }
                }
            }
        }
    });
}

/// One round of the background task: nothing to do while no input was
/// written, no row opened or closed and nobody corrected anything.
async fn refresh(pool: &sqlx::PgPool, last: &mut Option<Checked>) -> Result<(), sqlx::Error> {
    let _checking = STATE.checking.lock().await;
    // Read before the check: what happens during it is seen by the next one.
    let (at, since) = (Utc::now(), Instant::now());
    let corrections = STATE.corrections.load(Relaxed);
    let mut connection = pool.acquire().await?;
    let waited = since.elapsed();
    let writes: i64 = sqlx::query_scalar(WRITES_SQL)
        .bind(INPUTS)
        .fetch_one(&mut *connection)
        .await?;
    if let (Some(last), Some((snapshot, _))) = (last.as_ref(), current()) {
        if last.writes == writes
            && last.corrections == corrections
            && last.since.elapsed() < HEARTBEAT
            && snapshot.next_boundary(last.at).is_none_or(|b| b > at)
        {
            *STATE.current.write().expect("snapshot lock") = Some((snapshot, since));
            tracing::debug!(
                waited_ms = waited.as_millis() as u64,
                took_ms = since.elapsed().as_millis() as u64,
                "nothing was written to the catalogue"
            );
            return Ok(());
        }
    }
    let before = current().map(|(snapshot, _)| snapshot);
    let snapshot = check(&mut connection).await?;
    let rebuilt = before.is_none_or(|before| !Arc::ptr_eq(&before, &snapshot));
    if rebuilt {
        tokio::spawn(async {
            // The requests that still read the replaced rows end first.
            tokio::time::sleep(Duration::from_secs(5)).await;
            tokio::task::spawn_blocking(trim).await
        });
    }
    tracing::info!(
        waited_ms = waited.as_millis() as u64,
        took_ms = since.elapsed().as_millis() as u64,
        rebuilt,
        rows = snapshot.rows.len(),
        "catalogue snapshot checked"
    );
    *last = Some(Checked {
        writes,
        corrections,
        at,
        since,
    });
    Ok(())
}

/// Give the memory of replaced rows back to the system. The allocator keeps
/// it otherwise: what the caches hold lies between the holes, and a sync that
/// changes most rows added up to 100 MB each time.
fn trim() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: glibc allows it from any thread at any time; it touches
        // only memory that is free.
        unsafe { malloc_trim(0) };
    }
}

/// Compare the catalogue with the last snapshot and read what differs. A row
/// written between the two reads is stored under its old hash, so the next
/// check reads it again.
async fn check(connection: &mut sqlx::PgConnection) -> Result<Arc<Snapshot>, sqlx::Error> {
    let started = Instant::now();
    let previous = current().map(|(snapshot, _)| snapshot);
    let (ids, hashes): (Vec<Uuid>, Vec<&str>) = previous
        .iter()
        .flat_map(|p| &p.rows)
        .map(|row| (row.row.program.id, row.hash.as_str()))
        .unzip();
    let changes: Vec<(Uuid, Option<String>)> = sqlx::query_as(&changes_sql())
        .bind(&ids)
        .bind(&hashes)
        .fetch_all(&mut *connection)
        .await?;
    let snapshot = match previous {
        Some(same) if changes.is_empty() => same,
        previous => Arc::new(rebuild(connection, previous.as_deref(), changes).await?),
    };
    *STATE.current.write().expect("snapshot lock") = Some((snapshot.clone(), started));
    Ok(snapshot)
}

/// How long a new process may take for its first snapshot before it counts as
/// ready without one. Below what a deploy waits for a healthy API (120 s in
/// `scripts/deploy.sh`; 60 s and five checks in `compose.yml`), so that a
/// deploy never fails on a slow catalogue.
const FIRST_SNAPSHOT_LIMIT: Duration = Duration::from_secs(45);

/// When [`spawn`] began; unset where every request reads the snapshot.
static BEGAN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// Whether the lists can be served by the viewer's own answers, or have
/// waited for it long enough.
pub(crate) fn serves_lists() -> bool {
    BEGAN.get().is_none() || current().is_some() || gave_up()
}

fn gave_up() -> bool {
    BEGAN
        .get()
        .is_some_and(|began| began.elapsed() >= FIRST_SNAPSHOT_LIMIT)
}

/// The rows whose title names a group an answer can rule out, read by
/// themselves: what a list needs of the catalogue when there is no snapshot.
pub(crate) async fn rows_for_groups(pool: &sqlx::PgPool) -> Result<Vec<SnapshotRow>, sqlx::Error> {
    let rows: Vec<CatalogueRow> = sqlx::query_as(&format!(
        "SELECT {columns} FROM current_programs \
          WHERE title ~ '군|병역|장병|복무|예비역|장애|보훈|유공|다문화'",
        columns = super::recommendations::catalogue_columns()
    ))
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| SnapshotRow::of(row, String::new()))
        .collect())
}

/// The rows of `previous` that did not change, with the changed ones read
/// (every row without `previous`).
async fn rebuild(
    connection: &mut sqlx::PgConnection,
    previous: Option<&Snapshot>,
    changes: Vec<(Uuid, Option<String>)>,
) -> Result<Snapshot, sqlx::Error> {
    let changed: Vec<Uuid> = changes
        .iter()
        .filter(|(_, hash)| hash.is_some())
        .map(|(id, _)| *id)
        .collect();
    let mut fetched: HashMap<Uuid, CatalogueRow> = if changed.is_empty() {
        HashMap::new()
    } else {
        sqlx::query_as::<_, CatalogueRow>(&format!(
            "SELECT {columns} FROM current_programs WHERE id = ANY($1)",
            columns = super::recommendations::catalogue_columns()
        ))
        .bind(&changed)
        .fetch_all(&mut *connection)
        .await?
        .into_iter()
        .map(|row| (row.program.id, row))
        .collect()
    };
    let rules: Vec<EligibilityRule> = if changed.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(
            "SELECT DISTINCT ON (program_id) * FROM eligibility_rules \
             WHERE program_id = ANY($1) ORDER BY program_id, version DESC",
        )
        .bind(&changed)
        .fetch_all(&mut *connection)
        .await?
    };
    let reviews = super::condition_reviews::load(&mut *connection, &changed).await?;
    let overrides = if changed.is_empty() {
        HashMap::new()
    } else {
        super::condition_reviews::load_overrides(&mut *connection, Some(&changed)).await?
    };
    let applicant = if changed.is_empty() {
        HashMap::new()
    } else {
        super::applicant_reviews::effects(&mut *connection, Some(&changed)).await?
    };

    let mut snapshot = Snapshot {
        generation: STATE.generation.fetch_add(1, Relaxed) + 1,
        rows: Vec::new(),
        index: HashMap::new(),
        copies: HashMap::new(),
        younger: HashMap::new(),
        rules: HashMap::new(),
        reviews: HashMap::new(),
        overrides: HashMap::new(),
        applicant: HashMap::new(),
        hydration: Mutex::new(HashMap::new()),
    };
    if let Some(previous) = previous {
        let touched: HashSet<Uuid> = changes.iter().map(|(id, _)| *id).collect();
        let hydrated = previous.hydration.lock().expect("hydration lock");
        for row in &previous.rows {
            let id = row.row.program.id;
            if touched.contains(&id) {
                continue;
            }
            if let Some(rule) = previous.rules.get(&id) {
                snapshot.rules.insert(id, rule.clone());
            }
            if let Some(review) = previous.reviews.get(&id) {
                snapshot.reviews.insert(id, review.clone());
            }
            if let Some(list) = previous.overrides.get(&id) {
                snapshot.overrides.insert(id, list.clone());
            }
            if let Some(effect) = previous.applicant.get(&id) {
                snapshot.applicant.insert(id, *effect);
            }
            if let Some(h) = hydrated.get(&id) {
                snapshot
                    .hydration
                    .get_mut()
                    .expect("hydration lock")
                    .insert(id, h.clone());
            }
            snapshot.rows.push(row.clone());
        }
    }
    for (id, hash) in changes {
        let Some(hash) = hash else { continue };
        // Gone between the two reads (closed meanwhile).
        let Some(row) = fetched.remove(&id) else {
            continue;
        };
        snapshot.rows.push(Arc::new(SnapshotRow::of(row, hash)));
    }
    for rule in rules {
        snapshot.rules.insert(rule.program_id, Arc::new(rule));
    }
    for (id, facts) in reviews {
        snapshot.reviews.insert(id, Arc::new(facts));
    }
    for (id, list) in overrides {
        snapshot.overrides.insert(id, Arc::new(list));
    }
    snapshot.applicant.extend(applicant);
    // Catalogue order: LEAST(benefit_valid_until, deadline_at,
    // application_end_at) ASC NULLS LAST, id ASC (LEAST skips NULLs, as
    // `effective_deadline` does).
    snapshot.rows.sort_by(|a, b| {
        let (a, b) = (&a.row.program, &b.row.program);
        match (a.effective_deadline(), b.effective_deadline()) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        }
        .then_with(|| a.id.cmp(&b.id))
    });
    snapshot.index = snapshot
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.row.program.id, i))
        .collect();
    snapshot.copies = mazimi_core::copies::find(
        &snapshot
            .rows
            .iter()
            .map(|r| mazimi_core::copies::Row::of(&r.row.program, r.row.university_id.as_deref()))
            .collect::<Vec<_>>(),
    );
    snapshot.younger = younger_children(&snapshot.rows, &snapshot.copies);
    Ok(snapshot)
}

/// Two sources of one programme code its children apart: one the age of every
/// child it may reach (a hearing aid to 12), the other those it is for
/// (영유아). The younger age holds for both.
pub(crate) fn younger_children(
    rows: &[Arc<SnapshotRow>],
    copies: &HashMap<Uuid, usize>,
) -> HashMap<Uuid, mazimi_core::special_group::Marks> {
    let coded = || {
        rows.iter().filter_map(|row| {
            let id = row.row.program.id;
            Some((id, row, *copies.get(&id)?, row.marks.child_until()?))
        })
    };
    let mut youngest: HashMap<usize, i32> = HashMap::new();
    for (_, _, programme, until) in coded() {
        let age = youngest.entry(programme).or_insert(until);
        *age = until.min(*age);
    }
    coded()
        .filter(|(_, _, programme, until)| youngest[programme] < *until)
        .map(|(id, row, programme, _)| (id, row.marks.for_children_until(youngest[&programme])))
        .collect()
}

/// The longest a cached list is served.
pub(crate) const RESULT_MAX_AGE: chrono::TimeDelta = chrono::TimeDelta::minutes(10);

/// What a list request is keyed on besides the snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ResultKey {
    /// Hash of the request text: the normalized profile, its resolved school
    /// and the request (scope, requested targets, assumed fields, section
    /// flag). A hit also compares the whole text.
    pub request: u64,
    pub generation: u64,
    pub day: NaiveDate,
}

impl ResultKey {
    pub(crate) fn new(request: &str, generation: u64, day: NaiveDate) -> Self {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        request.hash(&mut hasher);
        Self {
            request: hasher.finish(),
            generation,
            day,
        }
    }
}

/// The estimated memory a cached value holds.
pub(crate) trait Weight {
    fn weight(&self) -> usize;
}

struct Entry<T> {
    request: String,
    valid_until: DateTime<Utc>,
    value: Arc<T>,
    weight: usize,
    used: u64,
}

struct Entries<T> {
    map: HashMap<ResultKey, Entry<T>>,
    bytes: usize,
    clock: u64,
    /// The newest generation stored: a list of an older one (a request that
    /// started before a rebuild) is never stored.
    newest: u64,
}

/// Lists computed for a key, each valid until its `valid_until`; least
/// recently used first out when an entry or byte bound is reached.
pub(crate) struct ResultCache<T> {
    entries: Mutex<Entries<T>>,
}

impl<T: Weight> ResultCache<T> {
    pub(crate) fn new() -> Self {
        Self {
            entries: Mutex::new(Entries {
                map: HashMap::new(),
                bytes: 0,
                clock: 0,
                newest: 0,
            }),
        }
    }

    pub(crate) fn get(&self, key: &ResultKey, request: &str, now: DateTime<Utc>) -> Option<Arc<T>> {
        let mut entries = self.entries.lock().expect("result cache lock");
        entries.clock += 1;
        let clock = entries.clock;
        let entry = entries.map.get_mut(key)?;
        if entry.request != request || now >= entry.valid_until {
            return None;
        }
        entry.used = clock;
        Some(entry.value.clone())
    }

    pub(crate) fn put(
        &self,
        key: ResultKey,
        request: String,
        valid_until: DateTime<Utc>,
        value: Arc<T>,
    ) {
        let config = CacheConfig::current();
        self.put_bounded(
            key,
            request,
            valid_until,
            value,
            config.result_entries,
            config.result_bytes,
        );
    }

    pub(crate) fn put_bounded(
        &self,
        key: ResultKey,
        request: String,
        valid_until: DateTime<Utc>,
        value: Arc<T>,
        max_entries: usize,
        max_bytes: usize,
    ) {
        let weight = value.weight() + request.len();
        if max_entries == 0 || weight > max_bytes {
            return;
        }
        let mut entries = self.entries.lock().expect("result cache lock");
        if key.generation < entries.newest {
            return;
        }
        entries.newest = key.generation;
        if let Some(old) = entries.map.remove(&key) {
            entries.bytes -= old.weight;
        }
        // An older generation's lists are never read again.
        let stale: Vec<ResultKey> = entries
            .map
            .keys()
            .filter(|k| k.generation < key.generation)
            .copied()
            .collect();
        for k in stale {
            let old = entries.map.remove(&k).expect("listed key");
            entries.bytes -= old.weight;
        }
        while entries.map.len() >= max_entries || entries.bytes + weight > max_bytes {
            let Some(oldest) = entries
                .map
                .iter()
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| *k)
            else {
                break;
            };
            let old = entries.map.remove(&oldest).expect("oldest key");
            entries.bytes -= old.weight;
        }
        entries.clock += 1;
        let used = entries.clock;
        entries.bytes += weight;
        entries.map.insert(
            key,
            Entry {
                request,
                valid_until,
                value,
                weight,
                used,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table the check reads and [`INPUTS`] does not name would change
    /// unseen until the next [`HEARTBEAT`].
    #[tokio::test]
    async fn the_write_count_covers_every_table_the_check_reads() {
        fn relations(plan: &serde_json::Value, found: &mut std::collections::BTreeSet<String>) {
            match plan {
                serde_json::Value::Object(node) => {
                    if let Some(name) = node.get("Relation Name").and_then(|v| v.as_str()) {
                        found.insert(name.to_owned());
                    }
                    node.values().for_each(|v| relations(v, found));
                }
                serde_json::Value::Array(list) => list.iter().for_each(|v| relations(v, found)),
                _ => {}
            }
        }
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        let plan: serde_json::Value =
            sqlx::query_scalar(&format!("EXPLAIN (FORMAT JSON) {}", changes_sql()))
                .bind(Vec::<Uuid>::new())
                .bind(Vec::<String>::new())
                .fetch_one(&pool)
                .await
                .unwrap();
        let mut found = std::collections::BTreeSet::new();
        relations(&plan, &mut found);
        assert_eq!(found.iter().map(String::as_str).collect::<Vec<_>>(), INPUTS);
    }

    /// Rows are read once and then only when their hash changes: a column
    /// read here that the hash does not cover would stay old. The statements
    /// are the ones [`rebuild`] really sends.
    #[tokio::test]
    async fn the_hash_covers_every_column_a_rebuild_reads() {
        #[derive(Clone, Default)]
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, text: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(text);
                Ok(text.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        // `cat` without the clock, which `SnapshotRow::of` takes out, and
        // these tables whole.
        assert!(ROW_HASH_SQL.contains("(to_jsonb(cat) - 'last_synced_at' - 'updated_at')::text"));
        let whole = [
            "eligibility_rules",
            "program_applicant_reviews",
            "program_condition_reviews",
        ];
        for (table, row) in whole.into_iter().zip(["e", "a", "r"]) {
            let read = format!("(SELECT {row}::text FROM {table} {row} ");
            assert!(ROW_HASH_SQL.contains(&read), "{table}");
        }

        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let mut connection = <sqlx::PgConnection as sqlx::Connection>::connect(&url)
            .await
            .unwrap();
        let log = Log::default();
        let writer = log.clone();
        let capture = tracing_subscriber::fmt()
            .json()
            .with_env_filter("sqlx::query=debug")
            .with_writer(move || writer.clone())
            .finish();
        {
            let _capture = tracing::subscriber::set_default(capture);
            let changes = vec![(Uuid::new_v4(), Some(String::new()))];
            rebuild(&mut connection, None, changes).await.unwrap();
        }
        let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        let mut read = std::collections::BTreeSet::new();
        for line in log.lines() {
            let line: serde_json::Value = serde_json::from_str(line).unwrap();
            let text = |field: &str| line["fields"][field].as_str().unwrap_or("").to_owned();
            let mut sql = text("db.statement");
            if sql.trim().is_empty() {
                sql = text("summary");
            }
            // What is in the hash as it stands.
            sql = sql.replace(super::super::recommendations::catalogue_columns(), "1");
            for alias in ["", "p."] {
                let hashed = mazimi_core::condition_review::hashed_projection_sql(alias);
                sql = sql.replace(&hashed, "NULL::jsonb");
            }
            let sql = sql.replace("$1", "(NULL::uuid[])");
            // A view knows the columns it depends on.
            sqlx::raw_sql(&format!(
                "CREATE OR REPLACE TEMP VIEW reads AS SELECT 1 AS one FROM ({sql}) AS q"
            ))
            .execute(&mut connection)
            .await
            .unwrap_or_else(|error| panic!("{error}: {sql}"));
            let columns: Vec<(String, String)> = sqlx::query_as(
                "SELECT DISTINCT c.relname::text, a.attname::text FROM pg_rewrite r \
                   JOIN pg_depend d ON d.classid = 'pg_rewrite'::regclass AND d.objid = r.oid \
                    AND d.refclassid = 'pg_class'::regclass \
                   JOIN pg_class c ON c.oid = d.refobjid AND c.oid <> r.ev_class \
                   JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = d.refobjsubid \
                  WHERE r.ev_class = 'reads'::regclass AND d.refobjsubid > 0",
            )
            .fetch_all(&mut connection)
            .await
            .unwrap();
            read.extend(columns);
        }
        read.retain(|(table, _)| !whole.contains(&table.as_str()));
        let key = |view: &str, column: &str| (view.to_owned(), column.to_owned());
        let expected = ["catalogue_programs", "current_programs"]
            .into_iter()
            .flat_map(|view| ["id", "source_id", "source_type"].map(|column| key(view, column)))
            .collect();
        assert_eq!(read, expected, "read by a rebuild, but not in ROW_HASH_SQL");
    }

    struct Sized(usize);
    impl Weight for Sized {
        fn weight(&self) -> usize {
            self.0
        }
    }

    #[test]
    fn the_result_cache_is_bounded_least_recently_used_first_and_compares_the_whole_key() {
        let cache = ResultCache::<Sized>::new();
        let now = Utc::now();
        let later = now + RESULT_MAX_AGE;
        let day = now.date_naive();
        let key = |r: &str| ResultKey::new(r, 1, day);
        let put = |r: &str, w: usize| {
            cache.put_bounded(key(r), r.into(), later, Arc::new(Sized(w)), 3, 1000)
        };
        put("a", 100);
        put("b", 100);
        put("c", 100);
        assert!(cache.get(&key("a"), "a", now).is_some(), "a is used again");
        put("d", 100);
        assert!(
            cache.get(&key("b"), "b", now).is_none(),
            "b was the least recently used"
        );
        assert!(cache.get(&key("a"), "a", now).is_some());
        assert!(cache.get(&key("c"), "c", now).is_some());
        // The byte budget: a 700-byte list pushes out what it must, no more.
        put("e", 700);
        assert!(cache.get(&key("e"), "e", now).is_some());
        assert!(cache.get(&key("d"), "d", now).is_none());
        assert!(cache.get(&key("c"), "c", now).is_some());
        // A list over the whole budget is not kept.
        put("huge", 5000);
        assert!(cache.get(&key("huge"), "huge", now).is_none());
        // Same hash slot, other text: no hit.
        assert!(cache.get(&key("c"), "c'", now).is_none());
        // Expired.
        assert!(cache.get(&key("c"), "c", later).is_none());
        // A new generation drops the old lists.
        cache.put_bounded(
            ResultKey::new("f", 2, day),
            "f".into(),
            later,
            Arc::new(Sized(1)),
            3,
            1000,
        );
        assert!(cache.get(&key("c"), "c", now).is_none());
        assert_eq!(cache.entries.lock().unwrap().map.len(), 1);
        assert_eq!(cache.entries.lock().unwrap().bytes, 2);
        // A late list of the older generation neither evicts nor is stored.
        put("late", 1);
        assert!(cache.get(&key("late"), "late", now).is_none());
        assert!(cache.get(&ResultKey::new("f", 2, day), "f", now).is_some());
    }
}
