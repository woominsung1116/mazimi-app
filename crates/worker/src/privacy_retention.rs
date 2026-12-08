//! Retention of records the privacy policy gives a fixed period.
//!
//! - `admin_access_logs`: admin API access log, one year
//!   (개인정보의 안전성 확보조치 기준 제8조). Only rows past the year go.

use anyhow::{Context, Result};
use sqlx::PgPool;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RetentionSummary {
    pub admin_access_logs_deleted: u64,
}

pub async fn run(pool: &PgPool) -> Result<RetentionSummary> {
    let admin_access_logs_deleted =
        sqlx::query("DELETE FROM admin_access_logs WHERE accessed_at < now() - interval '1 year'")
            .execute(pool)
            .await
            .context("admin access log retention failed")?
            .rows_affected();
    Ok(RetentionSummary {
        admin_access_logs_deleted,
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
        assert!(summary.admin_access_logs_deleted >= 1, "{summary:?}");

        let kept: i64 =
            sqlx::query_scalar("SELECT count(*) FROM admin_access_logs WHERE admin_id=$1")
                .bind(admin)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(kept, 1, "a log younger than a year stays");

        sqlx::query("DELETE FROM admin_access_logs WHERE admin_id=$1")
            .bind(admin)
            .execute(&pool)
            .await
            .unwrap();
    }
}
