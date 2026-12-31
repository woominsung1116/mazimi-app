//! AI 비서 대화 학습 동의: the account API, its history, and the training
//! export filter (migration 20261209900001).
use super::*;

/// The training starts here in these tests (the API's PolicyDates and the
/// export's connection setting), so none depends on today's date.
const TRAINING_SINCE: &str = "2026-01-01T00:00:00Z";

/// The text version is one value for the whole database. The test that raises
/// it for a request writes; every other one that uses it reads.
pub(super) static CONSENT_VERSION: tokio::sync::RwLock<()> = tokio::sync::RwLock::const_new(());

/// Connections on which the export reads runs from `from` on.
async fn pool_from(from: &str) -> sqlx::PgPool {
    let options = DATABASE_URL
        .parse::<sqlx::postgres::PgConnectOptions>()
        .unwrap()
        .options([("mazimi.assistant_training_from", from)]);
    PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap()
}

async fn pool() -> sqlx::PgPool {
    pool_from(TRAINING_SINCE).await
}

/// The same for the export binary, through its DATABASE_URL.
fn training_database_url() -> String {
    let join = if DATABASE_URL.contains('?') { '&' } else { '?' };
    format!(
        "{}{join}options=-c%20mazimi.assistant_training_from%3D{TRAINING_SINCE}",
        &*DATABASE_URL
    )
}

/// A server whose consent starts at `from`.
async fn server_from(from: chrono::DateTime<Utc>) -> String {
    migrate_once().await;
    serve_test_app(api::build_app_with_policy_dates(
        pool().await,
        JWT_SECRET.to_string(),
        "local".into(),
        api::PolicyDates {
            assistant_training_from: from,
            ..api::PolicyDates::current()
        },
    ))
    .await
}

async fn start_test_server() -> String {
    server_from(TRAINING_SINCE.parse().unwrap()).await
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
    let _version = CONSENT_VERSION.read().await;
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
    let _version = CONSENT_VERSION.read().await;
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
    let _version = CONSENT_VERSION.write().await;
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
    let _version = CONSENT_VERSION.read().await;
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
    let _version = CONSENT_VERSION.read().await;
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
    // Either side of the boundary; the exact instant is the unit test's. Four
    // days before it, because three months back from a day the month lacks
    // (31 December, 31 May) lands up to three days early.
    defer_since("interval '3 months' - interval '4 days'").await;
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
    let _version = CONSENT_VERSION.read().await;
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

/// Review delta MEDIUM: before the policy that discloses the training takes
/// effect nothing is asked or recorded, and no earlier run is exported or
/// kept.
#[tokio::test]
async fn nothing_is_asked_recorded_or_exported_before_the_policy_takes_effect() {
    let _version = CONSENT_VERSION.read().await;
    let client = Client::new();
    let base = server_from(Utc::now() + Duration::days(1)).await;
    let pool = pool().await;
    let (user, token, _) = create_test_user(&base).await;
    let state = get(&client, &base, &token).await;
    assert_eq!(state["ask"], false, "{state}");
    assert_eq!(state["available"], false, "{state}");
    assert_eq!(state["training"], false, "{state}");
    let (status, answer) = put(&client, &base, &token, choice("granted", "settings")).await;
    assert_eq!(
        (status, answer["error"].as_str()),
        (409, Some("not_started"))
    );
    assert!(history(&pool, user).await.is_empty());

    // The export from the start on: a run an hour before it stays out.
    let base = start_test_server().await;
    let (user, token, _) = create_test_user(&base).await;
    let state = get(&client, &base, &token).await;
    assert_eq!(
        (state["ask"].as_bool(), state["available"].as_bool()),
        (Some(true), Some(true))
    );
    consent(&pool, user, "granted", "interval '3 hours'").await;
    run(&pool, user, "interval '2 hours'").await;
    run(&pool, user, "interval '30 minutes'").await;
    let start: String =
        sqlx::query_scalar("SELECT to_char((now() - interval '1 hour') AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS\"Z\"')")
            .fetch_one(&pool)
            .await
            .unwrap();
    let late = pool_from(&start).await;
    let since = Utc::now() - Duration::hours(4);
    let mine: String = sqlx::query_scalar("SELECT left(md5('s' || $1::text), 8)")
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
    let lines = |rows: Vec<Value>| -> Vec<String> {
        rows.into_iter()
            .filter(|l| l["user"] == mine.as_str())
            .map(|l| l.to_string())
            .collect()
    };
    let all = lines(api::training_export::rows(&pool, since, "s").await.unwrap());
    assert_eq!(all.len(), 2);
    let from_start = lines(api::training_export::rows(&late, since, "s").await.unwrap());
    assert_eq!(
        from_start,
        all[1..].to_vec(),
        "only the run after the start"
    );
    let kept = api::training_export::keep(&late, "s", &all).await.unwrap();
    assert_eq!(
        kept,
        all[1..].to_vec(),
        "a stored line from before the start leaves"
    );
    // The count applies the start too: from tomorrow on there is nothing yet.
    let tomorrow = (Utc::now() + Duration::days(1))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    let future = pool_from(&tomorrow).await;
    let counted = api::training_export::count(&future, since).await.unwrap();
    assert_eq!(counted["consented_runs"], 0, "{counted}");
    assert_eq!(counted["consented_users"], 0, "{counted}");
    let start = api::training_export::training_start(&future).await.unwrap();
    assert_eq!(start.format("%Y-%m-%dT%H:%M:%SZ").to_string(), tomorrow);
    let counted = api::training_export::count(&late, since).await.unwrap();
    assert!(
        counted["consented_runs"].as_i64().unwrap() >= 1,
        "{counted}"
    );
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
    let _version = CONSENT_VERSION.read().await;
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
    assert!(
        script.contains("run --rm --no-deps -T api agent-usage-export$args"),
        "{script}"
    );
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
            "assistant_training_runs",
            "assistant_runs",
            "assistant_training_runs"
        ]
    );
}

