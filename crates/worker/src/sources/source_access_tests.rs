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
    crate::sources::live_page::settle(&pool, id, 2, Utc::now()).await;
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
