//! What an operator corrects in the console stays corrected: over a replay
//! of the stored notice, over a colleague's older tab and over a merge.

use super::*;

struct Console {
    base: String,
    admin: Uuid,
    token: String,
    pool: sqlx::PgPool,
    // These tests write catalogue rows, and a replay of one record takes the
    // earliest in the shared database: one test at a time.
    _catalog: tokio::sync::MutexGuard<'static, ()>,
}

impl Console {
    async fn new() -> Self {
        let _catalog = PROGRAM_CATALOG_TEST_LOCK.lock().await;
        let base = start_test_server().await;
        let (admin, token) = create_test_admin(&base).await;
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&DATABASE_URL)
            .await
            .unwrap();
        Self {
            base,
            admin,
            token,
            pool,
            _catalog,
        }
    }

    async fn send(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut request = Client::new()
            .request(method, format!("{}/api/v1/admin/programs{path}", self.base))
            .bearer_auth(&self.token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn detail(&self, id: Uuid) -> Value {
        let (status, body) = self
            .send(reqwest::Method::GET, &format!("/{id}"), None)
            .await;
        assert_eq!(status, 200, "{body}");
        body
    }

    /// Saves `fields` from a tab that shows `seen`.
    async fn save(&self, id: Uuid, seen: &Value, fields: Value) -> (u16, Value) {
        let mut body = fields.clone();
        body["base"] = fields
            .as_object()
            .unwrap()
            .keys()
            .map(|field| (field.clone(), seen[field].clone()))
            .collect::<serde_json::Map<_, _>>()
            .into();
        self.send(reqwest::Method::PUT, &format!("/{id}"), Some(body))
            .await
    }

    async fn publish(&self, id: Uuid, active: bool, seen: &Value) -> (u16, Value) {
        let body = json!({"is_active": active, "seen_retired_at": seen["retired_at"]});
        self.send(reqwest::Method::POST, &format!("/{id}/publish"), Some(body))
            .await
    }

    async fn settle(&self, id: Uuid, field: &str, action: &str, source: Value) -> (u16, Value) {
        let body = json!({"action": action, "source_value": source});
        let path = format!("/{id}/corrections/{field}");
        self.send(reqwest::Method::POST, &path, Some(body)).await
    }

    async fn insert(&self, columns: &str, values: &str) -> Uuid {
        sqlx::query_scalar(&format!(
            "INSERT INTO programs (program_type, program_status, {columns})
             VALUES ('policy', 'active', {values}) RETURNING id"
        ))
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn delete(&self, ids: &[Uuid]) {
        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(ids)
            .execute(&self.pool)
            .await
            .unwrap();
    }
}

/// A 보조금24 record whose notice is stored: its row is what the pipeline
/// makes of the payload.
struct Collected {
    id: Uuid,
    source_id: String,
    payload: Value,
}

impl Collected {
    async fn new(console: &Console, title: &str) -> Self {
        let source_id = format!("operator-{}", Uuid::new_v4().simple());
        let payload = json!({
            "서비스ID": source_id, "서비스명": title, "소관기관명": "서울특별시",
            "소관기관유형": "광역시도", "서비스분야": "주거·자립", "지원대상": "무주택 청년",
            "신청기한": "2025. 5. 6. ~ 2099. 5. 19.",
            "상세조회URL": "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/fixture",
            "supportConditions": {"JA0110": 19, "JA0111": 39}
        });
        let id = sqlx::query_scalar(
            "INSERT INTO programs (program_type, source_type, source_id, title, program_status,
                                   is_active, raw_payload)
             VALUES ('housing', 'gov_benefits', $1, $2, 'active', true, $3) RETURNING id",
        )
        .bind(&source_id)
        .bind(title)
        .bind(&payload)
        .fetch_one(&console.pool)
        .await
        .unwrap();
        // The earliest fetch: a replay of one record takes this one.
        sqlx::query(
            "INSERT INTO source_snapshots (source_name, source_id, content_hash, raw_payload,
                                           normalizer_version, fetched_at)
             VALUES ('gov_benefits', $1, 'fixture', $2, 1, '1960-01-01')",
        )
        .bind(&source_id)
        .bind(&payload)
        .execute(&console.pool)
        .await
        .unwrap();
        let record = Self {
            id,
            source_id,
            payload,
        };
        record.replay(console).await;
        record
    }

    /// `renormalize-snapshots` over the payload as it is now.
    async fn replay(&self, console: &Console) {
        sqlx::query(
            "UPDATE source_snapshots SET normalizer_version = 1, raw_payload = $2,
                    fetched_at = '1960-01-01'
             WHERE source_name = 'gov_benefits' AND source_id = $1",
        )
        .bind(&self.source_id)
        .bind(&self.payload)
        .execute(&console.pool)
        .await
        .unwrap();
        let summary = mazimi_worker::pipeline::renormalize_stored_snapshots(
            &console.pool,
            Some("gov_benefits"),
            1,
        )
        .await
        .unwrap();
        assert_eq!((summary.renormalized, summary.failed), (1, 0));
        let version: i32 = sqlx::query_scalar(
            "SELECT normalizer_version FROM source_snapshots
             WHERE source_name = 'gov_benefits' AND source_id = $1",
        )
        .bind(&self.source_id)
        .fetch_one(&console.pool)
        .await
        .unwrap();
        assert!(version > 1, "the replay took this record");
    }

    async fn delete(self, console: &Console) {
        console.delete(&[self.id]).await;
        sqlx::query(
            "DELETE FROM source_snapshots WHERE source_name = 'gov_benefits' AND source_id = $1",
        )
        .bind(&self.source_id)
        .execute(&console.pool)
        .await
        .unwrap();
    }
}

