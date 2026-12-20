//! Behaviour events: member intake by token only (pseudonym, dedupe by
//! event_id, batch limit, refused types), non-member counts without
//! identifiers, server-truth events from triggers, account deletion, and the
//! admin summary (403 for members, small cells as "<5").
use super::*;

const COLLECTING_SINCE: &str = "2026-01-01T00:00:00Z";

/// Connections on which the triggers record from `from` on (migration
/// 20261209950001's connection setting), so no test depends on today's date.
async fn pool_from(from: chrono::DateTime<Utc>, max: u32) -> sqlx::PgPool {
    let options = DATABASE_URL
        .parse::<sqlx::postgres::PgConnectOptions>()
        .unwrap()
        .options([("mazimi.behavior_events_from", from.to_rfc3339())]);
    PgPoolOptions::new()
        .max_connections(max)
        .connect_with(options)
        .await
        .unwrap()
}

/// A server collecting since 2026-01-01 (see `events_wait_for_the_start`).
async fn collecting_server() -> String {
    events_server(COLLECTING_SINCE.parse().unwrap()).await
}

async fn events_server(from: chrono::DateTime<Utc>) -> String {
    let pool = pool_from(from, 5).await;
    migrate_once().await;
    serve_test_app(api::build_app_with_policy_dates(
        pool,
        JWT_SECRET.to_string(),
        "local".to_string(),
        api::PolicyDates {
            behavior_events_from: from,
            ..api::PolicyDates::current()
        },
    ))
    .await
}

/// `create_test_user`, signed up on a collecting connection so the signup
/// trigger records.
async fn member(base: &str) -> (Uuid, String, String) {
    let _ = base;
    member_on(&db().await).await
}

/// A member signed up on `pool`: its trigger start applies to the signup.
async fn member_on(pool: &sqlx::PgPool) -> (Uuid, String, String) {
    let user: Uuid = sqlx::query_scalar(
        "INSERT INTO users (auth_provider, auth_provider_id, role) VALUES ('test', $1, 'user') RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO user_profiles (user_id, birth_year, region_code) VALUES ($1, 2000, 'busan')",
    )
    .bind(user)
    .execute(pool)
    .await
    .unwrap();
    let token = api::auth::create_token(user, "user", JWT_SECRET).unwrap();
    (user, token, String::new())
}

async fn db() -> sqlx::PgPool {
    pool_from(COLLECTING_SINCE.parse().unwrap(), 2).await
}

fn event(event_type: &str) -> Value {
    json!({
        "event_id": Uuid::new_v4(),
        "event_type": event_type,
        "occurred_at": Utc::now().to_rfc3339(),
    })
}

