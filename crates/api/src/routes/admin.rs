use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    Json,
};
use mazimi_core::{canonical_region_code, models::Program};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{PgConnection, PgPool};
use std::collections::HashSet;
use uuid::Uuid;

use crate::auth::AdminUser;

type ApiError = (StatusCode, Json<Value>);

const PROGRAM_STATUSES: &[&str] = &["active", "upcoming", "closed", "open", "always_open"];

fn bad_request(message: impl Into<String>) -> ApiError {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message.into() })),
    )
}

/// A refusal the form shows at its field.
fn invalid(field: &str, message: impl std::fmt::Display) -> ApiError {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": message.to_string(), "field": field })),
    )
}

fn conflict(body: Value) -> ApiError {
    (StatusCode::CONFLICT, Json(body))
}

fn program_not_found() -> ApiError {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "Program not found" })),
    )
}

fn validate_plain_text(value: String, field: &str, max_chars: usize) -> Result<String, ApiError> {
    let value = value.trim();
    if value.is_empty() {
        return Err(invalid(field, "비워 둘 수 없어요."));
    }
    if value.chars().count() > max_chars {
        return Err(invalid(field, format!("{max_chars}자까지 쓸 수 있어요.")));
    }
    if value.contains('<') || value.contains('>') {
        return Err(invalid(field, "꺾쇠(< >)는 쓸 수 없어요."));
    }
    Ok(value.to_string())
}

/// An empty text is no value: the forms send "" for a field left empty.
fn validate_optional_plain_text(
    value: Option<String>,
    field: &str,
    max_chars: usize,
) -> Result<Option<String>, ApiError> {
    value
        .filter(|value| !value.trim().is_empty())
        .map(|value| validate_plain_text(value, field, max_chars))
        .transpose()
}

/// `official_url` is opened by both clients and shown as the program's
/// official notice, so only a credential-free public HTTPS URL is accepted.
/// The trimmed original is stored: the canonicalizer validates but would drop
/// SPA fragments and re-encode EUC-KR query bytes (code review M5).
fn validate_official_url(value: Option<String>) -> Result<Option<String>, ApiError> {
    let Some(value) = validate_optional_plain_text(value, "official_url", 2_000)? else {
        return Ok(None);
    };
    // `validate_plain_text` already trimmed it.
    mazimi_core::source_policy::canonicalize_public_https_url(&value)
        .map(|_| Some(value))
        .map_err(|_| {
            invalid(
                "official_url",
                "https://로 시작하는 공개 주소만 쓸 수 있어요.",
            )
        })
}

fn validate_program_status(value: String) -> Result<String, ApiError> {
    let value = validate_plain_text(value, "program_status", 50)?;
    if !PROGRAM_STATUSES.contains(&value.as_str()) {
        return Err(invalid("program_status", "쓸 수 없는 상태예요."));
    }
    Ok(value)
}

/// `program_type` is a category key compared exactly by the public list
/// filter and both clients' tabs, so only the canonical list is accepted.
fn validate_program_type(value: String) -> Result<String, ApiError> {
    let value = validate_plain_text(value, "program_type", 100)?;
    if !mazimi_core::is_program_type(&value) {
        let allowed: Vec<&str> = mazimi_core::PROGRAM_TYPES
            .iter()
            .map(|(key, _)| *key)
            .collect();
        return Err(invalid(
            "program_type",
            format!("쓸 수 없는 유형이에요. 가능한 값: {}", allowed.join(", ")),
        ));
    }
    Ok(value)
}

fn parse_optional_timestamp(
    value: Option<&str>,
    field: &str,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, ApiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.trim().is_empty() {
        return Ok(None);
    }
    chrono::DateTime::parse_from_rfc3339(value.trim())
        .map(|date| Some(date.with_timezone(&chrono::Utc)))
        .map_err(|_| invalid(field, "날짜를 읽을 수 없어요."))
}

fn validate_date_range(
    start: Option<&chrono::DateTime<chrono::Utc>>,
    end: Option<&chrono::DateTime<chrono::Utc>>,
) -> Result<(), ApiError> {
    if matches!((start, end), (Some(start), Some(end)) if end < start) {
        return Err(invalid(
            "application_end_at",
            "신청 종료일이 시작일보다 빨라요.",
        ));
    }
    Ok(())
}

fn validate_age_range(min_age: Option<i32>, max_age: Option<i32>) -> Result<(), ApiError> {
    for (field, age) in [("min_age", min_age), ("max_age", max_age)] {
        if age.is_some_and(|age| !(0..=100).contains(&age)) {
            return Err(invalid(field, "0부터 100까지 쓸 수 있어요."));
        }
    }
    if min_age.zip(max_age).is_some_and(|(min, max)| min > max) {
        return Err(invalid("max_age", "최대 나이가 최소 나이보다 적어요."));
    }
    Ok(())
}

fn validate_nonnegative_amount(value: Option<i32>, field: &str) -> Result<(), ApiError> {
    if value.is_some_and(|value| value < 0) {
        return Err(invalid(field, "0원보다 적을 수 없어요."));
    }
    Ok(())
}

fn canonicalize_regions(values: Option<Vec<String>>) -> Result<Option<Vec<String>>, ApiError> {
    let Some(values) = values else {
        return Ok(None);
    };
    if values.len() > 17 {
        return Err(invalid("regions", "지역은 17개까지 고를 수 있어요."));
    }

    // The stored word for "not known". Without any region a benefit is shown
    // everywhere.
    if values.len() == 1 && values[0].trim() == "unknown" {
        return Ok(Some(values));
    }

    let mut seen = HashSet::new();
    let mut regions = Vec::with_capacity(values.len());
    for value in values {
        let canonical = canonical_region_code(&value)
            .ok_or_else(|| invalid("regions", format!("모르는 지역이에요: {}", value.trim())))?;
        if seen.insert(canonical) {
            regions.push(canonical.to_string());
        }
    }
    regions.sort_unstable();
    Ok(Some(regions))
}

