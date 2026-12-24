//! The catalogue a recommendation list is decided over, read once per change
//! instead of once per request (audit 2026-12-09 #4: Supabase egress).
//!
//! A [`Snapshot`] holds every `current_programs` row with what the list reads
//! about it (decision columns, the audience class, the youth_fit tier, the
//! latest rule, condition and applicant reviews, code overrides). Its
//! *generation* is a digest the database computes over exactly those inputs,
//! row by row ([`ROW_HASH_SQL`]): a sync that rewrites identical values or
//! only a view counter changes nothing, an ingestion, review or rule change
//! changes the digest. A request reads the 32-byte digest (at most once per
//! [`CacheConfig::check_interval`]); only a changed digest reads the changed
//! rows' columns. A snapshot older than [`CacheConfig::max_age`] is rebuilt
//! whole, which bounds anything the digest does not cover (evidence).
//!
//! Members' results are cached per (profile, scope, request, generation,
//! Seoul day) until the earliest moment a row of the snapshot opens or
//! closes, and never longer than [`RESULT_MAX_AGE`] ([`ResultCache`]): a
//! profile change is a new key, an official condition change a new
//! generation. The cache is bounded by entries and by an estimated byte
//! budget and evicts the least recently used list first.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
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
    /// `RECOMMENDATION_CACHE_CHECK_SECS` (default 30; 0 checks the digest on
    /// every request): how long a snapshot is served before its digest is
    /// read again.
    pub check_interval: Duration,
    /// `RECOMMENDATION_CACHE_MAX_AGE_SECS` (default 1800): a snapshot is
    /// rebuilt whole after this long, whatever the digest says.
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
        // calls: every call reads the digest.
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
    /// When the row takes applications, read once.
    pub schedule: mazimi_core::intake::Schedule,
    /// The database's hash of every input of this row ([`ROW_HASH_SQL`]).
    pub hash: String,
}

impl SnapshotRow {
    fn of(mut row: CatalogueRow, hash: String) -> Self {
        let audience = audience::classify(&row.facts(None).audience);
        row.gate.drop_text();
        let schedule = mazimi_core::intake::Schedule::of(&row.program);
        Self {
            row,
            audience,
            schedule,
            hash,
        }
    }
}

/// Display text and citations of a listed row, read on first listing.
#[derive(Debug, Clone, Default)]
pub(crate) struct Hydration {
    pub application_method: Option<String>,
    pub submission_documents: Option<String>,
    pub screening_method: Option<String>,
    pub summary: Option<String>,
    pub evidence: Vec<CheckEvidence>,
}

/// The catalogue at one generation.
pub(crate) struct Snapshot {
    /// The digest of every row hash ([`DIGEST_SQL`]).
    pub digest: String,
    /// Increases with every rebuild in this process: the result cache key.
    pub generation: u64,
    /// Rows in catalogue order (earliest deadline first, then id), so ties
    /// of the ranking keep the order a full read gave.
    pub rows: Vec<Arc<SnapshotRow>>,
    pub index: HashMap<Uuid, usize>,
    /// The rows another source also publishes, by programme
    /// ([`mazimi_core::copies::find`]).
    pub copies: HashMap<Uuid, usize>,
    pub rules: HashMap<Uuid, Arc<EligibilityRule>>,
    pub reviews: HashMap<Uuid, Arc<ReviewFacts>>,
    pub overrides: HashMap<Uuid, Arc<Vec<CodeOverride>>>,
    pub applicant: HashMap<Uuid, ReviewEffect>,
    pub hydration: Mutex<HashMap<Uuid, Arc<Hydration>>>,
    built: Instant,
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
    current: RwLock<Option<(Arc<Snapshot>, Instant)>>,
    refresh: tokio::sync::Mutex<()>,
    generation: std::sync::atomic::AtomicU64,
}

static STATE: LazyLock<State> = LazyLock::new(|| State {
    current: RwLock::new(None),
    refresh: tokio::sync::Mutex::new(()),
    generation: std::sync::atomic::AtomicU64::new(0),
});

/// Every input of one catalogue row, hashed by the database (no row text
/// leaves it): the list's columns ([`super::recommendations::catalogue_columns`])
/// without the sync clock (`last_synced_at`, `updated_at`), the reviewed
/// text fields, the latest rule version and the row's condition and
/// applicant reviews. `cat` is the catalogue read with `review_text`.
const ROW_HASH_SQL: &str = "md5(concat_ws('|', \
     (to_jsonb(cat) - 'last_synced_at' - 'updated_at')::text, \
     (SELECT concat_ws(':', e.id, e.version, e.updated_at) FROM eligibility_rules e \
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

/// The generation digest: one row, 32 hex letters.
fn digest_sql() -> String {
    format!(
        "{cte} SELECT COALESCE(md5(string_agg(cat.id::text || {ROW_HASH_SQL}, ',' ORDER BY cat.id)), '') FROM cat",
        cte = catalogue_cte()
    )
}

/// The snapshot for this request, refreshed on `connection` when its
/// digest is due a check and changed.
pub(crate) async fn snapshot(
    connection: &mut sqlx::PgConnection,
) -> Result<Arc<Snapshot>, sqlx::Error> {
    let config = CacheConfig::current();
    if let Some(fresh) = fresh(config) {
        return Ok(fresh);
    }
    let _refresh = STATE.refresh.lock().await;
    if let Some(fresh) = fresh(config) {
        return Ok(fresh);
    }
    let previous = STATE
        .current
        .read()
        .expect("snapshot lock")
        .as_ref()
        .map(|(s, _)| s.clone())
        .filter(|s| s.built.elapsed() < config.max_age);
    let digest: String = sqlx::query_scalar(&digest_sql())
        .fetch_one(&mut *connection)
        .await?;
    if let Some(same) = previous.as_ref().filter(|p| p.digest == digest) {
        *STATE.current.write().expect("snapshot lock") = Some((same.clone(), Instant::now()));
        return Ok(same.clone());
    }
    let snapshot = Arc::new(rebuild(connection, previous.as_deref(), digest).await?);
    *STATE.current.write().expect("snapshot lock") = Some((snapshot.clone(), Instant::now()));
    Ok(snapshot)
}

