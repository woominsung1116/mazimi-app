use super::*;
use crate::corporate_auto::http::LoopbackHttp;
use crate::corporate_auto::VerifyMode;
use std::sync::{Arc, Mutex};

/// The database-backed tests share the census runs and the loopback host,
/// so they run one at a time.
static DB_LOCK: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

const UA: &str = "MazimiBenefitBot/1.0 (+https://mazimi.example/crawler-policy)";
const QUOTES: [&str; 2] = [
    "학생 인증 후 10% 할인 혜택을 제공해 드립니다.",
    "30일마다 인증 갱신 시, 할인 쿠폰이 재발급됩니다.",
];
const SPACING: std::time::Duration = std::time::Duration::from_millis(5);

/// A page long enough to rate as direct HTML, with no number in its filler.
fn page(body: &str) -> String {
    let filler =
        "브랜드 멤버십 안내 페이지입니다. 자세한 이용 방법은 고객센터에서 확인하실 수 있습니다. "
            .repeat(12);
    format!(
        "<html><head><title>t</title></head><body><main>{body}<p>{filler}</p></main></body></html>"
    )
}

/// The offer as its closed page stated it: both quotes, `months` beside them.
fn offer(percent: &str, months: &str) -> String {
    page(&format!(
        "<h2>학생 할인</h2><p>학생 인증 후 {percent}% 할인 혜택을 제공해 드립니다.</p>\
         <p>30일마다 인증 갱신 시, 할인 쿠폰이 재발급됩니다.</p><p>대상 상품 최대 {months}개월</p>"
    ))
}

fn fact(quote: &str, baseline: Option<&str>) -> Fact {
    Fact {
        program_id: Uuid::nil(),
        quote: quote.into(),
        window_signature: baseline.map(str::to_string),
        min_age: None,
        max_age: None,
    }
}

/// The facts of [`offer`]`("10", "12")` with the baselines its page gives.
fn stored_facts() -> Vec<Fact> {
    let source = PageEvidence::from_html(&offer("10", "12"));
    QUOTES
        .iter()
        .map(|quote| {
            let window = source.window_signature(quote).unwrap();
            fact(quote, Some(&evidence::stored_window(&window)))
        })
        .collect()
}

// ── pure ──────────────────────────────────────────────────────────────────

#[test]
fn the_switch_is_off_by_default_and_refuses_unknown_values() {
    for off in ["", "off", " OFF "] {
        assert_eq!(parse_mode(off).unwrap(), Mode::Off, "{off:?}");
    }
    assert_eq!(parse_mode("shadow").unwrap(), Mode::Shadow);
    assert_eq!(parse_mode("Live").unwrap(), Mode::Live);
    for bad in ["on", "true", "1", "liv"] {
        assert!(
            parse_mode(bad).unwrap_err().to_string().contains(MODE_FLAG),
            "{bad}"
        );
    }
    // Live moves or retires nothing unless the evidence job is live too.
    assert_eq!(effective_mode(Mode::Live, false), Mode::Shadow);
    assert_eq!(effective_mode(Mode::Live, true), Mode::Live);
    assert_eq!(effective_mode(Mode::Shadow, true), Mode::Shadow);
    assert_eq!(effective_mode(Mode::Off, true), Mode::Off);
}

#[test]
fn another_page_stands_in_only_when_it_states_every_fact_as_stored() {
    let facts = stored_facts();
    let states =
        |html: &str, facts: &[Fact]| states_every_fact(&PageEvidence::from_html(html), facts);
    assert!(states(&offer("10", "12"), &facts));
    // The same sentences in another layout still state the offer.
    assert!(states(
        &page("<ul><li>학생 인증 후 10% 할인 혜택을 제공해 드립니다.</li><li>30일마다 인증 갱신 시, 할인 쿠폰이 재발급됩니다.</li><li>대상 상품 최대 12개월</li></ul>"),
        &facts
    ));
    // Another value in the quote: the quote is not there.
    assert!(!states(&offer("20", "12"), &facts));
    // The quotes read the same but a value beside them changed.
    assert!(!states(&offer("10", "6"), &facts));
    // One of two quotes is not enough.
    assert!(!states(
        &page("<p>학생 인증 후 10% 할인 혜택을 제공해 드립니다.</p><p>대상 상품 최대 12개월</p>"),
        &facts
    ));
    // A fact our reader never confirmed has no baseline to compare with.
    assert!(!states(&offer("10", "12"), &[fact(QUOTES[0], None)]));
    // A baseline another reader version wrote is not ours to compare with.
    assert!(!states(
        &offer("10", "12"),
        &[fact(QUOTES[0], Some("w9:10%"))]
    ));
    // No fact at all: nothing a page could confirm.
    assert!(!states(&offer("10", "12"), &[]));
    // The age a quote states must be the programme's.
    let source = PageEvidence::from_html(&page(
        "<p>만 19세~34세 청년 고객에게 10% 할인 혜택을 제공합니다.</p>",
    ));
    let quote = "만 19세~34세 청년 고객에게 10% 할인 혜택을 제공합니다.";
    let window = evidence::stored_window(&source.window_signature(quote).unwrap());
    let aged = |min, max| Fact {
        min_age: min,
        max_age: max,
        ..fact(quote, Some(&window))
    };
    assert!(states_every_fact(&source, &[aged(Some(19), Some(34))]));
    assert!(!states_every_fact(&source, &[aged(Some(19), Some(29))]));
}

#[test]
fn retirement_needs_thirty_days_closed_and_three_searches() {
    let now = Utc::now();
    assert!(retire_due(now - Duration::days(30), 3, now));
    assert!(retire_due(now - Duration::days(80), 5, now));
    assert!(!retire_due(
        now - Duration::days(30) + Duration::minutes(1),
        3,
        now
    ));
    assert!(!retire_due(now - Duration::days(80), 2, now));
    assert!(!retire_due(now, 0, now));
}

#[test]
fn a_sighted_page_is_read_first_then_the_front_page_then_the_closest_path() {
    let facts = stored_facts();
    let wanted = [Wanted {
        program_id: Uuid::nil(),
        stand_in: StandIn::Quotes(&facts),
        closed_paths: vec!["/benefit/membership/youth.html".into()],
        rested: HashSet::new(),
        sighted: HashSet::from([url_key("https://b.example/old/match")]),
        never: HashSet::new(),
    }];
    let rank_of = |url: &str, depth| rank(&Url::parse(url).unwrap(), depth, &wanted);
    let sighted = rank_of("https://b.example/old/match", 2);
    let front = rank_of("https://b.example/", 0);
    let close = rank_of("https://b.example/benefit/membership/youth", 1);
    let far = rank_of("https://b.example/company/history", 1);
    assert!(
        sighted > front && front > close && close > far,
        "{sighted} {front} {close} {far}"
    );
}

// ── database + mock official sites ────────────────────────────────────────

