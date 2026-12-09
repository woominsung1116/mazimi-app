//! Daily behaviour counts for members, rebuilt from raw `behavior_events`.
//!
//! Each run replaces the member rows of the last 14 KST days: the app sends an
//! event at most 7 days late, and the rest covers a week of the job being
//! down. A first run (no member row yet) builds every day there are events
//! for. Older days are never rebuilt, so their counts outlive the raw events
//! the 36-month retention and account deletions remove. Non-member rows are
//! counted by the API at intake and left alone here.
//!
//! A run is skipped when no event arrived since five minutes before the last
//! run (the margin covers a write that committed after that run read). Raw
//! rows removed by an account deletion therefore leave the recent counts
//! until the next event arrives.

use anyhow::{Context, Result};
use mazimi_core::behavior::{DAY_SQL, DIMENSION_SQL};
use sqlx::PgPool;

/// Days rebuilt on every run, counting today.
pub const REBUILD_DAYS: i32 = 14;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CountsSummary {
    pub skipped: bool,
    pub rows_written: u64,
}

pub async fn run(pool: &PgPool) -> Result<CountsSummary> {
    let mut tx = pool.begin().await?;
    // One rebuild at a time; a second worker waits rather than double-counting.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('behavior_daily_counts'))")
        .execute(&mut *tx)
        .await?;
    let due: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT 1 FROM behavior_counts_state) \
             OR EXISTS (SELECT 1 FROM behavior_events WHERE received_at > \
                 (SELECT last_run_at FROM behavior_counts_state) - interval '5 minutes')",
    )
    .fetch_one(&mut *tx)
    .await?;
    if !due {
        tx.commit().await?;
        return Ok(CountsSummary {
            skipped: true,
            rows_written: 0,
        });
    }
    // NULL (no member row yet): everything there is.
    let from: Option<chrono::NaiveDate> = sqlx::query_scalar(
        "SELECT CASE WHEN EXISTS (SELECT 1 FROM behavior_daily_counts WHERE audience = 'member') \
                     THEN (now() AT TIME ZONE 'Asia/Seoul')::date - ($1 - 1) END",
    )
    .bind(REBUILD_DAYS)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM behavior_daily_counts \
         WHERE audience = 'member' AND ($1::date IS NULL OR day >= $1)",
    )
    .bind(from)
    .execute(&mut *tx)
    .await
    .context("behavior count reset failed")?;
    let rows_written = sqlx::query(&format!(
        "INSERT INTO behavior_daily_counts (day, event_type, audience, source, dimension, events, users) \
         SELECT {DAY_SQL}, event_type, 'member', COALESCE(source, ''), {DIMENSION_SQL}, \
                count(*), count(DISTINCT pseudo_id) \
         FROM behavior_events \
         WHERE $1::date IS NULL OR occurred_at >= ($1::date::timestamp AT TIME ZONE 'Asia/Seoul') \
         GROUP BY 1, 2, 4, 5"
    ))
    .bind(from)
    .execute(&mut *tx)
    .await
    .context("behavior count rebuild failed")?
    .rows_affected();
    sqlx::query(
        "INSERT INTO behavior_counts_state (id, last_run_at) VALUES (true, now()) \
         ON CONFLICT (id) DO UPDATE SET last_run_at = EXCLUDED.last_run_at",
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(CountsSummary {
        skipped: false,
        rows_written,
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

    async fn member(pool: &PgPool) -> (Uuid, Uuid) {
        let user: Uuid = sqlx::query_scalar(
            "INSERT INTO users (auth_provider, auth_provider_id) VALUES ('test', $1) RETURNING id",
        )
        .bind(Uuid::new_v4().to_string())
        .fetch_one(pool)
        .await
        .unwrap();
        let pseudo = sqlx::query_scalar("SELECT behavior_pseudo_id($1)")
            .bind(user)
            .fetch_one(pool)
            .await
            .unwrap();
        (user, pseudo)
    }

    #[tokio::test]
    async fn rebuilds_member_counts_and_keeps_them_after_raw_rows_go() {
        let pool = pool().await;
        let purpose = format!("test_{}", Uuid::new_v4().simple());
        let (a_user, a) = member(&pool).await;
        let (b_user, b) = member(&pool).await;
        let attrs = serde_json::json!({ "purpose": purpose, "result_bucket": "0" });
        for pseudo in [a, a, b] {
            sqlx::query(
                "INSERT INTO behavior_events (event_id, pseudo_id, event_type, attrs, occurred_at)
                 VALUES (gen_random_uuid(), $1, 'search_failed', $2, now())",
            )
            .bind(pseudo)
            .bind(&attrs)
            .execute(&pool)
            .await
            .unwrap();
        }
        let count = |pool: PgPool, purpose: String| async move {
            sqlx::query_as::<_, (i64, Option<i64>)>(
                "SELECT events, users FROM behavior_daily_counts
                 WHERE audience='member' AND event_type='search_failed' AND dimension=$1",
            )
            .bind(purpose)
            .fetch_optional(&pool)
            .await
            .unwrap()
        };

        run(&pool).await.unwrap();
        assert_eq!(
            count(pool.clone(), purpose.clone()).await,
            Some((3, Some(2)))
        );
        // A second run replaces, never adds.
        run(&pool).await.unwrap();
        assert_eq!(
            count(pool.clone(), purpose.clone()).await,
            Some((3, Some(2)))
        );

        // A deleted account's raw events go; today's count is rebuilt without
        // them.
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(b_user)
            .execute(&pool)
            .await
            .unwrap();
        run(&pool).await.unwrap();
        assert_eq!(
            count(pool.clone(), purpose.clone()).await,
            Some((2, Some(1)))
        );

        // A day older than the rebuild window keeps its count after its raw
        // rows are deleted (36-month retention).
        let old_day = format!("test_{}", Uuid::new_v4().simple());
        sqlx::query(
            "INSERT INTO behavior_daily_counts (day, event_type, audience, dimension, events, users)
             VALUES ((now() AT TIME ZONE 'Asia/Seoul')::date - 400, 'search_failed', 'member', $1, 7, 6)",
        )
        .bind(&old_day)
        .execute(&pool)
        .await
        .unwrap();
        run(&pool).await.unwrap();
        assert_eq!(
            count(pool.clone(), old_day.clone()).await,
            Some((7, Some(6)))
        );

        // Nothing arrived since the last run: skipped, counts untouched.
        sqlx::query("UPDATE behavior_counts_state SET last_run_at = now() + interval '10 minutes'")
            .execute(&pool)
            .await
            .unwrap();
        let summary = run(&pool).await.unwrap();
        assert!(summary.skipped, "{summary:?}");
        assert_eq!(
            count(pool.clone(), purpose.clone()).await,
            Some((2, Some(1)))
        );
        sqlx::query("UPDATE behavior_counts_state SET last_run_at = now()")
            .execute(&pool)
            .await
            .unwrap();

        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(a_user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM behavior_daily_counts WHERE dimension = ANY($1)")
            .bind(vec![purpose, old_day])
            .execute(&pool)
            .await
            .unwrap();
    }
}
