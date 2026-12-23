//! Stores the [`mazimi_core::benefit_signal`] of every published programme in
//! `program_benefit_signals`.
//!
//! The support texts are long and the database is remote, so the database
//! hashes the inputs and only a row whose hash or
//! [`rules_version`](benefit_signal::rules_version) differs from the stored
//! one sends its text. A run after the first reads what ingestion changed.
//!
//! Ordering only: a row not read yet ranks as "unknown", and a failed run
//! keeps the stored rows for the next one.

use anyhow::{Context, Result};
use mazimi_core::benefit_signal::{self, FIELD_CHARS, RAW_KEYS};
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

/// Rows read and written per statement.
const BATCH: i64 = 500;

#[derive(sqlx::FromRow)]
struct InputRow {
    id: Uuid,
    source_type: String,
    summary: Option<String>,
    raw: Value,
    input_hash: String,
}

/// The next changed rows after `$2` in id order.
fn changed_sql() -> String {
    let raw: Vec<String> = RAW_KEYS
        .iter()
        .map(|key| format!("'{key}', left(p.raw_payload->>'{key}', {FIELD_CHARS})"))
        .collect();
    format!(
        "SELECT p.id, p.source_type, i.summary, i.raw, i.input_hash
         FROM current_programs p
         CROSS JOIN LATERAL (
             SELECT jsonb_strip_nulls(jsonb_build_object({raw})) AS raw,
                    CASE WHEN p.source_type IN ('local_welfare', 'national_welfare')
                         THEN left(p.summary, {FIELD_CHARS}) END AS summary
         ) t
         CROSS JOIN LATERAL (
             SELECT t.raw, t.summary,
                    md5(concat_ws(chr(31), p.source_type, t.summary, t.raw::text)) AS input_hash
         ) i
         LEFT JOIN program_benefit_signals s ON s.program_id = p.id
         WHERE ($2::uuid IS NULL OR p.id > $2)
           AND (s.program_id IS NULL OR s.rules_version <> $1 OR s.input_hash <> i.input_hash)
         ORDER BY p.id
         LIMIT {BATCH}",
        raw = raw.join(", ")
    )
}

/// Read every changed row; returns how many were stored.
pub async fn refresh(pool: &PgPool) -> Result<usize> {
    let sql = changed_sql();
    let mut after: Option<Uuid> = None;
    let mut written = 0;
    loop {
        let rows: Vec<InputRow> = sqlx::query_as(&sql)
            .bind(benefit_signal::rules_version())
            .bind(after)
            .fetch_all(pool)
            .await
            .context("benefit signal inputs query failed")?;
        let Some(last) = rows.last() else {
            return Ok(written);
        };
        after = Some(last.id);
        write(pool, &rows).await?;
        written += rows.len();
    }
}

async fn write(pool: &PgPool, rows: &[InputRow]) -> Result<()> {
    let signals: Vec<benefit_signal::Signal> = rows
        .iter()
        .map(|row| benefit_signal::read(&row.source_type, row.summary.as_deref(), &row.raw))
        .collect();
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let kinds: Vec<&str> = signals.iter().map(|s| s.kind.as_str()).collect();
    let amounts: Vec<Option<i32>> = signals
        .iter()
        .map(|s| s.amount.as_ref().map(|a| a.monthly))
        .collect();
    let quotes: Vec<Option<&str>> = signals
        .iter()
        .map(|s| s.amount.as_ref().map(|a| a.quote.as_str()))
        .collect();
    let hashes: Vec<&str> = rows.iter().map(|r| r.input_hash.as_str()).collect();
    // A programme deleted since the read is skipped by the join, not an error.
    sqlx::query(
        "INSERT INTO program_benefit_signals
           (program_id, kind, monthly_amount, amount_quote, rules_version, input_hash, computed_at)
         SELECT u.id, u.kind, u.amount, u.quote, $6, u.hash, now()
         FROM UNNEST($1::uuid[], $2::text[], $3::int[], $4::text[], $5::text[])
              AS u(id, kind, amount, quote, hash)
         JOIN programs p ON p.id = u.id
         ON CONFLICT (program_id) DO UPDATE SET
           kind = EXCLUDED.kind, monthly_amount = EXCLUDED.monthly_amount,
           amount_quote = EXCLUDED.amount_quote, rules_version = EXCLUDED.rules_version,
           input_hash = EXCLUDED.input_hash, computed_at = EXCLUDED.computed_at",
    )
    .bind(&ids)
    .bind(&kinds)
    .bind(&amounts)
    .bind(&quotes)
    .bind(&hashes)
    .bind(benefit_signal::rules_version())
    .execute(pool)
    .await
    .context("benefit signal upsert failed")?;
    Ok(())
}

/// [`refresh`] for the scheduler: a failure is logged and the stored rows
/// stay.
pub async fn refresh_scheduled(pool: &PgPool) {
    match refresh(pool).await {
        Ok(0) => {}
        Ok(written) => tracing::info!(written, "benefit signals refreshed"),
        Err(error) => tracing::error!(
            error = %crate::error_safety::persisted_error(&error),
            "benefit signal refresh failed; stored signals kept"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Stored = (
        String,
        Option<i32>,
        Option<String>,
        chrono::DateTime<chrono::Utc>,
    );

    /// Reads a new row, leaves an unchanged one alone, and reads a row again
    /// when its support text or the rules change.
    #[tokio::test]
    async fn only_changed_rows_are_read_again() {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = PgPool::connect(&url).await.unwrap();
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,
                 regions,region_districts,raw_payload)
             VALUES ('policy','gov_benefits','signal-' || gen_random_uuid(),'청년 수당','active',true,'{}','{}',
                 jsonb_build_object('지원유형','현금','사용자구분','개인','지원내용','월 20만원 지원'))
             RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let stored = || async {
            sqlx::query_as::<_, Stored>(
                "SELECT kind, monthly_amount, amount_quote, computed_at
                 FROM program_benefit_signals WHERE program_id = $1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        };
        refresh(&pool).await.unwrap();
        let first = stored().await;
        refresh(&pool).await.unwrap();
        let unchanged = stored().await;
        sqlx::query(
            "UPDATE programs SET raw_payload = raw_payload || '{\"inqCnt\":\"9\",\"지원내용\":\"상담 지원\"}'
             WHERE id = $1",
        )
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
        refresh(&pool).await.unwrap();
        let changed = stored().await;
        sqlx::query("UPDATE program_benefit_signals SET rules_version = 'old', kind = 'loan' WHERE program_id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        refresh(&pool).await.unwrap();
        let reread = stored().await;
        let published: Option<i32> =
            sqlx::query_scalar("SELECT benefit_amount_monthly FROM programs WHERE id = $1")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap();
        sqlx::query("DELETE FROM programs WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(
            (first.0.as_str(), first.1, first.2.as_deref()),
            ("direct", Some(200_000), Some("월 20만원 지원"))
        );
        assert_eq!(unchanged, first);
        assert_eq!(
            (changed.0.as_str(), changed.1, changed.2),
            ("direct", None, None)
        );
        assert_eq!(reread.0, "direct");
        assert_eq!(published, None, "the published amount is never written");
    }
}
