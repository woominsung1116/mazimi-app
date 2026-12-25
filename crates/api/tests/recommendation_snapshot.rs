//! Recommendations while the catalogue check is slow, stuck or failing: a
//! request is answered from the last snapshot and never waits, and what the
//! snapshot does not know yet (a closed or withdrawn row, a changed profile)
//! still holds at once. Its own binary: the other suites check the catalogue
//! in every request (`RECOMMENDATION_CACHE_CHECK_SECS=0`).

use serde_json::Value;
use sqlx::PgPool;
use std::time::{Duration, Instant};
use uuid::Uuid;

const JWT_SECRET: &str = "test-jwt-secret-for-integration-tests";

/// Longer than any answer from memory, far shorter than the blocked check.
const AT_ONCE: Duration = Duration::from_secs(2);

struct Api {
    base: String,
    token: String,
}

impl Api {
    async fn list(&self) -> (u16, Vec<Uuid>, Option<String>) {
        self.list_within(AT_ONCE).await
    }

    async fn list_within(&self, limit: Duration) -> (u16, Vec<Uuid>, Option<String>) {
        let started = Instant::now();
        let response = reqwest::Client::new()
            .get(format!(
                "{}/api/v1/recommendations?scope=all&limit=500",
                self.base
            ))
            .bearer_auth(&self.token)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .expect("an answer, not a hang");
        assert!(started.elapsed() < limit, "waited {:?}", started.elapsed());
        let status = response.status().as_u16();
        let retry = response
            .headers()
            .get("retry-after")
            .map(|v| v.to_str().unwrap().to_owned());
        let body: Value = response.json().await.unwrap();
        let ids = body["items"].as_array().map_or_else(Vec::new, |items| {
            items
                .iter()
                .map(|i| i["program_id"].as_str().unwrap().parse().unwrap())
                .collect()
        });
        (status, ids, retry)
    }

    async fn evidence_of(&self, id: Uuid) -> String {
        let list: Value = reqwest::Client::new()
            .get(format!(
                "{}/api/v1/recommendations?scope=all&limit=500",
                self.base
            ))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let item = list["items"].as_array().unwrap().iter();
        let item = item.into_iter().find(|i| i["program_id"] == id.to_string());
        item.map_or_else(String::new, |i| i["evidence"].to_string())
    }

    async fn shows(&self, id: Uuid) -> bool {
        let (status, ids, _) = self.list().await;
        assert_eq!(status, 200);
        ids.contains(&id)
    }

