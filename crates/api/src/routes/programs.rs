use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use mazimi_core::categories::{self, Categories, CategoryRow};
use mazimi_core::corporate_categories;
use mazimi_core::models::{Place, Program};
use mazimi_core::structural::DistrictFilter;
use mazimi_core::youth_fit;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::limits::{Client, SearchShare};
use crate::services::candidates::{self, Candidate, CANDIDATES};
use crate::services::catalogue_search::{self, Search};
use crate::services::public_cache;
use crate::services::standing::{Asked, Mix, Standing};

// ── Query parameters ────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Deserialize)]
/// Every field is part of a guest's cache key by its `Debug` form.
pub struct ProgramQuery {
    /// Search text ([`crate::services::catalogue_search`]): every
    /// whitespace-separated term must occur in the title, provider or
    /// summary; a term that names a place limits the list to that place
    /// instead of `region`. A search is ordered by how well a row matches
    /// ([`search_order`]) whatever `sort` says. Blank = no search.
    pub q: Option<String>,
    /// Filter by program_type: policy | welfare | scholarship
    pub category: Option<String>,
    /// Backwards-compatible alias used by the web/mobile clients.
    pub program_type: Option<String>,
    /// Filter by benefit provider origin (corporate, government, etc.).
    pub provider_kind: Option<String>,
    /// The detail page's "other benefits" list. Explore retains category chips.
    pub brand_id: Option<Uuid>,
    /// Filter by region (matched against regions TEXT[])
    pub region: Option<String>,
    /// With `region`: the viewer's 시·군·구 code. Rows limited to other
    /// districts of that sido are left out
    /// ([`mazimi_core::structural::DistrictFilter`]); sido-wide rows and rows
    /// whose districts are unknown stay. A value that is no current
    /// district of `region` filters nothing.
    pub district: Option<String>,
    /// Filter by program_status: active | upcoming | open (anything else
    /// is a 400).
    pub status: Option<String>,
    /// Sort order without `q`: deadline_asc (default) | deadline (rolling
    /// rows last, then by the week the row closes in) | benefit_desc.
    /// Within a week of `deadline` and within an amount of `benefit_desc`
    /// the more useful row is first ([`mazimi_core::usefulness`]).
    pub sort: Option<String>,
    /// Only rows whose deadline's Korean date is within this many days of
    /// today (D-0 … D-N, 0–31).
    pub closing_within: Option<i64>,
    /// Provider tab: policy | scholarship | corporate (or 정책 | 장학금 |
    /// 기업혜택), matched against every tab a row is listed under.
    pub provider: Option<String>,
    /// Field tab: housing | living | education | welfare | finance |
    /// employment (or the Korean labels).
    pub field: Option<String>,
    /// 기업혜택 browsing chip ([`mazimi_core::corporate_categories`]): a code
    /// or its Korean label. Limits the list to the corporate tab.
    pub corporate_category: Option<String>,
    /// 탐색 소득 구간 (Figma 34065:3334): a 기준 중위소득 band code
    /// ([`mazimi_core::income::MEDIAN_BANDS`]); only rows that flag it.
    pub income_band: Option<String>,
    /// Page number (1-based, default 1)
    pub page: Option<i64>,
    /// Items per page (default 20, max 100)
    pub per_page: Option<i64>,
}

// ── Detail response ─────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct EligibilityRule {
    pub id: Uuid,
    pub rule_json: serde_json::Value,
    pub hard_filter_json: Option<serde_json::Value>,
    pub explain_json: Option<serde_json::Value>,
    pub version: i32,
}

/// A required document as the detail page lists it
/// ([`crate::services::required_documents`], the one source).
pub use crate::services::required_documents::RequiredDocument as ProgramDocument;

#[derive(Debug, Serialize)]
pub struct ProgramDetail {
    #[serde(flatten)]
    pub program: Program,
    /// `title` for display ([`mazimi_core::title_display`]).
    pub title_display: String,
    /// Earliest of `deadline_at`, `application_end_at` and
    /// `benefit_valid_until`; the same value recommendation cards and the
    /// dashboard order by.
    pub effective_deadline: Option<chrono::DateTime<chrono::Utc>>,
    /// Korean calendar date of `effective_deadline` (D-day basis).
    pub deadline_date: Option<chrono::NaiveDate>,
    pub eligibility_rules: Vec<EligibilityRule>,
    pub required_documents: Vec<ProgramDocument>,
    /// `※` notes of the documents text, then the notice's words about papers
    /// that are not to be submitted.
    pub required_document_notes: Vec<String>,
    /// No document rows, and two places of the notice agree that nothing
    /// is to be submitted ([`crate::services::required_documents`]):
    /// the app says "공고상 별도 제출 서류 없음" instead of the unknown copy.
    pub no_documents_required: bool,
    pub brands: Vec<ProgramBrandSummary>,
    pub application_policy: crate::services::application_policy::ApplicationPolicy,
    /// 신청 방법: contact, channel and period lines and the notice's own
    /// procedure steps ([`crate::services::application_procedure::derive`]).
    pub application_procedure: crate::services::application_procedure::ApplicationProcedure,
    /// 신청 진행 단계 for a guest. A signed-in viewer's own stages come from
    /// `GET /api/v1/programs/{id}/progress` (private, never in this cacheable payload).
    pub application_progress: Vec<mazimi_core::application_procedure::StageView>,
    pub benefit_conditions: Option<String>,
    /// `benefit_conditions` cleaned for display.
    pub benefit_conditions_display: Option<String>,
    pub benefit_conditions_lines: Vec<String>,
    #[serde(flatten)]
    pub summary: SummaryDisplay,
    /// Citations for the age, region, enrollment, hard-rule, window and
    /// document facts above, tagged by `check`. Omitted when none exist.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<mazimi_core::models::CheckEvidence>,
    #[serde(flatten)]
    pub youth_fit: YouthFit,
    #[serde(flatten)]
    pub categories: Categories,
}

/// The summary cleaned for display ([`mazimi_core::display_text`]); the
/// stored `summary` is served unchanged next to it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct SummaryDisplay {
    pub summary_display: Option<String>,
    pub summary_lines: Vec<String>,
}

impl SummaryDisplay {
    fn of(summary: Option<&str>) -> Self {
        let text = mazimi_core::display_text::normalize(summary);
        Self {
            summary_display: text.display,
            summary_lines: text.lines,
        }
    }
}

/// The stored youth_fit verdict of a programme (`None` = not computed yet)
/// and, for a demoted one, its neutral card label.
#[derive(Debug, Clone, Default, Serialize)]
pub struct YouthFit {
    pub youth_fit: Option<&'static str>,
    pub youth_fit_label: Option<&'static str>,
}

impl YouthFit {
    fn of(stored: Option<&str>) -> Self {
        let verdict = stored.and_then(youth_fit::Verdict::parse);
        Self {
            youth_fit: verdict.map(youth_fit::Verdict::as_str),
            youth_fit_label: verdict.and_then(youth_fit::Verdict::label),
        }
    }
}

/// The stored verdict of one programme (a reviewed verdict wins).
const YOUTH_FIT_SQL: &str = "(SELECT COALESCE(yf.reviewed_verdict, yf.verdict) \
     FROM program_youth_fit yf WHERE yf.program_id = programs.id)";

/// One catalogue list row.
#[derive(Debug, Serialize)]
pub struct ProgramListItem {
    #[serde(flatten)]
    pub program: Program,
    /// `title` for display ([`mazimi_core::title_display`]).
    pub title_display: String,
    /// Earliest of the three deadline columns, as on the detail page.
    pub effective_deadline: Option<chrono::DateTime<chrono::Utc>>,
    /// Korean calendar date of `effective_deadline` (D-day basis).
    pub deadline_date: Option<chrono::NaiveDate>,
    #[serde(flatten)]
    pub youth_fit: YouthFit,
    #[serde(flatten)]
    pub categories: Categories,
    #[serde(flatten)]
    pub summary: SummaryDisplay,
}

#[derive(sqlx::FromRow)]
struct ListRow {
    #[sqlx(flatten)]
    program: Program,
    youth_fit: Option<String>,
    #[sqlx(flatten)]
    categories: CategoryRow,
    /// Rows the filter matches (`count(*) OVER ()`): the total, read in the
    /// same scan as the page.
    total_rows: i64,
}

