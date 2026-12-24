use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub mod admin_password;

use crate::{
    auth::{create_token, issue_refresh_token, verify_token, AuthUser},
    AppState,
};

// ── Kakao API response shape (minimum fields we need) ──

#[derive(Debug, serde::Deserialize)]
struct KakaoUserMe {
    id: i64,
    kakao_account: Option<KakaoAccount>,
}

#[derive(Debug, serde::Deserialize)]
struct KakaoAccount {
    profile: Option<KakaoProfile>,
}

#[derive(Debug, serde::Deserialize)]
struct KakaoProfile {
    nickname: Option<String>,
    profile_image_url: Option<String>,
}

// Kakao sign-in happens only through the server-side OAuth handoff below
// (`/auth/{provider}/start` → `/callback` → `/exchange`). The former
// `POST /auth/kakao`, which accepted a client-supplied Kakao access token,
// was removed: no client used it and it never checked the token's app_id.

/// GET /api/v1/auth/me
///
/// Returns the authenticated user's basic info. JWT is already verified by
/// the auth middleware; `AuthUser` is injected via request extensions.
pub async fn me(
    auth_user: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    let err_not_found = || {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "User not found" })),
        )
    };

    let row = sqlx::query_as::<
        _,
        (
            uuid::Uuid,
            Option<String>,
            String,
            Option<String>,
            Option<String>,
            bool,
            String,
        ),
    >(
        r#"
        SELECT u.id, u.email, u.role, up.nickname, up.profile_image_url,
               (up.birth_year IS NOT NULL) AS profile_complete, u.auth_provider
        FROM users u
        LEFT JOIN user_profiles up ON up.user_id = u.id
        WHERE u.id = $1
        "#,
    )
    .bind(auth_user.id)
    .fetch_optional(&state.pool)
    .await
    .map_err(crate::errors::internal_error)?
    .ok_or_else(err_not_found)?;

    Ok(Json(json!({
        "id":               row.0,
        "email":            row.1,
        "nickname":         row.3,
        "image":            row.4,
        "role":             row.2,
        "profile_complete": row.5,
        "provider":         row.6,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteAccountRequest {
    confirmation: String,
    /// Apple accounts only: a fresh authorization code from signing in with
    /// Apple again on the deletion screen, used once to revoke the app's
    /// Apple grant (see [`revoke_apple_grant`]).
    #[serde(default)]
    apple_authorization_code: Option<String>,
}

/// Delete only the authenticated account. Personal rows cascade in one DB
/// statement; public programmes and other users' applications are untouched.
/// An Apple account's grant is revoked first, best-effort.
pub async fn delete_account(
    auth_user: AuthUser,
    State(state): State<AppState>,
    Json(body): Json<DeleteAccountRequest>,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    if body.confirmation != "회원 탈퇴" {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"회원 탈퇴 확인이 필요합니다"})),
        ));
    }
    let code = body.apple_authorization_code.as_deref();
    if code.is_some_and(|code| !valid_apple_code(code)) {
        return Err(auth_error(
            StatusCode::BAD_REQUEST,
            "Invalid deletion request",
        ));
    }
    let account = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT auth_provider, auth_provider_id FROM users WHERE id=$1",
    )
    .bind(auth_user.id)
    .fetch_optional(&state.pool)
    .await
    .map_err(crate::errors::internal_error)?;
    if let Some((provider, Some(sub))) = &account {
        if provider == "apple" {
            revoke_apple_grant(&state, sub, code).await;
        }
    }
    let keep_numbers = mazimi_core::accounts::withdrawal_numbers_enabled();
    mazimi_core::accounts::delete_account(&state.pool, auth_user.id, keep_numbers)
        .await
        .map_err(crate::errors::internal_error)?;
    Ok(Json(json!({"deleted":true})))
}

// ── Refresh token ──

#[derive(Debug, Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

/// Validate a refresh JWT and return `(user_id, jti)`. Tokens without a
/// `jti` predate server-side revocation and cannot be revoked, so they are
/// rejected like any other invalid token.
fn refresh_claims(token: &str, secret: &str) -> Result<(Uuid, Uuid), AuthError> {
    let invalid = || auth_error(StatusCode::UNAUTHORIZED, "Invalid or expired refresh token");
    let claims = verify_token(token, secret).map_err(|_| invalid())?;
    if claims.token_type != "refresh" {
        return Err(auth_error(
            StatusCode::UNAUTHORIZED,
            "Token is not a refresh token",
        ));
    }
    let user_id = Uuid::parse_str(&claims.sub)
        .map_err(|_| auth_error(StatusCode::UNAUTHORIZED, "Malformed token subject"))?;
    let jti = claims
        .jti
        .as_deref()
        .and_then(|jti| Uuid::parse_str(jti).ok())
        .ok_or_else(invalid)?;
    Ok((user_id, jti))
}

/// How long after a revocation the revoked token may be presented again
/// without being read as theft. A client whose response was lost (timeout,
/// app killed between the server commit and token storage) retries with the
/// old token well inside this window, and a client whose sign-out and a
/// concurrent 401 retry overlap presents a just-revoked token too; a stolen
/// token replayed later is not. Inside the window the request is refused
/// (401) and, when the successor is still unused, the chain is continued
/// instead; only reuse outside the window revokes every session.
const REFRESH_ROTATION_GRACE_SECS: f64 = 60.0;

/// A rotated-away token presented again inside the grace window, whose
/// successor was never used, is a lost response: revoke the unused successor
/// and return its `jti` so the new pair chains from it. Every other reuse
/// (outside the window, revoked by logout, successor already used) yields
/// `None`. One statement, so two concurrent retries cannot both reclaim.
///
/// Trade-off: a thief replaying inside the window gets one pair without the
/// account-wide revocation, but the legitimate client's next refresh (30
/// minutes later, outside the window) still trips it. A presentation whose
/// successor was already used revokes that token's descendant chain instead.
async fn reclaim_lost_rotation(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user_id: Uuid,
    jti: Uuid,
) -> Result<Option<Uuid>, AuthError> {
    sqlx::query_scalar::<_, Uuid>(
        "UPDATE refresh_tokens next SET revoked_at = now() \
         FROM refresh_tokens prev \
         WHERE prev.jti = $1 AND prev.user_id = $2 \
           AND prev.revoked_at > now() - make_interval(secs => $3) \
           AND next.jti = prev.replaced_by AND next.user_id = prev.user_id \
           AND next.revoked_at IS NULL AND next.replaced_by IS NULL \
           AND next.expires_at > now() \
         RETURNING next.jti",
    )
    .bind(jti)
    .bind(user_id)
    .bind(REFRESH_ROTATION_GRACE_SECS)
    .fetch_optional(&mut **tx)
    .await
    .map_err(crate::errors::internal_error)
}

/// One refresh or logout from its caller's allowance: a genuine token counts
/// against its user, so people behind one address do not lock each other out;
/// anything else is a guess and counts against the address.
#[allow(clippy::result_large_err)]
fn take_session_turn(
    state: &AppState,
    origin: crate::limits::Origin,
    token: &str,
) -> Result<(), Response> {
    let client = match refresh_claims(token, &state.jwt_secret) {
        Ok((user, _)) => crate::limits::Client::Member(user),
        Err(_) => origin.0,
    };
    state.limits.session.take(client)
}

