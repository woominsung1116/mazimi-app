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

/// The switch on: `tests/withdrawal_numbers.rs`, a process of its own.
#[tokio::test]
async fn deleting_a_kakao_account_keeps_no_number_by_default() {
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
    let left: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM users WHERE id = $1),
                (SELECT count(*) FROM kakao_unlink_jobs WHERE kakao_id = $2),
                (SELECT count(*) FROM account_deletions WHERE user_id = $1)",
    )
    .bind(user)
    .bind(&kakao_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(left, (0, 0, 0), "(account, unlink job, deletion note)");
    for table in ["kakao_unlink_jobs", "account_deletions"] {
        let forced: bool = sqlx::query_scalar(
            "SELECT relrowsecurity AND relforcerowsecurity FROM pg_class WHERE oid = $1::regclass",
        )
        .bind(table)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(forced, "{table}");
    }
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

#[tokio::test]
async fn a_state_history_row_needs_a_change_and_stops_at_a_bound() {
    let base = start_test_server().await;
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;
    let program = program(&pool).await;
    let path = format!("programs/{program}/state");
    let rows = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM user_program_state_history WHERE user_id = $1 AND program_id = $2",
        )
        .bind(user)
        .bind(program)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let same = json!({"state": "interested", "memo": "메모"});
    for _ in 0..3 {
        assert_eq!(post(&base, &token, &path, same.clone()).await.0, 200);
    }
    assert_eq!(rows().await, 1, "the same state and memo again");
    for (body, expected) in [
        (json!({"state": "interested", "memo": "다른 메모"}), 2),
        (json!({"state": "interested"}), 3),
        (json!({"state": "interested"}), 3),
        (json!({"state": "applied"}), 4),
        (json!({"state": "interested"}), 5),
    ] {
        assert_eq!(post(&base, &token, &path, body.clone()).await.0, 200);
        assert_eq!(rows().await, expected, "{body}");
    }

    // At the bound: nothing is added, nothing is deleted, the state is saved.
    sqlx::query(
        "INSERT INTO user_program_state_history (user_id, program_id, state, memo, changed_at)
         SELECT $1, $2, 'interested', n::text, now() - interval '1 day' FROM generate_series(1, 195) n",
    )
    .bind(user)
    .bind(program)
    .execute(&pool)
    .await
    .unwrap();
    let (status, body) = post(&base, &token, &path, json!({"state": "applied"})).await;
    assert_eq!((status, &body["state"]), (200, &json!("applied")));
    assert_eq!(rows().await, 200);
    remove(&pool, &[user], &[program]).await;
}

#[tokio::test]
async fn a_state_for_an_unknown_program_is_not_found() {
    let base = start_test_server().await;
    let (user, token, _) = create_test_user(&base).await;
    let path = format!("programs/{}/state", Uuid::new_v4());
    let (status, body) = post(&base, &token, &path, json!({"state": "interested"})).await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"], "혜택을 찾을 수 없어요.");
    remove(&pool().await, &[user], &[]).await;
}

