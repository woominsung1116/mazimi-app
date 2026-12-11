//! 필수 약관 동의 per account (migration 20261211000001, routes::terms_consent).
use super::*;

/// The versions the API serves (routes::terms_consent), the same strings the
/// app shows (checked against the app's source below).
const TERMS_VERSION: &str = "2026-12-08";
const PRIVACY_VERSION: &str = "2026-12-08";

#[test]
fn the_versions_match_the_app() {
    let store = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/mobile/store/consent.ts"),
    )
    .unwrap();
    assert!(store.contains(&format!(
        "export const TERMS_VERSION = \"{TERMS_VERSION}\";"
    )));
    assert!(store.contains(&format!(
        "export const PRIVACY_VERSION = \"{PRIVACY_VERSION}\";"
    )));
}

async fn pool() -> sqlx::PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap()
}

fn url(base: &str) -> String {
    format!("{base}/api/v1/my/terms-consent")
}

async fn get(client: &Client, base: &str, token: &str) -> Value {
    let response = client
        .get(url(base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

async fn put(client: &Client, base: &str, token: &str, body: Value) -> (u16, Value) {
    let response = client
        .put(url(base))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

fn agreement() -> Value {
    json!({"terms_version": TERMS_VERSION, "privacy_version": PRIVACY_VERSION, "over_14": true})
}

async fn rows(pool: &sqlx::PgPool, user: Uuid) -> Vec<(String, String, bool)> {
    sqlx::query_as(
        "SELECT terms_version, privacy_version, over_14 FROM terms_consents
         WHERE user_id=$1 ORDER BY agreed_at",
    )
    .bind(user)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_new_account_is_asked_and_its_agreement_is_recorded_once() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;

    let fresh = get(&client, &base, &token).await;
    assert_eq!(fresh["required"], true);
    assert_eq!(fresh["terms_version"], TERMS_VERSION);
    assert_eq!(fresh["privacy_version"], PRIVACY_VERSION);
    assert_eq!(fresh["agreed_at"], Value::Null);

    let (status, agreed) = put(&client, &base, &token, agreement()).await;
    assert_eq!(status, 200);
    assert_eq!(agreed["required"], false);
    let first_time = agreed["agreed_at"].clone();
    assert!(first_time.is_string());
    assert_eq!(get(&client, &base, &token).await, agreed);

    // Agreeing again (a second device, a retried request) keeps the first time.
    let (status, again) = put(&client, &base, &token, agreement()).await;
    assert_eq!(status, 200);
    assert_eq!(again["agreed_at"], first_time);
    assert_eq!(
        rows(&pool, user).await,
        vec![(TERMS_VERSION.into(), PRIVACY_VERSION.into(), true)]
    );
}

#[tokio::test]
async fn consent_needs_a_token_and_only_touches_the_callers_account() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let (_, token, _) = create_test_user(&base).await;
    let (other, other_token, _) = create_test_user(&base).await;

    assert_eq!(client.get(url(&base)).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .put(url(&base))
            .json(&agreement())
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    // A user id in the body is refused, not honoured.
    let mut with_user = agreement();
    with_user["user_id"] = json!(other);
    let (status, _) = put(&client, &base, &token, with_user).await;
    assert_eq!(status, 422);
    let (status, _) = put(&client, &base, &token, agreement()).await;
    assert_eq!(status, 200);
    assert_eq!(get(&client, &base, &other_token).await["required"], true);
    assert!(rows(&pool, other).await.is_empty());
}

#[tokio::test]
async fn the_age_check_and_the_current_versions_are_required() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;

    let (status, body) = put(
        &client,
        &base,
        &token,
        json!({"terms_version": TERMS_VERSION, "privacy_version": PRIVACY_VERSION, "over_14": false}),
    )
    .await;
    assert_eq!(status, 422);
    assert_eq!(body["error"], "over_14_required");
    for body in [
        json!({"terms_version": "2026-01-01", "privacy_version": PRIVACY_VERSION, "over_14": true}),
        json!({"terms_version": TERMS_VERSION, "privacy_version": "2026-01-01", "over_14": true}),
    ] {
        let (status, answer) = put(&client, &base, &token, body.clone()).await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(answer["error"], "outdated_version");
    }
    for body in [
        json!({"terms_version": TERMS_VERSION, "privacy_version": PRIVACY_VERSION}),
        json!({"terms_version": TERMS_VERSION, "over_14": true}),
    ] {
        let (status, _) = put(&client, &base, &token, body.clone()).await;
        assert!(status == 400 || status == 422, "{body}: {status}");
    }
    assert!(rows(&pool, user).await.is_empty());
    assert_eq!(get(&client, &base, &token).await["required"], true);
}

#[tokio::test]
async fn an_agreement_to_older_versions_asks_again_and_stays_on_record() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;
    sqlx::query(
        "INSERT INTO terms_consents (user_id, terms_version, privacy_version, over_14, agreed_at)
         VALUES ($1, '2026-01-01', '2026-01-01', true, now() - interval '1 day')",
    )
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();

    assert_eq!(get(&client, &base, &token).await["required"], true);
    let (status, agreed) = put(&client, &base, &token, agreement()).await;
    assert_eq!(status, 200);
    assert_eq!(agreed["required"], false);
    assert_eq!(
        rows(&pool, user).await,
        vec![
            ("2026-01-01".into(), "2026-01-01".into(), true),
            (TERMS_VERSION.into(), PRIVACY_VERSION.into(), true),
        ]
    );
}

#[tokio::test]
async fn the_table_refuses_a_missing_age_check_and_client_roles() {
    migrate_once().await;
    let pool = pool().await;
    let (user, _, _) = create_test_user("").await;
    let refused = sqlx::query(
        "INSERT INTO terms_consents (user_id, terms_version, privacy_version, over_14)
         VALUES ($1, $2, $3, false)",
    )
    .bind(user)
    .bind(TERMS_VERSION)
    .bind(PRIVACY_VERSION)
    .execute(&pool)
    .await;
    assert!(refused.is_err(), "over_14 must be true");
    let forced: bool = sqlx::query_scalar(
        "SELECT relrowsecurity AND relforcerowsecurity FROM pg_class WHERE oid = 'terms_consents'::regclass",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(forced, "RLS is enabled and forced");
    for role in ["anon", "authenticated"] {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = $1)")
                .bind(role)
                .fetch_one(&pool)
                .await
                .unwrap();
        if exists {
            let granted: bool =
                sqlx::query_scalar("SELECT has_table_privilege($1, 'terms_consents', 'SELECT')")
                    .bind(role)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert!(!granted, "{role} cannot read terms_consents");
        }
    }
}

#[tokio::test]
async fn account_deletion_removes_the_consent_record() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;
    let (status, _) = put(&client, &base, &token, agreement()).await;
    assert_eq!(status, 200);
    assert_eq!(rows(&pool, user).await.len(), 1);

    let deleted = client
        .delete(format!("{base}/api/v1/auth/me"))
        .bearer_auth(&token)
        .json(&json!({"confirmation": "회원 탈퇴"}))
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);
    assert!(rows(&pool, user).await.is_empty());
}