/// (status, content type, body).
type Answer = (u16, &'static str, String);

#[derive(Clone, Default)]
struct Site {
    /// path → (status, content type, body); anything else answers 404.
    routes: Arc<Mutex<HashMap<String, Answer>>>,
    /// (path, user agent) of every request.
    hits: Arc<Mutex<Vec<(String, String)>>>,
}

impl Site {
    fn html(&self, path: &str, body: String) {
        self.routes
            .lock()
            .unwrap()
            .insert(path.into(), (200, "text/html; charset=utf-8", body));
    }

    fn robots(&self, body: &str) {
        self.routes
            .lock()
            .unwrap()
            .insert("/robots.txt".into(), (200, "text/plain", body.into()));
    }

    fn hits_of(&self, path: &str) -> usize {
        self.hits
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p == path)
            .count()
    }

    async fn serve(&self) -> String {
        use axum::response::IntoResponse;
        let site = self.clone();
        let app = axum::Router::new().fallback(move |request: axum::extract::Request| {
            let site = site.clone();
            async move {
                let path = request.uri().path().to_string();
                let agent = request
                    .headers()
                    .get("user-agent")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                site.hits.lock().unwrap().push((path.clone(), agent));
                let (status, content_type, body) =
                    site.routes.lock().unwrap().get(&path).cloned().unwrap_or((
                        404,
                        "text/plain",
                        "missing".into(),
                    ));
                (
                    axum::http::StatusCode::from_u16(status).unwrap(),
                    [("content-type", content_type)],
                    body,
                )
                    .into_response()
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{address}")
    }
}

/// The precheck of these tests: the loopback sites only, so the fixture
/// domains' own names are never requested.
fn loopback(row: &CandidateRow) -> std::result::Result<Url, &'static str> {
    Url::parse(&row.url)
        .ok()
        .filter(|url| url.host_str() == Some("127.0.0.1"))
        .ok_or("off_brand_domain")
}

async fn db() -> Option<PgPool> {
    let url = std::env::var("TEST_DATABASE_URL").ok()?;
    Some(
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(4)
            .connect(&url)
            .await
            .unwrap(),
    )
}

/// One brand with a closed host (the programme's source) and an open host.
struct World {
    brand: Uuid,
    closed_domain: Uuid,
    open_domain: Uuid,
    closed_candidate: Uuid,
    program: Uuid,
    closed_url: String,
}

/// `facts`: the programme rests on the evidence job with stored quotes, or
/// on a person's review with none. `closed_days`: the age of its hold.
/// `verdict`: the census lane and reason of its source.
async fn world(
    pool: &PgPool,
    closed_base: &str,
    open_base: &str,
    facts: bool,
    closed_days: i32,
    verdict: Option<(&str, &str)>,
) -> World {
    let w = World {
        brand: Uuid::new_v4(),
        closed_domain: Uuid::new_v4(),
        open_domain: Uuid::new_v4(),
        closed_candidate: Uuid::new_v4(),
        program: Uuid::new_v4(),
        closed_url: format!("{closed_base}/benefit/student"),
    };
    sqlx::query("INSERT INTO brands (id, name, normalized_name, source_type, source_id) VALUES ($1, $2, $2, 'fixture', $2)")
        .bind(w.brand).bind(format!("alt{}", w.brand.simple())).execute(pool).await.unwrap();
    for (id, seed) in [
        (w.closed_domain, &w.closed_url),
        (w.open_domain, &format!("{open_base}/company")),
    ] {
        sqlx::query("INSERT INTO benefit_source_domains (id, brand_id, organization_name, domain, source_role, verification_status, verification_reference, verified_at, compliance_status, collection_mode)
                     VALUES ($1, $2, 'alt fixture', $3, 'brand_official', 'verified', 'fixture', now(), 'pending', 'manual_review')")
            .bind(id).bind(w.brand).bind(format!("{}.alt.example", id.simple())).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO benefit_source_candidates (id, domain_id, url, canonical_url, discovered_via, status, candidate_kind)
                     VALUES ($1, $2, $3, $3, 'manual', 'verification_due', 'detail')")
            .bind(if id == w.closed_domain { w.closed_candidate } else { Uuid::new_v4() })
            .bind(id).bind(seed).execute(pool).await.unwrap();
    }
    sqlx::query("INSERT INTO programs (id, program_type, source_type, source_id, title, summary, provider_name, official_url, program_status, provider_kind, benefit_category, is_active, source_health, regions)
                 VALUES ($1, 'corporate_benefit', 'corporate_official', $2, '대체 출처 픽스처 학생 할인', '학생 10% 할인', '픽스처', $3, 'review_required', 'corporate', 'discount', false, 'review_due', ARRAY[]::text[])")
        .bind(w.program).bind(format!("fixture:{}", w.program)).bind(&w.closed_url).execute(pool).await.unwrap();
    sqlx::query(
        "INSERT INTO program_brands (program_id, brand_id, is_primary) VALUES ($1, $2, true)",
    )
    .bind(w.program)
    .bind(w.brand)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO program_source_monitors (program_id, candidate_id, verification_state, verified_at, review_due_at, verification_mode)
                 VALUES ($1, $2, 'review_due', now() - interval '60 days', now() - interval '30 days', $3)")
        .bind(w.program).bind(w.closed_candidate).bind(if facts { "evidence_auto" } else { "human" })
        .execute(pool).await.unwrap();
    sqlx::query("INSERT INTO program_source_holds (program_id, candidate_id, hold_reason, previous_is_active, previous_program_status, created_at)
                 VALUES ($1, $2, 'access_revoked', true, 'always_open', now() - make_interval(days => $3))")
        .bind(w.program).bind(w.closed_candidate).bind(closed_days).execute(pool).await.unwrap();
    if facts {
        for (index, stored) in stored_facts().iter().enumerate() {
            let (fact_type, value) = evidence::read_quote(&stored.quote);
            sqlx::query("INSERT INTO corporate_offer_facts (program_id, fact_type, value, quote, quote_key, evidence_source, window_signature, last_confirmed_at)
                         VALUES ($1, $2, $3, $4, $5, 'fixture', $6, now() - interval '40 days')")
                .bind(w.program).bind(fact_type).bind(value).bind(&stored.quote)
                .bind(format!("{:064x}", w.program.as_u128() ^ index as u128)).bind(&stored.window_signature)
                .execute(pool).await.unwrap();
        }
    }
    if let Some((lane, reason)) = verdict {
        // Two runs of the window, as the census leaves them.
        for days_ago in [20, 0] {
            census(pool, &w, lane, reason, days_ago).await;
        }
    }
    w
}

/// One completed census run, `days_ago` days old, rating the closed source.
async fn census(pool: &PgPool, w: &World, lane: &str, reason: &str, days_ago: i32) {
    let run: Uuid = sqlx::query_scalar("INSERT INTO corporate_census_runs (status, finished_at) VALUES ('completed', now() - make_interval(days => $1)) RETURNING id")
        .bind(days_ago).fetch_one(pool).await.unwrap();
    sqlx::query("INSERT INTO corporate_census_entries (run_id, subject_kind, domain_id, candidate_id, program_id, url, lane, reason, probed, robots_state, tos_signal)
                 VALUES ($1, 'monitor', $2, $3, $4, $5, $6, $7, $8, 'ok', 'none')")
        .bind(run).bind(w.closed_domain).bind(w.closed_candidate).bind(w.program).bind(&w.closed_url)
        .bind(lane).bind(reason).bind(lane == "direct").execute(pool).await.unwrap();
}

async fn round(pool: &PgPool, w: &World, mode: Mode) -> Summary {
    round_with(pool, w, mode, true).await
}

/// One run for the world's programme; `intake_live`: intake publishes.
async fn round_with(pool: &PgPool, w: &World, mode: Mode, intake_live: bool) -> Summary {
    sqlx::query(
        "UPDATE corporate_alternate_searches SET next_round_at = now() WHERE program_id = $1",
    )
    .bind(w.program)
    .execute(pool)
    .await
    .unwrap();
    let http = LoopbackHttp::new(UA);
    run_with(
        pool,
        Switches { mode, intake_live },
        false,
        &http,
        Some(vec![w.program]),
        Some(SPACING),
        loopback,
    )
    .await
    .unwrap()
}

fn only(summary: &Summary) -> &'static str {
    assert_eq!(summary.outcomes.len(), 1, "{summary:?}");
    summary.outcomes.keys().next().copied().unwrap()
}

/// (shown, retirement reason, live monitors, open holds by reason).
async fn state(
    pool: &PgPool,
    w: &World,
) -> (bool, Option<String>, Vec<(Uuid, String)>, Vec<String>) {
    let (active, reason): (bool, Option<String>) =
        sqlx::query_as("SELECT is_active, retirement_reason FROM programs WHERE id = $1")
            .bind(w.program)
            .fetch_one(pool)
            .await
            .unwrap();
    let monitors: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT candidate_id, verification_mode FROM program_source_monitors
         WHERE program_id = $1 AND verification_state <> 'retired' ORDER BY candidate_id",
    )
    .bind(w.program)
    .fetch_all(pool)
    .await
    .unwrap();
    let holds: Vec<String> = sqlx::query_scalar(
        "SELECT hold_reason FROM program_source_holds WHERE program_id = $1 AND resolved_at IS NULL ORDER BY 1",
    )
    .bind(w.program).fetch_all(pool).await.unwrap();
    (active, reason, monitors, holds)
}

async fn search_row(pool: &PgPool, w: &World) -> (String, i32, String) {
    sqlx::query_as("SELECT state, rounds, last_outcome FROM corporate_alternate_searches WHERE program_id = $1")
        .bind(w.program).fetch_one(pool).await.unwrap()
}

async fn cleanup(pool: &PgPool, w: &World) {
    sqlx::query("DELETE FROM programs WHERE id = $1")
        .bind(w.program)
        .execute(pool)
        .await
        .unwrap();
    for domain in [w.closed_domain, w.open_domain] {
        sqlx::query("DELETE FROM corporate_census_runs WHERE id IN (SELECT run_id FROM corporate_census_entries WHERE domain_id = $1)")
            .bind(domain).execute(pool).await.unwrap();
        sqlx::query("DELETE FROM benefit_source_candidates WHERE domain_id = $1")
            .bind(domain)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM benefit_source_domains WHERE id = $1")
            .bind(domain)
            .execute(pool)
            .await
            .unwrap();
    }
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(w.brand)
        .execute(pool)
        .await
        .unwrap();
}

/// A closed host (robots refuses every path) and an open host of the same
/// brand whose front page links to `/membership/student`.
async fn two_hosts(student_page: String) -> (Site, String, Site, String) {
    let closed = Site::default();
    closed.robots("User-agent: *\nDisallow: /\n");
    closed.html("/benefit/student", offer("10", "12"));
    let open = Site::default();
    open.robots("User-agent: *\nAllow: /\n");
    open.html(
        "/",
        page("<a href=\"/membership/student\">멤버십</a> <a href=\"/company\">회사 소개</a>"),
    );
    open.html("/company", page("<p>회사 소개 페이지입니다.</p>"));
    open.html("/membership/student", student_page);
    let closed_base = closed.serve().await;
    let open_base = open.serve().await;
    (closed, closed_base, open, open_base)
}

#[tokio::test]
async fn a_closed_source_moves_to_another_official_host_and_the_evidence_job_shows_the_offer_again()
{
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (closed, closed_base, open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let http = LoopbackHttp::new(UA);

    // Before this job: the evidence job alone leaves the offer held, with
    // no request to the closed page.
    evidence::run_with(
        &pool,
        VerifyMode::Live,
        &http,
        Some(vec![w.closed_candidate]),
        Some(SPACING),
    )
    .await
    .unwrap();
    assert_eq!(
        state(&pool, &w).await,
        (
            false,
            None,
            vec![(w.closed_candidate, "evidence_auto".into())],
            vec!["access_revoked".into()]
        )
    );

    // First read: the open host's page states every quote. Nothing moves.
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    assert_eq!(
        state(&pool, &w).await.2,
        vec![(w.closed_candidate, "evidence_auto".into())]
    );
    assert_eq!(
        closed.hits_of("/benefit/student"),
        0,
        "the closed page is never requested"
    );
    // A second read before 24 h is still a sighting.
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );

    // Shadow, a day later: it would move, and does not.
    sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '25 hours' WHERE program_id = $1 AND outcome = 'match'")
        .bind(w.program).execute(&pool).await.unwrap();
    assert_eq!(only(&round(&pool, &w, Mode::Shadow).await), "would_switch");
    assert_eq!(
        state(&pool, &w).await.2,
        vec![(w.closed_candidate, "evidence_auto".into())]
    );

    // Live, a day after the first read: the page becomes the source.
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "switched");
    let new_url = format!("{open_base}/membership/student");
    let (new_candidate, domain, via, parent): (Uuid, Uuid, String, Option<Uuid>) = sqlx::query_as(
        "SELECT id, domain_id, discovered_via, parent_candidate_id FROM benefit_source_candidates WHERE url = $1",
    )
    .bind(&new_url).fetch_one(&pool).await.unwrap();
    assert_eq!(
        (domain, via.as_str(), parent),
        (w.open_domain, "official_page", Some(w.closed_candidate))
    );
    // Still hidden: the new source's hold waits for the evidence job.
    assert_eq!(
        state(&pool, &w).await,
        (
            false,
            None,
            vec![(new_candidate, "evidence_auto".into())],
            vec!["evidence_failed".into()]
        )
    );
    let old_hold: (String, String) = sqlx::query_as(
        "SELECT resolution, resolution_note FROM program_source_holds WHERE program_id = $1 AND candidate_id = $2",
    )
    .bind(w.program).bind(w.closed_candidate).fetch_one(&pool).await.unwrap();
    assert_eq!(old_hold.0, "program_updated");
    assert!(old_hold.1.contains(&new_url), "{}", old_hold.1);
    let official: String = sqlx::query_scalar("SELECT official_url FROM programs WHERE id = $1")
        .bind(w.program)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(official, new_url);
    assert_eq!(search_row(&pool, &w).await.0, "adopted");
    // The brand stands behind the new source too.
    let branded: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM benefit_candidate_brands WHERE candidate_id = $1 AND brand_id = $2)")
        .bind(new_candidate).bind(w.brand).fetch_one(&pool).await.unwrap();
    assert!(branded);

    // The evidence job confirms the quotes on the new source and shows the offer.
    evidence::run_with(
        &pool,
        VerifyMode::Live,
        &http,
        Some(vec![new_candidate]),
        Some(SPACING),
    )
    .await
    .unwrap();
    assert_eq!(
        state(&pool, &w).await,
        (
            true,
            None,
            vec![(new_candidate, "evidence_auto".into())],
            vec![]
        )
    );
    // An offer that is shown is no longer this job's.
    assert_eq!(round(&pool, &w, Mode::Live).await.programmes, 0);
    // Every request carried our own user agent.
    for site in [&closed, &open] {
        assert!(site
            .hits
            .lock()
            .unwrap()
            .iter()
            .all(|(_, agent)| agent == UA));
    }
    cleanup(&pool, &w).await;
}

#[tokio::test]
async fn a_page_that_states_the_offer_differently_never_becomes_the_source_and_is_not_read_again() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    // The quotes read the same; a value beside them does not.
    let (_closed, closed_base, open, open_base) = two_hosts(offer("10", "6")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    let outcomes: Vec<(String, String)> = sqlx::query_as(
        "SELECT regexp_replace(url, '^https?://[^/]+', ''), outcome FROM corporate_alternate_pages WHERE program_id = $1 ORDER BY 1",
    )
    .bind(w.program).fetch_all(&pool).await.unwrap();
    assert_eq!(
        outcomes,
        vec![
            ("/company".into(), "no_match".into()),
            ("/membership/student".into(), "no_match".into())
        ]
    );
    assert_eq!(state(&pool, &w).await.3, vec!["access_revoked".to_string()]);
    // The next round reads the front page for new links, not those pages.
    let before = (open.hits_of("/membership/student"), open.hits_of("/"));
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    assert_eq!(
        (open.hits_of("/membership/student"), open.hits_of("/")),
        (before.0, before.1 + 1)
    );
    // A match that stops matching starts over: one sighting never counts twice.
    open.html("/membership/new", offer("10", "12"));
    open.html("/", page("<a href=\"/membership/new\">새 멤버십</a>"));
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '25 hours' WHERE program_id = $1 AND outcome = 'match'")
        .bind(w.program).execute(&pool).await.unwrap();
    open.html("/membership/new", offer("15", "12"));
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    open.html("/membership/new", offer("10", "12"));
    sqlx::query("UPDATE corporate_alternate_pages SET last_seen_at = now() - interval '31 days' WHERE program_id = $1")
        .bind(w.program).execute(&pool).await.unwrap();
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    assert_eq!(
        state(&pool, &w).await.2,
        vec![(w.closed_candidate, "evidence_auto".into())]
    );
    cleanup(&pool, &w).await;
}

#[tokio::test]
async fn robots_an_opt_out_and_another_programmes_page_are_respected() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;

    // robots closes the page that states the offer: it is not requested.
    open.robots("User-agent: *\nDisallow: /membership/\n");
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    assert_eq!(open.hits_of("/membership/student"), 0);

    // A file that names only other agents refuses us on every path.
    open.robots("User-agent: Googlebot\nAllow: /\n");
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    assert_eq!(
        (open.hits_of("/membership/student"), open.hits_of("/")),
        (0, 1)
    );

    // The page belongs to another programme's live monitor: left alone.
    open.robots("User-agent: *\nAllow: /\n");
    let other_program = Uuid::new_v4();
    let other_candidate = Uuid::new_v4();
    let student = format!("{open_base}/membership/student");
    sqlx::query("INSERT INTO benefit_source_candidates (id, domain_id, url, canonical_url, discovered_via, status, candidate_kind) VALUES ($1, $2, $3, $3, 'manual', 'approved', 'detail')")
        .bind(other_candidate).bind(w.open_domain).bind(&student).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO programs (id, program_type, source_type, source_id, title, provider_name, official_url, program_status, provider_kind, benefit_category, is_active, source_health, regions)
                 VALUES ($1, 'corporate_benefit', 'corporate_official', $2, '다른 혜택', '픽스처', $3, 'always_open', 'corporate', 'discount', true, 'current', ARRAY[]::text[])")
        .bind(other_program).bind(format!("fixture:{other_program}")).bind(&student).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO program_source_monitors (program_id, candidate_id, verification_state, verified_at, review_due_at, verification_mode) VALUES ($1, $2, 'current', now(), now() + interval '14 days', 'evidence_auto')")
        .bind(other_program).bind(other_candidate).execute(&pool).await.unwrap();
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    assert_eq!(open.hits_of("/membership/student"), 0);
    sqlx::query("DELETE FROM programs WHERE id = $1")
        .bind(other_program)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM benefit_source_candidates WHERE id = $1")
        .bind(other_candidate)
        .execute(&pool)
        .await
        .unwrap();

    // The publisher opted out of collection: nothing is requested, robots included.
    let optout: Uuid = sqlx::query_scalar(
        "INSERT INTO benefit_source_optouts (domain, scope, channel, effective_at) VALUES ('127.0.0.1', 'collection', 'web_form', now()) RETURNING id",
    )
    .fetch_one(&pool).await.unwrap();
    let before = open.hits.lock().unwrap().len();
    let summary = round(&pool, &w, Mode::Live).await;
    assert_eq!((only(&summary), summary.requests), ("no_alternate", 0));
    assert_eq!(open.hits.lock().unwrap().len(), before);
    sqlx::query("DELETE FROM benefit_source_optouts WHERE id = $1")
        .bind(optout)
        .execute(&pool)
        .await
        .unwrap();

    // A programme under a publisher opt-out hold is not this job's at all.
    sqlx::query("INSERT INTO program_source_holds (program_id, candidate_id, hold_reason, previous_is_active, previous_program_status) SELECT $1, id, 'publisher_optout', false, 'review_required' FROM benefit_source_candidates WHERE domain_id = $2")
        .bind(w.program).bind(w.open_domain).execute(&pool).await.unwrap();
    assert_eq!(round(&pool, &w, Mode::Live).await.programmes, 0);
    cleanup(&pool, &w).await;
}

#[tokio::test]
async fn a_programme_no_page_can_confirm_is_retired_only_after_thirty_days_and_three_searches() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (closed, closed_base, open, open_base) = two_hosts(offer("10", "12")).await;
    // A person's review was all it rested on: no quote a page could confirm.
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        false,
        31,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    for expected_rounds in 1..=2 {
        let summary = round(&pool, &w, Mode::Live).await;
        assert_eq!((only(&summary), summary.requests), ("no_alternate", 0));
        assert_eq!(
            search_row(&pool, &w).await,
            ("searching".into(), expected_rounds, "no_alternate".into())
        );
    }
    // Shadow says what live would do and changes nothing.
    assert_eq!(only(&round(&pool, &w, Mode::Shadow).await), "would_retire");
    assert_eq!(
        state(&pool, &w).await,
        (
            false,
            None,
            vec![(w.closed_candidate, "human".into())],
            vec!["access_revoked".into()]
        )
    );
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "retired");
    assert_eq!(
        state(&pool, &w).await,
        (false, Some(RETIREMENT_REASON.into()), vec![], vec![])
    );
    let (status, resolution, note): (String, String, String) = sqlx::query_as(
        "SELECT p.program_status, h.resolution, h.resolution_note FROM programs p JOIN program_source_holds h ON h.program_id = p.id WHERE p.id = $1",
    )
    .bind(w.program).fetch_one(&pool).await.unwrap();
    assert_eq!(
        (status.as_str(), resolution.as_str()),
        ("closed", "retired")
    );
    assert!(
        note.starts_with("Automatically retired: every source closed to our reader since"),
        "{note}"
    );
    assert_eq!(search_row(&pool, &w).await.0, "retired");
    // Retired is final for this job, and no page was requested for it.
    assert_eq!(round(&pool, &w, Mode::Live).await.programmes, 0);
    assert!(closed.hits.lock().unwrap().is_empty() && open.hits.lock().unwrap().is_empty());
    cleanup(&pool, &w).await;

    // A domain paused after a wall at every census of the window never gets
    // a verdict; a window with no readable census closes the source too.
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        false,
        31,
        Some(("impossible", "domain_paused")),
    )
    .await;
    for expected in ["no_alternate", "no_alternate", "retired"] {
        assert_eq!(only(&round(&pool, &w, Mode::Live).await), expected);
    }
    cleanup(&pool, &w).await;

    // Closed for less than thirty days: searched, never retired.
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        false,
        29,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    for _ in 0..4 {
        assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    }
    assert_eq!(state(&pool, &w).await.1, None);
    cleanup(&pool, &w).await;
}

