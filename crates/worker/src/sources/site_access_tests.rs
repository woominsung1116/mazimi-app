//! Every fetcher against a site on this machine: what is asked, and what a
//! refusal, a pause or a stored review stops. (`TEST_DATABASE_URL`)
use super::benefit_pages::{self, local, BenefitPageFetcher, RobotsSlot};
use super::site_pause;
use super::source_access::{self, tests::approved_domain, Access};
use crate::application_resources::{
    apply_entry::fetch::{Fetched, Session as ApplySession},
    fetch::{get as get_form, FetchError, Session as FormSession},
};
use crate::corporate_auto::{
    http,
    policy::{self, DomainSession},
};
use crate::link_resolver::{
    check::{check, Pacer},
    classify::Observation,
};
use mazimi_core::source_policy::RobotsPolicy;
use reqwest::Url;
use sqlx::PgPool;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use uuid::Uuid;

/// What the refusing site of 2026-12-24 gave our visitor for every address.
const WALL: &str = "<html><body><h1>서비스 접속이 차단되었습니다.</h1>
    <p>현재 접속하신 단말에서는 접속이 불가능합니다.</p></body></html>";

/// What a site shows for every removed notice.
const GONE: &str =
    "<html><body>삭제되었거나 존재하지 않는 게시물입니다. 목록으로 돌아가 주세요.</body></html>";
/// A page its scripts draw, as a visitor without them sees it.
const LOADING: &str =
    "<html><body><div id=\"wrap\">Loading...</div><script src=/main.js></script></body></html>";

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
        eprintln!("TEST_DATABASE_URL unset; skipping database-backed fetcher test");
        return None;
    };
    Some(PgPool::connect(&url).await.unwrap())
}

/// A host answered by this machine. Its interval is tested elsewhere: here
/// the next slot is always free.
pub(crate) struct Site {
    pool: PgPool,
    host: String,
    asked: Arc<Mutex<Vec<String>>>,
    free: tokio::task::JoinHandle<()>,
}

impl Site {
    async fn new(pool: &PgPool) -> Self {
        Self::at(pool, format!("{}.example.org", Uuid::new_v4().simple())).await
    }

    /// A site that sends every address starting with `from` to `to`, where
    /// `body` stands.
    pub(crate) async fn moved(pool: &PgPool, from: &str, to: &str, body: &str) -> Self {
        let host = format!("{}.example.org", Uuid::new_v4().simple());
        Self::answering(pool, host, Some([from, to, body].map(str::to_owned))).await
    }

    async fn at(pool: &PgPool, host: String) -> Self {
        Self::answering(pool, host, None).await
    }

