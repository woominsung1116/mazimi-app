//! 신청 이력 (`GET /api/v1/my/applications`): the card's programme facts and
//! hiding a record (`PUT /api/v1/my/applications/{id}/hidden`).
use super::*;

async fn insert_program(pool: &sqlx::PgPool, title: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,is_active,official_url,regions,application_end_at,submission_documents) VALUES($1,'housing','youth_center',$2,$3,'active',true,'https://provider.example.org/notice/9',ARRAY['busan','ulsan'],now() + interval '10 days',$4)")
        .bind(id)
        .bind(id.to_string())
        .bind(title)
        .bind("1. 신청서\n2. 통장 사본")
        .execute(pool)
        .await
        .unwrap();
    id
}

async fn list(client: &Client, base: &str, token: &str) -> Value {
    let response = client
        .get(format!("{base}/api/v1/my/applications"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

fn item(body: &Value, id: Uuid) -> Option<&Value> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["program_id"] == id.to_string())
}

async fn applying_count(client: &Client, base: &str, token: &str) -> i64 {
    let body: Value = client
        .get(format!("{base}/api/v1/dashboard"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    body["applying_count"].as_i64().unwrap()
}

async fn set_hidden(client: &Client, base: &str, token: &str, id: Uuid, body: Value) -> u16 {
    client
        .put(format!("{base}/api/v1/my/applications/{id}/hidden"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

async fn put_status(client: &Client, base: &str, token: &str, id: Uuid, status: &str) {
    let response = client
        .put(format!("{base}/api/v1/my/applications/{id}"))
        .bearer_auth(token)
        .json(&json!({ "status": status }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
}

/// Each card carries the catalogue's category, the detail page's region
/// line, deadline date and document names, and the current progress stage.
#[tokio::test]
async fn list_items_carry_the_detail_pages_programme_facts() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let (_, token, _) = create_test_user(&base).await;
    let id = insert_program(&pool, "신청 이력 카드 fixture").await;
    put_status(&client, &base, &token, id, "applying").await;

    let body = list(&client, &base, &token).await;
    let card = item(&body, id).expect("the record is listed");
    let detail: Value = client
        .get(format!("{base}/api/v1/programs/{id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(card["category"].is_string(), "{card}");
    assert_eq!(card["category"], detail["field_category"]);
    assert_eq!(card["region_label"], "부산 · 울산");
    assert!(card["deadline"].is_string(), "{card}");
    assert_eq!(card["deadline"], detail["deadline_date"]);
    let names: Vec<&Value> = detail["required_documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| &d["document_name"])
        .collect();
    assert_eq!(card["required_documents"], json!(names));
    assert_eq!(card["required_documents"], json!(["신청서", "통장 사본"]));
    let progress: Value = client
        .get(format!("{base}/api/v1/programs/{id}/progress"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let current = progress["stages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["state"] == "current")
        .unwrap();
    assert_eq!(card["stage_label"], current["label"]);

    // A benefit not open yet: the card has the detail page's opening date.
    sqlx::query("UPDATE programs SET application_start_at=now() + interval '3 days' WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let body = list(&client, &base, &token).await;
    let card = item(&body, id).expect("the record is listed");
    let detail: Value = client
        .get(format!("{base}/api/v1/programs/{id}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(card["application_start_at"].is_string(), "{card}");
    assert_eq!(card["application_start_at"], detail["application_start_at"]);
    assert_eq!(card["program_status"], "upcoming");

    // A record of a withheld source (금융 콘텐츠 운영 E안) shows none of the
    // programme's facts.
    let withheld = insert_program(&pool, "신청 이력 제외 fixture").await;
    put_status(&client, &base, &token, withheld, "interested").await;
    sqlx::query("UPDATE programs SET source_type='fss_financial' WHERE id=$1")
        .bind(withheld)
        .execute(&pool)
        .await
        .unwrap();
    let body = list(&client, &base, &token).await;
    let card = item(&body, withheld).unwrap();
    assert_eq!(card["withheld"], true);
    for key in [
        "category",
        "region_label",
        "deadline",
        "application_start_at",
        "program_status",
        "stage_label",
    ] {
        assert_eq!(card[key], Value::Null, "{key}");
    }
    assert_eq!(card["required_documents"], json!([]));
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(withheld)
        .execute(&pool)
        .await
        .ok();
}

/// A hidden record leaves the list, its total and the dashboard count; it
/// keeps its own record, comes back when shown again or on a new status,
/// and only the owner's existing record can be hidden.
#[tokio::test]
async fn hidden_records_leave_the_list_until_shown_or_updated() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap();
    let (_, token, _) = create_test_user(&base).await;
    let (_, other, _) = create_test_user(&base).await;
    let first = insert_program(&pool, "숨김 fixture 1").await;
    let second = insert_program(&pool, "숨김 fixture 2").await;
    put_status(&client, &base, &token, first, "applying").await;
    put_status(&client, &base, &token, second, "interested").await;
    assert_eq!(list(&client, &base, &token).await["total"], 2);
    assert_eq!(applying_count(&client, &base, &token).await, 1);

    assert_eq!(
        set_hidden(&client, &base, &token, first, json!({"hidden": true})).await,
        204
    );
    // Hiding twice keeps the first time.
    let hidden_at: Option<chrono::DateTime<Utc>> =
        sqlx::query_scalar("SELECT hidden_at FROM user_program_states WHERE program_id=$1")
            .bind(first)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(hidden_at.is_some());
    assert_eq!(
        set_hidden(&client, &base, &token, first, json!({"hidden": true})).await,
        204
    );
    let again: Option<chrono::DateTime<Utc>> =
        sqlx::query_scalar("SELECT hidden_at FROM user_program_states WHERE program_id=$1")
            .bind(first)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(again, hidden_at);
    let body = list(&client, &base, &token).await;
    assert_eq!(body["total"], 1);
    assert!(item(&body, first).is_none());
    assert!(item(&body, second).is_some());
    assert_eq!(applying_count(&client, &base, &token).await, 0);
    // The record itself stays readable.
    let single = client
        .get(format!("{base}/api/v1/my/applications/{first}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(single.status(), 200);

    // Shown again.
    assert_eq!(
        set_hidden(&client, &base, &token, first, json!({"hidden": false})).await,
        204
    );
    assert_eq!(list(&client, &base, &token).await["total"], 2);
    assert_eq!(applying_count(&client, &base, &token).await, 1);

    // A new status (either status route) shows it again.
    assert_eq!(
        set_hidden(&client, &base, &token, first, json!({"hidden": true})).await,
        204
    );
    put_status(&client, &base, &token, first, "applied").await;
    let body = list(&client, &base, &token).await;
    assert_eq!(item(&body, first).unwrap()["current_status"], "applied");
    assert_eq!(
        set_hidden(&client, &base, &token, second, json!({"hidden": true})).await,
        204
    );
    let response = client
        .post(format!("{base}/api/v1/programs/{second}/state"))
        .bearer_auth(&token)
        .json(&json!({ "state": "planning" }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(list(&client, &base, &token).await["total"], 2);

    // Only the owner's existing record; a body must say true or false.
    assert_eq!(
        set_hidden(&client, &base, &other, first, json!({"hidden": true})).await,
        404
    );
    assert_eq!(
        set_hidden(
            &client,
            &base,
            &token,
            Uuid::new_v4(),
            json!({"hidden": true})
        )
        .await,
        404
    );
    assert!((400..500)
        .contains(&set_hidden(&client, &base, &token, first, json!({"hidden": "yes"})).await));
    let anonymous = client
        .put(format!("{base}/api/v1/my/applications/{first}/hidden"))
        .json(&json!({"hidden": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    assert_eq!(list(&client, &base, &token).await["total"], 2);
}
