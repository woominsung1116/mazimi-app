use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use mazimi_core::models::UserProgramState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::HashMap;
use uuid::Uuid;

use crate::auth::AuthUser;

const VALID_STATES: &[&str] = &[
    "interested",
    "planning",
    "applying",
    "applied",
    "waiting",
    "received",
    "abandoned",
];

// ── Request / response types ──

#[derive(Debug, Deserialize)]
pub struct UpsertStateRequest {
    pub state: String,
    pub memo: Option<String>,
}

/// Body for PUT /api/v1/my/applications/{program_id}
#[derive(Debug, Deserialize)]
pub struct UpdateStatusRequest {
    pub status: String,
    pub memo: Option<String>,
}

/// Body for PUT /api/v1/my/applications/{program_id}/hidden
#[derive(Debug, Deserialize)]
pub struct HiddenRequest {
    pub hidden: bool,
}

#[derive(Debug, Serialize)]
pub struct StateHistoryEntry {
    pub state: String,
    pub memo: Option<String>,
    pub changed_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct ApplicationDetail {
    pub program_id: Uuid,
    pub program_title: String,
    pub current_status: String,
    pub memo: Option<String>,
    pub applied_at: Option<DateTime<Utc>>,
    pub result_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
    pub history: Vec<StateHistoryEntry>,
    /// Journey outcome: `checking`, `unknown` or `reported_applied`.
    pub submission_check: Option<String>,
    /// One status for every client, derived from the user-recorded state and
    /// the journey outcome. Both are self-reported; nothing here is an
    /// institution-verified receipt.
    pub display_status: String,
    pub display_label: &'static str,
    /// The programme's provider (or company), for the 신청 이력 card subtitle
    /// (Figma 34068:3827). Only on the list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    /// The programme's summary cleaned for display, the card body (34068:3831).
    /// Only on the list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_display: Option<String>,
    /// The programme is no longer provided (금융 콘텐츠 운영 E안): the user's
    /// own record stays, with no summary, provider or snapshot, and the
    /// approved official page instead.
    pub withheld: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_info: Option<&'static mazimi_core::external_info::ExternalInfo>,
}

/// One 신청 이력 card: the record plus the programme facts the card shows,
/// each as the catalogue and the detail page serve it. Empty for a
/// programme no longer provided.
#[derive(Debug, Serialize)]
pub struct ApplicationListItem {
    #[serde(flatten)]
    pub detail: ApplicationDetail,
    /// `field_category` of the catalogue list.
    pub category: Option<String>,
    /// The detail page's region line (`programRegionsLabel`): none for a
    /// school's own offer or an unrecorded region list.
    pub region_label: Option<String>,
    /// `deadline_date` of the detail page.
    pub deadline: Option<chrono::NaiveDate>,
    /// Start of the intake `deadline` belongs to, and the programme's state on
    /// the day of the request: a benefit not open yet shows when it opens.
    pub application_start_at: Option<DateTime<Utc>>,
    pub program_status: Option<String>,
    /// The current stage of `GET /programs/{id}/progress`; none when every
    /// stage is done.
    pub stage_label: Option<&'static str>,
    /// Names of the detail page's `required_documents`.
    pub required_documents: Vec<String>,
}

// ── Helpers ──

/// Settled states are the user's own final word; an unconfirmed journey must
/// not override them.
fn settled(state: &str) -> bool {
    matches!(state, "applied" | "waiting" | "received")
}

pub fn display_status(state: &str, journey_outcome: Option<&str>) -> (String, &'static str) {
    let status = match journey_outcome {
        Some("unknown") if !settled(state) => "submission_unconfirmed",
        _ => state,
    };
    let label = match status {
        "interested" => "관심",
        "planning" => "신청 예정",
        "applying" => "신청 준비 중",
        "applied" => "신청 완료 · 직접 기록",
        "waiting" => "결과 대기",
        "received" => "수혜 완료",
        "abandoned" => "진행 중단 · 직접 기록",
        "submission_unconfirmed" => "접수 여부 확인 필요",
        _ => "상태 확인 필요",
    };
    (status.to_owned(), label)
}

fn invalid_state_error(state: &str) -> (StatusCode, Json<Value>) {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({
            "error": format!(
                "Invalid status '{}'. Valid values: {}",
                state,
                VALID_STATES.join(", ")
            )
        })),
    )
}

fn db_error(e: sqlx::Error) -> (StatusCode, Json<Value>) {
    crate::errors::internal_error(e)
}