    async fn answering(pool: &PgPool, host: String, moved: Option<[String; 3]>) -> Self {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            use axum::http::StatusCode;
            use axum::response::{Html, IntoResponse, Redirect};
            let path = uri.path().to_owned();
            log.lock().unwrap().push(path.clone());
            let moved = moved.clone();
            async move {
                if let Some([from, to, body]) = moved {
                    if path == to {
                        return Html(body).into_response();
                    }
                    if path.starts_with(&from) {
                        return Redirect::permanent(&to).into_response();
                    }
                }
                let last = path.rsplit('/').next().unwrap_or_default().to_owned();
                match last.as_str() {
                    "robots.txt" => "User-agent: *\nDisallow: /admin\n".into_response(),
                    "forbidden" => StatusCode::FORBIDDEN.into_response(),
                    "main" => Html(format!("<main>{}</main>", "주거 지원 안내 ".repeat(300)))
                        .into_response(),
                    l if l.starts_with("moved") => {
                        Redirect::permanent("/benefit/main").into_response()
                    }
                    l if l.starts_with("wall") => Html(WALL).into_response(),
                    l if l.starts_with("gone") => Html(GONE).into_response(),
                    l if l.starts_with("loading") => Html(LOADING).into_response(),
                    l => Html(format!(
                        "<main>청년 월세 지원 공고 {l} 신청 방법과 대상 안내</main>"
                    ))
                    .into_response(),
                }
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        local::serve(&host, listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let free = {
            let (pool, host) = (pool.clone(), host.clone());
            tokio::spawn(async move {
                loop {
                    for sql in [
                        "UPDATE benefit_source_domains SET next_request_at=NULL WHERE domain=$1 AND next_request_at<now()+interval '1 hour'",
                        "UPDATE link_check_hosts SET next_request_at=NULL WHERE origin='https://'||$1",
                    ] {
                        let _ = sqlx::query(sql).bind(&host).execute(&pool).await;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
        };
        Self {
            pool: pool.clone(),
            host,
            asked,
            free,
        }
    }

    /// The address of a page: a whole path, or a name below `/benefit`.
    pub(crate) fn url(&self, name: &str) -> String {
        if name.starts_with('/') {
            return format!("https://{}{name}", self.host);
        }
        format!("https://{}/benefit/{name}", self.host)
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap())
    }

    pub(crate) async fn paused(&self) -> bool {
        let url = Url::parse(&self.url("x")).unwrap();
        site_pause::paused(&self.pool, &url).await.is_some()
    }

    async fn pause(&self) {
        let url = Url::parse(&self.url("x")).unwrap();
        site_pause::pause(&self.pool, &url, "http_403", None).await;
    }

    async fn link(&self, name: &str) -> Observation {
        check(&self.pool, &self.url(name), "test", &Pacer::default()).await
    }

    async fn apply_link(&self, name: &str) -> Fetched {
        ApplySession::new(self.pool.clone(), "test".into())
            .get(&self.url(name))
            .await
    }

    async fn form(&self, name: &str) -> Result<(), FetchError> {
        let mut session = FormSession::new(Duration::from_secs(60));
        get_form(&self.pool, &mut session, &self.url(name), 100_000)
            .await
            .map(|_| ())
    }

    /// Reads the page as a candidate of `domain`: its state and note after.
    async fn benefit_page(&self, domain: Uuid, name: &str) -> (String, Option<String>) {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO benefit_source_candidates(id,domain_id,url,canonical_url,discovered_via,status) VALUES($1,$2,$3,$3,'manual','queued')")
            .bind(id).bind(domain).bind(self.url(name)).execute(&self.pool).await.unwrap();
        let _ = BenefitPageFetcher::for_tests()
            .fetch_for_tests(&self.pool, id)
            .await;
        sqlx::query_as("SELECT status,last_error FROM benefit_source_candidates WHERE id=$1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn sent_today(&self) -> i32 {
        sqlx::query_scalar(
            "SELECT COALESCE((SELECT requests_count FROM benefit_source_domains WHERE domain=$1),
                             (SELECT requests_count FROM link_check_hosts WHERE origin='https://'||$1), 0)",
        )
        .bind(&self.host)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    pub(crate) async fn remove(self) {
        self.free.abort();
        for sql in [
            "DELETE FROM benefit_source_candidates WHERE domain_id IN (SELECT id FROM benefit_source_domains WHERE domain=$1)",
            "DELETE FROM benefit_source_domains WHERE domain=$1",
            "DELETE FROM link_check_hosts WHERE origin='https://'||$1",
        ] {
            sqlx::query(sql).bind(&self.host).execute(&self.pool).await.unwrap();
        }
    }
}

fn error(code: &str) -> Observation {
    Observation::Error { code: code.into() }
}

fn unread(code: &str) -> Fetched {
    Fetched::Error { code: code.into() }
}

/// A 403 to any reader stops the next request of each of them.
#[tokio::test]
async fn a_403_pauses_the_site_for_every_reader() {
    let Some(pool) = pool().await else { return };
    let robots_and = |name: &str| ["/robots.txt".to_string(), format!("/benefit/{name}")];

    let site = Site::new(&pool).await;
    assert!(matches!(
        site.link("forbidden").await,
        Observation::Fetched { status: 403, .. }
    ));
    assert_eq!(site.asked(), robots_and("forbidden"));
    assert!(site.paused().await);
    assert_eq!(site.link("1").await, error("site_paused"));
    assert_eq!(site.apply_link("1").await, unread("site_paused"));
    assert_eq!(site.asked(), [""; 0]);
    site.remove().await;

    let site = Site::new(&pool).await;
    assert!(matches!(
        site.apply_link("forbidden").await,
        Fetched::Page { status: 403, .. }
    ));
    assert_eq!(site.asked(), robots_and("forbidden"));
    assert!(site.paused().await);
    site.remove().await;

    let site = Site::new(&pool).await;
    approved_domain(&pool, &site.host, "/benefit").await;
    assert!(matches!(
        site.form("forbidden").await,
        Err(FetchError::Http(403))
    ));
    assert_eq!(site.asked(), robots_and("forbidden"));
    assert!(site.paused().await);
    site.remove().await;

    let site = Site::new(&pool).await;
    let id = approved_domain(&pool, &site.host, "/benefit").await;
    site.benefit_page(id, "forbidden").await;
    assert_eq!(site.asked(), robots_and("forbidden"));
    assert!(site.paused().await);
    site.remove().await;
}

/// The pause alone holds the collectors back: the domain row still approves.
#[tokio::test]
async fn a_pause_stops_the_collectors_of_an_approved_domain() {
    let Some(pool) = pool().await else { return };
    let site = Site::new(&pool).await;
    let id = approved_domain(&pool, &site.host, "/benefit").await;
    site.form("1").await.unwrap();
    assert_eq!(site.benefit_page(id, "2").await.0, "review");
    assert_eq!(site.asked().len(), 4, "robots.txt and the page, twice");
    site.pause().await;
    assert!(matches!(site.form("3").await, Err(FetchError::Cooldown(_))));
    assert_eq!(site.asked(), [""; 0]);
    let (status, note) = site.benefit_page(id, "4").await;
    assert_eq!(status, "error");
    assert!(note.unwrap().contains("refuses our visitor"));
    assert_eq!(site.asked(), [""; 0]);
    site.remove().await;
}

/// A page that states a refusal is no page for any reader, and pauses the site
/// at once.
#[tokio::test]
async fn a_refusal_page_is_nobodys_page() {
    let Some(pool) = pool().await else { return };
    let site = Site::new(&pool).await;
    assert_eq!(site.link("wall1").await, error("refused_page"));
    assert!(site.paused().await);
    site.remove().await;

    let site = Site::new(&pool).await;
    assert_eq!(site.apply_link("wall1").await, unread("refused_page"));
    assert!(site.paused().await);
    site.remove().await;

    let site = Site::new(&pool).await;
    approved_domain(&pool, &site.host, "/benefit").await;
    assert!(matches!(
        site.form("wall1").await,
        Err(FetchError::Cooldown(_))
    ));
    assert!(site.paused().await);
    site.remove().await;

    let site = Site::new(&pool).await;
    let id = approved_domain(&pool, &site.host, "/benefit").await;
    let (_, note) = site.benefit_page(id, "wall1").await;
    assert!(note.unwrap().contains("access is refused"));
    assert!(site.paused().await);
    site.remove().await;
}

/// Removed notices that all show one text: the first is read, the others are
/// put off, and no reader pauses the site.
#[tokio::test]
async fn removed_notices_with_one_text_do_not_pause_a_site() {
    let Some(pool) = pool().await else { return };
    let site = Site::new(&pool).await;
    let page = |seen: Observation| matches!(seen, Observation::Fetched { status: 200, .. });
    assert!(page(site.link("gone1").await));
    for name in ["gone2", "gone3", "gone4"] {
        assert_eq!(site.link(name).await, error("repeated_page"));
        assert_eq!(site.apply_link(name).await, unread("repeated_page"));
    }
    assert!(page(site.link("gone1").await));
    assert!(!site.paused().await);
    let id = approved_domain(&pool, &site.host, "/benefit").await;
    for name in ["gone2", "gone3", "gone4"] {
        assert!(matches!(
            site.form(name).await,
            Err(FetchError::Cooldown(_))
        ));
    }
    let (status, note) = site.benefit_page(id, "gone5").await;
    assert_eq!(status, "error");
    assert!(note.unwrap().contains("read again later"));
    assert!(!site.paused().await);
    site.remove().await;
}

/// The waiting text of pages drawn by scripts is not even a doubt.
#[tokio::test]
async fn pages_that_still_load_do_not_pause_a_site() {
    let Some(pool) = pool().await else { return };
    let site = Site::new(&pool).await;
    approved_domain(&pool, &site.host, "/benefit").await;
    for name in ["loading1", "loading2", "loading3", "loading4"] {
        let seen = site.link(name).await;
        assert!(matches!(seen, Observation::Fetched { status: 200, .. }));
        assert!(matches!(site.apply_link(name).await, Fetched::Page { .. }));
        site.form(name).await.unwrap();
    }
    assert!(!site.paused().await);
    site.remove().await;
}

/// Several addresses that end at one ordinary page: a site that merged its
/// pages, not a refusal.
#[tokio::test]
async fn addresses_that_end_at_one_page_do_not_pause_a_site() {
    let Some(pool) = pool().await else { return };
    let site = Site::new(&pool).await;
    for name in ["moved1", "moved1/", "moved2", "moved3", "moved4"] {
        let name = name.trim_end_matches('/');
        let Observation::Fetched {
            status: 200,
            final_url,
            ..
        } = site.link(name).await
        else {
            panic!("{name}");
        };
        assert_eq!(final_url, site.url("main"));
    }
    assert!(!site.paused().await);
    site.remove().await;
}

/// A sub-domain an operator switched off below an approved parent: the most
/// specific review decides for the collectors and the assistant too.
#[tokio::test]
async fn a_switched_off_subdomain_never_falls_back_to_its_parent() {
    let Some(pool) = pool().await else { return };
    let parent = Site::new(&pool).await;
    let id = approved_domain(&pool, &parent.host, "/benefit").await;
    sqlx::query("UPDATE benefit_source_domains SET allow_subdomains=true WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    let child = Site::at(&pool, format!("www.{}", parent.host)).await;
    let page = child.url("1");
    let url = Url::parse(&page).unwrap();
    let targets = |page: &str| {
        let (pool, pages) = (pool.clone(), [page.to_string()]);
        async move {
            super::live_page::approved_targets(&pool, &pages)
                .await
                .unwrap()
        }
    };
    // Without a review of its own the parent's covers it.
    assert!(matches!(
        source_access::access(&pool, &url).await.unwrap(),
        Access::Approved { id: of, .. } if of == id
    ));
    assert_eq!(targets(&page).await.len(), 1);

    let own = approved_domain(&pool, &child.host, "/benefit").await;
    for off in [
        "is_active=false",
        "is_active=true,crawl_allowed=false",
        "crawl_allowed=false,compliance_status='rejected'",
    ] {
        sqlx::query(&format!(
            "UPDATE benefit_source_domains SET {off} WHERE id=$1"
        ))
        .bind(own)
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(
            source_access::access(&pool, &url).await.unwrap(),
            Access::Refused,
            "{off}"
        );
        assert!(targets(&page).await.is_empty(), "{off}");
        assert!(matches!(child.form("1").await, Err(FetchError::Approval)));
    }
    let (status, note) = child.benefit_page(id, "2").await;
    assert_eq!(status, "error");
    assert!(note.unwrap().contains("allows no request"));
    assert_eq!(child.asked(), [""; 0]);
    // The parent itself is read as before.
    assert_eq!(targets(&parent.url("1")).await.len(), 1);
    parent.form("1").await.unwrap();
    child.remove().await;
    parent.remove().await;
}

/// robots.txt redirects cost a request of the host they lead to. The page's
/// own review covers its host, whatever path the file stands at.
#[tokio::test]
async fn a_robots_redirect_counts_on_the_host_it_leads_to() {
    let Some(pool) = pool().await else { return };
    let (page, other) = (Site::new(&pool).await, Site::new(&pool).await);
    let id = approved_domain(&pool, &page.host, "/benefit").await;
    let redirecting = |to: String| {
        let host = page.host.clone();
        async move {
            let app = axum::Router::new()
                .route(
                    "/robots.txt",
                    axum::routing::get(
                        move || async move { axum::response::Redirect::permanent(&to) },
                    ),
                )
                .route(
                    "/files/robots.txt",
                    axum::routing::get(|| async { "User-agent: *\nAllow: /\n" }),
                );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            local::serve(&host, listener.local_addr().unwrap());
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        }
    };
    let read = || {
        let (pool, url) = (&pool, Url::parse(&page.url("1")).unwrap());
        async move {
            let client = benefit_pages::build_pinned_client(&url, "test", Duration::from_secs(5))
                .await
                .unwrap();
            let slot = RobotsSlot {
                pool,
                domain_id: id,
                interval_ms: 0,
                max_wait: Duration::from_secs(5),
            };
            let policy = RobotsPolicy::Rfc9309;
            let wait = Duration::from_secs(5);
            benefit_pages::fetch_robots_document(&client, &url, "test", wait, policy, Some(slot))
                .await
                .map(|document| document.url)
        }
    };
    let own = format!("https://{}/files/robots.txt", page.host);
    redirecting(own.clone()).await;
    assert_eq!(read().await.unwrap(), own);
    assert_eq!((page.sent_today().await, other.sent_today().await), (1, 0));

    let away = format!("https://{}/robots.txt", other.host);
    redirecting(away.clone()).await;
    assert_eq!(read().await.unwrap(), away);
    assert_eq!((page.sent_today().await, other.sent_today().await), (1, 1));
    assert_eq!(other.asked(), ["/robots.txt"]);

    // A host whose review allows none is not asked.
    let refused = approved_domain(&pool, &other.host, "/benefit").await;
    sqlx::query("UPDATE benefit_source_domains SET crawl_allowed=false WHERE id=$1")
        .bind(refused)
        .execute(&pool)
        .await
        .unwrap();
    assert!(read().await.is_err());
    assert_eq!(other.asked(), [""; 0]);
    page.remove().await;
    other.remove().await;
}

/// The assistant reserves all a visit may send and returns the rest, to the
/// day it was taken from.
#[tokio::test]
async fn the_assistant_returns_the_requests_it_did_not_send() {
    let Some(pool) = pool().await else { return };
    let site = Site::new(&pool).await;
    let id = approved_domain(&pool, &site.host, "/benefit").await;
    let now = chrono::Utc::now();
    for (reserved, sent, count) in [
        (now, 2, 2),
        (now, 0, 2),
        (now, 9, 5),
        (now - chrono::Duration::days(1), 0, 8),
    ] {
        assert!(super::live_page::reserve_slot(&pool, id, 0, Duration::from_secs(5)).await);
        super::live_page::settle(&pool, id, sent, reserved).await;
        assert_eq!(site.sent_today().await, count, "{reserved} {sent}");
    }
    site.remove().await;
}

/// The corporate crawler obeys the stored review of the exact host and path.
#[tokio::test]
async fn the_corporate_crawler_obeys_the_stored_review() {
    struct NoHttp;
    #[async_trait::async_trait]
    impl http::PageHttp for NoHttp {
        async fn get(
            &self,
            url: &Url,
            _: &'static str,
            _: usize,
        ) -> Result<http::HttpReply, http::FetchError> {
            panic!("{url} is not allowed");
        }
        fn user_agent(&self) -> &str {
            "test"
        }
    }
    let Some(pool) = pool().await else { return };
    let site = Site::new(&pool).await;
    let id = approved_domain(&pool, &site.host, "/benefit").await;
    let outside = Url::parse(&format!("https://{}/shop/1", site.host)).unwrap();
    let mut session = DomainSession::new(&NoHttp, Some(&pool), Some(id), true, 0, 10);
    let stopped = policy::Fetched::Stopped("not_approved");
    assert_eq!(
        session.page_limited(&outside, true, 100_000).await.0,
        stopped
    );
    assert_eq!(session.text_file(&outside, 100_000, true).await, stopped);
    assert_eq!(session.requests(), 0);
    site.remove().await;
}
