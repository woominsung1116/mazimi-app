//! 재학 인증 요청 (`/api/v1/my/campus-verification`) and the admin decision
//! (`/api/v1/admin/campus-verifications`).
use super::*;

async fn status(client: &Client, base: &str, token: &str) -> Value {
    let response = client
        .get(format!("{base}/api/v1/my/campus-verification"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

async fn request(client: &Client, base: &str, token: &str, body: Value) -> (u16, Value) {
    let response = client
        .post(format!("{base}/api/v1/my/campus-verification"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn pending_id(client: &Client, base: &str, admin: &str, user: Uuid) -> Option<String> {
    let body: Value = client
        .get(format!("{base}/api/v1/admin/campus-verifications"))
        .bearer_auth(admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["user_id"] == user.to_string())
        .map(|item| item["id"].as_str().unwrap().to_owned())
}

async fn decide(client: &Client, base: &str, token: &str, id: &str, decision: &str) -> u16 {
    client
        .post(format!(
            "{base}/api/v1/admin/campus-verifications/{id}/decision"
        ))
        .bearer_auth(token)
        .json(&json!({ "decision": decision }))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

/// One pending request per user, replaced by a new one; only an admin
/// decides it once; a verified request writes the school to the profile.
#[tokio::test]
async fn requests_are_validated_replaced_and_decided_by_an_admin() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&base).await;
    let (_, admin) = create_test_admin(&base).await;

    assert_eq!(
        status(&client, &base, &token).await,
        json!({"verified": null, "pending": null, "rejected": null})
    );
    let anonymous = client
        .get(format!("{base}/api/v1/my/campus-verification"))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);

    for (bad, field) in [
        (
            json!({"school_name": "부산대학교", "school_type": "college"}),
            "school_type",
        ),
        (
            json!({"school_name": "부산대학교", "school_type": "대학교"}),
            "school_type",
        ),
        (
            json!({"school_name": "   ", "school_type": "university"}),
            "school_name",
        ),
        (
            json!({"school_name": "가".repeat(201), "school_type": "university"}),
            "school_name",
        ),
    ] {
        let (code, reply) = request(&client, &base, &token, bad.clone()).await;
        assert_eq!(code, 400, "{bad}: {reply}");
        assert_eq!(reply["field"], field, "{reply}");
    }

    let (code, body) = request(
        &client,
        &base,
        &token,
        json!({"school_name": " 부산대학교 ", "school_type": "university"}),
    )
    .await;
    assert_eq!(code, 201, "{body}");
    assert_eq!(body["verified"], Value::Null);
    assert_eq!(body["pending"]["school_name"], "부산대학교");
    assert_eq!(body["pending"]["school_type"], "university");
    assert!(body["pending"]["requested_at"].is_string());
    let replaced = pending_id(&client, &base, &admin, user).await.unwrap();

    // A new request replaces the pending one.
    let (code, body) = request(
        &client,
        &base,
        &token,
        json!({"school_name": "경성대학교", "school_type": "graduate"}),
    )
    .await;
    assert_eq!(code, 201, "{body}");
    assert_eq!(body["pending"]["school_name"], "경성대학교");
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM campus_verifications WHERE user_id=$1 AND status='pending'",
    )
    .bind(user)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pending, 1);
    let id = pending_id(&client, &base, &admin, user).await.unwrap();
    assert_ne!(id, replaced);
    assert_eq!(
        decide(&client, &base, &admin, &replaced, "verified").await,
        404
    );

    // Admin only.
    let listed = client
        .get(format!("{base}/api/v1/admin/campus-verifications"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(listed.status(), 403);
    assert_eq!(decide(&client, &base, &token, &id, "verified").await, 403);
    assert_eq!(decide(&client, &base, &admin, &id, "approved").await, 400);
    assert_eq!(
        decide(
            &client,
            &base,
            &admin,
            &Uuid::new_v4().to_string(),
            "verified"
        )
        .await,
        404
    );

    assert_eq!(decide(&client, &base, &admin, &id, "verified").await, 200);
    assert_eq!(decide(&client, &base, &admin, &id, "rejected").await, 409);
    assert!(pending_id(&client, &base, &admin, user).await.is_none());
    let body = status(&client, &base, &token).await;
    assert_eq!(body["pending"], Value::Null);
    assert_eq!(body["verified"]["school_name"], "경성대학교");
    assert_eq!(body["verified"]["school_type"], "graduate");
    assert!(body["verified"]["verified_at"].is_string());
    let profile: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT school_name, school_type FROM user_profiles WHERE user_id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        profile,
        (Some("경성대학교".into()), Some("graduate".into()))
    );

    // A rejected request leaves the verified school and the profile alone.
    let (code, _) = request(
        &client,
        &base,
        &token,
        json!({"school_name": "동아대학교", "school_type": "university"}),
    )
    .await;
    assert_eq!(code, 201);
    let id = pending_id(&client, &base, &admin, user).await.unwrap();
    assert_eq!(decide(&client, &base, &admin, &id, "rejected").await, 200);
    let body = status(&client, &base, &token).await;
    assert_eq!(body["pending"], Value::Null);
    assert_eq!(body["verified"]["school_name"], "경성대학교");
    // The rejection is shown until the next request.
    assert_eq!(body["rejected"]["school_name"], "동아대학교");
    assert_eq!(body["rejected"]["school_type"], "university");
    assert!(body["rejected"]["rejected_at"].is_string());
    let school: Option<String> =
        sqlx::query_scalar("SELECT school_name FROM user_profiles WHERE user_id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(school.as_deref(), Some("경성대학교"));
    let (code, body) = request(
        &client,
        &base,
        &token,
        json!({"school_name": "동아대학교", "school_type": "university"}),
    )
    .await;
    assert_eq!(code, 201);
    assert_eq!(body["rejected"], Value::Null);
    assert_eq!(body["pending"]["school_name"], "동아대학교");
}

/// The requests are private (RLS forced) and leave with the account.
#[tokio::test]
async fn requests_are_private_and_deleted_with_the_account() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let rls: (bool, bool) = sqlx::query_as(
        "SELECT relrowsecurity, relforcerowsecurity FROM pg_class WHERE oid = 'campus_verifications'::regclass",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rls, (true, true));
    let (user, token, _) = create_test_user(&base).await;
    let (code, _) = request(
        &client,
        &base,
        &token,
        json!({"school_name": "부산대학교", "school_type": "university"}),
    )
    .await;
    assert_eq!(code, 201);
    let response = client
        .delete(format!("{base}/api/v1/auth/me"))
        .bearer_auth(&token)
        .json(&json!({"confirmation": "회원 탈퇴"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM campus_verifications WHERE user_id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(left, 0);
}
