//! `/api/v1/my/terms-consent`: the account's 필수 약관 동의 (만 14세 이상 확인,
//! 이용약관, 개인정보 처리 안내; migration 20261211000001). user_id comes from
//! the token only. The app asks after a social login and keeps the account
//! out of the app while `required` is true.
use axum::{extract::State, http::StatusCode, Json};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::errors::internal_error;
use crate::AppState;

type Error = (StatusCode, Json<Value>);

/// The texts the app shows now (apps/mobile/store/consent.ts TERMS_VERSION and
/// PRIVACY_VERSION). Bump together with the app only when a change needs every
/// account to agree again: accounts without a row for the new pair are asked
/// on their next sign-in or launch.
pub const TERMS_VERSION: &str = "2026-12-08";
pub const PRIVACY_VERSION: &str = "2026-12-08";

fn view(agreed_at: Option<DateTime<Utc>>) -> Value {
    json!({
        "required": agreed_at.is_none(),
        "terms_version": TERMS_VERSION,
        "privacy_version": PRIVACY_VERSION,
        "agreed_at": agreed_at,
    })
}

async fn current_agreement(
    pool: &sqlx::PgPool,
    user: &AuthUser,
) -> Result<Option<DateTime<Utc>>, Error> {
    sqlx::query_scalar(
        "SELECT agreed_at FROM terms_consents
         WHERE user_id = $1 AND terms_version = $2 AND privacy_version = $3",
    )
    .bind(user.id)
    .bind(TERMS_VERSION)
    .bind(PRIVACY_VERSION)
    .fetch_optional(pool)
    .await
    .map_err(internal_error)
}

/// GET: whether the account still has to agree to the current versions.
pub async fn get(user: AuthUser, State(app): State<AppState>) -> Result<Json<Value>, Error> {
    Ok(Json(view(current_agreement(&app.pool, &user).await?)))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agreement {
    /// The versions of the texts the app showed.
    pub terms_version: String,
    pub privacy_version: String,
    /// 만 14세 이상입니다.
    pub over_14: bool,
}

/// PUT: record the agreement to the current versions. An app that showed
/// other versions gets 409 `outdated_version`; the age check must be ticked.
/// Agreeing again keeps the first agreement time.
pub async fn put(
    user: AuthUser,
    State(app): State<AppState>,
    Json(input): Json<Agreement>,
) -> Result<Json<Value>, Error> {
    if !input.over_14 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": "over_14_required"})),
        ));
    }
    if input.terms_version != TERMS_VERSION || input.privacy_version != PRIVACY_VERSION {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({"error": "outdated_version"})),
        ));
    }
    sqlx::query(
        "INSERT INTO terms_consents (user_id, terms_version, privacy_version, over_14)
         VALUES ($1, $2, $3, true)
         ON CONFLICT (user_id, terms_version, privacy_version) DO NOTHING",
    )
    .bind(user.id)
    .bind(TERMS_VERSION)
    .bind(PRIVACY_VERSION)
    .execute(&app.pool)
    .await
    .map_err(internal_error)?;
    Ok(Json(view(current_agreement(&app.pool, &user).await?)))
}
