//! Preview and replay current notices that would move to a different type.
//! Leave every unchanged version stamp to the next regular ingestion.
use super::{
    infer_gov_program_type, normalizer_version, replay_snapshots, scholarship_program_type,
    RenormalizationSummary,
};
use anyhow::{bail, ensure, Result};
use futures_util::TryStreamExt;
use serde::Serialize;
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Default, Serialize)]
pub struct TypeChanges {
    pub changes: BTreeMap<String, usize>,
    pub applied: Option<RenormalizationSummary>,
    #[serde(skip)]
    ids: Vec<Uuid>,
}

/// Only the reviewed classification upgrades are supported. Stream the
/// few fields read by the production classifier; full payloads (including
/// detail documents) are fetched by the normal replay only for changed rows.
async fn select(conn: &mut PgConnection, source: &str, limit: usize) -> Result<TypeChanges> {
    ensure!(
        (1..=100_000).contains(&limit),
        "limit must be between 1 and 100000"
    );
    let version = normalizer_version(source);
    let first = match (source, version) {
        ("gov_benefits", 13) => 10,
        ("scholarship", 10) => 8,
        ("national_welfare", 4) => 3,
        ("local_welfare", 7) => 6,
        _ => bail!("no reviewed type upgrade for this source and version"),
    };
    let sql = format!(
        "SELECT s.id, p.program_type, p.benefit_category,
            CASE WHEN s.source_name='gov_benefits' THEN jsonb_build_object(
                '서비스명',s.raw_payload->'서비스명','지원유형',s.raw_payload->'지원유형',
                '지원대상',s.raw_payload->'지원대상','서비스분야',s.raw_payload->'서비스분야',
                '서비스목적요약',s.raw_payload->'서비스목적요약')
                WHEN s.source_name IN ('national_welfare','local_welfare')
                THEN s.raw_payload - 'detail'
            ELSE jsonb_build_object('상품명',s.raw_payload->'상품명','상품구분',s.raw_payload->'상품구분')
            END
         FROM source_snapshots s JOIN current_programs p
           ON p.source_type=s.source_name AND p.source_id=s.source_id
         WHERE s.source_name=$1 AND s.normalizer_version >= $2 AND s.normalizer_version < $3
           AND p.normalizer_version=s.normalizer_version AND {}
         ORDER BY s.fetched_at, s.source_id",
        mazimi_core::currently_available_sql("p.", "now()")
    );
    let mut rows = sqlx::query_as::<_, (Uuid, String, Option<String>, Value)>(&sql)
        .bind(source)
        .bind(first)
        .bind(version)
        .fetch(conn);
    let mut result = TypeChanges::default();
    while let Some((id, old, category, payload)) = rows.try_next().await? {
        let new = match source {
            "gov_benefits" => infer_gov_program_type(&payload),
            "national_welfare" => crate::sources::national_welfare::national_welfare_type(&payload),
            "local_welfare" => crate::sources::local_welfare::local_welfare_type(&payload),
            _ => scholarship_program_type(&payload).to_owned(),
        };
        if old == new && category.as_deref() == Some(&new) {
            continue;
        }
        *result.changes.entry(format!("{old} -> {new}")).or_default() += 1;
        result.ids.push(id);
        if result.ids.len() == limit {
            break;
        }
    }
    Ok(result)
}

