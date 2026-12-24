//! What an operator corrects in the console stays corrected: over a replay
//! of the stored notice, over a colleague's older tab and over a merge.

use super::*;

struct Console {
    base: String,
    token: String,
    pool: sqlx::PgPool,
}

impl Console {
    async fn new() -> Self {
        let base = start_test_server().await;
        let (_, token) = create_test_admin(&base).await;
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&DATABASE_URL)
            .await
            .unwrap();
        Self { base, token, pool }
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
        mazimi_worker::pipeline::renormalize_stored_snapshots(
            &console.pool,
            Some("gov_benefits"),
            1,
        )
        .await
        .unwrap();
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
    assert!(title["corrected_by"].is_string() || title["corrected_by"].is_null());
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
    let actions: Vec<(&str, &str)> = agreed["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| Some((c["action"].as_str()?, c["field"].as_str()?)))
        .collect();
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
        assert_eq!(
            (status, &saved[field]),
            (200, &Value::Null),
            "{field}: {saved}"
        );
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
