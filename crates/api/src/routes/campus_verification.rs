//! 재학 인증 요청 (`campus_verifications`): the user names a school and a
//! school type, an admin marks the request verified or rejected. No email
//! or document check. A verified request writes the school to the profile.
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser};
use crate::services::profile_validation::field_error;

type Error = (StatusCode, Json<Value>);

/// The profile's `school_type` codes the app asks (EnrollmentPicker:
/// 대학 (전문대 포함), 대학원).
const SCHOOL_TYPES: [&str; 2] = ["university", "graduate"];

/// The profile's `school_name` limit.
const SCHOOL_NAME_MAX_CHARS: usize = 200;

#[derive(Debug, Deserialize)]
pub struct VerificationRequest {
    pub school_name: String,
    pub school_type: String,
}

#[derive(Debug, Deserialize)]
pub struct DecisionRequest {
    pub decision: String,
}

/// The latest verified and the pending request of `user`, and the latest
/// decision when it was a rejection with nothing pending after it.
async fn status(pool: &PgPool, user: Uuid) -> Result<Value, Error> {
    let verified = sqlx::query_as::<_, (String, String, Option<DateTime<Utc>>)>(
        "SELECT school_name, school_type, decided_at FROM campus_verifications
         WHERE user_id = $1 AND status = 'verified'
         ORDER BY decided_at DESC LIMIT 1",
    )
    .bind(user)
    .fetch_optional(pool)
    .await
    .map_err(crate::errors::internal_error)?;
    let pending = sqlx::query_as::<_, (String, String, DateTime<Utc>)>(
        "SELECT school_name, school_type, requested_at FROM campus_verifications
         WHERE user_id = $1 AND status = 'pending'",
    )
    .bind(user)
    .fetch_optional(pool)
    .await
    .map_err(crate::errors::internal_error)?;
    let last_decision = sqlx::query_as::<_, (String, String, String, DateTime<Utc>)>(
        "SELECT status, school_name, school_type, decided_at FROM campus_verifications
         WHERE user_id = $1 AND status <> 'pending'
         ORDER BY decided_at DESC LIMIT 1",
    )
    .bind(user)
    .fetch_optional(pool)
    .await
    .map_err(crate::errors::internal_error)?;
    let rejected = last_decision.filter(|(status, ..)| status == "rejected" && pending.is_none());
    Ok(json!({
        "verified": verified.map(|(school_name, school_type, verified_at)| json!({
            "school_name": school_name,
            "school_type": school_type,
            "verified_at": verified_at,
        })),
        "pending": pending.map(|(school_name, school_type, requested_at)| json!({
            "school_name": school_name,
            "school_type": school_type,
            "requested_at": requested_at,
        })),
        "rejected": rejected.map(|(_, school_name, school_type, rejected_at)| json!({
            "school_name": school_name,
            "school_type": school_type,
            "rejected_at": rejected_at,
        })),
    }))
}

/// GET /api/v1/my/campus-verification
pub async fn get(auth_user: AuthUser, State(pool): State<PgPool>) -> Result<Json<Value>, Error> {
    status(&pool, auth_user.id).await.map(Json)
}

