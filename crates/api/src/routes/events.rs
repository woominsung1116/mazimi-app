//! Behaviour events from the app, and the admin view of them.
//!
//! - `POST /api/v1/events`: a signed-in member's batch. The member comes from
//!   the token only; events are stored under the member's pseudonym
//!   (`behavior_pseudonyms`), never the member id.
//! - `POST /api/v1/events/anonymous`: a non-member's batch. Nothing about the
//!   person, device or address is stored: each event only adds one to its
//!   day's count (`behavior_daily_counts`).
//! - `GET /api/v1/admin/behavior`: funnel, retention, search failures,
//!   outbound clicks and totals, with counts of 1-4 shown as "<5".
//!
//! Both intake routes are idempotent per `event_id` (client-generated), so the
//! app retries a batch with the same ids. Free text never reaches these
//! tables: `attrs` admits per event type a few keys whose values are short
//! lowercase tokens. Server-truth events (signup, save, unsave,
//! self_reported_applied, benefit_result) are recorded by database triggers
//! and refused here.

use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use mazimi_core::behavior::{self, DAY_SQL, DIMENSION_SQL, SMALL_CELL};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::collections::HashSet;
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser};
use crate::PolicyDates;

type ApiError = (StatusCode, Json<Value>);

pub const MAX_BATCH: usize = 50;
/// The app drops a queued event after 7 days; anything older is not accepted.
const MAX_AGE_DAYS: i64 = 7;
/// Client clocks run a little fast.
const MAX_FUTURE_MINUTES: i64 = 10;
/// Per member, events received in the last hour.
pub const HOURLY_LIMIT: i64 = 600;
/// Non-member events counted per KST day, all senders together. Past it the
/// route answers 429 until the next day, so a flood cannot grow the counts
/// without bound (its per-IP limit is in `lib.rs`).
pub const ANONYMOUS_DAILY_CAP: i64 = 20_000;

/// What a member's app may send. Server-truth and reserved types are refused.
const MEMBER_TYPES: &[&str] = &[
    "app_open",
    "detail_view",
    "search",
    "search_failed",
    "outbound_click",
    "apply_assistant_started",
    "documents_step_reached",
    "notification_open",
];
/// What a non-member's app may send (counts only).
const ANONYMOUS_TYPES: &[&str] = &[
    "app_open",
    "detail_view",
    "search",
    "search_failed",
    "outbound_click",
];
const SOURCES: &[&str] = &[
    "home",
    "explore",
    "search",
    "recommendation",
    "notification",
    "assistant",
    "share",
    "saved",
    "detail",
    "compare",
    "apply_assistant",
    "journey",
    "vault",
    "form",
    "other",
];
const RESULT_BUCKETS: &[&str] = &["0", "1-5", "6-20", "21+"];
const LINK_KINDS: &[&str] = &["apply", "official", "source", "issuer", "form", "other"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    events: Vec<Event>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    event_id: Uuid,
    event_type: String,
    occurred_at: DateTime<Utc>,
    #[serde(default)]
    source: Option<String>,
    /// Checked per event: one malformed id skips that event only.
    #[serde(default)]
    program_id: Option<String>,
    #[serde(default)]
    attrs: Attrs,
}

/// Every key an event may carry. Which keys a type admits, and the code list
/// each value is folded into, is in [`normalize_attrs`]: a stored value is
/// always one of the server's own codes (or `other`), never client text.
#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Attrs {
    #[serde(skip_serializing_if = "Option::is_none")]
    category: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    purpose: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    result_bucket: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    link_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
}

fn bad_request(message: &str) -> ApiError {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": message })))
}