fn correction<'a>(detail: &'a Value, field: &str) -> Option<&'a Value> {
    detail["corrections"]
        .as_array()?
        .iter()
        .find(|c| c["field"] == field)
}

/// Whether the next collection reads the stored notice again.
async fn read_again(console: &Console, record: &Collected) -> bool {
    sqlx::query_scalar(
        "SELECT normalizer_version = 0 FROM source_snapshots
          WHERE source_name = 'gov_benefits' AND source_id = $1",
    )
    .bind(&record.source_id)
    .fetch_one(&console.pool)
    .await
    .unwrap()
}

fn actions(detail: &Value) -> Vec<(&str, &str)> {
    let changes = detail["changes"].as_array().unwrap().iter();
    changes
        .filter_map(|c| Some((c["action"].as_str()?, c["field"].as_str()?)))
        .collect()
}

async fn review_open(console: &Console, id: Uuid) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM program_data_quality_issues
                         WHERE program_id = $1 AND issue_code = 'corrected_field_changed'
                           AND status = 'open')",
    )
    .bind(id)
    .fetch_one(&console.pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn corrections_outlive_a_replay_until_lifted_or_the_source_agrees() {
    let console = Console::new().await;
    let token = Uuid::new_v4().simple().to_string()[..10].to_owned();
    let mut record = Collected::new(&console, &format!("원본{token} 월세 지원")).await;
    let id = record.id;
    let seen = console.detail(id).await;
    assert_eq!(seen["max_age"], 39, "{seen}");
    assert_eq!(seen["regions"], json!(["seoul"]), "{seen}");

    let wanted = json!({
        "title": format!("고친{token} 월세 지원"),
        "min_age": 18,
        "max_age": null,
        "regions": ["busan"],
        "application_end_at": "2098-06-30T14:59:59Z",
        "official_url": "https://www.busan.go.kr/young/notice",
        "program_status": "always_open",
    });
    let (status, saved) = console.save(id, &seen, wanted.clone()).await;
    assert_eq!(status, 200, "{saved}");
    let holds = |detail: &Value, when: &str| {
        for (field, value) in wanted.as_object().unwrap() {
            assert_eq!(&detail[field], value, "{when}: {field}");
        }
    };
    holds(&saved, "saved");

    record.replay(&console).await;
    let replayed = console.detail(id).await;
    holds(&replayed, "after a replay");
    assert!(!review_open(&console, id).await);
    // The search reads the corrected title.
    let found = |q: String| {
        let url = format!("{}/api/v1/programs?q={q}", console.base);
        async move {
            let body: Value = reqwest::get(url).await.unwrap().json().await.unwrap();
            body["items"].as_array().unwrap().len()
        }
    };
    assert_eq!(found(format!("고친{token}")).await, 1);
    assert_eq!(found(format!("원본{token}")).await, 0);
    let title = correction(&replayed, "title").expect("a correction");
    assert_eq!(title["source_value"], format!("원본{token} 월세 지원"));
    // No e-mail and no login name: still a person, not the source.
    assert_eq!(title["corrected_by"], "운영자");
    assert_eq!(title["source_changed_at"], Value::Null);

    // The source changes the field: the operator's value stays, the row
    // waits for review.
    record.payload["supportConditions"]["JA0111"] = json!(45);
    record.replay(&console).await;
    let changed = console.detail(id).await;
    holds(&changed, "after the source changed");
    assert_eq!(correction(&changed, "max_age").unwrap()["source_now"], 45);
    assert_eq!(
        correction(&changed, "title").unwrap()["source_changed_at"],
        Value::Null
    );
    assert!(review_open(&console, id).await);

    // Settled against what the source says now, not against an older screen.
    let (status, body) = console.settle(id, "max_age", "keep", json!(39)).await;
    assert_eq!(
        (status, &body["conflicts"][0]["current"]),
        (409, &json!(45))
    );
    let (status, kept) = console.settle(id, "max_age", "keep", json!(45)).await;
    assert_eq!(status, 200, "{kept}");
    assert_eq!(kept["max_age"], Value::Null);
    assert!(!review_open(&console, id).await);
    let (status, lifted) = console.settle(id, "max_age", "use_source", json!(45)).await;
    assert_eq!((status, &lifted["max_age"]), (200, &json!(45)), "{lifted}");
    assert!(correction(&lifted, "max_age").is_none());
    let (status, _) = console.settle(id, "max_age", "use_source", json!(45)).await;
    assert_eq!(status, 409, "settled once");
    record.replay(&console).await;
    assert_eq!(console.detail(id).await["max_age"], 45);

    // The source comes to say the same: nothing is left to correct.
    record.payload["서비스명"] = wanted["title"].clone();
    record.replay(&console).await;
    let agreed = console.detail(id).await;
    assert_eq!(agreed["title"], wanted["title"]);
    assert!(correction(&agreed, "title").is_none());
    let actions = actions(&agreed);
    for expected in [
        ("edit", "title"),
        ("source_changed", "max_age"),
        ("keep", "max_age"),
        ("lift", "max_age"),
        ("source_agreed", "title"),
    ] {
        assert!(actions.contains(&expected), "{expected:?} in {actions:?}");
    }
    let edit = agreed["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["action"] == "edit" && c["field"] == "max_age")
        .unwrap();
    assert_eq!(
        (&edit["old_value"], &edit["new_value"]),
        (&json!(39), &Value::Null)
    );
    record.delete(&console).await;
}

#[tokio::test]
async fn an_emptied_field_is_cleared_and_an_absent_one_stays() {
    let console = Console::new().await;
    // A form left empty sends "" for text.
    let (status, created) = console
        .send(
            reqwest::Method::POST,
            "",
            Some(json!({
                "program_type": "support", "title": "빈 칸 등록", "summary": "",
                "provider_name": "", "official_url": "", "deadline_at": "",
                "application_start_at": "2026-08-01T00:00:00Z",
                "application_end_at": "2026-08-31T00:00:00Z",
                "benefit_amount_once": 10000, "min_age": 19, "max_age": 34,
                "regions": ["busan"], "is_active": false
            })),
        )
        .await;
    assert_eq!(status, 200, "{created}");
    assert_eq!(created["official_url"], Value::Null);
    let id: Uuid = created["id"].as_str().unwrap().parse().unwrap();
    for field in [
        "application_start_at",
        "application_end_at",
        "benefit_amount_once",
        "min_age",
        "max_age",
        "regions",
    ] {
        let seen = console.detail(id).await;
        assert_ne!(seen[field], Value::Null, "{field}");
        let (status, saved) = console.save(id, &seen, json!({ field: null })).await;
        // Without any region a benefit shows everywhere: "not known" is a word.
        let empty = match field {
            "regions" => json!(["unknown"]),
            _ => Value::Null,
        };
        assert_eq!((status, &saved[field]), (200, &empty), "{field}: {saved}");
        for other in ["title", "program_type"] {
            assert_eq!(saved[other], seen[other], "{field} left {other} alone");
        }
    }
    // A refusal names its field.
    let seen = console.detail(id).await;
    let (status, refused) = console.save(id, &seen, json!({"title": null})).await;
    assert_eq!(
        (status, &refused["field"]),
        (400, &json!("title")),
        "{refused}"
    );
    console.delete(&[id]).await;
}

#[tokio::test]
async fn an_older_tab_neither_overwrites_nor_republishes() {
    let console = Console::new().await;
    let id = console
        .insert(
            "source_type, title, max_age, is_active",
            "'manual', '처음 제목', 34, true",
        )
        .await;
    let tab = console.detail(id).await;
    // A colleague renames the programme and hides it.
    let (status, _) = console
        .save(id, &tab, json!({"title": "동료가 고친 제목"}))
        .await;
    assert_eq!(status, 200);
    let (status, hidden) = console.publish(id, false, &tab).await;
    assert_eq!((status, &hidden["is_active"]), (200, &json!(false)));

    let (status, refused) = console
        .save(id, &tab, json!({"title": "내 제목", "max_age": 39}))
        .await;
    assert_eq!(status, 409, "{refused}");
    assert_eq!(
        refused["conflicts"],
        json!([{"field": "title", "seen": "처음 제목", "current": "동료가 고친 제목"}])
    );
    assert_eq!(
        console.detail(id).await["max_age"],
        34,
        "nothing of a refused edit is stored"
    );
    // Another field is no conflict, and saving never publishes.
    let (status, saved) = console.save(id, &tab, json!({"max_age": 39})).await;
    assert_eq!(status, 200, "{saved}");
    assert_eq!(
        (&saved["title"], &saved["max_age"], &saved["is_active"]),
        (&json!("동료가 고친 제목"), &json!(39), &json!(false))
    );
    // Publishing needs the retirement on screen; hiding twice stays hidden.
    let (status, refused) = console.publish(id, true, &tab).await;
    assert_eq!(
        (status, &refused["retirement_reason"]),
        (409, &json!("manual"))
    );
    let (status, twice) = console.publish(id, false, &tab).await;
    assert_eq!((status, &twice["is_active"]), (200, &json!(false)));
    let (status, shown) = console.publish(id, true, &twice).await;
    assert_eq!(
        (status, &shown["is_active"]),
        (200, &json!(true)),
        "{shown}"
    );
    // The previous release's form is told to reload.
    for old in [json!({"title": "예전 화면"}), json!({"is_active": false})] {
        let (status, _) = console
            .send(reqwest::Method::PUT, &format!("/{id}"), Some(old))
            .await;
        assert_eq!(status, 400);
    }
    console.delete(&[id]).await;
}

#[tokio::test]
async fn publishing_respects_the_corporate_rule_and_a_merged_duplicate() {
    let console = Console::new().await;
    let twin = console
        .insert(
            "source_type, title, is_active",
            "'manual', '공개된 혜택', true",
        )
        .await;
    let merged = console
        .insert(
            "source_type, title, is_active, retired_at, retirement_reason, normalized_payload",
            &format!("'manual', '합쳐진 혜택', false, now(), 'duplicate', '{{\"duplicate_of\": \"{twin}\"}}'"),
        )
        .await;
    let corporate = console
        .insert(
            "source_type, title, is_active",
            "'manual', '기업 혜택', false",
        )
        .await;
    sqlx::query("UPDATE programs SET program_type = 'corporate_benefit' WHERE id = $1")
        .bind(corporate)
        .execute(&console.pool)
        .await
        .unwrap();

    let (status, refused) = console
        .publish(merged, true, &console.detail(merged).await)
        .await;
    assert_eq!(
        (status, &refused["duplicate_of"]["id"]),
        (409, &json!(twin))
    );
    let (status, refused) = console
        .publish(corporate, true, &console.detail(corporate).await)
        .await;
    assert_eq!(status, 400, "{refused}");
    // The published row is not made corporate through the form either.
    let (status, _) = console
        .save(
            twin,
            &console.detail(twin).await,
            json!({"program_type": "corporate_benefit"}),
        )
        .await;
    assert_eq!(status, 400);
    // Its twin gone, the merged row may return.
    let (status, _) = console.publish(twin, false, &Value::Null).await;
    assert_eq!(status, 200);
    let (status, shown) = console
        .publish(merged, true, &console.detail(merged).await)
        .await;
    assert_eq!(
        (status, &shown["is_active"]),
        (200, &json!(true)),
        "{shown}"
    );
    console.delete(&[twin, merged, corporate]).await;
}

/// The three kinds of rows an edit used to refuse without a word.
/// This holds for the API only, which accepted a lone title before too. That the
/// form sends just the changed fields is checked in `check-request-races.mjs`.
#[tokio::test]
async fn an_edit_is_judged_by_the_fields_it_changes() {
    let console = Console::new().await;
    for (columns, values) in [
        ("regions", "ARRAY['unknown']"),
        ("official_url", "'http://www.gov.kr/notice'"),
        ("summary", "'<대상> 청년'"),
    ] {
        let id = console
            .insert(
                &format!("source_type, title, is_active, {columns}"),
                &format!("'manual', '저장되던 제목', false, {values}"),
            )
            .await;
        let seen = console.detail(id).await;
        let (status, saved) = console.save(id, &seen, json!({"title": "고친 제목"})).await;
        assert_eq!(
            (status, &saved["title"]),
            (200, &json!("고친 제목")),
            "{columns}: {saved}"
        );
        assert_eq!(saved[columns], seen[columns], "{columns} is kept as it was");
        console.delete(&[id]).await;
    }
}

/// The next yearly round begins after the end an operator corrected: the
/// source's window is stored, the correction waits and nothing is refused.
#[tokio::test]
async fn a_corrected_half_gives_way_to_a_source_pair_it_does_not_fit() {
    let console = Console::new().await;
    let mut record = Collected::new(&console, "해마다 여는 지원").await;
    let id = record.id;
    record.payload["신청기한"] = json!("2097. 5. 6. ~ 2097. 5. 19.");
    record.replay(&console).await;
    let seen = console.detail(id).await;
    let end = json!("2097-05-31T14:59:59Z");
    let (status, saved) = console
        .save(id, &seen, json!({"application_end_at": end, "max_age": 24}))
        .await;
    assert_eq!(status, 200, "{saved}");
    assert!(read_again(&console, &record).await, "after an edit");

    record.payload["서비스명"] = json!("다음 해의 지원");
    record.payload["신청기한"] = json!("2098. 5. 6. ~ 2098. 5. 19.");
    record.payload["supportConditions"] = json!({"JA0110": 30, "JA0111": 45});
    record.replay(&console).await;
    let next = console.detail(id).await;
    assert_eq!(next["title"], "다음 해의 지원");
    assert_eq!(next["application_start_at"], "2098-05-05T15:00:00Z");
    assert_eq!(next["application_end_at"], "2098-05-19T14:59:59Z");
    assert_eq!(
        (&next["min_age"], &next["max_age"]),
        (&json!(30), &json!(45))
    );
    assert!(review_open(&console, id).await);
    for (field, value) in [("application_end_at", &end), ("max_age", &json!(24))] {
        let waiting = correction(&next, field).expect("kept for the operator");
        assert_eq!(
            (&waiting["set_aside"], &waiting["value"]),
            (&json!(true), value)
        );
        assert!(actions(&next).contains(&("set_aside", field)));
    }
    let by = |action: &str| {
        let changes = next["changes"].as_array().unwrap().iter();
        let of = changes.filter(|c| c["action"] == action);
        of.map(|c| c["changed_by"].clone()).next().unwrap()
    };
    assert_eq!(
        (by("set_aside"), by("edit")),
        (Value::Null, json!("운영자"))
    );

    // An operator without an e-mail is named by the login name.
    let login = format!("op-{}", &Uuid::new_v4().simple().to_string()[..10]);
    sqlx::query(
        "INSERT INTO admin_passwords (user_id, login_id, password_hash) VALUES ($1, $2, 'x')",
    )
    .bind(console.admin)
    .bind(&login)
    .execute(&console.pool)
    .await
    .unwrap();
    let named = console.detail(id).await;
    assert_eq!(
        correction(&named, "max_age").unwrap()["corrected_by"],
        login
    );
    let mut edits = named["changes"].as_array().unwrap().iter();
    let edit = edits.find(|c| c["action"] == "edit").unwrap();
    assert_eq!(edit["changed_by"], login);

    // It cannot return as it is; the source's value ends it.
    let source = next["application_end_at"].clone();
    let (status, refused) = console
        .settle(id, "application_end_at", "keep", source.clone())
        .await;
    assert_eq!(
        (status, &refused["field"]),
        (400, &json!("application_end_at"))
    );
    let (status, lifted) = console
        .settle(id, "application_end_at", "use_source", source)
        .await;
    assert_eq!(status, 200, "{lifted}");
    assert_eq!(lifted["application_end_at"], next["application_end_at"]);
    // It returns once the other half allows it.
    let (status, _) = console.save(id, &lifted, json!({"min_age": 20})).await;
    assert_eq!(status, 200);
    let (status, kept) = console.settle(id, "max_age", "keep", json!(45)).await;
    assert_eq!((status, &kept["max_age"]), (200, &json!(24)), "{kept}");
    assert_eq!(correction(&kept, "max_age").unwrap()["set_aside"], false);
    assert!(!review_open(&console, id).await);
    record.replay(&console).await;
    assert_eq!(console.detail(id).await["max_age"], 24);
    record.delete(&console).await;
}

/// Both ends corrected into the next year: either may be lifted first.
#[tokio::test]
async fn one_half_of_a_moved_window_can_be_lifted() {
    let console = Console::new().await;
    for (first, second) in [
        ("application_end_at", "application_start_at"),
        ("application_start_at", "application_end_at"),
    ] {
        let mut record = Collected::new(&console, "옮긴 기간").await;
        record.payload["신청기한"] = json!("2097. 5. 6. ~ 2097. 5. 19.");
        record.replay(&console).await;
        let id = record.id;
        let seen = console.detail(id).await;
        let moved = json!({
            "application_start_at": "2098-05-05T15:00:00Z",
            "application_end_at": "2098-05-19T14:59:59Z",
        });
        let (status, _) = console.save(id, &seen, moved).await;
        assert_eq!(status, 200);
        record.replay(&console).await;
        for field in [first, second] {
            let (status, body) = console
                .settle(id, field, "use_source", seen[field].clone())
                .await;
            assert_eq!(
                (status, &body[field]),
                (200, &seen[field]),
                "{field}: {body}"
            );
            assert!(read_again(&console, &record).await, "after lifting {field}");
        }
        let after = console.detail(id).await;
        assert_eq!(after["application_start_at"], seen["application_start_at"]);
        assert_eq!(after["application_end_at"], seen["application_end_at"]);
        assert_eq!(after["corrections"], json!([]));
        record.delete(&console).await;
    }
}

/// The daily step moved the row to a later round than the notice's record
/// names: its end no longer fits, and the answer says why.
#[tokio::test]
async fn a_lifted_half_that_does_not_fit_is_refused_with_its_reason() {
    let console = Console::new().await;
    let record = Collected::new(&console, "다음 회차로 넘어간 지원").await;
    let id = record.id;
    let seen = console.detail(id).await;
    let edit = json!({"application_end_at": "2099-07-31T14:59:59Z"});
    assert_eq!(console.save(id, &seen, edit).await.0, 200);
    sqlx::query("UPDATE programs SET application_start_at = '2099-07-01' WHERE id = $1")
        .bind(id)
        .execute(&console.pool)
        .await
        .unwrap();
    let source = seen["application_end_at"].clone();
    let (status, body) = console
        .settle(id, "application_end_at", "use_source", source)
        .await;
    assert_eq!(status, 400, "{body}");
    assert!(
        body.to_string()
            .contains("원본 값이 지금 신청 기간과 맞지 않아요."),
        "{body}"
    );
    let after = console.detail(id).await;
    assert_eq!(after["application_end_at"], "2099-07-31T14:59:59Z");
    record.delete(&console).await;
}

/// A later step replaced the notice's own address with a wrong one. Putting
/// it back is a decision, although the source's record says the same.
#[tokio::test]
async fn a_correction_to_the_sources_own_value_is_kept() {
    let console = Console::new().await;
    let record = Collected::new(&console, "주소가 바뀌는 지원").await;
    let id = record.id;
    let own = console.detail(id).await["official_url"].clone();
    let wrong = || async {
        sqlx::query(
            "UPDATE programs SET official_url = 'https://www.bokjiro.go.kr/wrong' WHERE id = $1",
        )
        .bind(id)
        .execute(&console.pool)
        .await
        .unwrap();
    };
    wrong().await;
    let seen = console.detail(id).await;
    assert_ne!(seen["official_url"], own);
    let (status, _) = console.save(id, &seen, json!({"official_url": own})).await;
    assert_eq!(status, 200);
    for _ in 0..2 {
        record.replay(&console).await;
        wrong().await;
        assert_eq!(console.detail(id).await["official_url"], own);
    }
    record.delete(&console).await;
}

/// An issuer's offer may not carry the name of the shop it is used at.
#[tokio::test]
async fn a_corrected_title_and_the_brand_it_is_redeemed_at() {
    let console = Console::new().await;
    let mut record = Collected::new(&console, "가나은행 청년 할인").await;
    let id = record.id;
    let mut brands = vec![];
    for name in ["가나은행", "다라카페"] {
        let brand: Uuid = sqlx::query_scalar(
            "INSERT INTO brands (name, normalized_name, source_type, source_id)
             VALUES ($1, $1, 'test', gen_random_uuid()::text) RETURNING id",
        )
        .bind(name)
        .fetch_one(&console.pool)
        .await
        .unwrap();
        brands.push(brand);
    }
    let link = |brand: Uuid, kind: &'static str| {
        sqlx::query("INSERT INTO program_brands (program_id, brand_id, relationship_type) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(brand)
            .bind(kind)
            .execute(&console.pool)
    };
    sqlx::query(
        "UPDATE programs SET eligibility_condition = '가나은행 카드가 있는 사람' WHERE id = $1",
    )
    .bind(id)
    .execute(&console.pool)
    .await
    .unwrap();
    link(brands[0], "sponsor").await.unwrap();
    let seen = console.detail(id).await;
    let (status, _) = console
        .save(id, &seen, json!({"title": "다라카페 할인"}))
        .await;
    assert_eq!(status, 200);
    // The link arrives later: it is stored, and the source's title returns.
    link(brands[1], "redeemable_at").await.unwrap();
    let after = console.detail(id).await;
    assert_eq!(after["title"], "가나은행 청년 할인");
    assert_eq!(correction(&after, "title").unwrap()["set_aside"], true);
    assert!(review_open(&console, id).await);
    let source = after["title"].clone();
    let (status, refused) = console.settle(id, "title", "keep", source).await;
    assert_eq!((status, &refused["field"]), (400, &json!("title")));
    let (status, refused) = console
        .save(id, &after, json!({"title": "다라카페 반값"}))
        .await;
    assert_eq!(
        (status, &refused["field"]),
        (400, &json!("title")),
        "{refused}"
    );
    record.payload["지원대상"] = json!("청년");
    record.replay(&console).await;
    record.delete(&console).await;
    sqlx::query("DELETE FROM brands WHERE id = ANY($1)")
        .bind(&brands)
        .execute(&console.pool)
        .await
        .unwrap();
}

/// What the notice's text and districts add to ages and regions is no longer
/// true of the corrected ones.
#[tokio::test]
async fn the_notices_ages_and_districts_leave_with_a_correction() {
    let console = Console::new().await;
    let record = Collected::new(&console, "글에 나이가 있는 지원").await;
    let id = record.id;
    let write = || async {
        sqlx::query(
            "UPDATE programs SET region_districts = ARRAY['11110', '26110'],
                    normalized_payload = normalized_payload
                        || '{\"scope_note\": \"종로구\", \"eligibility_text\": {\"age\": {\"min\": 19}, \"job\": 1}}'
              WHERE id = $1",
        )
        .bind(id)
        .execute(&console.pool)
        .await
        .unwrap();
        let row: (Option<Vec<String>>, Value, bool) = sqlx::query_as(
            "SELECT region_districts, normalized_payload->'eligibility_text',
                    normalized_payload ? 'scope_note' FROM programs WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&console.pool)
        .await
        .unwrap();
        row
    };
    let both = Some(vec!["11110".to_owned(), "26110".to_owned()]);
    assert_eq!(
        write().await,
        (both, json!({"age": {"min": 19}, "job": 1}), true)
    );
    let seen = console.detail(id).await;
    let (status, _) = console
        .save(id, &seen, json!({"min_age": 20, "regions": ["busan"]}))
        .await;
    assert_eq!(status, 200);
    let busan = Some(vec!["26110".to_owned()]);
    assert_eq!(write().await, (busan, json!({"job": 1}), false));
    record.delete(&console).await;
}

/// The operations page: a review with a cause cannot be ticked off, and a
/// merged copy takes its corrections out of sight.
#[tokio::test]
async fn a_review_stays_until_its_cause_is_gone() {
    let console = Console::new().await;
    let mut record = Collected::new(&console, "검토가 남는 지원").await;
    let id = record.id;
    let seen = console.detail(id).await;
    console.save(id, &seen, json!({"max_age": 24})).await;
    record.payload["supportConditions"]["JA0111"] = json!(45);
    record.replay(&console).await;
    let retire = |reason: Option<&'static str>| {
        sqlx::query("UPDATE programs SET is_active = $2, retirement_reason = $3 WHERE id = $1")
            .bind(id)
            .bind(reason.is_none())
            .bind(reason)
            .execute(&console.pool)
    };
    retire(Some("duplicate")).await.unwrap();
    let recheck = |code: &'static str| {
        let console = &console;
        async move {
            let issue: Uuid = sqlx::query_scalar(
                "SELECT id FROM program_data_quality_issues WHERE program_id = $1 AND issue_code = $2",
            )
            .bind(id)
            .bind(code)
            .fetch_one(&console.pool)
            .await
            .unwrap();
            let url = format!("{}/api/v1/admin/data-quality-issues/{issue}", console.base);
            let request = Client::new().put(url).bearer_auth(&console.token);
            let body = json!({"action": "recheck", "note": "확인"});
            request.json(&body).send().await.unwrap().status().as_u16()
        }
    };
    assert_eq!(recheck("corrected_field_changed").await, 409);
    assert_eq!(recheck("corrected_row_merged").await, 409);
    retire(None).await.unwrap();
    let merged: String = sqlx::query_scalar(
        "SELECT status FROM program_data_quality_issues
          WHERE program_id = $1 AND issue_code = 'corrected_row_merged'",
    )
    .bind(id)
    .fetch_one(&console.pool)
    .await
    .unwrap();
    assert_eq!(merged, "resolved", "the copy is back");
    assert_eq!(recheck("corrected_row_merged").await, 200);
    let (status, _) = console.settle(id, "max_age", "keep", json!(45)).await;
    assert_eq!(status, 200);
    assert_eq!(recheck("corrected_field_changed").await, 200);
    record.delete(&console).await;
}