async fn post(client: &Client, url: &str, token: Option<&str>, body: &Value) -> (u16, Value) {
    let mut request = client.post(url).json(body);
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

async fn pseudo_of(pool: &sqlx::PgPool, user: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT pseudo_id FROM behavior_pseudonyms WHERE user_id=$1")
        .bind(user)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn events_of(pool: &sqlx::PgPool, user: Uuid) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT e.event_type FROM behavior_events e
         JOIN behavior_pseudonyms p USING (pseudo_id)
         WHERE p.user_id=$1 ORDER BY e.received_at, e.event_type",
    )
    .bind(user)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn member_events_are_token_scoped_pseudonymous_and_deduplicated() {
    let base = collecting_server().await;
    let pool = db().await;
    let client = Client::new();
    let url = format!("{base}/api/v1/events");
    let (user, token, _) = member(&base).await;
    let (other, other_token, _) = member(&base).await;

    let opened = event("app_open");
    let mut viewed = event("detail_view");
    viewed["source"] = json!("home");
    viewed["program_id"] = json!(Uuid::new_v4()); // unknown programme: kept as NULL
    let batch = json!({ "events": [opened, viewed] });

    assert_eq!(post(&client, &url, None, &batch).await.0, 401);
    // A user id in the body is refused, never honoured.
    let mut with_user = batch.clone();
    with_user["user_id"] = json!(other);
    assert!(post(&client, &url, Some(&token), &with_user).await.0 >= 400);
    let mut event_with_user = event("app_open");
    event_with_user["user_id"] = json!(other);
    assert!(
        post(
            &client,
            &url,
            Some(&token),
            &json!({ "events": [event_with_user] })
        )
        .await
        .0 >= 400
    );

    let (status, body) = post(&client, &url, Some(&token), &batch).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["accepted"], 2);
    // The retry of the same batch stores nothing new.
    let (status, body) = post(&client, &url, Some(&token), &batch).await;
    assert_eq!(
        (status, body["accepted"].clone(), body["duplicates"].clone()),
        (200, json!(0), json!(2))
    );
    // Another member replaying the same ids cannot move them to their account.
    let (status, body) = post(&client, &url, Some(&other_token), &batch).await;
    assert_eq!((status, body["accepted"].clone()), (200, json!(0)));

    let pseudo = pseudo_of(&pool, user).await;
    assert_ne!(pseudo, user, "the pseudonym is not the member id");
    let stored: Vec<(Uuid, Option<Uuid>, Option<String>)> = sqlx::query_as(
        "SELECT pseudo_id, program_id, source FROM behavior_events WHERE event_id = ANY($1) ORDER BY event_type",
    )
    .bind(vec![
        Uuid::parse_str(batch["events"][0]["event_id"].as_str().unwrap()).unwrap(),
        Uuid::parse_str(batch["events"][1]["event_id"].as_str().unwrap()).unwrap(),
    ])
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        stored,
        vec![(pseudo, None, None), (pseudo, None, Some("home".into()))]
    );
    // signup (trigger, at account creation) plus the two sent.
    assert_eq!(events_of(&pool, user).await.len(), 3);
    assert_eq!(events_of(&pool, other).await, vec!["signup".to_string()]);

    for (name, bad) in [
        (
            "unknown type",
            json!({ "events": [event("screen_impression")] }),
        ),
        ("server-only type", json!({ "events": [event("save")] })),
        (
            "self-report from the app",
            json!({ "events": [event("self_reported_applied")] }),
        ),
        (
            "reserved type",
            json!({ "events": [event("brand_favorite")] }),
        ),
        ("empty batch", json!({ "events": [] })),
        (
            "over 50",
            json!({ "events": (0..51).map(|_| event("app_open")).collect::<Vec<_>>() }),
        ),
        ("bad source", {
            let mut e = event("detail_view");
            e["source"] = json!("feed");
            json!({ "events": [e] })
        }),
        ("unknown attr key", {
            let mut e = event("search");
            e["attrs"] = json!({ "query": "rent" });
            json!({ "events": [e] })
        }),
    ] {
        let (status, _) = post(&client, &url, Some(&token), &bad).await;
        assert!(
            status == 400 || status == 422,
            "{name}: expected 400/422, got {status}"
        );
    }
    assert_eq!(
        events_of(&pool, user).await.len(),
        3,
        "refused batches store nothing"
    );

    // A stale event and a malformed programme id are skipped; the rest of
    // the batch is stored. Free text in a filter is stored as `other`.
    let mut stale = event("app_open");
    stale["occurred_at"] = json!((Utc::now() - Duration::days(8)).to_rfc3339());
    let mut bad_program = event("detail_view");
    bad_program["program_id"] = json!("not-a-uuid");
    let mut search = event("search_failed");
    let search_id = search["event_id"].clone();
    search["attrs"] = json!({ "category": "청년 월세 지원", "purpose": "kim_minsu", "provider": "policy", "result_bucket": "0" });
    let (status, body) = post(
        &client,
        &url,
        Some(&token),
        &json!({ "events": [stale, bad_program, search] }),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        (body["accepted"].clone(), body["skipped"].clone()),
        (json!(1), json!(2))
    );
    let attrs: Value = sqlx::query_scalar("SELECT attrs FROM behavior_events WHERE event_id=$1")
        .bind(Uuid::parse_str(search_id.as_str().unwrap()).unwrap())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        attrs,
        json!({ "category": "other", "provider": "policy", "purpose": "other", "result_bucket": "0" })
    );
}

#[tokio::test]
async fn member_hourly_cap_answers_429() {
    let base = collecting_server().await;
    let pool = db().await;
    let client = Client::new();
    let (user, token, _) = member(&base).await;
    let pseudo: Uuid = sqlx::query_scalar("SELECT behavior_pseudo_id($1)")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO behavior_events (event_id, pseudo_id, event_type, occurred_at)
         SELECT gen_random_uuid(), $1, 'app_open', now() FROM generate_series(1, 600)",
    )
    .bind(pseudo)
    .execute(&pool)
    .await
    .unwrap();
    let (status, _) = post(
        &client,
        &format!("{base}/api/v1/events"),
        Some(&token),
        &json!({ "events": [event("app_open")] }),
    )
    .await;
    assert_eq!(status, 429);
}

