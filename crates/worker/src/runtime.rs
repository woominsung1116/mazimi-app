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
/// So many checks in a row without a free pool connection, and the pool counts
/// as stuck: the jobs wait for good. A long job may fill it for minutes.
const CHECKS_WITHOUT_POOL: u32 = 10;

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
        Self::try_acquire(pool).await?.context(
            "another Mazimi worker scheduler is already active, or the database still holds the \
             session of one that ended",
        )
    }

    /// `None`: another session holds the lock.
    async fn try_acquire(pool: &PgPool) -> Result<Option<Self>> {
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
        Ok(acquired.then_some(Self { connection }))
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

    /// Keeps the heartbeat of the running worker: every `period` the lock's
    /// connection is asked whether the database answers, which a full pool
    /// cannot delay. While it is silent the heartbeat is gone; the question
    /// stays, and its answer brings the heartbeat back. A lost connection has
    /// lost the lock too, so it is taken again. Returns only when another
    /// scheduler holds it. `healthy` runs after each heartbeat.
    ///
    /// A pool that gives no connection at [`CHECKS_WITHOUT_POOL`] checks in a
    /// row takes the heartbeat away until it gives one. The heartbeat is written
    /// before the pool is asked, so it never grows older than the pause and two
    /// waits.
    pub async fn watch(
        &mut self,
        pool: &PgPool,
        period: Duration,
        healthy: impl Fn(),
    ) -> anyhow::Error {
        let mut held = true;
        let mut without_pool = 0;
        loop {
            tokio::time::sleep(period).await;
            if !held {
                match Self::try_acquire(pool).await {
                    Ok(Some(lease)) => {
                        tracing::warn!("scheduler lock taken again after a lost connection");
                        *self = lease;
                        held = true;
                    }
                    Ok(None) => {
                        return anyhow::anyhow!(
                            "the scheduler lock was lost and another session holds it"
                        )
                    }
                    Err(error) => {
                        tracing::error!(error = %error, "scheduler lock not taken again yet");
                        continue;
                    }
                }
            }
            let answer = {
                let mut question = std::pin::pin!(
                    sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&mut *self.connection)
                );
                let in_time = tokio::time::timeout(CHECK_WAIT, &mut question).await;
                match in_time {
                    Ok(answer) => answer,
                    Err(_) => {
                        remove_worker_heartbeat().await;
                        tracing::error!("the database does not answer the worker health check");
                        question.await
                    }
                }
            };
            match answer {
                Ok(_) => {
                    let stuck = without_pool >= CHECKS_WITHOUT_POOL;
                    if !stuck {
                        heartbeat(&healthy).await;
                    }
                    let free = tokio::time::timeout(CHECK_WAIT.min(period), pool.acquire()).await;
                    if matches!(free, Ok(Ok(_))) {
                        without_pool = 0;
                        if stuck {
                            tracing::warn!("the connection pool is free again");
                            heartbeat(&healthy).await;
                        }
                    } else {
                        without_pool += 1;
                        if without_pool >= CHECKS_WITHOUT_POOL {
                            remove_worker_heartbeat().await;
                            tracing::error!(checks = without_pool, "the connection pool is stuck");
                        }
                    }
                }
                Err(error) => {
                    remove_worker_heartbeat().await;
                    tracing::error!(error = %error, "scheduler lock connection lost");
                    // Never back to the pool: it may still hold the lock.
                    self.connection.close_on_drop();
                    held = false;
                }
            }
        }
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

async fn heartbeat(healthy: &impl Fn()) {
    match write_worker_heartbeat().await {
        Ok(()) => healthy(),
        Err(error) => tracing::error!(error = %error, "worker heartbeat update failed"),
    }
}

pub async fn write_worker_heartbeat() -> Result<()> {
    let timestamp = chrono::Utc::now().to_rfc3339();
    tokio::fs::write(WORKER_HEARTBEAT_PATH, timestamp)
        .await
        .context("failed to update worker heartbeat")
}

/// Tells an outside service that the worker runs and has its database
/// (`OPS_WORKER_HEARTBEAT_URL`, off when unset). The service raises the alarm
/// when the calls stop: a dead worker cannot report itself. The address is a
/// secret and never logged. To be called after every heartbeat: the first call
/// and then every fifth goes out, beside the caller, who never waits for it.
pub fn outside_heartbeat() -> impl Fn() {
    let url = std::env::var("OPS_WORKER_HEARTBEAT_URL").unwrap_or_default();
    ping_every_fifth(url.trim().to_string(), "https")
}

fn ping_every_fifth(url: String, scheme: &'static str) -> impl Fn() {
    let calls = std::sync::atomic::AtomicU32::new(0);
    move || {
        let call = calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if url.is_empty() || !call.is_multiple_of(5) {
            return;
        }
        let url = url.clone();
        tokio::spawn(async move {
            if let Err(error) = ping(&url, scheme).await {
                tracing::warn!(error = %error, "outside worker heartbeat failed");
            }
        });
    }
}

async fn ping(url: &str, scheme: &str) -> Result<()> {
    let url = reqwest::Url::parse(url)
        .map_err(|_| anyhow::anyhow!("OPS_WORKER_HEARTBEAT_URL is not an address"))?;
    anyhow::ensure!(
        url.scheme() == scheme,
        "OPS_WORKER_HEARTBEAT_URL must be {scheme}"
    );
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(reqwest::Error::without_url)?;
    Ok(())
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

    /// One scheduler lock per database.
    static LOCK_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// All connections are open before the test begins: on a busy machine a new
    /// one can take longer than the short limit the tests need.
    async fn test_pool(connections: usize) -> PgPool {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(connections as u32)
            .acquire_timeout(Duration::from_millis(200))
            .connect_lazy(&url)
            .expect("test database address");
        let mut open = Vec::new();
        tokio::time::timeout(Duration::from_secs(20), async {
            while open.len() < connections {
                match pool.acquire().await {
                    Ok(connection) => open.push(connection),
                    Err(sqlx::Error::PoolTimedOut) => {}
                    Err(error) => panic!("test database: {error}"),
                }
            }
        })
        .await
        .expect("test database");
        drop(open);
        pool
    }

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
        let pool = test_pool(2).await;
        let _alone = LOCK_TESTS.lock().await;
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

    /// `healthy` runs only with a written heartbeat. The file itself is one for
    /// the whole machine, so other test runs may write it too.
    #[tokio::test]
    async fn a_stuck_pool_takes_the_heartbeat_until_it_gives_a_connection() {
        let pool = test_pool(2).await;
        let _alone = LOCK_TESTS.lock().await;
        let mut lease = SchedulerLease::acquire(&pool).await.unwrap();
        let beats = std::sync::atomic::AtomicU32::new(0);
        let count = || beats.load(std::sync::atomic::Ordering::SeqCst);
        let period = Duration::from_millis(50);
        let until = |goal: u32| async move {
            while count() < goal {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let script = async {
            // Nine failures, one connection, and the count starts again.
            let busy = pool.acquire().await.unwrap();
            until(CHECKS_WITHOUT_POOL - 1).await;
            tokio::time::sleep(period + period / 5).await;
            drop(busy);
            until(CHECKS_WITHOUT_POOL + 1).await;
            let start = count();
            let busy = pool.acquire().await.unwrap();
            until(start + CHECKS_WITHOUT_POOL - 1).await;
            tokio::time::sleep(period * 12).await;
            let stuck = count();
            assert!(stuck <= start + CHECKS_WITHOUT_POOL + 1, "{start} {stuck}");
            tokio::time::sleep(period * 8).await;
            assert_eq!(count(), stuck, "no heartbeat while the pool is stuck");
            drop(busy);
            until(stuck + 3).await;
        };
        tokio::time::timeout(Duration::from_secs(20), async {
            tokio::select! {
                error = lease.watch(&pool, period, || {
                    beats.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }) => panic!("{error}"),
                () = script => {}
            }
        })
        .await
        .expect("the heartbeat comes back");
        lease.release().await;
    }

    /// A full pool does not cost the heartbeat, a lost connection is replaced
    /// with the lock on it, and a lock another session took ends the watch.
    #[tokio::test]
    async fn the_watch_keeps_the_lock_or_ends() {
        let pool = test_pool(3).await;
        let _alone = LOCK_TESTS.lock().await;
        let mut lease = SchedulerLease::acquire(&pool).await.unwrap();
        let pid = |connection: PoolConnection<Postgres>| async move {
            let mut connection = connection;
            sqlx::query_scalar::<_, Option<i32>>(
                "SELECT max(pid) FROM pg_locks WHERE locktype='advisory' AND granted
                   AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
                   AND (classid::bigint << 32) + objid::bigint = $1",
            )
            .bind(SCHEDULER_LOCK_KEY)
            .fetch_one(&mut *connection)
            .await
            .unwrap()
        };
        let end = |pid: i32| {
            let pool = pool.clone();
            async move {
                sqlx::query("SELECT pg_terminate_backend($1)")
                    .bind(pid)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        };
        let period = Duration::from_millis(50);
        let answers = std::sync::atomic::AtomicUsize::new(0);
        let count = || answers.load(std::sync::atomic::Ordering::SeqCst);
        // An outside heartbeat address that takes every call and never answers.
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let outside =
            super::ping_every_fifth(format!("http://{}", silent.local_addr().unwrap()), "http");
        let healthy = || {
            answers.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            outside();
        };
        let until = |more: usize| async move {
            let goal = count() + more;
            while count() < goal {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };

        let script = async {
            let busy = (pool.acquire().await.unwrap(), pool.acquire().await.unwrap());
            until(3).await;
            drop(busy);
            let first = pid(pool.acquire().await.unwrap()).await.unwrap();
            end(first).await;
            until(3).await;
            // Two more calls go out after the loss, although none was answered:
            // the watch would stand still for 10 s if it waited for one.
            let before = count().div_ceil(5);
            let mut calls = Vec::new();
            let more = async {
                while calls.len() < before + 2 {
                    calls.push(silent.accept().await.unwrap());
                }
            };
            let in_time = tokio::time::timeout(Duration::from_secs(5), more).await;
            in_time.expect("the outside heartbeat goes on");
            let second = pid(pool.acquire().await.unwrap()).await.unwrap();
            assert_ne!(first, second);
            second
        };
        let watched = tokio::time::timeout(Duration::from_secs(20), async {
            tokio::select! {
                error = lease.watch(&pool, period, healthy) => panic!("{error}"),
                pid = script => pid,
            }
        });
        let second = watched.await.expect("the watch goes on");

        // Another session waits for the lock and gets it with the loss.
        let other = test_pool(1).await;
        let mut thief = other.acquire().await.unwrap();
        let steal = async {
            tokio::join!(
                async {
                    sqlx::query("SELECT pg_advisory_lock($1)")
                        .bind(SCHEDULER_LOCK_KEY)
                        .execute(&mut *thief)
                        .await
                        .unwrap()
                },
                async {
                    tokio::time::sleep(period).await;
                    end(second).await
                }
            )
        };
        let ended = tokio::time::timeout(Duration::from_secs(20), async {
            tokio::join!(lease.watch(&pool, period * 4, healthy), steal).0
        });
        let error = ended.await.expect("the watch ends");
        assert!(error.to_string().contains("another session"), "{error}");
        thief.close().await.unwrap();
    }

    #[tokio::test]
    async fn the_heartbeat_reports_a_refusal_without_its_address() {
        use axum::{http::StatusCode, routing::get, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = Router::new()
            .route("/good-token", get(|| async { "ok" }))
            .route("/bad-token", get(|| async { StatusCode::NOT_FOUND }));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        ping(&format!("{base}/good-token"), "http").await.unwrap();
        for (url, scheme) in [
            (format!("{base}/bad-token"), "http"),
            (format!("{base}/bad-token"), "https"),
            ("bad-token".to_string(), "https"),
        ] {
            let error = format!("{:#}", ping(&url, scheme).await.unwrap_err());
            assert!(!error.contains("bad-token"), "{error}");
        }
    }
}