/// Every result of the next tests is collected, so that one finding does not
/// hide the next.
#[tokio::test]
async fn a_replay_keeps_each_corrected_field() {
    let console = Console::new().await;
    let mut lost = vec![];
    for (field, value) in [
        ("title", json!("고친 제목 월세 지원")),
        ("min_age", json!(18)),
        ("max_age", json!(45)),
        ("regions", json!(["busan"])),
        ("application_end_at", json!("2098-06-30T14:59:59Z")),
        (
            "official_url",
            json!("https://www.busan.go.kr/young/notice"),
        ),
        ("program_status", json!("always_open")),
    ] {
        let record = Collected::new(&console, "원본 제목 월세 지원").await;
        let seen = console.detail(record.id).await;
        let (status, saved) = console
            .save(record.id, &seen, json!({ field: value }))
            .await;
        assert_eq!(
            (status, &saved[field]),
            (200, &value),
            "the edit itself: {field} {saved}"
        );
        record.replay(&console).await;
        let after = console.detail(record.id).await[field].clone();
        if after != value {
            lost.push(format!("{field}: saved {value}, after the replay {after}"));
        }
        record.delete(&console).await;
    }
    assert!(lost.is_empty(), "LOST {lost:#?}");
}

/// A later reading finds no age and no window in the notice any more.
#[tokio::test]
async fn a_source_that_says_nothing_leaves_a_correction() {
    let console = Console::new().await;
    let mut record = Collected::new(&console, "값이 사라지는 지원").await;
    let id = record.id;
    let seen = console.detail(id).await;
    let end = json!("2098-06-30T14:59:59Z");
    let edit = json!({"max_age": 24, "application_end_at": end});
    let (status, saved) = console.save(id, &seen, edit).await;
    assert_eq!(status, 200, "{saved}");

    record.payload["supportConditions"] = json!({});
    record.payload["신청기한"] = json!("");
    record.replay(&console).await;
    let after = console.detail(id).await;
    assert_eq!(
        [
            &after["min_age"],
            &after["max_age"],
            &after["application_end_at"]
        ],
        [&Value::Null, &json!(24), &end],
        "{after}"
    );
    assert!(review_open(&console, id).await);
    record.delete(&console).await;
}

