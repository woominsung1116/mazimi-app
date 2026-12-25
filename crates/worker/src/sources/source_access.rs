//! Shared access rules for every collector that touches an approved source
//! domain: scope validation, the distributed request slot and Retry-After
//! handling. Two collectors with two copies drifted once (one slept a fixed
//! 5 s against a 10 s interval and always timed out); there is one copy now.

use crate::application_resources::fetch;
use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use mazimi_core::source_policy::{host_is_within, path_is_allowed};
use reqwest::Url;
use sqlx::PgPool;
use std::time::Duration;
use uuid::Uuid;

/// A domain-wide Retry-After from a sibling fetch must not park this task.
pub(crate) const MAX_SLOT_WAIT: Duration = Duration::from_secs(10 * 60);

/// A host nobody has reviewed: the pause between two requests, and the
/// requests of one Korean day, for all its readers together. Half of the
/// daily default of a reviewed domain. A robots.txt or a refusal that asks
/// for more is obeyed as well.
const UNREVIEWED_INTERVAL: Duration = Duration::from_secs(5);
const UNREVIEWED_REQUESTS_PER_DAY: i32 = 100;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SlotOutcome {
    Reserved,
    /// The domain is reserved beyond [`MAX_SLOT_WAIT`]; retry at this time.
    Deferred(DateTime<Utc>),
}

/// Validates that a URL is a credential-free HTTPS URL on port 443 whose host
/// and path fall inside one approved domain scope.
pub(crate) fn validate_scope(
    value: &str,
    domain: &str,
    allow_subdomains: bool,
    allowed_path_prefixes: &[String],
) -> Result<Url> {
    let url = Url::parse(value).context("invalid candidate URL")?;
    if url.scheme() != "https"
        || url.username() != ""
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
    {
        bail!("candidate must be a credential-free HTTPS URL on port 443");
    }
    let host = url
        .host_str()
        .ok_or_else(|| anyhow!("candidate URL has no host"))?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if !host_is_within(&host, domain, allow_subdomains) {
        bail!("candidate host is outside the approved domain scope");
    }
    if !path_is_allowed(url.path(), allowed_path_prefixes) {
        bail!("candidate path is outside the approved crawl scope");
    }
    Ok(url)
}

/// The Korean calendar day the daily limit counts for.
const TODAY: &str = "(now() AT TIME ZONE 'Asia/Seoul')::date";

/// SET clause (alias-free `benefit_source_domains` or `link_check_hosts`)
/// that counts `n` requests.
pub(crate) fn count_requests_sql(n: &str) -> String {
    format!(
        "requests_day_before = CASE WHEN requests_day = {TODAY} THEN requests_day_before
                                    WHEN requests_day = {TODAY} - 1 THEN requests_count ELSE 0 END,
         requests_count = {used} + {n},
         requests_day = {TODAY}",
        used = requests_today_sql()
    )
}

/// Requests every fetcher together has sent the domain today.
pub(crate) fn requests_today_sql() -> String {
    format!("(CASE WHEN requests_day = {TODAY} THEN requests_count ELSE 0 END)")
}

/// The approved daily limit stops further requests to the domain until the
/// next Korean midnight ([`NEXT_DAY_SQL`]).
pub(crate) async fn day_used_up(pool: &PgPool, domain_id: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(&format!(
        "SELECT NOT {} FROM benefit_source_domains WHERE id = $1",
        has_room_sql("1")
    ))
    .bind(domain_id)
    .fetch_one(pool)
    .await
}

/// When the daily count starts again.
pub(crate) const NEXT_DAY_SQL: &str =
    "(((now() AT TIME ZONE 'Asia/Seoul')::date + 1)::timestamp AT TIME ZONE 'Asia/Seoul')";

/// `n` more requests stay within the approved daily limit.
pub(crate) fn has_room_sql(n: &str) -> String {
    room_sql(n, "max_pages_per_day")
}

fn room_sql(n: &str, limit: &str) -> String {
    format!("({} + {n} <= {limit})", requests_today_sql())
}

/// When the domain may be asked `n` more times: its own time, or the next
/// Korean midnight once the daily limit is used up.
pub(crate) fn next_turn_sql(n: &str) -> String {
    turn_sql(&has_room_sql(n))
}

fn turn_sql(room: &str) -> String {
    format!("GREATEST(next_request_at, CASE WHEN NOT {room} THEN {NEXT_DAY_SQL} END)")
}