/// POST /api/v1/auth/refresh
///
/// Exchanges a refresh token for a new access + refresh pair exactly once.
/// The presented token is revoked atomically. A revoked token presented
/// inside [`REFRESH_ROTATION_GRACE_SECS`] is a lost response or an overlap
/// with sign-out, not theft: the chain continues when the successor is still
/// unused (see [`reclaim_lost_rotation`]) and is otherwise refused with 401;
/// a rotated token's descendant chain is revoked, every other session stays. A revoked token
/// presented after the window is treated as theft and revokes every refresh
/// token of that account.
pub async fn refresh(
    State(state): State<AppState>,
    Extension(origin): Extension<crate::limits::Origin>,
    Json(body): Json<RefreshRequest>,
) -> Result<Json<Value>, Response> {
    take_session_turn(&state, origin, &body.refresh_token)?;
    refresh_session(&state, &body)
        .await
        .map_err(IntoResponse::into_response)
}

async fn refresh_session(
    state: &AppState,
    body: &RefreshRequest,
) -> Result<Json<Value>, AuthError> {
    let (user_id, jti) = refresh_claims(&body.refresh_token, &state.jwt_secret)?;

    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(crate::errors::internal_error)?;
    let claimed = sqlx::query_scalar::<_, Uuid>(
        "UPDATE refresh_tokens SET revoked_at = now() \
         WHERE jti = $1 AND user_id = $2 AND revoked_at IS NULL AND expires_at > now() \
         RETURNING user_id",
    )
    .bind(jti)
    .bind(user_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(crate::errors::internal_error)?;

    // The row whose `replaced_by` will point at the pair issued below.
    let chain_jti = if claimed.is_some() {
        jti
    } else if let Some(successor) = reclaim_lost_rotation(&mut tx, user_id, jti).await? {
        tracing::warn!(
            user_id = %user_id,
            "rotated refresh token retried inside the grace window; chain continued"
        );
        successor
    } else {
        // `(revoked, revoked inside the grace window)` of the presented row.
        // Expired or never-issued tokens have no row or no revocation and are
        // simply refused.
        let revocation = sqlx::query_as::<_, (bool, bool)>(
            "SELECT revoked_at IS NOT NULL, \
                    revoked_at IS NOT NULL AND revoked_at > now() - make_interval(secs => $3) \
             FROM refresh_tokens WHERE jti = $1 AND user_id = $2",
        )
        .bind(jti)
        .bind(user_id)
        .bind(REFRESH_ROTATION_GRACE_SECS)
        .fetch_optional(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;
        match revocation {
            Some((true, true)) => {
                // Revoked seconds ago. By logout (`replaced_by` NULL): the
                // client's own retry overlapping sign-out, nothing to do.
                // By rotation with the successor already used: either a
                // second retry of a lost response or a thief who rotated
                // first. Clients refresh single-flight, so revoke the chain
                // this token started (security L1); other devices stay.
                let revoked = sqlx::query(
                    "WITH RECURSIVE chain(jti) AS ( \
                         SELECT replaced_by FROM refresh_tokens \
                         WHERE jti = $1 AND user_id = $2 AND replaced_by IS NOT NULL \
                         UNION \
                         SELECT r.replaced_by FROM refresh_tokens r JOIN chain c ON r.jti = c.jti \
                         WHERE r.user_id = $2 AND r.replaced_by IS NOT NULL) \
                     UPDATE refresh_tokens SET revoked_at = now() \
                     WHERE user_id = $2 AND revoked_at IS NULL AND jti IN (SELECT jti FROM chain)",
                )
                .bind(jti)
                .bind(user_id)
                .execute(&mut *tx)
                .await
                .map_err(crate::errors::internal_error)?
                .rows_affected();
                tx.commit().await.map_err(crate::errors::internal_error)?;
                tracing::warn!(
                    user_id = %user_id,
                    revoked,
                    "refresh token revoked inside the grace window presented again; its rotation chain revoked, other sessions kept"
                );
            }
            Some((true, false)) => {
                sqlx::query(
                    "UPDATE refresh_tokens SET revoked_at = now() \
                     WHERE user_id = $1 AND revoked_at IS NULL",
                )
                .bind(user_id)
                .execute(&mut *tx)
                .await
                .map_err(crate::errors::internal_error)?;
                tx.commit().await.map_err(crate::errors::internal_error)?;
                tracing::warn!(
                    user_id = %user_id,
                    "revoked refresh token presented again outside the grace window; all sessions revoked"
                );
            }
            _ => {}
        }
        return Err(auth_error(
            StatusCode::UNAUTHORIZED,
            "Invalid or expired refresh token",
        ));
    };

    // Re-fetch the current role from DB instead of trusting the old token's role
    let role = sqlx::query_scalar::<_, String>("SELECT role FROM users WHERE id = $1")
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?
        .ok_or_else(|| auth_error(StatusCode::UNAUTHORIZED, "Account no longer exists"))?;

    let access_token = create_token(user_id, &role, &state.jwt_secret).map_err(|e| {
        tracing::error!(error = %e, "Token creation failed in refresh");
        auth_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            crate::errors::GENERIC_ERROR_MESSAGE,
        )
    })?;
    let new_refresh = issue_refresh_token(&mut *tx, user_id, &role, &state.jwt_secret)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "Refresh token creation failed in refresh");
            auth_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                crate::errors::GENERIC_ERROR_MESSAGE,
            )
        })?;
    let (_, new_jti) = refresh_claims(&new_refresh, &state.jwt_secret)?;
    sqlx::query("UPDATE refresh_tokens SET replaced_by = $2 WHERE jti = $1")
        .bind(chain_jti)
        .bind(new_jti)
        .execute(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;
    tx.commit().await.map_err(crate::errors::internal_error)?;

    Ok(Json(json!({
        "token": access_token,
        "refresh_token": new_refresh
    })))
}

/// POST /api/v1/auth/logout
///
/// Revokes the presented refresh token server-side. The refresh token is the
/// credential: its signature, `token_type` and `jti` prove possession, so no
/// access token is required and a client whose access token already expired
/// can still end its session. Only that one `jti` of the claimed user is
/// revoked. Idempotent and uniform: an already revoked, expired, malformed or
/// unknown token changes nothing and still returns 200, so the response never
/// reveals whether a token was valid and a client can always finish signing
/// out locally.
#[derive(Debug, Deserialize)]
pub struct LogoutRequest {
    pub refresh_token: String,
    /// This device's Expo push token. Removed with the session, because a
    /// sign-out whose access token expired cannot reach DELETE
    /// /push/register, and a row left behind would refuse the next account
    /// on the device for up to `PUSH_TOKEN_STALE_DAYS` (routes/push.rs).
    #[serde(default)]
    pub push_token: Option<String>,
}

pub async fn logout(
    State(state): State<AppState>,
    Extension(origin): Extension<crate::limits::Origin>,
    Json(body): Json<LogoutRequest>,
) -> Result<Json<Value>, Response> {
    take_session_turn(&state, origin, &body.refresh_token)?;
    logout_session(&state, &body)
        .await
        .map_err(IntoResponse::into_response)
}

