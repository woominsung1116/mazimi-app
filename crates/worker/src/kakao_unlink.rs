//! Kakao 연결 해제 of deleted accounts.
//!
//! Kakao requires a service to unlink a member who withdraws. The account
//! deletion writes the Kakao member number to `kakao_unlink_jobs`
//! (`mazimi_core::accounts::delete_account`; only while
//! `WITHDRAWAL_NUMBERS_ENABLED` is on); this job asks Kakao with the
//! app's admin key and deletes the row once Kakao has unlinked the member.
//! <https://developers.kakao.com/docs/ko/kakaologin/rest-api#unlink>
//!
//! A row is deleted [`KEEP_DAYS`] days after the deletion whatever happened,
//! with or without a key, so a withdrawn member's number never stays.
//! Neither the number nor the key is ever logged.

use anyhow::{Context, Result};
use sqlx::PgPool;
use std::time::Duration;

pub const KAKAO_API: &str = "https://kapi.kakao.com";

/// The longest a Kakao member number outlives its account.
pub const KEEP_DAYS: i32 = 7;

/// Calls per run; the next run goes on with the rest.
const MAX_CALLS: usize = 100;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Unlinked now, or Kakao answered that the member was not linked.
    pub unlinked: u64,
    /// Dropped because the person signed up again: that link is in use.
    pub rejoined: u64,
    /// Failed for this member; tried again later.
    pub retried: u64,
    /// Dropped after [`KEEP_DAYS`] without an unlink.
    pub expired: u64,
    /// Kakao refused the key, or the app's settings do not allow the call.
    pub refused: bool,
    /// Still to be unlinked after this pass.
    pub waiting: i64,
}

impl Summary {
    /// What an operator has to act on; `None` closes the operational event.
    pub fn problem(&self, has_key: bool) -> Option<&'static str> {
        if !has_key {
            // Closes when the last row leaves, by a key or by its period.
            return (self.waiting > 0).then_some(
                "Deleted Kakao accounts wait to be unlinked and KAKAO_ADMIN_KEY is not set; after 7 days they are not unlinked",
            );
        }
        if self.refused {
            Some("Kakao refuses KAKAO_ADMIN_KEY: check the key, its allowed APIs and its allowed IP addresses")
        } else if self.expired > 0 {
            Some("Deleted Kakao accounts were not unlinked in time; their numbers are dropped")
        } else {
            None
        }
    }
}

/// `KAKAO_ADMIN_KEY`; `None` when unset, empty or a placeholder.
pub fn admin_key_from_env() -> Option<String> {
    std::env::var("KAKAO_ADMIN_KEY")
        .ok()
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty() && !key.starts_with("CHANGE_ME"))
}

enum Answer {
    Unlinked,
    Refused,
    Failed,
}

async fn ask(client: &reqwest::Client, api: &str, key: &str, kakao_id: &str) -> Answer {
    let sent = client
        .post(format!("{api}/v1/user/unlink"))
        .header(reqwest::header::AUTHORIZATION, format!("KakaoAK {key}"))
        .form(&[("target_id_type", "user_id"), ("target_id", kakao_id)])
        .send()
        .await;
    let Ok(response) = sent else {
        return Answer::Failed;
    };
    match response.status().as_u16() {
        200 => Answer::Unlinked,
        // An invalid key (401), a key not allowed to call this API or from
        // this address, a suspended app (403): the same for every member.
        401 | 403 => Answer::Refused,
        _ => {
            let code = response
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|body| body["code"].as_i64());
            // -101: this member is not linked to the app (any more).
            if code == Some(-101) {
                Answer::Unlinked
            } else {
                Answer::Failed
            }
        }
    }
}

