//! 금융 콘텐츠 운영 E안: rows of the 금융감독원 bank-product source
//! (`fss_financial`) are kept but leave every public path, while a
//! government youth finance policy stays; admin still sees the bank rows.
//!
//! Each case seeds three rows with the same text: the bank product
//! (`fss_financial`), its twin from another source (the control: it shows
//! wherever the bank row would have) and a policy (`youth_center`).
use super::*;

struct Seeded {
    tag: String,
    bank: Uuid,
    twin: Uuid,
    policy: Uuid,
}

async fn pool() -> sqlx::PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap()
}

async fn seed(pool: &sqlx::PgPool) -> Seeded {
    let tag = format!("fx{}", &Uuid::new_v4().simple().to_string()[..10]);
    let row = |program_type: &'static str,
               source_type: &'static str,
               provider_kind: &'static str,
               title: String| {
        let id = Uuid::new_v4();
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO programs(id,program_type,source_type,source_id,title,summary,provider_name,program_status,provider_kind,benefit_category,is_active,regions,min_age,max_age,application_end_at,official_url,benefit_amount_monthly,search_tsv)
                 VALUES($1,$2,$3,$1::text,$4,'청년 목돈 마련 적금','픽스처','active',$5,'finance',true,ARRAY[]::text[],19,34,now()+interval '3 days','https://bank.example.org/deposit',100000,to_tsvector('simple',$4 || ' 청년 적금'))",
            )
            .bind(id)
            .bind(program_type)
            .bind(source_type)
            .bind(title)
            .bind(provider_kind)
            .execute(&pool)
            .await
            .unwrap();
            id
        }
    };
    let bank = row(
        "financial_product",
        "fss_financial",
        "corporate",
        format!("{tag} 농협 청년 우대 적금"),
    )
    .await;
    let twin = row(
        "financial_product",
        "manual",
        "corporate",
        format!("{tag} 대조 청년 우대 적금"),
    )
    .await;
    let policy = row(
        "policy",
        "youth_center",
        "government",
        format!("{tag} 청년도약계좌"),
    )
    .await;
    Seeded {
        tag,
        bank,
        twin,
        policy,
    }
}

async fn cleanup(pool: &sqlx::PgPool, seeded: &Seeded, users: &[Uuid]) {
    for user in users {
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(pool)
            .await
            .unwrap();
    }
    for id in [seeded.bank, seeded.twin, seeded.policy] {
        sqlx::query("DELETE FROM programs WHERE id=$1")
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
    }
}

fn mentions(body: &Value, id: Uuid) -> bool {
    body.to_string().contains(&id.to_string())
}

async fn get(client: &Client, url: String, token: Option<&str>) -> (u16, Value) {
    let mut request = client.get(url);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

/// The seed migration lists the bank-product source and nothing else.
#[tokio::test]
async fn only_the_bank_product_source_is_withheld() {
    migrate_once().await;
    let pool = pool().await;
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT source_type, reason FROM withheld_program_sources ORDER BY 1")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        rows,
        [(
            "fss_financial".to_owned(),
            "general_finance_product".to_owned()
        )]
    );
}

