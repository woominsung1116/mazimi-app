use axum::{extract::State, http::StatusCode, Json};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::{Duration, Instant};

use crate::AppState;

pub async fn health() -> Json<Value> {
    Json(json!({
        "status": "ok",
        "service": "mazimi-api",
        "version": env!("CARGO_PKG_VERSION")
    }))
}

/// How long an answer about the database is kept: any number of checks costs
/// one query in this time.
const KEPT: Duration = Duration::from_secs(5);

/// How long an API that gets no connection still counts as ready after the
/// last successful check. All connections being in use is not a reason to
/// restart it; none for this long is.
const BUSY_GRACE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq)]
struct Checked {
    database: bool,
    schema: bool,
}

const READY: Checked = Checked {
    database: true,
    schema: true,
};
const UNREACHABLE: Checked = Checked {
    database: false,
    schema: false,
};

#[derive(Default)]
pub struct Readiness(tokio::sync::Mutex<Known>);

#[derive(Default)]
struct Known {
    last: Option<(Instant, Checked)>,
    /// When everything was last in order.
    well: Option<Instant>,
}

impl Readiness {
    /// The kept answer, else one check. Callers wait for the running check
    /// instead of starting another.
    async fn check(&self, pool: &PgPool) -> Checked {
        let mut known = self.0.lock().await;
        if let Some((at, answer)) = known.last {
            if at.elapsed() < KEPT {
                return answer;
            }
        }
        let answer = match installed_schema(pool).await {
            Some(answer) => {
                if answer == READY {
                    known.well = Some(Instant::now());
                }
                answer
            }
            None if known.well.is_some_and(|at| at.elapsed() < BUSY_GRACE) => {
                tracing::warn!("readiness: no database connection free; still ready");
                READY
            }
            None => UNREACHABLE,
        };
        known.last = Some((Instant::now(), answer));
        answer
    }
}

/// Whether the database answers and has every migration this binary carries;
/// `None` when no connection was free in time.
async fn installed_schema(pool: &PgPool) -> Option<Checked> {
    let check =
        sqlx::query_scalar::<_, i64>("SELECT version FROM _sqlx_migrations WHERE success = true")
            .fetch_all(pool);
    match tokio::time::timeout(Duration::from_secs(3), check).await {
        Err(_) | Ok(Err(sqlx::Error::PoolTimedOut)) => None,
        Ok(Ok(versions)) => {
            let installed: std::collections::HashSet<i64> = versions.into_iter().collect();
            Some(Checked {
                database: true,
                schema: crate::MIGRATOR
                    .iter()
                    .all(|migration| installed.contains(&migration.version)),
            })
        }
        // The database answered: it has no migrations.
        Ok(Err(error @ sqlx::Error::Database(_))) if !mazimi_core::is_unavailable(&error) => {
            Some(Checked {
                database: true,
                schema: false,
            })
        }
        Ok(Err(_)) => Some(UNREACHABLE),
    }
}

pub async fn health_detail(State(state): State<AppState>) -> Json<Value> {
    let db_ok = state.readiness.check(&state.pool).await.database;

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
pub async fn readiness(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let checked = state.readiness.check(&state.pool).await;
    let catalogue = crate::services::recommendation_cache::serves_lists();
    let ready = checked == READY && catalogue;
    (
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(json!({
            "status": if ready { "ready" } else { "not_ready" },
            "db": checked.database,
            "schema": checked.schema,
            "catalogue": catalogue
        })),
    )
}
