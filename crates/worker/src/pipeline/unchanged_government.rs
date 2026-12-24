//! A daily government catalogue has more than ten thousand records.
//! Avoid several database round trips per unchanged row. Updates, repairs,
//! detail changes and duplicate handling stay on the per-record path.
use super::*;
use crate::sources::{gov_benefits::detail_documents, record_hash};
use serde_json::json;

const GOV: &str = "gov_benefits";
const BATCH: usize = 100;

/// Only fresh, already validated identical records are eligible. A batch
/// updates snapshots and writes the audit trail atomically. The run's full
/// seen set, totals and lifecycle processing are unaffected.
pub(super) async fn refresh(
    pool: &PgPool,
    run_id: Uuid,
    records: &[&RawRecord],
) -> HashSet<String> {
    let mut done = HashSet::new();
    for chunk in records.chunks(BATCH) {
        match apply(pool, run_id, chunk).await {
            Ok(ids) => done.extend(ids),
            Err(e) => {
                warn!(error = %persisted_error(&e), "government batch deferred to individual processing");
                break;
            }
        }
    }
    done
}

async fn apply(pool: &PgPool, run_id: Uuid, chunk: &[&RawRecord]) -> Result<Vec<String>> {
    let input: Vec<_> = chunk
        .iter()
        .filter_map(|record| {
            let body = &record.payload;
            let mut normalized = normalize_gov_benefits(body);
            if body.get("서비스ID")?.as_str()? != record.source_id
                || validate_normalized_program(&mut normalized).is_err()
            {
                return None;
            }
            Some(json!({
                "sid": record.source_id,
                "digest": record_hash(GOV, body),
                "kind": normalized.program_type,
                "regions": normalized.regions,
                "note": normalized.scope_note,
                "body": body,
                "documents": detail_documents(body)
            }))
        })
        .collect();
    if input.is_empty() {
        return Ok(Vec::new());
    }
    // The hash excludes detail and counters. Compare the full snapshot
    // except its counter too. Missing detail must retain a previous detail.
    // Compare the programme as well to preserve the side-data backfill.
    // v10/v11 -> v12 changed only classification and v12 -> v13 only the
    // regions of unknown-scope rows. If the persisted representations agree
    // with v13 on both, advance the two version stamps together.
    // Anything else, including a later version bump, takes the full path.
    let ids = sqlx::query_scalar(
        "WITH incoming AS (
            SELECT * FROM jsonb_to_recordset($1::jsonb)
            AS i(sid text, digest text, body jsonb, documents text, kind text, regions text[], note text)
         ), eligible AS MATERIALIZED (
            SELECT s.id AS snapshot_id, p.id AS pid, s.normalizer_version AS version, i.body
              FROM incoming i JOIN programs p
                ON p.source_type = 'gov_benefits' AND p.source_id = i.sid
              JOIN source_snapshots s ON s.source_name = 'gov_benefits' AND s.source_id = i.sid
             WHERE s.content_hash = i.digest AND p.is_active
               AND s.normalizer_version = p.normalizer_version
               AND (s.normalizer_version = $2 OR (
                     $2 = 13 AND s.normalizer_version IN (10, 11, 12)
                     AND p.regions = i.regions
                     AND p.normalized_payload->>'scope_note' IS NOT DISTINCT FROM i.note
                     AND p.raw_payload - '조회수' = i.body - '조회수'
                     AND p.program_type = i.kind AND p.benefit_category = i.kind
                     AND p.normalized_payload->>'program_type' = i.kind
                     AND p.normalized_payload->>'benefit_category' = i.kind))
               AND p.retirement_reason IS NULL AND p.source_missing_runs = 0
               AND s.raw_payload - '조회수' = i.body - '조회수'
               AND (i.body->'detail' IS NOT DISTINCT FROM p.raw_payload->'detail')
               AND (i.documents IS NULL OR p.submission_documents = i.documents)
             FOR UPDATE OF s, p SKIP LOCKED
         ), promoted AS (
            UPDATE programs p SET normalizer_version = $2
              FROM eligible e
             WHERE e.version <> $2 AND p.id = e.pid
             RETURNING p.id
         ), touched AS (
            UPDATE source_snapshots s
               SET raw_payload = e.body, fetched_at = now(), normalizer_version = $2
              FROM eligible e LEFT JOIN promoted a ON a.id = e.pid
             WHERE s.id = e.snapshot_id AND (e.version = $2 OR a.id IS NOT NULL)
             RETURNING s.source_id
         )
         INSERT INTO ingestion_items(id,run_id,source_id,status,created_at)
         SELECT gen_random_uuid(),$3,source_id,'unchanged',now() FROM touched
         ON CONFLICT (run_id, source_id) DO UPDATE SET status = EXCLUDED.status
         RETURNING source_id",
    )
    .bind(serde_json::Value::Array(input))
    .bind(normalizer_version(GOV))
    .bind(run_id)
    .fetch_all(pool)
    .await?;
    Ok(ids)
}