/// Reserves a distributed request slot for the source domain and counts the
/// request against the approved daily limit. This prevents
/// two worker replicas from satisfying their local sleeps at the same time and
/// sending concurrent requests to one site. The caller sleeps for the actual
/// remaining time read back from the database, so a 10 s interval domain
/// waits 10 s instead of giving up. A wait longer than [`MAX_SLOT_WAIT`] (for
/// example a sibling fetch that received a one-day Retry-After, or a used-up
/// day) is reported
/// as [`SlotOutcome::Deferred`] rather than stalling the whole batch. A
/// caller with a tighter run budget passes a smaller `max_wait`.
pub(crate) async fn reserve_request_slot(
    pool: &PgPool,
    domain_id: Uuid,
    min_request_interval_ms: i64,
    max_wait: Duration,
) -> Result<SlotOutcome> {
    reserve_requests(pool, domain_id, min_request_interval_ms, max_wait, 1).await
}

/// [`reserve_request_slot`] for a visit of up to `requests` requests; what it
/// did not send goes back with [`return_requests`].
pub(crate) async fn reserve_requests(
    pool: &PgPool,
    domain_id: Uuid,
    min_request_interval_ms: i64,
    max_wait: Duration,
    requests: i32,
) -> Result<SlotOutcome> {
    let approved = "id = $1
               AND is_active = true
               AND verification_status = 'verified'
               AND crawl_allowed = true
               AND compliance_status = 'approved'
               AND robots_status = 'allowed'
               AND approval_expires_at > now()";
    loop {
        let reserved = sqlx::query_scalar::<_, bool>(&format!(
            "UPDATE benefit_source_domains
             SET next_request_at = now() + make_interval(secs => $2::double precision / 1000.0),
                 {count},
                 updated_at = now()
             WHERE {approved}
               AND (next_request_at IS NULL OR next_request_at <= now())
               AND {room}
             RETURNING true",
            count = count_requests_sql("$3"),
            room = has_room_sql("$3"),
        ))
        .bind(domain_id)
        .bind(min_request_interval_ms)
        .bind(requests)
        .fetch_optional(pool)
        .await?
        .unwrap_or(false);
        if reserved {
            return Ok(SlotOutcome::Reserved);
        }

        let next_request_at = sqlx::query_scalar::<_, Option<DateTime<Utc>>>(&format!(
            "SELECT {next} FROM benefit_source_domains WHERE {approved}",
            next = next_turn_sql("$2"),
        ))
        .bind(domain_id)
        .bind(requests)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| anyhow!("source approval changed while waiting for a request slot"))?;
        let wait = next_request_at
            .and_then(|at| (at - Utc::now()).to_std().ok())
            .unwrap_or_else(|| Duration::from_millis(50));
        if let Some(at) = next_request_at.filter(|_| wait > max_wait.min(MAX_SLOT_WAIT)) {
            return Ok(SlotOutcome::Deferred(at));
        }
        tokio::time::sleep(wait.max(Duration::from_millis(50))).await;
    }
}

/// One request to an origin nobody has reviewed, at the pace of
/// [`UNREVIEWED_INTERVAL`] and [`UNREVIEWED_REQUESTS_PER_DAY`].
async fn reserve_unreviewed(
    pool: &PgPool,
    origin: &str,
    max_wait: Duration,
) -> Result<SlotOutcome> {
    // A row made here holds no robots.txt answer: dated 1970, so the robots
    // cache reads it as expired.
    sqlx::query(
        "INSERT INTO link_check_hosts(origin,robots_status,fetched_at)
         VALUES($1,'unreachable',to_timestamp(0)) ON CONFLICT(origin) DO NOTHING",
    )
    .bind(origin)
    .execute(pool)
    .await?;
    let room = room_sql("1", &UNREVIEWED_REQUESTS_PER_DAY.to_string());
    loop {
        let reserved: Option<bool> = sqlx::query_scalar(&format!(
            "UPDATE link_check_hosts
             SET next_request_at = now() + make_interval(secs => $2), {count}
             WHERE origin = $1 AND (next_request_at IS NULL OR next_request_at <= now()) AND {room}
             RETURNING true",
            count = count_requests_sql("1"),
        ))
        .bind(origin)
        .bind(UNREVIEWED_INTERVAL.as_secs_f64())
        .fetch_optional(pool)
        .await?;
        if reserved.is_some() {
            return Ok(SlotOutcome::Reserved);
        }
        let next: Option<DateTime<Utc>> = sqlx::query_scalar(&format!(
            "SELECT {} FROM link_check_hosts WHERE origin = $1",
            turn_sql(&room)
        ))
        .bind(origin)
        .fetch_one(pool)
        .await?;
        let wait = next
            .and_then(|at| (at - Utc::now()).to_std().ok())
            .unwrap_or_default();
        if let Some(at) = next.filter(|_| wait > max_wait) {
            return Ok(SlotOutcome::Deferred(at));
        }
        tokio::time::sleep(wait.max(Duration::from_millis(50))).await;
    }
}