#[tokio::test]
async fn each_emptied_field_is_cleared() {
    let console = Console::new().await;
    let mut kept = vec![];
    for (field, value) in [
        ("application_start_at", "'2026-08-01'"),
        ("application_end_at", "'2026-08-31'"),
        ("benefit_amount_once", "10000"),
        ("min_age", "19"),
        ("max_age", "34"),
    ] {
        let id = console
            .insert(
                &format!("source_type, title, is_active, {field}"),
                &format!("'manual', '비우기', false, {value}"),
            )
            .await;
        let seen = console.detail(id).await;
        let (status, _) = console.save(id, &seen, json!({ field: null })).await;
        let after = console.detail(id).await[field].clone();
        if !after.is_null() {
            kept.push(format!("{field}: answer {status}, still {after}"));
        }
        console.delete(&[id]).await;
    }
    assert!(kept.is_empty(), "NOT CLEARED {kept:#?}");
}

#[tokio::test]
async fn an_old_tab_neither_overwrites_nor_republishes() {
    let console = Console::new().await;
    let mut wrong = vec![];
    let id = console
        .insert(
            "source_type, title, is_active",
            "'manual', '처음 제목', true",
        )
        .await;
    let tab = console.detail(id).await;
    let (status, _) = console.save(id, &tab, json!({"title": "동료 제목"})).await;
    assert_eq!(status, 200);
    let (status, _) = console.save(id, &tab, json!({"title": "내 제목"})).await;
    let title = console.detail(id).await["title"].clone();
    if title != "동료 제목" {
        wrong.push(format!("overwritten: answer {status}, title {title}"));
    }
    // Both operators see it public and press "hide".
    let (status, _) = console.publish(id, false, &tab).await;
    assert_eq!(status, 200);
    let (status, _) = console.publish(id, false, &tab).await;
    if console.detail(id).await["is_active"] != false {
        wrong.push(format!(
            "the second hide published it again: answer {status}"
        ));
    }
    console.delete(&[id]).await;
    assert!(wrong.is_empty(), "WRONG {wrong:#?}");
}