async fn logout_session(state: &AppState, body: &LogoutRequest) -> Result<Json<Value>, AuthError> {
    if let Ok((user_id, jti)) = refresh_claims(&body.refresh_token, &state.jwt_secret) {
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now() \
             WHERE jti = $1 AND user_id = $2 AND revoked_at IS NULL",
        )
        .bind(jti)
        .bind(user_id)
        .execute(&state.pool)
        .await
        .map_err(crate::errors::internal_error)?;
        if let Some(push_token) = body.push_token.as_deref().filter(|t| t.len() <= 256) {
            // Only this account's row for this device.
            sqlx::query("DELETE FROM push_tokens WHERE user_id = $1 AND token = $2")
                .bind(user_id)
                .bind(push_token)
                .execute(&state.pool)
                .await
                .map_err(crate::errors::internal_error)?;
        }
    }
    Ok(Json(json!({ "logged_out": true })))
}

// Server-side OAuth. Only a short-lived, verifier-bound code reaches the app.
type AuthError = (StatusCode, Json<Value>);
fn auth_error(status: StatusCode, message: &str) -> AuthError {
    (status, Json(json!({"error": message})))
}
fn handoff_hash(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}
fn random_code() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}
fn credentials(provider: &str) -> Option<(String, String)> {
    let prefix = provider.to_ascii_uppercase();
    let id = std::env::var(format!("{prefix}_CLIENT_ID")).unwrap_or_default();
    let secret = std::env::var(format!("{prefix}_CLIENT_SECRET")).unwrap_or_default();
    let usable = |value: &str| !value.trim().is_empty() && !value.starts_with("CHANGE_ME");
    if usable(&id) && (provider == "kakao" || usable(&secret)) {
        Some((id, secret))
    } else {
        None
    }
}
pub async fn providers(State(state): State<AppState>) -> Json<Value> {
    Json(json!({
        "kakao": credentials("kakao").is_some(),
        "google": credentials("google").is_some(),
        "apple": state.apple.sign_in_available(),
    }))
}
/// Origin of the Next.js site. Caddy serves it on `DOMAIN`, the host the
/// API's CORS layer already trusts; local and test runs use the dev server.
fn site_origin(app_env: &str) -> String {
    if matches!(app_env, "local" | "test") {
        return "http://localhost:3000".into();
    }
    format!(
        "https://{}",
        std::env::var("DOMAIN")
            .unwrap_or_default()
            .trim()
            .trim_end_matches('/')
    )
}
// Only this deployment can opt in. Neither the request's Host nor a supplied
// return URL can choose a provider callback or a handoff recipient.
fn team_site_origin() -> Option<&'static str> {
    const SITE: &str = "https://mazimi-qa.tail874359.ts.net";
    (std::env::var("MAZIMI_TEAM_SITE").as_deref() == Ok(SITE)).then_some(SITE)
}
/// `web` is the Expo web build on `APP_DOMAIN`, `site` the Next.js site
/// (its server route finishes the exchange and keeps the tokens in httpOnly
/// cookies), `mobile` the native app.
fn app_redirect(
    app_env: &str,
    client: &str,
    provider: &str,
    parameter: &str,
    value: &str,
) -> Redirect {
    let target = match client {
        "web" => format!(
            "https://{}/login",
            std::env::var("APP_DOMAIN")
                .unwrap_or_else(|_| std::env::var("DOMAIN").unwrap_or_default())
        ),
        "site" => format!("{}/auth/callback", site_origin(app_env)),
        "team_site" => match team_site_origin() {
            Some(origin) => format!("{origin}/auth/callback"),
            None => {
                return Redirect::temporary(&format!(
                    "{}/login?error=restart",
                    site_origin(app_env)
                ))
            }
        },
        _ => "mazimi://login".into(),
    };
    Redirect::temporary(&format!(
        "{target}?provider={provider}&{parameter}={}",
        urlencoding::encode(value)
    ))
}
#[derive(Deserialize)]
pub struct LoginStart {
    challenge: String,
    client: String,
}
pub async fn kakao_start(
    State(state): State<AppState>,
    Query(q): Query<LoginStart>,
) -> Result<Redirect, AuthError> {
    login_start(&state, q, "kakao").await
}
pub async fn google_start(
    State(state): State<AppState>,
    Query(q): Query<LoginStart>,
) -> Result<Redirect, AuthError> {
    login_start(&state, q, "google").await
}
async fn login_start(
    state: &AppState,
    q: LoginStart,
    provider: &str,
) -> Result<Redirect, AuthError> {
    use base64::Engine;
    if q.challenge.len() != 64
        || !q.challenge.bytes().all(|b| b.is_ascii_hexdigit())
        || !(matches!(q.client.as_str(), "web" | "site" | "mobile")
            || (q.client == "team_site" && team_site_origin().is_some()))
    {
        return Err(auth_error(StatusCode::BAD_REQUEST, "Invalid login request"));
    }
    let (id, _) = credentials(provider).ok_or_else(|| {
        auth_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "아직 준비 중인 로그인 방식이에요.",
        )
    })?;
    let nonce = random_code();
    let verifier = if provider == "google" {
        Some(random_code())
    } else {
        None
    };
    sqlx::query("DELETE FROM oauth_handoffs WHERE expires_at<now()")
        .execute(&state.pool)
        .await
        .map_err(crate::errors::internal_error)?;
    sqlx::query("INSERT INTO oauth_handoffs(state_hash,challenge,client,provider,provider_verifier) VALUES($1,$2,$3,$4,$5)")
        .bind(handoff_hash(&nonce)).bind(q.challenge.to_ascii_lowercase()).bind(q.client)
        .bind(provider).bind(&verifier).execute(&state.pool).await.map_err(crate::errors::internal_error)?;
    let callback = format!(
        "{}/api/v1/auth/{provider}/callback",
        state.public_api_base_url
    );
    let endpoint = if provider == "google" {
        "https://accounts.google.com/o/oauth2/v2/auth"
    } else {
        "https://kauth.kakao.com/oauth/authorize"
    };
    let mut url = reqwest::Url::parse(endpoint).expect("constant OAuth URL");
    url.query_pairs_mut().extend_pairs([
        ("client_id", id.as_str()),
        ("redirect_uri", callback.as_str()),
        ("response_type", "code"),
        ("state", nonce.as_str()),
    ]);
    if let Some(verifier) = verifier {
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(verifier.as_bytes()));
        url.query_pairs_mut().extend_pairs([
            ("scope", "openid profile"),
            ("prompt", "select_account"),
            ("nonce", nonce.as_str()),
            ("code_challenge_method", "S256"),
            ("code_challenge", challenge.as_str()),
        ]);
    } else {
        url.query_pairs_mut()
            .append_pair("scope", "profile_nickname,profile_image");
    }
    Ok(Redirect::temporary(url.as_str()))
}
#[derive(Deserialize)]
pub struct OAuthCallback {
    code: Option<String>,
    state: String,
    error: Option<String>,
}
pub async fn kakao_callback(
    State(state): State<AppState>,
    Query(q): Query<OAuthCallback>,
) -> Result<Redirect, AuthError> {
    callback(&state, q, "kakao").await
}
pub async fn google_callback(
    State(state): State<AppState>,
    Query(q): Query<OAuthCallback>,
) -> Result<Redirect, AuthError> {
    callback(&state, q, "google").await
}
async fn callback(
    state: &AppState,
    q: OAuthCallback,
    provider: &str,
) -> Result<Redirect, AuthError> {
    if q.state.len() != 64 {
        return Err(auth_error(
            StatusCode::BAD_REQUEST,
            "로그인을 다시 시작해 주세요.",
        ));
    }
    let state_hash = handoff_hash(&q.state);
    let (client, verifier) = sqlx::query_as::<_,(String,Option<String>)>("UPDATE oauth_handoffs SET callback_used=true WHERE state_hash=$1 AND provider=$2 AND expires_at>now() AND NOT callback_used RETURNING client,provider_verifier")
        .bind(&state_hash).bind(provider).fetch_optional(&state.pool).await.map_err(crate::errors::internal_error)?
        .ok_or_else(|| auth_error(StatusCode::BAD_REQUEST, "로그인 요청이 만료되었어요. 다시 시작해 주세요."))?;
    if q.error.is_some() || q.code.as_deref().is_none_or(str::is_empty) {
        return Ok(app_redirect(
            &state.app_env,
            &client,
            provider,
            "error",
            "cancelled",
        ));
    }
    // Never log authorization codes, provider tokens, or response bodies.
    let identity = provider_identity(
        state,
        provider,
        q.code.as_deref().unwrap_or_default(),
        &q.state,
        verifier.as_deref(),
    )
    .await;
    let identity = match identity {
        Ok(identity) => identity,
        Err(_) => {
            tracing::warn!(provider, "OAuth provider verification failed");
            return Ok(app_redirect(
                &state.app_env,
                &client,
                provider,
                "error",
                "failed",
            ));
        }
    };
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(crate::errors::internal_error)?;
    let (user_id, is_new) = upsert_identity(&mut tx, provider, identity).await?;
    let exchange = random_code();
    sqlx::query("UPDATE oauth_handoffs SET exchange_hash=$2,user_id=$3,is_new=$4,provider_verifier=NULL,expires_at=now()+interval '2 minutes' WHERE state_hash=$1")
        .bind(state_hash).bind(handoff_hash(&exchange)).bind(user_id).bind(is_new)
        .execute(&mut *tx).await.map_err(crate::errors::internal_error)?;
    tx.commit().await.map_err(crate::errors::internal_error)?;
    Ok(app_redirect(
        &state.app_env,
        &client,
        provider,
        "code",
        &exchange,
    ))
}
struct Identity {
    id: String,
    nickname: Option<String>,
    image: Option<String>,
}
/// Finds or creates the account of a verified provider identity and returns
/// `(user_id, is_new)`: new means no birth year yet, so onboarding follows.
async fn upsert_identity(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    provider: &str,
    identity: Identity,
) -> Result<(Uuid, bool), AuthError> {
    let user_id: Uuid = sqlx::query_scalar("INSERT INTO users(auth_provider,auth_provider_id,role,created_at,updated_at) VALUES($1,$2,'user',now(),now()) ON CONFLICT(auth_provider,auth_provider_id) DO UPDATE SET updated_at=now() RETURNING id")
        .bind(provider).bind(identity.id).fetch_one(&mut **tx).await.map_err(crate::errors::internal_error)?;
    let profile_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM user_profiles WHERE user_id=$1 AND birth_year IS NOT NULL)",
    )
    .bind(user_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(crate::errors::internal_error)?;
    sqlx::query("INSERT INTO user_profiles(user_id,nickname,profile_image_url,updated_at) VALUES($1,$2,$3,now()) ON CONFLICT(user_id) DO UPDATE SET nickname=COALESCE(user_profiles.nickname,EXCLUDED.nickname),profile_image_url=COALESCE(user_profiles.profile_image_url,EXCLUDED.profile_image_url),updated_at=now()")
        .bind(user_id).bind(identity.nickname).bind(identity.image).execute(&mut **tx).await.map_err(crate::errors::internal_error)?;
    Ok((user_id, !profile_exists))
}
async fn provider_identity(
    state: &AppState,
    provider: &str,
    code: &str,
    nonce: &str,
    verifier: Option<&str>,
) -> Result<Identity, ()> {
    let (id, secret) = credentials(provider).ok_or(())?;
    let callback = format!(
        "{}/api/v1/auth/{provider}/callback",
        state.public_api_base_url
    );
    let mut params = vec![
        ("grant_type", "authorization_code"),
        ("client_id", id.as_str()),
        ("client_secret", secret.as_str()),
        ("redirect_uri", callback.as_str()),
        ("code", code),
    ];
    let endpoint = if provider == "google" {
        params.push(("code_verifier", verifier.ok_or(())?));
        "https://oauth2.googleapis.com/token"
    } else {
        "https://kauth.kakao.com/oauth/token"
    };
    #[derive(Deserialize)]
    struct Tokens {
        access_token: String,
        id_token: Option<String>,
    }
    let tokens: Tokens = state
        .http_client
        .post(endpoint)
        .form(&params)
        .send()
        .await
        .map_err(|_| ())?
        .error_for_status()
        .map_err(|_| ())?
        .json()
        .await
        .map_err(|_| ())?;
    if provider == "google" {
        let token = tokens.id_token.ok_or(())?;
        let keys = google_keys(state, &token).await?;
        let claims = verify_google_token(&token, &keys, &id, nonce)?;
        Ok(Identity {
            id: claims.sub,
            nickname: claims.name,
            image: claims.picture,
        })
    } else {
        let user: KakaoUserMe = state
            .http_client
            .get("https://kapi.kakao.com/v2/user/me")
            .bearer_auth(tokens.access_token)
            .send()
            .await
            .map_err(|_| ())?
            .error_for_status()
            .map_err(|_| ())?
            .json()
            .await
            .map_err(|_| ())?;
        if user.id <= 0 {
            return Err(());
        }
        let profile = user.kakao_account.and_then(|a| a.profile);
        Ok(Identity {
            id: user.id.to_string(),
            nickname: profile.as_ref().and_then(|p| p.nickname.clone()),
            image: profile.and_then(|p| p.profile_image_url),
        })
    }
}
#[derive(Debug, Deserialize)]
struct GoogleClaims {
    sub: String,
    nonce: String,
    azp: Option<String>,
    name: Option<String>,
    picture: Option<String>,
}
fn verify_google_token(
    token: &str,
    keys: &jsonwebtoken::jwk::JwkSet,
    client_id: &str,
    nonce: &str,
) -> Result<GoogleClaims, ()> {
    use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
    let header = decode_header(token).map_err(|_| ())?;
    if header.alg != Algorithm::RS256 {
        return Err(());
    }
    let key = keys.find(header.kid.as_deref().ok_or(())?).ok_or(())?;
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_audience(&[client_id]);
    validation.set_issuer(&["accounts.google.com", "https://accounts.google.com"]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let claims = decode::<GoogleClaims>(
        token,
        &DecodingKey::from_jwk(key).map_err(|_| ())?,
        &validation,
    )
    .map_err(|_| ())?
    .claims;
    if claims.nonce != nonce
        || claims.sub.is_empty()
        || claims.sub.len() > 255
        || !claims.sub.is_ascii()
        || claims.azp.as_deref().is_some_and(|azp| azp != client_id)
    {
        return Err(());
    }
    Ok(claims)
}
/// A provider's signing keys (JWKS). Fresh for five minutes; an unknown
/// `kid` (key rotation) refetches at most every 30 seconds. One refresh runs
/// at a time and the network call holds no lock readers wait on. After a
/// failed fetch, requests for the next 30 seconds do not try again; they use
/// a cached set up to a day old that has the token's `kid`, or fail.
#[derive(Default)]
struct KeyCache {
    state: tokio::sync::Mutex<CachedKeys>,
    refresh: tokio::sync::Mutex<()>,
}
#[derive(Default)]
struct CachedKeys {
    keys: Option<(Instant, jsonwebtoken::jwk::JwkSet)>,
    failed_at: Option<Instant>,
}
use std::time::Instant;
const KEYS_FRESH_SECS: u64 = 300;
const KEYS_UNKNOWN_KID_SECS: u64 = 30;
const KEYS_FAILURE_BACKOFF_SECS: u64 = 30;
const KEYS_STALE_MAX_SECS: u64 = 24 * 60 * 60;

impl CachedKeys {
    /// The answer the cache can give at `now` without fetching, or `None` to fetch.
    fn lookup(&self, kid: &str, now: Instant) -> Option<Result<jsonwebtoken::jwk::JwkSet, ()>> {
        let age = |at: &Instant| now.saturating_duration_since(*at).as_secs();
        if let Some((at, keys)) = &self.keys {
            let age = age(at);
            if age < KEYS_FRESH_SECS && (keys.find(kid).is_some() || age < KEYS_UNKNOWN_KID_SECS) {
                return Some(Ok(keys.clone()));
            }
        }
        self.failed_at
            .is_some_and(|at| age(&at) < KEYS_FAILURE_BACKOFF_SECS)
            .then(|| self.stale(kid, now))
    }
    /// A cached set up to a day old at `now` that still has `kid`.
    fn stale(&self, kid: &str, now: Instant) -> Result<jsonwebtoken::jwk::JwkSet, ()> {
        self.keys
            .as_ref()
            .filter(|(at, keys)| {
                now.saturating_duration_since(*at).as_secs() < KEYS_STALE_MAX_SECS
                    && keys.find(kid).is_some()
            })
            .map(|(_, keys)| keys.clone())
            .ok_or(())
    }
}

static GOOGLE_KEYS: std::sync::LazyLock<KeyCache> = std::sync::LazyLock::new(KeyCache::default);
async fn google_keys(state: &AppState, token: &str) -> Result<jsonwebtoken::jwk::JwkSet, ()> {
    provider_keys(
        state,
        &GOOGLE_KEYS,
        "https://www.googleapis.com/oauth2/v3/certs",
        token,
    )
    .await
}
async fn provider_keys(
    state: &AppState,
    cache: &KeyCache,
    url: &str,
    token: &str,
) -> Result<jsonwebtoken::jwk::JwkSet, ()> {
    let header = jsonwebtoken::decode_header(token).map_err(|_| ())?;
    let kid = header.kid.ok_or(())?;
    if let Some(answer) = cache.state.lock().await.lookup(&kid, Instant::now()) {
        return answer;
    }
    // Single flight: whoever waited here re-reads what the refresh before it stored.
    let _refresh = cache.refresh.lock().await;
    if let Some(answer) = cache.state.lock().await.lookup(&kid, Instant::now()) {
        return answer;
    }
    let fetched: Result<jsonwebtoken::jwk::JwkSet, reqwest::Error> = async {
        state
            .http_client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    }
    .await;
    let mut cached = cache.state.lock().await;
    match fetched {
        Ok(keys) => {
            *cached = CachedKeys {
                keys: Some((Instant::now(), keys.clone())),
                failed_at: None,
            };
            Ok(keys)
        }
        Err(_) => {
            cached.failed_at = Some(Instant::now());
            cached.stale(&kid, Instant::now())
        }
    }
}
#[derive(Deserialize)]
pub struct LoginExchange {
    code: String,
    verifier: String,
    #[serde(default)]
    admin_setup: bool,
}
pub async fn kakao_exchange(
    State(state): State<AppState>,
    Json(q): Json<LoginExchange>,
) -> Result<Json<Value>, AuthError> {
    exchange(&state, q, "kakao").await
}
pub async fn google_exchange(
    State(state): State<AppState>,
    Json(q): Json<LoginExchange>,
) -> Result<Json<Value>, AuthError> {
    exchange(&state, q, "google").await
}
async fn exchange(
    state: &AppState,
    q: LoginExchange,
    provider: &str,
) -> Result<Json<Value>, AuthError> {
    if q.code.len() != 64 || q.verifier.len() != 64 {
        return Err(auth_error(StatusCode::BAD_REQUEST, "Invalid exchange"));
    }
    let row = sqlx::query_as::<_,(Uuid,bool,String)>("DELETE FROM oauth_handoffs WHERE exchange_hash=$1 AND challenge=$2 AND provider=$3 AND expires_at>now() AND callback_used AND user_id IS NOT NULL RETURNING user_id,is_new,client")
        .bind(handoff_hash(&q.code)).bind(handoff_hash(&q.verifier)).bind(provider)
        .fetch_optional(&state.pool).await.map_err(crate::errors::internal_error)?
        .ok_or_else(|| auth_error(StatusCode::UNAUTHORIZED, "로그인이 만료되었거나 이미 사용됐어요."))?;
    if q.admin_setup {
        if !matches!(row.2.as_str(), "site" | "team_site") {
            return Err(auth_error(
                StatusCode::FORBIDDEN,
                "관리자 웹에서 시작해 주세요.",
            ));
        }
        return admin_password::begin(state, row.0).await;
    }
    issue_session(state, row.0, row.1).await
}
/// The sign-in response every provider returns: an access and refresh pair
/// for `user_id`, and whether onboarding comes next.
async fn issue_session(
    state: &AppState,
    user_id: Uuid,
    is_new: bool,
) -> Result<Json<Value>, AuthError> {
    let role = sqlx::query_scalar::<_, String>("SELECT role FROM users WHERE id=$1")
        .bind(user_id)
        .fetch_one(&state.pool)
        .await
        .map_err(crate::errors::internal_error)?;
    let token = create_token(user_id, &role, &state.jwt_secret)
        .map_err(|_| auth_error(StatusCode::INTERNAL_SERVER_ERROR, "인증 오류"))?;
    let refresh = issue_refresh_token(&state.pool, user_id, &role, &state.jwt_secret)
        .await
        .map_err(|_| auth_error(StatusCode::INTERNAL_SERVER_ERROR, "인증 오류"))?;
    Ok(Json(
        json!({"token":token,"refresh_token":refresh,"is_new":is_new}),
    ))
}

// ── Sign in with Apple (native iOS only) ──
//
// The app signs in with Apple's native sheet and posts the identity token
// with the raw nonce whose SHA-256 it gave Apple. There is no web flow (no
// Services ID), so `aud` is the app's bundle ID. Apple sends no profile and
// the app requests no scopes: only the stable `sub` is stored.

const APPLE_ISSUER: &str = "https://appleid.apple.com";

/// The `.p8` key that signs Apple `client_secret`s, parsed once at startup.
#[derive(Clone)]
pub struct AppleSigningKey {
    team_id: String,
    key_id: String,
    key: jsonwebtoken::EncodingKey,
}

impl AppleSigningKey {
    /// `private_key_pem` may carry its line breaks as `\n` escapes (one-line
    /// env files). `None` when the PEM is not an ES256 (P-256 PKCS#8) key.
    pub fn parse(team_id: &str, key_id: &str, private_key_pem: &str) -> Option<Self> {
        let pem = private_key_pem.replace("\\n", "\n");
        Some(Self {
            team_id: team_id.to_owned(),
            key_id: key_id.to_owned(),
            key: jsonwebtoken::EncodingKey::from_ec_pem(pem.as_bytes()).ok()?,
        })
    }
}

/// Sign in with Apple settings, read once when the app is built.
#[derive(Clone)]
pub struct AppleConfig {
    /// `APPLE_SIGNIN_ENABLED` (default on). Gates sign-in only: deleting an
    /// existing Apple account still revokes its grant when this is off.
    pub enabled: bool,
    /// `APPLE_BUNDLE_ID`: the audience of Apple identity tokens.
    pub bundle_id: String,
    /// From `APPLE_TEAM_ID`, `APPLE_KEY_ID`, `APPLE_PRIVATE_KEY`; required
    /// for sign-in, because Apple requires revocation on account deletion.
    pub signing: Option<AppleSigningKey>,
    /// Apple's endpoints; tests point them at a mock server.
    pub keys_url: String,
    pub token_url: String,
    pub revoke_url: String,
    /// The whole revocation (token, keys, revoke) gives up after this and
    /// deletion goes on.
    pub revoke_timeout: std::time::Duration,
    keys: std::sync::Arc<KeyCache>,
}

impl AppleConfig {
    pub fn new(enabled: bool, bundle_id: &str, signing: Option<AppleSigningKey>) -> Self {
        Self::with_base_url(enabled, bundle_id, signing, APPLE_ISSUER)
    }

    /// [`AppleConfig::new`] with Apple's endpoints under `base_url` (tests).
    pub fn with_base_url(
        enabled: bool,
        bundle_id: &str,
        signing: Option<AppleSigningKey>,
        base_url: &str,
    ) -> Self {
        let base_url = base_url.trim_end_matches('/');
        Self {
            enabled,
            bundle_id: bundle_id.to_owned(),
            signing,
            keys_url: format!("{base_url}/auth/keys"),
            token_url: format!("{base_url}/auth/token"),
            revoke_url: format!("{base_url}/auth/revoke"),
            revoke_timeout: std::time::Duration::from_secs(10),
            keys: std::sync::Arc::default(),
        }
    }

    pub fn from_env() -> Self {
        let apple_env = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty() && !value.starts_with("CHANGE_ME"))
        };
        let enabled = !apple_env("APPLE_SIGNIN_ENABLED")
            .is_some_and(|value| matches!(value.to_ascii_lowercase().as_str(), "false" | "0"));
        let bundle_id = apple_env("APPLE_BUNDLE_ID").unwrap_or_else(|| "kr.mazimi.app".into());
        let signing = match (
            apple_env("APPLE_TEAM_ID"),
            apple_env("APPLE_KEY_ID"),
            apple_env("APPLE_PRIVATE_KEY"),
        ) {
            (Some(team_id), Some(key_id), Some(pem)) => {
                let parsed = AppleSigningKey::parse(&team_id, &key_id, &pem);
                if parsed.is_none() {
                    tracing::warn!(
                        "APPLE_PRIVATE_KEY is not an ES256 key; Sign in with Apple stays off"
                    );
                }
                parsed
            }
            _ => None,
        };
        Self::new(enabled, &bundle_id, signing)
    }

    /// Whether the app may offer Sign in with Apple: switched on and able to
    /// revoke grants on account deletion.
    pub fn sign_in_available(&self) -> bool {
        self.enabled && self.signing.is_some()
    }
}