/// One field of an edit in its stored form. `null` empties the field. The
/// fields are those an operator correction may hold
/// (`program_ai_field_overrides.field`).
fn validate_field(field: &str, value: Value) -> Result<Value, ApiError> {
    fn read<T: serde::de::DeserializeOwned>(field: &str, value: Value) -> Result<T, ApiError> {
        serde_json::from_value(value).map_err(|_| invalid(field, "값의 형식이 맞지 않아요."))
    }
    let required = |value: Value| -> Result<String, ApiError> {
        Ok(read::<Option<String>>(field, value)?.unwrap_or_default())
    };
    let text = |value: Value, max: usize| {
        validate_optional_plain_text(read(field, value)?, field, max).map(|text| json!(text))
    };
    match field {
        "program_type" => validate_program_type(required(value)?).map(Value::from),
        "program_status" => validate_program_status(required(value)?).map(Value::from),
        "title" => validate_plain_text(required(value)?, field, 300).map(Value::from),
        "official_url" => validate_official_url(read(field, value)?).map(|url| json!(url)),
        "summary" => text(value, 5_000),
        "provider_name" | "company_name" => text(value, 200),
        "benefit_category" => text(value, 100),
        "provider_kind" => {
            let kind = validate_optional_plain_text(read(field, value)?, field, 50)?;
            validate_provider_kind(kind.as_deref())?;
            Ok(json!(kind))
        }
        "application_start_at" | "application_end_at" | "deadline_at" | "benefit_valid_until" => {
            let at: Option<String> = read(field, value)?;
            parse_optional_timestamp(at.as_deref(), field).map(|at| json!(at))
        }
        "min_age" | "max_age" => {
            let age: Option<i32> = read(field, value)?;
            validate_age_range(age, None)
                .map_err(|_| invalid(field, "0부터 100까지 쓸 수 있어요."))?;
            Ok(json!(age))
        }
        "benefit_amount_monthly" | "benefit_amount_semester" | "benefit_amount_once" => {
            let amount: Option<i32> = read(field, value)?;
            validate_nonnegative_amount(amount, field)?;
            Ok(json!(amount))
        }
        "regions" => canonicalize_regions(read(field, value)?)
            .map(|regions| json!(regions.unwrap_or_else(|| vec!["unknown".to_owned()]))),
        "is_active" => Err(bad_request(
            "공개 여부는 활성화·비활성화 단추로 바꿔요. 화면을 새로 고쳐 주세요.",
        )),
        _ => Err(bad_request(format!("Unknown field: {field}"))),
    }
}

/// Whether two stored values of `field` say the same.
fn same_value(field: &str, a: &Value, b: &Value) -> bool {
    let set = |value: &Value| -> Option<std::collections::BTreeSet<String>> {
        serde_json::from_value(value.clone()).ok()
    };
    a == b || (field == "regions" && set(a).is_some() && set(a) == set(b))
}

/// The worker is the sole owner of the collection schedule and its quotas.
pub async fn trigger_sync(
    _admin: AdminUser,
    State(pool): State<PgPool>,
) -> Result<Json<Value>, ApiError> {
    let queued = mazimi_worker::daily::request_catalogue(&pool)
        .await
        .map_err(crate::errors::internal_error)?;
    let message = if queued > 0 {
        format!("{queued}개 수집처에 동기화를 요청했어요.")
    } else {
        "지금은 추가로 요청할 수 있는 수집처가 없어요. 진행 중이거나 최근에 실행된 작업을 확인해 주세요.".to_owned()
    };
    Ok(Json(
        json!({"status":"sync_started","queued":queued,"message":message}),
    ))
}

/// Only counts and timestamps. Raw source errors and credentials stay out
/// of this view. The previous run's counts are never a pending run's result.
pub async fn sync_status(
    _admin: AdminUser,
    State(pool): State<PgPool>,
) -> Result<Json<Value>, ApiError> {
    let rows = mazimi_worker::daily::catalogue_status(&pool)
        .await
        .map_err(crate::errors::internal_error)?;
    Ok(Json(json!({"sources":rows})))
}