#[tokio::test]
async fn registering_accepts_each_empty_optional_field() {
    let console = Console::new().await;
    let mut refused = vec![];
    for field in [
        "summary",
        "provider_name",
        "official_url",
        "deadline_at",
        "application_end_at",
    ] {
        let (status, body) = console
            .send(
                reqwest::Method::POST,
                "",
                Some(json!({"program_type": "support", "title": "빈 칸 등록", "is_active": false, field: ""})),
            )
            .await;
        if status == 200 {
            console
                .delete(&[body["id"].as_str().unwrap().parse().unwrap()])
                .await;
        } else {
            refused.push(format!("{field}: answer {status} {body}"));
        }
    }
    assert!(refused.is_empty(), "REFUSED {refused:#?}");
}

#[tokio::test]
async fn a_merged_or_unchecked_corporate_row_stays_hidden() {
    let console = Console::new().await;
    let mut shown = vec![];
    let twin = console
        .insert(
            "source_type, title, is_active",
            "'manual', '공개된 혜택', true",
        )
        .await;
    let merged = console
        .insert(
            "source_type, title, is_active, retired_at, retirement_reason, normalized_payload",
            &format!("'manual', '합쳐진 혜택', false, now(), 'duplicate', '{{\"duplicate_of\": \"{twin}\"}}'"),
        )
        .await;
    let corporate = console
        .insert(
            "source_type, title, is_active",
            "'manual', '기업 혜택', false",
        )
        .await;
    sqlx::query("UPDATE programs SET program_type = 'corporate_benefit' WHERE id = $1")
        .bind(corporate)
        .execute(&console.pool)
        .await
        .unwrap();
    for (name, id) in [
        ("merged duplicate", merged),
        ("corporate, no checked source", corporate),
    ] {
        let (status, _) = console.publish(id, true, &console.detail(id).await).await;
        let active: bool = sqlx::query_scalar("SELECT is_active FROM programs WHERE id = $1")
            .bind(id)
            .fetch_one(&console.pool)
            .await
            .unwrap();
        if active {
            shown.push(format!("{name}: answer {status}, public"));
        }
    }
    console.delete(&[merged, corporate, twin]).await;
    assert!(shown.is_empty(), "PUBLISHED {shown:#?}");
}