    async fn eventually_shows(&self, id: Uuid) {
        for _ in 0..60 {
            if self.list().await.1.contains(&id) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        panic!("the background check never brought {id}");
    }
}

async fn insert(pool: &PgPool, tag: &str, name: &str, closes_in_secs: i32) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,
             regions,region_districts,deadline_at,application_start_at,raw_payload)
         VALUES('policy','gov_benefits',$1,$2,'active',true,'{busan}','{}',
             now()+make_interval(secs => $3),now()-interval '1 day',
             '{\"지원대상\": \"청년\", \"사용자구분\": \"개인\"}'::jsonb)
         RETURNING id",
    )
    .bind(format!("{tag}-{name}"))
    .bind(format!("청년 {name} {tag}"))
    .bind(closes_in_secs as f64)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn a_request_never_waits_for_the_catalogue_check_and_never_shows_a_closed_row() {
    std::env::set_var("RECOMMENDATION_CACHE_CHECK_SECS", "1");
    std::env::set_var("RECOMMENDATION_CACHE_MAX_AGE_SECS", "3");
    let url = std::env::var("DATABASE_URL").expect("isolated test database required");
    let pool = PgPool::connect(&url).await.unwrap();
    api::MIGRATOR.run(&pool).await.unwrap();

    let tag = format!("snapshot-{}", Uuid::new_v4().simple());
    let user = Uuid::new_v4();
    sqlx::query("INSERT INTO users(id,auth_provider,auth_provider_id) VALUES($1,'kakao',$2)")
        .bind(user)
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO user_profiles(user_id,birth_year,region_code,enrollment_status,employment_status)
         VALUES($1,2001,'busan','graduated','unemployed')",
    )
    .bind(user)
    .execute(&pool)
    .await
    .unwrap();
    let stays = insert(&pool, &tag, "유지", 40 * 86_400).await;
    // Its age limit is evidence with the time of the last sync.
    sqlx::query(
        "UPDATE programs SET source_type = 'youth_center', min_age = 19, max_age = 34,
             raw_payload = '{\"sprtTrgtMinAge\": \"19\", \"sprtTrgtMaxAge\": \"34\"}'
         WHERE id = $1",
    )
    .bind(stays)
    .execute(&pool)
    .await
    .unwrap();
    let withdrawn = insert(&pool, &tag, "철회", 40 * 86_400).await;

    // The check cannot run: nothing else a request reads is locked.
    let block = || async {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("LOCK TABLE program_youth_fit IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await
            .unwrap();
        tx
    };
    let blocked = block().await;
    let app = api::build_app_with_env(
        PgPool::connect(&url).await.unwrap(),
        JWT_SECRET.into(),
        "production".into(),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        base: format!("http://{}", listener.local_addr().unwrap()),
        token: api::auth::create_token(user, "user", JWT_SECRET).unwrap(),
    };
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });

    // At start, before the first snapshot: a list waits a few seconds for it
    // and is then refused.
    let few = Duration::from_secs(8);
    let (status, _, retry) = api.list_within(few).await;
    assert_eq!((status, retry.as_deref()), (503, Some("2")));
    let come = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        blocked.rollback().await.unwrap();
    };
    let ((status, ids, _), ()) = tokio::join!(api.list_within(few), come);
    assert_eq!(status, 200, "it came while the request waited");
    assert!(ids.contains(&stays));
    api.eventually_shows(stays).await;
    assert!(api.shows(withdrawn).await);
    let closing = insert(&pool, &tag, "마감", 12).await;
    let closes = Instant::now() + Duration::from_secs(12);
    api.eventually_shows(closing).await;

    // A check is due and stuck.
    let blocked = block().await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(api.shows(stays).await);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(api.shows(withdrawn).await);
    // Withdrawn by its source: gone from the next answer.
    sqlx::query("UPDATE programs SET is_active = false WHERE id = $1")
        .bind(withdrawn)
        .execute(&pool)
        .await
        .unwrap();
    assert!(!api.shows(withdrawn).await, "a withdrawn row is not shown");
    // Its deadline passes.
    tokio::time::sleep_until((closes + Duration::from_millis(200)).into()).await;
    let (_, ids, _) = api.list().await;
    assert!(!ids.contains(&closing), "a closed row is not shown");
    assert!(ids.contains(&stays));
    // The member moves: the list follows at once.
    sqlx::query("UPDATE user_profiles SET region_code = 'seoul' WHERE user_id = $1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    assert!(!api.shows(stays).await, "the old region's row");
    sqlx::query("UPDATE user_profiles SET region_code = 'busan' WHERE user_id = $1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    assert!(api.shows(stays).await);

    // Checks that fail: the last snapshot stays, and the next good one counts.
    let fresh = insert(&pool, &tag, "신규", 40 * 86_400).await;
    let mut ended = false;
    for _ in 0..3 {
        let stopped: Vec<bool> = sqlx::query_scalar(
            "SELECT pg_terminate_backend(pid) FROM pg_stat_activity
             WHERE datname = current_database() AND pid <> pg_backend_pid()
               AND wait_event_type = 'Lock' AND query LIKE 'WITH cat AS%'",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        ended |= !stopped.is_empty();
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert!(api.shows(stays).await);
    }
    assert!(ended, "a check was running");
    blocked.rollback().await.unwrap();
    api.eventually_shows(fresh).await;

    // What the check does not compare is read again when it is old, though
    // the row itself is not.
    let synced = "2026-01-02T03:04:05Z";
    sqlx::query("UPDATE programs SET last_synced_at = $2::timestamptz WHERE id = $1")
        .bind(stays)
        .bind(synced)
        .execute(&pool)
        .await
        .unwrap();
    let started = Instant::now();
    while !api.evidence_of(stays).await.contains(synced) {
        assert!(started.elapsed() < Duration::from_secs(8), "old evidence");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    sqlx::query("DELETE FROM programs WHERE source_id LIKE $1 || '%'")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
}