/// Training files live in one fixed folder outside every checkout (review
/// round 2, M1/L1): no repository, worktree or image can hold them, and the
/// production host keeps none and runs no prune.
#[test]
fn training_files_live_only_in_the_operators_folder() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let read = |rel: &str| std::fs::read_to_string(format!("{root}/{rel}")).unwrap();
    let script = read("scripts/agent-usage-export.sh");
    assert!(
        script.contains("DIR=\"$HOME/.mazimi/training-data\""),
        "{script}"
    );
    assert!(!script.contains("REPO_ROOT"), "nothing under the checkout");
    assert!(script.contains("umask 077"));
    assert!(script.contains("tmutil addexclusion \"$DIR\""));
    assert!(!read(".gitignore").contains("training-data"));
    let plist = read("scripts/launchd/kr.mazimi.training-prune.plist");
    assert!(
        plist.contains("<string>__REPO__/scripts/agent-usage-export.sh</string>")
            && plist.contains("<string>prune</string>")
            && plist.contains("<string>__HOME__/.mazimi/logs/training-prune.log</string>"),
        "{plist}"
    );
    assert!(!std::path::Path::new(&format!(
        "{root}/scripts/systemd/mazimi-training-prune.service"
    ))
    .exists());
    assert!(!read("scripts/deploy.sh").contains("training-prune"));
}