/// The attributes as stored: keys the event type admits (another key refuses
/// the batch), each value folded into its server-side code list
/// (`mazimi_core::behavior`), so an unknown value is `other`.
fn normalize_attrs(event_type: &str, attrs: Attrs) -> Result<Attrs, &'static str> {
    let search = matches!(event_type, "search" | "search_failed");
    let allowed = [
        (attrs.category.is_some(), search),
        (attrs.provider.is_some(), search),
        (attrs.purpose.is_some(), search),
        (attrs.result_bucket.is_some(), search),
        (attrs.kind.is_some(), event_type == "notification_open"),
        (attrs.link_kind.is_some(), event_type == "outbound_click"),
    ];
    if allowed.iter().any(|(present, ok)| *present && !ok) {
        return Err("attribute not allowed for this event type");
    }
    let result_bucket = match attrs.result_bucket {
        Some(v) if !RESULT_BUCKETS.contains(&v.as_str()) => return Err("invalid attribute value"),
        Some(v) if event_type == "search_failed" && v != "0" => {
            return Err("invalid attribute value")
        }
        other => other,
    };
    let fold =
        |value: Option<String>, f: fn(&str) -> &'static str| value.map(|v| f(&v).to_string());
    Ok(Attrs {
        category: fold(attrs.category, behavior::fold_category),
        provider: fold(attrs.provider, behavior::fold_provider),
        purpose: fold(attrs.purpose, behavior::fold_purpose),
        result_bucket,
        link_kind: fold(attrs.link_kind, |v| {
            LINK_KINDS
                .iter()
                .find(|k| **k == v)
                .copied()
                .unwrap_or(behavior::OTHER)
        }),
        kind: fold(attrs.kind, behavior::fold_kind),
    })
}

/// One accepted event, normalized.
struct Checked1 {
    event_id: Uuid,
    event_type: String,
    occurred_at: DateTime<Utc>,
    source: Option<String>,
    program_id: Option<Uuid>,
    attrs: Attrs,
}

/// A validated batch: events inside the time window, one per event id.
struct Checked {
    events: Vec<Checked1>,
    skipped: usize,
}

/// Messages are for the app's logs, never shown to a person (the app drops a
/// refused batch silently).
///
/// Refuses the whole batch for an unknown event type, source or attribute
/// key (the app drops a refused batch: it can never succeed). An event
/// outside the time window or with a malformed programme id is only skipped,
/// so one bad event does not block the rest.
fn check(batch: Batch, allowed: &[&str], now: DateTime<Utc>) -> Result<Checked, ApiError> {
    if batch.events.is_empty() {
        return Err(bad_request("empty batch"));
    }
    if batch.events.len() > MAX_BATCH {
        return Err(bad_request("batch exceeds 50 events"));
    }
    let oldest = now - Duration::days(MAX_AGE_DAYS);
    let newest = now + Duration::minutes(MAX_FUTURE_MINUTES);
    let mut seen = HashSet::new();
    let mut events = Vec::with_capacity(batch.events.len());
    let mut skipped = 0;
    for event in batch.events {
        if !allowed.contains(&event.event_type.as_str()) {
            return Err(bad_request("unsupported event type"));
        }
        if event
            .source
            .as_deref()
            .is_some_and(|source| !SOURCES.contains(&source))
        {
            return Err(bad_request("unsupported event source"));
        }
        let attrs = normalize_attrs(&event.event_type, event.attrs).map_err(bad_request)?;
        let program_id = match event.program_id.as_deref().map(Uuid::parse_str) {
            Some(Err(_)) => {
                skipped += 1;
                continue;
            }
            Some(Ok(id)) => Some(id),
            None => None,
        };
        if event.occurred_at < oldest || event.occurred_at > newest {
            skipped += 1;
            continue;
        }
        if seen.insert(event.event_id) {
            events.push(Checked1 {
                event_id: event.event_id,
                event_type: event.event_type,
                occurred_at: event.occurred_at,
                source: event.source,
                program_id,
                attrs,
            });
        }
    }
    Ok(Checked { events, skipped })
}