#[derive(Debug, Deserialize)]
pub struct Pagination {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub q: Option<String>,
    pub program_type: Option<String>,
    pub is_active: Option<bool>,
    pub source_type: Option<String>,
    pub lifecycle: Option<String>,
    #[serde(default)]
    pub compact: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreateProgramInput {
    pub program_type: String,
    pub source_type: Option<String>,
    pub title: String,
    pub summary: Option<String>,
    pub provider_name: Option<String>,
    pub official_url: Option<String>,
    pub program_status: Option<String>,
    pub application_start_at: Option<String>,
    pub application_end_at: Option<String>,
    pub benefit_amount_monthly: Option<i32>,
    pub benefit_amount_semester: Option<i32>,
    pub benefit_amount_once: Option<i32>,
    pub min_age: Option<i32>,
    pub max_age: Option<i32>,
    pub regions: Option<Vec<String>>,
    pub deadline_at: Option<String>,
    /// Validity end of a corporate/campus offer; part of the effective deadline.
    pub benefit_valid_until: Option<String>,
    pub is_active: Option<bool>,
    pub company_name: Option<String>,
    pub benefit_category: Option<String>,
    pub provider_kind: Option<String>,
}

/// The changed fields of an edit ([`validate_field`]): a field that is not sent
/// stays, `null` empties it.
#[derive(Debug, Deserialize)]
pub struct UpdateProgramInput {
    /// The values the operator saw in the fields they changed. A field that
    /// holds another value by now is refused, not overwritten.
    #[serde(default)]
    pub base: serde_json::Map<String, Value>,
    /// Why, for the history.
    pub note: Option<String>,
    #[serde(flatten)]
    pub fields: serde_json::Map<String, Value>,
}

/// The state an operator wants, never "the other one": a tab opened earlier
/// must not turn a colleague's decision around.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetPublishedInput {
    pub is_active: bool,
    /// `retired_at` as the operator saw it. Needed to publish.
    #[serde(default)]
    pub seen_retired_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettleCorrectionInput {
    /// keep | use_source
    pub action: String,
    /// The source's value the operator saw.
    pub source_value: Value,
}

#[derive(Debug, Deserialize)]
pub struct SetProgramBrandsInput {
    pub brand_ids: Vec<Uuid>,
}

const PROVIDER_KINDS: &[&str] = &[
    "government",
    "municipality",
    "university",
    "corporate",
    "private_foundation",
    "nonprofit",
    "public_agency",
];

fn validate_provider_kind(kind: Option<&str>) -> Result<(), ApiError> {
    if kind.is_some_and(|value| !PROVIDER_KINDS.contains(&value)) {
        return Err(invalid("provider_kind", "쓸 수 없는 기관 종류예요."));
    }
    Ok(())
}

const CORPORATE_SOURCE_REQUIRED: &str = "기업혜택은 확인된 공식 출처가 있어야 공개할 수 있어요.";

/// Published corporate benefits must come from a source that keeps them under
/// re-verification: the monitored official-page workflow or a licensed feed.
fn corporate_source_allows_publication(program_type: &str, source_type: &str) -> bool {
    program_type != "corporate_benefit"
        || matches!(source_type, "corporate_official" | "corporate_feed")
}

/// GET /api/v1/admin/programs
pub async fn list_admin_programs(
    _admin: AdminUser,
    State(pool): State<PgPool>,
    Query(pagination): Query<Pagination>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let limit = pagination.limit.unwrap_or(50).clamp(1, 100);
    let offset = pagination.offset.unwrap_or(0).max(0);

    let q = pagination
        .q
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if q.is_some_and(|q| q.chars().count() > 160 || q.contains('\0')) {
        return Err(bad_request("Invalid program query"));
    }
    let kind = pagination
        .program_type
        .map(validate_program_type)
        .transpose()?;
    let source = validate_optional_plain_text(pagination.source_type, "source_type", 100)?;

    if let Some(filter) = pagination.lifecycle.as_deref() {
        if !pagination.compact
            || !matches!(
                filter,
                "working" | "published" | "upcoming" | "review" | "archived" | "merged" | "hidden"
            )
        {
            return Err(bad_request("Invalid compact programme lifecycle"));
        }
    }

    // Match the whole administrative catalogue before paginating. strpos
    // treats '%' and '_' as text. A stable id breaks ties in batch imports.
    const FILTER: &str = "FROM programs
        WHERE ($1::text IS NULL OR strpos(lower(title),lower($1)) > 0
            OR strpos(lower(provider_name),lower($1)) > 0
            OR strpos(lower(source_id),lower($1)) > 0)
          AND ($2::text IS NULL OR program_type = $2)
          AND ($3::bool IS NULL OR is_active = $3)
          AND ($4::text IS NULL OR source_type = $4)";
    // The web list needs a few columns and a matching count, even if the
    // requested page is now empty. Do not transfer raw snapshots or rules.
    // IDs are non-null. Membership subplans let PostgreSQL hash the view once.
    // A left join can scan the entire visible catalogue once per program when
    // the withheld-source anti-join is estimated as a single row.
    if pagination.compact {
        let body: Value = sqlx::query_scalar(&format!(
            "WITH classified AS MATERIALIZED (
                SELECT p.id, p.created_at, CASE
                     WHEN p.retirement_reason='duplicate' THEN 'merged'
                     WHEN p.program_status='closed'
                       OR p.retirement_reason IN ('expired','source_removed','provider_withdrawn')
                       OR (least(p.benefit_valid_until,p.deadline_at,p.application_end_at)<=now()
                           -- a business year is shown after its last day
                           AND p.id NOT IN (SELECT id FROM catalogue_programs)) THEN 'archived'
                     WHEN p.retirement_reason IS NULL AND p.id IN (
                       SELECT h.program_id FROM program_source_holds h
                       JOIN program_source_monitors m USING (program_id,candidate_id)
                       WHERE h.resolved_at IS NULL AND h.hold_reason<>'publisher_optout'
                         AND m.verification_state IN ('change_detected','unreachable','review_due')
                     ) THEN 'review'
                     WHEN p.id NOT IN (SELECT id FROM catalogue_programs) THEN 'hidden'
                     WHEN p.application_start_at>now() OR p.program_status='upcoming' THEN 'upcoming'
                     ELSE 'published'
                   END AS lifecycle
                FROM (SELECT id, created_at, retirement_reason, program_status, benefit_valid_until,
                             deadline_at, application_end_at, application_start_at {FILTER}) p
             ), matched AS (
                SELECT id,created_at,lifecycle FROM classified
                WHERE $7::text IS NULL OR lifecycle=$7
                   OR ($7='working' AND lifecycle NOT IN ('archived','merged'))
             ), page AS (
                SELECT id,lifecycle FROM matched ORDER BY created_at DESC,id DESC LIMIT $5 OFFSET $6
             ), cards AS (
                SELECT p.id,p.title,p.provider_name,p.program_type,p.source_type,p.program_status,
                       p.is_active,
                       CASE WHEN p.regions='{{}}' AND p.normalized_payload->>'scope_note'='{area_note}'
                            THEN ARRAY['unknown'] ELSE p.regions END AS regions,
                       p.deadline_at,p.application_end_at,p.benefit_valid_until,
                       p.application_start_at,p.created_at,page.lifecycle
                  FROM programs p INNER JOIN page ON page.id=p.id
             )
             SELECT jsonb_build_object('total',(SELECT count(*) FROM matched),
                 'offset',$6::bigint,'limit',$5::bigint,
                 'items',coalesce(jsonb_agg(cards ORDER BY created_at DESC,id DESC),'[]'::jsonb))
             FROM cards",
            // The label users are given (`Program::shown_regions`).
            area_note = mazimi_core::structural::NOTE_NATIONAL_AREA_CONDITION
        )).bind(q).bind(&kind).bind(pagination.is_active).bind(&source)
          .bind(limit).bind(offset).bind(&pagination.lifecycle).fetch_one(&pool).await.map_err(crate::errors::internal_error)?;
        return Ok(Json(body));
    }

    // Keep the original full Program response for existing API clients.
    let total: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) {FILTER}"))
        .bind(q)
        .bind(&kind)
        .bind(pagination.is_active)
        .bind(&source)
        .fetch_one(&pool)
        .await
        .map_err(crate::errors::internal_error)?;
    let programs = sqlx::query_as::<_, Program>(&format!(
        "SELECT * {FILTER} ORDER BY created_at DESC,id DESC LIMIT $5 OFFSET $6"
    ))
    .bind(q)
    .bind(&kind)
    .bind(pagination.is_active)
    .bind(&source)
    .bind(limit)
    .bind(offset)
    .fetch_all(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    Ok(Json(json!({
        "total": total,
        "limit": limit,
        "offset": offset,
        "items": programs
    })))
}

/// GET /api/v1/admin/programs/{id}
///
/// Same response shape as the public `GET /api/v1/programs/{id}`
/// (`routes::programs::ProgramDetail`), but read from `programs` without the
/// `is_active`/expiry filter so operators can open and republish a hidden or
/// expired listing. The sub-queries are shared with the public handler
/// through `programs::load_program_detail`.
pub async fn get_admin_program(
    _admin: AdminUser,
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    admin_detail(&pool, id).await.map(Json)
}

