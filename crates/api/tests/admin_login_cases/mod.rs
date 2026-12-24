use super::*;
use sha2::{Digest, Sha256};

pub(super) async fn proof(base: &str, pool: &sqlx::PgPool, user: Uuid, kind: &str) -> (u16, Value) {
    let digest = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()));
    let code = digest(&Uuid::new_v4().to_string());
    let secret = digest(&Uuid::new_v4().to_string());
    sqlx::query("INSERT INTO oauth_handoffs(state_hash,challenge,client,provider,exchange_hash,callback_used,user_id)
        VALUES($1,$2,$3,'google',$4,true,$5)")
        .bind(digest(&Uuid::new_v4().to_string())).bind(digest(&secret)).bind(kind)
        .bind(digest(&code)).bind(user).execute(pool).await.unwrap();
    call(
        base,
        "google/exchange",
        json!({"code":code,"verifier":secret,"admin_setup":true}),
    )
    .await
}

pub(super) async fn call(base: &str, path: &str, data: Value) -> (u16, Value) {
    let res = Client::new()
        .post(format!("{base}/api/v1/auth/{path}"))
        .json(&data)
        .send()
        .await
        .unwrap();
    (
        res.status().as_u16(),
        res.json().await.unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn credentials_require_a_single_use_grant_and_a_current_admin_role() {
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let base = start_test_server().await;
    let (user, _) = create_test_admin(&base).await;
    let (member, _, _) = create_test_user(&base).await;
    assert_eq!(proof(&base, &pool, member, "site").await.0, 403);
    assert_eq!(proof(&base, &pool, user, "mobile").await.0, 403);
    let (status, grant) = proof(&base, &pool, user, "team_site").await;
    assert_eq!(status, 200);
    assert!(grant.get("token").is_none());
    let id = format!("m.{}", Uuid::new_v4().simple());
    let pass = Uuid::new_v4().to_string();
    let creds = json!({"login_id":id,"password":pass});
    let mut link = creds.clone();
    link["proof"] = grant["setup"].clone();
    let mut short = link.clone();
    short["password"] = json!("a");
    assert_eq!(call(&base, "admin/setup", creds.clone()).await.0, 401);
    assert_eq!(call(&base, "admin/setup", short).await.0, 422);
    assert_eq!(call(&base, "admin/setup", link.clone()).await.0, 200);
    assert_eq!(call(&base, "admin/setup", link).await.0, 401);
    let hash: String =
        sqlx::query_scalar("SELECT password_hash FROM admin_passwords WHERE user_id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(hash.starts_with("$argon2id$") && !hash.contains(&pass));
    let base = start_test_server().await;
    let wrong = json!({"login_id":id,"password":"wrong"});
    let miss = json!({"login_id":"missing-id","password":"wrong"});
    let denied = call(&base, "admin/login", wrong.clone()).await;
    assert_eq!(denied.0, 401);
    assert_eq!(call(&base, "admin/login", miss).await, denied);
    let (status, ok) = call(
        &base,
        "admin/login",
        json!({"login_id":id.to_uppercase(),"password":pass}),
    )
    .await;
    assert_eq!(status, 200);
    assert!(ok["refresh_token"].is_string());
    let me: Value = Client::new()
        .get(format!("{base}/api/v1/auth/me"))
        .bearer_auth(ok["token"].as_str().unwrap())
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["role"], "admin");
    assert_eq!(me["id"], user.to_string());
    let base = start_test_server().await;
    sqlx::query("UPDATE admin_passwords SET failures=4 WHERE user_id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(call(&base, "admin/login", wrong).await, denied);
    assert_eq!(call(&base, "admin/login", creds.clone()).await, denied);
    let (_, grant) = proof(&base, &pool, user, "site").await;
    sqlx::query("UPDATE admin_passwords SET locked_until=NULL WHERE user_id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE users SET role='user' WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let mut stale = creds.clone();
    stale["proof"] = grant["setup"].clone();
    assert_eq!(call(&base, "admin/setup", stale).await.0, 401);
    assert_eq!(call(&base, "admin/login", creds).await, denied);
    sqlx::query("DELETE FROM users WHERE id=ANY($1)")
        .bind(&[member, user][..])
        .execute(&pool)
        .await
        .unwrap();
}