/// Gives back requests that were reserved at `reserved` and not sent. The
/// count of a day that has ended since stays as it is.
pub(crate) async fn return_requests(
    pool: &PgPool,
    domain_id: Uuid,
    requests: i32,
    reserved: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query(&format!(
        "UPDATE benefit_source_domains SET requests_count = GREATEST(requests_count - $2, 0)
         WHERE id = $1 AND requests_day = {TODAY}
           AND requests_day = ($3 AT TIME ZONE 'Asia/Seoul')::date"
    ))
    .bind(domain_id)
    .bind(requests)
    .bind(reserved)
    .execute(pool)
    .await?;
    Ok(())
}

/// What the stored source reviews say about one address.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Access {
    /// Nobody has reviewed the host. Only a reader that needs no approval
    /// (the link checks) may ask it, under robots.txt and at the pace of
    /// [`UNREVIEWED_INTERVAL`].
    Unreviewed,
    /// Reviewed, and this address is not covered by a valid approval:
    /// rejected, expired, switched off, or another path.
    Refused,
    /// Approved: every request goes through the domain's shared slot.
    Approved { id: Uuid, interval_ms: i64 },
}

/// The most specific reviewed domain row that covers the host decides.
pub(crate) async fn access(pool: &PgPool, url: &Url) -> Result<Access, sqlx::Error> {
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let scopes = fetch::reviewed_scopes(pool, Some(&host)).await?;
    Ok(if fetch::covering(&scopes, url).is_none() {
        Access::Unreviewed
    } else {
        fetch::scope_for(&scopes, url.as_str()).map_or(Access::Refused, |scope| Access::Approved {
            id: scope.id,
            interval_ms: i64::from(scope.min_request_interval_ms),
        })
    })
}

/// Whether a reader that needs no approval may send its next request.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    Go,
    /// A stored review does not allow this address.
    Refused,
    /// The host's interval, pause or daily limit says later.
    Later,
}

/// Asks for one request to `url` on behalf of a reader that needs no
/// approval: a stored review is obeyed, and the request takes the shared slot
/// of the approved domain or of the unreviewed host. Anything that cannot be read says later.
pub(crate) async fn next_turn(pool: &PgPool, url: &Url, max_wait: Duration) -> Turn {
    let turn = match access(pool, url).await {
        Ok(Access::Unreviewed) => {
            reserve_unreviewed(pool, &url.origin().ascii_serialization(), max_wait).await
        }
        Ok(Access::Refused) => return Turn::Refused,
        Ok(Access::Approved { id, interval_ms }) => {
            reserve_request_slot(pool, id, interval_ms, max_wait).await
        }
        Err(error) => Err(error.into()),
    };
    match turn {
        Ok(SlotOutcome::Reserved) => Turn::Go,
        Ok(SlotOutcome::Deferred(_)) => Turn::Later,
        Err(error) => {
            tracing::warn!(error = %crate::error_safety::persisted_error(&error), "source approval not read");
            Turn::Later
        }
    }
}

/// Records an upstream rate limit (HTTP 429/503) as a domain-wide pause so
/// every collector, not only the one that saw the header, backs off.
pub(crate) async fn record_retry_after(
    pool: &PgPool,
    domain_id: Uuid,
    headers: &reqwest::header::HeaderMap,
) -> Result<DateTime<Utc>> {
    let until = super::benefit_pages::retry_at(headers, Utc::now());
    defer_domain(pool, domain_id, until).await?;
    Ok(until)
}

/// Domain-wide pause until `until` (never shortens an existing one).
pub(crate) async fn defer_domain(
    pool: &PgPool,
    domain_id: Uuid,
    until: DateTime<Utc>,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE benefit_source_domains SET next_request_at=GREATEST(COALESCE(next_request_at,now()),$2),updated_at=now() WHERE id=$1")
        .bind(domain_id).bind(until).execute(pool).await?;
    Ok(())
}

#[cfg(test)]
#[path = "source_access_tests.rs"]
pub(crate) mod tests;
