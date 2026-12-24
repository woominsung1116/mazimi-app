use axum::{extract::State, http::StatusCode, Json};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::Duration;

pub async fn health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "mazimi-api",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

pub async fn health_detail(State(pool): State<PgPool>) -> Json<Value> {
    let db_ok = sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&pool)
        .await
        .is_ok();

    Json(json!({
        "status": if db_ok { "ok" } else { "degraded" },
        "db": db_ok,
    }))
}

/// Readiness is intentionally stricter than liveness. It verifies both DB
/// access and that every migration this binary carries is installed: an
/// out-of-order migration (a lower version merged after a higher one ran)
/// leaves MAX(version) current while its schema is missing.
/// A new process is not ready before it has read the catalogue, for up to 45
/// seconds: until then a member's lists cannot follow all of their answers.
/// Orchestrators must stop routing traffic when this returns 503, but should
/// not restart a live process solely because of a brief upstream DB outage.
pub async fn readiness(State(pool): State<PgPool>) -> (StatusCode, Json<Value>) {
    let check = tokio::time::timeout(Duration::from_secs(3), async {
        let database_ok = sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&pool)
            .await
            .is_ok();
        if !database_ok {
            return (false, false);
        }

        let installed = sqlx::query_scalar::<_, i64>(
            "SELECT version FROM _sqlx_migrations WHERE success = true",
        )
        .fetch_all(&pool)
        .await;

        (
            true,
            installed
                .map(|versions| {
                    let installed: std::collections::HashSet<i64> = versions.into_iter().collect();
                    crate::MIGRATOR
                        .iter()
                        .all(|migration| installed.contains(&migration.version))
                })
                .unwrap_or(false),
        )
    })
    .await;

    let (database_ok, schema_ok) = check.unwrap_or((false, false));
    let catalogue_ok = crate::services::recommendation_cache::serves_lists();
    let ready = database_ok && schema_ok && catalogue_ok;
    (
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(json!({
            "status": if ready { "ready" } else { "not_ready" },
            "db": database_ok,
            "schema": schema_ok,
            "catalogue": catalogue_ok
        })),
    )
}