#[derive(Debug, Deserialize)]
struct AppleClaims {
    sub: String,
    nonce: Option<String>,
}

/// Verifies an Apple identity token: RS256 with a key from Apple's JWKS,
/// Apple's issuer, this app as audience, not expired, a usable `sub`, and,
/// for sign-in, the nonce the app hashed. Tokens from Apple's token endpoint
/// (account deletion) carry no app nonce and pass `None`.
fn verify_apple_token(
    token: &str,
    keys: &jsonwebtoken::jwk::JwkSet,
    bundle_id: &str,
    nonce_hash: Option<&str>,
) -> Result<AppleClaims, ()> {
    use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
    let header = decode_header(token).map_err(|_| ())?;
    if header.alg != Algorithm::RS256 {
        return Err(());
    }
    let key = keys.find(header.kid.as_deref().ok_or(())?).ok_or(())?;
    let mut validation = Validation::new(Algorithm::RS256);
    validation.set_audience(&[bundle_id]);
    validation.set_issuer(&[APPLE_ISSUER]);
    validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let claims = decode::<AppleClaims>(
        token,
        &DecodingKey::from_jwk(key).map_err(|_| ())?,
        &validation,
    )
    .map_err(|_| ())?
    .claims;
    if claims.sub.is_empty()
        || claims.sub.len() > 255
        || !claims.sub.is_ascii()
        || nonce_hash.is_some_and(|hash| {
            !claims
                .nonce
                .as_deref()
                .is_some_and(|nonce| nonce.eq_ignore_ascii_case(hash))
        })
    {
        return Err(());
    }
    Ok(claims)
}