/// Events from before the policy's 시행일 are dropped: collection never
/// precedes the text that discloses it (review M5). Dropped events count as
/// skipped, so the app does not retry them.
fn disclosed(checked: Checked, from: DateTime<Utc>, now: DateTime<Utc>) -> Checked {
    let Checked {
        events,
        mut skipped,
    } = checked;
    if now < from {
        skipped += events.len();
        return Checked {
            events: Vec::new(),
            skipped,
        };
    }
    let total = events.len();
    let events: Vec<Checked1> = events
        .into_iter()
        .filter(|e| e.occurred_at >= from)
        .collect();
    skipped += total - events.len();
    Checked { events, skipped }
}

fn nothing_stored(skipped: usize) -> Json<Value> {
    Json(json!({ "accepted": 0, "duplicates": 0, "skipped": skipped }))
}

fn attrs_json(attrs: &Attrs) -> String {
    serde_json::to_string(attrs).unwrap_or_else(|_| "{}".into())
}

/// POST /api/v1/events — a signed-in member's batch (at most 50).
pub async fn ingest(
    user: AuthUser,
    State(pool): State<PgPool>,
    State(dates): State<PolicyDates>,
    Json(batch): Json<Batch>,
) -> Result<Json<Value>, ApiError> {
    let now = Utc::now();
    let Checked { events, skipped } = disclosed(
        check(batch, MEMBER_TYPES, now)?,
        dates.behavior_events_from,
        now,
    );
    if events.is_empty() {
        // Not even the pseudonym is made.
        return Ok(nothing_stored(skipped));
    }
    let pseudo: Option<Uuid> = sqlx::query_scalar("SELECT behavior_pseudo_id($1)")
        .bind(user.id)
        .fetch_one(&pool)
        .await
        .map_err(crate::errors::internal_error)?;
    let Some(pseudo) = pseudo else {
        // NULL: the account is gone, or the member asked to stop
        // (behavior_opt_outs, migration 20261209950001). The latter is
        // accepted and dropped, so the app does not retry.
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE id = $1)")
            .bind(user.id)
            .fetch_one(&pool)
            .await
            .map_err(crate::errors::internal_error)?;
        if exists {
            return Ok(nothing_stored(skipped + events.len()));
        }
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Account no longer exists" })),
        ));
    };
    let recent: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM behavior_events \
         WHERE pseudo_id = $1 AND received_at > now() - interval '1 hour'",
    )
    .bind(pseudo)
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    if recent + events.len() as i64 > HOURLY_LIMIT {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "Too many requests" })),
        ));
    }
    let accepted = if events.is_empty() {
        0
    } else {
        sqlx::query(
            "INSERT INTO behavior_events \
                 (event_id, pseudo_id, event_type, source, program_id, attrs, occurred_at) \
             SELECT e.event_id, $1, e.event_type, e.source, p.id, e.attrs::jsonb, e.occurred_at \
             FROM UNNEST($2::uuid[], $3::text[], $4::text[], $5::uuid[], $6::text[], $7::timestamptz[]) \
                  AS e(event_id, event_type, source, program_id, attrs, occurred_at) \
             LEFT JOIN programs p ON p.id = e.program_id \
             ON CONFLICT (event_id) DO NOTHING",
        )
        .bind(pseudo)
        .bind(events.iter().map(|e| e.event_id).collect::<Vec<_>>())
        .bind(
            events
                .iter()
                .map(|e| e.event_type.clone())
                .collect::<Vec<_>>(),
        )
        .bind(events.iter().map(|e| e.source.clone()).collect::<Vec<_>>())
        .bind(events.iter().map(|e| e.program_id).collect::<Vec<_>>())
        .bind(events.iter().map(|e| attrs_json(&e.attrs)).collect::<Vec<_>>())
        .bind(events.iter().map(|e| e.occurred_at).collect::<Vec<_>>())
        .execute(&pool)
        .await
        .map_err(crate::errors::internal_error)?
        .rows_affected() as usize
    };
    Ok(Json(json!({
        "accepted": accepted,
        "duplicates": events.len() - accepted,
        "skipped": skipped,
    })))
}

