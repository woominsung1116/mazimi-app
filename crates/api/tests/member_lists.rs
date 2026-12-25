//! Members with the same filters share the rows their lists choose from
//! (`services::candidates`) and nothing else: what their answers hide, their
//! own copy of a programme and the order are theirs, at the same moment.
//! Its own binary: the other suites keep nothing.

use serde_json::{json, Value};
use sqlx::PgPool;
use std::time::Duration;
use uuid::Uuid;

const JWT_SECRET: &str = "test-jwt-secret-for-integration-tests";

struct Rows {
    pool: PgPool,
    tag: String,
}

impl Rows {
    /// A policy named `name`; `verdict` as the stored one.
    async fn insert(&self, name: &str, days: i32, verdict: &str) -> Uuid {
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,provider_kind,
                 program_status,is_active,regions,region_districts,deadline_at,
                 application_start_at,raw_payload)
             VALUES('policy','manual',$1,$2,$3,'active',true,'{busan}','{}',
                 now()+make_interval(days => $4),now()-interval '1 day','{}'::jsonb)
             RETURNING id",
        )
        .bind(format!("{}-{name}", self.tag))
        .bind(format!("{name} {}", self.tag))
        .bind(&self.tag)
        .bind(days)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        let target = (verdict != "fit").then_some("disability");
        sqlx::query(
            "INSERT INTO program_youth_fit(program_id,verdict,target,rule,classifier_version,input_hash)
             VALUES($1,$2,$3,'none','test',repeat('0',64))
             ON CONFLICT (program_id) DO UPDATE SET verdict=$2, target=$3",
        )
        .bind(id)
        .bind(verdict)
        .bind(target)
        .execute(&self.pool)
        .await
        .unwrap();
        id
    }

    async fn user(&self, name: &str, role: &str, has_disability: Option<bool>) -> (Uuid, String) {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO users(id,auth_provider,auth_provider_id,role) VALUES($1,'kakao',$2,$3)",
        )
        .bind(id)
        .bind(format!("{}-{name}", self.tag))
        .bind(role)
        .execute(&self.pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO user_profiles(user_id,birth_year,region_code,has_disability_answer)
             VALUES($1,2001,'busan',$2)
             ON CONFLICT (user_id) DO UPDATE
                 SET birth_year=2001, region_code='busan', has_disability_answer=$2",
        )
        .bind(id)
        .bind(has_disability)
        .execute(&self.pool)
        .await
        .unwrap();
        (id, api::auth::create_token(id, role, JWT_SECRET).unwrap())
    }
}

#[tokio::test]
async fn two_members_ask_the_same_at_once_and_each_gets_their_own_list() {
    std::env::set_var("RECOMMENDATION_CACHE_CHECK_SECS", "1");
    let url = std::env::var("DATABASE_URL").expect("isolated test database required");
    let pool = PgPool::connect(&url).await.unwrap();
    api::MIGRATOR.run(&pool).await.unwrap();
    let rows = Rows {
        pool: pool.clone(),
        tag: format!("member{}", Uuid::new_v4().simple()),
    };
    let first = rows.insert("첫째", 5, "fit").await;
    let copy = rows.insert("사본", 9, "fit").await;
    let other = rows.insert("다른 사본", 10, "fit").await;
    let reserved = rows.insert("장애인", 20, "disability_only").await;
    sqlx::query("INSERT INTO program_copies(program_id,programme) VALUES($1,$1),($2,$1)")
        .bind(copy)
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    let (_, no) = rows.user("no", "user", Some(false)).await;
    let (yes_id, yes) = rows.user("yes", "user", Some(true)).await;
    let (_, admin) = rows.user("admin", "admin", None).await;
    sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
        .bind(yes_id)
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();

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
    let list = |token: &str, more: &str| {
        let request = client
            .get(format!(
                "{base}/api/v1/programs?provider_kind={}{more}",
                rows.tag
            ))
            .bearer_auth(token);
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 200);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body: Value = response.json().await.unwrap();
            let ids: Vec<Uuid> = body["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["id"].as_str().unwrap().parse().unwrap())
                .collect();
            (ids, body["total"].as_u64().unwrap())
        }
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

    // Together and in turn, before and after the rows are kept.
    for _ in 0..3 {
        let (no_list, yes_list) = tokio::join!(list(&no, ""), list(&yes, ""));
        assert_eq!(no_list, (vec![first, copy], 2));
        assert_eq!(yes_list.1, 3);
        assert!(yes_list.0.contains(&reserved), "their own answer shows it");
        assert!(yes_list.0.contains(&other), "their own copy stands for it");
        assert!(!yes_list.0.contains(&copy));
        let page = list(&no, "&per_page=1&page=2").await;
        assert_eq!(page, (vec![copy], 2));
        assert_eq!(list(&no, "&page=9").await, (vec![], 2));
    }

    // Searches that hang hold every turn; a page from the kept rows needs none.
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE program_search_text IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let searches: Vec<_> = (0..5)
        .map(|n| {
            let search = client
                .get(format!("{base}/api/v1/programs?q=정책{n}"))
                .bearer_auth(if n % 2 == 0 { &no } else { &yes });
            tokio::spawn(search.send())
        })
        .collect();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let page = tokio::time::timeout(Duration::from_secs(3), list(&no, "")).await;
    assert_eq!(page.expect("a kept page waits for no turn").1, 2);
    assert!(searches.iter().all(|search| !search.is_finished()));
    lock.rollback().await.unwrap();
    for search in searches {
        assert_eq!(search.await.unwrap().unwrap().status(), 200);
    }

    // The rows are kept: a new one comes within the minute.
    rows.insert("새 정책", 30, "fit").await;
    assert_eq!(list(&no, "").await.1, 2);
    // An answer or a bookmark of the member acts at once.
    sqlx::query("DELETE FROM user_bookmarks WHERE user_id=$1")
        .bind(yes_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE user_profiles SET has_disability_answer=false WHERE user_id=$1")
        .bind(yes_id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(list(&yes, "").await, (vec![first, copy], 2));

    // Withdrawn behind the server's back: no list shows it again.
    sqlx::query("UPDATE programs SET is_active=false WHERE id=$1")
        .bind(copy)
        .execute(&pool)
        .await
        .unwrap();
    let (ids, _) = list(&no, "").await;
    assert!(ids.contains(&first) && ids.contains(&other) && !ids.contains(&copy));
    // An operator hides a row.
    let publish = client
        .post(format!("{base}/api/v1/admin/programs/{first}/publish"))
        .bearer_auth(&admin)
        .json(&json!({ "is_active": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(publish.status(), 200, "{}", publish.text().await.unwrap());
    let (no_list, yes_list) = tokio::join!(list(&no, ""), list(&yes, ""));
    assert!(!no_list.0.contains(&first) && !yes_list.0.contains(&first));

    sqlx::query("DELETE FROM programs WHERE source_id LIKE $1 || '%'")
        .bind(&rows.tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE auth_provider_id LIKE $1 || '%'")
        .bind(&rows.tag)
        .execute(&pool)
        .await
        .unwrap();
}
