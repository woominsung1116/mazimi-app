//! 신청 진행 단계 (`GET /api/v1/programs/{id}/progress`) and 신청 방법
//! (`application_procedure` in the public detail).
use super::*;

async fn stages(client: &Client, base: &str, id: Uuid, token: &str) -> Vec<String> {
    let body: Value = client
        .get(format!("{base}/api/v1/programs/{id}/progress"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    body["stages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["state"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn progress_is_private_per_user_and_follows_checklist_report_and_connector() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let client = Client::new();
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let (owner, token, _) = create_test_user(&base).await;
    let (_, other_token, _) = create_test_user(&base).await;
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,title,program_status,is_active,official_url,application_method,screening_method,submission_documents) VALUES($1,'policy','youth_center','Progress fixture','active',true,'https://provider.example.org/notice/7',$2,$3,$4)")
        .bind(id)
        .bind("① 신청대상자 안내 문자\n② 주거안정지원금 신청\n③ 적합여부 및 서류 검토")
        .bind("- 지원금 지급대상자로 결정 시, 결정 통보 및 지급 안내 문자 발송")
        .bind("1. 신청서\n2. 통장 사본")
        .execute(&pool)
        .await
        .unwrap();

    // Public detail: the guest stepper and the notice's own procedure.
    let detail: Value = client
        .get(format!("{base}/api/v1/programs/{id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let guest: Vec<_> = detail["application_progress"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["label"].as_str().unwrap(), s["state"].as_str().unwrap()))
        .collect();
    assert_eq!(
        guest,
        [
            ("발견", "current"),
            ("자격 확인", "upcoming"),
            ("서류 준비", "upcoming"),
            ("신청", "upcoming")
        ]
    );
    let steps: Vec<_> = detail["application_procedure"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        steps,
        [
            "신청대상자 안내 문자",
            "주거안정지원금 신청",
            "적합여부 및 서류 검토",
            "지원금 지급대상자로 결정 시, 결정 통보 및 지급 안내 문자 발송"
        ]
    );
    assert_eq!(detail["application_procedure"]["ordered"], true);

    // Private: a token is required and the answer is never shared-cached.
    let anonymous = client
        .get(format!("{base}/api/v1/programs/{id}/progress"))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    let response = client
        .get(format!("{base}/api/v1/programs/{id}/progress"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    assert_eq!(
        stages(&client, &base, id, &token).await,
        ["done", "current", "upcoming", "upcoming"]
    );
    let missing = client
        .get(format!(
            "{base}/api/v1/programs/{}/progress",
            Uuid::new_v4()
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404, "no programme, no stages");

    // The existing checklist write: eligibility and one of two documents.
    let prep = format!("{base}/api/v1/programs/{id}/preparation");
    let plan: Value = client
        .get(&prep)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let saved = client.put(&prep).bearer_auth(&token)
        .json(&json!({"revision": plan["revision"], "completed_tasks": ["eligibility", "document:신청서"]}))
        .send().await.unwrap();
    assert!(
        saved.status().is_success(),
        "{}",
        saved.text().await.unwrap()
    );
    assert_eq!(
        stages(&client, &base, id, &token).await,
        ["done", "done", "current", "upcoming"]
    );
    // Another user's progress is their own.
    assert_eq!(
        stages(&client, &base, id, &other_token).await,
        ["done", "current", "upcoming", "upcoming"]
    );

    // A future connector submission (fixture rows) drives 신청 without a user report.
    let connector: Uuid = sqlx::query_scalar("INSERT INTO application_connectors(program_id,provider_name,authority_reference,authorized_until,privacy_notice,schema,schema_hash,token_hash) VALUES($1,'fixture institution','fixture-authority',now()+interval '1 day','fixture notice','{}'::jsonb,'s','t') RETURNING id")
        .bind(id).fetch_one(&pool).await.unwrap();
    let submission = Uuid::new_v4();
    sqlx::query("INSERT INTO application_submissions(id,user_id,program_id,connector_id,request_hash,schema_hash,plan_revision,state,consent_snapshot,program_snapshot) VALUES($1,$2,$3,$4,'r','s','p','queued','{}'::jsonb,'{}'::jsonb)")
        .bind(submission).bind(owner).bind(id).bind(connector).execute(&pool).await.unwrap();
    assert_eq!(
        stages(&client, &base, id, &token).await,
        ["done", "done", "done", "current"]
    );
    sqlx::query("UPDATE application_submissions SET state='accepted',receipt_reference='FIX-1',received_at=now(),updated_at=now() WHERE id=$1")
        .bind(submission).execute(&pool).await.unwrap();
    assert_eq!(
        stages(&client, &base, id, &token).await,
        ["done", "done", "done", "done"]
    );
    assert_eq!(
        stages(&client, &base, id, &other_token).await,
        ["done", "current", "upcoming", "upcoming"]
    );

    sqlx::query("DELETE FROM application_submissions WHERE program_id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM application_connectors WHERE program_id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM application_preparations WHERE program_id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
}

/// A user's own report ("신청했어요") completes 신청, through the existing journey routes.
#[tokio::test]
async fn reported_application_completes_the_apply_stage() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let client = Client::new();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let (_, token, _) = create_test_user(&base).await;
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,title,program_status,is_active,official_url,application_method) VALUES($1,'policy','manual','Report fixture','active',true,'https://provider.example.org/notice/8','방문신청')")
        .bind(id).execute(&pool).await.unwrap();
    let plan: Value = client
        .get(format!("{base}/api/v1/programs/{id}/preparation"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let journey: Value = client
        .post(format!("{base}/api/v1/programs/{id}/handoff"))
        .bearer_auth(&token)
        .json(&json!({"revision": plan["revision"], "channel": "visit"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        stages(&client, &base, id, &token).await,
        ["done", "done", "done", "current"]
    );
    let journey_id = journey["journey"]["id"]
        .as_str()
        .or(journey["id"].as_str())
        .unwrap()
        .to_owned();
    let reported = client
        .put(format!("{base}/api/v1/my/application-journeys/{id}"))
        .bearer_auth(&token)
        .json(&json!({"journey_id": journey_id, "outcome": "reported_applied", "confirmed": true}))
        .send()
        .await
        .unwrap();
    assert!(
        reported.status().is_success(),
        "{}",
        reported.text().await.unwrap()
    );
    assert_eq!(
        stages(&client, &base, id, &token).await,
        ["done", "done", "done", "done"]
    );
}

/// A checklist ticked while the title "공통" stood as a paper of its own,
/// with its papers in the text below it.
#[tokio::test]
async fn a_checklist_saved_on_an_older_list_keeps_its_ticks() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let client = Client::new();
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&base).await;
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,title,program_status,is_active,official_url,application_method,submission_documents) VALUES($1,'policy','youth_center','Older checklist fixture','active',true,'https://provider.example.org/notice/8','방문 또는 우편 신청',$2)")
        .bind(id)
        .bind("○ 공통\n - 신청서 1부\n - 통장사본\n○ 해당자\n - 가족관계증명서")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO application_preparations(user_id,program_id,plan_revision,completed_tasks,selected_channel) VALUES($1,$2,'before',ARRAY['document:공통','document:옛 서류','eligibility'],'visit')")
        .bind(user)
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let url = format!("{base}/api/v1/programs/{id}/preparation");
    let get = || async {
        let response = client.get(&url).bearer_auth(&token).send().await.unwrap();
        response.json::<Value>().await.unwrap()
    };
    let put = |revision: Value, ticks: Value| {
        let request = client
            .put(&url)
            .bearer_auth(&token)
            .json(&json!({"revision": revision, "completed_tasks": ticks}));
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()
        }
    };
    let stored = || async {
        sqlx::query_scalar::<_, Vec<String>>(
            "SELECT completed_tasks FROM application_preparations WHERE user_id=$1 AND program_id=$2",
        )
        .bind(user)
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap()
    };

    let plan = get().await;
    let ticks = json!(["document:신청서 1부", "document:통장사본", "eligibility"]);
    assert_eq!(plan["completed_tasks"], ticks);
    assert_eq!(plan["selected_channel"], "visit");
    assert_eq!(plan["progress_reset"], true, "the user is asked to look");
    // Reading changes nothing.
    assert_eq!(
        stored().await,
        ["document:공통", "document:옛 서류", "eligibility"]
    );

    // The user takes one paper back: it stays back, and the tick without a
    // task is kept without being shown.
    let kept = json!(["document:신청서 1부", "eligibility"]);
    let saved = put(plan["revision"].clone(), kept.clone()).await;
    assert_eq!(saved["completed_tasks"], kept);
    let again = get().await;
    assert_eq!(again["completed_tasks"], kept);
    assert_eq!(again["progress_reset"], false);
    assert_eq!(again["selected_channel"], "visit");
    assert_eq!(
        stored().await,
        ["document:신청서 1부", "eligibility", "document:옛 서류"]
    );

    // A list that has the task again shows the tick again.
    sqlx::query("UPDATE programs SET submission_documents=$2 WHERE id=$1")
        .bind(id)
        .bind("1. 신청서 1부\n2. 옛 서류")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        get().await["completed_tasks"],
        json!(["document:신청서 1부", "document:옛 서류", "eligibility"])
    );

    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
}

/// A paper two titles ask for is one task that names both, and reading the
/// notice text beside the method field resets no saved progress.
#[tokio::test]
async fn a_repeated_paper_is_one_task_and_the_notice_text_resets_nothing() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = PgPoolOptions::new()
        .max_connections(3)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&base).await;
    let id = Uuid::new_v4();
    let method = |text: &str| json!({"detail": {"신청방법": text}});
    sqlx::query("INSERT INTO programs(id,program_type,source_type,title,program_status,is_active,official_url,application_method,submission_documents,raw_payload) VALUES($1,'policy','gov_benefits','Repeated paper fixture','active',true,'https://provider.example.org/notice/9','기타',$2,$3)")
        .bind(id)
        .bind("○ 관내 조리원 이용자\n - 이용확인서\n - 납부 영수증\n○ 관외 조리원 이용자\n - 이용확인서\n - 가족관계증명서")
        .bind(method("방문신청"))
        .execute(&pool)
        .await
        .unwrap();
    let get = || async {
        let request = Client::new().get(format!("{base}/api/v1/programs/{id}/preparation"));
        let response = request.bearer_auth(&token).send().await.unwrap();
        response.json::<Value>().await.unwrap()
    };
    let plan = get().await;
    let papers: Vec<&Value> = plan["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["kind"] == "document")
        .collect();
    let titles: Vec<&str> = papers
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["이용확인서", "납부 영수증", "가족관계증명서"]);
    let detail = papers[0]["detail"].as_str().unwrap();
    assert!(
        detail.contains("관내 조리원 이용자") && detail.contains("관외 조리원 이용자"),
        "{detail}"
    );

    sqlx::query("UPDATE programs SET raw_payload=$2 WHERE id=$1")
        .bind(id)
        .bind(method("방문신청 또는 우편신청"))
        .execute(&pool)
        .await
        .unwrap();
    let again = get().await;
    assert_ne!(
        again["policy"]["workflow"]["channels"],
        plan["policy"]["workflow"]["channels"]
    );
    assert_eq!(again["revision"], plan["revision"]);
    for (table, id) in [("programs", id), ("users", user)] {
        sqlx::query(&format!("DELETE FROM {table} WHERE id=$1"))
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }
}
