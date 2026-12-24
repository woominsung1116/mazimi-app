//! The lists as production serves them: from the last catalogue snapshot,
//! checked behind the requests. The other API tests read the catalogue in
//! every request (`RECOMMENDATION_CACHE_CHECK_SECS=0`), and the setting is
//! read once per process, so this path has a test binary of its own.

use reqwest::Client;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use std::time::{Duration, Instant};
use uuid::Uuid;

const SECRET: &str = "catalogue-snapshot-test-secret";

fn token(user: Uuid) -> String {
    let now = chrono::Utc::now().timestamp();
    jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        &json!({"sub": user, "role": "user", "token_type": "access", "iat": now, "exp": now + 600}),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

#[tokio::test]
async fn a_ready_server_gates_a_members_list_and_follows_the_catalogue() {
    std::env::set_var("RECOMMENDATION_CACHE_CHECK_SECS", "1");
    let url = std::env::var("TEST_DATABASE_URL")
        .or_else(|_| std::env::var("DATABASE_URL"))
        .expect("a test database");
    let pool = PgPoolOptions::new()
        .max_connections(5)
        .connect(&url)
        .await
        .unwrap();
    sqlx::migrate!("../../infra/migrations")
        .run(&pool)
        .await
        .unwrap();

    let tag = format!("snap{}", &Uuid::new_v4().simple().to_string()[..10]);
    let user = Uuid::new_v4();
    sqlx::query("INSERT INTO users(id,auth_provider,auth_provider_id) VALUES($1,'kakao',$2)")
        .bind(user)
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_profiles(user_id,nickname,birth_year,region_code,military_status) VALUES($1,'t',2000,'seoul','none')")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let brand: Uuid = sqlx::query_scalar("INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id")
        .bind(&tag)
        .fetch_one(&pool)
        .await
        .unwrap();
    let mut rows = Vec::new();
    for title in ["제대군인 주택우선공급", "주거비 지원"] {
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,regions,raw_payload,provider_kind,browse_category,is_active)
             VALUES(gen_random_uuid(),'corporate_benefit','gov_benefits',gen_random_uuid()::text,$1,'active',ARRAY[]::text[],$2,'corporate','food',true) RETURNING id",
        )
        .bind(format!("{title} {tag}"))
        .bind(json!({"지원대상": title, "사용자구분": "개인"}))
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO program_brands(program_id,brand_id,relationship_type,is_primary) VALUES($1,$2,'redeemable_at',true)")
            .bind(id)
            .bind(brand)
            .execute(&pool)
            .await
            .unwrap();
        rows.push(id);
    }
    let (reserved, general) = (rows[0], rows[1]);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = api::build_app(pool.clone(), SECRET.to_owned());
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let client = Client::new();
    let listed = || async {
        let body: Value = client
            .get(format!("{base}/api/v1/programs?brand_id={brand}"))
            .bearer_auth(token(user))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        body["items"]
            .as_array()
            .unwrap_or_else(|| panic!("{body}"))
            .iter()
            .map(|item| item["id"].as_str().unwrap().parse::<Uuid>().unwrap())
            .collect::<Vec<_>>()
    };

    // Before it is ready the member's answer already counts.
    assert_eq!(listed().await, [general]);
    let started = Instant::now();
    loop {
        let ready = client.get(format!("{base}/ready")).send().await.unwrap();
        if ready.status() == 200 {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(50), "never ready");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(listed().await, [general]);

    // A corrected title: the list follows without waiting for a request to
    // read the catalogue itself.
    sqlx::query("UPDATE programs SET title=$2, raw_payload=$3 WHERE id=$1")
        .bind(reserved)
        .bind(format!("이사비 지원 {tag}"))
        .bind(json!({"지원대상": "무주택 세대구성원", "사용자구분": "개인"}))
        .execute(&pool)
        .await
        .unwrap();
    let changed = Instant::now();
    while listed().await.len() != 2 {
        assert!(changed.elapsed() < Duration::from_secs(30), "not followed");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    for sql in [
        "DELETE FROM programs WHERE title LIKE '%' || $1",
        "DELETE FROM brands WHERE name = $1",
        "DELETE FROM users WHERE auth_provider_id = $1",
    ] {
        sqlx::query(sql).bind(&tag).execute(&pool).await.unwrap();
    }
}
