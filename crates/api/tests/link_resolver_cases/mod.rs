//! The worker's link selection reaches the public programme detail; the
//! reviewed application resource stays on top; checklists keep their
//! progress when the selection moves.
use super::*;

async fn program(base: &str, id: Uuid) -> Value {
    Client::new()
        .get(format!("{base}/api/v1/programs/{id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn candidate(
    pool: &sqlx::PgPool,
    program: Uuid,
    field: &str,
    url: &str,
    kind: &str,
    access: &str,
) -> Uuid {
    let rank: i16 = match kind {
        "application" => 0,
        "notice" => 1,
        "information" => 2,
        _ => 3,
    };
    sqlx::query_scalar(
        "INSERT INTO program_link_candidates(program_id,field,field_rank,url,host,origin,kind,rank,sub,access,check_status)
         VALUES($1,$2,0,$3,'test.example','agency',$4,$5,'test',$6,'ok') RETURNING id",
    )
    .bind(program)
    .bind(field)
    .bind(url)
    .bind(kind)
    .bind(rank)
    .bind(access)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn select(
    pool: &sqlx::PgPool,
    program: Uuid,
    state: &str,
    selected: Option<Uuid>,
    notice: Option<Uuid>,
) {
    sqlx::query(
        "INSERT INTO program_link_selections(program_id,input_hash,state,selected_id,notice_id) VALUES($1,'',$2,$3,$4)
         ON CONFLICT(program_id) DO UPDATE SET state=excluded.state,selected_id=excluded.selected_id,notice_id=excluded.notice_id",
    )
    .bind(program)
    .bind(state)
    .bind(selected)
    .bind(notice)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn record_guidance_binds_the_catalogue_id_and_loses_access_on_a_failed_check() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let id = Uuid::new_v4();
    let key = id.simple().to_string();
    let url = format!("https://plus.gov.kr/portal/benefitV2/benefitTotalSrvcList/benefitSrvcDtl?svcSeq=21&bnefType=all&svcId={key}");
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,is_active,application_method,raw_payload) VALUES($1,'benefit','gov_benefits',$2,'생활 지원','active',true,'방문신청',$3)")
        .bind(id).bind(&key).bind(json!({"신청기한":"상시","접수기관":"주민센터","전화문의":"담당 부서","detail":{"신청방법":"방문 신청 후 서류 확인"}}))
        .execute(&pool).await.unwrap();
    let n = candidate(&pool, id, "notice", &url, "information", "direct").await;
    select(&pool, id, "selected", Some(n), Some(n)).await;
    let (_, token, _) = create_test_user(&base).await;
    let get = || async {
        Client::new()
            .get(format!("{base}/api/v1/programs/{id}/preparation"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let a = get().await;
    let guide = &a["assistance"];
    assert_eq!(guide["mode"], "visit", "{a}");
    assert_eq!(guide["office"], "주민센터");
    assert_eq!(guide["period"], "상시");
    assert_eq!(guide["record"]["id"], key);
    assert_eq!(guide["record"]["site"], "gov24");
    assert!(guide["record"].get("url").is_none());
    assert_eq!(a["page_guidance"], false);
    assert_eq!(a["form_route"], "guided");
    assert_eq!(a["policy"]["can_submit"], false);
    for (url, status) in [
        (&url, "blocked"),
        (&format!("{url}&next=https://example.org"), "ok"),
        (&format!("{url}2"), "ok"),
    ] {
        sqlx::query("UPDATE program_link_candidates SET check_status=$1,url=$2 WHERE id=$3")
            .bind(status)
            .bind(url)
            .bind(n)
            .execute(&pool)
            .await
            .unwrap();
        assert!(get().await["assistance"]["record"].is_null());
    }
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn the_selected_link_replaces_the_official_url_with_a_server_chosen_label() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let id = Uuid::new_v4();
    // The audit's closed Google form as the stored official URL.
    sqlx::query("INSERT INTO programs(id,program_type,source_type,title,program_status,is_active,official_url,application_method) VALUES($1,'policy','manual','2026년 링크 선택 검증 fixture','active',true,'https://forms.gle/35Dr51sLkNxSBvBH8','온라인신청')")
        .bind(id).execute(&pool).await.unwrap();
    let (_, token, _) = create_test_user(&base).await;
    let prep = format!("{base}/api/v1/programs/{id}/preparation");
    let revision = |plan: Value| plan["revision"].as_str().unwrap().to_string();
    let before: Value = Client::new()
        .get(&prep)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    // Not resolved yet: today's link.
    let policy = &program(&base, id).await["application_policy"];
    assert_eq!(
        policy["destination"]["url"],
        "https://forms.gle/35Dr51sLkNxSBvBH8"
    );
    assert_eq!(policy["destination"]["kind"], "unverified_page");

    let app = "https://apply.example.go.kr/youth/aplyReqst.do?id=7";
    let notice = "https://www.example.go.kr/bbs/view.do?idx=7";
    let a = candidate(&pool, id, "aplyUrlAddr", app, "application", "direct").await;
    let b = candidate(&pool, id, "refUrlAddr1", notice, "notice", "direct").await;
    select(&pool, id, "selected", Some(a), Some(b)).await;
    // The page is called the notice only when its content names the programme.
    for (page, label) in [
        (json!(null), "기관 사이트에서 찾기"),
        (json!({"title":"예시군청"}), "기관 사이트에서 찾기"),
        (json!({"title":"예시군청","names":true}), "공고 안내 보기"),
        (
            json!({"title":"링크 선택 검증 공고","names":false}),
            "기관 사이트에서 찾기",
        ),
        (json!({"title":"링크 선택 검증 공고"}), "공고 안내 보기"),
    ] {
        sqlx::query("UPDATE program_link_candidates SET page=NULLIF($1,'null'::jsonb) WHERE id=$2")
            .bind(&page)
            .bind(b)
            .execute(&pool)
            .await
            .unwrap();
        let policy = &program(&base, id).await["application_policy"];
        assert_eq!(policy["notice_destination"]["url"], notice);
        assert_eq!(policy["notice_destination"]["label"], label, "{page}");
    }
    let detail = program(&base, id).await;
    let policy = &detail["application_policy"];
    assert_eq!(policy["destination"]["url"], app);
    assert_eq!(policy["destination"]["kind"], "application");
    assert_eq!(policy["destination"]["label"], "신청 페이지로 바로 가기");
    assert_eq!(
        policy["destination"]["origin"],
        "https://apply.example.go.kr"
    );
    assert_eq!(policy["destination"]["evidence"], "link_resolver");
    assert_eq!(policy["notice_destination"]["url"], notice);
    assert_eq!(policy["notice_destination"]["label"], "공고 안내 보기");
    assert_eq!(policy["can_submit"], false);
    // The selection is not part of the API contract beyond the destination.
    assert!(policy["resources"].get("link").is_none());
    // A moved link never resets a saved checklist.
    let after: Value = Client::new()
        .get(&prep)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(revision(after.clone()), revision(before));
    assert_eq!(after["policy"]["destination"]["url"], app);

    sqlx::query("UPDATE program_link_candidates SET access='login_required' WHERE id=$1")
        .bind(a)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        program(&base, id).await["application_policy"]["destination"]["label"],
        "로그인 후 신청하기"
    );

    // A changed selection does not reset the checklist but invalidates the
    // assistant's previous navigation. Only exact public entries qualify.
    assert!(after.get("browser_step").is_none());
    assert_eq!(after["form_route"], "web");
    let mut fingerprints = vec![];
    for (url, site) in [
        (
            "https://gg24.gg.go.kr/svcreqst/selectSvcReqst.do?svc_seq=850",
            "gg24",
        ),
        (
            "https://www.gg.go.kr/ggcare/hmpg/srap/appl/srapInfoForm.do",
            "ggcare",
        ),
        (
            "https://www.naju.go.kr/najuyouth/policy/index?mode=apply&idx=3",
            "naju_suit",
        ),
        (
            "https://www.naju.go.kr/najuyouth/policy/index?mode=apply&idx=4",
            "naju_photo",
        ),
        (
            "https://www.naju.go.kr/najuyouth/policy/index?mode=apply&idx=40",
            "",
        ),
        (
            "https://gg24.gg.go.kr/svcreqst/selectSvcReqst.do?svc_seq=850&next=foo",
            "",
        ),
    ] {
        let c = candidate(&pool, id, "aplyUrlAddr", url, "application", "direct").await;
        select(&pool, id, "selected", Some(c), Some(b)).await;
        let plan: Value = Client::new()
            .get(&prep)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(plan["form_route"], "web");
        if site.is_empty() {
            assert!(plan.get("browser_step").is_none());
        } else {
            let step = &plan["browser_step"];
            assert_eq!(step["site"], site, "{plan}");
            assert_eq!(step["can_submit"], false);
            assert!(step.get("url").is_none());
            assert_eq!(step["origin"], plan["policy"]["destination"]["origin"]);
            assert_eq!(revision(plan.clone()), revision(after.clone()));
            fingerprints.push(step["fingerprint"].as_str().unwrap().to_owned());
        }
    }
    assert_ne!(fingerprints[0], fingerprints[1]);
    assert_ne!(fingerprints[2], fingerprints[3]);
    // Everything broken: no button, and not the dead official URL either.
    select(&pool, id, "none", None, None).await;
    let policy = &program(&base, id).await["application_policy"];
    assert!(policy["destination"].is_null(), "{policy}");
    assert!(policy["notice_destination"].is_null());
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
}

/// The named application site opens from its own line, through the address
/// the worker checked, while the button keeps the resolver's choice.
#[tokio::test]
async fn the_named_application_site_is_a_link_once_its_address_is_checked() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let id = Uuid::new_v4();
    let key = id.simple().to_string();
    let gov = format!("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{key}");
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,is_active,official_url,application_method,raw_payload) VALUES($1,'benefit','gov_benefits',$2,'서울 청년수당','active',true,$3,'기타 온라인신청',$4)")
        .bind(id).bind(&key).bind(&gov)
        .bind(json!({"신청기한":"상시","detail":{"온라인신청사이트URL":"http://youth.seoul.go.kr"}}))
        .execute(&pool).await.unwrap();
    let online = || async {
        let detail = program(&base, id).await;
        let line = detail["application_procedure"]["lines"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["label"] == "온라인 신청")
            .unwrap()
            .clone();
        (line["value"].clone(), line["url"].clone(), detail)
    };
    let info = candidate(&pool, id, "official_url", &gov, "information", "direct").await;
    select(&pool, id, "selected", Some(info), Some(info)).await;
    let (value, url, _) = online().await;
    assert_eq!((value, url), (json!("youth.seoul.go.kr"), json!(null)));

    let site = "https://youth.seoul.go.kr/";
    let c = candidate(
        &pool,
        id,
        "온라인신청사이트URL_https",
        site,
        "portal",
        "direct",
    )
    .await;
    let (value, url, detail) = online().await;
    assert_eq!((value, url), (json!("youth.seoul.go.kr"), json!(site)));
    assert_eq!(
        detail["application_policy"]["destination"]["url"],
        json!(gov)
    );
    for change in [
        "check_status='hard_fail',first_fail_at=now()",
        "check_status='broken',first_fail_at=now()",
        "check_status='unchecked',first_fail_at=NULL",
        "check_status='ok',origin='rejected'",
        "origin='agency',kind=NULL,rank=NULL",
        "kind='portal',rank=3,url='https://other.example.org/'",
    ] {
        sqlx::query(&format!(
            "UPDATE program_link_candidates SET {change} WHERE id=$1"
        ))
        .bind(c)
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(online().await.1, json!(null), "{change}");
    }
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn form_tool_tracks_file_expiry_channel_and_loss_of_web_evidence() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let (_, admin) = create_test_admin(&base).await;
    let (user, token, _) = create_test_user(&base).await;
    let (id, rid) =
        super::form_template_cases::verified_template(&pool, &base, &admin, "pdf", &"b".repeat(64))
            .await;
    sqlx::query("UPDATE programs SET application_method='온라인신청 또는 방문신청' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let c = candidate(
        &pool,
        id,
        "aplyUrlAddr",
        "https://apply.example.go.kr/apply",
        "application",
        "direct",
    )
    .await;
    select(&pool, id, "selected", Some(c), None).await;
    let get = || async {
        Client::new()
            .get(format!("{base}/api/v1/programs/{id}/preparation"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let both = get().await;
    assert_eq!(both["form_route"], "choice", "{both}");
    let offline = both["policy"]["workflow"]["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] != "online")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    sqlx::query("INSERT INTO application_preparations (user_id,program_id,plan_revision,completed_tasks,selected_channel) VALUES ($1,$2,$3,'{}',$4)")
        .bind(user).bind(id).bind(both["revision"].as_str().unwrap()).bind(offline).execute(&pool).await.unwrap();
    assert_eq!(get().await["form_route"], "file");
    sqlx::query("UPDATE application_preparations SET plan_revision=$1 WHERE program_id=$2")
        .bind("f".repeat(64))
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(get().await["form_route"], "review");
    sqlx::query("DELETE FROM application_preparations WHERE program_id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE program_application_resources SET valid_until=now()-interval '1 minute',verified_at=now()-interval '2 minutes' WHERE id=$1").bind(rid).execute(&pool).await.unwrap();
    assert_eq!(get().await["form_route"], "web");
    sqlx::query("UPDATE program_link_candidates SET check_status='soft_fail' WHERE id=$1")
        .bind(c)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(get().await["form_route"], "guided");
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_reviewed_application_resource_stays_above_the_resolver_link() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,title,program_status,is_active,official_url,application_method) VALUES($1,'policy','manual','2026년 링크 선택 검토 우선 fixture','active',true,'https://official.example.org/notice?intake=2026','온라인신청')")
        .bind(id).execute(&pool).await.unwrap();
    let (_, admin_token) = create_test_admin(&base).await;
    let client = Client::new();
    let row: Value = client
        .post(format!("{base}/api/v1/admin/programs/{id}/application-resources"))
        .bearer_auth(&admin_token)
        .json(&json!({"kind":"application","url":"https://form.example.org/apply?intake=2026","source_url":"https://official.example.org/notice?intake=2026","label":"신청하기"}))
        .send().await.unwrap().json().await.unwrap();
    let listing: Value = client
        .get(format!(
            "{base}/api/v1/admin/programs/{id}/application-resources"
        ))
        .bearer_auth(&admin_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let review = client
        .put(format!("{base}/api/v1/admin/application-resources/{}", row["id"].as_str().unwrap()))
        .bearer_auth(&admin_token)
        .json(&json!({"decision":"verified","expected_revision":row["revision"],"program_fingerprint":listing["program_fingerprint"],
            "access":"direct","same_program_confirmed":true,"current_intake_confirmed":true,"destination_confirmed":true,
            "note":"공식 공고의 2026년 모집 회차와 신청 화면 주소를 대조한 테스트 근거입니다.","validity_hours":24}))
        .send().await.unwrap();
    assert_eq!(review.status(), 200, "{}", review.text().await.unwrap());
    let a = candidate(
        &pool,
        id,
        "aplyUrlAddr",
        "https://apply.example.go.kr/aplyReqst.do?id=8",
        "application",
        "direct",
    )
    .await;
    select(&pool, id, "selected", Some(a), None).await;
    let policy = &program(&base, id).await["application_policy"];
    assert_eq!(
        policy["destination"]["url"],
        "https://form.example.org/apply?intake=2026"
    );
    assert_eq!(policy["destination"]["evidence"], "reviewed_application");
    assert_eq!(policy["destination"]["label"], "신청하러 가기");
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn degraded_notice_offers_only_the_same_platform_record_and_preserves_the_action() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let id = Uuid::new_v4();
    let key = id.simple().to_string();
    let other = "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/other";
    let fallback = format!("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{key}");
    let notice = "https://www.example.go.kr/notice/item.do?id=9";
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,is_active,raw_payload,summary) VALUES($1,'benefit','gov_benefits',$2,'어학시험 지원','active',true,$3,'청년 지원')")
        .bind(id).bind(&key).bind(json!({"지원내용":"토익 응시료 5만원 지원","지원대상":"지역 거주 청년"}))
        .execute(&pool).await.unwrap();
    let n = candidate(&pool, id, "refUrlAddr1", notice, "notice", "direct").await;
    select(&pool, id, "selected", Some(n), Some(n)).await;
    sqlx::query("UPDATE program_link_candidates SET check_status='blocked' WHERE id=$1")
        .bind(n)
        .execute(&pool)
        .await
        .unwrap();
    candidate(&pool, id, "wrong", other, "information", "direct").await;
    candidate(&pool, id, "same", &fallback, "information", "direct").await;
    let detail = program(&base, id).await;
    assert_eq!(
        detail["application_policy"]["notice_destination"]["url"], fallback,
        "{detail}"
    );
    assert_eq!(
        detail["application_policy"]["notice_destination"]["kind"],
        "information"
    );
    assert_eq!(detail["application_policy"]["can_submit"], false);
    assert!(detail["summary_display"]
        .as_str()
        .unwrap()
        .contains("토익 응시료"));
    assert!(detail["benefit_conditions_display"]
        .as_str()
        .unwrap()
        .contains("지역 거주 청년"));
    let action = "https://apply.example.go.kr/youth/aplyReqst.do?id=8";
    let a = candidate(&pool, id, "application", action, "application", "direct").await;
    sqlx::query("UPDATE programs SET application_method='온라인신청' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let other_id: Uuid =
        sqlx::query_scalar("SELECT id FROM program_link_candidates WHERE program_id=$1 AND url=$2")
            .bind(id)
            .bind(other)
            .fetch_one(&pool)
            .await
            .unwrap();
    select(&pool, id, "selected", Some(a), Some(other_id)).await;
    let detail = program(&base, id).await;
    assert_eq!(
        detail["application_policy"]["notice_destination"]["url"],
        fallback
    );
    assert_eq!(detail["application_policy"]["destination"]["url"], action);
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_reviewed_scholarship_explains_both_channels_and_the_applicant_cutoff() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,provider_name,program_status,is_active,raw_payload,application_end_at) VALUES($1,'scholarship','scholarship',$2,'연구지원금','재단법인 한독제석재단','active',true,$3, GREATEST('2026-12-14T23:59:59+09:00'::timestamptz, now()+interval '1 day'))")
        .bind(id).bind(id.to_string()).bind(json!({"운영기관명":"재단법인 한독제석재단","상품명":"연구지원금","모집시작일":"2026-11-03","모집종료일":"2026-12-14","선발방법 상세내용":"학회 추천 후 심사"}))
        .execute(&pool).await.unwrap();
    select(&pool, id, "none", None, None).await;
    let detail = program(&base, id).await;
    assert_eq!(detail["deadline_date"], "2026-12-09", "{detail}");
    assert!(detail["summary_display"]
        .as_str()
        .unwrap()
        .contains("학회 추천"));
    assert_eq!(detail["screening_method"], "학회 추천 후 심사");
    assert_eq!(detail["application_policy"]["can_submit"], false);
    assert!(detail["application_policy"]["destination"].is_null());
    let lines = detail["application_procedure"]["lines"].as_array().unwrap();
    let urls = lines
        .iter()
        .filter(|l| l["source"] == "reviewed_notice")
        .map(|l| l["url"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(urls.len(), 2);
    assert!(urls[0].starts_with("https://www.kams.or.kr/"));
    assert!(urls[1].starts_with("https://www.psk.or.kr/"));
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
}