#[tokio::test]
async fn anonymous_events_only_count_and_are_deduplicated() {
    let base = collecting_server().await;
    let pool = db().await;
    let client = Client::new();
    let url = format!("{base}/api/v1/events/anonymous");
    let mut failed = event("search_failed");
    failed["attrs"] = json!({ "purpose": "food", "result_bucket": "0" });
    let mut again = event("search_failed");
    again["attrs"] = failed["attrs"].clone();
    // This test's own event ids: sibling tests write member events at the
    // same time, so only these rows are counted.
    let sent: Vec<Uuid> = [&failed, &again]
        .iter()
        .map(|e| Uuid::parse_str(e["event_id"].as_str().unwrap()).unwrap())
        .collect();
    let batch = json!({ "events": [failed, again] });
    let food = "SELECT COALESCE(sum(events), 0)::bigint, bool_and(users IS NULL) FROM behavior_daily_counts
         WHERE audience='anonymous' AND event_type='search_failed' AND dimension='food'";
    let (counted_before, _): (i64, Option<bool>) =
        sqlx::query_as(food).fetch_one(&pool).await.unwrap();

    let (status, body) = post(&client, &url, None, &batch).await;
    assert_eq!(
        (status, body["accepted"].clone()),
        (200, json!(2)),
        "{body}"
    );
    let (status, body) = post(&client, &url, None, &batch).await;
    assert_eq!(
        (status, body["accepted"].clone()),
        (200, json!(0)),
        "a retry is not counted twice"
    );
    let counted: (i64, Option<bool>) = sqlx::query_as(food).fetch_one(&pool).await.unwrap();
    assert_eq!(
        counted,
        (counted_before + 2, Some(true)),
        "counted, no user count"
    );
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM behavior_events WHERE event_id = ANY($1)")
            .bind(&sent)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, 0, "no raw event is stored for a non-member");

    let (status, _) = post(
        &client,
        &url,
        None,
        &json!({ "events": [event("apply_assistant_started")] }),
    )
    .await;
    assert_eq!(status, 400, "member-only events are refused");

    // An invented filter value cannot open a new count row: it folds to `other`.
    let mut invented = event("search_failed");
    invented["attrs"] =
        json!({ "purpose": format!("x{}", Uuid::new_v4().simple()), "result_bucket": "0" });
    let (status, _) = post(&client, &url, None, &json!({ "events": [invented] })).await;
    assert_eq!(status, 200);
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM behavior_daily_counts WHERE audience='anonymous' AND dimension NOT IN \
         ('', 'other', 'housing', 'living', 'education', 'welfare', 'finance', 'employment', 'campus', \
          'policy', 'scholarship', 'corporate', 'dev', 'design', 'culture', 'food', 'shopping', 'study', \
          'telecom', 'travel', 'apply', 'official', 'source', 'issuer', 'form', \
          'program_deadline', 'new_match', 'custom') AND day > '2001-12-31'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 0, "no count row outside the server's code lists");

    // Past the daily cap for all non-members, the route answers 429.
    sqlx::query(
        "INSERT INTO behavior_anonymous_receipts (event_id)
         SELECT gen_random_uuid() FROM generate_series(1, 20000)",
    )
    .execute(&pool)
    .await
    .unwrap();
    let (status, _) = post(
        &client,
        &url,
        None,
        &json!({ "events": [event("app_open")] }),
    )
    .await;
    assert_eq!(status, 429);
    sqlx::query(
        "DELETE FROM behavior_anonymous_receipts WHERE received_at > now() - interval '1 minute'",
    )
    .execute(&pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn saves_reports_and_results_are_recorded_by_the_server_and_leave_with_the_account() {
    let base = collecting_server().await;
    let pool = db().await;
    let client = Client::new();
    let program = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,regions,is_active) VALUES($1,'policy','manual',$2,'행동 이벤트 테스트','active','{}',true)")
        .bind(program).bind(program.to_string()).execute(&pool).await.unwrap();
    let (user, token, _) = member(&base).await;
    let bookmark = format!("{base}/api/v1/programs/{program}/bookmark");
    for bookmarked in [true, true, false, false, true] {
        let status = client
            .put(&bookmark)
            .bearer_auth(&token)
            .json(&json!({ "bookmarked": bookmarked }))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 200);
    }
    let status_url = format!("{base}/api/v1/my/applications/{program}");
    for status in ["applying", "applied", "waiting", "received", "received"] {
        let response = client
            .put(&status_url)
            .bearer_auth(&token)
            .json(&json!({ "status": status }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{status}");
    }
    assert_eq!(
        events_of(&pool, user).await,
        [
            "signup",
            "save",
            "unsave",
            "save",
            "self_reported_applied",
            "benefit_result"
        ]
        .map(String::from)
        .to_vec(),
        "only real changes are recorded, once each"
    );

    // A bookmark removed because its programme was deleted is not an unsave.
    let gone = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,regions,is_active) VALUES($1,'policy','manual',$2,'삭제될 혜택','active','{}',true)")
        .bind(gone).bind(gone.to_string()).execute(&pool).await.unwrap();
    let status = client
        .put(format!("{base}/api/v1/programs/{gone}/bookmark"))
        .bearer_auth(&token)
        .json(&json!({ "bookmarked": true }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 200);
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(gone)
        .execute(&pool)
        .await
        .unwrap();
    let unsaves: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM behavior_events e JOIN behavior_pseudonyms p USING (pseudo_id)
         WHERE p.user_id=$1 AND e.event_type='unsave'",
    )
    .bind(user)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(unsaves, 1, "only the member's own unsave");

    let pseudo = pseudo_of(&pool, user).await;
    let status = client
        .delete(format!("{base}/api/v1/auth/me"))
        .bearer_auth(&token)
        .json(&json!({ "confirmation": "회원 탈퇴" }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(
        status, 200,
        "deleting an account with a saved bookmark succeeds"
    );
    for table in ["behavior_events", "behavior_pseudonyms"] {
        let left: i64 =
            sqlx::query_scalar(&format!("SELECT count(*) FROM {table} WHERE pseudo_id=$1"))
                .bind(pseudo)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(left, 0, "{table} leaves with the account");
    }
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(program)
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn admin_summary_is_admin_only_and_suppresses_small_cells() {
    let base = collecting_server().await;
    let pool = db().await;
    let client = Client::new();
    let (admin, admin_token, _) = member(&base).await;
    let (_, member_token, _) = member(&base).await;
    sqlx::query("UPDATE users SET role='admin' WHERE id=$1")
        .bind(admin)
        .execute(&pool)
        .await
        .unwrap();
    let url = format!("{base}/api/v1/admin/behavior?from=2001-01-01&to=2001-01-31");
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .get(&url)
            .bearer_auth(&member_token)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // 2001-01: six members sign up and view, two save, one comes back on day 8.
    let mut members = Vec::new();
    for i in 0..6 {
        let (user, _, _) = member(&base).await;
        let pseudo: Uuid = sqlx::query_scalar("SELECT behavior_pseudo_id($1)")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
        let mut kinds = vec![
            ("signup", "2001-01-01T03:00:00Z"),
            ("detail_view", "2001-01-01T04:00:00Z"),
        ];
        if i < 2 {
            kinds.push(("save", "2001-01-01T05:00:00Z"));
        }
        if i == 0 {
            kinds.push(("app_open", "2001-01-09T05:00:00Z"));
        }
        for (kind, at) in kinds {
            sqlx::query("INSERT INTO behavior_events (event_id, pseudo_id, event_type, occurred_at) VALUES (gen_random_uuid(), $1, $2, $3::timestamptz)")
                .bind(pseudo).bind(kind).bind(at).execute(&pool).await.unwrap();
        }
        members.push(user);
    }
    sqlx::query(
        "INSERT INTO behavior_daily_counts (day, event_type, audience, source, dimension, events)
         VALUES ('2001-01-02', 'outbound_click', 'anonymous', 'detail', 'apply', 12),
                ('2001-01-03', 'outbound_click', 'anonymous', 'compare', 'official', 3),
                ('2001-01-02', 'search_failed', 'anonymous', '', 'housing', 9)
         ON CONFLICT DO NOTHING",
    )
    .execute(&pool)
    .await
    .unwrap();

    let response = client
        .get(&url)
        .bearer_auth(&admin_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["funnel"][0],
        json!({ "step": "detail_view", "users": 5, "through": 5 })
    );
    assert_eq!(
        body["funnel"][1],
        json!({ "step": "save", "users": "<5", "through": "<5" })
    );
    assert_eq!(body["funnel"][2]["users"], 0);
    assert_eq!(body["active"], 5);
    assert_eq!(body["signup_day"], json!({"save":"<5","outbound_click":0}));
    // The sole returning member visited on day 8, not on day 7.
    assert_eq!(
        body["exact_retention"],
        json!([
            {"cohort_week":"2001-01-01", "users":5, "d7":0, "d30":0}
        ])
    );
    assert_eq!(
        body["retention"],
        json!([{ "cohort_week": "2001-01-01", "users": 5, "d7": "<5", "d30": 0 }])
    );
    assert_eq!(
        body["outbound_by_source"],
        json!([{ "source": "detail", "events": 10 }, { "source": "compare", "events": "<5" }])
    );
    assert_eq!(
        body["search_failures"],
        json!([{ "dimension": "housing", "events": 10 }])
    );
    let per_type = body["members"].as_array().unwrap();
    assert!(
        per_type.contains(&json!({ "event_type": "detail_view", "users": 5 })),
        "{per_type:?}"
    );
    assert!(
        per_type.contains(&json!({ "event_type": "save", "users": "<5" })),
        "{per_type:?}"
    );
    // app_open cohorts: the one member whose first app_open is in range.
    let body: Value = client
        .get(format!("{url}&cohort=app_open"))
        .bearer_auth(&admin_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        body["retention"],
        json!([{ "cohort_week": "2001-01-08", "users": "<5", "d7": 0, "d30": 0 }])
    );

    for (query, expected) in [
        ("from=2001-02-01&to=2001-01-01", 400),
        ("from=2000-01-01&to=2001-12-31", 400),
        ("cohort=email", 400),
        ("user_id=1", 400),
    ] {
        let status = client
            .get(format!("{base}/api/v1/admin/behavior?{query}"))
            .bearer_auth(&admin_token)
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, expected, "{query}");
    }

    sqlx::query("DELETE FROM users WHERE id = ANY($1)")
        .bind(&members)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM behavior_daily_counts WHERE day BETWEEN '2001-01-01' AND '2001-01-31'",
    )
    .execute(&pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn a_failing_statistics_write_never_blocks_the_save_it_follows() {
    let base = collecting_server().await;
    let pool = db().await;
    let program = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,regions,is_active) VALUES($1,'policy','manual',$2,'통계 실패 테스트','active','{}',true)")
        .bind(program).bind(program.to_string()).execute(&pool).await.unwrap();
    let (user, _, _) = member(&base).await;
    // In one transaction (rolled back): every save event now fails its
    // insert; the bookmark itself must still be written.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "ALTER TABLE behavior_events ADD CONSTRAINT test_reject_save CHECK (event_type <> 'save') NOT VALID",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO user_bookmarks (user_id, program_id) VALUES ($1, $2)")
        .bind(user)
        .bind(program)
        .execute(&mut *tx)
        .await
        .expect("the save succeeds although its event could not be stored");
    let (bookmarks, saves): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM user_bookmarks WHERE user_id=$1),
                (SELECT count(*) FROM behavior_events e JOIN behavior_pseudonyms p USING (pseudo_id)
                 WHERE p.user_id=$1 AND e.event_type='save')",
    )
    .bind(user)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!((bookmarks, saves), (1, 0));
    tx.rollback().await.unwrap();
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(program)
        .execute(&pool)
        .await
        .unwrap();
}