#[tokio::test]
async fn a_source_not_proven_closed_is_never_a_round_and_never_retires() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    // No census verdict, then one that rates the source direct HTML: the
    // evidence job or intake reads it; this job neither searches nor retires.
    for verdict in [None, Some(("direct", "direct_html"))] {
        let w = world(&pool, &closed_base, &open_base, true, 90, verdict).await;
        for _ in 0..4 {
            let summary = round(&pool, &w, Mode::Live).await;
            assert_eq!(
                (only(&summary), summary.requests),
                ("not_proven_closed", 0),
                "{verdict:?}"
            );
        }
        assert_eq!(
            search_row(&pool, &w).await,
            ("searching".into(), 0, "not_proven_closed".into())
        );
        assert_eq!(
            state(&pool, &w).await,
            (
                false,
                None,
                vec![(w.closed_candidate, "evidence_auto".into())],
                vec!["access_revoked".into()]
            )
        );
        cleanup(&pool, &w).await;
    }
    // A shown programme, and one held for another reason, are not selected.
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        90,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    sqlx::query(
        "UPDATE program_source_holds SET hold_reason = 'evidence_failed' WHERE program_id = $1",
    )
    .bind(w.program)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(round(&pool, &w, Mode::Live).await.programmes, 0);
    // Off sends nothing and reads nothing.
    sqlx::query(
        "UPDATE program_source_holds SET hold_reason = 'access_revoked' WHERE program_id = $1",
    )
    .bind(w.program)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(round(&pool, &w, Mode::Off).await, Summary::default());
    cleanup(&pool, &w).await;
}

#[tokio::test]
async fn an_evidence_programme_with_no_other_page_retires_after_the_same_wait() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    // The open host states another offer; the sitemap lists its pages.
    let (_closed, closed_base, open, open_base) = two_hosts(offer("30", "12")).await;
    open.routes.lock().unwrap().insert(
        "/sitemap.xml".into(),
        (200, "text/plain", format!("<urlset><url><loc>{open_base}/membership/student</loc></url><url><loc>{open_base}/news/1</loc></url></urlset>")),
    );
    open.html("/news/1", page("<p>새 매장을 열었습니다.</p>"));
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        45,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    for _ in 0..2 {
        assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    }
    let vias: Vec<(String, String)> = sqlx::query_as(
        "SELECT regexp_replace(url, '^https?://[^/]+', ''), via FROM corporate_alternate_pages WHERE program_id = $1 ORDER BY 1",
    )
    .bind(w.program).fetch_all(&pool).await.unwrap();
    assert_eq!(
        vias,
        vec![
            ("/company".into(), "link".into()),
            ("/membership/student".into(), "sitemap".into()),
            ("/news/1".into(), "sitemap".into()),
        ]
    );
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "retired");
    let (reason, facts_left): (Option<String>, i64) = sqlx::query_as(
        "SELECT p.retirement_reason, (SELECT count(*) FROM corporate_offer_facts f WHERE f.program_id = p.id AND f.status <> 'retired') FROM programs p WHERE p.id = $1",
    )
    .bind(w.program).fetch_one(&pool).await.unwrap();
    assert_eq!(
        (reason.as_deref(), facts_left),
        (Some(RETIREMENT_REASON), 0)
    );
    cleanup(&pool, &w).await;
}

#[tokio::test]
async fn the_new_tables_are_service_only() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    for table in ["corporate_alternate_searches", "corporate_alternate_pages"] {
        let (enabled, forced): (bool, bool) = sqlx::query_as(
            "SELECT relrowsecurity, relforcerowsecurity FROM pg_class WHERE relname = $1",
        )
        .bind(table)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(
            enabled && forced,
            "{table} must ENABLE and FORCE row level security"
        );
        let policies: Vec<String> =
            sqlx::query_scalar("SELECT qual FROM pg_policies WHERE tablename = $1")
                .bind(table)
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(policies, vec!["is_service_role()".to_string()], "{table}");
    }
}