/// Every column of `programs` the API serializes, for handlers that read
/// from the `current_programs` view and must not leak provenance columns
/// through `SELECT *` in the future.
pub(crate) const PROGRAM_COLUMNS: &str =
    "id, program_type, source_type, source_id, title, summary, \
     provider_name, official_url, program_status, application_start_at, \
     application_end_at, benefit_amount_monthly, benefit_amount_semester, \
     benefit_amount_once, region_scope, school_scope, tags, raw_payload, \
     normalized_payload, min_age, max_age, regions, deadline_at, benefit_valid_until, is_active, \
     last_synced_at, created_at, updated_at, \
     company_name, company_logo_url, benefit_category, provider_kind, application_steps, \
     application_method, submission_documents, screening_method, region_districts, \
     eligibility_condition, age_basis";

/// [`PROGRAM_COLUMNS`] for a list page: the payload columns, which the
/// list never serializes, are not fetched wholesale (audit L7). Use only
/// the scholarship intake key to apply the reviewed applicant deadline, and
/// the scope note the shown regions depend on ([`Program::shown_regions`]).
static LIST_COLUMNS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    PROGRAM_COLUMNS.replacen(
        "raw_payload, normalized_payload,",
        "CASE WHEN source_type='scholarship' THEN jsonb_build_object( \
         '운영기관명',raw_payload->'운영기관명','상품명',raw_payload->'상품명', \
         '모집시작일',raw_payload->'모집시작일','모집종료일',raw_payload->'모집종료일') END AS raw_payload, \
         jsonb_build_object('scope_note',normalized_payload->'scope_note') AS normalized_payload,",
        1,
    )
});

/// Assemble the detail payload around an already loaded program row. The
/// public detail and the admin detail differ only in how they select the row
/// (view with visibility filter vs. raw table), so the sub-queries live here
/// once.
pub(crate) async fn load_program_detail(
    pool: &PgPool,
    mut program: Program,
) -> Result<ProgramDetail, sqlx::Error> {
    let id = program.id;
    let eligibility_rules = sqlx::query_as::<
        _,
        (
            Uuid,
            serde_json::Value,
            Option<serde_json::Value>,
            Option<serde_json::Value>,
            i32,
        ),
    >(
        "SELECT id, rule_json, hard_filter_json, explain_json, version \
         FROM eligibility_rules \
         WHERE program_id = $1 \
         ORDER BY version DESC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(
        |(eid, rule_json, hard_filter_json, explain_json, version)| EligibilityRule {
            id: eid,
            rule_json,
            hard_filter_json,
            explain_json,
            version,
        },
    )
    .collect::<Vec<_>>();

    let brands = sqlx::query_as::<_, (Uuid, String, Option<String>, Option<String>, String, bool)>(
        "SELECT b.id, b.name, b.company_name, b.logo_url, \
                pb.relationship_type, pb.is_primary \
         FROM program_brands pb \
         JOIN brands b ON b.id = pb.brand_id \
         WHERE pb.program_id = $1 AND b.is_active = true \
         ORDER BY pb.is_primary DESC, b.discovery_priority DESC, b.name ASC",
    )
    .bind(id)
    .fetch_all(pool)
    .await?
    .into_iter()
    .map(
        |(id, name, company_name, logo_url, relationship_type, is_primary)| ProgramBrandSummary {
            id,
            name,
            company_name,
            logo_url,
            relationship_type,
            is_primary,
        },
    )
    .collect::<Vec<_>>();

    let mut connection = pool.acquire().await?;
    let documents = crate::services::required_documents::load(&mut connection, &program).await?;
    let resources = crate::services::application_resources::load(&mut connection, &program).await?;
    let hard_filter = eligibility_rules
        .first()
        .and_then(|rule| rule.hard_filter_json.as_ref());
    let evidence = crate::services::evidence::load(&mut connection, &[(&program, hard_filter)])
        .await?
        .remove(&id)
        .unwrap_or_default();
    let youth_fit = sqlx::query_scalar::<_, Option<String>>(&format!(
        "SELECT {YOUTH_FIT_SQL} FROM programs WHERE programs.id = $1"
    ))
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?
    .flatten();
    let benefit_conditions = program
        .normalized_payload
        .as_ref()
        .and_then(|v| v.get("conditions"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let (detail_summary, benefit_conditions) =
        crate::services::program_content::details(&program, benefit_conditions.as_deref());
    let condition_lines =
        crate::services::program_content::condition_lines(&program, benefit_conditions.as_deref());
    crate::services::program_content::apply_guide(&mut program);
    let categories = sqlx::query_as::<_, CategoryRow>(&format!(
        "SELECT {} FROM programs WHERE programs.id = $1",
        categories::columns_sql("programs")
    ))
    .bind(id)
    .fetch_optional(&mut *connection)
    .await?
    .unwrap_or_default();
    let application_policy =
        crate::services::application_policy::with_resources(&program, resources);
    let application_procedure =
        crate::services::application_procedure::derive(&program, &application_policy);
    // An unconfirmed "해당없음" is not served: installed apps print this text
    // when the list is empty and the flag is off, which would still deny
    // documents.
    let unfilled = mazimi_core::documents::states_none(program.submission_documents.as_deref());
    if unfilled && !documents.none_required {
        program.submission_documents = None;
    }
    let required_document_notes = documents.all_notes();
    crate::services::program_content::show_source_texts(&mut program);
    Ok(ProgramDetail {
        application_procedure,
        application_progress: crate::services::application_procedure::guest_stages(),
        title_display: mazimi_core::title_display::title_display(&program.title),
        categories: categories.into(),
        youth_fit: YouthFit::of(youth_fit.as_deref()),
        effective_deadline: program.effective_deadline(),
        deadline_date: program.deadline_date(),
        summary: SummaryDisplay::of(detail_summary.as_deref()),
        benefit_conditions_display: (!condition_lines.is_empty())
            .then(|| condition_lines.join("\n")),
        benefit_conditions_lines: condition_lines,
        benefit_conditions,
        application_policy,
        program,
        eligibility_rules,
        no_documents_required: documents.none_required,
        required_documents: documents.items,
        required_document_notes,
        brands,
        evidence,
    })
}

#[derive(Debug, Serialize)]
pub struct ProgramBrandSummary {
    pub id: Uuid,
    pub name: String,
    pub company_name: Option<String>,
    pub logo_url: Option<String>,
    pub relationship_type: String,
    pub is_primary: bool,
}

// ── Paginated list response ──────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct ProgramListResponse {
    pub items: Vec<ProgramListItem>,
    pub total: i64,
    pub page: i64,
    pub per_page: i64,
    pub has_next: bool,
}

// ── Helpers ─────────────────────────────────────────────────────────────────

fn db_error(e: sqlx::Error) -> (StatusCode, Json<Value>) {
    crate::errors::internal_error(e)
}

/// The viewer of a public list and where its rows stand for them, under the
/// region (or the place a search names), district and income band asked for.
async fn viewer_standing(
    pool: &PgPool,
    secret: &crate::JwtSecret,
    headers: &HeaderMap,
    params: &ProgramQuery,
    search: Option<&Search>,
) -> Standing {
    let place = search.and_then(|search| search.place.as_ref());
    let region = params
        .region
        .as_deref()
        .and_then(|v| crate::services::profile_validation::region_code(v).ok());
    let asked = match place {
        Some(place) => Asked {
            region: Some(place.region),
            district: place.district.as_deref(),
            ..Asked::default()
        },
        None => Asked {
            region,
            district: region.and(params.district.as_deref()),
            ..Asked::default()
        },
    };
    Standing::of(
        pool,
        secret,
        headers,
        Asked {
            income_band: params
                .income_band
                .as_deref()
                .and_then(mazimi_core::income::median_band),
            ..asked
        },
    )
    .await
}

/// The response headers of a list that depends on the viewer's token.
pub(crate) fn viewer_headers(viewer: Option<Uuid>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        axum::http::header::VARY,
        axum::http::HeaderValue::from_static("Authorization"),
    );
    if viewer.is_some() {
        headers.insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("private, no-store"),
        );
    }
    headers
}

/// The turns at reading the whole catalogue, for the client of a request.
struct Turns {
    searches: SearchShare,
    client: Client,
}

impl Turns {
    async fn enter(
        &self,
        text: Option<&str>,
    ) -> Result<crate::fair_queue::Turn, (StatusCode, Json<Value>)> {
        self.searches.enter(self.client, text).await
    }
}