/// Review M5: nothing is stored before collection starts (not even the
/// pseudonym, from the API or the signup trigger, or a count), and after it
/// an event from before the start is dropped; both answer 200 so the app does
/// not retry. The start is injected: the test holds on any date.
#[tokio::test]
async fn events_wait_for_the_start() {
    let pool = db().await;
    let client = Client::new();
    // The built app and the triggers start at the same fixed instant
    // (BEHAVIOR_EVENTS_FROM).
    let from = mazimi_core::privacy_policy::behavior_events_from();
    assert_eq!(api::PolicyDates::current().behavior_events_from, from);
    let migration = include_str!(
        "../../../../infra/migrations/20261213100001_behavior_events_from_20261213.sql"
    );
    assert!(migration.contains(&format!(
        "'{}'::timestamptz",
        from.format("%Y-%m-%d %H:%M:%S+00")
    )));
    // The operator's read-only count uses the same start.
    let check = include_str!("../../../../scripts/sql/check-behavior-events-before-policy.sql");
    assert_eq!(
        check
            .matches(&format!("'{}'", from.format("%Y-%m-%d %H:%M:%S+00")))
            .count(),
        4
    );
    assert!(check.contains(&format!(
        "DATE '{}'",
        mazimi_core::privacy_policy::BEHAVIOR_EVENTS_FROM
    )));

    let tomorrow = Utc::now() + Duration::days(1);
    let base = events_server(tomorrow).await;
    let (user, token, _) = member_on(&pool_from(tomorrow, 1).await).await;
    let anonymous_id = Uuid::new_v4();
    let mut anonymous = event("app_open");
    anonymous["event_id"] = json!(anonymous_id);
    for (url, token, body) in [
        (
            format!("{base}/api/v1/events"),
            Some(token.as_str()),
            json!({ "events": [event("app_open")] }),
        ),
        (
            format!("{base}/api/v1/events/anonymous"),
            None,
            json!({ "events": [anonymous] }),
        ),
    ] {
        let (status, answer) = post(&client, &url, token, &body).await;
        assert_eq!(status, 200, "{answer}");
        assert_eq!(answer["accepted"], 0, "{answer}");
        assert_eq!(answer["skipped"], 1, "{answer}");
    }
    let pseudonyms: i64 =
        sqlx::query_scalar("SELECT count(*) FROM behavior_pseudonyms WHERE user_id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        pseudonyms, 0,
        "no pseudonym before the start, not even from signup"
    );
    let receipts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM behavior_anonymous_receipts WHERE event_id=$1")
            .bind(anonymous_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(receipts, 0, "no count before the start");

    // Collecting since an hour ago: an event from two hours ago is dropped.
    let base = events_server(Utc::now() - Duration::hours(1)).await;
    let mut early = event("app_open");
    early["occurred_at"] = json!((Utc::now() - Duration::hours(2)).to_rfc3339());
    let (status, answer) = post(
        &client,
        &format!("{base}/api/v1/events"),
        Some(&token),
        &json!({ "events": [early, event("app_open")] }),
    )
    .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["accepted"], 1, "{answer}");
    assert_eq!(answer["skipped"], 1, "{answer}");
    assert_eq!(events_of(&pool, user).await, vec!["app_open".to_string()]);
}