/// Fetches Apple's keys and verifies `token` with them.
async fn verify_apple(
    state: &AppState,
    token: &str,
    nonce_hash: Option<&str>,
) -> Result<AppleClaims, ()> {
    let keys = provider_keys(state, &state.apple.keys, &state.apple.keys_url, token).await?;
    verify_apple_token(token, &keys, &state.apple.bundle_id, nonce_hash)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppleNativeLogin {
    identity_token: String,
    /// The raw nonce; Apple saw only its SHA-256 hex.
    nonce: String,
}

/// POST /api/v1/auth/apple/native
///
/// Signs in with an Apple identity token from the iOS app and returns the
/// same body as `/auth/{provider}/exchange`.
pub async fn apple_native(
    State(state): State<AppState>,
    Json(q): Json<AppleNativeLogin>,
) -> Result<Json<Value>, AuthError> {
    if !state.apple.sign_in_available() {
        return Err(auth_error(
            StatusCode::SERVICE_UNAVAILABLE,
            "아직 준비 중인 로그인 방식이에요.",
        ));
    }
    if q.identity_token.is_empty()
        || q.identity_token.len() > 8192
        || q.nonce.len() != 64
        || !q.nonce.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(auth_error(StatusCode::BAD_REQUEST, "Invalid login request"));
    }
    // Never log identity tokens or nonces.
    let claims = verify_apple(&state, &q.identity_token, Some(&handoff_hash(&q.nonce)))
        .await
        .map_err(|_| {
            tracing::warn!(provider = "apple", "OAuth provider verification failed");
            auth_error(StatusCode::UNAUTHORIZED, "Invalid login request")
        })?;
    let mut tx = state
        .pool
        .begin()
        .await
        .map_err(crate::errors::internal_error)?;
    let identity = Identity {
        id: claims.sub,
        nickname: None,
        image: None,
    };
    let (user_id, is_new) = upsert_identity(&mut tx, "apple", identity).await?;
    tx.commit().await.map_err(crate::errors::internal_error)?;
    issue_session(&state, user_id, is_new).await
}