/// The response `load` computes. A guest's is the same for every guest with
/// the same `request` and may be up to a minute old
/// ([`crate::services::public_cache`]); a signed-in viewer's is always
/// computed for them.
///
/// `turn`: whose turn to take for the whole of it, and the text searched for.
async fn viewer_response<T: Serialize>(
    turn: Option<(&Turns, Option<&str>)>,
    viewer: Option<Uuid>,
    request: String,
    load: impl std::future::Future<Output = Result<T, (StatusCode, Json<Value>)>>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let body = async {
        // Before the first query: a search that cannot run costs none.
        let _turn = match turn {
            Some((turns, text)) => Some(turns.enter(text).await?),
            None => None,
        };
        let answer = load.await?;
        serde_json::to_vec(&answer)
            .map(Bytes::from)
            .map_err(crate::errors::internal_error)
    };
    let body = match viewer {
        Some(_) => body.await?,
        None => (*public_cache::ANSWERS.serve(request, body).await?).clone(),
    };
    let json = [(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/json"),
    )];
    Ok((viewer_headers(viewer), json, body).into_response())
}

// ── GET /api/v1/programs/corporate-categories ────────────────────────────────

#[derive(Debug, Serialize)]
pub struct CorporateCategoryCount {
    pub code: &'static str,
    pub label: &'static str,
    pub count: i64,
}

#[derive(Debug, Serialize)]
pub struct CorporateCategoryCounts {
    /// Chip order; categories with no visible programme are left out.
    pub items: Vec<CorporateCategoryCount>,
    /// Visible programmes of the 기업혜택 tab (the 전체 chip), including rows
    /// whose chip is not stored yet.
    pub total: i64,
}

/// Visible programmes per 기업혜택 chip, under the same `q`, `status`,
/// `region` (and every other list filter) the list gets: a chip's count is
/// the total `GET /api/v1/programs` answers with that `corporate_category`
/// and the same filters. `corporate_category` itself, paging and sort are
/// ignored.
pub async fn corporate_category_counts(
    State(pool): State<PgPool>,
    State(secret): State<crate::JwtSecret>,
    State(searches): State<SearchShare>,
    Extension(client): Extension<Client>,
    headers: HeaderMap,
    Query(params): Query<ProgramQuery>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let viewer = crate::auth::bearer_user(&headers, &secret.0);
    let request = format!("corporate-categories {params:?}");
    let turns = Turns { searches, client };
    viewer_response(
        Some((&turns, params.q.as_deref())),
        viewer,
        request,
        category_counts(&pool, &secret, &headers, &params),
    )
    .await
}

async fn category_counts(
    pool: &PgPool,
    secret: &crate::JwtSecret,
    headers: &HeaderMap,
    params: &ProgramQuery,
) -> Result<CorporateCategoryCounts, (StatusCode, Json<Value>)> {
    let search = catalogue_search::read(
        pool,
        params.q.as_deref(),
        params.region.as_deref(),
        params.district.as_deref(),
    )
    .await
    .map_err(db_error)?;
    let standing = viewer_standing(pool, secret, headers, params, search.as_ref()).await;
    let filter = list_filter(params, search.as_ref(), &standing, false)?;
    // The stored chip (mazimi_core::corporate_categories::refresh). A row not
    // filled yet (NULL) has no chip but is in 전체, as in the list.
    let sql = format!(
        "SELECT programs.browse_category AS code, {ROWS_SQL} AS n \
         FROM catalogue_programs programs {COPIES_JOIN} {where_clause} AND {tab} \
         GROUP BY 1",
        where_clause = filter.where_clause,
        tab = categories::corporate_tab_sql("programs"),
    );
    let q = sqlx::query_as::<_, (Option<String>, i64)>(&sql).persistent(false);
    let mut rows = bind_all!(q, filter.binds)
        .fetch_all(pool)
        .await
        .map_err(db_error)?;
    let total = rows.iter().map(|(_, n)| n).sum();
    rows.sort_by_key(|(code, _)| corporate_categories::order(code.as_deref().unwrap_or("")));
    let items: Vec<CorporateCategoryCount> = rows
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .filter_map(|(code, count)| {
            let code = corporate_categories::parse(code.as_deref()?)?;
            Some(CorporateCategoryCount {
                code,
                label: corporate_categories::label(code)?,
                count,
            })
        })
        .collect();
    Ok(CorporateCategoryCounts { items, total })
}

/// One positional bind of [`ListFilter`].
#[derive(Debug)]
pub(crate) enum Bind {
    Text(String),
    Static(&'static str),
    Uuid(Uuid),
    Int(i32),
    Texts(Vec<String>),
    Uuids(Vec<Uuid>),
}

/// Bind `binds` in order to a sqlx query (`query`, `query_as` or
/// `query_scalar`).
macro_rules! bind_all {
    ($query:expr, $binds:expr) => {{
        let mut q = $query;
        for bind in $binds.iter() {
            q = match bind {
                Bind::Text(v) => q.bind(v.clone()),
                Bind::Static(v) => q.bind(*v),
                Bind::Uuid(v) => q.bind(*v),
                Bind::Int(v) => q.bind(*v),
                Bind::Texts(v) => q.bind(v.clone()),
                Bind::Uuids(v) => q.bind(v.clone()),
            };
        }
        q
    }};
}
pub(crate) use bind_all;

/// The validated filters of a catalogue list as one `WHERE` clause over
/// `catalogue_programs programs` and its binds. `$1` holds the search patterns when
/// there is a search ([`search_order`] reads it).
pub(crate) struct ListFilter {
    pub(crate) where_clause: String,
    pub(crate) binds: Vec<Bind>,
    order: ListOrder,
    /// What only the order reads, bound after `binds`.
    order_binds: Vec<Bind>,
    /// The rows for nearly everybody mixed into a member's list to browse.
    mix: Option<Mix>,
    /// SQL list: the copy of a programme with the lowest value is listed.
    copy_rank: String,
    /// Without a search: `where_clause` before what depends on the viewer,
    /// and how many of `binds` it has.
    shared: Option<(String, usize)>,
    by_region: bool,
}

/// How a list orders its rows; every field is SQL.
enum ListOrder {
    /// [`search_order`]: by the match.
    Search(String),
    Browse {
        /// The first keys of a guest's list: the rows left to check after all
        /// others; under a region filter the [`UNRESOLVED_REGION_SQL`] rows
        /// last.
        late: String,
    },
}

impl ListOrder {
    /// The `ORDER BY` list. A search is ordered by its match: no client
    /// offers another order while searching (the app hides the control and
    /// still sends `sort`).
    ///
    /// A member's list to browse is ordered by [`candidates::arrange`].
    fn sql(&self, sort: Option<&str>) -> String {
        match self {
            Self::Search(sql) => sql.clone(),
            Self::Browse { late } => {
                let (week, order) = browse_order(sort);
                let week = week.map(|week| format!("{week}, ")).unwrap_or_default();
                format!("{late}, {week}{order}")
            }
        }
    }
}

/// The chosen sort of a list to browse, as SQL. A member's [`Place`] comes
/// first and the sort orders the rows of one place. "마감 빠른 순" stays an
/// order of deadlines among the rows that fit the member's own conditions,
/// which come first with or without a date, and among the others; there the
/// place decides among the rows closing in the same week, the first part.
fn browse_order(sort: Option<&str>) -> (Option<String>, String) {
    match sort {
        Some("deadline") => (
            Some(format!("{UPCOMING_SQL} ASC, {}", &*DEADLINE_WEEK)),
            DEADLINE_ORDER.clone(),
        ),
        Some("benefit_desc") => (None, format!("{UPCOMING_SQL} ASC, {}", &*BENEFIT_ORDER)),
        // deadline_asc is the default
        _ => (
            None,
            format!(
                "{UPCOMING_SQL} ASC, LEAST(deadline_at, application_end_at, benefit_valid_until) ASC NULLS LAST, id ASC"
            ),
        ),
    }
}

/// Longest search text read (characters).
pub(crate) const SEARCH_CHARS: usize = 80;

/// Most search terms read; each costs one substring scan per row.
pub(crate) const SEARCH_TERMS: usize = 5;

/// The search text of a request, the one entry every search reads: at most
/// [`SEARCH_CHARS`], split on whitespace, a term another term contains
/// dropped (it adds nothing to "every term occurs"), at most
/// [`SEARCH_TERMS`] terms, joined by one space. `None` when blank (audit
/// L3: a blank search is no search). Bounds the work an anonymous request
/// can ask for (review B-M1).
pub(crate) fn search_text(q: Option<&str>) -> Option<String> {
    let text: String = q?.trim().chars().take(SEARCH_CHARS).collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut terms: Vec<&str> = Vec::new();
    for (i, word) in words.iter().enumerate() {
        let implied = words
            .iter()
            .enumerate()
            .any(|(j, other)| other.contains(word) && (other.len() > word.len() || j < i));
        if !implied && terms.len() < SEARCH_TERMS {
            terms.push(word);
        }
    }
    (!terms.is_empty()).then(|| terms.join(" "))
}

/// Marks a name is written with or without ("K-패스" / "K패스").
const MARKS: &str = "-·ㆍ・‧,.:/~&()[]（）［］<>「」『』";

/// Between the text of a row and its title without spaces.
const UNSPACED: char = '\u{1}';

/// `text` in lower case without [`MARKS`] and spaces, as the migration's
/// `program_search_texts` writes a title.
pub(crate) fn plain(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| !MARKS.contains(*c) && !c.is_whitespace())
        .collect()
}