/// A points membership a person registered: no stored quote, its page
/// closed. An official page that states the brand's own rate becomes its
/// source; intake reads it under membership scope, stores the page's
/// sentences as the facts and shows the offer with the template text.
#[tokio::test]
async fn an_unread_membership_moves_to_a_page_that_states_it_and_intake_gives_it_facts() {
    use crate::corporate_auto::{intake, publish};
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, open, open_base) = two_hosts(page("<p>준비 중입니다.</p>")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        false,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let brand: String = sqlx::query_scalar("SELECT name FROM brands WHERE id = $1")
        .bind(w.brand)
        .fetch_one(&pool)
        .await
        .unwrap();
    let membership = |rate: &str| {
        page(&format!(
            "<section><h2>멤버십 포인트 안내</h2><p>{brand} 매장에서 결제 금액의 {rate}%가 포인트로 적립됩니다.</p>\
             <p>{brand}에서 1,000P 이상 보유 시 10P 단위로 사용 가능합니다.</p></section>"
        ))
    };
    open.html("/membership/student", membership("0.5"));

    // Not a membership by its own row: no page is read for it.
    let summary = round(&pool, &w, Mode::Live).await;
    assert_eq!((only(&summary), summary.requests), ("no_alternate", 0));
    sqlx::query("UPDATE programs SET benefit_category = 'membership', title = $2, summary = '결제 금액의 5%를 적립합니다.' WHERE id = $1")
        .bind(w.program)
        .bind(format!("{brand} 멤버십 포인트"))
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    // The rate changed between the two reads: the day starts over.
    sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '25 hours' WHERE program_id = $1 AND outcome = 'match'")
        .bind(w.program).execute(&pool).await.unwrap();
    open.html("/membership/student", membership("0.3"));
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '25 hours' WHERE program_id = $1 AND outcome = 'match'")
        .bind(w.program).execute(&pool).await.unwrap();
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "switched");

    let new_url = format!("{open_base}/membership/student");
    let (new_candidate, read_scope): (Uuid, Option<String>) =
        sqlx::query_as("SELECT id, read_scope FROM benefit_source_candidates WHERE url = $1")
            .bind(&new_url)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(read_scope.as_deref(), Some("membership"));
    // On intake's schedule from the switch on (architecture review L1).
    let scheduled: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM corporate_intake_state WHERE candidate_id = $1 AND next_attempt_at <= now()",
    )
    .bind(new_candidate)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(scheduled, 1);
    // Still hidden, still a person's source, no fact yet.
    assert_eq!(
        state(&pool, &w).await,
        (
            false,
            None,
            vec![(new_candidate, "human".into())],
            vec!["evidence_failed".into()]
        )
    );

    // Intake: the same offer a day apart, then the publish gate.
    let http = LoopbackHttp::new(UA);
    let pass = || async {
        sqlx::query(
            "UPDATE corporate_intake_state SET next_attempt_at = now() WHERE candidate_id = $1",
        )
        .bind(new_candidate)
        .execute(&pool)
        .await
        .unwrap();
        intake::run_with(
            &pool,
            intake::Mode::Live,
            false,
            &http,
            Some(vec![new_candidate]),
            20,
            Some(SPACING),
            loopback,
            publish::PAGE_ENDING_SCAN,
        )
        .await
        .unwrap();
        sqlx::query_as::<_, (String, String)>(
            "SELECT outcome, COALESCE(detail, '') FROM corporate_intake_decisions WHERE candidate_id = $1 ORDER BY decided_at DESC, id LIMIT 1",
        )
        .bind(new_candidate)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    assert_eq!(pass().await.0, "awaiting_stability");
    sqlx::query("UPDATE corporate_intake_offers SET first_seen_at = first_seen_at - interval '25 hours' WHERE candidate_id = $1")
        .bind(new_candidate).execute(&pool).await.unwrap();
    let decided = pass().await;
    assert_eq!(decided.0, "published", "{decided:?}");
    assert_eq!(
        state(&pool, &w).await,
        (
            true,
            None,
            vec![(new_candidate, "evidence_auto".into())],
            vec![]
        )
    );
    let (title, shown): (String, String) =
        sqlx::query_as("SELECT title, summary FROM programs WHERE id = $1")
            .bind(w.program)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(title, format!("{brand} 포인트 0.3% 적립"));
    // The person's summary said 5%; what is shown is what the page states.
    assert!(shown.starts_with("포인트 0.3% 적립 혜택을 받을 수 있습니다. 포인트는 1,000P 이상 보유 시 10P 단위로 사용할 수 있습니다."), "{shown}");
    assert!(!shown.contains("5%를"), "{shown}");
    let quotes: Vec<String> = sqlx::query_scalar(
        "SELECT quote FROM corporate_offer_facts WHERE program_id = $1 AND status <> 'retired' ORDER BY quote",
    )
    .bind(w.program)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        quotes
            .iter()
            .any(|q| q.contains("0.3%가 포인트로 적립됩니다")),
        "{quotes:?}"
    );
    assert!(
        quotes
            .iter()
            .any(|q| q.contains("10P 단위로 사용 가능합니다")),
        "{quotes:?}"
    );
    // The evidence job keeps it under the same scope from now on.
    evidence::run_with(
        &pool,
        VerifyMode::Live,
        &http,
        Some(vec![new_candidate]),
        Some(SPACING),
    )
    .await
    .unwrap();
    assert!(state(&pool, &w).await.0);
    cleanup(&pool, &w).await;
}

/// A membership moved to a page that intake then keeps refusing is on an
/// open page, so no search round counts it closed. It is retired after
/// three refused days two weeks apart, with the reason.
#[tokio::test]
async fn a_moved_membership_intake_keeps_refusing_is_retired_with_the_reason() {
    use crate::corporate_auto::{intake, publish};
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, open, open_base) = two_hosts(page("<p>준비 중입니다.</p>")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        false,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let brand: String = sqlx::query_scalar("SELECT name FROM brands WHERE id = $1")
        .bind(w.brand)
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE programs SET benefit_category = 'membership' WHERE id = $1")
        .bind(w.program)
        .execute(&pool)
        .await
        .unwrap();
    open.html(
        "/membership/student",
        page(&format!("<section><h2>멤버십 포인트 안내</h2><p>{brand} 매장에서 결제 금액의 0.5%가 포인트로 적립됩니다.</p></section>")),
    );
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '25 hours' WHERE program_id = $1 AND outcome = 'match'")
        .bind(w.program).execute(&pool).await.unwrap();
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "switched");
    let new_candidate: Uuid =
        sqlx::query_scalar("SELECT id FROM benefit_source_candidates WHERE url = $1")
            .bind(format!("{open_base}/membership/student"))
            .fetch_one(&pool)
            .await
            .unwrap();

    // The page no longer states the membership: intake refuses it.
    open.html(
        "/membership/student",
        page("<p>멤버십 안내를 준비하고 있습니다.</p>"),
    );
    let http = LoopbackHttp::new(UA);
    let refuse = |days_ago: i32| {
        let pool = pool.clone();
        let http = &http;
        async move {
            sqlx::query(
                "UPDATE corporate_intake_state SET next_attempt_at = now() WHERE candidate_id = $1",
            )
            .bind(new_candidate)
            .execute(&pool)
            .await
            .unwrap();
            intake::run_with(
                &pool,
                intake::Mode::Live,
                false,
                http,
                Some(vec![new_candidate]),
                20,
                Some(SPACING),
                loopback,
                publish::PAGE_ENDING_SCAN,
            )
            .await
            .unwrap();
            // The newest decision, made `days_ago` days ago.
            let outcome: String = sqlx::query_scalar(
                "UPDATE corporate_intake_decisions SET decided_at = now() - make_interval(days => $2)
                 WHERE id = (SELECT id FROM corporate_intake_decisions WHERE candidate_id = $1 ORDER BY decided_at DESC, id LIMIT 1)
                 RETURNING outcome",
            )
            .bind(new_candidate).bind(days_ago).fetch_one(&pool).await.unwrap();
            outcome
        }
    };
    let retire_round = |mode: Mode| {
        let pool = pool.clone();
        let http = &http;
        let program = w.program;
        async move {
            run_with(
                &pool,
                Switches {
                    mode,
                    intake_live: true,
                },
                false,
                http,
                Some(vec![program]),
                Some(SPACING),
                loopback,
            )
            .await
            .unwrap()
            .outcomes
        }
    };
    // The move itself, and the hold it left, are three weeks old.
    sqlx::query("UPDATE corporate_alternate_searches SET settled_at = now() - interval '22 days' WHERE program_id = $1")
        .bind(w.program).execute(&pool).await.unwrap();
    sqlx::query("UPDATE program_source_holds SET created_at = now() - interval '22 days' WHERE program_id = $1 AND resolved_at IS NULL")
        .bind(w.program).execute(&pool).await.unwrap();
    assert_eq!(refuse(14).await, "no_membership_offer");
    assert_eq!(refuse(7).await, "no_membership_offer");
    // Two refused days: not yet.
    assert!(retire_round(Mode::Live).await.is_empty());
    // A transient failure is not a refusal.
    sqlx::query("INSERT INTO corporate_intake_decisions (mode, candidate_id, outcome, gate) VALUES ('live', $1, 'page_unreachable', 'transient')")
        .bind(new_candidate).execute(&pool).await.unwrap();
    assert!(retire_round(Mode::Live).await.is_empty());
    assert_eq!(refuse(0).await, "no_membership_offer");
    // Shadow says so and changes nothing.
    assert_eq!(
        retire_round(Mode::Shadow).await,
        BTreeMap::from([("would_retire", 1)])
    );
    assert_eq!(state(&pool, &w).await.1, None);
    assert_eq!(
        retire_round(Mode::Live).await,
        BTreeMap::from([("retired", 1)])
    );
    assert_eq!(
        state(&pool, &w).await,
        (false, Some(RETIREMENT_REASON.into()), vec![], vec![])
    );
    let note: String = sqlx::query_scalar(
        "SELECT resolution_note FROM program_source_holds WHERE program_id = $1 AND candidate_id = $2",
    )
    .bind(w.program).bind(new_candidate).fetch_one(&pool).await.unwrap();
    assert!(
        note.contains("on 3 days, last as no_membership_offer"),
        "{note}"
    );
    assert_eq!(search_row(&pool, &w).await.0, "retired");
    assert!(retire_round(Mode::Live).await.is_empty());
    cleanup(&pool, &w).await;
}

/// Security review M1: a page a person rejected is not read as a source,
/// and a switch onto it (a rejection that lands between the read and the
/// switch) is refused with the rejection and the programme's link intact.
#[tokio::test]
async fn a_page_a_person_rejected_is_never_read_nor_approved_again() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let student = format!("{open_base}/membership/student");
    let rejected = Uuid::new_v4();
    sqlx::query("INSERT INTO benefit_source_candidates (id, domain_id, url, canonical_url, discovered_via, status, candidate_kind) VALUES ($1, $2, $3, $3, 'manual', 'rejected', 'detail')")
        .bind(rejected).bind(w.open_domain).bind(&student).execute(&pool).await.unwrap();
    let candidate = || async {
        sqlx::query_as::<_, (String, Option<Uuid>)>(
            "SELECT status, program_id FROM benefit_source_candidates WHERE id = $1",
        )
        .bind(rejected)
        .fetch_one(&pool)
        .await
        .unwrap()
    };

    // The page states the offer as stored, yet it is not even requested.
    for _ in 0..2 {
        assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
        sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '25 hours' WHERE program_id = $1 AND outcome = 'match'")
            .bind(w.program).execute(&pool).await.unwrap();
    }
    assert_eq!(open.hits_of("/membership/student"), 0);
    assert_eq!(candidate().await, ("rejected".into(), None));

    // The switch itself refuses it, and writes nothing.
    let read = PageRead {
        program_id: w.program,
        domain_id: w.open_domain,
        url: student.clone(),
        via: "link",
        outcome: "match",
        detail: String::new(),
        membership: false,
    };
    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        switch_source(&mut tx, w.program, &read).await.unwrap(),
        Err("page_rejected")
    );
    tx.commit().await.unwrap();
    assert_eq!(candidate().await, ("rejected".into(), None));
    let official: String = sqlx::query_scalar("SELECT official_url FROM programs WHERE id = $1")
        .bind(w.program)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(official, w.closed_url);
    assert_eq!(
        state(&pool, &w).await.2,
        vec![(w.closed_candidate, "evidence_auto".into())]
    );

    // A page kept for another programme is refused the same way.
    let other_program = Uuid::new_v4();
    sqlx::query("INSERT INTO programs (id, program_type, source_type, source_id, title, provider_name, official_url, program_status, provider_kind, benefit_category, is_active, source_health, regions)
                 VALUES ($1, 'corporate_benefit', 'corporate_official', $2, '다른 혜택', '픽스처', $3, 'review_required', 'corporate', 'discount', false, 'review_due', ARRAY[]::text[])")
        .bind(other_program).bind(format!("fixture:{other_program}")).bind(&student).execute(&pool).await.unwrap();
    sqlx::query(
        "UPDATE benefit_source_candidates SET status = 'verification_due', program_id = $2 WHERE id = $1",
    )
    .bind(rejected)
    .bind(other_program)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    assert_eq!(open.hits_of("/membership/student"), 0);
    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        switch_source(&mut tx, w.program, &read).await.unwrap(),
        Err("page_owned_by_another_programme")
    );
    tx.commit().await.unwrap();
    assert_eq!(
        candidate().await,
        ("verification_due".into(), Some(other_program))
    );
    sqlx::query("DELETE FROM programs WHERE id = $1")
        .bind(other_program)
        .execute(&pool)
        .await
        .unwrap();
    cleanup(&pool, &w).await;
}