fn program_not_found() -> (StatusCode, Json<Value>) {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "혜택을 찾을 수 없어요." })),
    )
}

/// Saving a state for a programme that does not exist is a 404.
fn state_error(e: sqlx::Error) -> (StatusCode, Json<Value>) {
    let unknown_program = e
        .as_database_error()
        .and_then(|e| e.constraint())
        .is_some_and(|name| name == "user_program_states_program_id_fkey");
    if unknown_program {
        program_not_found()
    } else {
        db_error(e)
    }
}

/// Fetch history rows for a (user, program) pair, newest first.
async fn fetch_history(
    pool: &PgPool,
    user_id: Uuid,
    program_id: Uuid,
) -> Result<Vec<StateHistoryEntry>, (StatusCode, Json<Value>)> {
    let rows = sqlx::query_as::<_, (String, Option<String>, DateTime<Utc>)>(
        r#"
        SELECT state, memo, changed_at
        FROM   user_program_state_history
        WHERE  user_id = $1 AND program_id = $2
        ORDER  BY changed_at DESC
        "#,
    )
    .bind(user_id)
    .bind(program_id)
    .fetch_all(pool)
    .await
    .map_err(db_error)?;

    Ok(rows
        .into_iter()
        .map(|(state, memo, changed_at)| StateHistoryEntry {
            state,
            memo,
            changed_at,
        })
        .collect())
}

/// The most history rows one member keeps for one programme. Nobody records
/// this many real changes; a client that repeats itself stops here. The
/// current state and memo are always saved, and no stored row is deleted.
const MAX_HISTORY: i64 = 200;

/// Append one row to the history table when the state or the memo differs from
/// the newest row, up to [`MAX_HISTORY`] rows. The caller holds the lock of
/// the member's `user_program_states` row, so two saves never compare with
/// the same newest row.
async fn record_history(
    connection: &mut sqlx::PgConnection,
    user_id: Uuid,
    program_id: Uuid,
    state: &str,
    memo: Option<&str>,
) -> Result<(), (StatusCode, Json<Value>)> {
    sqlx::query(
        r#"
        INSERT INTO user_program_state_history (user_id, program_id, state, memo, changed_at)
        SELECT $1, $2, $3, $4, clock_timestamp()
         WHERE NOT EXISTS (
                   SELECT 1 FROM (
                       SELECT state, memo FROM user_program_state_history
                        WHERE user_id = $1 AND program_id = $2
                        ORDER BY changed_at DESC LIMIT 1) newest
                    WHERE newest.state = $3 AND newest.memo IS NOT DISTINCT FROM $4)
           AND (SELECT count(*) FROM user_program_state_history
                 WHERE user_id = $1 AND program_id = $2) < $5
        "#,
    )
    .bind(user_id)
    .bind(program_id)
    .bind(state)
    .bind(memo)
    .bind(MAX_HISTORY)
    .execute(connection)
    .await
    .map_err(db_error)?;
    Ok(())
}

/// A programme row of the list with its stored field category.
#[derive(sqlx::FromRow)]
struct ListedProgram {
    #[sqlx(flatten)]
    program: mazimi_core::models::Program,
    field_category: Option<String>,
}

/// The detail page's region line (`programRegionsLabel` in the app): none
/// for a school's own offer, whose region says nothing about eligibility,
/// or for an unrecorded region list.
fn region_label(program: &mazimi_core::models::Program) -> Option<String> {
    if program.program_type == "campus_benefit" {
        return None;
    }
    let regions = program.shown_regions()?;
    mazimi_core::regions_display(regions.iter().map(String::as_str))
}

// ── Handlers ──

/// The withheld reason of a programme's source (`withheld_program_sources`,
/// 금융 콘텐츠 운영 E안), for the user's own records of it.
pub(crate) async fn withheld_reason<'c>(
    executor: impl sqlx::PgExecutor<'c>,
    program_id: Uuid,
) -> Result<Option<String>, (StatusCode, Json<Value>)> {
    sqlx::query_scalar(
        "SELECT w.reason FROM programs p JOIN withheld_program_sources w ON w.source_type = p.source_type WHERE p.id = $1",
    )
    .bind(program_id)
    .fetch_optional(executor)
    .await
    .map_err(db_error)
}