/// The script end to end (review H2/H3, round 2 M3/L3), the host reached
/// through a stand-in `ssh` that runs this build's agent-usage-export, HOME
/// a fresh folder. An export lands in ~/.mazimi/training-data with its salt
/// (0700/0600); prune keeps only stamped export pairs (a crash's .tmp, a lone
/// .jsonl or .salt and anything else go) and drops a withdrawn member's
/// lines; train-prep prints the folder only when its prune succeeded;
/// with the host unreachable prune and train-prep fail, train-prep printing
/// nothing on stdout.
#[tokio::test]
async fn the_script_keeps_only_pruned_export_pairs_on_the_laptop() {
    let _version = CONSENT_VERSION.read().await;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    let base = start_test_server().await;
    let pool = pool().await;
    let (stays, _, _) = create_test_user(&base).await;
    let (withdraws, _, _) = create_test_user(&base).await;
    for user in [stays, withdraws] {
        consent(&pool, user, "granted", "interval '3 hours'").await;
        run(&pool, user, "interval '2 hours'").await;
    }

    let work = std::env::temp_dir().join(format!("training-script-{}", Uuid::new_v4()));
    let bin = work.join("bin");
    let home = work.join("home");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    // `ssh [opts] -- HOST "cd DIR && sudo -n docker compose ... agent-usage-export ARGS"`:
    // run ARGS against the test database; "down" makes the host unreachable.
    std::fs::write(
        bin.join("ssh"),
        format!(
            "#!/bin/bash\n[[ -e \"{down}\" ]] && exit 255\ncommand=\"${{@: -1}}\"\neval \"set -- ${{command#*agent-usage-export}}\"\nexec \"{exe}\" \"$@\"\n",
            down = work.join("down").display(),
            exe = env!("CARGO_BIN_EXE_agent-usage-export"),
        ),
    )
    .unwrap();
    std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let script_with = |args: &[&str], filevault_checked: bool| {
        let mut command = Command::new("bash");
        if !filevault_checked {
            command.env("MAZIMI_TRAINING_SKIP_FILEVAULT_CHECK", "1");
        }
        command
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../scripts/agent-usage-export.sh"
            ))
            .args(args)
            .env("HOME", &home)
            .env("MAZIMI_TRAINING_NOTIFY", "0")
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("DATABASE_URL", training_database_url())
            .output()
            .unwrap()
    };
    let script = |args: &[&str]| script_with(args, false);

    // FileVault off (a stand-in fdesetup): export and train-prep refuse
    // before touching anything.
    std::fs::write(
        bin.join("fdesetup"),
        "#!/bin/bash\necho 'FileVault is Off.'\n",
    )
    .unwrap();
    std::fs::set_permissions(bin.join("fdesetup"), std::fs::Permissions::from_mode(0o755)).unwrap();
    for args in [&["2026-01-01"][..], &["train-prep"][..]] {
        let out = script_with(args, true);
        assert!(!out.status.success(), "{args:?}");
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("FileVault is not on"));
    }
    assert!(!home.join(".mazimi").exists(), "nothing made");
    let since = (Utc::now() - chrono::Duration::hours(3)).to_rfc3339();
    let out = script(&[&since]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let dir = home.join(".mazimi/training-data");
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&home.join(".mazimi")), 0o700);
    assert_eq!(mode(&dir), 0o700);
    let names = || {
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let pair: Vec<String> = names()
        .into_iter()
        .filter(|n| n.starts_with("agent-usage-"))
        .collect();
    assert_eq!(pair.len(), 2, "{pair:?}");
    let export = dir.join(&pair[0]);
    let salt = std::fs::read_to_string(dir.join(&pair[1])).unwrap();
    assert_eq!(mode(&export), 0o600);
    assert_eq!(mode(&dir.join(&pair[1])), 0o600);
    let users_in = |path: &std::path::Path| -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|l| {
                serde_json::from_str::<Value>(l).unwrap()["user"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    };
    let hash = |user: Uuid| {
        let pool = pool.clone();
        let salt = salt.trim().to_owned();
        async move {
            sqlx::query_scalar::<_, String>("SELECT left(md5($1 || $2::text), 8)")
                .bind(salt)
                .bind(user)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let (stays_hash, withdraws_hash) = (hash(stays).await, hash(withdraws).await);
    assert!(users_in(&export).contains(&withdraws_hash));

    // Leftovers of a crash and stray files.
    for junk in [
        format!("{}.tmp", pair[0]),
        "agent-usage-20260101T000000Z.salt".into(),
        "agent-usage-20260102T000000Z.jsonl".into(),
        "notes.txt".into(),
        ".hidden".into(),
        ".prune.log".into(),
    ] {
        std::fs::write(dir.join(junk), "{}\n").unwrap();
    }
    std::fs::create_dir(dir.join("copy")).unwrap();
    // The daily prune's log lives outside the folder and is cut to its tail.
    let log = home.join(".mazimi/logs/training-prune.log");
    let long: String = (0..40_000).map(|i| format!("line {i}\n")).collect();
    std::fs::write(&log, long).unwrap();
    consent(&pool, withdraws, "withdrawn", "interval '1 minute'").await;
    let out = script(&["train-prep"]);
    let kept = std::fs::read_to_string(&log).unwrap();
    assert_eq!(kept.lines().count(), 200);
    assert!(kept.ends_with("line 39999\n"), "the last lines stay");
    assert_eq!(mode(&home.join(".mazimi/logs")), 0o700);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("{}\n", dir.display()),
        "train-prep prints the folder, nothing else"
    );
    let mut expected = vec![".lock".to_owned(), pair[0].clone(), pair[1].clone()];
    expected.sort();
    assert_eq!(names(), expected, "only the export pair is left");
    let users = users_in(&export);
    assert!(users.contains(&stays_hash));
    assert!(!users.contains(&withdraws_hash), "withdrawn: removed");
    assert_eq!(mode(&export), 0o600);

    // The host unreachable: a file past 12 months still goes (decided from
    // its name); prune and train-prep fail loudly for the rest, train-prep
    // prints nothing, the current file stays.
    std::fs::write(work.join("down"), "").unwrap();
    let old = "agent-usage-20240101T000000Z";
    std::fs::copy(&export, dir.join(format!("{old}.jsonl"))).unwrap();
    std::fs::write(dir.join(format!("{old}.salt")), &salt).unwrap();
    for args in [&["prune"][..], &["train-prep"][..]] {
        let out = script(args);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty(), "{args:?}: nothing on stdout");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("training must not use"), "{stderr}");
    }
    assert_eq!(
        names(),
        expected,
        "the expired pair is deleted without the host"
    );
    std::fs::remove_dir_all(&work).unwrap();
}