/// Apple authorization codes are short printable tokens.
fn valid_apple_code(code: &str) -> bool {
    !code.is_empty() && code.len() <= 1024 && code.bytes().all(|b| b.is_ascii_graphic())
}

/// The ES256 `client_secret` JWT Apple's token and revoke endpoints take,
/// valid for five minutes from `now` (Unix seconds).
fn apple_client_secret(key: &AppleSigningKey, bundle_id: &str, now: i64) -> Result<String, ()> {
    use jsonwebtoken::{encode, Algorithm, Header};
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(key.key_id.clone());
    let claims = json!({
        "iss": key.team_id,
        "iat": now,
        "exp": now + 300,
        "aud": APPLE_ISSUER,
        "sub": bundle_id,
    });
    encode(&header, &claims, &key.key).map_err(|_| ())
}

/// Revokes this app's Apple grant before an Apple account is deleted, as
/// Apple requires. Best-effort and never blocks deletion: a missing code or
/// key, an Apple failure, or no answer within `revoke_timeout` is logged and
/// the account is deleted anyway. Apple's tokens live only in this call;
/// none is stored or logged.
async fn revoke_apple_grant(state: &AppState, account_sub: &str, code: Option<&str>) {
    let outcome = tokio::time::timeout(
        state.apple.revoke_timeout,
        revoke_apple_grant_within(state, account_sub, code),
    )
    .await
    .unwrap_or(Err("timed out"));
    if let Err(reason) = outcome {
        tracing::warn!(
            provider = "apple",
            reason,
            "Apple token revocation skipped; deleting the account anyway"
        );
    }
}

