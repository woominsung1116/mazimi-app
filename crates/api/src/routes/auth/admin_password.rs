//! Passwords are a sign-in method for an existing admin, never a source of
//! permissions. Enrolment and reset require a fresh, single-use site handoff.
use super::{auth_error, handoff_hash, issue_session, random_code, AuthError};
use crate::{client_ip::ClientNetwork, errors::internal_error, AppState};
use argon2::{
    password_hash::{rand_core::OsRng, SaltString},
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
};
use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

pub(super) async fn begin(state: &AppState, id: Uuid) -> Result<Json<Value>, AuthError> {
    let proof = random_code();
    let row = sqlx::query(
        "INSERT INTO admin_password_setups(user_id,proof_hash,expires_at)
         SELECT id,$2,now()+interval '10 minutes' FROM users WHERE id=$1 AND role='admin'
         ON CONFLICT (user_id) DO UPDATE SET proof_hash=excluded.proof_hash,expires_at=excluded.expires_at",
    )
    .bind(id)
    .bind(handoff_hash(&proof))
    .execute(&state.pool)
    .await
    .map_err(internal_error)?;
    if row.rows_affected() != 1 {
        return Err(auth_error(
            StatusCode::FORBIDDEN,
            "관리자 계정만 설정할 수 있어요.",
        ));
    }
    Ok(Json(json!({"setup":proof})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    login_id: String,
    password: String,
    proof: Option<String>,
}

fn login_id(input: &str) -> Result<String, AuthError> {
    let id = input.trim().to_ascii_lowercase();
    if !(4..=40).contains(&id.len())
        || !id.as_bytes()[0].is_ascii_alphanumeric()
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    {
        return Err(auth_error(
            StatusCode::BAD_REQUEST,
            "아이디 형식을 확인해 주세요.",
        ));
    }
    Ok(id)
}

/// Five wrong passwords for one admin from one address shut that address out
/// of that admin's password sign-in for five minutes. Another address is not
/// affected, so a stranger cannot lock the admin out. Kept in this process's
/// memory only: the privacy policy keeps callers' addresses out of storage.
/// (`admin_passwords.failures` and `locked_until` belong to older releases.)
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(5 * 60);
type Failures = HashMap<(Uuid, IpAddr), (u32, Instant)>;
static FAILURES: LazyLock<Mutex<Failures>> = LazyLock::new(Mutex::default);

fn locked_out(user: Uuid, address: IpAddr) -> bool {
    let failures = FAILURES.lock().unwrap_or_else(PoisonError::into_inner);
    failures
        .get(&(user, address))
        .is_some_and(|(count, last)| *count >= MAX_FAILURES && last.elapsed() < LOCKOUT)
}

/// Wrong passwords for one admin, all addresses together, that tell the
/// operators. One address stops at [`MAX_FAILURES`], so it takes several.
const ALERT_FAILURES: u32 = 20;

/// Counts one checked password: the wrong ones for this admin from every
/// address in [`LOCKOUT`], `None` when this address was shut out meanwhile.
fn count_attempt(user: Uuid, address: IpAddr, valid: bool) -> Option<u32> {
    let mut failures = FAILURES.lock().unwrap_or_else(PoisonError::into_inner);
    failures.retain(|_, (_, last)| last.elapsed() < LOCKOUT);
    let key = (user, address);
    if failures
        .get(&key)
        .is_some_and(|(count, _)| *count >= MAX_FAILURES)
    {
        return None;
    }
    if valid {
        failures.remove(&key);
    } else {
        let entry = failures.entry(key).or_insert((0, Instant::now()));
        *entry = (entry.0 + 1, Instant::now());
    }
    let of_user = failures.iter().filter(|((id, _), _)| *id == user);
    Some(of_user.map(|(_, (count, _))| count).sum())
}

/// The event names the admin only: no address, login id or password. An
/// operator closes it on the operations screen.
async fn report_guessing(pool: &sqlx::PgPool, user: Uuid) {
    use mazimi_worker::operations::{record_event, EventCommand, Severity};
    let id = user.to_string();
    let recorded = record_event(
        pool,
        &EventCommand {
            fingerprint: &format!("admin_login:{id}"),
            severity: Severity::Warning,
            component: "admin",
            event_type: "admin_password_failures",
            subject_type: Some("user"),
            subject_id: Some(&id),
            message: "Many wrong passwords for one admin from several addresses",
            details: json!({"failures": ALERT_FAILURES, "within_minutes": LOCKOUT.as_secs() / 60}),
        },
    )
    .await;
    if let Err(error) = recorded {
        tracing::error!(error = %error, "failed to record wrong admin passwords");
    }
}

fn denied() -> AuthError {
    auth_error(
        StatusCode::UNAUTHORIZED,
        "아이디 또는 비밀번호를 확인해 주세요.",
    )
}

fn expired() -> AuthError {
    auth_error(StatusCode::UNAUTHORIZED, "본인 확인을 다시 해 주세요.")
}

// The permit stays with the blocking task even if the HTTP request is cancelled.
// Argon2id v19 defaults to 19 MiB, two passes and one lane per operation.
async fn password_work<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, argon2::password_hash::Error> + Send + 'static,
) -> Result<T, AuthError> {
    static SLOTS: Semaphore = Semaphore::const_new(2);
    let permit = SLOTS
        .try_acquire()
        .map_err(|_| auth_error(StatusCode::TOO_MANY_REQUESTS, "잠시 후 다시 시도해 주세요."))?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .ok()
    .and_then(Result::ok)
    .ok_or_else(|| auth_error(StatusCode::INTERNAL_SERVER_ERROR, "인증 오류"))
}

fn encode(password: &str) -> Result<String, argon2::password_hash::Error> {
    Argon2::default()
        .hash_password(password.as_bytes(), &SaltString::generate(&mut OsRng))
        .map(|hash| hash.to_string())
}

fn acceptable(id: &str, password: &str) -> bool {
    let lower = password.to_lowercase();
    (15..=128).contains(&password.chars().count())
        && password
            .split_whitespace()
            .collect::<String>()
            .chars()
            .take(8)
            .count()
            >= 8
        && !password.chars().any(char::is_control)
        && !lower.contains(id)
        && !["password", "12345678", "qwertyui", "mazimi", "마지미"]
            .iter()
            .any(|s| lower.contains(s))
        && password
            .chars()
            .collect::<std::collections::HashSet<_>>()
            .len()
            >= 4
}

pub async fn setup(
    State(state): State<AppState>,
    Json(q): Json<Credentials>,
) -> Result<Json<Value>, AuthError> {
    let proof = handoff_hash(&q.proof.filter(|s| s.len() == 64).ok_or_else(expired)?);
    let id = login_id(&q.login_id)?;
    let password: String = q.password.nfc().collect();
    if !acceptable(&id, &password) {
        return Err(auth_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "더 안전한 비밀번호를 설정해 주세요.",
        ));
    }
    // Reject missing, stale and revoked grants before doing expensive work.
    sqlx::query(
        "SELECT 1 FROM admin_password_setups s JOIN users u ON u.id=s.user_id
        WHERE s.proof_hash=$1 AND s.expires_at>now() AND u.role='admin'",
    )
    .bind(&proof)
    .fetch_optional(&state.pool)
    .await
    .map_err(internal_error)?
    .ok_or_else(expired)?;
    let hash = password_work(move || encode(&password)).await?;
    let mut tx = state.pool.begin().await.map_err(internal_error)?;
    let user: Uuid = sqlx::query_scalar(
        "DELETE FROM admin_password_setups s USING users u
        WHERE s.proof_hash=$1 AND s.expires_at>now() AND u.id=s.user_id AND u.role='admin'
        RETURNING s.user_id",
    )
    .bind(&proof)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal_error)?
    .ok_or_else(expired)?;
    // A reset ends every session the admin had: whoever knew the old password
    // may hold one. The rows go instead of being revoked, because a revoked
    // token presented later reads as theft and would end the new session too
    // (routes::auth::refresh); a token without a row is only refused.
    sqlx::query(
        "DELETE FROM refresh_tokens WHERE user_id=$1
           AND EXISTS (SELECT 1 FROM admin_passwords WHERE user_id=$1)",
    )
    .bind(user)
    .execute(&mut *tx)
    .await
    .map_err(internal_error)?;
    sqlx::query("INSERT INTO admin_passwords(user_id,login_id,password_hash) VALUES ($1,$2,$3)
        ON CONFLICT (user_id) DO UPDATE SET login_id=excluded.login_id, password_hash=excluded.password_hash,
        failures=0, locked_until=NULL, updated_at=now()")
        .bind(user).bind(id).bind(hash).execute(&mut *tx).await
        .map_err(|e| {
            if e.as_database_error().is_some_and(|e| e.is_unique_violation()) {
                auth_error(StatusCode::CONFLICT, "다른 아이디를 사용해 주세요.")
            } else {
                internal_error(e)
            }
        })?;
    tx.commit().await.map_err(internal_error)?;
    issue_session(&state, user, false).await
}