/// No new record for a programme no longer provided: a status the user
/// already tracks can still change; none is started.
async fn refuse_new_withheld(
    connection: &mut sqlx::PgConnection,
    user_id: Uuid,
    program_id: Uuid,
) -> Result<(), (StatusCode, Json<Value>)> {
    if withheld_reason(&mut *connection, program_id)
        .await?
        .is_none()
    {
        return Ok(());
    }
    let tracked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM user_program_states WHERE user_id=$1 AND program_id=$2)",
    )
    .bind(user_id)
    .bind(program_id)
    .fetch_one(&mut *connection)
    .await
    .map_err(db_error)?;
    if tracked {
        return Ok(());
    }
    Err(program_not_found())
}

/// POST /api/v1/programs/{program_id}/state
///
/// Upsert user program state.
/// The authenticated user's ID is taken from the JWT — no client-supplied user_id accepted.
pub async fn upsert_state(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Path(program_id): Path<Uuid>,
    Json(payload): Json<UpsertStateRequest>,
) -> Result<Json<UserProgramState>, (StatusCode, Json<Value>)> {
    if !VALID_STATES.contains(&payload.state.as_str()) {
        return Err(invalid_state_error(&payload.state));
    }

    if payload
        .memo
        .as_ref()
        .is_some_and(|memo| memo.chars().count() > 2000)
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"Memo must be at most 2000 characters"})),
        ));
    }
    let user_id = auth_user.id;
    let mut tx = pool.begin().await.map_err(db_error)?;
    refuse_new_withheld(&mut tx, user_id, program_id).await?;

    let record = sqlx::query_as::<_, UserProgramState>(
        r#"
        INSERT INTO user_program_states (user_id, program_id, state, memo, applied_at, result_at, updated_at)
        VALUES ($1, $2, $3, $4, CASE WHEN $3 = 'applied' THEN now() END,
                CASE WHEN $3 IN ('received','abandoned') THEN now() END, now())
        ON CONFLICT (user_id, program_id) DO UPDATE SET
            state      = EXCLUDED.state,
            memo       = EXCLUDED.memo,
            applied_at = COALESCE(user_program_states.applied_at, EXCLUDED.applied_at),
            result_at  = COALESCE(user_program_states.result_at, EXCLUDED.result_at),
            hidden_at  = NULL,
            updated_at = now()
        RETURNING *
        "#,
    )
    .bind(user_id)
    .bind(program_id)
    .bind(&payload.state)
    .bind(&payload.memo)
    .fetch_one(&mut *tx)
    .await
    .map_err(state_error)?;

    record_history(
        &mut tx,
        user_id,
        program_id,
        &payload.state,
        payload.memo.as_deref(),
    )
    .await?;

    tx.commit().await.map_err(db_error)?;
    Ok(Json(record))
}