/// POST /api/v1/events/anonymous — a non-member's batch. Adds to daily counts
/// only; the event ids are kept 8 days so a retry is not counted twice.
pub async fn ingest_anonymous(
    State(pool): State<PgPool>,
    State(dates): State<PolicyDates>,
    Json(batch): Json<Batch>,
) -> Result<Json<Value>, ApiError> {
    let now = Utc::now();
    let Checked { events, skipped } = disclosed(
        check(batch, ANONYMOUS_TYPES, now)?,
        dates.behavior_events_from,
        now,
    );
    if events.is_empty() {
        return Ok(nothing_stored(skipped));
    }
    let today: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM behavior_anonymous_receipts \
         WHERE received_at >= (date_trunc('day', now() AT TIME ZONE 'Asia/Seoul') AT TIME ZONE 'Asia/Seoul')",
    )
    .fetch_one(&pool)
    .await
    .map_err(crate::errors::internal_error)?;
    if today + events.len() as i64 > ANONYMOUS_DAILY_CAP {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(json!({ "error": "Too many requests" })),
        ));
    }
    let accepted = if events.is_empty() {
        0
    } else {
        sqlx::query_scalar::<_, i64>(&format!(
            "WITH e AS ( \
                 SELECT * FROM UNNEST($1::uuid[], $2::text[], $3::text[], $4::text[], $5::timestamptz[]) \
                     AS e(event_id, event_type, source, attrs_text, occurred_at)), \
             fresh AS ( \
                 INSERT INTO behavior_anonymous_receipts (event_id) \
                 SELECT event_id FROM e ON CONFLICT (event_id) DO NOTHING RETURNING event_id), \
             counted AS ( \
                 SELECT {DAY_SQL} AS day, event_type, source, {DIMENSION_SQL} AS dimension \
                 FROM (SELECT e.event_type, COALESCE(e.source, '') AS source, \
                              e.attrs_text::jsonb AS attrs, e.occurred_at \
                       FROM e JOIN fresh USING (event_id)) AS f), \
             upserted AS ( \
                 INSERT INTO behavior_daily_counts (day, event_type, audience, source, dimension, events) \
                 SELECT day, event_type, 'anonymous', source, dimension, count(*) \
                 FROM counted GROUP BY day, event_type, source, dimension \
                 ON CONFLICT (day, event_type, audience, source, dimension) \
                 DO UPDATE SET events = behavior_daily_counts.events + EXCLUDED.events \
                 RETURNING 1) \
             SELECT count(*) FROM counted"
        ))
        .bind(events.iter().map(|e| e.event_id).collect::<Vec<_>>())
        .bind(
            events
                .iter()
                .map(|e| e.event_type.clone())
                .collect::<Vec<_>>(),
        )
        .bind(events.iter().map(|e| e.source.clone()).collect::<Vec<_>>())
        .bind(events.iter().map(|e| attrs_json(&e.attrs)).collect::<Vec<_>>())
        .bind(events.iter().map(|e| e.occurred_at).collect::<Vec<_>>())
        .fetch_one(&pool)
        .await
        .map_err(crate::errors::internal_error)? as usize
    };
    Ok(Json(json!({
        "accepted": accepted,
        "duplicates": events.len() - accepted,
        "skipped": skipped,
    })))
}

// ── Admin view ──