/// The terms of a [`search_text`] as `LIKE` patterns over the texts of
/// `program_search_text` (`%`, `_` and `\` are literal). A term of four characters
/// or more may run over a space ("월세지원" finds "월세 지원"); a shorter one
/// must not: "부산대" is not "부산 대중교통".
pub(crate) fn search_patterns(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|term| {
            let term = term.to_lowercase();
            let mut pattern = String::from("%");
            for c in term.chars() {
                if matches!(c, '%' | '_' | '\\') {
                    pattern.push('\\');
                }
                pattern.push(c);
            }
            pattern.push('%');
            if term.chars().count() < 4 {
                pattern.push(UNSPACED);
                pattern.push('%');
            }
            pattern
        })
        .collect()
}

/// SQL predicate of the catalogue search (audit H2): every pattern of the
/// `text[]` bound at `param` ([`search_patterns`]) occurs somewhere in the
/// title, provider name or summary of the row `alias` (a substring, so
/// "월세" finds "청년월세 특별지원"). The one search the catalogue list, its
/// chip counts and the campus tab apply. Reads the stored text of the row
/// (`program_search_text`, kept by triggers). Binds nothing.
pub(crate) fn search_sql(param: &str, alias: &str) -> String {
    format!(
        "{alias}id IN (SELECT words.program_id FROM program_search_text words \
          WHERE words.body LIKE ALL({param}::text[]))"
    )
}

/// The open state of the row `programs`, the one place the lists read it
/// for their order: the shared intake phase ([`mazimi_core::intake`]) as 0
/// open or not known, 1 not begun or out of season, 2 ([`CLOSED`]) over.
const OPEN_STATE_SQL: &str = "(CASE programs.intake_phase WHEN 'closed' THEN 2 \
     WHEN 'upcoming' THEN 1 WHEN 'off_season' THEN 1 ELSE 0 END)";

/// Announced, not open yet: after the open rows of the same match.
const UPCOMING_SQL: &str = "(program_status = 'upcoming')";

/// [`OPEN_STATE_SQL`] of a row that is listed after every other.
const CLOSED: i32 = 2;

/// How a search orders its rows; every field is SQL or a parameter number.
struct Ranking<'a> {
    /// `text[]`: the query and its words without the place, as [`plain`].
    asked: usize,
    /// `uuid[]`: rows the query calls by a stored alias.
    named: Option<usize>,
    /// Rows for a group the viewer is not in: after everything else.
    outside: &'a str,
    /// Rows the viewer fails: after every other match but one by name.
    fails: &'a str,
    /// Rows a list to browse leaves out for the viewer.
    demoted: &'a str,
    /// With a named place: whether the row is of exactly that 시·군·구, and
    /// the distance of its area from the place.
    here: Option<&'a str>,
    area: Option<&'a str>,
    /// Under a region filter: [`UNRESOLVED_REGION_SQL`] rows come last.
    unresolved_last: bool,
}

/// The order of a search whose patterns are bound at `$1`, over the row and
/// its `program_search_text` as `texts`: rows for a group the viewer is not
/// in after everything; closed rows after all others, however well they
/// match; rows the viewer fails after the others, but for one called by its
/// name; under a region filter the rows whose region is open after those of
/// it; rows of a named 시·군·구; the whole title or a stored alias; how well
/// the row matches (the title, title and provider, the rest); rows demoted
/// for the viewer after the others; the named 시·도 before the country; open
/// intakes first; then the more useful row.
fn search_order(ranking: &Ranking) -> String {
    // "국가장학금(Ⅰ, Ⅱ유형)" is called 국가장학금.
    let whole = format!("(texts.title_names && ${}::text[])", ranking.asked);
    let named = ranking.named.map_or(String::new(), |p| {
        format!("WHEN programs.id = ANY(${p}) THEN 0 ")
    });
    let by_name = match ranking.named {
        Some(p) => format!("({whole} OR programs.id = ANY(${p}))"),
        None => whole.clone(),
    };
    // Of one name the nationwide programme first, unless a place is asked.
    let national = if ranking.area.is_none() {
        format!(
            "WHEN {whole} AND COALESCE(cardinality(regions), 0) IN (0, {}) THEN 0 ",
            mazimi_core::structural::SIDO_COUNT
        )
    } else {
        String::new()
    };
    let key = |sql: Option<&str>| sql.map(|sql| format!("{sql} ASC, ")).unwrap_or_default();
    format!(
        "({outside}) ASC, ({OPEN_STATE_SQL} = {CLOSED}) ASC, ({fails} AND NOT {by_name}) ASC, {unresolved}{here}CASE {named}{national}WHEN {whole} THEN 1 ELSE 2 END ASC, ({fails}) ASC, \
         CASE WHEN texts.title_text LIKE ALL($1::text[]) THEN 2 \
              WHEN concat_ws(chr(10), lower(programs.provider_name), texts.title_text) LIKE ALL($1::text[]) THEN 3 ELSE 4 END ASC, \
         (SELECT count(*) FROM unnest($1::text[]) AS term WHERE texts.title_text NOT LIKE term) ASC, \
         ({demoted}) ASC, {area}{OPEN_STATE_SQL} ASC, {usefulness} DESC, \
         LEAST(deadline_at, application_end_at, benefit_valid_until) ASC NULLS LAST, id ASC",
        outside = ranking.outside,
        unresolved = key(ranking.unresolved_last.then_some(UNRESOLVED_REGION_SQL)),
        here = key(ranking.here),
        fails = ranking.fails,
        demoted = ranking.demoted,
        area = key(ranking.area),
        usefulness = &*USEFULNESS_SCORE,
    )
}

/// Rows of `catalogue_programs` whose shown deadline is not over.
const UNEXPIRED_SQL: &str = "(LEAST(benefit_valid_until, deadline_at, application_end_at) IS NULL OR LEAST(benefit_valid_until, deadline_at, application_end_at) > now())";

/// `status` values the catalogue filters on.
const STATUSES: [&str; 3] = ["active", "upcoming", "open"];