/// The export prints no run of a member who has not consented, and a stored
/// file loses a member's lines once the consent is withdrawn or the account
/// deleted; a file leaves 12 months after its export.
#[tokio::test]
async fn the_export_and_stored_files_hold_only_current_consents() {
    let _version = CONSENT_VERSION.read().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let (undecided, _, _) = create_test_user(&base).await;
    let (denied, _, _) = create_test_user(&base).await;
    consent(&pool, denied, "denied", "interval '3 hours'").await;
    let (deferred, _, _) = create_test_user(&base).await;
    consent(&pool, deferred, "deferred", "interval '3 hours'").await;
    let (stays, _, _) = create_test_user(&base).await;
    let (withdraws, _, _) = create_test_user(&base).await;
    let (leaves, _, _) = create_test_user(&base).await;
    let (forgets, _, _) = create_test_user(&base).await;
    for user in [stays, withdraws, leaves, forgets] {
        consent(&pool, user, "granted", "interval '3 hours'").await;
    }
    for user in [undecided, denied, deferred, stays, withdraws, leaves] {
        run(&pool, user, "interval '2 hours'").await;
    }
    let forgotten = run(&pool, forgets, "interval '2 hours'").await;
    let salt = "0123456789abcdef0123456789abcdef";
    let hash = |user: Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT left(md5($1 || $2::text), 8)")
                .bind(salt)
                .bind(user)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    let since = Utc::now() - chrono::Duration::hours(3);
    let exported = api::training_export::rows(&pool, since, salt)
        .await
        .unwrap();
    let users: Vec<String> = exported
        .iter()
        .map(|l| l["user"].as_str().unwrap().to_owned())
        .collect();
    for user in [undecided, denied, deferred] {
        assert!(
            !users.contains(&hash(user).await),
            "not consented: never exported"
        );
    }
    for user in [stays, withdraws, leaves, forgets] {
        assert!(users.contains(&hash(user).await));
    }

    let mut file: Vec<String> = exported.iter().map(Value::to_string).collect();
    file.push("not json".into());
    consent(&pool, withdraws, "withdrawn", "interval '1 minute'").await;
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(leaves)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM assistant_conversations WHERE id = (SELECT conversation_id FROM assistant_runs WHERE id=$1)")
        .bind(forgotten)
        .execute(&pool)
        .await
        .unwrap();
    let kept = api::training_export::keep(&pool, salt, &file)
        .await
        .unwrap();
    let kept_users: Vec<String> = kept
        .iter()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["user"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert!(kept_users.contains(&hash(stays).await));
    assert!(
        !kept_users.contains(&hash(withdraws).await),
        "withdrawn: removed"
    );
    assert!(
        !kept_users.contains(&hash(leaves).await),
        "account deleted: removed"
    );
    assert!(
        !kept_users.contains(&hash(forgets).await),
        "conversation deleted: removed"
    );
    assert!(
        kept.iter().all(|l| file.contains(l)),
        "kept lines are unchanged"
    );
    // Another salt matches nobody: a file's lines are checked with its own.
    let other = api::training_export::keep(&pool, "ffffffffffffffffffffffffffffffff", &file)
        .await
        .unwrap();
    assert!(other.is_empty());

    let now = Utc::now();
    assert!(!api::training_export::expired(
        now - chrono::Duration::days(364),
        now
    ));
    assert!(api::training_export::expired(
        now - chrono::Duration::days(367),
        now
    ));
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
    let _version = CONSENT_VERSION.read().await;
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
