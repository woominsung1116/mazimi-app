use axum::{
    extract::{Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    Json,
};
use mazimi_core::models::{ProfileInput, RecommendScope, RecommendationResult, UserProfile};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;

use crate::auth::AuthUser;
use crate::services::application_preparation::Error;

/// `?scope=youth` (default) lists what fits the person, for the young the
/// youth-relevant rows; `?scope=all` is the
/// "전체 혜택" mode. Any other value is rejected with 400 by the extractor.
/// `?limit=N` serves the first N items (1–[`MAX_LIMIT`]); the totals still
/// count the whole list. Absent: every item, as before.
#[derive(Debug, Default, Deserialize)]
pub struct PreviewQuery {
    #[serde(default)]
    pub scope: RecommendScope,
    #[serde(default)]
    pub limit: Option<usize>,
}

/// Largest `limit`; a larger one is served as this many.
pub const MAX_LIMIT: usize = 500;

impl PreviewQuery {
    fn limit(&self) -> Option<usize> {
        self.limit.map(|n| n.clamp(1, MAX_LIMIT))
    }
}

/// Most ids one status request may name (a page of the explore list).
pub const MAX_STATUS_IDS: usize = 100;

/// `?ids=<uuid>,<uuid>,…` (1–[`MAX_STATUS_IDS`]).
#[derive(Debug, Deserialize)]
pub struct StatusQuery {
    pub ids: String,
}

/// POST /api/v1/recommend/preview: a personalised list from conditions in
/// the body, without a login. Off → 401 `login_required`.
pub async fn preview(
    State(pool): State<PgPool>,
    State(crate::AnonymousPreview(enabled)): State<crate::AnonymousPreview>,
    Query(query): Query<PreviewQuery>,
    Json(input): Json<ProfileInput>,
) -> Result<Json<RecommendationResult>, Error> {
    if !enabled {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({
                "error": "로그인하고 조건을 저장하면 맞춤 추천을 볼 수 있어요.",
                "code": "login_required"
            })),
        ));
    }
    crate::services::profile_validation::check_city_code(&input)?;
    // A school named in the body is anyone's claim: a school-only offer is
    // listed for the school saved in a member's profile only (audit
    // 2026-12-09 #9), so the anonymous preview reads no school.
    let mut input = input;
    input.school_name = None;
    crate::services::recommendations::preview(&pool, input, query.scope, query.limit(), None)
        .await
        .map(Json)
}

/// GET /api/v1/recommendations: the list for the signed-in user's saved
/// profile. The client sends no conditions; without a saved birth year and
/// region there is nothing to personalise (409 `profile_required`).
pub async fn mine(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Query(query): Query<PreviewQuery>,
) -> Result<(HeaderMap, Json<RecommendationResult>), Error> {
    let user = auth_user.id;
    let input = saved_input(&pool, auth_user).await?;
    let result = crate::services::recommendations::preview(
        &pool,
        input,
        query.scope,
        query.limit(),
        Some(user),
    )
    .await?;
    Ok((private_headers(), Json(result)))
}

/// GET /api/v1/recommendations/status?ids=…: the card status of each named
/// programme for the signed-in user's saved profile, as the full list
/// decides it ([`crate::services::recommendations::condition_statuses`]).
/// Explore reads it for the rows it shows. 409 `profile_required` as on
/// [`mine`]; ids that are not current programmes read `none`.
pub async fn statuses(
    auth_user: AuthUser,
    State(pool): State<PgPool>,
    Query(query): Query<StatusQuery>,
) -> Result<(HeaderMap, Json<serde_json::Value>), Error> {
    let ids = parse_ids(&query.ids)?;
    let input = saved_input(&pool, auth_user).await?;
    let mut tx = pool.begin().await.map_err(crate::errors::internal_error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;
    let (statuses, section_enabled) =
        crate::services::recommendations::condition_statuses(&mut tx, input, &ids).await?;
    tx.commit().await.map_err(crate::errors::internal_error)?;
    let items: Vec<serde_json::Value> = statuses
        .into_iter()
        .map(|(id, status, verified)| {
            json!({"program_id": id, "condition_status": status, "verified": verified})
        })
        .collect();
    Ok((
        private_headers(),
        Json(json!({ "items": items, "verified_section_enabled": section_enabled })),
    ))
}

/// Distinct ids, in request order; 400 on a malformed, empty or oversized
/// list.
fn parse_ids(raw: &str) -> Result<Vec<uuid::Uuid>, Error> {
    let invalid = || {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "혜택 목록을 다시 불러와 주세요.", "code": "invalid_ids"})),
        )
    };
    let mut ids: Vec<uuid::Uuid> = Vec::new();
    for part in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let id = uuid::Uuid::parse_str(part).map_err(|_| invalid())?;
        if !ids.contains(&id) {
            ids.push(id);
        }
        if ids.len() > MAX_STATUS_IDS {
            return Err(invalid());
        }
    }
    if ids.is_empty() {
        return Err(invalid());
    }
    Ok(ids)
}

/// The signed-in user's saved profile as list input (the user is the
/// token's, never a parameter); 409 `profile_required` without a saved
/// birth year and region.
async fn saved_input(pool: &PgPool, auth_user: AuthUser) -> Result<ProfileInput, Error> {
    let profile =
        sqlx::query_as::<_, UserProfile>("SELECT * FROM user_profiles WHERE user_id = $1")
            .bind(auth_user.id)
            .fetch_optional(pool)
            .await
            .map_err(crate::errors::internal_error)?;
    profile
        .and_then(crate::services::benefit_assistant::bundles::profile_input)
        .ok_or_else(|| {
            (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "맞춤 추천을 보려면 조건을 먼저 저장해 주세요.",
                    "code": "profile_required"
                })),
            )
        })
}

/// The answer depends on the token: never cached across viewers.
fn private_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Authorization"));
    headers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_ids_are_bounded_and_validated() {
        let a = uuid::Uuid::new_v4();
        let b = uuid::Uuid::new_v4();
        assert_eq!(parse_ids(&format!("{a}, {b},{a}")).unwrap(), vec![a, b]);
        assert!(parse_ids("").is_err());
        assert!(parse_ids("not-a-uuid").is_err());
        let many = (0..=MAX_STATUS_IDS)
            .map(|_| uuid::Uuid::new_v4().to_string())
            .collect::<Vec<_>>()
            .join(",");
        assert!(parse_ids(&many).is_err());
        let query = PreviewQuery {
            limit: Some(0),
            ..PreviewQuery::default()
        };
        assert_eq!(query.limit(), Some(1));
        assert_eq!(PreviewQuery::default().limit(), None);
    }
}