/// GET /api/v1/my/applications
///
/// Returns all programs the user has a status for and has not hidden, with
/// program title and per-entry state-change history.
/// The authenticated user's ID is taken from the JWT.
pub async fn list_applications(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth_user.id;

    // (program_id, program_title, state, memo, applied_at, result_at, updated_at, provider, summary, withheld reason)
    type AppRow = (
        Uuid,
        String,
        String,
        Option<String>,
        Option<DateTime<Utc>>,
        Option<DateTime<Utc>>,
        DateTime<Utc>,
        Option<String>,
        Option<String>,
        Option<String>,
    );

    let rows = sqlx::query_as::<_, AppRow>(
        r#"
        SELECT
            ups.program_id,
            COALESCE((SELECT a.program->>'title' FROM application_program_snapshots a WHERE a.user_id=ups.user_id AND a.program_id=ups.program_id),p.title) AS program_title,
            ups.state,
            ups.memo,
            ups.applied_at,
            ups.result_at,
            ups.updated_at,
            COALESCE(NULLIF(BTRIM(p.provider_name), ''), NULLIF(BTRIM(p.company_name), '')) AS provider_name,
            p.summary,
            (SELECT w.reason FROM withheld_program_sources w WHERE w.source_type = p.source_type) AS withheld_reason
        FROM   user_program_states ups
        JOIN   programs p ON p.id = ups.program_id
        WHERE  ups.user_id = $1 AND ups.hidden_at IS NULL
        ORDER  BY ups.updated_at DESC
        "#,
    )
    .bind(user_id)
    .fetch_all(&pool)
    .await
    .map_err(db_error)?;

    // Batch-load all history rows for this user in one query to avoid N+1.
    let all_history_rows = sqlx::query_as::<_, (Uuid, String, Option<String>, DateTime<Utc>)>(
        r#"
        SELECT program_id, state, memo, changed_at
        FROM   user_program_state_history
        WHERE  user_id = $1
        ORDER  BY changed_at DESC
        "#,
    )
    .bind(user_id)
    .fetch_all(&pool)
    .await
    .map_err(db_error)?;

    let mut history_map: HashMap<Uuid, Vec<StateHistoryEntry>> = HashMap::new();
    for (pid, state, memo, changed_at) in all_history_rows {
        history_map.entry(pid).or_default().push(StateHistoryEntry {
            state,
            memo,
            changed_at,
        });
    }

    let journey_rows: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT program_id,outcome FROM application_journeys WHERE user_id=$1")
            .bind(user_id)
            .fetch_all(&pool)
            .await
            .map_err(db_error)?;
    let mut journey_map: HashMap<Uuid, String> = journey_rows.into_iter().collect();

    // Programme facts of the cards, read once for every row.
    let ids: Vec<Uuid> = rows.iter().map(|row| row.0).collect();
    let mut programs = sqlx::query_as::<_, ListedProgram>(&format!(
        "SELECT {}, field_category, {} FROM programs p WHERE id = ANY($1)",
        super::programs::PROGRAM_COLUMNS,
        mazimi_core::intake::STORED_SQL
    ))
    .bind(&ids)
    .fetch_all(&pool)
    .await
    .map_err(db_error)?;
    let now = Utc::now();
    for row in &mut programs {
        row.program.apply_intake(now);
    }
    let mut connection = pool.acquire().await.map_err(db_error)?;
    let listed: Vec<&mazimi_core::models::Program> =
        programs.iter().map(|row| &row.program).collect();
    let mut documents = crate::services::required_documents::names(&mut connection, &listed)
        .await
        .map_err(db_error)?;
    let mut program_map: HashMap<Uuid, ListedProgram> = programs
        .into_iter()
        .map(|row| (row.program.id, row))
        .collect();

    let mut items: Vec<ApplicationListItem> = Vec::with_capacity(rows.len());
    for (
        program_id,
        program_title,
        state,
        memo,
        applied_at,
        result_at,
        updated_at,
        provider_name,
        summary,
        withheld_reason,
    ) in rows
    {
        let external_info = withheld_reason
            .as_deref()
            .and_then(mazimi_core::withheld::official_info_for);
        let withheld = withheld_reason.is_some();
        let history = history_map.remove(&program_id).unwrap_or_default();
        let submission_check = journey_map.remove(&program_id);
        let (display_status, display_label) = display_status(&state, submission_check.as_deref());
        let program = program_map.remove(&program_id).filter(|_| !withheld);
        // The same stages as GET /programs/{id}/progress (none when withheld).
        let stage_label = match program {
            Some(_) => crate::services::application_procedure::progress(
                &mut connection,
                user_id,
                program_id,
            )
            .await?
            .and_then(|progress| {
                mazimi_core::application_procedure::stages(&progress)
                    .into_iter()
                    .find(|stage| {
                        stage.state == mazimi_core::application_procedure::StageState::Current
                    })
                    .map(|stage| stage.label)
            }),
            None => None,
        };
        let required_documents = match program {
            Some(_) => documents.remove(&program_id).unwrap_or_default(),
            None => Vec::new(),
        };
        let (category, region_label, deadline, application_start_at, program_status) = match program
        {
            Some(row) => (
                row.field_category,
                region_label(&row.program),
                row.program.deadline_date(),
                row.program.application_start_at,
                Some(row.program.program_status),
            ),
            None => (None, None, None, None, None),
        };
        items.push(ApplicationListItem {
            detail: ApplicationDetail {
                program_id,
                program_title,
                current_status: state,
                memo,
                applied_at,
                result_at,
                updated_at,
                history,
                submission_check,
                display_status,
                display_label,
                provider_name: provider_name.filter(|_| !withheld),
                summary_display: if withheld {
                    None
                } else {
                    mazimi_core::display_text::normalize(summary.as_deref()).display
                },
                withheld,
                external_info,
            },
            category,
            region_label,
            deadline,
            application_start_at,
            program_status,
            stage_label,
            required_documents,
        });
    }

    Ok(Json(json!({
        "total": items.len(),
        "items": items,
    })))
}

