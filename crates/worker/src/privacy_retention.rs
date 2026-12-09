//! Retention of records the privacy policy gives a fixed period.
//!
//! - `expo_push_tickets`: push send results, 30 days after the send. The
//!   receipt check waits on a pending ticket for 48 hours, then marks it
//!   unconfirmed, so a row this old is never read again. A deleted account's
//!   tickets go with the account (foreign key ON DELETE CASCADE).
//! - `admin_access_logs`: admin API access log, one year
//!   (개인정보의 안전성 확보조치 기준 제8조). Only rows past the year go.
//! - `behavior_events`: a member's raw app events, 36 months after the event
//!   (rolling). A deleted account's events go with its pseudonym (ON DELETE
//!   CASCADE). Daily counts (`behavior_daily_counts`) stay.
//! - `behavior_anonymous_receipts`: ids of counted non-member events, 8 days
//!   (the app retries an event for at most 7).

use anyhow::{Context, Result};
use sqlx::PgPool;

pub const PUSH_TICKET_RETENTION_DAYS: i32 = 30;
pub const BEHAVIOR_EVENT_RETENTION_MONTHS: i32 = 36;
pub const ANONYMOUS_RECEIPT_RETENTION_DAYS: i32 = 8;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RetentionSummary {
    pub push_tickets_deleted: u64,
    pub admin_access_logs_deleted: u64,
    pub behavior_events_deleted: u64,
    pub anonymous_receipts_deleted: u64,
}

pub async fn run(pool: &PgPool) -> Result<RetentionSummary> {
    let push_tickets_deleted = sqlx::query(
        "DELETE FROM expo_push_tickets WHERE created_at < now() - make_interval(days => $1)",
    )
    .bind(PUSH_TICKET_RETENTION_DAYS)
    .execute(pool)
    .await
    .context("push ticket retention failed")?
    .rows_affected();
    let admin_access_logs_deleted =
        sqlx::query("DELETE FROM admin_access_logs WHERE accessed_at < now() - interval '1 year'")
            .execute(pool)
            .await
            .context("admin access log retention failed")?
            .rows_affected();
    let behavior_events_deleted = sqlx::query(
        "DELETE FROM behavior_events WHERE occurred_at < now() - make_interval(months => $1)",
    )
    .bind(BEHAVIOR_EVENT_RETENTION_MONTHS)
    .execute(pool)
    .await
    .context("behavior event retention failed")?
    .rows_affected();
    let anonymous_receipts_deleted = sqlx::query(
        "DELETE FROM behavior_anonymous_receipts \
         WHERE received_at < now() - make_interval(days => $1)",
    )
    .bind(ANONYMOUS_RECEIPT_RETENTION_DAYS)
    .execute(pool)
    .await
    .context("anonymous event receipt retention failed")?
    .rows_affected();
    Ok(RetentionSummary {
        push_tickets_deleted,
        admin_access_logs_deleted,
        behavior_events_deleted,
        anonymous_receipts_deleted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    async fn pool() -> PgPool {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .expect("isolated test database is required")
    }

    #[tokio::test]
    async fn deletes_only_rows_past_their_period() {
        let pool = pool().await;
        let tag = Uuid::new_v4().to_string();
        for (suffix, age, status) in [
            ("old-ok", "31 days", "ok"),
            ("old-pending", "31 days", "pending"),
            ("recent-ok", "29 days", "ok"),
            ("recent-pending", "1 hour", "pending"),
        ] {
            sqlx::query(
                "INSERT INTO expo_push_tickets (ticket_id, expo_token, status, created_at)
                 VALUES ($1, 'ExponentPushToken[test]', $2, now() - $3::interval)",
            )
            .bind(format!("{tag}-{suffix}"))
            .bind(status)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }
        let admin = Uuid::new_v4();
        for age in ["366 days", "364 days"] {
            sqlx::query(
                "INSERT INTO admin_access_logs (admin_id, method, path, status, accessed_at)
                 VALUES ($1, 'GET', '/api/v1/admin/stats', 200, now() - $2::interval)",
            )
            .bind(admin)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }

        let summary = run(&pool).await.unwrap();
        assert!(summary.push_tickets_deleted >= 2, "{summary:?}");
        assert!(summary.admin_access_logs_deleted >= 1, "{summary:?}");

        let tickets: Vec<String> = sqlx::query_scalar(
            "SELECT ticket_id FROM expo_push_tickets WHERE ticket_id LIKE $1 ORDER BY ticket_id",
        )
        .bind(format!("{tag}-%"))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            tickets,
            [format!("{tag}-recent-ok"), format!("{tag}-recent-pending")]
        );

        let kept: i64 =
            sqlx::query_scalar("SELECT count(*) FROM admin_access_logs WHERE admin_id=$1")
                .bind(admin)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(kept, 1, "a log younger than a year stays");

        sqlx::query("DELETE FROM expo_push_tickets WHERE ticket_id LIKE $1")
            .bind(format!("{tag}-%"))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM admin_access_logs WHERE admin_id=$1")
            .bind(admin)
            .execute(&pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn behavior_events_go_after_36_months_and_receipts_after_8_days() {
        let pool = pool().await;
        let user: Uuid = sqlx::query_scalar(
            "INSERT INTO users (auth_provider, auth_provider_id) VALUES ('test', $1) RETURNING id",
        )
        .bind(Uuid::new_v4().to_string())
        .fetch_one(&pool)
        .await
        .unwrap();
        // Made directly: before the policy's 시행일 the signup trigger records
        // nothing (migration 20261209950001).
        let pseudo: Uuid = sqlx::query_scalar("SELECT behavior_pseudo_id($1)")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
        let old = Uuid::new_v4();
        let kept = Uuid::new_v4();
        for (id, age) in [(old, "36 months 1 day"), (kept, "35 months 28 days")] {
            sqlx::query(
                "INSERT INTO behavior_events (event_id, pseudo_id, event_type, occurred_at)
                 VALUES ($1, $2, 'app_open', now() - $3::interval)",
            )
            .bind(id)
            .bind(pseudo)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }
        let (old_receipt, kept_receipt) = (Uuid::new_v4(), Uuid::new_v4());
        for (id, age) in [(old_receipt, "8 days 1 hour"), (kept_receipt, "7 days")] {
            sqlx::query(
                "INSERT INTO behavior_anonymous_receipts (event_id, received_at)
                 VALUES ($1, now() - $2::interval)",
            )
            .bind(id)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }

        let summary = run(&pool).await.unwrap();
        assert!(summary.behavior_events_deleted >= 1, "{summary:?}");
        assert!(summary.anonymous_receipts_deleted >= 1, "{summary:?}");

        let left: Vec<Uuid> = sqlx::query_scalar(
            "SELECT event_id FROM behavior_events WHERE event_id = ANY($1) ORDER BY event_id",
        )
        .bind(vec![old, kept])
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(left, vec![kept], "only the event past 36 months goes");
        let receipts: Vec<Uuid> = sqlx::query_scalar(
            "SELECT event_id FROM behavior_anonymous_receipts WHERE event_id = ANY($1)",
        )
        .bind(vec![old_receipt, kept_receipt])
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(receipts, vec![kept_receipt]);

        // Account deletion takes the pseudonym and every raw event with it.
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        let rows: i64 =
            sqlx::query_scalar("SELECT count(*) FROM behavior_events WHERE pseudo_id=$1")
                .bind(pseudo)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(rows, 0);
        sqlx::query("DELETE FROM behavior_anonymous_receipts WHERE event_id=$1")
            .bind(kept_receipt)
            .execute(&pool)
            .await
            .unwrap();
    }
}