pub async fn login(
    State(state): State<AppState>,
    ClientNetwork(address): ClientNetwork,
    Json(q): Json<Credentials>,
) -> Result<Json<Value>, AuthError> {
    let id = login_id(&q.login_id).map_err(|_| denied())?;
    let password: String = q.password.nfc().collect();
    if password.chars().count() > 128 || password.is_empty() {
        return Err(denied());
    }
    let row = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT p.user_id,p.password_hash FROM admin_passwords p JOIN users u ON u.id=p.user_id
         WHERE p.login_id=$1 AND u.role='admin'",
    )
    .bind(&id)
    .fetch_optional(&state.pool)
    .await
    .map_err(internal_error)?
    .filter(|(user, _)| !locked_out(*user, address));
    let Some((user, hash)) = row else {
        // Unknown, locked and demoted accounts do the same amount of work.
        password_work(move || encode(&password)).await?;
        return Err(denied());
    };
    let expected = hash.clone();
    let valid = password_work(move || {
        let parsed = PasswordHash::new(&expected)?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await?;
    // A concurrent reset, role change or lockout invalidates this attempt.
    let current: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM admin_passwords p JOIN users u ON u.id=p.user_id
          WHERE p.user_id=$1 AND p.password_hash=$2 AND u.role='admin')",
    )
    .bind(user)
    .bind(hash)
    .fetch_one(&state.pool)
    .await
    .map_err(internal_error)?;
    let counted = count_attempt(user, address, valid);
    if !valid && counted == Some(ALERT_FAILURES) {
        report_guessing(&state.pool, user).await;
    }
    if !(valid && current && counted.is_some()) {
        return Err(denied());
    }
    issue_session(&state, user, false).await
}