/// PUT /api/v1/my/applications/{program_id}/hidden
///
/// Hides the user's record from the list (`{"hidden": true}`) or shows it
/// again (`false`). 204; 404 when the user has no record for the programme.
/// A hidden record keeps its status and history; a new status shows it.
pub async fn set_hidden(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Path(program_id): Path<Uuid>,
    Json(payload): Json<HiddenRequest>,
) -> Result<StatusCode, (StatusCode, Json<Value>)> {
    let updated = sqlx::query(
        "UPDATE user_program_states
         SET hidden_at = CASE WHEN $3 THEN COALESCE(hidden_at, now()) END
         WHERE user_id = $1 AND program_id = $2",
    )
    .bind(auth_user.id)
    .bind(program_id)
    .bind(payload.hidden)
    .execute(&pool)
    .await
    .map_err(db_error)?
    .rows_affected();
    if updated == 0 {
        return Err((
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Application status not found" })),
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// GET /api/v1/my/applications/{program_id}
///
/// Returns status and full history for a single (user, program) pair.
/// The authenticated user's ID is taken from the JWT.
pub async fn get_application(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Path(program_id): Path<Uuid>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let user_id = auth_user.id;

    // (program_title, state, memo, applied_at, result_at, updated_at)
    type AppRow = (
        String,
        String,
        Option<String>,
        Option<DateTime<Utc>>,
        Option<DateTime<Utc>>,
        DateTime<Utc>,
    );

    let row = sqlx::query_as::<_, AppRow>(
        r#"
        SELECT
            COALESCE((SELECT a.program->>'title' FROM application_program_snapshots a WHERE a.user_id=ups.user_id AND a.program_id=ups.program_id),p.title) AS program_title,
            ups.state,
            ups.memo,
            ups.applied_at,
            ups.result_at,
            ups.updated_at
        FROM   user_program_states ups
        JOIN   programs p ON p.id = ups.program_id
        WHERE  ups.user_id = $1 AND ups.program_id = $2
        "#,
    )
    .bind(user_id)
    .bind(program_id)
    .fetch_optional(&pool)
    .await
    .map_err(db_error)?;

    let (program_title, state, memo, applied_at, result_at, updated_at) = match row {
        Some(r) => r,
        None => {
            return Err((
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "Application status not found" })),
            ))
        }
    };

    let history = fetch_history(&pool, user_id, program_id).await?;
    let withheld_reason = withheld_reason(&pool, program_id).await?;
    let withheld = withheld_reason.is_some();

    let journey = super::journeys::find(&pool, user_id, program_id).await?;
    let submission_check = journey.as_ref().map(|j| j.outcome.clone());
    let (display_status, display_label) = display_status(&state, submission_check.as_deref());
    let detail = ApplicationDetail {
        program_id,
        program_title,
        current_status: state,
        memo,
        applied_at,
        result_at,
        updated_at,
        history,
        submission_check,
        display_status,
        display_label,
        provider_name: None,
        summary_display: None,
        withheld,
        external_info: withheld_reason
            .as_deref()
            .and_then(mazimi_core::withheld::official_info_for),
    };
    if withheld {
        // The record and its history only: no captured programme content.
        let mut response = json!(detail);
        response["snapshot"] = Value::Null;
        response["journey"] = Value::Null;
        return Ok(Json(response));
    }

    let snapshot = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object('program',program,'captured_at',captured_at,'capture_reason',capture_reason) FROM application_program_snapshots WHERE user_id=$1 AND program_id=$2")
        .bind(user_id).bind(program_id).fetch_optional(&pool).await.map_err(db_error)?;
    let mut response = json!(detail);
    response["snapshot"] = json!(snapshot);
    response["journey"] = json!(journey);
    Ok(Json(response))
}

/// PUT /api/v1/my/applications/{program_id}
///
/// Update the application status for one program.  Automatically sets
/// `applied_at` on first transition to "applied" and `result_at` on first
/// transition to "received" or "abandoned".  A change appends a history row.
/// The authenticated user's ID is taken from the JWT.
///
/// Body: `{ "status": "applying", "memo": "optional note" }`
pub async fn update_application(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Path(program_id): Path<Uuid>,
    Json(payload): Json<UpdateStatusRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !VALID_STATES.contains(&payload.status.as_str()) {
        return Err(invalid_state_error(&payload.status));
    }

    if payload
        .memo
        .as_ref()
        .is_some_and(|memo| memo.chars().count() > 2000)
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"Memo must be at most 2000 characters"})),
        ));
    }
    let user_id = auth_user.id;
    let mut tx = pool.begin().await.map_err(db_error)?;
    let (state, memo, applied_at, result_at, updated_at) = record_status_on(
        &mut tx,
        user_id,
        program_id,
        &payload.status,
        payload.memo.as_deref(),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(json!({
        "program_id": program_id,
        "status":     state,
        "memo":       memo,
        "applied_at": applied_at,
        "result_at":  result_at,
        "updated_at": updated_at,
    })))
}

