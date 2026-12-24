//! Guests' lists are kept for a minute (`services::public_cache`): computed
//! once, never past a closing, never after an admin correction, and never
//! for a signed-in viewer. Its own binary: the other suites insert rows and
//! list them at once (`RECOMMENDATION_CACHE_CHECK_SECS=0` keeps nothing).

use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::Duration;
use uuid::Uuid;

const JWT_SECRET: &str = "test-jwt-secret-for-integration-tests";

async fn insert(pool: &PgPool, tag: &str, name: &str, closes_in_secs: f64) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,
             regions,region_districts,deadline_at,application_start_at,raw_payload)
         VALUES('policy','manual',$1,$2,'active',true,'{busan}','{}',
             now()+make_interval(secs => $3),now()-interval '1 day','{}'::jsonb)
         RETURNING id",
    )
    .bind(format!("{tag}-{name}"))
    .bind(format!("{name} {tag}"))
    .bind(closes_in_secs)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn user(pool: &PgPool, tag: &str, role: &str) -> (Uuid, String) {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO users(id,auth_provider,auth_provider_id,role) VALUES($1,'kakao',$2,$3)",
    )
    .bind(id)
    .bind(format!("{tag}-{role}"))
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
    (id, api::auth::create_token(id, role, JWT_SECRET).unwrap())
}

#[tokio::test]
async fn guests_share_an_answer_until_it_may_be_wrong_and_members_never_do() {
    std::env::set_var("RECOMMENDATION_CACHE_CHECK_SECS", "1");
    let url = std::env::var("DATABASE_URL").expect("isolated test database required");
    let pool = PgPool::connect(&url).await.unwrap();
    api::MIGRATOR.run(&pool).await.unwrap();
    let tag = format!("guest{}", Uuid::new_v4().simple());
    let first = insert(&pool, &tag, "첫째", 40.0 * 86_400.0).await;
    let (_, member) = user(&pool, &tag, "user").await;
    let (_, admin) = user(&pool, &tag, "admin").await;

    let app = api::build_app_with_env(
        PgPool::connect(&url).await.unwrap(),
        JWT_SECRET.into(),
        "local".into(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let client = reqwest::Client::new();
    let get = |path: String, token: Option<&str>| {
        let mut request = client.get(format!("{base}/api/v1/{path}"));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 200);
            assert_eq!(response.headers()["content-type"], "application/json");
            assert_eq!(response.headers()["vary"], "Authorization");
            response.json::<Value>().await.unwrap()
        }
    };
    let list = |token| {
        let answer = get(format!("programs?q={tag}"), token);
        async move {
            let mut ids: Vec<Uuid> = answer.await["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["id"].as_str().unwrap().parse().unwrap())
                .collect();
            ids.sort();
            ids
        }
    };
    let sorted = |ids: &[Uuid]| {
        let mut ids = ids.to_vec();
        ids.sort();
        ids
    };
    // Nothing is kept before the first catalogue snapshot.
    for _ in 0..60 {
        let ready = client
            .post(format!("{base}/api/v1/recommend/preview"))
            .json(&json!({"birth_year": 2001, "region_code": "busan"}))
            .send()
            .await
            .unwrap();
        if ready.status() == 200 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }

    // Eight guests at once: one reads the database.
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE program_copies IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let guests: Vec<_> = (0..8).map(|_| tokio::spawn(list(None))).collect();
    tokio::time::sleep(Duration::from_millis(700)).await;
    let reading: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database()
          AND wait_event_type = 'Lock' AND query LIKE 'WITH matched AS%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reading, 1);
    lock.rollback().await.unwrap();
    for guest in guests {
        assert_eq!(guest.await.unwrap(), [first]);
    }

    // A new row: a member sees it at once, a guest within the minute.
    let closing = insert(&pool, &tag, "마감", 9.0).await;
    assert_eq!(list(None).await, [first]);
    assert_eq!(list(Some(&member)).await, sorted(&[first, closing]));
    // Other filters are another answer.
    let counts = get("programs/corporate-categories".into(), None).await;
    assert!(counts["total"].is_number());
    let one = get(format!("programs?q={tag}&per_page=1"), None).await;
    assert_eq!(
        (one["total"].as_i64(), one["has_next"].as_bool()),
        (Some(2), Some(true))
    );

    // An admin withdraws the first row: the next guest does not get it.
    let publish = client
        .post(format!("{base}/api/v1/admin/programs/{first}/publish"))
        .bearer_auth(&admin)
        .json(&json!({ "is_active": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(publish.status(), 200, "{}", publish.text().await.unwrap());
    let known = list(None).await;
    assert!(!known.contains(&first));

    // The next closing ends an answer: the snapshot knows the row by now.
    tokio::time::sleep(Duration::from_secs(3)).await;
    list(None).await;
    let open = get(format!("programs?q={tag}&status=open"), None).await;
    assert_eq!(open["total"], 1);
    tokio::time::sleep(Duration::from_secs(7)).await;
    let open = get(format!("programs?q={tag}&status=open"), None).await;
    assert_eq!(open["total"], 0, "closed a moment ago");

    sqlx::query("DELETE FROM programs WHERE source_id LIKE $1 || '%'")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE auth_provider_id LIKE $1 || '%'")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
}
