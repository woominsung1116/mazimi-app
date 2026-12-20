use super::*;

#[tokio::test]
async fn survey_versions_are_private_and_available_only_in_their_window() {
    let _lock = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let (admin_id, admin) = create_test_admin(&base).await;
    let (member_id, member, _) = create_test_user(&base).await;
    let (other_id, other, _) = create_test_user(&base).await;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let client = Client::new();
    let management = format!("{base}/api/v1/admin/surveys");
    let home = format!("{base}/api/v1/surveys/home");
    let edit = |action: &Value| client.post(&management).bearer_auth(&admin).json(action);
    let today = (Utc::now() + Duration::hours(9)).date_naive();
    let mut draft = json!({
        "action":"draft","starts":today,"ends":today,
        "payload":{"name":"사용자에게 제공하지 않는 명칭","title":"어떤 혜택이 필요하세요?","caption":"고르기","art":"books",
            "questions":[{"text":"어떤 분야인가요?","options":["어학","교통","진로","취업"],"next":[1,null,null,null]},
                         {"text":"어떤 지원인가요?","options":["강의","응시료","교재","기타"]}]}
    });
    assert_eq!(
        client
            .post(&management)
            .bearer_auth(&member)
            .json(&draft)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(client.get(&home).send().await.unwrap().status(), 401);
    let mut bad = draft.clone();
    bad["payload"]["questions"][0]["next"][0] = json!(0);
    assert_eq!(edit(&bad).send().await.unwrap().status(), 400);
    bad = draft.clone();
    bad["payload"]["questions"][1]["options"][0] = json!("기타");
    assert_eq!(edit(&bad).send().await.unwrap().status(), 400);
    bad = draft.clone();
    bad["payload"]["art"] = json!("https://outside.invalid/image");
    assert_eq!(edit(&bad).send().await.unwrap().status(), 400);
    let v = edit(&draft)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let id: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    let get = |token: &str| client.get(&home).bearer_auth(token);
    let event = format!("{base}/api/v1/surveys/{id}/respond");
    let post = |body: Value| client.post(&event).bearer_auth(&member).json(&body);
    let shown = get(&member)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(shown["survey"].is_null());
    assert_eq!(
        post(json!({"action":"show"}))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    draft["action"] = json!("publish");
    let overlap = draft.clone();
    draft["id"] = json!(id);
    draft["revision"] = json!(1);
    assert_eq!(edit(&draft).send().await.unwrap().status(), 200);
    assert_eq!(
        edit(&json!({"action":"discard","id":id,"revision":2}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(edit(&overlap).send().await.unwrap().status(), 400);
    let shown = get(&member)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(shown["survey"]["id"], json!(id));
    assert!(shown["survey"].get("name").is_none() && shown["survey"].get("interest").is_none());
    draft["action"] = json!("draft");
    draft["revision"] = json!(2);
    assert_eq!(edit(&draft).send().await.unwrap().status(), 400);
    for action in ["show", "show", "start", "dismiss", "start"] {
        assert_eq!(
            post(json!({"action":action}))
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
    }
    for choices in [
        json!([]),
        json!([0]),
        json!([1, 2]),
        json!([4]),
        json!([0, 8]),
    ] {
        assert_eq!(
            post(json!({"action":"complete","choices":choices}))
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
    }
    let request = || post(json!({"action":"complete","choices":[0,1]})).send();
    let (a, b) = tokio::join!(request(), request());
    assert_eq!(a.unwrap().status(), 200);
    assert_eq!(b.unwrap().status(), 200);
    assert_eq!(
        post(json!({"action":"complete","choices":[2]}))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    assert!(get(&member)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["survey"]
        .is_null());
    assert_eq!(
        get(&other)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["survey"]["id"],
        json!(id)
    );
    let report = format!("{management}/{id}/report");
    assert_eq!(
        client
            .get(&report)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let body = client
        .get(&report)
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(
        body,
        json!({
            "seen": "<5", "started": "<5", "completed": "<5", "dismissed": 0,
            "questions": [
                {"answered": "<5", "options":["<5", 0, 0, 0]},
                {"answered": "<5", "options":[0, "<5", 0, 0]}
            ]
        })
    );
    assert!(!body.to_string().contains(&member_id.to_string()));
    assert_eq!(
        edit(&json!({"action":"end","id":id,"revision":2}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert!(get(&other)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["survey"]
        .is_null());
    let mut copy = overlap;
    copy["copy_from"] = json!(id);
    copy["starts"] = json!(today + Duration::days(2));
    copy["ends"] = json!(today + Duration::days(3));
    let version = edit(&copy)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_ne!(version["id"], json!(id));
    assert!(get(&other)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["survey"]
        .is_null());
    let ids = vec![id, version["id"].as_str().unwrap().parse().unwrap()];
    let versions: Vec<i32> =
        sqlx::query_scalar("SELECT version FROM benefit_surveys WHERE id=ANY($1) ORDER BY version")
            .bind(&ids)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(versions, vec![1, 2]);
    // Discard only the selected, unchanged draft. Neither the survey text
    // nor its management entry is returned, but the edit history survives.
    copy["action"] = json!("draft");
    let saved = edit(&copy)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let removed: Uuid = saved["id"].as_str().unwrap().parse().unwrap();
    let discard = json!({"action":"discard","id":removed,"revision":1});
    assert_eq!(
        client
            .post(&management)
            .bearer_auth(&member)
            .json(&discard)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        edit(&json!({"action":"discard","id":removed,"revision":2}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(edit(&discard).send().await.unwrap().status(), 200);
    assert_eq!(edit(&discard).send().await.unwrap().status(), 400);
    let listed = client
        .get(&management)
        .bearer_auth(&admin)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["id"] != json!(removed)));
    assert_eq!(
        client
            .get(format!("{management}/{removed}/report"))
            .bearer_auth(&admin)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let gone = sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT FROM benefit_surveys s JOIN benefit_survey_audit a
         ON s.id=a.survey_id AND s.revision=a.revision WHERE s.id=$1 AND a.action='discard' AND s.payload='{}'::jsonb)")
        .bind(removed).fetch_one(&pool).await.unwrap();
    assert!(gone);
    let mut ids = ids;
    ids.push(removed);
    sqlx::query("DELETE FROM users WHERE id=ANY($1)")
        .bind(&[member_id, other_id, admin_id][..])
        .execute(&pool)
        .await
        .unwrap();
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM benefit_survey_participation WHERE survey_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 0);
    sqlx::query("DELETE FROM benefit_survey_audit WHERE survey_id=ANY($1)")
        .bind(&ids)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM benefit_surveys WHERE id=ANY($1)")
        .bind(&ids)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn brand_favorite_is_idempotent_per_member_and_independent_from_saved_benefits() {
    let _lock = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let (id, token, _) = create_test_user(&base).await;
    let (other_id, other, _) = create_test_user(&base).await;
    let client = Client::new();
    let brand = Uuid::new_v4();
    let pid = Uuid::new_v4();
    let url = format!("{base}/api/v1/brands/{brand}/favorite");
    let write = |on: bool| {
        client
            .put(&url)
            .bearer_auth(&token)
            .json(&json!({"favorite":on}))
    };
    assert_eq!(write(true).send().await.unwrap().status(), 404);
    sqlx::query("INSERT INTO brands(id,name,normalized_name,source_type,source_id) VALUES($1,'별표 테스트',$2,'test',$2)")
      .bind(brand).bind(brand.to_string()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,provider_name,program_status,provider_kind,regions,is_active,source_health)
      VALUES($1,'corporate_benefit','corporate_official',$2,'별표 테스트 혜택','별표 테스트','always_open','corporate',ARRAY[]::text[],true,'current')")
      .bind(pid).bind(pid.to_string()).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO program_brands(program_id,brand_id,relationship_type,is_primary) VALUES($1,$2,'sponsor',true)")
      .bind(pid).bind(brand).execute(&pool).await.unwrap();
    for _ in 0..2 {
        assert_eq!(write(true).send().await.unwrap().status(), 200);
    }
    for (who, value) in [(&token, true), (&other, false)] {
        assert_eq!(
            client
                .get(&url)
                .bearer_auth(who)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()["favorite"],
            value
        );
    }
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM user_bookmarks WHERE user_id=$1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
    let changes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM behavior_events WHERE brand_id=$1 AND event_type='brand_favorite'",
    )
    .bind(brand)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(changes, 1);
    sqlx::query("UPDATE brands SET is_active=false WHERE id=$1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(write(false).send().await.unwrap().status(), 200);
    assert_eq!(write(true).send().await.unwrap().status(), 404);
    sqlx::query("DELETE FROM users WHERE id=ANY($1)")
        .bind(&[id, other_id][..])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(pid)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id=$1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}
