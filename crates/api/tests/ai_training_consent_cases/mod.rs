//! AI 비서 대화 학습 동의: the account API, its history, and the training
//! export filter (migration 20261209900001).
use super::*;

async fn pool() -> sqlx::PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap()
}

fn url(base: &str) -> String {
    format!("{base}/api/v1/my/ai-training-consent")
}

async fn get(client: &Client, base: &str, token: &str) -> Value {
    let response = client
        .get(url(base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

async fn put(client: &Client, base: &str, token: &str, body: Value) -> (u16, Value) {
    let response = client
        .put(url(base))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or(Value::Null))
}

fn choice(status: &str, source: &str) -> Value {
    json!({"status": status, "version": 1, "source": source})
}

async fn history(pool: &sqlx::PgPool, user: Uuid) -> Vec<(String, i32, String)> {
    sqlx::query_as(
        "SELECT status, text_version, source FROM assistant_training_consent_history
         WHERE user_id=$1 ORDER BY id",
    )
    .bind(user)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn consent_needs_a_token_and_only_touches_the_callers_account() {
    let base = start_test_server().await;
    let client = Client::new();
    let (_, token, _) = create_test_user(&base).await;
    let (other, other_token, _) = create_test_user(&base).await;

    assert_eq!(client.get(url(&base)).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .put(url(&base))
            .json(&choice("granted", "popup"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    // A user id in the body is refused, not honoured.
    let (status, _) = put(
        &client,
        &base,
        &token,
        json!({"status": "granted", "version": 1, "source": "popup", "user_id": other}),
    )
    .await;
    assert_eq!(status, 422);
    let (status, _) = put(&client, &base, &token, choice("granted", "popup")).await;
    assert_eq!(status, 200);
    let theirs = get(&client, &base, &other_token).await;
    assert_eq!(theirs["status"], Value::Null);
    assert_eq!(theirs["training"], false);
    assert_eq!(theirs["ask"], true);
    assert!(history(&pool().await, other).await.is_empty());

    // Unknown values and versions the server never issued are refused.
    for body in [
        json!({"status": "maybe", "version": 1, "source": "popup"}),
        json!({"status": "granted", "version": 1, "source": "banner"}),
        json!({"status": "granted", "version": 0, "source": "popup"}),
        json!({"status": "granted", "version": 2, "source": "popup"}),
        json!({"status": "granted", "source": "popup"}),
    ] {
        let (status, _) = put(&client, &base, &other_token, body.clone()).await;
        assert!(status == 400 || status == 422, "{body}: {status}");
    }
    assert!(history(&pool().await, other).await.is_empty());
}

#[tokio::test]
async fn choices_move_the_state_and_each_change_is_recorded() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;

    let fresh = get(&client, &base, &token).await;
    assert_eq!(fresh["status"], Value::Null);
    assert_eq!(fresh["current_version"], 1);
    assert_eq!(fresh["ask"], true);
    assert_eq!(fresh["training"], false);

    // Withdrawing needs a grant.
    let (status, body) = put(&client, &base, &token, choice("withdrawn", "settings")).await;
    assert_eq!(status, 409);
    assert_eq!(body["error"], "not_granted");

    // 나중에 결정하기: not used, not asked now.
    let (status, later) = put(&client, &base, &token, choice("deferred", "popup")).await;
    assert_eq!(status, 200);
    assert_eq!(later["status"], "deferred");
    assert_eq!(later["ask"], false);
    assert_eq!(later["training"], false);

    // 허용하기 from settings, then again: the grant time stays and no
    // second history row is written.
    let (_, granted) = put(&client, &base, &token, choice("granted", "settings")).await;
    assert_eq!(granted["status"], "granted");
    assert_eq!(granted["training"], true);
    assert_eq!(granted["ask"], false);
    let granted_at: chrono::DateTime<Utc> =
        sqlx::query_scalar("SELECT granted_at FROM assistant_training_consents WHERE user_id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    let (status, again) = put(&client, &base, &token, choice("granted", "popup")).await;
    assert_eq!(status, 200);
    assert_eq!(again["training"], true);
    let still: chrono::DateTime<Utc> =
        sqlx::query_scalar("SELECT granted_at FROM assistant_training_consents WHERE user_id=$1")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(still, granted_at);

    // Withdrawn in settings: stops at once, never asked again.
    let (_, withdrawn) = put(&client, &base, &token, choice("withdrawn", "settings")).await;
    assert_eq!(withdrawn["status"], "withdrawn");
    assert_eq!(withdrawn["training"], false);
    assert_eq!(withdrawn["ask"], false);
    let read = get(&client, &base, &token).await;
    assert_eq!(read["status"], "withdrawn");

    assert_eq!(
        history(&pool, user).await,
        vec![
            ("deferred".into(), 1, "popup".into()),
            ("granted".into(), 1, "settings".into()),
            ("withdrawn".into(), 1, "settings".into()),
        ]
    );

    // 허용하지 않기 on another account: never asked again.
    let (_, denier_token, _) = create_test_user(&base).await;
    let (_, denied) = put(&client, &base, &denier_token, choice("denied", "popup")).await;
    assert_eq!(denied["status"], "denied");
    assert_eq!(denied["ask"], false);
    assert_eq!(denied["training"], false);
}

#[tokio::test]
async fn a_late_deferral_never_overrides_a_firmer_choice() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;

    // Over a denial, a current grant and a withdrawal: nothing changes and
    // the answer is the stored state.
    for (first, then) in [
        (vec!["denied"], "denied"),
        (vec!["granted"], "granted"),
        (vec!["granted", "withdrawn"], "withdrawn"),
    ] {
        let (user, token, _) = create_test_user(&base).await;
        for status in &first {
            put(&client, &base, &token, choice(status, "popup")).await;
        }
        let before = history(&pool, user).await;
        let (status, body) = put(&client, &base, &token, choice("deferred", "popup")).await;
        assert_eq!(status, 200);
        assert_eq!(body["status"], then, "{first:?}");
        assert_eq!(history(&pool, user).await, before, "{first:?}");
    }

    // From a grant on an older text it counts: the new text was not
    // accepted. The version is bumped for one request and restored before
    // any assertion, so a failure cannot leave it raised.
    let (user, token, _) = create_test_user(&base).await;
    put(&client, &base, &token, choice("granted", "popup")).await;
    let set_version = |version: i32| {
        let pool = pool.clone();
        async move {
            sqlx::query(&format!(
                "CREATE OR REPLACE FUNCTION assistant_training_consent_version() RETURNS INTEGER
                 LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$ SELECT {version} $$"
            ))
            .execute(&pool)
            .await
        }
    };
    set_version(2).await.unwrap();
    let result = put(
        &client,
        &base,
        &token,
        json!({"status": "deferred", "version": 2, "source": "popup"}),
    )
    .await;
    set_version(1).await.unwrap();
    let (status, body) = result;
    assert_eq!(status, 200);
    assert_eq!(body["status"], "deferred");
    assert_eq!(body["version"], 2);
    assert_eq!(history(&pool, user).await.last().unwrap().0, "deferred");
}

#[tokio::test]
async fn concurrent_first_grants_all_answer_the_grant_and_record_it_once() {
    let base = start_test_server().await;
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;
    let tasks: Vec<_> = (0..6)
        .map(|_| {
            let (base, token) = (base.clone(), token.clone());
            tokio::spawn(async move {
                put(&Client::new(), &base, &token, choice("granted", "popup")).await
            })
        })
        .collect();
    for task in tasks {
        let (status, body) = task.await.unwrap();
        assert_eq!(status, 200);
        assert_eq!(body["status"], "granted", "{body}");
        assert_eq!(body["training"], true, "{body}");
    }
    assert_eq!(
        history(&pool, user).await,
        vec![("granted".into(), 1, "popup".into())]
    );
}

#[tokio::test]
async fn a_deferral_is_asked_again_after_three_months_not_before() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;
    put(&client, &base, &token, choice("deferred", "popup")).await;

    let defer_since = |interval: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(&format!(
                "UPDATE assistant_training_consents SET deferred_at = now() - ({interval}) WHERE user_id=$1"
            ))
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    // A minute either side of the boundary (the exact instant is the unit
    // test's: server time moves between this update and the read).
    defer_since("interval '3 months' - interval '1 minute'").await;
    assert_eq!(get(&client, &base, &token).await["ask"], false);
    defer_since("interval '3 months' + interval '1 minute'").await;
    assert_eq!(get(&client, &base, &token).await["ask"], true);
    // Still deferred, still not used for training while it is asked again.
    assert_eq!(get(&client, &base, &token).await["training"], false);

    // Deferring again restarts the three months.
    put(&client, &base, &token, choice("deferred", "popup")).await;
    assert_eq!(get(&client, &base, &token).await["ask"], false);
}

#[tokio::test]
async fn the_history_is_append_only_and_leaves_with_the_account() {
    let base = start_test_server().await;
    let client = Client::new();
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;
    put(&client, &base, &token, choice("granted", "popup")).await;

    for table in [
        "assistant_training_consents",
        "assistant_training_consent_history",
    ] {
        let rls: (bool, bool) = sqlx::query_as(
            "SELECT relrowsecurity, relforcerowsecurity FROM pg_class WHERE oid = $1::regclass",
        )
        .bind(table)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(rls, (true, true), "{table}");
    }
    assert!(sqlx::query(
        "UPDATE assistant_training_consent_history SET status='denied' WHERE user_id=$1"
    )
    .bind(user)
    .execute(&pool)
    .await
    .is_err());
    assert!(
        sqlx::query("DELETE FROM assistant_training_consent_history WHERE user_id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .is_err()
    );
    assert_eq!(history(&pool, user).await.len(), 1);

    let deleted = client
        .delete(format!("{base}/api/v1/auth/me"))
        .bearer_auth(&token)
        .json(&json!({"confirmation": "회원 탈퇴"}))
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);
    for table in [
        "assistant_training_consents",
        "assistant_training_consent_history",
    ] {
        let count: i64 =
            sqlx::query_scalar(&format!("SELECT count(*) FROM {table} WHERE user_id=$1"))
                .bind(user)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(count, 0, "{table} should cascade");
    }
}

/// One run of `user`, `ago` before now.
async fn run(pool: &sqlx::PgPool, user: Uuid, ago: &str) -> Uuid {
    let conversation: Uuid =
        sqlx::query_scalar("INSERT INTO assistant_conversations(user_id) VALUES($1) RETURNING id")
            .bind(user)
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query_scalar(&format!(
        "INSERT INTO assistant_runs(conversation_id,user_id,status,toolset_version,created_at,updated_at)
         VALUES($1,$2,'completed','t',now() - {ago},now() - {ago}) RETURNING id"
    ))
    .bind(conversation)
    .bind(user)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// The stored state, written as the API would have at `ago` before now.
async fn consent(pool: &sqlx::PgPool, user: Uuid, status: &str, ago: &str) {
    sqlx::query(&format!(
        "INSERT INTO assistant_training_consents(user_id,status,text_version,source,decided_at,granted_at,deferred_at)
         VALUES($1,$2,1,'popup',now() - {ago},
                CASE WHEN $2='granted' THEN now() - {ago} END,
                CASE WHEN $2='deferred' THEN now() - {ago} END)
         ON CONFLICT (user_id) DO UPDATE SET status=EXCLUDED.status, decided_at=EXCLUDED.decided_at,
             granted_at=EXCLUDED.granted_at, deferred_at=EXCLUDED.deferred_at"
    ))
    .bind(user)
    .bind(status)
    .execute(pool)
    .await
    .unwrap();
}

async fn trainable(pool: &sqlx::PgPool, runs: &[Uuid]) -> Vec<Uuid> {
    sqlx::query_scalar(
        "SELECT id FROM assistant_training_runs WHERE id = ANY($1) ORDER BY created_at",
    )
    .bind(runs)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
async fn only_runs_after_a_current_grant_reach_the_training_export() {
    let base = start_test_server().await;
    let pool = pool().await;
    let mut all = Vec::new();

    // Undecided: never.
    let (undecided, _, _) = create_test_user(&base).await;
    all.push(run(&pool, undecided, "interval '1 hour'").await);
    // Deferred, denied: never.
    let (deferred, _, _) = create_test_user(&base).await;
    consent(&pool, deferred, "deferred", "interval '2 hours'").await;
    all.push(run(&pool, deferred, "interval '1 hour'").await);
    let (denied, _, _) = create_test_user(&base).await;
    consent(&pool, denied, "denied", "interval '2 hours'").await;
    all.push(run(&pool, denied, "interval '1 hour'").await);
    // Withdrawn: not even the runs made while it was granted.
    let (withdrawn, _, _) = create_test_user(&base).await;
    consent(&pool, withdrawn, "granted", "interval '3 hours'").await;
    all.push(run(&pool, withdrawn, "interval '2 hours'").await);
    consent(&pool, withdrawn, "withdrawn", "interval '1 hour'").await;
    all.push(run(&pool, withdrawn, "interval '30 minutes'").await);
    // Granted: only the runs from the grant on.
    let (granted, _, _) = create_test_user(&base).await;
    let before = run(&pool, granted, "interval '3 hours'").await;
    consent(&pool, granted, "granted", "interval '2 hours'").await;
    let after = run(&pool, granted, "interval '70 minutes'").await;
    all.extend([before, after]);
    // Granted again after a withdrawal: from the new grant on.
    let (regranted, _, _) = create_test_user(&base).await;
    consent(&pool, regranted, "granted", "interval '5 hours'").await;
    let first_grant = run(&pool, regranted, "interval '4 hours'").await;
    consent(&pool, regranted, "withdrawn", "interval '3 hours'").await;
    let gap = run(&pool, regranted, "interval '150 minutes'").await;
    consent(&pool, regranted, "granted", "interval '2 hours'").await;
    let second_grant = run(&pool, regranted, "interval '1 hour'").await;
    all.extend([first_grant, gap, second_grant]);

    assert_eq!(trainable(&pool, &all).await, vec![after, second_grant]);

    // A new text version (material change of purpose or scope): a grant on
    // the old version no longer reaches the export. Rolled back.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "CREATE OR REPLACE FUNCTION assistant_training_consent_version() RETURNS INTEGER
         LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$ SELECT 2 $$",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    let bumped: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM assistant_training_runs WHERE id = ANY($1)")
            .bind(&all)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    assert!(
        bumped.is_empty(),
        "old-version grants after a bump: {bumped:?}"
    );
    tx.rollback().await.unwrap();
}

/// The export script reads runs only through the consent view.
#[test]
fn the_usage_export_runs_the_masked_consented_export() {
    let script = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/agent-usage-export.sh"
    ))
    .unwrap();
    // The script holds no query of its own: the binary reads the consent view.
    assert!(!script.contains("SELECT"), "{script}");
    assert!(script.contains("agent-usage-export \"$@\""), "{script}");
    let source = include_str!("../../src/training_export.rs");
    let reads: Vec<&str> = source
        .match_indices("FROM assistant_")
        .filter_map(|(i, _)| {
            source[i + "FROM ".len()..]
                .split(|c: char| c.is_whitespace() || c == ')')
                .next()
        })
        .filter(|table| table.ends_with("runs"))
        .collect();
    // The one read of assistant_runs is the bare count.
    assert_eq!(
        reads,
        vec![
            "assistant_training_runs",
            "assistant_runs",
            "assistant_training_runs"
        ]
    );
}

/// What the detail screen says about each exported key.
const STATEMENTS: [(&str, &str); 15] = [
    ("at", "처리 시각"),
    (
        "user",
        "회원 번호는 내보낼 때마다 다른 임의 번호로 바꿉니다",
    ),
    ("has_program", "보고 있던 혜택이 있었는지"),
    ("selected", "고른 혜택 수"),
    ("goal", "요청 문장(최대 300자)"),
    ("route", "비서의 처리 방식"),
    ("goal_kind", "비서의 처리 방식"),
    ("model", "비서의 처리 방식"),
    ("prompt", "비서의 처리 방식"),
    ("status", "결과"),
    ("error", "결과"),
    ("latency_ms", "걸린 시간"),
    (
        "plan",
        "계획과 답변 속 문장도 요청 문장과 같은 방식으로 가립니다",
    ),
    ("cards", "보여 준 카드 종류와 결과"),
    ("reply", "답변 앞부분 300자"),
];

#[tokio::test]
async fn the_export_prints_only_what_the_detail_screen_lists() {
    let base = start_test_server().await;
    let pool = pool().await;
    let screen = include_str!("../../../../apps/mobile/app/ai-training-consent.tsx");
    let mut keys: Vec<&str> = STATEMENTS.iter().map(|(key, _)| *key).collect();
    keys.sort_unstable();
    let mut fields = api::training_export::FIELDS.to_vec();
    fields.sort_unstable();
    assert_eq!(keys, fields, "every exported key has a statement");
    for (key, statement) in STATEMENTS {
        assert!(screen.contains(statement), "{key}: {statement}");
    }
    assert_eq!(api::training_export::REPLY_CHARS, 300);
    assert!(screen.contains(
        "비서가 프로필 변경으로 처리한 요청은 요청 문장과 답변, 바꾼 값을 빼고 바꾼 항목 이름만 씁니다"
    ));
    assert!(screen.contains("프로필, 보관 서류, 계정 정보는 포함하지 않습니다"));

    // Texts as an older build or a careless path might have stored them.
    let (user, _, _) = create_test_user(&base).await;
    consent(&pool, user, "granted", "interval '2 hours'").await;
    let notice = run(&pool, user, "interval '1 hour'").await;
    let patch = run(&pool, user, "interval '30 minutes'").await;
    let say = |run: Uuid, role: &'static str, content: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO assistant_messages(conversation_id, run_id, role, content)
                 SELECT conversation_id, id, $2, $3 FROM assistant_runs WHERE id = $1",
            )
            .bind(run)
            .bind(role)
            .bind(content)
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    say(
        notice,
        "user",
        "제 메일 me@example.com 이고 전화 010-1234-5678 이에요",
    )
    .await;
    say(
        notice,
        "assistant",
        "help@example.org 나 02-123-45678 로 문의하세요",
    )
    .await;
    say(patch, "user", "나 휴학했어").await;
    say(patch, "assistant", "학적 상태를 휴학으로 바꿀까요?").await;
    for (run, plan) in [
        (
            notice,
            json!({"steps": [{"tool": "answer_from_notice", "args": {"program": "context", "question": "계좌 110-123-456789 로 받나요 me@example.com"}}]}),
        ),
        (
            patch,
            json!({"steps": [{"tool": "profile_patch", "args": {"field": "enrollment_status", "value": "휴학"}}]}),
        ),
    ] {
        sqlx::query("UPDATE assistant_runs SET plan = $2 WHERE id = $1")
            .bind(run)
            .bind(plan)
            .execute(&pool)
            .await
            .unwrap();
    }

    let since = Utc::now() - chrono::Duration::hours(3);
    let first = api::training_export::rows(&pool, since, "salt-a")
        .await
        .unwrap();
    let second = api::training_export::rows(&pool, since, "salt-b")
        .await
        .unwrap();
    let mine = |lines: &[Value], user_hash: &str| -> Vec<Value> {
        lines
            .iter()
            .filter(|l| l["user"] == user_hash)
            .cloned()
            .collect()
    };
    let hash_a: String = sqlx::query_scalar("SELECT left(md5('salt-a' || $1::text), 8)")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    let hash_b: String = sqlx::query_scalar("SELECT left(md5('salt-b' || $1::text), 8)")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_ne!(hash_a, hash_b);
    let lines = mine(&first, &hash_a);
    assert_eq!(lines.len(), 2);
    assert_eq!(mine(&second, &hash_b).len(), 2);

    let text = Value::Array(lines.clone()).to_string();
    assert!(!text.contains(&user.to_string()), "{text}");
    assert!(!text.contains("휴학"), "a profile value left: {text}");
    assert!(!text.contains('@'), "an email left: {text}");
    // The texts; the time stamp is the one field made of digits.
    let texts: String = lines
        .iter()
        .map(|l| format!("{} {} {}", l["goal"], l["plan"], l["reply"]))
        .collect();
    let digits = regex_lite_six_digits(&texts);
    assert!(digits.is_empty(), "digits left: {digits:?} in {text}");
    assert_eq!(
        lines[1]["plan"]["steps"][0]["args"],
        json!({"field": "enrollment_status"})
    );
    assert_eq!(lines[1]["reply"], Value::Null);
    assert_eq!(lines[1]["goal"], Value::Null);
    assert!(lines[0]["reply"].as_str().unwrap().contains("문의하세요"));
    for line in &lines {
        let mut keys: Vec<&str> = line
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, fields);
    }
}

/// Runs of six or more digits, allowing a separator between them (what the
/// masking hides).
fn regex_lite_six_digits(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut run = String::new();
    let mut count = 0;
    for c in text.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() {
            run.push(c);
            count += 1;
        } else if !run.is_empty() && matches!(c, '-' | '.') {
            run.push(c);
        } else {
            if count >= 6 {
                found.push(run.clone());
            }
            run.clear();
            count = 0;
        }
    }
    found
}