/// The filters of `params`, with its `q` as [`catalogue_search::read`] read
/// it.
pub(crate) fn list_filter(
    params: &ProgramQuery,
    search: Option<&Search>,
    standing: &Standing,
    with_corporate_category: bool,
) -> Result<ListFilter, (StatusCode, Json<Value>)> {
    let category = params.category.as_ref().or(params.program_type.as_ref());
    // Audit L2: `closed` never matched (the view drops closed rows) and an
    // unknown value filtered nothing silently.
    let status = params
        .status
        .as_deref()
        .map(|v| {
            STATUSES
                .iter()
                .copied()
                .find(|s| *s == v.trim())
                .ok_or_else(|| {
                    crate::services::profile_validation::field_error(
                        "상태 값이 올바르지 않아요.",
                        "status",
                        "invalid_status",
                    )
                })
        })
        .transpose()?;
    let income_band = params
        .income_band
        .as_deref()
        .map(|v| {
            mazimi_core::income::median_band(v).ok_or_else(|| {
                crate::services::profile_validation::field_error(
                    "소득 구간 값이 올바르지 않아요.",
                    "income_band",
                    "invalid_income_band",
                )
            })
        })
        .transpose()?;
    let region = params
        .region
        .as_deref()
        .map(crate::services::profile_validation::region_code)
        .transpose()?;
    if params
        .closing_within
        .is_some_and(|days| !(0..=31).contains(&days))
    {
        return Err(crate::services::profile_validation::field_error(
            "마감 기간은 0~31일로 선택해 주세요.",
            "closing_within",
            "invalid_closing_within",
        ));
    }
    let invalid_category = |name: &'static str| {
        move || {
            crate::services::profile_validation::field_error(
                "분류를 다시 선택해 주세요.",
                name,
                "invalid_category",
            )
        }
    };
    let provider = params
        .provider
        .as_deref()
        .map(|v| categories::parse_provider(v).ok_or_else(invalid_category("provider")))
        .transpose()?;
    let field = params
        .field
        .as_deref()
        .map(|v| categories::parse_field(v).ok_or_else(invalid_category("field")))
        .transpose()?;
    let corporate_category = if with_corporate_category {
        params
            .corporate_category
            .as_deref()
            .map(|v| {
                corporate_categories::parse(v).ok_or_else(invalid_category("corporate_category"))
            })
            .transpose()?
    } else {
        None
    };

    let gate = standing.gate;
    // youth_fit: without a search the list leaves demoted rows out; a search
    // keeps them, after the rest.
    let mut demoted = youth_fit::demoted_sql("programs.id", gate);
    // A disability or veteran tier the viewer has not claimed: listed after
    // the fit rows (review R-M5), unless their own "no" rules the row out
    // (`standing.hidden`).
    let mut open_tier = youth_fit::flag_tier_sql("programs.id", gate);

    // Public endpoints must never expose drafts created with `publish=false`.
    // Admin listing has a separate authenticated route.
    //
    // Without a `status` filter the catalogue lists the programs the
    // assistant, compare and preparation endpoints accept, and the announced
    // ones `status=upcoming` lists: the filter's "전체" is all of its choices.
    // A search also finds a benefit that is closed or not open yet, last
    // and with that status: its detail page answers too.
    let mut conditions: Vec<String> = match (status, &search) {
        (Some(_), _) => vec![UNEXPIRED_SQL.to_string()],
        // "전체" of the 모집 상태 filter: what is open and what is announced.
        (None, None) => vec![format!(
            "(({}) OR (program_status = 'upcoming' AND {UNEXPIRED_SQL}))",
            mazimi_core::currently_available_sql("", "now()")
        )],
        (None, Some(_)) => vec![format!("(intake_phase = 'closed' OR {UNEXPIRED_SQL})")],
    };
    // A school's own offer is listed only by its school's 대학 tab
    // (routes::campus), never to every viewer.
    conditions.push(categories::catalogue_sql("programs"));
    let mut binds: Vec<Bind> = Vec::new();
    // Push a bind and return its positional index.
    let mut bind = |value: Bind| {
        binds.push(value);
        binds.len()
    };

    // Search: its patterns are always $1 when present.
    let mut order = None;
    if let Some(search) = search {
        bind(Bind::Texts(search_patterns(&search.text)));
        // A search for a place alone is matched below, by the place.
        let words = !search.place_only;
        let named =
            (words && !search.named.is_empty()).then(|| bind(Bind::Uuids(search.named.clone())));
        if words && search.wide {
            // Nothing matched the words themselves: the index alone.
            let p = bind(Bind::Text(search.prefixes()));
            conditions.push(format!(
                "program_search_tsv(programs.title, programs.provider_name, programs.summary, \
                                    programs.raw_payload) @@ to_tsquery('simple', ${p})"
            ));
        } else if words {
            let text = search_sql("$1", "programs.");
            conditions.push(match named {
                Some(p) => format!("({text} OR programs.id = ANY(${p}))"),
                None => text,
            });
        }
        order = Some(named);
    }
    if let Some(v) = category {
        let p = bind(Bind::Text(v.clone()));
        conditions.push(format!("program_type = ${p}"));
    }
    if let Some(v) = &params.provider_kind {
        let p = bind(Bind::Text(v.clone()));
        conditions.push(format!("provider_kind = ${p}"));
    }
    if let Some(v) = params.brand_id {
        let p = bind(Bind::Uuid(v));
        conditions.push(format!(
            "EXISTS (SELECT 1 FROM program_brands pb JOIN brands b ON b.id=pb.brand_id AND b.is_active WHERE pb.program_id = programs.id AND pb.brand_id = ${p})"
        ));
    }
    // A place the search names takes the place of the viewer's own region.
    let place = search.and_then(|search| search.place.as_ref());
    let (region, district) = match place {
        Some(place) => (Some(place.region), place.district.as_deref()),
        None if search.is_some_and(|search| search.elsewhere) => (None, None),
        None => (region, params.district.as_deref()),
    };
    let mut here = None;
    let mut area = None;
    // A place named in the search orders by `area` instead.
    let unresolved_last = region.is_some() && place.is_none();
    if let Some(v) = region {
        let p = bind(Bind::Static(v));
        let local = format!(
            "(${p} = ANY(regions) AND cardinality(regions) < {})",
            mazimi_core::structural::SIDO_COUNT
        );
        let mut there = if search.is_some_and(|search| search.place_only) {
            // Only a place: what is there, not the whole country's rows.
            vec![local.clone()]
        } else {
            // A row whose region the source leaves open is nobody's mismatch:
            // it stays, after the region's own ([`UNRESOLVED_REGION_SQL`]).
            vec![format!(
                "(regions IS NULL OR cardinality(regions) = 0 OR ${p} = ANY(regions) OR {UNRESOLVED_REGION_SQL})"
            )]
        };
        // Of the whole sido: no district listed, or every one of them.
        let districts = mazimi_core::districts::CITY_CODES
            .iter()
            .filter(|code| mazimi_core::structural::district_region(code) == Some(v))
            .count();
        let mut nearest = format!(
            "COALESCE(cardinality(region_districts), 0) NOT BETWEEN 1 AND {}",
            districts - 1
        );
        // The viewer's 시·군·구: a row of this sido limited to other
        // districts is not theirs (the structural district check fails).
        if let Some(filter) = district.and_then(|code| DistrictFilter::of(v, code)) {
            let known = bind(Bind::Texts(DistrictFilter::known().to_vec()));
            let sido = bind(Bind::Texts(filter.sido));
            let near = bind(Bind::Texts(filter.near));
            there.push(format!(
                "NOT (${p} = ANY(regions) AND {})",
                DistrictFilter::hidden_sql(
                    "region_districts",
                    &format!("${known}"),
                    &format!("${sido}"),
                    &format!("${near}")
                )
            ));
            nearest = format!(
                "COALESCE(cardinality(region_districts) > 0 AND region_districts <@ ${near}::text[], false)"
            );
        }
        let there = there.join(" AND ");
        match place {
            Some(place) => {
                // A row that carries the place's name itself is never lost
                // to this reading of it.
                let words = if search.is_some_and(|search| search.place_only) {
                    1
                } else {
                    bind(Bind::Texts(search_patterns(&place.words)))
                };
                conditions.push(format!(
                    "(({there}) OR {})",
                    search_sql(&format!("${words}"), "programs.")
                ));
                here = place
                    .district
                    .is_some()
                    .then(|| format!("(NOT ({local} AND {nearest}))"));
                area = Some(format!(
                    "CASE WHEN {local} AND {nearest} THEN 0 \
                          WHEN COALESCE(cardinality(regions), 0) = 0 OR cardinality(regions) >= {} THEN 2 \
                          ELSE 1 END",
                    mazimi_core::structural::SIDO_COUNT
                ));
            }
            None => conditions.push(there),
        }
    }
    // status → program_status. `active` and `open` are rows open now: their
    // start has come, as on the default list (audit L2), and it is not the
    // off-season of a yearly intake.
    if let Some(v) = status {
        let p = bind(Bind::Static(v));
        conditions.push(format!("(program_status = ${p} OR (${p} = 'open' AND program_status IN ('always_open', 'active')))"));
        if v != "upcoming" {
            conditions.push("(application_start_at IS NULL OR application_start_at <= now()) AND intake_phase <> 'off_season'".into());
        }
    }
    if let Some(days) = params.closing_within {
        let p = bind(Bind::Int(days as i32));
        conditions.push(format!(
            "LEAST(benefit_valid_until, deadline_at, application_end_at) > now() \
             AND {} <= {} + ${p}::int",
            mazimi_core::deadline_date_sql(""),
            mazimi_core::SEOUL_TODAY_SQL
        ));
    }
    if let Some(v) = provider {
        let p = bind(Bind::Static(v));
        conditions.push(format!(
            "{} @> ARRAY[${p}::text]",
            categories::providers_sql("programs")
        ));
    }
    if let Some(v) = field {
        let p = bind(Bind::Static(v));
        conditions.push(format!("{} = ${p}", categories::field_sql("programs")));
    }
    if let Some(v) = corporate_category {
        let p = bind(Bind::Static(v));
        conditions.push(format!(
            "{} AND programs.browse_category = ${p}",
            categories::corporate_tab_sql("programs")
        ));
    }
    if let Some(v) = income_band {
        let p = bind(Bind::Static(v));
        // NULL / empty = the source states no band limit (migration
        // 20261015000002): such a row is open to every band, corporate
        // offers included, so it stays in the list. The bands are read from
        // the table: the `current_programs` view does not carry them.
        conditions.push(format!(
            "COALESCE((SELECT cardinality(b.income_median_bands) = 0 OR ${p} = ANY(b.income_median_bands) \
             FROM programs b WHERE b.id = programs.id AND b.income_median_bands IS NOT NULL), true)"
        ));
    }
    let mut shared = None;
    if search.is_none() {
        // The gate of every list to browse ([`crate::services::standing`]);
        // the stored verdict again for a row newer than the snapshot.
        let hidden = bind(Bind::Uuids(standing.hidden()));
        shared = Some((format!("WHERE {}", conditions.join(" AND ")), hidden - 1));
        let kept = bind(Bind::Uuids(standing.kept()));
        demoted = format!("({demoted} AND NOT (programs.id = ANY(${kept})))");
        open_tier = format!("({open_tier} AND NOT (programs.id = ANY(${kept})))");
        conditions.push(format!(
            "NOT {demoted} AND NOT (programs.id = ANY(${hidden}))"
        ));
    }
    let where_clause = format!("WHERE {}", conditions.join(" AND "));
    // Only the order reads these, so they are bound after every filter.
    let mut order_binds: Vec<Bind> = Vec::new();
    let mut among = |value: Bind| {
        order_binds.push(value);
        binds.len() + order_binds.len()
    };
    let mut of = |place: Place| {
        let p = among(Bind::Uuids(standing.rows(|row| row == place)));
        format!("programs.id = ANY(${p})")
    };
    let fails = of(Place::Fails);
    let another_way = of(Place::AnotherWay);
    let order = match search.zip(order) {
        Some((search, named)) => {
            let outside = of(Place::Outside);
            let fails = format!("({fails} OR {})", of(Place::DemotedFails));
            let kept = among(Bind::Uuids(standing.kept()));
            let demoted = format!("({demoted} AND NOT (programs.id = ANY(${kept})))");
            let asked = among(Bind::Texts(vec![plain(&search.whole), plain(&search.text)]));
            ListOrder::Search(search_order(&Ranking {
                asked,
                named,
                outside: &outside,
                fails: &fails,
                demoted: &demoted,
                here: here.as_deref(),
                area: area.as_deref(),
                unresolved_last,
            }))
        }
        None => {
            let late = format!(
                "(CASE WHEN {fails} THEN 3 WHEN {another_way} THEN 2 \
                  WHEN {} OR {open_tier} THEN 1 ELSE 0 END)",
                of(Place::Open)
            );
            let late = if unresolved_last {
                format!("{UNRESOLVED_REGION_SQL} ASC, {late}")
            } else {
                late
            };
            ListOrder::Browse { late }
        }
    };
    // Which copy of a programme is listed after the member's own: an open
    // one; one the member does not fail; one that states its area before one that leaves it to check;
    // without a region, the nationwide row (one area's desk must not stand
    // for it).
    let copy_rank = format!(
        "{OPEN_STATE_SQL}, ({fails}), COALESCE(normalized_payload->>'scope_note' = '{}', false)",
        mazimi_core::structural::NOTE_NATIONAL_AREA_CONDITION
    );
    // Nothing is mixed into "마감 임박", which lists what closes soon.
    let mix = standing
        .mix()
        .filter(|_| search.is_none() && params.closing_within.is_none());
    let copy_rank = if region.is_some() {
        copy_rank
    } else {
        format!(
            "{copy_rank}, COALESCE(cardinality(regions), 0) BETWEEN 1 AND {}",
            mazimi_core::structural::SIDO_COUNT - 1
        )
    };
    Ok(ListFilter {
        where_clause,
        binds,
        order,
        order_binds,
        mix,
        copy_rank,
        shared,
        by_region: region.is_some(),
    })
}

