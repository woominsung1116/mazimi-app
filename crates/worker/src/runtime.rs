//! Runtime plumbing shared by the scheduler and bounded one-shot jobs.

use anyhow::{Context, Result};
use mazimi_core::{connect_database, DatabaseConfig, PoolRole};
use sqlx::{pool::PoolConnection, PgPool, Postgres};
use std::{future::Future, path::Path, time::Duration};
use tracing_subscriber::EnvFilter;

const SCHEDULER_LOCK_KEY: i64 = 0x4d41_5a49_4d49; // ASCII: MAZIMI
pub const WORKER_HEARTBEAT_PATH: &str = "/tmp/mazimi-worker.ready";

pub async fn connect_worker_pool() -> Result<PgPool> {
    let config = DatabaseConfig::from_env(PoolRole::Worker)?;
    connect_database(&config).await
}

pub async fn connect_job_pool() -> Result<PgPool> {
    let config = DatabaseConfig::from_env(PoolRole::OneShot)?;
    connect_database(&config).await
}

pub fn environment() -> Result<String> {
    let value = std::env::var("APP_ENV")
        .unwrap_or_else(|_| "production".to_string())
        .trim()
        .to_ascii_lowercase();
    anyhow::ensure!(
        matches!(value.as_str(), "local" | "test" | "staging" | "production"),
        "APP_ENV must be one of: local, test, staging, production"
    );
    Ok(value)
}

pub fn init_tracing(app_env: &str) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    if matches!(app_env, "staging" | "production") {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .with_current_span(false)
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
}

/// How long the start check waits before it logs that the database is silent,
/// and how often it does so. Below the 120 s `scripts/deploy.sh` gives a new
/// worker to become healthy.
const CHECK_WAIT: Duration = Duration::from_secs(15);
const CHECK_WAITS: u32 = 4;

/// The answer to one question, waited for at most [`CHECK_WAITS`] times
/// `wait`. The question is not sent again: a database that wakes up answers
/// the first one, and a broken connection is an error at once.
async fn answer_within<T>(wait: Duration, question: impl Future<Output = T>) -> Result<T> {
    let mut question = std::pin::pin!(question);
    for waited in 1..=CHECK_WAITS {
        match tokio::time::timeout(wait, &mut question).await {
            Ok(answer) => return Ok(answer),
            Err(_) => tracing::warn!(
                seconds = (wait * waited).as_secs(),
                "the database does not answer the start check"
            ),
        }
    }
    anyhow::bail!("the database did not answer the start check")
}

/// A session-level PostgreSQL advisory lock prevents duplicate schedulers
/// during rolling deploys or accidental horizontal scaling. One-shot jobs are
/// intentionally independent and rely on their bounded/idempotent contracts.
pub struct SchedulerLease {
    connection: PoolConnection<Postgres>,
}

impl SchedulerLease {
    pub async fn acquire(pool: &PgPool) -> Result<Self> {
        let mut connection = pool
            .acquire()
            .await
            .context("failed to reserve scheduler lock connection")?;
        let request = sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_lock($1)")
            .bind(SCHEDULER_LOCK_KEY)
            .fetch_one(&mut *connection);
        let acquired = answer_within(CHECK_WAIT, request)
            .await?
            .context("failed to acquire scheduler advisory lock")?;
        anyhow::ensure!(
            acquired,
            "another Mazimi worker scheduler is already active, or the database still holds the \
             session of one that ended"
        );
        Ok(Self { connection })
    }

    /// Does the database answer? Asked on the lease's own connection: the
    /// refreshes spawned at start can hold the rest of the pool for longer
    /// than the acquire timeout. A database that stays silent is given
    /// [`CHECK_WAITS`] times [`CHECK_WAIT`]; then the start fails.
    pub async fn check(&mut self) -> Result<()> {
        let query = sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&mut *self.connection);
        answer_within(CHECK_WAIT, query)
            .await?
            .context("the scheduler lock connection failed")?;
        Ok(())
    }

    pub async fn release(mut self) {
        if let Err(error) = sqlx::query_scalar::<_, bool>("SELECT pg_advisory_unlock($1)")
            .bind(SCHEDULER_LOCK_KEY)
            .fetch_one(&mut *self.connection)
            .await
        {
            tracing::warn!(error = %error, "failed to explicitly release scheduler lock");
        }
        if let Err(error) = self.connection.close().await {
            tracing::warn!(error = %error, "failed to close scheduler lock connection");
        }
    }
}

pub async fn write_worker_heartbeat() -> Result<()> {
    let timestamp = chrono::Utc::now().to_rfc3339();
    tokio::fs::write(WORKER_HEARTBEAT_PATH, timestamp)
        .await
        .context("failed to update worker heartbeat")
}

pub async fn remove_worker_heartbeat() {
    if Path::new(WORKER_HEARTBEAT_PATH).exists() {
        if let Err(error) = tokio::fs::remove_file(WORKER_HEARTBEAT_PATH).await {
            tracing::warn!(error = %error, "failed to remove worker heartbeat");
        }
    }
}

pub async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(error = %error, "failed to register Ctrl+C handler");
        }
    };

    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => tokio::select! {
                () = ctrl_c => {},
                _ = terminate.recv() => {},
            },
            Err(error) => {
                tracing::error!(error = %error, "failed to register SIGTERM handler");
                ctrl_c.await;
            }
        }
    }

    #[cfg(not(unix))]
    ctrl_c.await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A silent database is waited for, but not for ever.
    #[tokio::test]
    async fn the_start_check_waits_for_a_slow_answer_and_ends() {
        let wait = Duration::from_millis(100);
        let slow = async {
            tokio::time::sleep(wait * 2).await;
            1
        };
        assert_eq!(answer_within(wait, slow).await.unwrap(), 1);
        let started = std::time::Instant::now();
        let silent = answer_within(wait, std::future::pending::<()>()).await;
        assert!(silent.is_err());
        assert!(started.elapsed() >= wait * CHECK_WAITS);
    }

    /// 2026-12-24: the refreshes spawned at start held every connection for
    /// 15 s, and the readiness check that waited for one ended the worker.
    #[tokio::test]
    async fn the_readiness_check_does_not_wait_for_the_pool() {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .acquire_timeout(std::time::Duration::from_millis(200))
            .connect(&url)
            .await
            .expect("test database");
        let mut lease = SchedulerLease::acquire(&pool).await.unwrap();
        let busy = pool.acquire().await.unwrap();
        assert!(matches!(
            sqlx::query("SELECT 1").execute(&pool).await,
            Err(sqlx::Error::PoolTimedOut)
        ));
        lease.check().await.unwrap();
        drop(busy);
        lease.release().await;
    }
}