/// (state, memo, applied_at, result_at, updated_at)
pub(crate) type StatusRow = (
    String,
    Option<String>,
    Option<DateTime<Utc>>,
    Option<DateTime<Utc>>,
    DateTime<Utc>,
);

/// Upsert one validated status and append its history row on the caller's
/// connection (a transaction). Shared by the status route and the agent's
/// confirmed `record_application_status`.
pub(crate) async fn record_status_on(
    connection: &mut sqlx::PgConnection,
    user_id: Uuid,
    program_id: Uuid,
    status: &str,
    memo: Option<&str>,
) -> Result<StatusRow, (StatusCode, Json<Value>)> {
    if !VALID_STATES.contains(&status) {
        return Err(invalid_state_error(status));
    }
    refuse_new_withheld(&mut *connection, user_id, program_id).await?;
    // Choose the right upsert variant based on which timestamp column to set.
    // `COALESCE` ensures we never overwrite a timestamp that was already set.
    let upsert_sql = match status {
        "applied" => {
            r#"
            INSERT INTO user_program_states (user_id, program_id, state, memo, applied_at, updated_at)
            VALUES ($1, $2, $3, $4, now(), now())
            ON CONFLICT (user_id, program_id) DO UPDATE SET
                state      = EXCLUDED.state,
                memo       = EXCLUDED.memo,
                applied_at = COALESCE(user_program_states.applied_at, now()),
                hidden_at  = NULL,
                updated_at = now()
            RETURNING state, memo, applied_at, result_at, updated_at
            "#
        }
        "received" | "abandoned" => {
            r#"
            INSERT INTO user_program_states (user_id, program_id, state, memo, result_at, updated_at)
            VALUES ($1, $2, $3, $4, now(), now())
            ON CONFLICT (user_id, program_id) DO UPDATE SET
                state     = EXCLUDED.state,
                memo      = EXCLUDED.memo,
                result_at = COALESCE(user_program_states.result_at, now()),
                hidden_at = NULL,
                updated_at = now()
            RETURNING state, memo, applied_at, result_at, updated_at
            "#
        }
        _ => {
            r#"
            INSERT INTO user_program_states (user_id, program_id, state, memo, updated_at)
            VALUES ($1, $2, $3, $4, now())
            ON CONFLICT (user_id, program_id) DO UPDATE SET
                state      = EXCLUDED.state,
                memo       = EXCLUDED.memo,
                hidden_at  = NULL,
                updated_at = now()
            RETURNING state, memo, applied_at, result_at, updated_at
            "#
        }
    };

    let row = sqlx::query_as::<_, StatusRow>(upsert_sql)
        .bind(user_id)
        .bind(program_id)
        .bind(status)
        .bind(memo)
        .fetch_one(&mut *connection)
        .await
        .map_err(state_error)?;
    record_history(connection, user_id, program_id, status, memo).await?;
    Ok(row)
}

#[cfg(test)]
mod tests {
    use super::display_status;

    #[test]
    fn unconfirmed_journey_overrides_only_unsettled_states() {
        assert_eq!(
            display_status("applying", Some("unknown")),
            ("submission_unconfirmed".into(), "접수 여부 확인 필요")
        );
        assert_eq!(
            display_status("planning", Some("unknown")).0,
            "submission_unconfirmed"
        );
        for settled in ["applied", "waiting", "received"] {
            assert_eq!(display_status(settled, Some("unknown")).0, settled);
        }
        assert_eq!(
            display_status("applied", Some("reported_applied")),
            ("applied".into(), "신청 완료 · 직접 기록")
        );
        assert_eq!(
            display_status("applying", Some("checking")),
            ("applying".into(), "신청 준비 중")
        );
        assert_eq!(
            display_status("abandoned", None),
            ("abandoned".into(), "진행 중단 · 직접 기록")
        );
        assert_eq!(display_status("garbage", None).1, "상태 확인 필요");
    }
}
