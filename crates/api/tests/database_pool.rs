//! The API's connections: taken at start and kept, but one is enough to start
//! beside an old process that still has its own. Its own binary: it sets the
//! pool's environment.

use mazimi_core::{connect_database, DatabaseConfig, PoolRole};
use sqlx::{Connection, PgConnection, PgPool};
use std::time::{Duration, Instant};

#[tokio::test]
async fn the_api_starts_with_what_is_free_and_then_takes_and_keeps_its_share() {
    let url = std::env::var("DATABASE_URL").expect("isolated test database required");
    let mut admin = PgConnection::connect(&url).await.unwrap();
    let role = format!("pool_{}", uuid::Uuid::new_v4().simple());
    // Stands in for the pooler: five sessions in all.
    sqlx::raw_sql(&format!(
        "CREATE ROLE {role} LOGIN PASSWORD 'local' CONNECTION LIMIT 5"
    ))
    .execute(&mut admin)
    .await
    .unwrap();
    let mut limited = reqwest::Url::parse(&url).unwrap();
    limited.set_username(&role).unwrap();
    limited.set_password(Some("local")).unwrap();

    // The old process has four of them.
    let mut old = Vec::new();
    for _ in 0..4 {
        old.push(PgConnection::connect(limited.as_str()).await.unwrap());
    }
    std::env::set_var("DATABASE_URL", limited.as_str());
    std::env::set_var("API_DB_MAX_CONNECTIONS", "4");
    std::env::set_var("API_DB_ACQUIRE_TIMEOUT_SECS", "1");
    std::env::set_var("DB_MIN_CONNECTIONS", "0");
    let pool = connect_database(&DatabaseConfig::from_env(PoolRole::Api).unwrap())
        .await
        .expect("one free session is enough to start");
    assert!(sqlx::query("SELECT 1").execute(&pool).await.is_ok());

    // Counted by the database: the pool counts one it is still opening.
    let watch = PgPool::connect(&url).await.unwrap();
    let sessions = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM pg_stat_activity WHERE usename = $1")
            .bind(&role)
            .fetch_one(&watch)
            .await
            .unwrap()
    };
    assert_eq!(sessions().await, 5);
    let full = || async {
        let started = Instant::now();
        while sessions().await < 4 {
            assert!(started.elapsed() < Duration::from_secs(20), "not refilled");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    for connection in old.drain(..) {
        connection.close().await.unwrap();
    }
    full().await;

    // Others cannot take the API's share: the fifth is the last.
    let last = PgConnection::connect(limited.as_str()).await.unwrap();
    assert!(PgConnection::connect(limited.as_str()).await.is_err());
    last.close().await.unwrap();

    // Lost connections come back without a request asking for them. One that
    // was in use a moment ago costs a request, which is a 503.
    let end_all = || {
        sqlx::query("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE usename = $1")
            .bind(&role)
            .execute(&watch)
    };
    drop(futures_util::future::join_all((0..4).map(|_| pool.acquire())).await);
    tokio::time::sleep(Duration::from_millis(200)).await;
    end_all().await.unwrap();
    let lost = sqlx::query("SELECT 1").execute(&pool).await.unwrap_err();
    assert!(mazimi_core::is_unavailable(&lost), "{lost:?}");
    full().await;
    // Nobody asks: they are found and replaced within a few seconds, and the
    // next requests notice nothing.
    end_all().await.unwrap();
    full().await;
    let asked = (0..4).map(|_| sqlx::query("SELECT 1").execute(&pool));
    for answer in futures_util::future::join_all(asked).await {
        answer.unwrap();
    }
    full().await;

    pool.close().await;
    sqlx::raw_sql(&format!("DROP ROLE {role}"))
        .execute(&mut admin)
        .await
        .unwrap();
}