/// [`revoke_apple_grant`] without the deadline; `Err` is why it was skipped.
/// A code from a different Apple ID still has its grant revoked: Apple
/// issued it to this app on this device.
async fn revoke_apple_grant_within(
    state: &AppState,
    account_sub: &str,
    code: Option<&str>,
) -> Result<(), &'static str> {
    let code = code.ok_or("no authorization code")?;
    let key = state
        .apple
        .signing
        .as_ref()
        .ok_or("signing key not configured")?;
    let bundle_id = state.apple.bundle_id.as_str();
    let secret = apple_client_secret(key, bundle_id, chrono::Utc::now().timestamp())
        .map_err(|()| "client secret not signed")?;
    #[derive(Deserialize)]
    struct AppleTokens {
        refresh_token: Option<String>,
        access_token: Option<String>,
        id_token: String,
    }
    let tokens: AppleTokens = async {
        state
            .http_client
            .post(&state.apple.token_url)
            .form(&[
                ("client_id", bundle_id),
                ("client_secret", secret.as_str()),
                ("code", code),
                ("grant_type", "authorization_code"),
            ])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    }
    .await
    .map_err(|_: reqwest::Error| "authorization code exchange failed")?;
    match verify_apple(state, &tokens.id_token, None).await {
        Ok(claims) if claims.sub == account_sub => {}
        Ok(_) => tracing::warn!(
            provider = "apple",
            "Apple authorization code belongs to another Apple ID; revoking it and deleting the account"
        ),
        Err(()) => tracing::warn!(
            provider = "apple",
            "Apple token response not verified; revoking it and deleting the account"
        ),
    }
    let (token, hint) = match (&tokens.refresh_token, &tokens.access_token) {
        (Some(token), _) => (token.as_str(), "refresh_token"),
        (None, Some(token)) => (token.as_str(), "access_token"),
        (None, None) => return Err("no token to revoke"),
    };
    state
        .http_client
        .post(&state.apple.revoke_url)
        .form(&[
            ("client_id", bundle_id),
            ("client_secret", secret.as_str()),
            ("token", token),
            ("token_type_hint", hint),
        ])
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map(drop)
        .map_err(|_| "revoke request failed")
}

#[cfg(test)]
mod oauth_tests {
    use super::*;
    use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
    #[test]
    fn google_identity_requires_valid_signature_audience_issuer_expiry_and_nonce() {
        // Deliberately public fixture; NEVER use this key outside these tests.
        let key = EncodingKey::from_rsa_pem(include_bytes!(
            "../../tests/fixtures/oauth-test-only.private"
        ))
        .unwrap();
        let keys = serde_json::from_str(include_str!(
            "../../tests/fixtures/oauth-test-only.jwks.json"
        ))
        .unwrap();
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some("mazimi-test-only".into());
        let claims = json!({"sub":"google-123", "aud":"client-id", "iss":"https://accounts.google.com", "exp":chrono::Utc::now().timestamp()+300,"nonce":"test-nonce","name":"테스트"});
        let sign = |claims: &Value| encode(&header, claims, &key).unwrap();
        assert_eq!(
            verify_google_token(&sign(&claims), &keys, "client-id", "test-nonce")
                .unwrap()
                .sub,
            "google-123"
        );
        for (field, wrong) in [
            ("aud", json!("another-client")),
            ("iss", json!("https://attacker.invalid")),
            ("exp", json!(1)),
            ("nonce", json!("another-flow")),
            ("sub", json!("")),
            ("azp", json!("another-client")),
        ] {
            let mut modified = claims.clone();
            modified[field] = wrong;
            assert!(
                verify_google_token(&sign(&modified), &keys, "client-id", "test-nonce").is_err(),
                "accepted invalid {field}"
            );
        }
        let mut missing = claims.clone();
        missing.as_object_mut().unwrap().remove("nonce");
        assert!(verify_google_token(&sign(&missing), &keys, "client-id", "test-nonce").is_err());
        let token = sign(&claims);
        let mut parts: Vec<_> = token.split('.').map(str::to_owned).collect();
        let replacement = if parts[2].starts_with('A') { "B" } else { "A" };
        parts[2].replace_range(0..1, replacement);
        assert!(verify_google_token(&parts.join("."), &keys, "client-id", "test-nonce").is_err());
        header.kid = Some("unknown".into());
        assert!(verify_google_token(
            &encode(&header, &claims, &key).unwrap(),
            &keys,
            "client-id",
            "test-nonce"
        )
        .is_err());
        let token = encode(
            &Header::new(Algorithm::HS256),
            &claims,
            &EncodingKey::from_secret(b"public-key-is-not-a-secret"),
        )
        .unwrap();
        assert!(verify_google_token(&token, &keys, "client-id", "test-nonce").is_err());
    }