/// Review round 2 (M-e): a member's 처리 정지 요구, done the runbook's way
/// (an opt-out row, the pseudonym deleted), stops everything: the API
/// accepts and drops the member's events, no trigger records, no pseudonym
/// comes back; the row goes with the account.
#[tokio::test]
async fn an_opted_out_member_gets_no_pseudonym_or_event() {
    let base = collecting_server().await;
    let pool = db().await;
    let client = Client::new();
    let (user, token, _) = member(&base).await;
    assert_eq!(events_of(&pool, user).await, vec!["signup".to_string()]);

    sqlx::query("INSERT INTO behavior_opt_outs (user_id) VALUES ($1)")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM behavior_pseudonyms WHERE user_id = $1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();

    let (status, answer) = post(
        &client,
        &format!("{base}/api/v1/events"),
        Some(&token),
        &json!({ "events": [event("app_open"), event("app_open")] }),
    )
    .await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["accepted"], 0, "{answer}");
    assert_eq!(answer["skipped"], 2, "{answer}");

    let program = Uuid::new_v4();
    sqlx::query("INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,regions,is_active) VALUES($1,'policy','manual',$2,'처리 정지 테스트','active','{}',true)")
        .bind(program).bind(program.to_string()).execute(&pool).await.unwrap();
    let status = client
        .put(format!("{base}/api/v1/programs/{program}/bookmark"))
        .bearer_auth(&token)
        .json(&json!({ "bookmarked": true }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, 200);
    let pseudo: Option<Uuid> = sqlx::query_scalar("SELECT behavior_pseudo_id($1)")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(pseudo, None);
    let pseudonyms: i64 =
        sqlx::query_scalar("SELECT count(*) FROM behavior_pseudonyms WHERE user_id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(pseudonyms, 0, "no pseudonym, so no event, from any path");

    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM behavior_opt_outs WHERE user_id=$1")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0, "the opt-out goes with the account");
    let (status, _) = post(
        &client,
        &format!("{base}/api/v1/events"),
        Some(&token),
        &json!({ "events": [event("app_open")] }),
    )
    .await;
    assert_eq!(
        status, 401,
        "a deleted account, unlike an opt-out, is refused"
    );
    sqlx::query("DELETE FROM programs WHERE id=$1")
        .bind(program)
        .execute(&pool)
        .await
        .unwrap();
}