/// The detail with what only the edit form shows: how the row was retired,
/// the operator corrections in force and the last changes.
async fn admin_detail(pool: &PgPool, id: Uuid) -> Result<Value, ApiError> {
    let program = sqlx::query_as::<_, Program>("SELECT * FROM programs WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(crate::errors::internal_error)?
        .ok_or_else(program_not_found)?;

    let stored = (
        program.submission_documents.clone(),
        program.application_method.clone(),
        program.screening_method.clone(),
    );
    let mut detail = crate::routes::programs::load_program_detail(pool, program)
        .await
        .map_err(crate::errors::internal_error)?;
    // The edit form writes back what it reads: give it the stored texts and
    // regions, not the ones users are told (`Program::shown_regions`).
    (
        detail.program.submission_documents,
        detail.program.application_method,
        detail.program.screening_method,
    ) = stored;
    detail.program.normalized_payload = None;
    let mut detail = serde_json::to_value(detail).map_err(crate::errors::internal_error)?;
    let (retired_at, retirement_reason, corrections, changes): (
        Option<chrono::DateTime<chrono::Utc>>,
        Option<String>,
        Value,
        Value,
    ) = sqlx::query_as(
        "SELECT p.retired_at, p.retirement_reason,
                (SELECT COALESCE(jsonb_agg(jsonb_build_object(
                     'field', o.field, 'set_aside', o.origin = 'set_aside', 'value', o.operator_value, 'source_value', o.source_value,
                     'source_now', o.source_now, 'source_changed_at', o.source_changed_at,
                     'corrected_by', COALESCE(u.email, a.login_id, '운영자'), 'corrected_at', o.approved_at, 'note', o.note)
                     ORDER BY o.field), '[]'::jsonb)
                   FROM program_ai_field_overrides o LEFT JOIN users u ON u.id = o.approved_by
                        LEFT JOIN admin_passwords a ON a.user_id = o.approved_by
                  WHERE o.program_id = p.id AND o.origin <> 'ai'),
                (SELECT COALESCE(jsonb_agg(to_jsonb(c) ORDER BY c.id DESC), '[]'::jsonb)
                   FROM (SELECT l.id, l.changed_at,
                                CASE WHEN l.action NOT IN
                                    ('source_changed', 'source_agreed', 'ended', 'set_aside')
                                THEN COALESCE(u.email, a.login_id, '운영자') END AS changed_by,
                                l.action, l.field, l.old_value, l.new_value, l.note
                           FROM program_admin_changes l LEFT JOIN users u ON u.id = l.admin_id
                                LEFT JOIN admin_passwords a ON a.user_id = l.admin_id
                          WHERE l.program_id = p.id ORDER BY l.id DESC LIMIT 50) c)
         FROM programs p WHERE p.id = $1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .map_err(crate::errors::internal_error)?;
    detail["retired_at"] = json!(retired_at);
    detail["retirement_reason"] = json!(retirement_reason);
    detail["corrections"] = corrections;
    detail["changes"] = changes;
    Ok(detail)
}

/// Why the programme may not be published, `None` when it may. The one rule
/// of registering, saving and publishing.
async fn publication_refusal(
    connection: &mut PgConnection,
    id: Uuid,
    program_type: &str,
) -> Result<Option<ApiError>, sqlx::Error> {
    let (source_type, source_health, monitored, twin): (String, String, bool, Option<Value>) =
        sqlx::query_as(
            "SELECT p.source_type, p.source_health,
                    EXISTS (SELECT 1 FROM program_source_monitors m
                             WHERE m.program_id = p.id AND m.verification_state = 'current'),
                    (SELECT jsonb_build_object('id', t.id, 'title', t.title) FROM programs t
                      WHERE p.retirement_reason = 'duplicate' AND t.is_active
                        AND t.id::text = p.normalized_payload->>'duplicate_of')
             FROM programs p WHERE p.id = $1",
        )
        .bind(id)
        .fetch_one(connection)
        .await?;
    if source_type == "corporate_official" && source_health != "current" {
        return Ok(Some(conflict(json!({
            "error": "출처 확인이 끝나야 공개할 수 있어요."
        }))));
    }
    if !monitored && !corporate_source_allows_publication(program_type, &source_type) {
        return Ok(Some(bad_request(CORPORATE_SOURCE_REQUIRED)));
    }
    if let Some(twin) = twin {
        return Ok(Some(conflict(json!({
            "error": "같은 혜택이 이미 공개돼 있어요.",
            "duplicate_of": twin
        }))));
    }
    Ok(None)
}

/// POST /api/v1/admin/programs
pub async fn create_program(
    admin: AdminUser,
    State(pool): State<PgPool>,
    Json(input): Json<CreateProgramInput>,
) -> Result<Json<Program>, ApiError> {
    let program_type = validate_program_type(input.program_type)?;
    let source_type = validate_optional_plain_text(input.source_type, "source_type", 100)?
        .unwrap_or_else(|| "manual".to_string());
    let title = validate_plain_text(input.title, "title", 300)?;
    let summary = validate_optional_plain_text(input.summary, "summary", 5_000)?;
    let provider_name = validate_optional_plain_text(input.provider_name, "provider_name", 200)?;
    let official_url = validate_official_url(input.official_url)?;
    let program_status =
        validate_program_status(input.program_status.unwrap_or_else(|| "open".to_string()))?;
    let company_name = validate_optional_plain_text(input.company_name, "company_name", 200)?;
    let benefit_category =
        validate_optional_plain_text(input.benefit_category, "benefit_category", 100)?;
    let provider_kind = validate_optional_plain_text(input.provider_kind, "provider_kind", 50)?;
    validate_provider_kind(provider_kind.as_deref())?;

    validate_nonnegative_amount(input.benefit_amount_monthly, "benefit_amount_monthly")?;
    validate_nonnegative_amount(input.benefit_amount_semester, "benefit_amount_semester")?;
    validate_nonnegative_amount(input.benefit_amount_once, "benefit_amount_once")?;
    validate_age_range(input.min_age, input.max_age)?;
    let regions = canonicalize_regions(input.regions)?;

    let application_start_at = parse_optional_timestamp(
        input.application_start_at.as_deref(),
        "application_start_at",
    )?;
    let application_end_at =
        parse_optional_timestamp(input.application_end_at.as_deref(), "application_end_at")?;
    let deadline_at = parse_optional_timestamp(input.deadline_at.as_deref(), "deadline_at")?;
    let benefit_valid_until =
        parse_optional_timestamp(input.benefit_valid_until.as_deref(), "benefit_valid_until")?;
    validate_date_range(application_start_at.as_ref(), application_end_at.as_ref())?;

    let is_active = input.is_active.unwrap_or(false);
    if source_type == "corporate_official" && is_active {
        return Err(conflict(json!({
            "error": "공식 출처 혜택은 출처 검토에서 공개해 주세요."
        })));
    }
    // A corporate benefit entered as `manual` would publish as `unmonitored`
    // and never enter re-verification. Only a monitored official source or a
    // licensed feed may carry a published corporate benefit.
    if is_active && !corporate_source_allows_publication(&program_type, &source_type) {
        return Err(bad_request(CORPORATE_SOURCE_REQUIRED));
    }

    let mut tx = pool.begin().await.map_err(crate::errors::internal_error)?;
    let program = sqlx::query_as::<_, Program>(
        r#"
        INSERT INTO programs (
            id, program_type, source_type, title, summary, provider_name,
            official_url, program_status, application_start_at, application_end_at,
            benefit_amount_monthly, benefit_amount_semester, benefit_amount_once,
            min_age, max_age, regions, deadline_at, is_active,
            company_name, benefit_category, provider_kind, benefit_valid_until,
            admin_official_url, created_at, updated_at
        ) VALUES (
            gen_random_uuid(), $1, $2, $3, $4, $5, $6, $7, $8, $9,
            $10, $11, $12, $13, $14, $15, $16, $17,
            $18, $19, $20, $21,
            $6, NOW(), NOW()
        )
        RETURNING *
        "#,
    )
    .bind(&program_type)
    .bind(&source_type)
    .bind(&title)
    .bind(&summary)
    .bind(&provider_name)
    .bind(&official_url)
    .bind(program_status)
    .bind(application_start_at)
    .bind(application_end_at)
    .bind(input.benefit_amount_monthly)
    .bind(input.benefit_amount_semester)
    .bind(input.benefit_amount_once)
    .bind(input.min_age)
    .bind(input.max_age)
    .bind(regions.as_deref())
    .bind(deadline_at)
    .bind(is_active)
    .bind(&company_name)
    .bind(&benefit_category)
    .bind(&provider_kind)
    .bind(benefit_valid_until)
    .fetch_one(&mut *tx)
    .await
    .map_err(crate::errors::internal_error)?;
    log_change(
        &mut tx,
        program.id,
        admin.0.id,
        "create",
        None,
        (&Value::Null, &json!(program.title)),
        None,
    )
    .await
    .map_err(crate::errors::internal_error)?;
    // Its 기업혜택 chip (none off the tab).
    mazimi_core::corporate_categories::refresh(&mut tx, Some(&[program.id]), 1)
        .await
        .map_err(crate::errors::internal_error)?;
    tx.commit().await.map_err(crate::errors::internal_error)?;

    Ok(Json(program))
}

/// One line of `program_admin_changes`.
async fn log_change(
    connection: &mut PgConnection,
    id: Uuid,
    admin_id: Uuid,
    action: &str,
    field: Option<&str>,
    (old, new): (&Value, &Value),
    note: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO program_admin_changes
             (program_id, admin_id, action, field, old_value, new_value, note)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(admin_id)
    .bind(action)
    .bind(field)
    .bind(old)
    .bind(new)
    .bind(note)
    .execute(connection)
    .await?;
    Ok(())
}

/// The programme's fields as they are stored now, locked until commit, and
/// what its source says of them where the row keeps a record of it.
async fn lock_program(
    connection: &mut PgConnection,
    id: Uuid,
) -> Result<(Program, Value, Option<Value>), ApiError> {
    let mut program =
        sqlx::query_as::<_, Program>("SELECT * FROM programs WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(connection)
            .await
            .map_err(crate::errors::internal_error)?
            .ok_or_else(program_not_found)?;
    // As in `admin_detail`: the stored regions.
    let source = program.normalized_payload.take();
    let stored = serde_json::to_value(&program).map_err(crate::errors::internal_error)?;
    Ok((program, stored, source))
}

/// Writes `values` (field → value) to the programme.
async fn write_fields(
    connection: &mut PgConnection,
    id: Uuid,
    values: &Value,
) -> Result<(), sqlx::Error> {
    // A field that is not in `values` keeps the row's own value.
    sqlx::query(
        "UPDATE programs p SET
             program_type = r.program_type, title = r.title, summary = r.summary,
             provider_name = r.provider_name, official_url = r.official_url,
             program_status = r.program_status, application_start_at = r.application_start_at,
             application_end_at = r.application_end_at,
             benefit_amount_monthly = r.benefit_amount_monthly,
             benefit_amount_semester = r.benefit_amount_semester,
             benefit_amount_once = r.benefit_amount_once,
             min_age = r.min_age, max_age = r.max_age, regions = r.regions,
             deadline_at = r.deadline_at, company_name = r.company_name,
             benefit_category = r.benefit_category, provider_kind = r.provider_kind,
             benefit_valid_until = r.benefit_valid_until,
             -- An admin-written URL stops binding verified application
             -- destinations.
             admin_official_url = CASE
                 WHEN r.official_url IS DISTINCT FROM p.official_url THEN r.official_url
                 ELSE p.admin_official_url END,
             updated_at = now()
         FROM programs q, LATERAL jsonb_populate_record(q, $2) r
         WHERE p.id = $1 AND q.id = p.id",
    )
    .bind(id)
    .bind(values)
    .execute(&mut *connection)
    .await?;
    // Title, provider or category may have changed: its 기업혜택 chip too.
    mazimi_core::corporate_categories::refresh(connection, Some(&[id]), 1).await?;
    Ok(())
}

/// Closes the reviews of a corrected row that have no cause any more.
async fn settle_review(connection: &mut PgConnection, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE program_data_quality_issues SET status = 'resolved', resolved_at = now()
         WHERE program_id = $1 AND status <> 'resolved'
           AND issue_code IN ('corrected_field_changed', 'corrected_window_ended', 'corrected_row_merged')
           AND NOT correction_needs_review(program_id, issue_code)",
    )
    .bind(id)
    .execute(connection)
    .await?;
    Ok(())
}

/// Lets the next collection read the stored notice again. What its text and
/// districts add to ages and regions was set aside with a correction
/// (`programs_keep_operator_corrections`) and returns then, and the status
/// follows a corrected window.
async fn reread_source(connection: &mut PgConnection, id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE source_snapshots s SET normalizer_version = 0 FROM programs p
          WHERE p.id = $1 AND s.source_name = p.source_type AND s.source_id = p.source_id",
    )
    .bind(id)
    .execute(connection)
    .await?;
    Ok(())
}

/// The fields [`reread_source`] is for.
const REREAD: &[&str] = &[
    "min_age",
    "max_age",
    "regions",
    "application_start_at",
    "application_end_at",
];

/// PUT /api/v1/admin/programs/{id}
///
/// Each changed field of a collected programme becomes an operator
/// correction, which every later write of the row keeps
/// (`programs_keep_operator_corrections`), also when the source's own record
/// holds that value: a later step had replaced it.
pub async fn update_program(
    admin: AdminUser,
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Json(input): Json<UpdateProgramInput>,
) -> Result<Json<Value>, ApiError> {
    let note = validate_optional_plain_text(input.note, "note", 1_000)?;
    let mut wanted = Vec::with_capacity(input.fields.len());
    for (field, value) in input.fields {
        let value = validate_field(&field, value)?;
        wanted.push((field, value));
    }

    let mut tx = pool.begin().await.map_err(crate::errors::internal_error)?;
    let (existing, stored, source) = lock_program(&mut tx, id).await?;
    wanted.retain(|(field, value)| !same_value(field, value, &stored[field.as_str()]));
    let mut conflicts = Vec::new();
    for (field, _) in &wanted {
        let Some(seen) = input.base.get(field) else {
            return Err(bad_request(
                "화면이 오래됐어요. 새로 고친 뒤 다시 저장해 주세요.",
            ));
        };
        let current = &stored[field.as_str()];
        if !same_value(field, seen, current) {
            conflicts.push(json!({"field": field, "seen": seen, "current": current}));
        }
    }
    if !conflicts.is_empty() {
        return Err(conflict(json!({
            "error": "그사이 다른 곳에서 값이 바뀌었어요.",
            "conflicts": conflicts
        })));
    }
    if wanted.is_empty() {
        return admin_detail(&pool, id).await.map(Json);
    }

    let changed = |names: &[&str]| wanted.iter().any(|(f, _)| names.contains(&f.as_str()));
    let mut merged = stored.clone();
    for (field, value) in &wanted {
        merged[field.as_str()] = value.clone();
    }
    let merged: Program = serde_json::from_value(merged).map_err(crate::errors::internal_error)?;
    if changed(&["min_age", "max_age"]) {
        validate_age_range(merged.min_age, merged.max_age)?;
    }
    if changed(&["application_start_at", "application_end_at"]) {
        validate_date_range(
            merged.application_start_at.as_ref(),
            merged.application_end_at.as_ref(),
        )?;
    }
    if changed(&["title"]) {
        refuse_redeem_brand_title(&mut tx, id, &merged.title).await?;
    }
    if existing.is_active && changed(&["program_type"]) {
        if let Some(refusal) = publication_refusal(&mut tx, id, &merged.program_type)
            .await
            .map_err(crate::errors::internal_error)?
        {
            return Err(refusal);
        }
    }

    let collected = existing.source_type != "manual";
    for (field, value) in &wanted {
        let old = &stored[field.as_str()];
        if collected {
            let said = source
                .as_ref()
                .and_then(|source| source.get(field.as_str()))
                .unwrap_or(old);
            correct_field(
                &mut tx,
                id,
                admin.0.id,
                field,
                (value, said),
                note.as_deref(),
            )
            .await?;
        }
        log_change(
            &mut tx,
            id,
            admin.0.id,
            "edit",
            Some(field.as_str()),
            (old, value),
            note.as_deref(),
        )
        .await
        .map_err(crate::errors::internal_error)?;
    }
    let values: serde_json::Map<String, Value> = wanted.iter().cloned().collect();
    write_fields(&mut tx, id, &Value::Object(values))
        .await
        .map_err(crate::errors::internal_error)?;
    if collected && changed(REREAD) {
        reread_source(&mut tx, id)
            .await
            .map_err(crate::errors::internal_error)?;
    }
    settle_review(&mut tx, id)
        .await
        .map_err(crate::errors::internal_error)?;
    tx.commit().await.map_err(crate::errors::internal_error)?;
    admin_detail(&pool, id).await.map(Json)
}

/// An issuer's offer is not titled by the brand it is redeemed at
/// (`check_issuer_redeem`, which would refuse the commit).
async fn refuse_redeem_brand_title(
    connection: &mut PgConnection,
    id: Uuid,
    title: &str,
) -> Result<(), ApiError> {
    let refused: bool = sqlx::query_scalar("SELECT title_names_redeem_brand($1, $2)")
        .bind(id)
        .bind(title)
        .fetch_one(connection)
        .await
        .map_err(crate::errors::internal_error)?;
    if refused {
        return Err(invalid(
            "title",
            "혜택을 쓰는 곳의 이름으로 시작할 수 없어요. 혜택을 주는 곳부터 써 주세요.",
        ));
    }
    Ok(())
}

/// Stores `value` as the operator's correction of `field`, over an approved
/// AI value too. `said` is what the source says when no earlier correction records it.
async fn correct_field(
    connection: &mut PgConnection,
    id: Uuid,
    admin_id: Uuid,
    field: &str,
    (value, said): (&Value, &Value),
    note: Option<&str>,
) -> Result<(), ApiError> {
    let recorded: Option<Value> = sqlx::query_scalar(
        "SELECT COALESCE(source_now, source_value) FROM program_ai_field_overrides
         WHERE program_id = $1 AND field = $2 AND origin <> 'ai'",
    )
    .bind(id)
    .bind(field)
    .fetch_optional(&mut *connection)
    .await
    .map_err(crate::errors::internal_error)?;
    let said = recorded.as_ref().unwrap_or(said);
    // int_value and timestamp_value repeat the value for the previous
    // release, which clears a row whose value differs from the programme's.
    sqlx::query(
        "INSERT INTO program_ai_field_overrides
             (program_id, field, origin, operator_value, source_value, int_value,
              timestamp_value, approved_by, approved_at, note)
         VALUES ($1, $2, 'operator', $3, $4,
             CASE WHEN $2 IN ('min_age', 'max_age') THEN ($3::jsonb #>> '{}')::int END,
             CASE WHEN $2 IN ('application_start_at', 'application_end_at')
                  THEN ($3::jsonb #>> '{}')::timestamptz END,
             $5, now(), $6)
         ON CONFLICT (program_id, field) DO UPDATE SET
             origin = 'operator', operator_value = EXCLUDED.operator_value,
             source_value = EXCLUDED.source_value, source_now = NULL, source_changed_at = NULL,
             int_value = EXCLUDED.int_value, timestamp_value = EXCLUDED.timestamp_value,
             raw_payload_md5 = NULL, candidate_id = NULL,
             approved_by = EXCLUDED.approved_by, approved_at = EXCLUDED.approved_at,
             note = EXCLUDED.note",
    )
    .bind(id)
    .bind(field)
    .bind(value)
    .bind(said)
    .bind(admin_id)
    .bind(note)
    .execute(connection)
    .await
    .map_err(crate::errors::internal_error)?;
    Ok(())
}

/// POST /api/v1/admin/programs/{id}/corrections/{field}
///
/// `use_source` ends a correction and takes the source's value; `keep`
/// confirms it against what the source says now, and applies it again when it
/// was set aside. A corrected other half that the source's value does not fit
/// is set aside by `programs_keep_operator_corrections`.
pub async fn settle_correction(
    admin: AdminUser,
    State(pool): State<PgPool>,
    Path((id, field)): Path<(Uuid, String)>,
    Json(input): Json<SettleCorrectionInput>,
) -> Result<Json<Value>, ApiError> {
    if !matches!(input.action.as_str(), "keep" | "use_source") {
        return Err(bad_request("action must be keep or use_source"));
    }
    let mut tx = pool.begin().await.map_err(crate::errors::internal_error)?;
    let (existing, stored, _) = lock_program(&mut tx, id).await?;
    let correction: Option<(Value, Value, bool)> = sqlx::query_as(
        "SELECT operator_value, COALESCE(source_now, source_value),
                program_field_value(field, COALESCE(source_now, source_value))
                    = program_field_value(field, $3)
         FROM program_ai_field_overrides
         WHERE program_id = $1 AND field = $2 AND origin <> 'ai'",
    )
    .bind(id)
    .bind(&field)
    .bind(&input.source_value)
    .fetch_optional(&mut *tx)
    .await
    .map_err(crate::errors::internal_error)?;
    let Some((value, said, seen)) = correction else {
        return Err(conflict(
            json!({"error": "이미 풀린 수정이에요. 화면을 새로 고쳐 주세요."}),
        ));
    };
    if !seen {
        return Err(conflict(json!({
            "error": "그사이 원본 값이 바뀌었어요.",
            "conflicts": [{"field": field, "seen": input.source_value, "current": said}]
        })));
    }
    let keep = input.action == "keep";
    let other = [
        ("application_start_at", "application_end_at"),
        ("min_age", "max_age"),
    ]
    .into_iter()
    .find_map(|(low, high)| match field.as_str() {
        f if f == low => Some(high),
        f if f == high => Some(low),
        _ => None,
    });
    let other_corrected: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM program_ai_field_overrides
                         WHERE program_id = $1 AND field = $2 AND origin = 'operator')",
    )
    .bind(id)
    .bind(other)
    .fetch_one(&mut *tx)
    .await
    .map_err(crate::errors::internal_error)?;
    if keep || !other_corrected {
        let mut merged = stored.clone();
        merged[field.as_str()] = if keep { value.clone() } else { said.clone() };
        let merged: Program =
            serde_json::from_value(merged).map_err(crate::errors::internal_error)?;
        validate_age_range(merged.min_age, merged.max_age)
            .and_then(|()| {
                validate_date_range(
                    merged.application_start_at.as_ref(),
                    merged.application_end_at.as_ref(),
                )
            })
            .map_err(|refusal| match field.as_str() {
                _ if keep => refusal,
                // The row may stand on a later round than the source's record.
                "application_start_at" | "application_end_at" => invalid(
                    &field,
                    "원본 값이 지금 신청 기간과 맞지 않아요. 날짜를 직접 고쳐 주세요.",
                ),
                _ => invalid(
                    &field,
                    "원본 값이 지금 나이 조건과 맞지 않아요. 나이를 직접 고쳐 주세요.",
                ),
            })?;
        if field == "title" {
            refuse_redeem_brand_title(&mut tx, id, &merged.title).await?;
        }
    }
    if keep {
        sqlx::query(
            "UPDATE program_ai_field_overrides
             SET origin = 'operator', source_value = COALESCE(source_now, source_value), source_now = NULL,
                 source_changed_at = NULL, approved_by = $3, approved_at = now()
             WHERE program_id = $1 AND field = $2",
        )
        .bind(id)
        .bind(&field)
        .bind(admin.0.id)
        .execute(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;
        write_fields(&mut tx, id, &json!({ field.as_str(): value }))
            .await
            .map_err(crate::errors::internal_error)?;
        if REREAD.contains(&field.as_str()) {
            reread_source(&mut tx, id)
                .await
                .map_err(crate::errors::internal_error)?;
        }
        log_change(
            &mut tx,
            id,
            admin.0.id,
            "keep",
            Some(&field),
            (&said, &value),
            None,
        )
        .await
        .map_err(crate::errors::internal_error)?;
    } else {
        // A corporate programme's type decides whether it may be shown.
        if field == "program_type" && existing.is_active {
            let program_type = said.as_str().unwrap_or_default();
            if let Some(refusal) = publication_refusal(&mut tx, id, program_type)
                .await
                .map_err(crate::errors::internal_error)?
            {
                return Err(refusal);
            }
        }
        sqlx::query("DELETE FROM program_ai_field_overrides WHERE program_id = $1 AND field = $2")
            .bind(id)
            .bind(&field)
            .execute(&mut *tx)
            .await
            .map_err(crate::errors::internal_error)?;
        write_fields(&mut tx, id, &json!({ field.as_str(): said }))
            .await
            .map_err(crate::errors::internal_error)?;
        if REREAD.contains(&field.as_str()) {
            reread_source(&mut tx, id)
                .await
                .map_err(crate::errors::internal_error)?;
        }
        log_change(
            &mut tx,
            id,
            admin.0.id,
            "lift",
            Some(&field),
            (&stored[field.as_str()], &said),
            None,
        )
        .await
        .map_err(crate::errors::internal_error)?;
    }
    settle_review(&mut tx, id)
        .await
        .map_err(crate::errors::internal_error)?;
    tx.commit().await.map_err(crate::errors::internal_error)?;
    admin_detail(&pool, id).await.map(Json)
}

/// PUT /api/v1/admin/programs/{id}/brands
///
/// Replaces the redeemable brand set atomically. The first brand is marked as
/// primary so clients have a deterministic logo/name to display.
pub async fn set_program_brands(
    _admin: AdminUser,
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Json(input): Json<SetProgramBrandsInput>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if input.brand_ids.len() > 50 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "A program can link at most 50 brands" })),
        ));
    }

    let mut seen = HashSet::new();
    let brand_ids: Vec<Uuid> = input
        .brand_ids
        .into_iter()
        .filter(|brand_id| seen.insert(*brand_id))
        .collect();

    let program_exists =
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM programs WHERE id = $1)")
            .bind(id)
            .fetch_one(&pool)
            .await
            .map_err(crate::errors::internal_error)?;
    if !program_exists {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Program not found" })),
        ));
    }

    if !brand_ids.is_empty() {
        let existing_count = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM brands WHERE id = ANY($1::uuid[]) AND is_active = true",
        )
        .bind(&brand_ids)
        .fetch_one(&pool)
        .await
        .map_err(crate::errors::internal_error)?;
        if existing_count != brand_ids.len() as i64 {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "One or more brands do not exist" })),
            ));
        }
    }

    let mut tx = pool.begin().await.map_err(crate::errors::internal_error)?;
    sqlx::query("DELETE FROM program_brands WHERE program_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;

    if !brand_ids.is_empty() {
        sqlx::query(
            "INSERT INTO program_brands (program_id, brand_id, relationship_type, is_primary)
             SELECT $1, item.brand_id, 'redeemable_at', item.ordinality = 1
             FROM unnest($2::uuid[]) WITH ORDINALITY AS item(brand_id, ordinality)",
        )
        .bind(id)
        .bind(&brand_ids)
        .execute(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;
    }

    tx.commit().await.map_err(crate::errors::internal_error)?;

    Ok(Json(json!({
        "program_id": id,
        "brand_ids": brand_ids
    })))
}

/// POST /api/v1/admin/programs/{id}/publish
///
/// Hiding always works. Publishing is refused when the row was retired again
/// after the operator looked at it.
pub async fn set_published(
    admin: AdminUser,
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Json(input): Json<SetPublishedInput>,
) -> Result<Json<Value>, ApiError> {
    let mut tx = pool.begin().await.map_err(crate::errors::internal_error)?;
    let (is_active, retired_at, retirement_reason, program_type) = sqlx::query_as::<
        _,
        (
            bool,
            Option<chrono::DateTime<chrono::Utc>>,
            Option<String>,
            String,
        ),
    >(
        "SELECT is_active, retired_at, retirement_reason, program_type
         FROM programs WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(crate::errors::internal_error)?
    .ok_or_else(program_not_found)?;

    let done = if input.is_active {
        is_active
    } else {
        !is_active && retirement_reason.as_deref() == Some("manual")
    };
    if !done {
        if input.is_active {
            if retired_at != input.seen_retired_at {
                return Err(conflict(json!({
                    "error": "그사이 다시 숨겨졌어요. 이유를 확인한 뒤 공개해 주세요.",
                    "retired_at": retired_at,
                    "retirement_reason": retirement_reason
                })));
            }
            if let Some(refusal) = publication_refusal(&mut tx, id, &program_type)
                .await
                .map_err(crate::errors::internal_error)?
            {
                return Err(refusal);
            }
        }
        // Publishing clears any earlier retirement; unpublishing is an operator
        // hold (`manual`) that automatic lifecycle never reverses.
        sqlx::query(
            "UPDATE programs SET is_active = $1,
                 retired_at = CASE WHEN $1 THEN NULL ELSE now() END,
                 retirement_reason = CASE WHEN $1 THEN NULL ELSE 'manual' END,
                 updated_at = now()
             WHERE id = $2",
        )
        .bind(input.is_active)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;
        log_change(
            &mut tx,
            id,
            admin.0.id,
            if input.is_active { "publish" } else { "hide" },
            None,
            (&json!(retirement_reason), &Value::Null),
            None,
        )
        .await
        .map_err(crate::errors::internal_error)?;
        tx.commit().await.map_err(crate::errors::internal_error)?;
    }
    admin_detail(&pool, id).await.map(Json)
}

/// GET /api/v1/admin/stats
pub async fn get_stats(
    _admin: AdminUser,
    State(pool): State<PgPool>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let total_programs: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM programs")
        .fetch_one(&pool)
        .await
        .map_err(crate::errors::internal_error)?;

    let active_programs: (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM programs WHERE is_active = true")
            .fetch_one(&pool)
            .await
            .map_err(crate::errors::internal_error)?;

    let total_users: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
        .fetch_one(&pool)
        .await
        .map_err(crate::errors::internal_error)?;

    let monitored_programs = sqlx::query_scalar::<_, i64>(
        "SELECT count(DISTINCT program_id) FROM program_source_monitors",
    )
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    let source_reviews_pending = super::source_queue::pending(&pool)
        .await
        .map_err(crate::errors::internal_error)?
        .len();
    let overdue_source_monitors = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM program_source_monitors
         WHERE verification_state = 'current' AND review_due_at <= now()",
    )
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    let (open_operational_events, open_data_quality_issues) = sqlx::query_as::<_, (i64, i64)>(
        "SELECT
             (SELECT count(*) FROM operational_events WHERE status <> 'resolved'),
             (SELECT count(*) FROM program_data_quality_issues WHERE status = 'open')",
    )
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;

    Ok(Json(json!({
        "total_programs": total_programs.0,
        "active_programs": active_programs.0,
        "total_users": total_users.0,
        "monitored_programs": monitored_programs,
        "source_reviews_pending": source_reviews_pending,
        "overdue_source_monitors": overdue_source_monitors,
        "open_operational_events": open_operational_events,
        "open_data_quality_issues": open_data_quality_issues
    })))
}
