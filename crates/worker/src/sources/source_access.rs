//! Shared access rules for every collector that touches an approved source
//! domain: scope validation, the distributed request slot and Retry-After
//! handling. Two collectors with two copies drifted once (one slept a fixed
//! 5 s against a 10 s interval and always timed out); there is one copy now.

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
    format!(
        "GREATEST(next_request_at, CASE WHEN NOT {room} THEN ({TODAY} + 1)::timestamp AT TIME ZONE 'Asia/Seoul' END)"
    )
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

/// Gives back requests that were reserved and not sent.
pub(crate) async fn return_requests(
    pool: &PgPool,
    domain_id: Uuid,
    requests: i32,
) -> Result<(), sqlx::Error> {
    sqlx::query(&format!(
        "UPDATE benefit_source_domains SET requests_count = GREATEST(requests_count - $2, 0)
         WHERE id = $1 AND requests_day = {TODAY}"
    ))
    .bind(domain_id)
    .bind(requests)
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
    type Row = (Uuid, String, bool, Vec<String>, i32, bool);
    let row: Option<Row> = sqlx::query_as(&format!(
        "SELECT id,domain,allow_subdomains,allowed_path_prefixes,min_request_interval_ms,
                COALESCE({approved},false)
         FROM benefit_source_domains d
         WHERE {host}
           AND (compliance_status<>'pending' OR verification_status='rejected'
                OR robots_status='blocked' OR collection_mode='blocked')
         ORDER BY length(domain) DESC LIMIT 1",
        approved = crate::application_resources::fetch::APPROVED_SCOPE_SQL,
        host = crate::application_resources::fetch::scope_host_sql("$1"),
    ))
    .bind(&host)
    .fetch_optional(pool)
    .await?;
    Ok(match row {
        None => Access::Unreviewed,
        Some((id, domain, subdomains, paths, interval, true))
            if validate_scope(url.as_str(), &domain, subdomains, &paths).is_ok() =>
        {
            Access::Approved {
                id,
                interval_ms: i64::from(interval),
            }
        }
        Some(_) => Access::Refused,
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
pub(crate) mod tests {
    use super::*;

    #[test]
    fn scope_validation_rejects_credentials_foreign_hosts_and_paths() {
        let prefixes = vec!["/apply".to_string()];
        assert!(validate_scope(
            "https://www.city.go.kr/apply/1",
            "city.go.kr",
            true,
            &prefixes
        )
        .is_ok());
        assert!(validate_scope(
            "https://www.city.go.kr/apply/1",
            "city.go.kr",
            false,
            &prefixes
        )
        .is_err());
        assert!(validate_scope(
            "https://u:p@city.go.kr/apply",
            "city.go.kr",
            true,
            &prefixes
        )
        .is_err());
        assert!(validate_scope(
            "https://city.go.kr/applystore",
            "city.go.kr",
            true,
            &prefixes
        )
        .is_err());
        assert!(validate_scope("http://city.go.kr/apply", "city.go.kr", true, &prefixes).is_err());
    }

    /// A domain with a 10 s interval: the second reservation must wait for
    /// the slot and succeed, not give up after a fixed short poll.
    #[tokio::test]
    async fn second_reservation_waits_for_the_interval_instead_of_failing() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("TEST_DATABASE_URL unset; skipping database-backed slot test");
            return;
        };
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .unwrap();
        let domain_id = Uuid::new_v4();
        let domain = format!("{}.example", domain_id.simple());
        sqlx::query("INSERT INTO benefit_source_domains(id,organization_name,domain,source_role,crawl_allowed,verification_status,verification_reference,
          compliance_status,approval_basis,approval_reference,terms_checked_at,terms_review_outcome,robots_status,robots_checked_at,robots_content_hash,
          allowed_path_prefixes,robots_reviewed_path_prefixes,crawler_contact_url,compliance_reviewed_by,compliance_reviewed_at,approval_expires_at,collection_mode,min_request_interval_ms)
          VALUES($1,'slot fixture',$2,'brand_official',true,'verified','fixture','approved','written_permission','fixture',now(),'explicit_permission','allowed',now(),repeat('a',32),
          ARRAY['/'],ARRAY['/'],'https://mazimi.example/bot','fixture',now(),now()+interval '30 days','direct_public',10000)")
            .bind(domain_id).bind(&domain).execute(&pool).await.unwrap();
        let started = std::time::Instant::now();
        assert_eq!(
            reserve_request_slot(&pool, domain_id, 10_000, MAX_SLOT_WAIT)
                .await
                .unwrap(),
            SlotOutcome::Reserved
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(
            reserve_request_slot(&pool, domain_id, 10_000, MAX_SLOT_WAIT)
                .await
                .unwrap(),
            SlotOutcome::Reserved
        );
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_secs(9), "waited only {elapsed:?}");
        assert!(elapsed < Duration::from_secs(20), "waited {elapsed:?}");
        // A far-future pause (sibling Retry-After) defers instead of sleeping.
        sqlx::query(
            "UPDATE benefit_source_domains SET next_request_at=now()+interval '1 day' WHERE id=$1",
        )
        .bind(domain_id)
        .execute(&pool)
        .await
        .unwrap();
        assert!(matches!(
            reserve_request_slot(&pool, domain_id, 10_000, MAX_SLOT_WAIT)
                .await
                .unwrap(),
            SlotOutcome::Deferred(_)
        ));
        sqlx::query("DELETE FROM benefit_source_domains WHERE id=$1")
            .bind(domain_id)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    /// The stored review of the exact host and path decides for a reader
    /// that needs no approval; a host nobody reviewed is left to robots.txt.
    #[tokio::test]
    async fn a_stored_review_decides_for_every_reader() {
        let Ok(database) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("TEST_DATABASE_URL unset; skipping database-backed access test");
            return;
        };
        let pool = PgPool::connect(&database).await.unwrap();
        let domain = format!("{}.example", Uuid::new_v4().simple());
        let id = approved_domain(&pool, &domain, "/portal/benefit").await;
        let url = |path: &str| Url::parse(&format!("https://{domain}{path}")).unwrap();
        let approved = Access::Approved {
            id,
            interval_ms: 5_000,
        };
        assert_eq!(
            access(&pool, &url("/portal/benefit/1")).await.unwrap(),
            approved
        );
        assert_eq!(
            access(&pool, &url("/portal/other")).await.unwrap(),
            Access::Refused
        );
        // A subdomain the approval does not name is another host.
        let other = Url::parse(&format!("https://www.{domain}/portal/benefit")).unwrap();
        assert_eq!(access(&pool, &other).await.unwrap(), Access::Unreviewed);
        assert_eq!(
            next_turn(&pool, &url("/portal/other"), Duration::ZERO).await,
            Turn::Refused
        );
        let page = url("/portal/benefit/1");
        assert_eq!(next_turn(&pool, &page, Duration::ZERO).await, Turn::Go);
        // The domain's own interval holds for this reader too.
        assert_eq!(next_turn(&pool, &page, Duration::ZERO).await, Turn::Later);
        for withdrawn in [
            "crawl_allowed=false",
            "crawl_allowed=false,compliance_status='rejected'",
            "crawl_allowed=false,compliance_status='expired'",
        ] {
            sqlx::query(&format!(
                "UPDATE benefit_source_domains SET {withdrawn} WHERE id=$1"
            ))
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
            assert_eq!(
                access(&pool, &page).await.unwrap(),
                Access::Refused,
                "{withdrawn}"
            );
            assert_eq!(next_turn(&pool, &page, Duration::ZERO).await, Turn::Refused);
            // The link check and the apply-link reader send nothing, not even
            // for robots.txt, and keep nothing about the site.
            let pacer = crate::link_resolver::check::Pacer::default();
            assert_eq!(
                crate::link_resolver::check::check(&pool, page.as_str(), "test", &pacer).await,
                crate::link_resolver::classify::Observation::Error {
                    code: "not_approved".into()
                }
            );
            let reader = crate::application_resources::apply_entry::fetch::Session::new(
                pool.clone(),
                "test".into(),
            );
            assert_eq!(
                reader.get(page.as_str()).await,
                crate::application_resources::apply_entry::fetch::Fetched::Error {
                    code: "not_approved".into()
                }
            );
            let kept: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM link_check_hosts WHERE origin=$1)")
                    .bind(format!("https://{domain}"))
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert!(!kept);
        }
        sqlx::query("UPDATE benefit_source_domains SET compliance_status='pending' WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(access(&pool, &page).await.unwrap(), Access::Unreviewed);
        remove(&pool, id).await;
    }

    /// The approved daily limit is one count for every fetcher: this slot,
    /// the corporate crawler's and the assistant's visit take from it, and
    /// the next Korean day starts at zero.
    #[tokio::test]
    async fn every_fetcher_counts_against_one_daily_limit() {
        let Ok(database) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("TEST_DATABASE_URL unset; skipping database-backed limit test");
            return;
        };
        let pool = PgPool::connect(&database).await.unwrap();
        let id = approved_domain(&pool, &format!("{}.example", Uuid::new_v4().simple()), "/").await;
        let set = |change: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query(&format!(
                    "UPDATE benefit_source_domains SET next_request_at=NULL{change} WHERE id=$1"
                ))
                .bind(id)
                .execute(&pool)
                .await
                .unwrap();
            }
        };
        let counts = || {
            sqlx::query_as::<_, (i32, i32)>(
                "SELECT requests_count,requests_day_before FROM benefit_source_domains WHERE id=$1",
            )
            .bind(id)
            .fetch_one(&pool)
        };
        set(",max_pages_per_day=7").await;
        let slot = |n| reserve_requests(&pool, id, 5_000, Duration::ZERO, n);
        assert_eq!(slot(1).await.unwrap(), SlotOutcome::Reserved);
        set("").await;
        assert!(
            crate::corporate_auto::policy::reserve_policy_slot(&pool, id, Duration::ZERO)
                .await
                .unwrap()
        );
        set("").await;
        // The assistant's visit may send three requests, and sent two.
        assert!(crate::sources::live_page::reserve_slot(&pool, id, 5_000, Duration::ZERO).await);
        assert_eq!(counts().await.unwrap(), (5, 0));
        crate::sources::live_page::settle(&pool, id, 2).await;
        assert_eq!(counts().await.unwrap(), (4, 0));
        set("").await;
        // Four are used: three more fit, four do not.
        assert!(matches!(slot(4).await.unwrap(), SlotOutcome::Deferred(_)));
        assert_eq!(slot(3).await.unwrap(), SlotOutcome::Reserved);
        set("").await;
        let SlotOutcome::Deferred(until) = slot(1).await.unwrap() else {
            panic!("the day is used up");
        };
        let midnight: bool = sqlx::query_scalar(
            "SELECT $1 = ((now() AT TIME ZONE 'Asia/Seoul')::date + 1)::timestamp AT TIME ZONE 'Asia/Seoul'",
        )
        .bind(until)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(midnight, "{until}");
        assert!(
            !crate::corporate_auto::policy::reserve_policy_slot(&pool, id, Duration::ZERO)
                .await
                .unwrap()
        );
        assert!(!crate::sources::live_page::reserve_slot(&pool, id, 5_000, Duration::ZERO).await);
        assert_eq!(counts().await.unwrap(), (7, 0));
        set(",requests_day=requests_day-1").await;
        assert_eq!(slot(1).await.unwrap(), SlotOutcome::Reserved);
        assert_eq!(counts().await.unwrap(), (1, 7));
        remove(&pool, id).await;
    }

    /// A host without a review has a pace and a day of its own, counted
    /// across runs.
    #[tokio::test]
    async fn a_host_without_a_review_is_asked_modestly() {
        let Ok(database) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("TEST_DATABASE_URL unset; skipping database-backed limit test");
            return;
        };
        let pool = PgPool::connect(&database).await.unwrap();
        let origin = format!("https://{}.example", Uuid::new_v4().simple());
        let url = Url::parse(&format!("{origin}/a")).unwrap();
        let set = |change: &'static str| {
            let (pool, origin) = (pool.clone(), origin.clone());
            async move {
                sqlx::query(&format!(
                    "UPDATE link_check_hosts SET next_request_at=NULL{change} WHERE origin=$1"
                ))
                .bind(origin)
                .execute(&pool)
                .await
                .unwrap();
            }
        };
        let ask = || next_turn(&pool, &url, Duration::ZERO);
        assert_eq!(ask().await, Turn::Go);
        assert_eq!(ask().await, Turn::Later, "the interval holds across runs");
        // A row made by the count is no robots.txt answer.
        let old: bool = sqlx::query_scalar(
            "SELECT fetched_at < now() - interval '1 year' FROM link_check_hosts WHERE origin=$1",
        )
        .bind(&origin)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(old);
        set(",requests_count=99").await;
        assert_eq!(ask().await, Turn::Go);
        set("").await;
        assert_eq!(ask().await, Turn::Later, "the day is used up");
        set(",requests_day=requests_day-1").await;
        assert_eq!(ask().await, Turn::Go);
        let counts: (i32, i32) = sqlx::query_as(
            "SELECT requests_count,requests_day_before FROM link_check_hosts WHERE origin=$1",
        )
        .bind(&origin)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(counts, (1, UNREVIEWED_REQUESTS_PER_DAY));
        sqlx::query("DELETE FROM link_check_hosts WHERE origin=$1")
            .bind(&origin)
            .execute(&pool)
            .await
            .unwrap();
    }

    pub(crate) async fn approved_domain(pool: &PgPool, domain: &str, path: &str) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO benefit_source_domains(id,organization_name,domain,source_role,crawl_allowed,verification_status,verification_reference,
          compliance_status,approval_basis,approval_reference,terms_checked_at,terms_review_outcome,robots_status,robots_checked_at,robots_content_hash,
          allowed_path_prefixes,robots_reviewed_path_prefixes,crawler_contact_url,compliance_reviewed_by,compliance_reviewed_at,approval_expires_at,collection_mode,min_request_interval_ms)
          VALUES($1,'slot fixture',$2,'brand_official',true,'verified','fixture','approved','written_permission','fixture',now(),'explicit_permission','allowed',now(),repeat('a',32),
          ARRAY[$3],ARRAY[$3],'https://mazimi.example/bot','fixture',now(),now()+interval '30 days','direct_public',5000)")
            .bind(id).bind(domain).bind(path).execute(pool).await.unwrap();
        id
    }

    pub(crate) async fn remove(pool: &PgPool, id: Uuid) {
        sqlx::query("DELETE FROM benefit_source_domains WHERE id=$1")
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
    }
}