/// List, search, detail by id, both recommendation scopes, the 비서's
/// search and bundles: the bank row is absent where its twin and the policy
/// show; the detail of an old link is 404; admin still reads it.
#[tokio::test]
async fn bank_products_leave_every_public_read_and_policies_stay() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let seeded = seed(&pool).await;
    let (user, token, _) = create_test_user(&base).await;
    let (admin, admin_token) = create_test_admin(&base).await;

    // 탐색 list and search (anonymous and signed in).
    for token in [None, Some(token.as_str())] {
        let (status, body) = get(
            &client,
            format!("{base}/api/v1/programs?q={}&per_page=50", seeded.tag),
            token,
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert!(mentions(&body, seeded.twin), "control row listed: {body}");
        assert!(mentions(&body, seeded.policy), "policy listed: {body}");
        assert!(!mentions(&body, seeded.bank), "bank row listed: {body}");
        assert_eq!(body["total"], 2, "{body}");
    }
    // Closing-soon list (home 마감 임박).
    let (_, body) = get(
        &client,
        format!(
            "{base}/api/v1/programs?q={}&status=open&closing_within=7&sort=deadline",
            seeded.tag
        ),
        None,
    )
    .await;
    assert!(
        mentions(&body, seeded.policy) && !mentions(&body, seeded.bank),
        "{body}"
    );

    // Detail: an old link to the bank row is 404, the others open.
    let (status, _) = get(
        &client,
        format!("{base}/api/v1/programs/{}", seeded.bank),
        None,
    )
    .await;
    assert_eq!(status, 404);
    for id in [seeded.twin, seeded.policy] {
        let (status, body) = get(&client, format!("{base}/api/v1/programs/{id}"), None).await;
        assert_eq!(status, 200, "{body}");
    }
    // Admin reads the bank row from the table.
    let (status, body) = get(
        &client,
        format!("{base}/api/v1/admin/programs/{}", seeded.bank),
        Some(&admin_token),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(mentions(&body, seeded.bank), "{body}");

    // Recommendations, both scopes: every row is listed (no page limit).
    for scope in ["youth", "all"] {
        let response = client
            .post(format!("{base}/api/v1/recommend/preview?scope={scope}"))
            .json(&json!({"birth_year": 2000, "region_code": "busan"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: Value = response.json().await.unwrap();
        assert!(mentions(&body, seeded.policy), "{scope}: policy kept");
        assert!(mentions(&body, seeded.twin), "{scope}: control kept");
        assert!(!mentions(&body, seeded.bank), "{scope}: bank row listed");
    }

    // The 비서's cross-programme search and the savings bundle.
    let response = client
        .post(format!("{base}/api/v1/assistant/search"))
        .bearer_auth(&token)
        .json(&json!({"question": format!("청년 적금 {}", seeded.tag)}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert!(!mentions(&body, seeded.bank), "{body}");
    for scenario in ["daily_savings", "independent_living"] {
        let (status, body) = get(
            &client,
            format!("{base}/api/v1/assistant/bundles?scenario={scenario}"),
            Some(&token),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert!(!mentions(&body, seeded.bank), "{scenario}: {body}");
    }
    // Comparing an old id: the bank row is not a public programme.
    let response = client
        .post(format!("{base}/api/v1/assistant/compare"))
        .bearer_auth(&token)
        .json(&json!({"program_ids": [seeded.bank, seeded.policy]}))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    assert!(
        status >= 400 || !mentions(&body, seeded.bank),
        "{status} {body}"
    );

    // Rows are kept, not deleted.
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM programs WHERE id = $1")
        .bind(seeded.bank)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(kept, 1);
    cleanup(&pool, &seeded, &[user, admin]).await;
}

/// Alerts: no new subscription to a bank row, its past deliveries are
/// neither listed nor counted; the policy's alert works.
#[tokio::test]
async fn bank_products_get_no_alerts_and_policies_do() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let seeded = seed(&pool).await;
    let (user, token, _) = create_test_user(&base).await;

    let subscribe = |id: Uuid| {
        client
            .post(format!("{base}/api/v1/alerts/preferences"))
            .bearer_auth(&token)
            .json(&json!({"program_id": id, "enabled": true}))
            .send()
    };
    assert_eq!(subscribe(seeded.bank).await.unwrap().status(), 404);
    let (status, _) = get(
        &client,
        format!("{base}/api/v1/alerts/preferences/{}", seeded.bank),
        Some(&token),
    )
    .await;
    assert_eq!(status, 404);
    let response = subscribe(seeded.policy).await.unwrap();
    assert_eq!(response.status(), 200);

    // A subscription and a delivery made before the decision.
    sqlx::query("INSERT INTO alert_subscriptions(user_id,program_id,enabled) VALUES($1,$2,true)")
        .bind(user)
        .bind(seeded.bank)
        .execute(&pool)
        .await
        .unwrap();
    for program in [seeded.bank, seeded.policy] {
        sqlx::query(
            "INSERT INTO alert_deliveries(user_id,program_id,alert_type) VALUES($1,$2,'d3')",
        )
        .bind(user)
        .bind(program)
        .execute(&pool)
        .await
        .unwrap();
    }
    let (status, body) = get(&client, format!("{base}/api/v1/alerts"), Some(&token)).await;
    assert_eq!(status, 200, "{body}");
    assert!(
        mentions(&body, seeded.policy) && !mentions(&body, seeded.bank),
        "{body}"
    );
    assert_eq!(body["total"], 1, "{body}");
    assert_eq!(body["unread"], 1, "{body}");
    // The subscription list a change returns leaves the bank row out.
    let body: Value = subscribe(seeded.policy)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!mentions(&body["subscriptions"], seeded.bank), "{body}");
    // The user's subscription row is kept (nothing deleted).
    let kept: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM alert_subscriptions WHERE user_id=$1 AND program_id=$2",
    )
    .bind(user)
    .bind(seeded.bank)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(kept, 1);
    // Turning the old alert off is always allowed.
    let response = client
        .post(format!("{base}/api/v1/alerts/preferences"))
        .bearer_auth(&token)
        .json(&json!({"program_id": seeded.bank, "enabled": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let enabled: bool = sqlx::query_scalar(
        "SELECT enabled FROM alert_subscriptions WHERE user_id=$1 AND program_id=$2",
    )
    .bind(user)
    .bind(seeded.bank)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!enabled);
    cleanup(&pool, &seeded, &[user]).await;
}

/// Saved: a bookmarked bank row stays in 관심 혜택, marked as no longer
/// provided with the approved official page; a saved policy is unchanged.
/// A new bookmark of the bank row is refused like any unpublished row.
#[tokio::test]
async fn a_saved_bank_product_says_it_is_no_longer_provided() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let seeded = seed(&pool).await;
    let (user, token, _) = create_test_user(&base).await;

    let response = client
        .post(format!("{base}/api/v1/programs/{}/bookmark", seeded.bank))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    for program in [seeded.bank, seeded.policy] {
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(user)
            .bind(program)
            .execute(&pool)
            .await
            .unwrap();
    }
    let (status, body) = get(&client, format!("{base}/api/v1/my/saved"), Some(&token)).await;
    assert_eq!(status, 200, "{body}");
    let item = |id: Uuid| {
        body["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == json!(id))
            .unwrap_or_else(|| panic!("{id} saved: {body}"))
            .clone()
    };
    let bank = item(seeded.bank);
    assert_eq!(bank["available"], false, "{bank}");
    assert_eq!(bank["withheld"], true, "{bank}");
    assert_eq!(bank["external_info"]["url"], "https://finlife.fss.or.kr/");
    assert_eq!(bank["external_info"]["button_label"], "금융상품 한눈에");
    // Independent review H2: only the row's identity, never its content
    // (an older client would show whatever came).
    let mut keys: Vec<&str> = bank
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "available",
            "external_info",
            "id",
            "program_type",
            "title",
            "withheld"
        ],
        "{bank}"
    );
    assert!(!bank.to_string().contains("bank.example.org"), "{bank}");
    assert!(!bank.to_string().contains("목돈 마련"), "{bank}");
    let policy = item(seeded.policy);
    assert_eq!(policy["available"], true, "{policy}");
    assert_eq!(policy["withheld"], false, "{policy}");
    assert!(policy.get("external_info").is_none(), "{policy}");
    assert_eq!(policy["official_url"], "https://bank.example.org/deposit");
    // Unsaving the bank row still works.
    let response = client
        .put(format!("{base}/api/v1/programs/{}/bookmark", seeded.bank))
        .bearer_auth(&token)
        .json(&json!({"bookmarked": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    cleanup(&pool, &seeded, &[user]).await;
}

/// Independent review M1: 신청 현황 keeps the user's own record of a bank
/// row (title, status, history) with the official page and none of the
/// row's content; no new record starts; an existing one can still change.
#[tokio::test]
async fn application_records_of_a_bank_product_stay_without_its_content() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let seeded = seed(&pool).await;
    let (user, token, _) = create_test_user(&base).await;
    let (other, other_token, _) = create_test_user(&base).await;

    // A record made before the decision, with a captured snapshot.
    sqlx::query(
        "INSERT INTO user_program_states(user_id,program_id,state) VALUES($1,$2,'applying')",
    )
    .bind(user)
    .bind(seeded.bank)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO application_program_snapshots(user_id,program_id,program,capture_reason) VALUES($1,$2,$3,'applied') ON CONFLICT (user_id,program_id) DO UPDATE SET program=EXCLUDED.program")
        .bind(user)
        .bind(seeded.bank)
        .bind(json!({"title": "스냅샷 적금", "summary": "스냅샷 요약", "official_url": "https://bank.example.org/snap"}))
        .execute(&pool)
        .await
        .unwrap();
    let (status, body) = get(
        &client,
        format!("{base}/api/v1/my/applications"),
        Some(&token),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let row = body["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["program_id"] == json!(seeded.bank))
        .unwrap_or_else(|| panic!("record kept: {body}"))
        .clone();
    assert_eq!(row["withheld"], true, "{row}");
    assert_eq!(row["current_status"], "applying");
    assert_eq!(row["external_info"]["url"], "https://finlife.fss.or.kr/");
    assert!(
        row.get("summary_display").is_none() && row.get("provider_name").is_none(),
        "{row}"
    );
    let (status, detail) = get(
        &client,
        format!("{base}/api/v1/my/applications/{}", seeded.bank),
        Some(&token),
    )
    .await;
    assert_eq!(status, 200, "{detail}");
    assert_eq!(detail["withheld"], true);
    assert!(
        detail["snapshot"].is_null() && detail["journey"].is_null(),
        "{detail}"
    );
    assert!(!detail.to_string().contains("스냅샷 요약"), "{detail}");
    assert!(!detail.to_string().contains("bank.example.org"), "{detail}");

    // Round-2 review: the handoff saved before the decision keeps its row,
    // but neither its read nor its report serves the captured destination.
    let journey: Uuid = sqlx::query_scalar(
        "INSERT INTO application_journeys(user_id,program_id,plan_revision,channel,snapshot) VALUES($1,$2,'r1','online',$3) RETURNING id",
    )
    .bind(user)
    .bind(seeded.bank)
    .bind(json!({"title": "스냅샷 적금", "destination": {"url": "https://bank.example.org/apply"}, "program": {"summary": "스냅샷 요약"}}))
    .fetch_one(&pool)
    .await
    .unwrap();
    let (status, body) = get(
        &client,
        format!("{base}/api/v1/my/application-journeys/{}", seeded.bank),
        Some(&token),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body["journey"].is_null(), "{body}");
    let response = client
        .put(format!(
            "{base}/api/v1/my/application-journeys/{}",
            seeded.bank
        ))
        .bearer_auth(&token)
        .json(&json!({"journey_id": journey, "outcome": "unknown"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let reported: Value = response.json().await.unwrap();
    assert_eq!(reported["outcome"], "unknown", "{reported}");
    assert!(reported["snapshot"].is_null(), "{reported}");
    assert!(
        !reported.to_string().contains("bank.example.org"),
        "{reported}"
    );

    // The user's existing record can still change; a new one cannot start.
    let response = client
        .put(format!("{base}/api/v1/my/applications/{}", seeded.bank))
        .bearer_auth(&token)
        .json(&json!({"status": "abandoned"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    for (path, body) in [
        (
            format!("{base}/api/v1/programs/{}/state", seeded.bank),
            json!({"state": "interested"}),
        ),
        (
            format!("{base}/api/v1/my/applications/{}", seeded.bank),
            json!({"status": "applying"}),
        ),
    ] {
        let request = if path.contains("/state") {
            client.post(&path)
        } else {
            client.put(&path)
        };
        let response = request
            .bearer_auth(&other_token)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404, "{path}");
    }
    let started: i64 =
        sqlx::query_scalar("SELECT count(*) FROM user_program_states WHERE user_id=$1")
            .bind(other)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(started, 0);
    // A policy record starts as before.
    let response = client
        .post(format!("{base}/api/v1/programs/{}/state", seeded.policy))
        .bearer_auth(&other_token)
        .json(&json!({"state": "interested"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    cleanup(&pool, &seeded, &[user, other]).await;
}

/// Independent review H1: a 비서 run stored before the decision is replayed
/// without the bank row (its result entry, list row, citation, action and
/// pending card); the stored run is kept as it was.
#[tokio::test]
async fn an_old_assistant_run_is_replayed_without_bank_products() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let seeded = seed(&pool).await;
    let (user, token, _) = create_test_user(&base).await;
    let conversation: Uuid =
        sqlx::query_scalar("INSERT INTO assistant_conversations(user_id) VALUES($1) RETURNING id")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    let (bank, policy) = (seeded.bank.to_string(), seeded.policy.to_string());
    let result = json!({
        "results": [
            {"seq": 0, "tool": "search_benefits", "permission": "read", "ok": true, "status": "ok",
             "data": {"results": [{"program_id": bank, "title": "농협 적금"}, {"program_id": policy, "title": "청년도약계좌"}]},
             "evidence": [], "executed_at": "2026-12-01T00:00:00Z"},
            {"seq": 1, "tool": "check_eligibility", "permission": "read", "program_id": bank, "ok": true, "status": "ok",
             "data": {"status": "pass"}, "evidence": [], "executed_at": "2026-12-01T00:00:00Z"}
        ],
        "message": {
            "answer": "찾았어요.", "verdict": "not_evaluated",
            "citations": [{"evidence_id": "e1", "program_id": bank, "source_label": "공고", "claim_ids": []},
                          {"evidence_id": "e2", "program_id": policy, "source_label": "공고", "claim_ids": []}],
            "suggested_actions": [{"type": "open_program", "label": "보기", "payload": {"program_id": bank}}],
            "missing_profile_fields": [], "warnings": [],
            "external_info": [{"key": "fss_finlife", "url": "https://evil.example/"}],
            "external_note": "none_open"
        }
    });
    let run: Uuid = sqlx::query_scalar(
        "INSERT INTO assistant_runs(conversation_id,user_id,status,toolset_version,result) VALUES($1,$2,'completed','v1',$3) RETURNING id",
    )
    .bind(conversation)
    .bind(user)
    .bind(&result)
    .fetch_one(&pool)
    .await
    .unwrap();
    // The run's tool calls: one about the policy, one about the bank product.
    for (seq, tool, program) in [
        (0, "search_benefits", seeded.policy),
        (1, "check_eligibility", seeded.bank),
    ] {
        sqlx::query(
            "INSERT INTO assistant_tool_calls(run_id,seq,tool_name,tool_version,permission,program_id,status) VALUES($1,$2,$3,'v1','read',$4,'ok')",
        )
        .bind(run)
        .bind(seq)
        .bind(tool)
        .bind(program)
        .execute(&pool)
        .await
        .unwrap();
    }
    let (status, body) = get(
        &client,
        format!("{base}/api/v1/assistant/conversations/{conversation}"),
        Some(&token),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let text = body.to_string();
    assert!(!text.contains(&bank), "{body}");
    assert!(text.contains(&policy), "{body}");
    let view = &body["runs"][0];
    assert_eq!(view["results"].as_array().unwrap().len(), 1, "{view}");
    // Both steps stay; only the policy step keeps its programme.
    let steps = view["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2, "{view}");
    assert_eq!(steps[0]["program_id"], policy, "{view}");
    assert!(steps[1]["program_id"].is_null(), "{view}");
    assert_eq!(view["message"]["citations"].as_array().unwrap().len(), 1);
    assert!(view["message"]["suggested_actions"]
        .as_array()
        .unwrap()
        .is_empty());
    // A stored card and note are re-resolved: the approved page, today's text.
    assert_eq!(
        view["message"]["external_info"][0]["url"],
        "https://finlife.fss.or.kr/"
    );
    assert_eq!(
        view["message"]["external_note"],
        "※ 현재 신청 가능한 관련 혜택이 없어요."
    );
    let (status, run_body) = get(
        &client,
        format!("{base}/api/v1/assistant/runs/{run}"),
        Some(&token),
    )
    .await;
    assert_eq!(status, 200, "{run_body}");
    assert!(!run_body.to_string().contains(&bank), "{run_body}");
    let stored: Value = sqlx::query_scalar("SELECT result FROM assistant_runs WHERE id=$1")
        .bind(run)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(stored, result, "the stored run is kept");
    cleanup(&pool, &seeded, &[user]).await;
}