#[tokio::test]
async fn onboarding_needs_the_agreement_and_an_onboarded_member_does_not() {
    let base = start_test_server().await;
    let pool = pool().await;
    let conditions = json!({"birth_year": 2000, "region_code": "busan"});
    // Joined before agreements were recorded, already onboarded.
    let (member, member_token, _) = create_test_user(&base).await;
    let (status, body) = post(&base, &member_token, "profile", conditions.clone()).await;
    assert_eq!(status, 200, "{body}");

    let (new, token, _) = create_test_user(&base).await;
    sqlx::query("UPDATE user_profiles SET birth_year = NULL WHERE user_id = $1")
        .bind(new)
        .execute(&pool)
        .await
        .unwrap();
    let (status, body) = post(&base, &token, "profile", conditions.clone()).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["code"], "terms_consent_required");
    // The app's order: the agreement, then onboarding.
    let agreed = Client::new()
        .put(format!("{base}/api/v1/my/terms-consent"))
        .bearer_auth(&token)
        .json(&json!({
            "terms_version": "2026-12-08",
            "privacy_version": "2026-12-08",
            "over_14": true,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(agreed.status(), 200);
    let (status, body) = post(&base, &token, "profile", conditions).await;
    assert_eq!(status, 200, "{body}");
    remove(&pool, &[member, new], &[]).await;
}

#[tokio::test]
async fn answers_nobody_asks_for_are_not_stored() {
    let base = start_test_server().await;
    let (user, token, _) = create_test_user(&base).await;
    let sent = json!({"has_disability": true, "is_multicultural_family": true,
        "is_low_income_household": false, "veteran_family": true, "gender": "female",
        "telecom_carrier": "skt", "card_issuers": ["kb"], "pay_apps": ["payco"]});
    let mut body = json!({"birth_year": 2000, "region_code": "busan", "children_count": 1});
    body.as_object_mut()
        .unwrap()
        .extend(sent.as_object().unwrap().clone());
    let (status, body) = post(&base, &token, "profile", body).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["profile"]["children_count"], 1);
    for key in sent.as_object().unwrap().keys() {
        assert_eq!(body["profile"][key], Value::Null, "{key}");
    }
    remove(&pool().await, &[user], &[]).await;
}

#[tokio::test]
async fn an_admin_who_made_a_feed_can_delete_their_account() {
    let base = start_test_server().await;
    let pool = pool().await;
    let (admin, token) = create_test_admin(&base).await;
    let host = format!("{}.example.com", Uuid::new_v4().simple());
    let brand: Uuid =
        sqlx::query_scalar("INSERT INTO brands (name, normalized_name, source_type, source_id) VALUES ($1, $1, 'test', $1) RETURNING id")
            .bind(&host)
            .fetch_one(&pool)
            .await
            .unwrap();
    let domain: Uuid = sqlx::query_scalar(
        "INSERT INTO benefit_source_domains (organization_name, domain, source_role)
         VALUES ($1, $1, 'brand_official') RETURNING id",
    )
    .bind(&host)
    .fetch_one(&pool)
    .await
    .unwrap();
    let feed: Uuid = sqlx::query_scalar(
        "INSERT INTO benefit_feeds (name, domain_id, brand_id, authority_reference,
             authorized_until, token_hash, created_by)
         VALUES ('보안 점검', $1, $2, 'authority reference', now() + interval '1 day', $3, $4)
         RETURNING id",
    )
    .bind(domain)
    .bind(brand)
    .bind(format!("{0}{0}", Uuid::new_v4().simple()))
    .bind(admin)
    .fetch_one(&pool)
    .await
    .unwrap();
    let status = delete_account(&base, &token, json!({"confirmation": "회원 탈퇴"})).await;
    let creator: Option<Uuid> =
        sqlx::query_scalar("SELECT created_by FROM benefit_feeds WHERE id = $1")
            .bind(feed)
            .fetch_one(&pool)
            .await
            .unwrap();
    for (table, id) in [
        ("benefit_feeds", feed),
        ("benefit_source_domains", domain),
        ("brands", brand),
    ] {
        sqlx::query(&format!("DELETE FROM {table} WHERE id = $1"))
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }
    assert_eq!((status, creator), (200, None));
}

