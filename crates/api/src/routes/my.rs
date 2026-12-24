use crate::auth::AuthUser;
use axum::{extract::State, http::StatusCode, Json};
use chrono::{DateTime, Utc};
use mazimi_core::models::Program;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::PgPool;

/// A bookmarked programme as the saved list shows it. Saved rows are never
/// dropped; one that expired or was retired stays listed with
/// `available = false`.
#[derive(Debug, Serialize, sqlx::FromRow)]
struct SavedProgram {
    #[serde(flatten)]
    #[sqlx(flatten)]
    program: Program,
    /// Still in the public catalogue (`catalogue_programs`): exactly the rows
    /// the detail page serves, so an unavailable row never links to a 404.
    available: bool,
    /// Applied to or given up, also when hidden from the history: the app
    /// plans no more reminders, as the worker's deadline alerts stop.
    done: bool,
    /// Why the row is no longer offered at all, when its source is withheld
    /// (`withheld_program_sources`, 금융 콘텐츠 운영 E안). Such a row is
    /// served as its id, title and type only, with `withheld` and the
    /// approved official page (`mazimi_core::external_info`).
    #[serde(skip)]
    withheld_reason: Option<String>,
    /// Always false here: a withheld row is served by its own shape.
    #[sqlx(skip)]
    withheld: bool,
    /// Earliest of `deadline_at`, `application_end_at` and
    /// `benefit_valid_until`, as on the detail page.
    #[sqlx(skip)]
    effective_deadline: Option<DateTime<Utc>>,
}

/// GET /api/v1/my/saved
/// Returns bookmarked programs for the authenticated user (JWT-based).
pub async fn get_saved(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mut programs = sqlx::query_as::<_, SavedProgram>(&format!(
        r#"
        SELECT p.*, {}, EXISTS (SELECT 1 FROM catalogue_programs c WHERE c.id = p.id) AS available,
               EXISTS (SELECT 1 FROM user_program_states ups
                        WHERE ups.user_id = ub.user_id AND ups.program_id = p.id
                          AND ups.state IN ('applied','waiting','received','abandoned')) AS done,
               (SELECT w.reason FROM withheld_program_sources w WHERE w.source_type = p.source_type) AS withheld_reason
        FROM programs p
        INNER JOIN user_bookmarks ub ON ub.program_id = p.id
        WHERE ub.user_id = $1
        ORDER BY ub.created_at DESC
        "#,
        mazimi_core::intake::STORED_SQL
    ))
    .bind(auth_user.id)
    .fetch_all(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    let now = Utc::now();
    let items: Vec<Value> = programs
        .iter_mut()
        .map(|saved| {
            let Some(reason) = saved.withheld_reason.as_deref() else {
                saved.program.apply_intake(now);
                saved.effective_deadline = saved.program.effective_deadline();
                return json!(saved);
            };
            // No longer provided: the user's own bookmark stays listed, but
            // none of the row's content (summary, amounts, its official
            // page, steps) is served, to this app or to an older client.
            json!({
                "id": saved.program.id,
                "title": saved.program.title,
                "program_type": saved.program.program_type,
                "available": false,
                "withheld": true,
                "external_info": mazimi_core::withheld::official_info_for(reason),
            })
        })
        .collect();

    Ok(Json(json!({
        "total": items.len(),
        "items": items
    })))
}