/// POST /api/v1/my/campus-verification
///
/// Body: `{ "school_name", "school_type" }`. 201 with the GET shape. A
/// user has one pending request: a new one replaces it (with a new id, so
/// an admin decision on the replaced one finds nothing).
pub async fn request(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Json(input): Json<VerificationRequest>,
) -> Result<(StatusCode, Json<Value>), Error> {
    let school_name = input.school_name.trim();
    if school_name.is_empty()
        || school_name.chars().count() > SCHOOL_NAME_MAX_CHARS
        || school_name.chars().any(char::is_control)
    {
        return Err(field_error(
            "학교 이름은 1~200자로 입력해 주세요.",
            "school_name",
            "invalid",
        ));
    }
    if !SCHOOL_TYPES.contains(&input.school_type.as_str()) {
        return Err(field_error(
            "학교 유형은 대학·대학원 중에서 선택해 주세요.",
            "school_type",
            "invalid",
        ));
    }
    sqlx::query(
        "INSERT INTO campus_verifications (user_id, school_name, school_type)
         VALUES ($1, $2, $3)
         ON CONFLICT (user_id) WHERE status = 'pending' DO UPDATE SET
             id = gen_random_uuid(),
             school_name = EXCLUDED.school_name,
             school_type = EXCLUDED.school_type,
             requested_at = now()",
    )
    .bind(auth_user.id)
    .bind(school_name)
    .bind(&input.school_type)
    .execute(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    Ok((
        StatusCode::CREATED,
        Json(status(&pool, auth_user.id).await?),
    ))
}

/// GET /api/v1/admin/campus-verifications
///
/// Pending requests, oldest first.
pub async fn admin_list(
    _admin: AdminUser,
    State(pool): State<PgPool>,
) -> Result<Json<Value>, Error> {
    let rows = sqlx::query_as::<_, (Uuid, Uuid, String, String, DateTime<Utc>)>(
        "SELECT id, user_id, school_name, school_type, requested_at
         FROM campus_verifications WHERE status = 'pending'
         ORDER BY requested_at ASC, id ASC LIMIT 500",
    )
    .fetch_all(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|(id, user_id, school_name, school_type, requested_at)| {
            json!({
                "id": id,
                "user_id": user_id,
                "school_name": school_name,
                "school_type": school_type,
                "requested_at": requested_at,
            })
        })
        .collect();
    Ok(Json(json!({ "total": items.len(), "items": items })))
}

/// POST /api/v1/admin/campus-verifications/{id}/decision
///
/// Body: `{ "decision": "verified" | "rejected" }`. Decides a pending
/// request once (404 unknown, 409 already decided). A verified request
/// writes its school to the user's profile in the same transaction.
pub async fn admin_decide(
    admin: AdminUser,
    State(pool): State<PgPool>,
    Path(id): Path<Uuid>,
    Json(input): Json<DecisionRequest>,
) -> Result<Json<Value>, Error> {
    if !matches!(input.decision.as_str(), "verified" | "rejected") {
        return Err(field_error(
            "decision must be verified or rejected",
            "decision",
            "invalid",
        ));
    }
    let mut tx = pool.begin().await.map_err(crate::errors::internal_error)?;
    let decided = sqlx::query_as::<_, (Uuid, String, String, DateTime<Utc>)>(
        "UPDATE campus_verifications
         SET status = $2, decided_at = now(), decided_by = $3
         WHERE id = $1 AND status = 'pending'
         RETURNING user_id, school_name, school_type, decided_at",
    )
    .bind(id)
    .bind(&input.decision)
    .bind(admin.0.id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(crate::errors::internal_error)?;
    let Some((user_id, school_name, school_type, decided_at)) = decided else {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM campus_verifications WHERE id = $1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(crate::errors::internal_error)?;
        return Err(if exists {
            (
                StatusCode::CONFLICT,
                Json(json!({ "error": "Verification request already decided" })),
            )
        } else {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "Verification request not found" })),
            )
        });
    };
    if input.decision == "verified" {
        sqlx::query(
            "UPDATE user_profiles
             SET school_name = $2, school_type = $3,
                 profile_version = profile_version + 1, updated_at = now()
             WHERE user_id = $1",
        )
        .bind(user_id)
        .bind(&school_name)
        .bind(&school_type)
        .execute(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;
    }
    tx.commit().await.map_err(crate::errors::internal_error)?;
    tracing::info!(request_id = %id, member_id = %user_id, admin_id = %admin.0.id, decision = %input.decision, "admin decided campus verification");
    Ok(Json(json!({
        "id": id,
        "status": input.decision,
        "decided_at": decided_at,
    })))
}