/// A search the host's daily limit cut short is no round towards retirement
/// and goes on when the next Korean day starts.
#[tokio::test]
async fn a_search_the_daily_limit_cut_short_is_no_round() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        90,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let http = LoopbackHttp::new(UA);
    let search = |state: &'static str| {
        let (pool, http, w) = (&pool, &http, &w);
        async move {
            sqlx::query(&format!(
                "UPDATE benefit_source_domains SET {state} WHERE id = ANY($1)"
            ))
            .bind([w.open_domain, w.closed_domain])
            .execute(pool)
            .await
            .unwrap();
            sqlx::query("UPDATE corporate_alternate_searches SET next_round_at = now() WHERE program_id = $1")
                .bind(w.program)
                .execute(pool)
                .await
                .unwrap();
            let only_this = Some(vec![w.program]);
            let summary = run_with(pool, LIVE, false, http, only_this, None, loopback).await;
            assert_eq!(only(&summary.unwrap()), "no_alternate");
            sqlx::query_as::<_, (i32, bool)>(
                "SELECT rounds, next_round_at = ((now() AT TIME ZONE 'Asia/Seoul')::date + 1)::timestamp AT TIME ZONE 'Asia/Seoul'
                 FROM corporate_alternate_searches WHERE program_id = $1",
            )
            .bind(w.program)
            .fetch_one(pool)
            .await
            .unwrap()
        }
    };
    let used = "requests_count = max_pages_per_day, requests_day = (now() AT TIME ZONE 'Asia/Seoul')::date";
    for _ in 0..4 {
        assert_eq!(search(used).await, (0, true));
    }
    // A host that is closed to us for days is a search without a result.
    let paused = "requests_count = 0, next_request_at = now() + interval '5 days'";
    assert_eq!(search(paused).await, (1, false));
    assert_eq!(open.hits_of("/robots.txt"), 0);
    cleanup(&pool, &w).await;
}

/// Security review L1 and I1: retirement touches a hidden, unretired
/// corporate programme only, and one that changed meanwhile is skipped
/// with nothing written instead of failing the run.
#[tokio::test]
async fn retirement_skips_a_programme_that_is_not_a_hidden_corporate_one() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        40,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let attempt = || async {
        let mut tx = pool.begin().await.unwrap();
        let retired = retire(&mut tx, w.program, "fixture").await.unwrap();
        tx.commit().await.unwrap();
        retired
    };

    // Another kind of programme is never this job's to retire.
    sqlx::query("UPDATE programs SET program_type = 'campus_benefit' WHERE id = $1")
        .bind(w.program)
        .execute(&pool)
        .await
        .unwrap();
    assert!(!attempt().await);
    // Nor one shown again meanwhile.
    sqlx::query(
        "UPDATE programs SET program_type = 'corporate_benefit', is_active = true, program_status = 'always_open', source_health = 'current' WHERE id = $1",
    )
    .bind(w.program)
    .execute(&pool)
    .await
    .unwrap();
    assert!(!attempt().await);
    let (_, reason, monitors, holds) = state(&pool, &w).await;
    assert_eq!(reason, None);
    assert_eq!(monitors, vec![(w.closed_candidate, "evidence_auto".into())]);
    assert_eq!(holds, vec!["access_revoked".to_string()]);

    // Hidden and corporate: retired once; the second call is a skip, not an error.
    sqlx::query("UPDATE programs SET is_active = false WHERE id = $1")
        .bind(w.program)
        .execute(&pool)
        .await
        .unwrap();
    assert!(attempt().await);
    assert!(!attempt().await);
    assert_eq!(state(&pool, &w).await.1.as_deref(), Some(RETIREMENT_REASON));
    cleanup(&pool, &w).await;
}

/// Security review L2: the opt-out is asked before every sitemap request.
/// One that covers a sitemap path stops that fetch and no other; one that
/// covers the robots file stops the search before any request.
#[tokio::test]
async fn an_opt_out_that_covers_a_sitemap_path_stops_that_fetch() {
    let site = Site::default();
    let base = site.serve().await;
    site.robots(&format!(
        "User-agent: *\nAllow: /\nSitemap: {base}/maps/index.xml\n"
    ));
    let xml = |body: String| (200, "application/xml", body);
    {
        let mut routes = site.routes.lock().unwrap();
        routes.insert(
            "/maps/index.xml".into(),
            xml(format!(
                "<sitemapindex><sitemap><loc>{base}/maps/open.xml</loc></sitemap>\
                 <sitemap><loc>{base}/private/closed.xml</loc></sitemap></sitemapindex>"
            )),
        );
        routes.insert(
            "/maps/open.xml".into(),
            xml(format!("<urlset><url><loc>{base}/a</loc></url></urlset>")),
        );
        routes.insert(
            "/private/closed.xml".into(),
            xml(format!("<urlset><url><loc>{base}/b</loc></url></urlset>")),
        );
        routes.insert(
            "/sitemap.xml".into(),
            xml(format!("<urlset><url><loc>{base}/c</loc></url></urlset>")),
        );
    }
    let origin = Url::parse(&format!("{base}/")).unwrap();
    let http = LoopbackHttp::new(UA);
    let paths = |urls: Vec<Url>| {
        let mut paths: Vec<String> = urls.iter().map(|u| u.path().to_string()).collect();
        paths.sort();
        paths
    };

    // A url_prefix opt-out over /private/.
    let prefix = format!("{base}/private/");
    let covered = |url: &Url| url.as_str().starts_with(&prefix);
    let mut session =
        DomainSession::new(&http, None, None, false, 0, 20).with_test_spacing(SPACING);
    let urls = evidence::sitemap_urls(&mut session, &origin, false, &covered).await;
    assert_eq!(paths(urls), vec!["/a".to_string(), "/c".to_string()]);
    assert_eq!(
        (
            site.hits_of("/maps/index.xml"),
            site.hits_of("/maps/open.xml"),
            site.hits_of("/private/closed.xml"),
            site.hits_of("/sitemap.xml"),
        ),
        (1, 1, 0, 1)
    );

    // One that covers the whole host: nothing is requested, robots included.
    let before = site.hits.lock().unwrap().len();
    let everything = |_: &Url| true;
    let mut session =
        DomainSession::new(&http, None, None, false, 0, 20).with_test_spacing(SPACING);
    assert!(
        evidence::sitemap_urls(&mut session, &origin, false, &everything)
            .await
            .is_empty()
    );
    assert_eq!(site.hits.lock().unwrap().len(), before);
}

// ── the review batch of 12-12: exits of held programmes, health ───────────

/// One intake decision on `candidate`, made `days_ago` days ago.
async fn decide(
    pool: &PgPool,
    candidate: Uuid,
    mode: &str,
    gate: &str,
    outcome: &str,
    days_ago: f64,
) {
    sqlx::query(
        "INSERT INTO corporate_intake_decisions (mode, candidate_id, outcome, gate, decided_at)
         VALUES ($1, $2, $3, $4, now() - make_interval(secs => $5))",
    )
    .bind(mode)
    .bind(candidate)
    .bind(outcome)
    .bind(gate)
    .bind(days_ago * 86_400.0)
    .execute(pool)
    .await
    .unwrap();
}

/// The world's programme held by the evidence job instead of a closed
/// source: its hold is `evidence_failed`, `days` old.
async fn held_by_evidence(pool: &PgPool, w: &World, days: i32) {
    sqlx::query(
        "UPDATE program_source_holds SET hold_reason = 'evidence_failed',
                created_at = now() - make_interval(days => $2)
         WHERE program_id = $1 AND resolved_at IS NULL",
    )
    .bind(w.program)
    .bind(days)
    .execute(pool)
    .await
    .unwrap();
}

async fn hold_note(pool: &PgPool, w: &World) -> String {
    sqlx::query_scalar(
        "SELECT resolution_note FROM program_source_holds WHERE program_id = $1 ORDER BY resolved_at DESC LIMIT 1",
    )
    .bind(w.program)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Architecture review H1: a source on a domain our own policy withdrew is
/// never rated by the census again. It counts as closed, so the programme
/// is searched and retired instead of waiting for a verdict for good; and
/// the health row counts a programme never proven closed.
#[tokio::test]
async fn a_source_on_a_domain_our_policy_withdrew_counts_as_closed() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let unproven = |block: serde_json::Value| block["not_proven_closed_overdue"].as_i64().unwrap();
    let before = unproven(health_block(&pool).await.unwrap());
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    // No census verdict at all, closed for 61 days.
    let w = world(&pool, &closed_base, &open_base, false, 61, None).await;
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "not_proven_closed"
    );
    let block = health_block(&pool).await.unwrap();
    assert_eq!(unproven(block.clone()), before + 1);
    let mut live = block;
    live["configured_mode"] = "live".into();
    live["effective_mode"] = "live".into();
    assert!(stalled(&live).is_some(), "{live}");

    sqlx::query("UPDATE benefit_source_domains SET collection_mode = 'blocked' WHERE id = $1")
        .bind(w.closed_domain)
        .execute(&pool)
        .await
        .unwrap();
    for _ in 0..2 {
        assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    }
    assert_eq!(unproven(health_block(&pool).await.unwrap()), before);
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "retired");
    assert_eq!(state(&pool, &w).await.1.as_deref(), Some(RETIREMENT_REASON));
    cleanup(&pool, &w).await;
}