    #[test]
    fn apple_identity_requires_signature_audience_issuer_expiry_nonce_and_known_key() {
        // Deliberately public fixture; NEVER use this key outside these tests.
        let key = EncodingKey::from_rsa_pem(include_bytes!(
            "../../tests/fixtures/oauth-test-only.private"
        ))
        .unwrap();
        let keys = serde_json::from_str(include_str!(
            "../../tests/fixtures/oauth-test-only.jwks.json"
        ))
        .unwrap();
        let raw_nonce = "ab".repeat(32);
        let nonce_hash = handoff_hash(&raw_nonce);
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some("mazimi-test-only".into());
        let claims = json!({"sub":"001234.abcdef.0123", "aud":"kr.mazimi.app", "iss":"https://appleid.apple.com", "exp":chrono::Utc::now().timestamp()+300, "nonce":nonce_hash, "nonce_supported":true});
        let sign = |claims: &Value| encode(&header, claims, &key).unwrap();
        let verify =
            |token: &str| verify_apple_token(token, &keys, "kr.mazimi.app", Some(&nonce_hash));
        assert_eq!(verify(&sign(&claims)).unwrap().sub, "001234.abcdef.0123");
        // The deletion path verifies Apple's token response, which has no app nonce.
        let mut no_nonce = claims.clone();
        no_nonce.as_object_mut().unwrap().remove("nonce");
        assert!(verify_apple_token(&sign(&no_nonce), &keys, "kr.mazimi.app", None).is_ok());
        assert!(
            verify(&sign(&no_nonce)).is_err(),
            "sign-in accepted a token without nonce"
        );
        for (field, wrong) in [
            ("aud", json!("kr.attacker.app")),
            ("iss", json!("https://accounts.google.com")),
            ("exp", json!(1)),
            ("nonce", json!(raw_nonce)),
            ("nonce", json!(handoff_hash("another-flow"))),
            ("sub", json!("")),
            ("sub", json!("x".repeat(256))),
        ] {
            let mut modified = claims.clone();
            modified[field] = wrong;
            assert!(
                verify(&sign(&modified)).is_err(),
                "accepted invalid {field}"
            );
        }
        for required in ["exp", "aud", "iss", "sub"] {
            let mut missing = claims.clone();
            missing.as_object_mut().unwrap().remove(required);
            assert!(
                verify(&sign(&missing)).is_err(),
                "accepted missing {required}"
            );
        }
        let token = sign(&claims);
        let mut parts: Vec<_> = token.split('.').map(str::to_owned).collect();
        let replacement = if parts[2].starts_with('A') { "B" } else { "A" };
        parts[2].replace_range(0..1, replacement);
        assert!(
            verify(&parts.join(".")).is_err(),
            "accepted a bad signature"
        );
        header.kid = Some("unknown".into());
        assert!(
            verify(&encode(&header, &claims, &key).unwrap()).is_err(),
            "accepted unknown kid"
        );
        let hs256 = encode(
            &Header::new(Algorithm::HS256),
            &claims,
            &EncodingKey::from_secret(b"public-key-is-not-a-secret"),
        )
        .unwrap();
        assert!(verify(&hs256).is_err(), "accepted HS256");
        let mut rs512 = Header::new(Algorithm::RS512);
        rs512.kid = Some("mazimi-test-only".into());
        assert!(
            verify(&encode(&rs512, &claims, &key).unwrap()).is_err(),
            "accepted RS512"
        );
    }

    #[test]
    fn apple_client_secret_is_es256_for_this_team_key_and_bundle_and_short_lived() {
        use jsonwebtoken::{decode, decode_header, DecodingKey, Validation};
        // Deliberately public fixture; NEVER use this key outside these tests.
        let pem = include_str!("../../tests/fixtures/apple-test-only-es256.private");
        let signing = |pem: &str| AppleSigningKey::parse("TEAM123456", "KEY1234567", pem);
        let now = chrono::Utc::now().timestamp();
        // Env files often carry the PEM on one line with `\n` escapes.
        let one_line = pem.trim().replace('\n', "\\n");
        assert!(!one_line.contains('\n'));
        assert!(signing(&one_line).is_some());
        let secret = apple_client_secret(&signing(pem).unwrap(), "kr.mazimi.app", now).unwrap();
        let header = decode_header(&secret).unwrap();
        assert_eq!(header.alg, Algorithm::ES256);
        assert_eq!(header.kid.as_deref(), Some("KEY1234567"));
        let mut validation = Validation::new(Algorithm::ES256);
        validation.set_audience(&["https://appleid.apple.com"]);
        validation.set_issuer(&["TEAM123456"]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        let claims = decode::<Value>(
            &secret,
            &DecodingKey::from_ec_pem(include_bytes!(
                "../../tests/fixtures/apple-test-only-es256.public"
            ))
            .unwrap(),
            &validation,
        )
        .unwrap()
        .claims;
        assert_eq!(claims["sub"], "kr.mazimi.app");
        assert_eq!(claims["iat"], now);
        let lifetime = claims["exp"].as_i64().unwrap() - now;
        assert!((1..=300).contains(&lifetime), "lifetime {lifetime}s");
        // Unusable keys are refused when the config is read, not at deletion time.
        assert!(signing("not a key").is_none());
        assert!(signing(include_str!("../../tests/fixtures/oauth-test-only.private")).is_none());
        let config = |enabled, signing| AppleConfig::new(enabled, "kr.mazimi.app", signing);
        assert!(config(true, signing(pem)).sign_in_available());
        assert!(
            !config(true, None).sign_in_available(),
            "sign-in needs the revocation key"
        );
        assert!(!config(false, signing(pem)).sign_in_available());
        assert_eq!(
            config(true, None).keys_url,
            "https://appleid.apple.com/auth/keys"
        );
    }

    #[test]
    fn apple_request_bounds() {
        assert!(valid_apple_code("c0ffee.0.abc.DEF-_"));
        assert!(!valid_apple_code(""));
        assert!(!valid_apple_code(&"a".repeat(1025)));
        assert!(!valid_apple_code("has space"));
        assert!(!valid_apple_code("비밀"));
        let strict: Result<AppleNativeLogin, _> = serde_json::from_value(json!({
            "identity_token": "t", "nonce": "n", "authorization_code": "c"
        }));
        assert!(strict.is_err(), "unknown fields must be rejected");
    }

    #[test]
    fn provider_key_cache_serves_fresh_backs_off_after_failure_and_caps_stale_age() {
        use std::time::Duration;
        let keys: jsonwebtoken::jwk::JwkSet = serde_json::from_str(include_str!(
            "../../tests/fixtures/oauth-test-only.jwks.json"
        ))
        .unwrap();
        // Ages are measured from `t0` to a `now` later by that many seconds.
        let t0 = Instant::now();
        let at = |secs: u64| t0 + Duration::from_secs(secs);
        let cache = |failed: bool| CachedKeys {
            keys: Some((t0, keys.clone())),
            failed_at: failed.then_some(t0),
        };
        let kid = "mazimi-test-only";
        // Fresh with the kid: served. Unknown kid: served only for 30 s, then refetch.
        assert!(cache(false).lookup(kid, at(10)).unwrap().is_ok());
        assert!(cache(false).lookup("rotated", at(10)).unwrap().is_ok());
        assert!(cache(false).lookup("rotated", at(60)).is_none());
        // Older than five minutes: refetch.
        assert!(cache(false).lookup(kid, at(400)).is_none());
        // A fetch failed seconds ago: no new fetch; a stale set with the kid is used.
        let failed_recently = CachedKeys {
            keys: Some((t0, keys.clone())),
            failed_at: Some(at(400)),
        };
        assert!(failed_recently.lookup(kid, at(405)).unwrap().is_ok());
        assert!(failed_recently.lookup("rotated", at(405)).unwrap().is_err());
        let nothing_cached = CachedKeys {
            keys: None,
            failed_at: Some(t0),
        };
        assert!(nothing_cached.lookup(kid, at(5)).unwrap().is_err());
        // The backoff ends after 30 s; a stale set is used for a day at most.
        assert!(failed_recently.lookup(kid, at(440)).is_none());
        assert!(cache(true).stale(kid, at(3600)).is_ok());
        assert!(cache(true).stale(kid, at(25 * 3600)).is_err());
    }
}