/// One pass over the due rows. Without a key only the clean-up runs.
pub async fn run(pool: &PgPool, api: &str, key: Option<&str>) -> Result<Summary> {
    let mut summary = Summary {
        expired: sqlx::query(
            "DELETE FROM kakao_unlink_jobs WHERE requested_at < now() - make_interval(days => $1)",
        )
        .bind(KEEP_DAYS)
        .execute(pool)
        .await
        .context("kakao unlink expiry failed")?
        .rows_affected(),
        rejoined: sqlx::query(
            "DELETE FROM kakao_unlink_jobs j USING users u
              WHERE u.auth_provider = 'kakao' AND u.auth_provider_id = j.kakao_id",
        )
        .execute(pool)
        .await
        .context("kakao unlink rejoin check failed")?
        .rows_affected(),
        ..Summary::default()
    };
    if let Some(key) = key {
        unlink_due(pool, api, key, &mut summary).await?;
    }
    summary.waiting = sqlx::query_scalar("SELECT count(*) FROM kakao_unlink_jobs")
        .fetch_one(pool)
        .await
        .context("kakao unlink count failed")?;
    Ok(summary)
}

async fn unlink_due(pool: &PgPool, api: &str, key: &str, summary: &mut Summary) -> Result<()> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("kakao unlink client failed")?;
    for _ in 0..MAX_CALLS {
        // Read one at a time, so a sign-up during this run is seen.
        let due: Option<String> = sqlx::query_scalar(
            "SELECT kakao_id FROM kakao_unlink_jobs j
              WHERE next_attempt_at <= now()
                AND NOT EXISTS (SELECT 1 FROM users u
                     WHERE u.auth_provider = 'kakao' AND u.auth_provider_id = j.kakao_id)
              ORDER BY next_attempt_at LIMIT 1",
        )
        .fetch_optional(pool)
        .await
        .context("kakao unlink lookup failed")?;
        let Some(kakao_id) = due else { break };
        match ask(&client, api, key, &kakao_id).await {
            Answer::Unlinked => {
                sqlx::query("DELETE FROM kakao_unlink_jobs WHERE kakao_id = $1")
                    .bind(&kakao_id)
                    .execute(pool)
                    .await
                    .context("kakao unlink completion failed")?;
                summary.unlinked += 1;
            }
            Answer::Failed => {
                // 10 minutes, doubling up to 6 hours.
                sqlx::query(
                    "UPDATE kakao_unlink_jobs SET attempts = attempts + 1,
                        next_attempt_at = now() + least(interval '10 minutes' * power(2, least(attempts, 10)),
                                                        interval '6 hours')
                      WHERE kakao_id = $1",
                )
                .bind(&kakao_id)
                .execute(pool)
                .await
                .context("kakao unlink retry failed")?;
                summary.retried += 1;
            }
            Answer::Refused => {
                summary.refused = true;
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::State, http::HeaderMap, routing::post, Json, Router};
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};
    use uuid::Uuid;

    const KEY: &str = "test-admin-key";
    /// The tests share the table; each run looks at every row of it.
    static TABLE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    async fn pool() -> PgPool {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .expect("isolated test database is required");
        sqlx::query("DELETE FROM kakao_unlink_jobs")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    type Calls = Arc<Mutex<Vec<(String, String, String)>>>;

    /// A Kakao that gives `answer` to every unlink and notes what it was sent.
    async fn kakao(status: u16, answer: Value) -> (String, Calls) {
        let calls = Calls::default();
        let app = Router::new()
            .route(
                "/v1/user/unlink",
                post(
                    move |State(calls): State<Calls>, headers: HeaderMap, body: String| async move {
                        let header = |name: &str| headers[name].to_str().unwrap().to_owned();
                        calls.lock().unwrap().push((
                            header("authorization"),
                            header("content-type"),
                            body,
                        ));
                        (
                            axum::http::StatusCode::from_u16(status).unwrap(),
                            Json(answer),
                        )
                    },
                ),
            )
            .with_state(calls.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (api, calls)
    }

    fn number() -> String {
        (Uuid::new_v4().as_u128() % 10_000_000_000).to_string()
    }

    async fn member(pool: &PgPool, kakao_id: &str) -> Uuid {
        sqlx::query_scalar(
            "INSERT INTO users (auth_provider, auth_provider_id) VALUES ('kakao', $1) RETURNING id",
        )
        .bind(kakao_id)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    async fn withdraw(pool: &PgPool, kakao_id: &str) {
        let id = member(pool, kakao_id).await;
        assert!(mazimi_core::accounts::delete_account(pool, id, true)
            .await
            .unwrap());
    }

    async fn waiting(pool: &PgPool) -> Vec<(String, i32, bool)> {
        sqlx::query_as("SELECT kakao_id, attempts, next_attempt_at > now() FROM kakao_unlink_jobs")
            .fetch_all(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_withdrawn_member_is_unlinked_as_kakao_documents_it_and_forgotten() {
        let _table = TABLE.lock().await;
        let pool = pool().await;
        let id = number();
        withdraw(&pool, &id).await;
        assert_eq!(waiting(&pool).await, [(id.clone(), 0, false)]);
        let (api, calls) = kakao(200, json!({"id": 1})).await;
        let summary = run(&pool, &api, Some(KEY)).await.unwrap();
        assert_eq!((summary.unlinked, summary.refused), (1, false));
        assert_eq!(
            *calls.lock().unwrap(),
            [(
                format!("KakaoAK {KEY}"),
                "application/x-www-form-urlencoded".to_owned(),
                format!("target_id_type=user_id&target_id={id}"),
            )]
        );
        assert!(waiting(&pool).await.is_empty());
    }

    #[tokio::test]
    async fn a_member_kakao_no_longer_links_is_done_and_an_outage_is_retried_later() {
        let _table = TABLE.lock().await;
        let pool = pool().await;
        withdraw(&pool, &number()).await;
        let (api, _) = kakao(
            400,
            json!({"msg": "NotRegisteredUserException", "code": -101}),
        )
        .await;
        assert_eq!(run(&pool, &api, Some(KEY)).await.unwrap().unlinked, 1);
        assert!(waiting(&pool).await.is_empty());

        let id = number();
        withdraw(&pool, &id).await;
        for (status, answer) in [(500, json!(null)), (400, json!({"code": -10}))] {
            sqlx::query("UPDATE kakao_unlink_jobs SET next_attempt_at = now(), attempts = 0")
                .execute(&pool)
                .await
                .unwrap();
            let (api, calls) = kakao(status, answer).await;
            let summary = run(&pool, &api, Some(KEY)).await.unwrap();
            assert_eq!((summary.unlinked, summary.retried), (0, 1), "{status}");
            assert_eq!(waiting(&pool).await, [(id.clone(), 1, true)]);
            run(&pool, &api, Some(KEY)).await.unwrap();
            assert_eq!(calls.lock().unwrap().len(), 1, "not before its time");
        }
        // Nobody listens there: the same as an outage.
        sqlx::query("UPDATE kakao_unlink_jobs SET next_attempt_at = now(), attempts = 30")
            .execute(&pool)
            .await
            .unwrap();
        let summary = run(&pool, "http://127.0.0.1:9", Some(KEY)).await.unwrap();
        assert_eq!(summary.retried, 1);
        assert_eq!(waiting(&pool).await, [(id, 31, true)]);
    }

    #[tokio::test]
    async fn a_refused_key_stops_the_run_and_keeps_every_row_due() {
        let _table = TABLE.lock().await;
        let pool = pool().await;
        withdraw(&pool, &number()).await;
        withdraw(&pool, &number()).await;
        for (status, code) in [(401, -401), (403, -3)] {
            let (api, calls) = kakao(status, json!({ "code": code })).await;
            let summary = run(&pool, &api, Some(KEY)).await.unwrap();
            assert!(summary.refused);
            assert_eq!(calls.lock().unwrap().len(), 1);
            assert!(waiting(&pool)
                .await
                .iter()
                .all(|(_, attempts, later)| *attempts == 0 && !later));
        }
    }

    #[tokio::test]
    async fn rows_leave_after_their_period_without_a_key_and_when_the_member_is_back() {
        let _table = TABLE.lock().await;
        let pool = pool().await;
        let (old, back, recent) = (number(), number(), number());
        for id in [&old, &back, &recent] {
            withdraw(&pool, id).await;
        }
        sqlx::query("UPDATE kakao_unlink_jobs SET requested_at = now() - interval '7 days 1 minute' WHERE kakao_id = $1")
            .bind(&old)
            .execute(&pool)
            .await
            .unwrap();
        let rejoined = member(&pool, &back).await;
        let summary = run(&pool, "http://127.0.0.1:9", None).await.unwrap();
        assert_eq!((summary.expired, summary.rejoined), (1, 1));
        assert_eq!(summary.waiting, 1);
        assert_eq!(waiting(&pool).await, [(recent, 0, false)]);
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(rejoined)
            .execute(&pool)
            .await
            .unwrap();
    }

    #[test]
    fn the_event_opens_while_somebody_can_act_and_closes_after() {
        let quiet = Summary::default();
        assert!(quiet.problem(true).is_none() && quiet.problem(false).is_none());
        let waiting = Summary {
            waiting: 1,
            ..Summary::default()
        };
        assert!(waiting.problem(false).unwrap().contains("not set"));
        assert!(waiting.problem(true).is_none(), "retried by itself");
        let expired = Summary {
            expired: 1,
            ..Summary::default()
        };
        assert!(expired.problem(true).is_some());
        assert!(expired.problem(false).is_none(), "the last one has left");
        let refused = Summary {
            refused: true,
            waiting: 1,
            ..Summary::default()
        };
        assert!(refused.problem(true).unwrap().contains("refuses"));
    }

    /// Two are due. While Kakao answers for the first, the second signs up
    /// again: their new link must stay.
    #[tokio::test]
    async fn a_member_who_returns_during_the_run_keeps_their_link() {
        let _table = TABLE.lock().await;
        let pool = pool().await;
        let (first, second) = (number(), number());
        withdraw(&pool, &first).await;
        withdraw(&pool, &second).await;
        sqlx::query("UPDATE kakao_unlink_jobs SET next_attempt_at = now() - interval '1 minute' WHERE kakao_id = $1")
            .bind(&first)
            .execute(&pool)
            .await
            .unwrap();
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let app = Router::new().route(
            "/v1/user/unlink",
            post({
                let (pool, asked, second) = (pool.clone(), asked.clone(), second.clone());
                move |body: String| async move {
                    let returns = asked.lock().unwrap().is_empty();
                    asked.lock().unwrap().push(body);
                    if returns {
                        member(&pool, &second).await;
                    }
                    Json(json!({"id": 1}))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let summary = run(&pool, &api, Some(KEY)).await.unwrap();
        assert_eq!(
            *asked.lock().unwrap(),
            [format!("target_id_type=user_id&target_id={first}")]
        );
        assert_eq!((summary.unlinked, summary.waiting), (1, 1));
        // The next run drops the returned member's row.
        let summary = run(&pool, &api, Some(KEY)).await.unwrap();
        assert_eq!((summary.rejoined, summary.waiting), (1, 0));
        assert_eq!(asked.lock().unwrap().len(), 1);
        sqlx::query("DELETE FROM users WHERE auth_provider = 'kakao' AND auth_provider_id = $1")
            .bind(&second)
            .execute(&pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn only_a_kakao_account_leaves_a_number() {
        let _table = TABLE.lock().await;
        let pool = pool().await;
        for provider in ["google", "apple"] {
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO users (auth_provider, auth_provider_id) VALUES ($1, $2) RETURNING id",
            )
            .bind(provider)
            .bind(number())
            .fetch_one(&pool)
            .await
            .unwrap();
            assert!(mazimi_core::accounts::delete_account(&pool, id, true)
                .await
                .unwrap());
            assert!(!mazimi_core::accounts::delete_account(&pool, id, true)
                .await
                .unwrap());
        }
        assert!(waiting(&pool).await.is_empty());
    }
}