/// Architecture review H2 with code review HIGH-4: one exit rule for every
/// held programme. Intake refusing the source on three days, the first two
/// weeks ago, retires it with the reason; what a shadow run decides, a
/// paused domain, a publish cap and a transient failure are no refusals,
/// and a page that passes again stops the count.
#[tokio::test]
async fn a_held_programme_intake_keeps_refusing_is_retired_and_a_wait_is_no_refusal() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(&pool, &closed_base, &open_base, true, 20, None).await;
    held_by_evidence(&pool, &w, 20).await;
    let run = |mode: Mode| {
        let pool = pool.clone();
        let w = &w;
        async move { round(&pool, w, mode).await.outcomes }
    };
    // Three days of an intake in shadow, and three days of waits.
    for days in [15.0, 7.0, 0.5] {
        decide(
            &pool,
            w.closed_candidate,
            "shadow",
            "publish",
            "would_publish",
            days,
        )
        .await;
        decide(
            &pool,
            w.closed_candidate,
            "shadow",
            "reader_a",
            "offer_ended",
            days,
        )
        .await;
        decide(
            &pool,
            w.closed_candidate,
            "live",
            "policy",
            "domain_paused",
            days,
        )
        .await;
        decide(
            &pool,
            w.closed_candidate,
            "live",
            "publish",
            "publish_cap",
            days,
        )
        .await;
        decide(
            &pool,
            w.closed_candidate,
            "live",
            "transient",
            "page_unreachable",
            days,
        )
        .await;
        // A page we may not read is closed, not refused for what it states
        // (re-review MEDIUM-B): robots never retires through this rule.
        decide(
            &pool,
            w.closed_candidate,
            "live",
            "policy",
            "robots_disallow",
            days,
        )
        .await;
        // A curated row handed to a person is neither refused nor passed.
        decide(
            &pool,
            w.closed_candidate,
            "live",
            "publish",
            "held_for_review",
            days,
        )
        .await;
    }
    assert!(run(Mode::Live).await.is_empty());

    // Live refusals: two days are not enough.
    decide(
        &pool,
        w.closed_candidate,
        "live",
        "reader_a",
        "offer_ended",
        15.0,
    )
    .await;
    decide(
        &pool,
        w.closed_candidate,
        "live",
        "reader_a",
        "offer_ended",
        7.0,
    )
    .await;
    assert!(run(Mode::Live).await.is_empty());
    decide(
        &pool,
        w.closed_candidate,
        "live",
        "ending_scan",
        "offer_ended_scan",
        0.2,
    )
    .await;
    assert_eq!(
        run(Mode::Shadow).await,
        BTreeMap::from([("would_retire", 1)])
    );
    assert_eq!(state(&pool, &w).await.1, None);
    // The page passed every gate since: not refused any more.
    decide(
        &pool,
        w.closed_candidate,
        "live",
        "stability",
        "awaiting_stability",
        0.1,
    )
    .await;
    assert!(run(Mode::Live).await.is_empty());
    sqlx::query("UPDATE corporate_intake_decisions SET decided_at = now() - interval '30 days' WHERE candidate_id = $1 AND outcome = 'awaiting_stability'")
        .bind(w.closed_candidate).execute(&pool).await.unwrap();

    assert_eq!(run(Mode::Live).await, BTreeMap::from([("retired", 1)]));
    assert_eq!(
        state(&pool, &w).await,
        (false, Some(RETIREMENT_REASON.into()), vec![], vec![])
    );
    let note = hold_note(&pool, &w).await;
    assert!(
        note.contains("intake refused its source")
            && note.contains("on 3 days, last as offer_ended_scan"),
        "{note}"
    );
    assert_eq!(search_row(&pool, &w).await.0, "retired");
    assert!(run(Mode::Live).await.is_empty());
    cleanup(&pool, &w).await;
}

/// Architecture review H2: a held source rereading cannot republish (several
/// programmes on it, or a page that flaps) had no exit but a person. It
/// counts in the health row's stalled way back and is retired once its
/// hold is thirty days old.
#[tokio::test]
async fn a_source_rereading_cannot_republish_is_retired_after_its_deadline() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let no_exit = |queue: serde_json::Value| queue["no_exit"].as_i64().unwrap();
    let before = no_exit(
        crate::corporate_auto::health::reread_queue(&pool)
            .await
            .unwrap(),
    );
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(&pool, &closed_base, &open_base, true, 29, None).await;
    held_by_evidence(&pool, &w, 29).await;
    sqlx::query(
        "INSERT INTO corporate_evidence_targets (candidate_id, reextract_reason) VALUES ($1, $2)
         ON CONFLICT (candidate_id) DO UPDATE SET reextract_reason = EXCLUDED.reextract_reason",
    )
    .bind(w.closed_candidate)
    .bind(evidence::MULTI_OFFER_SOURCE)
    .execute(&pool)
    .await
    .unwrap();
    let queue = crate::corporate_auto::health::reread_queue(&pool)
        .await
        .unwrap();
    assert_eq!(no_exit(queue.clone()), before + 1);
    assert!(crate::corporate_auto::health::evaluate(
        &serde_json::json!({ "reread_queue": queue }),
        None,
        false
    )
    .reread_stalled
    .is_some());

    // Twenty-nine days: it waits.
    assert!(round(&pool, &w, Mode::Live).await.outcomes.is_empty());
    held_by_evidence(&pool, &w, 31).await;
    assert_eq!(
        round(&pool, &w, Mode::Shadow).await.outcomes,
        BTreeMap::from([("would_retire", 1)])
    );
    assert_eq!(
        round(&pool, &w, Mode::Live).await.outcomes,
        BTreeMap::from([("retired", 1)])
    );
    assert_eq!(state(&pool, &w).await.1.as_deref(), Some(RETIREMENT_REASON));
    let note = hold_note(&pool, &w).await;
    assert!(
        note.contains("rereading cannot republish (multi_offer_source)"),
        "{note}"
    );
    assert_eq!(
        no_exit(
            crate::corporate_auto::health::reread_queue(&pool)
                .await
                .unwrap()
        ),
        before
    );
    cleanup(&pool, &w).await;
}

/// Code review HIGH-4 and MEDIUM-3: a membership is moved only while
/// intake publishes; moved and never shown again in thirty days, with no
/// decision at all, it is retired with the reason, again only while
/// intake publishes and only if no read passed the page since.
#[tokio::test]
async fn a_moved_membership_never_shown_again_is_retired_only_while_intake_publishes() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let adopted_hidden = |block: serde_json::Value| block["adopted_hidden"].as_i64().unwrap();
    let before = adopted_hidden(health_block(&pool).await.unwrap());
    let (_closed, closed_base, open, open_base) = two_hosts(page("<p>준비 중입니다.</p>")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        false,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let brand: String = sqlx::query_scalar("SELECT name FROM brands WHERE id = $1")
        .bind(w.brand)
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE programs SET benefit_category = 'membership' WHERE id = $1")
        .bind(w.program)
        .execute(&pool)
        .await
        .unwrap();
    open.html(
        "/membership/student",
        page(&format!("<section><h2>멤버십 포인트 안내</h2><p>{brand} 매장에서 결제 금액의 0.5%가 포인트로 적립됩니다.</p></section>")),
    );
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '25 hours' WHERE program_id = $1 AND outcome = 'match'")
        .bind(w.program).execute(&pool).await.unwrap();
    // Intake in shadow would never read the new page into an offer.
    assert_eq!(
        only(&round_with(&pool, &w, Mode::Live, false).await),
        "would_switch"
    );
    assert_eq!(state(&pool, &w).await.3, vec!["access_revoked".to_string()]);
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "switched");
    assert_eq!(
        adopted_hidden(health_block(&pool).await.unwrap()),
        before + 1
    );
    let new_candidate: Uuid =
        sqlx::query_scalar("SELECT id FROM benefit_source_candidates WHERE url = $1")
            .bind(format!("{open_base}/membership/student"))
            .fetch_one(&pool)
            .await
            .unwrap();

    // Thirty-one days later, no decision at all.
    sqlx::query("UPDATE corporate_alternate_searches SET settled_at = now() - interval '31 days' WHERE program_id = $1")
        .bind(w.program).execute(&pool).await.unwrap();
    sqlx::query("UPDATE program_source_holds SET created_at = now() - interval '31 days' WHERE program_id = $1 AND resolved_at IS NULL")
        .bind(w.program).execute(&pool).await.unwrap();
    assert!(round_with(&pool, &w, Mode::Live, false)
        .await
        .outcomes
        .is_empty());
    // A shadow intake that would publish it: the page is fine.
    decide(
        &pool,
        new_candidate,
        "shadow",
        "publish",
        "would_publish",
        1.0,
    )
    .await;
    assert!(round(&pool, &w, Mode::Live).await.outcomes.is_empty());
    sqlx::query("UPDATE corporate_intake_decisions SET decided_at = now() - interval '40 days' WHERE candidate_id = $1")
        .bind(new_candidate).execute(&pool).await.unwrap();
    assert_eq!(
        round(&pool, &w, Mode::Live).await.outcomes,
        BTreeMap::from([("retired", 1)])
    );
    assert_eq!(state(&pool, &w).await.1.as_deref(), Some(RETIREMENT_REASON));
    let note = hold_note(&pool, &w).await;
    assert!(note.contains("not shown again since"), "{note}");
    assert_eq!(adopted_hidden(health_block(&pool).await.unwrap()), before);
    cleanup(&pool, &w).await;
}

const LIVE: Switches = Switches {
    mode: Mode::Live,
    intake_live: true,
};

fn blocked_row(w: &World, days: i64, rounds: i32) -> Blocked {
    Blocked {
        program_id: w.program,
        blocked_since: Utc::now() - Duration::days(days),
        sources_closed: true,
        evidence_owned: true,
        unread_membership: false,
        rounds,
        source_urls: vec![w.closed_url.clone()],
    }
}

/// Architecture review M2: a switch the page refuses (a person rejected it
/// between the read and the switch) is written down as a page that did not
/// match, and the round goes on to the exit left instead of ending as
/// "no alternate" for good.
#[tokio::test]
async fn a_refused_switch_is_written_down_and_the_round_goes_on_to_retirement() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        40,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let student = format!("{open_base}/membership/student");
    let read = PageRead {
        program_id: w.program,
        domain_id: w.open_domain,
        url: student.clone(),
        via: "link",
        outcome: "match",
        detail: String::new(),
        membership: false,
    };
    let programme = blocked_row(&w, 40, 3);
    assert_eq!(
        settle(&pool, LIVE, &programme, &[&read], false)
            .await
            .unwrap(),
        Outcome::Sighted
    );
    sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '25 hours' WHERE program_id = $1")
        .bind(w.program).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO benefit_source_candidates (domain_id, url, canonical_url, discovered_via, status, candidate_kind) VALUES ($1, $2, $2, 'manual', 'rejected', 'detail')")
        .bind(w.open_domain).bind(&student).execute(&pool).await.unwrap();
    assert_eq!(
        settle(&pool, LIVE, &programme, &[&read], false)
            .await
            .unwrap(),
        Outcome::Retired
    );
    let page_row: (String, Option<String>) = sqlx::query_as(
        "SELECT outcome, detail FROM corporate_alternate_pages WHERE program_id = $1",
    )
    .bind(w.program)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(page_row, ("no_match".into(), Some("page_rejected".into())));
    assert_eq!(state(&pool, &w).await.1.as_deref(), Some(RETIREMENT_REASON));
    assert!(hold_note(&pool, &w).await.contains("page_rejected"));
    cleanup(&pool, &w).await;
}

/// Architecture review M1: the round asks again under the programme's lock.
/// A hold another flow lifted meanwhile ends the round for that programme
/// with nothing written; the switch itself refuses the same way.
#[tokio::test]
async fn a_programme_that_changed_under_the_round_is_left_alone() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        40,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    // Selected as closed for 40 days and 3 rounds, then the hold is lifted.
    let programme = blocked_row(&w, 40, 3);
    sqlx::query("UPDATE program_source_holds SET resolved_at = now(), resolution = 'program_updated' WHERE program_id = $1")
        .bind(w.program).execute(&pool).await.unwrap();
    assert_eq!(
        settle(&pool, LIVE, &programme, &[], false).await.unwrap(),
        Outcome::Changed
    );
    let read = PageRead {
        program_id: w.program,
        domain_id: w.open_domain,
        url: format!("{open_base}/membership/student"),
        via: "link",
        outcome: "match",
        detail: String::new(),
        membership: false,
    };
    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        switch_source(&mut tx, w.program, &read).await.unwrap(),
        Err("programme_changed")
    );
    tx.commit().await.unwrap();
    let written: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM corporate_alternate_searches WHERE program_id = $1)
              + (SELECT count(*) FROM corporate_alternate_pages WHERE program_id = $1)",
    )
    .bind(w.program)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(written, 0);
    let (_, reason, monitors, _) = state(&pool, &w).await;
    assert_eq!(reason, None);
    assert_eq!(monitors, vec![(w.closed_candidate, "evidence_auto".into())]);
    cleanup(&pool, &w).await;
}