/// Signs in to the admin from `address`. A server per call: the route's own
/// rate limit is not what these tests look at.
async fn admin_login(address: &str, login_id: &str, password: &str) -> (u16, Value) {
    let base = start_test_server().await;
    let response = Client::new()
        .post(format!("{base}/api/v1/auth/admin/login"))
        .header("x-forwarded-for", address)
        .json(&json!({"login_id": login_id, "password": password}))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn set_password(pool: &sqlx::PgPool, admin: Uuid, login_id: &str, password: &str) {
    let base = start_test_server().await;
    let (status, grant) = admin_login_cases::proof(&base, pool, admin, "site").await;
    assert_eq!(status, 200, "{grant}");
    let body = json!({"login_id": login_id, "password": password, "proof": grant["setup"]});
    let (status, body) = admin_login_cases::call(&base, "admin/setup", body).await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn wrong_passwords_shut_out_their_own_address_and_not_the_admin() {
    let _passwords = PASSWORD_TEST_LOCK.lock().await;
    let pool = pool().await;
    let base = start_test_server().await;
    let (admin, _) = create_test_admin(&base).await;
    let (id, password) = (
        format!("m.{}", Uuid::new_v4().simple()),
        Uuid::new_v4().to_string(),
    );
    set_password(&pool, admin, &id, &password).await;
    // One IPv6 customer, a new address of their /64 each time.
    for n in 1..=5 {
        let address = format!("2001:db8:0:1::{n}");
        assert_eq!(admin_login(&address, &id, "wrong").await.0, 401);
    }
    let shut_out = admin_login("2001:db8:0:1::99", &id, &password).await;
    assert_eq!(shut_out.0, 401, "the guessing address");
    let (status, body) = admin_login("192.0.2.7", &id, &password).await;
    assert_eq!(status, 200, "the admin elsewhere: {body}");
    remove(&pool, &[admin], &[]).await;
}

#[tokio::test]
async fn wrong_passwords_from_many_addresses_tell_the_operators() {
    let _passwords = PASSWORD_TEST_LOCK.lock().await;
    let pool = pool().await;
    let base = start_test_server().await;
    let (admin, _) = create_test_admin(&base).await;
    let id = format!("m.{}", Uuid::new_v4().simple());
    set_password(&pool, admin, &id, &Uuid::new_v4().to_string()).await;
    let events = || async {
        sqlx::query_as::<_, (String, Value, i32)>(
            "SELECT message, details, occurrence_count FROM operational_events
              WHERE fingerprint = $1 AND status = 'open'",
        )
        .bind(format!("admin_login:{admin}"))
        .fetch_all(&pool)
        .await
        .unwrap()
    };
    for n in 0..21 {
        assert!(events().await.is_empty() == (n < 20), "after {n}");
        // Five from each address, which is then shut out.
        let address = format!("198.51.100.{}", n / 5 + 1);
        assert_eq!(admin_login(&address, &id, "wrong").await.0, 401);
    }
    let found = events().await;
    assert_eq!((found.len(), found[0].2), (1, 1), "{found:?}");
    let text = format!("{found:?}");
    assert!(!text.contains("198.51") && !text.contains(&id), "{text}");
    sqlx::query("DELETE FROM operational_events WHERE fingerprint = $1")
        .bind(format!("admin_login:{admin}"))
        .execute(&pool)
        .await
        .unwrap();
    remove(&pool, &[admin], &[]).await;
}

#[tokio::test]
async fn a_password_reset_ends_the_admins_sessions() {
    let _passwords = PASSWORD_TEST_LOCK.lock().await;
    let pool = pool().await;
    let base = start_test_server().await;
    let (admin, _) = create_test_admin(&base).await;
    let id = format!("m.{}", Uuid::new_v4().simple());
    let (old, new) = (Uuid::new_v4().to_string(), Uuid::new_v4().to_string());
    set_password(&pool, admin, &id, &old).await;
    let (status, session) = admin_login("192.0.2.8", &id, &old).await;
    assert_eq!(status, 200);
    let old_token = session["refresh_token"].as_str().unwrap().to_owned();

    set_password(&pool, admin, &id, &new).await;
    let (status, session) = admin_login("192.0.2.8", &id, &new).await;
    assert_eq!(status, 200);
    let client = Client::new();
    assert_eq!(refresh_status(&base, &client, &old_token).await.0, 401);
    // The refused old token does not take the new session with it.
    let new_token = session["refresh_token"].as_str().unwrap();
    assert_eq!(refresh_status(&base, &client, new_token).await.0, 200);
    remove(&pool, &[admin], &[]).await;
}

#[tokio::test]
async fn a_rate_limit_counts_one_ipv6_customer_once() {
    let _passwords = PASSWORD_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let client = Client::new();
    let mut refused = false;
    for n in 1..=20 {
        let status = client
            .post(format!("{base}/api/v1/auth/admin/login"))
            .header("x-forwarded-for", format!("2001:db8:0:2::{n}"))
            .json(&json!({"login_id": "missing-id", "password": "wrong"}))
            .send()
            .await
            .unwrap()
            .status();
        refused |= status == 429;
    }
    assert!(refused, "20 addresses of one /64 passed a burst of 5");
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_campus_decision_is_logged_with_the_member_it_affects() {
    let log = Log::default();
    let writer = log.clone();
    // The server runs on this test's thread, so its events arrive here.
    let _log = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_writer(move || writer.clone())
            .finish(),
    );
    tracing::callsite::rebuild_interest_cache();
    let base = start_test_server().await;
    let (user, token, _) = create_test_user(&base).await;
    let (admin, admin_token) = create_test_admin(&base).await;
    let request = json!({"school_name": "부산대학교", "school_type": "university"});
    let (status, body) = post(&base, &token, "my/campus-verification", request).await;
    assert_eq!(status, 201, "{body}");
    let pool = pool().await;
    let id: Uuid = sqlx::query_scalar("SELECT id FROM campus_verifications WHERE user_id = $1")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    let path = format!("admin/campus-verifications/{id}/decision");
    let (status, _) = post(&base, &admin_token, &path, json!({"decision": "verified"})).await;
    assert_eq!(status, 200);
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    let line = text
        .lines()
        .find(|line| line.contains(&id.to_string()))
        .unwrap_or_else(|| panic!("no log line of the decision: {text}"));
    assert!(line.contains(&user.to_string()), "{line}");
    remove(&pool, &[user, admin], &[]).await;
}