pub async fn renormalize_changed_types(
    pool: &PgPool,
    source: &str,
    limit: usize,
    preview: bool,
) -> Result<TypeChanges> {
    let mut result = {
        let mut conn = pool.acquire().await?;
        select(&mut conn, source, limit).await?
    };
    if !preview {
        result.applied = Some(if result.ids.is_empty() {
            RenormalizationSummary::default()
        } else {
            // Recheck availability and version before the ordinary audited
            // replay. Never pass an unscoped list or fall back to all rows.
            replay_snapshots(pool, Some(source), limit, true, Some(&result.ids)).await?
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::stale_snapshots_sql;

    #[tokio::test]
    async fn type_changes_filter_before_limit_and_recheck_availability() {
        use serde_json::json;
        use sqlx::Connection;
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let mut conn = PgConnection::connect(&url).await.unwrap();
        let mut tx = conn.begin().await.unwrap();
        assert!(select(&mut tx, "youth_center", 1).await.is_err());
        assert!(select(&mut tx, "gov_benefits", 0).await.is_err());
        for (source, previous, old, new, row) in [
            (
                "gov_benefits",
                10,
                "benefit",
                "scholarship",
                json!({"서비스명":"교육지원","지원대상":"대학생","서비스목적요약":"대학 등록금 지원"}),
            ),
            (
                "gov_benefits",
                11,
                "benefit",
                "scholarship",
                json!({"서비스명":"학자금 지원","지원대상":"학생"}),
            ),
            (
                "scholarship",
                8,
                "scholarship",
                "financial_product",
                json!({"상품명":"군인 자녀 대학 학자금 대부","상품구분":"학자금"}),
            ),
            (
                "national_welfare",
                3,
                "welfare",
                "scholarship",
                json!({"servNm":"국가장학금","servDgst":"대학 등록금을 지원합니다."}),
            ),
            (
                "local_welfare",
                6,
                "welfare",
                "scholarship",
                json!({"servNm":"전입 대학생 장학금","servDgst":"정착을 돕습니다."}),
            ),
        ] {
            let tag = Uuid::new_v4().simple().to_string();
            let mut expected = Vec::new();
            for (i, key) in ["archived", "unchanged", "current", "future", "new", "new2"]
                .iter()
                .enumerate()
            {
                let id = format!("{tag}-{i}");
                let version = if *key == "current" {
                    normalizer_version(source)
                } else {
                    previous
                };
                let snapshot: Uuid = sqlx::query_scalar(
                "INSERT INTO source_snapshots(source_name,source_id,content_hash,raw_payload,normalizer_version,fetched_at)
                 VALUES ($1,$2,'test',$3,$4,'1800-01-01') RETURNING id")
                .bind(source).bind(&id).bind(&row).bind(version)
                .fetch_one(&mut *tx).await.unwrap();
                sqlx::query(
                "INSERT INTO programs(source_type,source_id,program_type,benefit_category,title,normalizer_version,program_status,is_active,application_start_at)
                 VALUES ($1,$2,$3,$3,'분류 점검',$4,'open',$5,CASE WHEN $6 THEN now()+interval '1 day' END)")
                .bind(source).bind(id).bind(if *key=="unchanged" {new} else {old})
                .bind(version).bind(*key!="archived").bind(*key=="future")
                .execute(&mut *tx).await.unwrap();
                if key.starts_with("new") {
                    expected.push(snapshot);
                }
            }
            let changes = select(&mut tx, source, 1).await.unwrap();
            assert_eq!(changes.ids, expected[..1]);
            assert_eq!(changes.changes[&format!("{old} -> {new}")], 1);
            // The second matching item must never replace a selected notice
            // that was closed after preview.
            sqlx::query(
                "UPDATE programs SET is_active=false WHERE source_type=$1 AND source_id=$2",
            )
            .bind(source)
            .bind(format!("{tag}-4"))
            .execute(&mut *tx)
            .await
            .unwrap();
            let rows: Vec<String> = sqlx::query_scalar(&stale_snapshots_sql(true))
                .bind(source)
                .bind(normalizer_version(source))
                .bind(1_i64)
                .bind(&changes.ids)
                .fetch_all(&mut *tx)
                .await
                .unwrap();
            assert!(rows.is_empty());
            sqlx::query(
                "UPDATE programs SET is_active=false WHERE source_type=$1 AND source_id=$2",
            )
            .bind(source)
            .bind(format!("{tag}-5"))
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        tx.rollback().await.unwrap();
    }
}
