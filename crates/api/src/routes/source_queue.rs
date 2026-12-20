//! The work queue is derived from actionable holds and recent leads, not
//! the history of URLs the crawler knows. In particular, a previously
//! approved page can have a new open hold on one of its programmes.
use super::discovery::{bad_request, validate_pagination, CandidateQuery};
use crate::{auth::AdminUser, errors::internal_error};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Utc};
use mazimi_worker::candidate_quality::{fresh_lead_sql, skip_title, today, LEAD_EVIDENCE_SQL};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

type ApiError = (StatusCode, Json<Value>);
const FILTERS: [&str; 4] = [
    "review",
    "change_review",
    "unreachable_review",
    "verification_due",
];

#[derive(FromRow, Serialize)]
pub(super) struct Pending {
    id: Uuid,
    domain: String,
    title: String,
    status: String,
    review_at: DateTime<Utc>,
    pub(super) program_ids: Vec<Uuid>,
}

/// The effective deadline deliberately excludes source_review_due_at:
/// that date is a reason to review, not a reason to retire a benefit.
pub(super) async fn pending(pool: &PgPool) -> Result<Vec<Pending>, sqlx::Error> {
    let mut items = sqlx::query_as::<_, Pending>(&format!(
        r#"WITH holds AS (
            SELECT m.candidate_id, m.program_id, p.title, m.verification_state, h.created_at
            FROM program_source_holds h
            JOIN program_source_monitors m USING (program_id,candidate_id)
            JOIN programs p ON p.id=m.program_id
            WHERE h.resolved_at IS NULL AND h.hold_reason <> 'publisher_optout'
              AND m.verification_state IN ('change_detected','unreachable','review_due')
              AND p.retirement_reason IS NULL AND p.program_status <> 'closed'
              AND coalesce(least(p.deadline_at,p.application_end_at,p.benefit_valid_until),
                           'infinity'::timestamptz) > now()
         ), active AS (
            SELECT candidate_id,
                (array_agg(title ORDER BY created_at DESC,program_id))[1] AS title,
                CASE WHEN bool_or(verification_state='change_detected') THEN 'change_review'
                     WHEN bool_or(verification_state='unreachable') THEN 'unreachable_review'
                     ELSE 'verification_due' END AS status,
                max(created_at) AS review_at, array_agg(DISTINCT program_id) AS program_ids
            FROM holds GROUP BY candidate_id
         ), leads AS (
            SELECT c.id AS candidate_id, coalesce(nullif(trim(o.title),''),
                    nullif(trim(c.extracted_payload->>'title'),''),nullif(trim(c.page_title),'')) AS title,
                'review'::text AS status, {LEAD_EVIDENCE_SQL} AS review_at,
                ARRAY[]::uuid[] AS program_ids, c.discovered_via
            FROM benefit_source_candidates c
            LEFT JOIN LATERAL (
                SELECT e.display->>'title' AS title FROM corporate_intake_offers e
                WHERE e.candidate_id=c.id AND e.kind='new_offer' AND e.status='observed'
                  AND e.last_seen_at >= now()-interval '30 days'
                ORDER BY e.last_seen_at DESC, e.id LIMIT 1
            ) o ON true
            WHERE c.status='review' AND c.program_id IS NULL AND c.candidate_kind<>'index'
              AND {fresh}
              AND NOT EXISTS (SELECT 1 FROM program_source_monitors m WHERE m.candidate_id=c.id)
              AND NOT EXISTS (SELECT 1 FROM program_source_holds h WHERE h.candidate_id=c.id)
              AND NOT EXISTS (SELECT 1 FROM corporate_doors dr WHERE dr.candidate_id=c.id)
         )
         SELECT c.id, d.domain, left(coalesce(a.title,nullif(trim(d.organization_name),''),d.domain),250) AS title,
                a.status, a.review_at, a.program_ids
         FROM (
            SELECT * FROM active
            UNION ALL
            SELECT candidate_id,title,status,review_at,program_ids FROM leads
            WHERE title IS NOT NULL OR discovered_via IN ('manual','user_submission','partner_api')
         ) a
         JOIN benefit_source_candidates c ON c.id=a.candidate_id
         JOIN benefit_source_domains d ON d.id=c.domain_id
         WHERE a.status <> 'review' OR (d.is_active AND d.verification_status='verified')
         ORDER BY a.review_at DESC, c.id"#,
        fresh = fresh_lead_sql()
    )).fetch_all(pool).await?;
    let on = today();
    items.retain(|row| row.status != "review" || !skip_title(&row.title, on));
    Ok(items)
}

/// Filter before pagination. Send only the rows for this page, never
/// underlying full text or the original URLs of discarded search hits.
pub async fn list(
    _admin: AdminUser,
    State(pool): State<PgPool>,
    Query(params): Query<CandidateQuery>,
) -> Result<Json<Value>, ApiError> {
    let (requested, per_page) = validate_pagination(params.page, params.per_page, 30, 100)?;
    let status = params.status.as_deref().unwrap_or("all");
    if status != "all" && !FILTERS.contains(&status) {
        return Err(bad_request("Invalid review queue filter"));
    }
    let mut items = pending(&pool).await.map_err(internal_error)?;
    let mut counts = json!({"all":items.len()});
    for key in FILTERS {
        counts[key] = json!(items.iter().filter(|i| i.status == key).count());
    }
    if status != "all" {
        items.retain(|i| i.status == status);
    }
    let total = items.len() as i64;
    // Resolving the last item of the last page returns the previous page.
    let page = requested.min(((total + per_page - 1) / per_page).max(1));
    let start = (page - 1) * per_page;
    let end = (start + per_page).min(total);
    Ok(Json(json!({
        "items": &items[start as usize..end as usize],
        "counts": counts, "total": total, "page": page,
        "per_page":per_page, "has_next":end<total
    })))
}