/// Code review MEDIUM-2: a membership is read from a domain that belongs
/// to one of the programme's brands. Its source's own host, when another
/// brand's (a group newsroom), is not searched for it, and a page marked
/// for the membership reader there gets no scope.
#[tokio::test]
async fn a_membership_is_read_only_on_its_brands_own_domain() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (closed, closed_base, _open, open_base) = two_hosts(page("<p>준비 중입니다.</p>")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        false,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let brand: String = sqlx::query_scalar("SELECT name FROM brands WHERE id = $1")
        .bind(w.brand)
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE programs SET benefit_category = 'membership' WHERE id = $1")
        .bind(w.program)
        .execute(&pool)
        .await
        .unwrap();
    // The source's host states the membership on a page our reader may read.
    closed.robots("User-agent: *\nDisallow: /benefit\n");
    closed.html("/", page("<a href=\"/membership/info\">멤버십</a>"));
    closed.html(
        "/membership/info",
        page(&format!("<section><h2>멤버십 포인트 안내</h2><p>{brand} 매장에서 결제 금액의 0.5%가 포인트로 적립됩니다.</p></section>")),
    );
    // Both hosts belong to another brand.
    let other = Uuid::new_v4();
    sqlx::query("INSERT INTO brands (id, name, normalized_name, source_type, source_id) VALUES ($1, $2, $2, 'fixture', $2)")
        .bind(other).bind(format!("alt{}", other.simple())).execute(&pool).await.unwrap();
    sqlx::query("UPDATE benefit_source_domains SET brand_id = $2 WHERE id = ANY($1)")
        .bind(vec![w.closed_domain, w.open_domain])
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    let summary = round(&pool, &w, Mode::Live).await;
    assert_eq!((only(&summary), summary.requests), ("no_alternate", 0));
    assert_eq!(closed.hits_of("/membership/info"), 0);
    sqlx::query("UPDATE benefit_source_candidates SET read_scope = 'membership' WHERE id = $1")
        .bind(w.closed_candidate)
        .execute(&pool)
        .await
        .unwrap();
    let scopes = |pool: PgPool| async move {
        crate::corporate_auto::doors::job::scopes_for(&pool, &[w.closed_candidate])
            .await
            .unwrap()
            .len()
    };
    assert_eq!(scopes(pool.clone()).await, 0);

    // Its own brand's host: read, and scoped.
    sqlx::query("UPDATE benefit_source_domains SET brand_id = $2 WHERE id = $1")
        .bind(w.closed_domain)
        .bind(w.brand)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(scopes(pool.clone()).await, 1);
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    cleanup(&pool, &w).await;
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
}

/// Code review LOW-2: the two matching reads belong together. A sighting
/// last seen more than two rounds ago starts over instead of counting as
/// the first of the pair.
#[tokio::test]
async fn a_sighting_older_than_two_rounds_starts_over() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '15 days', last_seen_at = now() - interval '15 days' WHERE program_id = $1 AND outcome = 'match'")
        .bind(w.program).execute(&pool).await.unwrap();
    assert_eq!(
        only(&round(&pool, &w, Mode::Live).await),
        "alternate_sighted"
    );
    sqlx::query("UPDATE corporate_alternate_pages SET matched_since = now() - interval '25 hours' WHERE program_id = $1 AND outcome = 'match'")
        .bind(w.program).execute(&pool).await.unwrap();
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "switched");
    cleanup(&pool, &w).await;
}

/// Architecture review H3: the job's own numbers say when it is stalled.
#[test]
fn the_health_row_says_when_the_job_is_stalled() {
    let block = |patch: serde_json::Value| {
        let mut block = serde_json::json!({
            "configured_mode": "live", "effective_mode": "live", "intake_live": true,
            "states": {}, "outcomes_7d": {}, "blocked": 2, "oldest_blocked_days": 20.0,
            "max_round_lag_hours": 1.0, "not_proven_closed_overdue": 0,
            "adopted_hidden": 0, "adopted_overdue": 0,
        });
        for (key, value) in patch.as_object().unwrap() {
            block[key] = value.clone();
        }
        block
    };
    use serde_json::json;
    assert_eq!(stalled(&block(json!({}))), None);
    // Closed for longer than the exit allows.
    assert_eq!(
        stalled(&block(json!({"oldest_blocked_days": 44.5}))),
        Some(1)
    );
    assert_eq!(stalled(&block(json!({"oldest_blocked_days": 43.0}))), None);
    // Live lowered to shadow while searches would act.
    let lowered = json!({"effective_mode": "shadow", "outcomes_7d": {"would_retire": 2, "would_switch": 1, "no_alternate": 5}});
    assert_eq!(stalled(&block(lowered)), Some(3));
    assert_eq!(stalled(&block(json!({"effective_mode": "shadow"}))), None);
    // A configured shadow run that would act is doing what it was set to.
    assert_eq!(
        stalled(&block(
            json!({"configured_mode": "shadow", "effective_mode": "shadow", "outcomes_7d": {"would_retire": 2}})
        )),
        None
    );
    // A round nobody ran, programmes never proven closed, a move never shown.
    assert_eq!(
        stalled(&block(json!({"max_round_lag_hours": 73.0}))),
        Some(1)
    );
    assert_eq!(
        stalled(&block(json!({"not_proven_closed_overdue": 4}))),
        Some(4)
    );
    // No census: no source is ever proven closed, searched or named closed.
    assert_eq!(stalled(&block(json!({"census_enabled": false}))), Some(1));
    assert_eq!(stalled(&block(json!({"census_enabled": true}))), None);
    assert_eq!(stalled(&block(json!({"adopted_overdue": 1}))), Some(1));
    // Off: recorded, never an alert.
    assert_eq!(
        stalled(&block(
            json!({"configured_mode": "off", "oldest_blocked_days": 90.0, "not_proven_closed_overdue": 9})
        )),
        None
    );
    // A held source rereading cannot republish counts as a stalled way back.
    let queue = |n: i64| json!({"reread_queue": {"no_exit": n}});
    assert_eq!(
        crate::corporate_auto::health::evaluate(&queue(2), None, false).reread_stalled,
        Some(2)
    );
    assert_eq!(
        crate::corporate_auto::health::evaluate(&queue(0), None, false).reread_stalled,
        None
    );
    // The daily evaluation carries it.
    let today = json!({"alt_sources": block(json!({"adopted_overdue": 1}))});
    assert_eq!(
        crate::corporate_auto::health::evaluate(&today, None, false).alt_sources_stalled,
        Some(1)
    );
    assert_eq!(
        crate::corporate_auto::health::evaluate(&json!({}), None, false).alt_sources_stalled,
        None
    );
}

/// Re-review HIGH-A: a curated row waits for a person's approval. Whatever
/// its decisions say, the exit rule leaves it alone.
#[tokio::test]
async fn a_curated_programme_waiting_for_a_person_is_never_retired() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(&pool, &closed_base, &open_base, true, 20, None).await;
    held_by_evidence(&pool, &w, 20).await;
    sqlx::query("UPDATE programs SET normalized_payload = COALESCE(normalized_payload, '{}'::jsonb) || jsonb_build_object('display', 'curated') WHERE id = $1")
        .bind(w.program).execute(&pool).await.unwrap();
    // What the old publish step recorded for a curated row, on three days.
    for days in [15.0, 7.0, 0.5] {
        decide(
            &pool,
            w.closed_candidate,
            "live",
            "publish",
            "publish_refused",
            days,
        )
        .await;
    }
    assert!(round(&pool, &w, Mode::Live).await.outcomes.is_empty());
    assert_eq!(state(&pool, &w).await.1, None);
    // The same decisions on a row our own template wrote do retire it.
    sqlx::query(
        "UPDATE programs SET normalized_payload = normalized_payload - 'display' WHERE id = $1",
    )
    .bind(w.program)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        round(&pool, &w, Mode::Live).await.outcomes,
        BTreeMap::from([("retired", 1)])
    );
    cleanup(&pool, &w).await;
}

/// Re-review LOW-B: a programme with one closed source and one source
/// under another hold is judged by the source that is not closed.
#[tokio::test]
async fn a_closed_source_beside_a_refused_one_does_not_block_the_exit() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(&pool, &closed_base, &open_base, true, 20, None).await;
    // A second source on the open host, held by the evidence job.
    let second = Uuid::new_v4();
    sqlx::query("INSERT INTO benefit_source_candidates (id, domain_id, url, canonical_url, discovered_via, status, candidate_kind) VALUES ($1, $2, $3, $3, 'manual', 'approved', 'detail')")
        .bind(second).bind(w.open_domain).bind(format!("{open_base}/second")).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO program_source_monitors (program_id, candidate_id, verification_state, verified_at, review_due_at, verification_mode) VALUES ($1, $2, 'review_due', now(), now(), 'evidence_auto')")
        .bind(w.program).bind(second).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO program_source_holds (program_id, candidate_id, hold_reason, previous_is_active, previous_program_status, created_at) VALUES ($1, $2, 'evidence_failed', false, 'review_required', now() - interval '20 days')")
        .bind(w.program).bind(second).execute(&pool).await.unwrap();
    for days in [15.0, 7.0, 0.5] {
        decide(&pool, second, "live", "reader_a", "offer_ended", days).await;
    }
    assert_eq!(
        round(&pool, &w, Mode::Live).await.outcomes,
        BTreeMap::from([("retired", 1)])
    );
    let note = hold_note(&pool, &w).await;
    assert!(note.contains("/second on 3 days"), "{note}");
    cleanup(&pool, &w).await;
}

/// Re-review LOW-C: a rejected candidate stored under another spelling of
/// the page's URL (a trailing slash) is the page's candidate too.
#[tokio::test]
async fn a_rejected_candidate_is_found_by_its_url_key() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        5,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    let student = format!("{open_base}/membership/student");
    sqlx::query("INSERT INTO benefit_source_candidates (domain_id, url, canonical_url, discovered_via, status, candidate_kind) VALUES ($1, $2, $2, 'manual', 'rejected', 'detail')")
        .bind(w.open_domain).bind(format!("{student}/")).execute(&pool).await.unwrap();
    let read = PageRead {
        program_id: w.program,
        domain_id: w.open_domain,
        url: student,
        via: "link",
        outcome: "match",
        detail: String::new(),
        membership: false,
    };
    let mut tx = pool.begin().await.unwrap();
    assert_eq!(
        switch_source(&mut tx, w.program, &read).await.unwrap(),
        Err("page_rejected")
    );
    tx.commit().await.unwrap();
    assert_eq!(
        state(&pool, &w).await.2,
        vec![(w.closed_candidate, "evidence_auto".into())]
    );
    cleanup(&pool, &w).await;
}