/// The last snapshot, without waiting for a check: one that is due runs
/// behind the request. For the lists to browse, which are right without it
/// but for the viewer's own answers and must not wait for a rebuild. Before
/// the first snapshot of the process it waits up to `wait` for that one
/// (holding no connection), then gives `None`.
pub(crate) async fn at_hand(pool: &sqlx::PgPool, wait: Duration) -> Option<Arc<Snapshot>> {
    /// Held by the one check behind the requests.
    static BEHIND: LazyLock<Arc<tokio::sync::Mutex<()>>> = LazyLock::new(Arc::default);
    let config = CacheConfig::current();
    if let Some(fresh) = fresh(config) {
        return Some(fresh);
    }
    let read = |pool: sqlx::PgPool| async move {
        let mut connection = pool.acquire().await?;
        snapshot(&mut connection).await
    };
    let warn = |error: sqlx::Error| tracing::warn!(%error, "catalogue snapshot check failed");
    if config.check_interval.is_zero() {
        return read(pool.clone()).await.map_err(warn).ok();
    }
    if let Ok(only) = BEHIND.clone().try_lock_owned() {
        let pool = pool.clone();
        tokio::spawn(async move {
            let _only = only;
            let _ = read(pool).await.map_err(warn);
        });
    }
    let last = || {
        let current = STATE.current.read().expect("snapshot lock");
        current.as_ref().map(|(snapshot, _)| snapshot.clone())
    };
    if last().is_none() && !wait.is_zero() && !gave_up() {
        let _ = tokio::time::timeout(wait, BEHIND.lock()).await;
    }
    last()
}

/// How long a new process may take for its first snapshot before it counts as
/// ready without one. Below what a deploy waits for a healthy API (120 s in
/// `scripts/deploy.sh`; 60 s and five checks in `compose.yml`), so that a
/// deploy never fails on a slow catalogue.
const FIRST_SNAPSHOT_LIMIT: Duration = Duration::from_secs(45);

/// When [`warm`] began; unset where every request reads the snapshot.
static BEGAN: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

/// Read the first snapshot before the first request asks for it, again after
/// a failure until there is one.
pub(crate) fn warm(pool: sqlx::PgPool) {
    if CacheConfig::current().check_interval.is_zero() {
        return;
    }
    BEGAN.get_or_init(Instant::now);
    tokio::spawn(async move {
        while !pool.is_closed() && at_hand(&pool, FIRST_SNAPSHOT_LIMIT).await.is_none() {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    });
}

/// Whether the lists can be served by the viewer's own answers, or have
/// waited for it long enough.
pub(crate) fn serves_lists() -> bool {
    BEGAN.get().is_none() || STATE.current.read().expect("snapshot lock").is_some() || gave_up()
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

/// The current snapshot when its digest was checked within the interval.
fn fresh(config: &CacheConfig) -> Option<Arc<Snapshot>> {
    let current = STATE.current.read().expect("snapshot lock");
    let (snapshot, checked) = current.as_ref()?;
    (!config.check_interval.is_zero()
        && checked.elapsed() < config.check_interval
        && snapshot.built.elapsed() < config.max_age)
        .then(|| snapshot.clone())
}

/// A snapshot at `digest`: rows whose hash is unchanged are kept from
/// `previous`, the others (and every row without `previous`) are read.
async fn rebuild(
    connection: &mut sqlx::PgConnection,
    previous: Option<&Snapshot>,
    digest: String,
) -> Result<Snapshot, sqlx::Error> {
    let hashes: Vec<(Uuid, String)> = sqlx::query_as(&format!(
        "{cte} SELECT cat.id, {ROW_HASH_SQL} FROM cat",
        cte = catalogue_cte()
    ))
    .fetch_all(&mut *connection)
    .await?;
    let kept = |id: &Uuid, hash: &str| {
        previous
            .and_then(|p| p.index.get(id).map(|&i| &p.rows[i]))
            .filter(|row| row.hash == hash)
    };
    let changed: Vec<Uuid> = hashes
        .iter()
        .filter(|(id, hash)| kept(id, hash).is_none())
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
        digest,
        generation: STATE
            .generation
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            + 1,
        rows: Vec::with_capacity(hashes.len()),
        index: HashMap::with_capacity(hashes.len()),
        copies: HashMap::new(),
        rules: HashMap::new(),
        reviews: HashMap::new(),
        overrides: HashMap::new(),
        applicant: HashMap::new(),
        hydration: Mutex::new(HashMap::new()),
        built: previous.map_or_else(Instant::now, |p| p.built),
    };
    for (id, hash) in hashes {
        if let Some(row) = kept(&id, &hash) {
            let previous = previous.expect("kept rows come from it");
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
            if let Some(h) = previous.hydration.lock().expect("hydration lock").get(&id) {
                snapshot
                    .hydration
                    .get_mut()
                    .expect("hydration lock")
                    .insert(id, h.clone());
            }
            snapshot.rows.push(row.clone());
            continue;
        }
        // Gone between the two reads (closed meanwhile): the next digest
        // check reads the catalogue again.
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
    Ok(snapshot)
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

    fn put_bounded(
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
