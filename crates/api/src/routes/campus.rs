use axum::{
    extract::{Query, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    Extension, Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::PgPool;
type Error = (StatusCode, Json<Value>);

use crate::services::profile_validation::resolve_university;
use crate::services::standing::{Asked, Standing};
use mazimi_core::models::Place;

pub async fn universities(State(pool): State<PgPool>) -> Result<Json<Value>, Error> {
    let items = sqlx::query_as::<_, (String, String, Option<String>, Vec<String>)>(
        "SELECT id,name,region,aliases FROM universities WHERE is_active ORDER BY region,name",
    )
    .fetch_all(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    Ok(Json(
        json!({"items":items.into_iter().map(|(id,name,region,aliases)|json!({"id":id,"name":name,"region":region,"aliases":aliases})).collect::<Vec<_>>()}),
    ))
}
#[derive(Deserialize)]
pub struct CampusQuery {
    /// A guest's school, picked at onboarding and kept on the device. Ignored
    /// for a signed-in member (see [`viewer`]), who may omit it.
    #[serde(default)]
    school: String,
    q: Option<String>,
    enrollment_status: Option<String>,
    page: Option<i64>,
}

/// What the 대학 tab shows the caller.
enum Viewer {
    /// A member whose saved profile names a recognised school
    /// (`universities.id`): its own offers plus the common ones.
    School(String),
    /// The common offers only, flagged `school_required`: a member whose
    /// profile names no recognised school, or a guest. A school saved in a
    /// member's profile is the only key to a school's own offers (audit
    /// 2026-12-09 #9): a guest's `school` parameter is anyone's claim.
    CommonOnly,
    /// A guest naming a school that is no university: nothing.
    UnknownGuestSchool,
}

/// A signed-in member's school is the one saved in their profile
/// (`user_profiles.school_name`) and any `school` parameter is ignored, so
/// nobody browses another school's student-only offers by naming it. A
/// guest's school lives on the device: it must still name a real university
/// to see the common offers for students, and never unlocks a school's own
/// offers. An invalid or expired token is a guest, as on the catalogue
/// list. Membership itself is self-reported.
async fn viewer(
    pool: &PgPool,
    secret: &crate::JwtSecret,
    headers: &HeaderMap,
    param: &str,
) -> Result<Viewer, Error> {
    let Some(user) = crate::auth::bearer_user(headers, &secret.0) else {
        let param = param.trim();
        if param.is_empty() || param.chars().count() > 200 {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({"error":"학교를 선택해 주세요."})),
            ));
        }
        return Ok(match resolve_university(pool, param).await? {
            Some(_) => Viewer::CommonOnly,
            None => Viewer::UnknownGuestSchool,
        });
    };
    let school = sqlx::query_scalar::<_, Option<String>>(
        "SELECT school_name FROM user_profiles WHERE user_id = $1",
    )
    .bind(user)
    .fetch_optional(pool)
    .await
    .map_err(crate::errors::internal_error)?
    .flatten();
    let Some(school) = school.filter(|s| !s.trim().is_empty()) else {
        return Ok(Viewer::CommonOnly);
    };
    Ok(resolve_university(pool, school.trim())
        .await?
        .map_or(Viewer::CommonOnly, |school| Viewer::School(school.id)))
}

pub async fn programs(
    State(pool): State<PgPool>,
    State(secret): State<crate::JwtSecret>,
    State(searches): State<crate::limits::SearchShare>,
    Extension(client): Extension<crate::limits::Client>,
    headers: HeaderMap,
    Query(query): Query<CampusQuery>,
) -> Result<(HeaderMap, Json<Value>), Error> {
    // The answer depends on the token: never cached across viewers.
    let mut response_headers = HeaderMap::new();
    response_headers.insert(header::VARY, HeaderValue::from_static("Authorization"));
    response_headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    let _place = searches.enter(client, query.q.as_deref()).await?;
    // `None` binds NULL: `university_id = NULL` matches no row, so only the
    // common offers are selected.
    let school_id = match viewer(&pool, &secret, &headers, &query.school).await? {
        Viewer::School(id) => Some(id),
        Viewer::CommonOnly => None,
        Viewer::UnknownGuestSchool => {
            return Ok((
                response_headers,
                Json(
                    json!({"total":0,"items":[],"school_total":0,"common_total":0,"school_required":true,"page":1,"per_page":100,"has_next":false}),
                ),
            ))
        }
    };
    let school_required = school_id.is_none();
    // Common offers retain their corporate program ID, source monitor and
    // application history. Never clone them once per university.
    let page = query.page.unwrap_or(1).clamp(1, 10_000);
    let search = super::programs::search_text(query.q.as_deref())
        .map(|text| super::programs::search_patterns(&text));
    // Mobile sends "재학"/"휴학"; stored payloads list canonical codes next to
    // the Korean alias. Compare on the canonical code so both vocabularies
    // select the same offers.
    let picked =
        crate::services::profile_validation::enrollment_status(query.enrollment_status.as_deref())?;
    let enrollment = picked.map(mazimi_core::enrollment_status_candidates);
    // The school's own offers (mazimi_core::categories::school_offer_sql: the
    // one place a campus offer is listed) and the companies' offers for every
    // university student.
    let campus = mazimi_core::categories::campus_offer_sql("p");
    let standing = Standing::of(
        &pool,
        &secret,
        &headers,
        Asked {
            enrollment: picked,
            ..Asked::default()
        },
    )
    .await;
    let selection = format!(
        "FROM current_programs p
         WHERE {available} AND (
           {school_offer}
           OR (p.program_type='corporate_benefit' AND p.normalized_payload->>'audience_scope'='{higher_education}'))
           AND ($2::text[] IS NULL OR {search})
           AND ($3::text[] IS NULL OR p.normalized_payload->'enrollment_statuses' IS NULL OR p.normalized_payload->'enrollment_statuses'='null'::jsonb OR (p.normalized_payload->'enrollment_statuses') ?| $3)
           AND NOT (p.id = ANY($4))",
        available = mazimi_core::currently_available_sql("p.", "now()"),
        school_offer = mazimi_core::categories::school_offer_sql("p", "$1"),
        higher_education = mazimi_core::structural::HIGHER_EDUCATION,
        // The catalogue's search, wildcards literal (audit L6).
        search = super::programs::search_sql("$2", "p."),
    );
    let (total, school_total): (i64, i64) = sqlx::query_as(&format!(
        "SELECT count(*), count(*) FILTER(WHERE {campus}) {selection}"
    ))
    .bind(&school_id)
    .bind(&search)
    .bind(&enrollment)
    .bind(standing.hidden())
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    let items = sqlx::query_as::<_, mazimi_core::models::Program>(&format!(
        "SELECT p.* {selection} ORDER BY ({campus}) DESC, \
         (CASE WHEN p.id = ANY($5) THEN 2 WHEN p.id = ANY($6) THEN 1 ELSE 0 END), \
         p.title,p.id LIMIT 100 OFFSET $7"
    ))
    .bind(school_id)
    .bind(search)
    .bind(&enrollment)
    .bind(standing.hidden())
    .bind(standing.rows(|place| place == Place::Fails))
    .bind(standing.rows(|place| matches!(place, Place::Open | Place::AnotherWay)))
    .bind((page - 1) * 100)
    .fetch_all(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    Ok((
        response_headers,
        Json(
            json!({"total":total,"school_total":school_total,"common_total":total-school_total,"school_required":school_required,"items":items,"page":page,"per_page":100,"has_next":page*100<total}),
        ),
    ))
}
