//! Regression tests of the 2026-12-24 security audit.
use super::*;
use std::sync::{Arc, Mutex};

async fn pool() -> sqlx::PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap()
}

async fn program(pool: &sqlx::PgPool) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO programs (title,source_type,program_type,program_status,is_active)
         VALUES ('보안 점검','manual','policy','active',true) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn remove(pool: &sqlx::PgPool, users: &[Uuid], programs: &[Uuid]) {
    for (table, column, ids) in [
        ("users", "id", users),
        ("application_program_snapshots", "program_id", programs),
        ("programs", "id", programs),
    ] {
        sqlx::query(&format!("DELETE FROM {table} WHERE {column} = ANY($1)"))
            .bind(ids)
            .execute(pool)
            .await
            .unwrap();
    }
}

async fn post(base: &str, token: &str, path: &str, body: Value) -> (u16, Value) {
    let response = Client::new()
        .post(format!("{base}/api/v1/{path}"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[tokio::test]
async fn deleting_a_kakao_account_leaves_the_unlink_to_the_worker() {
    let base = start_test_server().await;
    let pool = pool().await;
    let kakao_id = (Uuid::new_v4().as_u128() % 10_000_000_000).to_string();
    let user: Uuid = sqlx::query_scalar(
        "INSERT INTO users (auth_provider, auth_provider_id) VALUES ('kakao', $1) RETURNING id",
    )
    .bind(&kakao_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let token = api::auth::create_token(user, "user", JWT_SECRET).unwrap();
    let body = json!({"confirmation": "회원 탈퇴"});
    assert_eq!(delete_account(&base, &token, body).await, 200);
    let left: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM users WHERE id = $1),
                (SELECT count(*) FROM kakao_unlink_jobs WHERE kakao_id = $2)",
    )
    .bind(user)
    .bind(&kakao_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, (0, 1), "(account, unlink job)");
    for table in ["kakao_unlink_jobs"] {
        let forced: bool = sqlx::query_scalar(
            "SELECT relrowsecurity AND relforcerowsecurity FROM pg_class WHERE oid = $1::regclass",
        )
        .bind(table)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(forced, "{table}");
    }
    sqlx::query("DELETE FROM kakao_unlink_jobs WHERE kakao_id = $1")
        .bind(&kakao_id)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_admin_reads_only_their_own_profile_by_id() {
    let base = start_test_server().await;
    let (member, member_token, _) = create_test_user(&base).await;
    let (admin, admin_token) = create_test_admin(&base).await;
    let read = |token: String| {
        Client::new()
            .get(format!("{base}/api/v1/profile/{member}"))
            .bearer_auth(token)
            .send()
    };
    assert_eq!(read(admin_token).await.unwrap().status(), 403);
    assert_eq!(read(member_token).await.unwrap().status(), 200);
    remove(&pool().await, &[member, admin], &[]).await;
}