/// Follow-up MEDIUM: a source held for what its page once failed
/// (`evidence_failed`) that no reader may read any more (robots) is neither
/// refused for its content nor named closed, so it had no exit. The
/// evidence job names its hold `access_revoked` when it finds the source
/// blocked; the search for another official source then takes over.
#[tokio::test]
async fn a_held_source_that_became_unreadable_is_named_closed_and_searched() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        20,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    held_by_evidence(&pool, &w, 20).await;
    for days in [15.0, 7.0, 0.5] {
        decide(
            &pool,
            w.closed_candidate,
            "live",
            "policy",
            "robots_disallow",
            days,
        )
        .await;
    }
    // Not refused for its content, not yet named closed: left alone.
    assert!(round(&pool, &w, Mode::Live).await.outcomes.is_empty());
    assert_eq!(state(&pool, &w).await.1, None);
    let http = LoopbackHttp::new(UA);
    evidence::run_with(
        &pool,
        VerifyMode::Live,
        &http,
        Some(vec![w.closed_candidate]),
        Some(SPACING),
    )
    .await
    .unwrap();
    assert_eq!(state(&pool, &w).await.3, vec!["access_revoked".to_string()]);
    let outcomes = round(&pool, &w, Mode::Live).await.outcomes;
    assert!(
        !outcomes.is_empty() && !outcomes.contains_key("retired"),
        "{outcomes:?}"
    );
    assert_eq!(state(&pool, &w).await.1, None);
    // A hold only its own flow lifts keeps its name.
    sqlx::query("UPDATE program_source_holds SET hold_reason = 'curated_review' WHERE program_id = $1 AND resolved_at IS NULL")
        .bind(w.program).execute(&pool).await.unwrap();
    sqlx::query(
        "UPDATE corporate_evidence_targets SET next_check_at = now() WHERE candidate_id = $1",
    )
    .bind(w.closed_candidate)
    .execute(&pool)
    .await
    .unwrap();
    evidence::run_with(
        &pool,
        VerifyMode::Live,
        &http,
        Some(vec![w.closed_candidate]),
        Some(SPACING),
    )
    .await
    .unwrap();
    assert_eq!(state(&pool, &w).await.3, vec!["curated_review".to_string()]);
    cleanup(&pool, &w).await;
}

/// A source only a person's review kept shown, held because its page was
/// found gone (`not_found`), had no exit: the hold names no closed source,
/// and a page that cannot be read is never refused for its content. The
/// monitoring job names the hold `access_revoked` once the census rates the
/// source unreadable, as it does for an overdue hold; from there the
/// programme is searched and, with no other official page, retired with
/// the reason. Never stuck.
#[tokio::test]
async fn a_human_source_found_gone_is_named_closed_then_searched_and_retired() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    // A person's review was all it rested on (a `human` monitor).
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        false,
        31,
        Some(("snippet", "robots_disallow")),
    )
    .await;
    sqlx::query("UPDATE program_source_holds SET hold_reason = 'not_found' WHERE program_id = $1 AND resolved_at IS NULL")
        .bind(w.program).execute(&pool).await.unwrap();
    // As it was: neither searched nor retired, on any day.
    assert!(round(&pool, &w, Mode::Live).await.outcomes.is_empty());
    // A hold only its own flow lifts keeps its name.
    let rename = |to: &'static str| {
        sqlx::query("UPDATE program_source_holds SET hold_reason = $2 WHERE program_id = $1 AND resolved_at IS NULL")
            .bind(w.program)
            .bind(to)
            .execute(&pool)
    };
    rename("publisher_optout").await.unwrap();
    crate::source_monitoring::relabel_unreadable_manual_holds(&pool)
        .await
        .unwrap();
    assert_eq!(
        state(&pool, &w).await.3,
        vec!["publisher_optout".to_string()]
    );
    rename("not_found").await.unwrap();
    assert!(
        crate::source_monitoring::relabel_unreadable_manual_holds(&pool)
            .await
            .unwrap()
            >= 1
    );
    assert_eq!(
        state(&pool, &w).await,
        (
            false,
            None,
            vec![(w.closed_candidate, "human".into())],
            vec!["access_revoked".into()]
        )
    );
    // Closed from the day it was named closed, not from the older hold:
    // three searches alone retire nothing.
    for _ in 0..MIN_ROUNDS + 1 {
        assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    }
    sqlx::query("UPDATE program_source_holds SET blocked_at = now() - interval '31 days' WHERE program_id = $1 AND resolved_at IS NULL")
        .bind(w.program).execute(&pool).await.unwrap();
    for expected in ["no_alternate", "no_alternate", "retired"] {
        assert_eq!(only(&round(&pool, &w, Mode::Live).await), expected);
    }
    assert_eq!(state(&pool, &w).await.1, Some(RETIREMENT_REASON.into()));
    let note = hold_note(&pool, &w).await;
    let since = (Utc::now() - Duration::days(31))
        .format("%Y-%m-%d")
        .to_string();
    assert!(note.contains(&since), "{note}");
    cleanup(&pool, &w).await;
}

/// Review of the relabel (MEDIUM): one refused request (a 403 or a
/// challenge) proves nothing about the source. An `evidence_failed` hold
/// keeps its name, and with it its own exit, until the closure is proven:
/// here a wall that stood for [`reverify::WALL_PROVEN_AFTER`] checks in a
/// row. The hold then says since when (`blocked_at`).
#[tokio::test]
async fn one_wall_reply_does_not_name_a_held_source_closed() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let closed = Site::default();
    closed.robots("User-agent: *\nAllow: /\n");
    closed.routes.lock().unwrap().insert(
        "/benefit/student".into(),
        (403, "text/html; charset=utf-8", "Forbidden".into()),
    );
    let closed_base = closed.serve().await;
    let (_unused, _unused_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    // The census still rates the page direct HTML.
    let w = world(
        &pool,
        &closed_base,
        &open_base,
        true,
        20,
        Some(("direct", "direct_html")),
    )
    .await;
    held_by_evidence(&pool, &w, 20).await;
    let http = LoopbackHttp::new(UA);
    let check = || async {
        sqlx::query(
            "UPDATE corporate_evidence_targets SET next_check_at = now() WHERE candidate_id = $1",
        )
        .bind(w.closed_candidate)
        .execute(&pool)
        .await
        .unwrap();
        evidence::run_with(
            &pool,
            VerifyMode::Live,
            &http,
            Some(vec![w.closed_candidate]),
            Some(SPACING),
        )
        .await
        .unwrap();
        sqlx::query_as::<_, (String, Option<DateTime<Utc>>, String, i32)>(
            "SELECT h.hold_reason, h.blocked_at, t.last_outcome, t.consecutive_failures
             FROM program_source_holds h JOIN corporate_evidence_targets t ON t.candidate_id = h.candidate_id
             WHERE h.program_id = $1 AND h.resolved_at IS NULL",
        )
        .bind(w.program)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    // Timeouts first: they are no wall, however many came before one.
    let answer = |status: u16| {
        closed.routes.lock().unwrap().insert(
            "/benefit/student".into(),
            (status, "text/html; charset=utf-8", "no".into()),
        );
    };
    answer(503);
    for _ in 0..reverify::WALL_PROVEN_AFTER {
        let (reason, blocked_at, outcome, _) = check().await;
        assert_eq!(
            (reason.as_str(), blocked_at, outcome.as_str()),
            ("evidence_failed", None, "fetch_failed")
        );
    }
    answer(403);
    for _ in 1..reverify::WALL_PROVEN_AFTER {
        let (reason, blocked_at, outcome, failures) = check().await;
        assert_eq!(
            (reason.as_str(), blocked_at, outcome.as_str()),
            ("evidence_failed", None, "blocked")
        );
        assert!(i64::from(failures) > reverify::WALL_PROVEN_AFTER);
    }
    let (reason, blocked_at, outcome, _) = check().await;
    assert_eq!(
        (reason.as_str(), outcome.as_str()),
        ("access_revoked", "blocked")
    );
    assert!(blocked_at.is_some_and(|at| Utc::now() - at < Duration::minutes(5)));
    cleanup(&pool, &w).await;
}

/// One closure rule everywhere: a person-reviewed source the census looked
/// at all window long without ever reaching a verdict (robots unreachable
/// every time) is closed, as the search already held; one the census has
/// not looked at is not, since no one has said so.
#[tokio::test]
async fn a_source_the_census_never_reached_a_verdict_on_is_named_closed() {
    let Some(pool) = db().await else {
        eprintln!("TEST_DATABASE_URL unset; skipping");
        return;
    };
    let _guard = DB_LOCK.lock().await;
    let (_closed, closed_base, _open, open_base) = two_hosts(offer("10", "12")).await;
    let relabel = || crate::source_monitoring::relabel_unreadable_manual_holds(&pool);
    // Never looked at: the overdue hold keeps its name.
    let w = world(&pool, &closed_base, &open_base, false, 31, None).await;
    sqlx::query("UPDATE program_source_holds SET hold_reason = 'verification_overdue' WHERE program_id = $1 AND resolved_at IS NULL")
        .bind(w.program).execute(&pool).await.unwrap();
    relabel().await.unwrap();
    assert_eq!(
        state(&pool, &w).await.3,
        vec!["verification_overdue".to_string()]
    );
    cleanup(&pool, &w).await;
    // One run without a verdict says nothing (a timeout, our own pause).
    let overdue = |program: Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query("UPDATE program_source_holds SET hold_reason = 'verification_overdue' WHERE program_id = $1 AND resolved_at IS NULL")
                .bind(program).execute(&pool).await.unwrap();
        }
    };
    let w = world(&pool, &closed_base, &open_base, false, 31, None).await;
    overdue(w.program).await;
    census(&pool, &w, "impossible", "robots_unavailable", 0).await;
    relabel().await.unwrap();
    assert_eq!(
        state(&pool, &w).await.3,
        vec!["verification_overdue".to_string()]
    );
    // Nor do two runs days apart, nor a run that never probed the page.
    census(&pool, &w, "impossible", "page_unreachable", 5).await;
    census(&pool, &w, "direct", "robots_allowed_unprobed", 20).await;
    relabel().await.unwrap();
    assert_eq!(
        state(&pool, &w).await.3,
        vec!["verification_overdue".to_string()]
    );
    // Unanswered across the span: closed, and the reason says which rule.
    census(&pool, &w, "impossible", "robots_unavailable", 20).await;
    assert!(relabel().await.unwrap() >= 1);
    assert_eq!(state(&pool, &w).await.3, vec!["access_revoked".to_string()]);
    let why = |candidate: Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, String>(
                "SELECT last_error FROM benefit_source_candidates WHERE id = $1",
            )
            .bind(candidate)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let said = why(w.closed_candidate).await;
    assert!(said.starts_with("no census"), "{said}");
    assert_eq!(only(&round(&pool, &w, Mode::Live).await), "no_alternate");
    cleanup(&pool, &w).await;
    // One old run alone is one run.
    let w = world(&pool, &closed_base, &open_base, false, 31, None).await;
    overdue(w.program).await;
    census(&pool, &w, "impossible", "robots_unavailable", 20).await;
    relabel().await.unwrap();
    assert_eq!(
        state(&pool, &w).await.3,
        vec!["verification_overdue".to_string()]
    );
    cleanup(&pool, &w).await;
    // A domain our own policy withdrew says that, not "no census".
    let w = world(&pool, &closed_base, &open_base, false, 31, None).await;
    overdue(w.program).await;
    sqlx::query("UPDATE benefit_source_domains SET collection_mode = 'blocked' WHERE id = $1")
        .bind(w.closed_domain)
        .execute(&pool)
        .await
        .unwrap();
    assert!(relabel().await.unwrap() >= 1);
    assert_eq!(state(&pool, &w).await.3, vec!["access_revoked".to_string()]);
    assert_eq!(
        why(w.closed_candidate).await,
        "our own policy withdrew this source's domain"
    );
    cleanup(&pool, &w).await;
}
