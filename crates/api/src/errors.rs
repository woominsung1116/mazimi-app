//! Shared error-response helpers.
//!
//! Handlers that hit an unexpected DB / internal failure should route the
//! error through [`internal_error`] instead of embedding the raw
//! `sqlx::Error` (or any other `Display`-able error) into the JSON body.
//! Raw DB errors can leak schema details, table/column names, constraint
//! names, and query fragments to the client — so production
//! responses carry a generic message only.
//!
//! The real error is always logged server-side via `tracing::error!` so
//! nothing is lost for debugging; only the HTTP response is sanitized.
//!
//! This is defense-in-depth: `error_sanitization_middleware` in `lib.rs`
//! already rewrites any 5xx response body in non-local environments, but
//! handlers should not rely solely on that safety net — the generic
//! message should be the one actually constructed at the call site too.

use axum::{http::StatusCode, Json};
use serde_json::{json, Value};

/// Generic message returned to the client for any internal/DB failure.
/// Intentionally uninformative by design.
pub const GENERIC_ERROR_MESSAGE: &str = "일시적인 오류가 발생했습니다. 잠시 후 다시 시도해주세요.";

/// Build a `500 Internal Server Error` response from any displayable error
/// (typically `sqlx::Error`). Logs the full error server-side; the client
/// only ever receives [`GENERIC_ERROR_MESSAGE`]. An error that only says that
/// no database connection was to be had is a `503` ([`busy`]).
///
/// Usage: `.map_err(crate::errors::internal_error)?`
pub fn internal_error<E: std::fmt::Display + 'static>(e: E) -> (StatusCode, Json<Value>) {
    if no_connection(&e) {
        return busy(&e.to_string());
    }
    tracing::error!(error = %e, "internal server error");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": GENERIC_ERROR_MESSAGE })),
    )
}

/// [`mazimi_core::is_unavailable`] of a database error, bare or wrapped.
fn no_connection(error: &dyn std::any::Any) -> bool {
    let wrapped = || {
        error
            .downcast_ref::<anyhow::Error>()?
            .downcast_ref::<sqlx::Error>()
    };
    error
        .downcast_ref::<sqlx::Error>()
        .or_else(wrapped)
        .is_some_and(mazimi_core::is_unavailable)
}

/// `503 Service Unavailable` for work this server does not take on now. The
/// response carries `Retry-After` (`error_sanitization_middleware`); `reason`
/// is for the log.
pub fn busy(reason: &str) -> (StatusCode, Json<Value>) {
    tracing::warn!(reason, "request answered 503");
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({ "error": GENERIC_ERROR_MESSAGE })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No connection is a 503 whatever wraps it; a failed query stays a 500.
    #[tokio::test]
    async fn no_connection_is_503_and_a_failed_query_500() {
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(std::time::Duration::from_millis(200))
            .connect(&url)
            .await
            .unwrap();
        let raise = |message: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::raw_sql(&format!("DO $$ BEGIN RAISE EXCEPTION '{message}'; END $$"))
                    .execute(&pool)
                    .await
                    .unwrap_err()
            }
        };
        let refused = raise(
            "MaxClientsInSessionMode: max clients reached - in Session mode max clients are limited to pool_size",
        )
        .await;
        assert_eq!(internal_error(refused).0, 503);
        assert_eq!(internal_error(raise("anything else").await).0, 500);

        let _held = pool.acquire().await.unwrap();
        let exhausted = || async { pool.acquire().await.map(|_| ()).unwrap_err() };
        assert_eq!(internal_error(exhausted().await).0, 503);
        let wrapped = anyhow::Error::from(exhausted().await).context("reading the profile");
        assert_eq!(internal_error(wrapped).0, 503);
    }
}