/// A row whose region the source names no answer for (`['unknown']`,
/// `mazimi_worker::regions`).
const UNRESOLVED_REGION_SQL: &str = "COALESCE('unknown' = ANY(regions), false)";

/// Look up a single percentile by its unique programme ID after filtering.
/// A plain left join can make PostgreSQL scan the whole reach table for each
/// notice before applying the search predicate when it estimates one match.
static USEFULNESS_SCORE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    mazimi_core::usefulness::score_sql(
        &mazimi_core::usefulness::reach_sql("programs.id"),
        &categories::field_sql("programs"),
    )
});

/// `sort=benefit_desc`: the larger support amount a month first, a one-off
/// or yearly sum spread over twelve; rows of one amount by usefulness, then
/// the earlier deadline. The amount is the published one, else the one read
/// from the support text (`program_benefit_signals`: for ordering, never
/// served). A row without either is last, and so is a corporate offer: a
/// discount is no support money.
static BENEFIT_ORDER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "(CASE WHEN program_type <> 'corporate_benefit' THEN COALESCE( \
              benefit_amount_monthly, benefit_amount_semester / 6, benefit_amount_once / 12, \
              (SELECT s.monthly_amount FROM program_benefit_signals s WHERE s.program_id = programs.id)) \
          END) DESC NULLS LAST, \
         {usefulness} DESC, \
         LEAST(deadline_at, application_end_at, benefit_valid_until) ASC NULLS LAST, id ASC",
        usefulness = &*USEFULNESS_SCORE
    )
});

/// `sort=deadline`: rolling (상시) rows last (no deadline, or always open);
/// dated rows by the week they close in (days 0–6 from today in Korea, 7–13,
/// …). Within a week the viewer's place, then [`DEADLINE_ORDER`].
static DEADLINE_WEEK: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "(LEAST(deadline_at, application_end_at, benefit_valid_until) IS NULL OR program_status = 'always_open') ASC, \
         ({deadline_date} - {today}) / 7 ASC NULLS LAST",
        deadline_date = mazimi_core::deadline_date_sql(""),
        today = mazimi_core::SEOUL_TODAY_SQL,
    )
});

/// Rows of one [`DEADLINE_WEEK`] by usefulness, then the earlier deadline. So
/// the order is still about deadlines, and what leads a week is what most
/// people can use.
static DEADLINE_ORDER: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "{usefulness} DESC, \
         LEAST(deadline_at, application_end_at, benefit_valid_until) ASC NULLS LAST, id ASC",
        usefulness = &*USEFULNESS_SCORE
    )
});

/// The rows of other sources that are the same programme
/// ([`mazimi_core::copies`]): `copy.programme` is NULL for a row without one.
const COPIES_JOIN: &str = "LEFT JOIN program_copies copy ON copy.program_id = programs.id";

/// The number of rows a list shows: one per programme.
const ROWS_SQL: &str = "COUNT(DISTINCT COALESCE(copy.programme, programs.id))";

/// Where a member saves, tracks, prepares or has an alert on a programme.
const USES: [(&str, &str); 5] = [
    ("user_bookmarks", ""),
    ("user_program_states", ""),
    ("application_preparations", ""),
    ("application_journeys", ""),
    ("alert_subscriptions", " AND used.enabled"),
];

/// The copies `viewer` has in [`USES`], as a predicate over `programs.id`;
/// the viewer's id is a value this server verified, bound at `param`.
fn used_copy_sql(param: usize) -> String {
    let uses = USES.map(|(table, only)| {
        format!(
            "EXISTS (SELECT 1 FROM {table} used \
              WHERE used.user_id = ${param} AND used.program_id = programs.id{only})"
        )
    });
    format!("(copy.programme IS NOT NULL AND ({}))", uses.join(" OR "))
}