/// A count as it may leave the server: 0 stays 0, 1-4 become "<5", and
/// anything larger is rounded to the nearest multiple of 5, so a single
/// difference of two published counts (a total minus its visible cells, or
/// one range minus an adjacent one) does not recover a hidden cell exactly.
pub fn published(n: i64) -> Value {
    if n <= 0 {
        json!(0)
    } else if n < SMALL_CELL {
        json!("<5")
    } else {
        json!((n + SMALL_CELL / 2) / SMALL_CELL * SMALL_CELL)
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SummaryQuery {
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    /// Retention cohorts by first `signup` (default) or first `app_open`.
    cohort: Option<String>,
}

const MAX_RANGE_DAYS: i64 = 366;
const FUNNEL: [&str; 4] = [
    "detail_view",
    "save",
    "outbound_click",
    "self_reported_applied",
];

/// The window `[from, to]` of KST days.
const RANGE_SQL: &str = "occurred_at >= ($1::date::timestamp AT TIME ZONE 'Asia/Seoul') \
     AND occurred_at < (($2::date + 1)::timestamp AT TIME ZONE 'Asia/Seoul')";

fn kst_today() -> NaiveDate {
    (Utc::now() + Duration::hours(9)).date_naive()
}

/// GET /api/v1/admin/behavior?from=YYYY-MM-DD&to=YYYY-MM-DD&cohort=signup|app_open
///
/// KST days, inclusive, at most 366; default the last 28 days. Totals,
/// search failures and outbound clicks read the daily counts (rebuilt hourly
/// for members); the funnel and retention need distinct members, so they are
/// counted in the database from raw events and only the totals leave it.
pub async fn admin_summary(
    _admin: AdminUser,
    State(pool): State<PgPool>,
    Query(query): Query<SummaryQuery>,
) -> Result<Json<Value>, ApiError> {
    let today = kst_today();
    let to = query.to.unwrap_or(today);
    let from = query.from.unwrap_or(to - Duration::days(27));
    if from > to || (to - from).num_days() >= MAX_RANGE_DAYS {
        return Err(bad_request(
            "from must be on or before to, at most 366 days",
        ));
    }
    let cohort = query.cohort.as_deref().unwrap_or("signup");
    if !matches!(cohort, "signup" | "app_open") {
        return Err(bad_request("cohort must be signup or app_open"));
    }
    let db = crate::errors::internal_error;

    let totals: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT event_type, audience, sum(events)::bigint FROM behavior_daily_counts \
         WHERE day BETWEEN $1 AND $2 GROUP BY 1, 2 ORDER BY 1, 2",
    )
    .bind(from)
    .bind(to)
    .fetch_all(&pool)
    .await
    .map_err(db)?;
    // Distinct members per event type over the whole range (a member who
    // reported twice counts once).
    let members: Vec<(String, i64)> = sqlx::query_as(&format!(
        "SELECT event_type, count(DISTINCT pseudo_id) FROM behavior_events \
         WHERE {RANGE_SQL} GROUP BY 1 ORDER BY 1"
    ))
    .bind(from)
    .bind(to)
    .fetch_all(&pool)
    .await
    .map_err(db)?;

    // Repeated actions count once per member. There is no session identifier:
    // only actions after signup on the same KST date can be attributed here.
    let (active, saved_day_zero, outbound_day_zero): (i64, i64, i64) = sqlx::query_as(&format!(
        "WITH firsts AS (
            SELECT pseudo_id, min(occurred_at) FILTER (WHERE event_type='signup') AS joined,
                   bool_or(event_type IN ('search','search_failed','detail_view','save','outbound_click')) AS active
            FROM behavior_events WHERE {RANGE_SQL} GROUP BY pseudo_id
         )
         SELECT count(*) FILTER (WHERE active),
                count(*) FILTER (WHERE EXISTS (SELECT FROM behavior_events e
                    WHERE e.pseudo_id=f.pseudo_id AND e.event_type='save' AND e.occurred_at>=joined
                      AND {DAY_SQL}=(joined AT TIME ZONE 'Asia/Seoul')::date)),
                count(*) FILTER (WHERE EXISTS (SELECT FROM behavior_events e
                    WHERE e.pseudo_id=f.pseudo_id AND e.event_type='outbound_click' AND e.occurred_at>=joined
                      AND {DAY_SQL}=(joined AT TIME ZONE 'Asia/Seoul')::date))
         FROM firsts f"
    )).bind(from).bind(to).fetch_one(&pool).await.map_err(db)?;

    // A filter selection is evidence of interest in a category only.
    // Never infer a motivation from a free-text query or assistant prompt.
    let categories: Vec<(String, i64)> = sqlx::query_as(&format!(
        "SELECT {DIMENSION_SQL} AS dimension,count(DISTINCT pseudo_id)
         FROM behavior_events WHERE {RANGE_SQL} AND event_type IN ('search','search_failed')
         GROUP BY 1 ORDER BY 2 DESC, 1"
    ))
    .bind(from)
    .bind(to)
    .fetch_all(&pool)
    .await
    .map_err(db)?;
    let interests: Vec<Value> = categories
        .into_iter()
        .filter_map(|(code, n)| {
            let label = mazimi_core::categories::FIELDS
                .into_iter()
                .chain(mazimi_core::categories::PROVIDERS)
                .chain(mazimi_core::corporate_categories::CATEGORIES)
                .chain([("campus", "학교")])
                .find(|(key, _)| *key == code)?
                .1;
            Some(json!({"label":label, "users":published(n)}))
        })
        .collect();
    let brands: Vec<(String, i64)> = sqlx::query_as(&format!(
        "SELECT b.name, count(DISTINCT e.pseudo_id) FROM
         (SELECT pseudo_id,program_id FROM behavior_events
          WHERE {RANGE_SQL} AND event_type IN ('detail_view','save') AND program_id IS NOT NULL) e
         JOIN program_brands pb ON pb.program_id=e.program_id
         JOIN brands b ON b.id=pb.brand_id AND b.is_active
         JOIN current_programs p ON p.id=e.program_id
         GROUP BY b.id,b.name ORDER BY 2 DESC,b.name LIMIT 20"
    ))
    .bind(from)
    .bind(to)
    .fetch_all(&pool)
    .await
    .map_err(db)?;

    let (d, s, o, a, ds, dso, dsoa): (i64, i64, i64, i64, i64, i64, i64) =
        sqlx::query_as(&format!(
            "WITH r AS ( \
                 SELECT pseudo_id, \
                        bool_or(event_type = 'detail_view') AS d, \
                        bool_or(event_type = 'save') AS s, \
                        bool_or(event_type = 'outbound_click') AS o, \
                        bool_or(event_type = 'self_reported_applied') AS a \
                 FROM behavior_events WHERE {RANGE_SQL} AND event_type = ANY($3) \
                 GROUP BY pseudo_id) \
             SELECT count(*) FILTER (WHERE d), count(*) FILTER (WHERE s), \
                    count(*) FILTER (WHERE o), count(*) FILTER (WHERE a), \
                    count(*) FILTER (WHERE d AND s), count(*) FILTER (WHERE d AND s AND o), \
                    count(*) FILTER (WHERE d AND s AND o AND a) FROM r"
        ))
        .bind(from)
        .bind(to)
        .bind(&FUNNEL[..])
        .fetch_one(&pool)
        .await
        .map_err(db)?;
    let funnel: Vec<Value> = FUNNEL
        .iter()
        .zip([(d, d), (s, ds), (o, dso), (a, dsoa)])
        .map(|(step, (users, through))| {
            json!({ "step": step, "users": published(users), "through": published(through) })
        })
        .collect();

    // Cohort week of each member's first `cohort` event; returned on any
    // event but signup in days 7-13 (D7) and 30-36 (D30) after it. A window
    // that has not ended for every member of the week stays null. A member
    // signs up once, so signup cohorts read only the range; a first
    // app_open is one in the range with none before it.
    let window = |start: i32, width: i32| {
        let activity = if width == 1 {
            "e.event_type = 'app_open'"
        } else {
            "e.event_type <> 'signup'"
        };
        format!(
            "count(*) FILTER (WHERE EXISTS (SELECT 1 FROM behavior_events e \
                 WHERE e.pseudo_id = c.pseudo_id AND {activity} \
                 AND e.occurred_at >= ((c.day + {start})::timestamp AT TIME ZONE 'Asia/Seoul') \
                 AND e.occurred_at < ((c.day + {end})::timestamp AT TIME ZONE 'Asia/Seoul')))",
            end = start + width
        )
    };
    let cohorts: Vec<(NaiveDate, i64, i64, i64, NaiveDate, i64, i64)> = sqlx::query_as(&format!(
        "WITH c AS ( \
             SELECT f.pseudo_id, min({DAY_SQL}) AS day FROM behavior_events f \
             WHERE f.event_type = $3 AND {RANGE_SQL} GROUP BY f.pseudo_id \
             HAVING $3 <> 'app_open' OR NOT EXISTS (SELECT 1 FROM behavior_events p \
                 WHERE p.pseudo_id = f.pseudo_id AND p.event_type = 'app_open' \
                 AND p.occurred_at < ($1::date::timestamp AT TIME ZONE 'Asia/Seoul'))) \
         SELECT date_trunc('week', c.day::timestamp)::date AS week, count(*), {d7}, {d30}, max(c.day), {day7}, {day30} \
         FROM c GROUP BY 1 ORDER BY 1",
        d7 = window(7, 7),
        d30 = window(30, 7),
        day7 = window(7, 1),
        day30 = window(30, 1),
    ))
    .bind(from)
    .bind(to)
    .bind(cohort)
    .fetch_all(&pool)
    .await
    .map_err(db)?;
    // Exact return days and seven-day windows have different denominators
    // while a cohort is maturing. Preserve the original series for clients.
    let exact_retention: Vec<Value> = cohorts
        .iter()
        .map(|&(week, size, _, _, last, d7, d30)| {
            json!({
                "cohort_week":week, "users":published(size),
                "d7":(last+Duration::days(8)<=today).then(||published(d7)),
                "d30":(last+Duration::days(31)<=today).then(||published(d30)),
            })
        })
        .collect();
    let retention: Vec<Value> = cohorts
        .into_iter()
        .map(|(week, size, d7, d30, last, _, _)| {
            let ended = |days: i64| last + Duration::days(days) <= today;
            json!({
                "cohort_week": week,
                "users": published(size),
                "d7": ended(14).then(|| published(d7)),
                "d30": ended(37).then(|| published(d30)),
            })
        })
        .collect();

    let search_failures: Vec<(String, i64)> = sqlx::query_as(
        "SELECT dimension, sum(events)::bigint FROM behavior_daily_counts \
         WHERE event_type = 'search_failed' AND day BETWEEN $1 AND $2 \
         GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT 20",
    )
    .bind(from)
    .bind(to)
    .fetch_all(&pool)
    .await
    .map_err(db)?;
    let outbound: Vec<(String, i64)> = sqlx::query_as(
        "SELECT source, sum(events)::bigint FROM behavior_daily_counts \
         WHERE event_type = 'outbound_click' AND day BETWEEN $1 AND $2 \
         GROUP BY 1 ORDER BY 2 DESC, 1",
    )
    .bind(from)
    .bind(to)
    .fetch_all(&pool)
    .await
    .map_err(db)?;

    Ok(Json(json!({
        "from": from,
        "to": to,
        "cohort": cohort,
        "totals": totals.into_iter().map(|(event_type, audience, events)| json!({
            "event_type": event_type, "audience": audience, "events": published(events),
        })).collect::<Vec<_>>(),
        "members": members.into_iter().map(|(event_type, users)| json!({
            "event_type": event_type, "users": published(users),
        })).collect::<Vec<_>>(),
        "funnel": funnel,
        "retention": retention,
        "exact_retention":exact_retention,
        "active":published(active),
        "signup_day":{"save":published(saved_day_zero),"outbound_click":published(outbound_day_zero)},
        "interests":interests,
        "brands":brands.into_iter().map(|(label,n)|json!({"label":label,"users":published(n)})).collect::<Vec<_>>(),
        "search_failures": search_failures.into_iter().map(|(dimension, events)| json!({
            "dimension": dimension, "events": published(events),
        })).collect::<Vec<_>>(),
        "outbound_by_source": outbound.into_iter().map(|(source, events)| json!({
            "source": source, "events": published(events),
        })).collect::<Vec<_>>(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(event_type: &str, attrs: Attrs) -> Event {
        Event {
            event_id: Uuid::new_v4(),
            event_type: event_type.into(),
            occurred_at: Utc::now(),
            source: None,
            program_id: None,
            attrs,
        }
    }

    #[test]
    fn small_counts_are_suppressed_and_the_rest_rounded() {
        assert_eq!(published(0), json!(0));
        assert_eq!(published(1), json!("<5"));
        assert_eq!(published(4), json!("<5"));
        assert_eq!(published(5), json!(5));
        assert_eq!(published(7), json!(5));
        assert_eq!(published(8), json!(10));
        assert_eq!(published(12), json!(10));
        assert_eq!(published(103), json!(105));
    }

    #[test]
    fn attrs_keep_only_server_codes() {
        let search = |category: &str| Attrs {
            category: Some(category.into()),
            ..Attrs::default()
        };
        let stored = |t: &str, a: Attrs| normalize_attrs(t, a).map(|a| attrs_json(&a));
        assert_eq!(
            stored("search", search("housing")),
            Ok(r#"{"category":"housing"}"#.into())
        );
        // Search text, names and invented tokens fold to `other`.
        for text in ["청년 월세", "Rent Help", "kim_minsu", "cheongnyeon_wolse"] {
            assert_eq!(
                stored("search_failed", search(text)),
                Ok(r#"{"category":"other"}"#.into()),
                "{text}"
            );
        }
        let purpose = Attrs {
            purpose: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
            provider: Some("corporate".into()),
            ..Attrs::default()
        };
        assert_eq!(
            stored("search", purpose),
            Ok(r#"{"provider":"corporate","purpose":"other"}"#.into())
        );
        let kind = Attrs {
            kind: Some("attacker_string".into()),
            ..Attrs::default()
        };
        assert_eq!(
            stored("notification_open", kind),
            Ok(r#"{"kind":"other"}"#.into())
        );
        assert!(stored("detail_view", search("housing")).is_err());
        let failed = Attrs {
            result_bucket: Some("1-5".into()),
            ..Attrs::default()
        };
        assert!(stored("search_failed", failed).is_err());
        let link = || Attrs {
            link_kind: Some("apply".into()),
            ..Attrs::default()
        };
        assert!(stored("outbound_click", link()).is_ok());
        assert!(stored("app_open", link()).is_err());
    }

    #[test]
    fn batch_refuses_unknown_and_server_types_and_skips_stale() {
        let now = Utc::now();
        for refused in ["save", "signup", "self_reported_applied", "dismiss", "x"] {
            let batch = Batch {
                events: vec![event(refused, Attrs::default())],
            };
            assert!(check(batch, MEMBER_TYPES, now).is_err(), "{refused}");
        }
        let batch = Batch {
            events: vec![event("apply_assistant_started", Attrs::default())],
        };
        assert!(check(batch, ANONYMOUS_TYPES, now).is_err());
        let mut stale = event("app_open", Attrs::default());
        stale.occurred_at = now - Duration::days(8);
        let fresh = event("app_open", Attrs::default());
        let mut repeat = event("app_open", Attrs::default());
        repeat.event_id = fresh.event_id;
        let checked = check(
            Batch {
                events: vec![stale, fresh, repeat],
            },
            MEMBER_TYPES,
            now,
        )
        .unwrap();
        assert_eq!((checked.events.len(), checked.skipped), (1, 1));
        // A malformed programme id skips that event only.
        let mut bad_id = event("detail_view", Attrs::default());
        bad_id.program_id = Some("not-a-uuid".into());
        let good = event("detail_view", Attrs::default());
        let checked = check(
            Batch {
                events: vec![bad_id, good],
            },
            MEMBER_TYPES,
            now,
        )
        .unwrap();
        assert_eq!((checked.events.len(), checked.skipped), (1, 1));
        let full = Batch {
            events: (0..=MAX_BATCH)
                .map(|_| event("app_open", Attrs::default()))
                .collect(),
        };
        assert!(check(full, MEMBER_TYPES, now).is_err());
    }
}
