//! `WITHDRAWAL_NUMBERS_ENABLED` in its own process (an environment variable is
//! shared by every test of one): what each kind of deletion leaves behind.
use mazimi_worker::{kakao_unlink, privacy_retention};
use serde_json::json;
use sqlx::PgPool;
use std::net::SocketAddr;
use uuid::Uuid;

const SWITCH: &str = "WITHDRAWAL_NUMBERS_ENABLED";
const SECRET: &str = "withdrawal-numbers-test-secret-0123456789";

async fn user(pool: &PgPool, provider: &str, role: &str) -> Uuid {
    let number = (Uuid::new_v4().as_u128() % 10_000_000_000).to_string();
    sqlx::query_scalar(
        "INSERT INTO users (auth_provider, auth_provider_id, role, created_at)
         VALUES ($1, $2, $3, now() - interval '10 days') RETURNING id",
    )
    .bind(provider)
    .bind(number)
    .bind(role)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// (Kakao numbers, account numbers) kept now.
async fn kept(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM kakao_unlink_jobs), (SELECT count(*) FROM account_deletions)",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Three withdrawals in the app, an admin's, and the worker's clean-up of an
/// account that never agreed to the terms.
async fn delete_one_of_each(pool: &PgPool, base: &str) {
    for (provider, role) in [
        ("kakao", "user"),
        ("google", "user"),
        ("apple", "user"),
        ("kakao", "admin"),
    ] {
        let id = user(pool, provider, role).await;
        let token = api::auth::create_token(id, role, SECRET).unwrap();
        let status = reqwest::Client::new()
            .delete(format!("{base}/api/v1/auth/me"))
            .bearer_auth(token)
            .json(&json!({"confirmation": "회원 탈퇴"}))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 200, "{provider} {role}");
        assert!(gone(pool, id).await, "{provider} {role}");
    }
    let id = user(pool, "kakao", "user").await;
    let cutoff = chrono::Utc::now() - chrono::Duration::days(11);
    assert_eq!(
        privacy_retention::delete_unconsented_accounts(pool, cutoff)
            .await
            .unwrap(),
        1
    );
    assert!(gone(pool, id).await);
}

async fn gone(pool: &PgPool, id: Uuid) -> bool {
    sqlx::query_scalar("SELECT NOT EXISTS (SELECT 1 FROM users WHERE id = $1)")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Whether the worker's pass without a key opens the operational event.
async fn event(pool: &PgPool) -> bool {
    let summary = kakao_unlink::run(pool, "http://127.0.0.1:9", None)
        .await
        .unwrap();
    summary.problem(false).is_some()
}

#[tokio::test]
async fn numbers_are_kept_only_while_the_switch_is_on_and_always_expire() {
    let url = std::env::var("TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .connect(&url)
        .await
        .unwrap();
    api::MIGRATOR.run(&pool).await.unwrap();
    // This process is the only one on the test database now. An account left
    // by another test must not be taken for one of these.
    for sql in [
        "DELETE FROM kakao_unlink_jobs",
        "DELETE FROM account_deletions",
        "UPDATE users SET created_at = now() - interval '1 year' WHERE created_at BETWEEN now() - interval '11 days' AND now() - interval '7 days'",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    let app = api::build_app_with_env(pool.clone(), SECRET.into(), "local".into());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    std::env::remove_var(SWITCH);
    delete_one_of_each(&pool, &base).await;
    assert_eq!(kept(&pool).await, (0, 0), "off by default");
    assert!(!event(&pool).await);

    std::env::set_var(SWITCH, "true");
    delete_one_of_each(&pool, &base).await;
    assert_eq!(kept(&pool).await, (3, 5), "three Kakao accounts of five");
    assert!(event(&pool).await);

    // Turned off again: nothing new is kept, and what was kept expires.
    std::env::set_var(SWITCH, "false");
    delete_one_of_each(&pool, &base).await;
    assert_eq!(kept(&pool).await, (3, 5));
    for sql in [
        "UPDATE kakao_unlink_jobs SET requested_at = now() - interval '7 days 1 minute'",
        "UPDATE account_deletions SET deleted_at = now() - interval '10 days 1 minute'",
    ] {
        sqlx::query(sql).execute(&pool).await.unwrap();
    }
    assert!(!event(&pool).await);
    privacy_retention::run(&pool).await.unwrap();
    assert_eq!(kept(&pool).await, (0, 0));
}