/// The rows of the shared filter `shared_where`, in the chosen order.
async fn read_candidates(
    pool: &PgPool,
    sort: Option<&str>,
    shared_where: &str,
    binds: &[Bind],
) -> sqlx::Result<Vec<Candidate>> {
    let started = std::time::Instant::now();
    let (week, order) = browse_order(sort);
    let week = week.map_or("0::bigint".to_owned(), |week| {
        format!("dense_rank() OVER (ORDER BY {week})")
    });
    let sql = format!(
        "SELECT programs.id, copy.programme, {YOUTH_FIT_SQL} AS verdict, \
                {UNRESOLVED_REGION_SQL} AS unresolved, {OPEN_STATE_SQL} AS open_state, \
                COALESCE(normalized_payload->>'scope_note' = '{}', false) AS area_open, \
                COALESCE(cardinality(regions), 0) BETWEEN 1 AND {} AS regional, \
                {week} AS week, row_number() OVER (ORDER BY {order}) AS rank \
           FROM catalogue_programs programs {COPIES_JOIN} {shared_where}",
        mazimi_core::structural::NOTE_NATIONAL_AREA_CONDITION,
        mazimi_core::structural::SIDO_COUNT - 1,
    );
    let q = sqlx::query_as::<_, Candidate>(&sql).persistent(false);
    let rows = bind_all!(q, binds).fetch_all(pool).await?;
    tracing::debug!(
        took_ms = started.elapsed().as_millis() as u64,
        rows = rows.len(),
        "list candidates read"
    );
    Ok(rows)
}

/// One page of a member's list to browse and its total: chosen from the
/// shared candidates for this member now, the page's rows read afresh.
/// `turns`: for the turn at reading the candidates; `None` when it is held.
async fn member_page(
    pool: &PgPool,
    sort: Option<&str>,
    filter: &ListFilter,
    (shared_where, shared_binds): &(String, usize),
    (viewer, standing): (Uuid, &Standing),
    turns: Option<&Turns>,
    (per_page, offset): (i64, i64),
) -> Result<(Vec<ListRow>, i64), (StatusCode, Json<Value>)> {
    let binds = &filter.binds[..*shared_binds];
    let used = USES
        .map(|(table, only)| {
            format!("SELECT used.program_id FROM {table} used WHERE used.user_id = $1{only}")
        })
        .join(" UNION ");
    let own: Vec<Option<Uuid>> = sqlx::query_scalar(&used)
        .bind(viewer)
        .fetch_all(pool)
        .await
        .map_err(db_error)?;
    let person = candidates::Viewer {
        places: standing.places(),
        kept: standing.kept().into_iter().collect(),
        mix: filter.mix.as_ref(),
        gate: standing.gate,
        own: own.into_iter().flatten().collect(),
        by_region: filter.by_region,
    };
    // The text of the query and its values: everything the rows depend on.
    let key = format!("{:?} {shared_where} {binds:?}", browse_order(sort));
    let list_columns = &*LIST_COLUMNS;
    let category_columns = categories::columns_sql("programs");
    let page_sql = format!(
        "SELECT {list_columns}, {YOUTH_FIT_SQL} AS youth_fit, {category_columns}, \
                0::bigint AS total_rows \
           FROM catalogue_programs programs {shared_where} AND programs.id = ANY(${})",
        binds.len() + 1
    );
    let mut again = true;
    loop {
        let rows = CANDIDATES
            .serve(key.clone(), async {
                let _turn = match turns {
                    Some(turns) => Some(turns.enter(None).await?),
                    None => None,
                };
                read_candidates(pool, sort, shared_where, binds)
                    .await
                    .map_err(db_error)
            })
            .await?;
        let ids = candidates::arrange(&rows, &person);
        let total = ids.len() as i64;
        let ids: Vec<Uuid> = ids
            .into_iter()
            .skip(offset as usize)
            .take(per_page as usize)
            .collect();
        if ids.is_empty() {
            return Ok((Vec::new(), total));
        }
        let q = sqlx::query_as::<_, ListRow>(&page_sql).persistent(false);
        let mut page = bind_all!(q, binds)
            .bind(&ids)
            .fetch_all(pool)
            .await
            .map_err(db_error)?;
        // A row left the catalogue since the candidates were read.
        if page.len() < ids.len() && again {
            public_cache::clear();
            again = false;
            continue;
        }
        page.sort_by_key(|row| ids.iter().position(|id| *id == row.program.id));
        return Ok((page, total));
    }
}

/// One page of the rows `filter` keeps and the total. Of one programme's
/// copies one row is listed, before paging: never a closed one while another
/// is not; the member's own, else by
/// [`ListFilter::copy_rank`], else the first in the order.
async fn list_page(
    pool: &PgPool,
    sort: Option<&str>,
    filter: &ListFilter,
    viewer: Option<Uuid>,
    per_page: i64,
    offset: i64,
) -> sqlx::Result<(Vec<ListRow>, i64)> {
    let (where_clause, copy_rank) = (&filter.where_clause, &filter.copy_rank);
    let order = filter.order.sql(sort);
    // What the order reads, then the viewer (a member only), then limit and
    // offset follow the filter's own parameters.
    let mut next = filter.binds.len() + filter.order_binds.len();
    let own = match viewer {
        Some(_) => {
            next += 1;
            used_copy_sql(next)
        }
        None => "false".into(),
    };
    let (limit_param, offset_param) = (next + 1, next + 2);
    let category_columns = categories::columns_sql("programs");
    let list_columns = &*LIST_COLUMNS;
    let texts = match filter.order {
        ListOrder::Search(_) => {
            "LEFT JOIN program_search_text texts ON texts.program_id = programs.id"
        }
        ListOrder::Browse { .. } => "",
    };
    // The rank among copies is read of the few rows that have one (OFFSET 0
    // keeps it apart, so the sort carries none of what it reads).
    // Rank IDs in the same snapshot and fetch wide text/JSON columns only
    // for this page. Every sort ends in the unique ID so pagination and the
    // final output share exactly the same order, including ties.
    let items_sql = format!(
        "WITH matched AS MATERIALIZED ( \
            SELECT programs.id AS page_id, copy.programme, \
                   copies.copy_rank, \
                   row_number() OVER (ORDER BY {order}) AS page_order \
              FROM catalogue_programs programs {COPIES_JOIN} \
              LEFT JOIN LATERAL ( \
                   SELECT ROW({OPEN_STATE_SQL} = {CLOSED}, NOT {own}, {copy_rank}) AS copy_rank \
                    WHERE copy.programme IS NOT NULL OFFSET 0) copies ON true \
              {texts} {where_clause} \
         ), page AS MATERIALIZED ( \
            SELECT page_id, page_order, count(*) OVER () AS total_rows FROM matched \
             WHERE programme IS NULL OR NOT EXISTS ( \
                   SELECT 1 FROM matched other WHERE other.programme = matched.programme \
                      AND (other.copy_rank, other.page_order) < (matched.copy_rank, matched.page_order)) \
             ORDER BY page_order LIMIT ${limit_param} OFFSET ${offset_param} \
         ) \
         SELECT {list_columns}, {YOUTH_FIT_SQL} AS youth_fit, {category_columns}, page.total_rows \
           FROM page JOIN catalogue_programs programs ON programs.id = page.page_id \
          ORDER BY page.page_order"
    );
    // Planned for its values: only then are the id lists looked up by hash
    // (a generic plan scans them for every row).
    let q = sqlx::query_as::<_, ListRow>(&items_sql).persistent(false);
    let q = bind_all!(q, filter.binds);
    let q = bind_all!(q, filter.order_binds);
    let q = match viewer {
        Some(viewer) => q.bind(viewer),
        None => q,
    };
    let rows = q.bind(per_page).bind(offset).fetch_all(pool).await?;
    let total = match rows.first() {
        Some(row) => row.total_rows,
        None if offset == 0 => 0,
        // A page past the end has no row to read the total from.
        None => {
            let sql = format!(
                "SELECT {ROWS_SQL} FROM catalogue_programs programs {COPIES_JOIN} {where_clause}"
            );
            let q = sqlx::query_scalar::<_, i64>(&sql).persistent(false);
            bind_all!(q, filter.binds).fetch_one(pool).await?
        }
    };
    Ok((rows, total))
}

// ── GET /api/v1/programs ─────────────────────────────────────────────────────

pub async fn list_programs(
    State(pool): State<PgPool>,
    State(secret): State<crate::JwtSecret>,
    State(searches): State<SearchShare>,
    Extension(client): Extension<Client>,
    headers: HeaderMap,
    Query(params): Query<ProgramQuery>,
) -> Result<Response, (StatusCode, Json<Value>)> {
    let viewer = crate::auth::bearer_user(&headers, &secret.0);
    let request = format!("programs {params:?}");
    let turns = Turns { searches, client };
    let text = search_text(params.q.as_deref());
    // A member's list to browse reads the whole catalogue only when its rows
    // are not kept, and takes the turn there ([`member_page`]).
    let browses = viewer.is_some() && text.is_none();
    viewer_response(
        (!browses).then_some((&turns, text.as_deref())),
        viewer,
        request,
        program_list(&pool, &secret, &headers, &params, browses.then_some(&turns)),
    )
    .await
}

async fn program_list(
    pool: &PgPool,
    secret: &crate::JwtSecret,
    headers: &HeaderMap,
    params: &ProgramQuery,
    turns: Option<&Turns>,
) -> Result<ProgramListResponse, (StatusCode, Json<Value>)> {
    let page = params.page.unwrap_or(1).clamp(1, 1_000_000);
    let per_page = params.per_page.unwrap_or(20).clamp(1, 100);
    let offset = (page - 1) * per_page;
    let mut search = catalogue_search::read(
        pool,
        params.q.as_deref(),
        params.region.as_deref(),
        params.district.as_deref(),
    )
    .await
    .map_err(db_error)?;
    let standing = viewer_standing(pool, secret, headers, params, search.as_ref()).await;
    let viewer = standing.viewer;
    // The home screen of the installed apps asks for what closes soon in the
    // saved region and leaves the saved district out.
    let mut params = params.clone();
    if params.closing_within.is_some() && params.district.is_none() {
        params.district = standing
            .home
            .as_ref()
            .filter(|(region, _)| params.region.as_deref() == Some(region))
            .map(|(_, district)| district.clone());
    }
    let (params, standing) = (&params, &standing);
    let list = |search: Option<Search>| async move {
        let filter = list_filter(params, search.as_ref(), standing, true)?;
        if let (Some(viewer), Some(shared)) = (viewer, &filter.shared) {
            return member_page(
                pool,
                params.sort.as_deref(),
                &filter,
                shared,
                (viewer, standing),
                turns,
                (per_page, offset),
            )
            .await;
        }
        list_page(
            pool,
            params.sort.as_deref(),
            &filter,
            viewer,
            per_page,
            offset,
        )
        .await
        .map_err(db_error)
    };
    let (mut rows, mut total) = list(search.clone()).await?;
    // Nothing found: the programmes whose support text has the words, then
    // the nearest wording the titles have. Never next to a real match.
    if let Some(first) = search.take().filter(|_| total == 0) {
        let wide = Search {
            wide: true,
            ..first.clone()
        };
        if !wide.prefixes().is_empty() {
            (rows, total) = list(Some(wide)).await?;
        }
        if total == 0 {
            let nearest = catalogue_search::corrected(pool, &first)
                .await
                .map_err(db_error)?;
            if let Some(nearest) = nearest {
                (rows, total) = list(Some(nearest)).await?;
            }
        }
    }

    let items: Vec<ProgramListItem> = {
        rows.into_iter()
            .map(|mut row| {
                crate::services::program_content::apply_guide(&mut row.program);
                crate::services::program_content::show_source_texts(&mut row.program);
                ProgramListItem {
                    title_display: mazimi_core::title_display::title_display(&row.program.title),
                    effective_deadline: row.program.effective_deadline(),
                    deadline_date: row.program.deadline_date(),
                    summary: SummaryDisplay::of(row.program.summary.as_deref()),
                    youth_fit: YouthFit::of(row.youth_fit.as_deref()),
                    categories: row.categories.into(),
                    program: row.program,
                }
            })
            .collect()
    };

    let has_next = offset + per_page < total;

    Ok(ProgramListResponse {
        items,
        total,
        page,
        per_page,
        has_next,
    })
}

// ── GET /api/v1/programs/{id} ────────────────────────────────────────────────

pub async fn get_program(
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> Result<Json<ProgramDetail>, (StatusCode, Json<Value>)> {
    // Fetch the program row. An 온통청년 or 보조금24 copy retired by the
    // other one's application-link identity (`duplicate_by` one of the two
    // sources) answers with the row its chain ends at
    // (`program_duplicate_root`, the same hop limit the worker uses), so an
    // old link keeps working. With title merging off in the worker
    // (`TITLE_MERGE_ENABLED`) that is the only merge that moves users; a
    // retired 복지로 copy stays a 404, as before duplicate merging.
    let fetch = |id: Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_as::<_, Program>(&format!(
                "SELECT {PROGRAM_COLUMNS}, intake FROM catalogue_programs WHERE id = $1"
            ))
            .bind(id)
            .fetch_optional(&pool)
            .await
        }
    };
    let mut program = fetch(id).await.map_err(db_error)?;
    if program.is_none() {
        let root: Option<Uuid> = sqlx::query_scalar(
            "SELECT program_duplicate_root(id) FROM programs \
             WHERE id = $1 AND NOT is_active AND retirement_reason = 'duplicate' \
               AND source_type IN ('youth_center', 'gov_benefits') \
               AND normalized_payload->>'duplicate_by' IN ('youth_center', 'gov_benefits')",
        )
        .bind(id)
        .fetch_optional(&pool)
        .await
        .map_err(db_error)?
        .flatten();
        if let Some(root) = root.filter(|root| *root != id) {
            program = fetch(root).await.map_err(db_error)?;
        }
    }
    let program = program.ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Program not found" })),
        )
    })?;

    load_program_detail(&pool, program)
        .await
        .map(Json)
        .map_err(db_error)
}

#[cfg(test)]
mod tests {
    /// Review B-M1: a search reads at most five distinct terms; a repeated
    /// or contained term is dropped, a blank one is no search.
    /// The stored text and a query leave out the same marks.
    #[test]
    fn the_stored_search_text_has_no_marks_a_query_drops() {
        let migration =
            include_str!("../../../../infra/migrations/20261225000001_program_search_text.sql");
        assert!(migration.contains(&format!("translate(p_title, '{MARKS}', '')")));
        assert!(migration.contains(&format!("translate(p_title, '{MARKS} ', '')")));
        assert!(migration.contains(&format!("chr({})", UNSPACED as u32)));
    }

    #[test]
    fn a_search_reads_a_bounded_set_of_terms() {
        assert_eq!(search_text(Some("  ")), None);
        assert_eq!(
            search_text(Some(" 청년  월세 ")).as_deref(),
            Some("청년 월세")
        );
        assert_eq!(
            search_text(Some("월세 청년월세 월세 청년")).as_deref(),
            Some("청년월세")
        );
        let many = (0..40)
            .map(|n| format!("t{n:02}"))
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(
            search_text(Some(&many)).unwrap().split(' ').count(),
            SEARCH_TERMS
        );
        assert_eq!(search_text(Some("a a a a a a a a")).as_deref(), Some("a"));
    }

    use super::*;
    use std::collections::HashSet;

    /// 탐색 소득 구간: a stored band code filters on the flagged bands and keeps
    /// rows without a band limit; any other value is a 400, never an
    /// unfiltered list.
    #[test]
    fn income_band_filters_on_flagged_bands() {
        let guest = Standing::default();
        let band = ProgramQuery {
            income_band: Some("51-75".into()),
            ..ProgramQuery::default()
        };
        let filter = list_filter(&band, None, &guest, false).expect("valid band");
        assert!(
            filter.where_clause.contains("= ANY(b.income_median_bands)"),
            "{}",
            filter.where_clause
        );
        let none = list_filter(&ProgramQuery::default(), None, &guest, false).expect("no band");
        assert!(!none.where_clause.contains("income_median_bands"));
        let bad = ProgramQuery {
            income_band: Some("le100".into()),
            ..ProgramQuery::default()
        };
        assert!(list_filter(&bad, None, &guest, false).is_err());
    }

    /// `#[sqlx(default)]` fields read `None` when a column list omits them,
    /// so every explicit `Program` column list must name every field the
    /// model serializes.
    #[test]
    fn explicit_column_lists_name_every_program_field() {
        let now = chrono::Utc::now();
        let program: Program = serde_json::from_value(json!({
            "id": Uuid::nil(), "program_type": "policy", "source_type": "manual",
            "title": "t", "program_status": "active", "is_active": true,
            "created_at": now, "updated_at": now
        }))
        .unwrap();
        let fields = serde_json::to_value(program).unwrap();
        assert_ne!(
            *LIST_COLUMNS, PROGRAM_COLUMNS,
            "the list drops the payloads"
        );
        for (name, list) in [
            ("PROGRAM_COLUMNS", PROGRAM_COLUMNS),
            ("LIST_COLUMNS", LIST_COLUMNS.as_str()),
            (
                "DECISION_COLUMNS",
                crate::services::recommendations::decision_columns(),
            ),
        ] {
            let words: HashSet<&str> = list
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .collect();
            for field in fields.as_object().unwrap().keys() {
                assert!(words.contains(field.as_str()), "{name} lacks {field}");
            }
        }
    }
}
