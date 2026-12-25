//! A refusal stops every further request to the whole site, across runs.
//!
//! A site refuses by status, 403 or 429, or with a 200 page that itself says
//! that access is refused or that a check of the visitor comes first. Nothing
//! else pauses a site.
//!
//! One short text for two different addresses is only a doubt (a removed
//! notice, or a refusal in words not known here): the second address is asked
//! again later and keeps the result it had.
//!
//! The pause and the last answer live in `link_check_hosts`, one row per
//! origin, so every fetcher and every later run sees them. The first pause
//! lasts a day (or the site's own Retry-After), each further one without an
//! ordinary answer in between twice as long, up to a week.
use crate::link_resolver::check::origin_of;
use crate::operations::{record_event, resolve_event, EventCommand, Severity};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use reqwest::{
    header::{HeaderMap, RETRY_AFTER},
    StatusCode, Url,
};
use sqlx::PgPool;
use std::sync::LazyLock;

/// Visible characters of a short page. A longer page is about something.
const SHORT_TEXT: usize = 1_000;
/// Below this stand the waiting texts of pages drawn by scripts
/// ("Loading..."), which are alike without a doubt about the site.
const ALIKE_FROM: usize = 20;
/// A page that carries its content in scripts is not short, however little
/// of it is visible before they run.
const SHORT_HTML: usize = 30_000;
/// The reason of a pause for a page that states a refusal, and the failure
/// code of a link that got one.
pub(crate) const REFUSED_PAGE: &str = "refused_page";
const LONGEST_PAUSE_DAYS: i64 = 7;
/// The longest Retry-After taken at its word.
const LONGEST_RETRY_AFTER_DAYS: i64 = 30;

/// An element a script fills: named as an application's root, or empty with
/// an id of its own right before the scripts.
static APP_ROOT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?is)<(?:div|main|section)\b[^>]*\bid\s*=\s*["']?(?:root|app|__next|__nuxt|[a-z_-]*(?:-root|-app|_root|_app))["'\s>]|<app-root\b|<(?:div|main|section)\b[^>]*\bid\s*=[^>]*>\s*</(?:div|main|section)>\s*(?:<noscript\b.*?</noscript>\s*)?<script\b"#,
    )
    .expect("valid")
});

/// Markup whose content is not the page's visible text.
static UNSEEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?is)<head\b.*?</head>|<script\b.*?</script>|<style\b.*?</style>|<noscript\b.*?</noscript>|<!--.*?-->|<[^>]+>",
    )
    .expect("valid")
});

/// A page that says our visit is refused, or that the visitor is checked
/// first. A site that only says its page is gone, closed for maintenance or
/// for members does not refuse the visitor.
static STATES_REFUSAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:접속|접근|요청|연결|단말|아이피|\bIP)[^.!?]{0,40}(?:차단|거부)\s*(?:되었|됐|하였|했|되어\s*있|된\s*상태)",
        r"|사람인지\s*(?:여부를\s*)?확인",
        r"|\baccess\b(?:\s+to\b[^.!?]{0,60})?(?:\s+(?:is|was|has\s+been))?\s+(?:denied|forbidden|blocked)\b",
        r"|\b(?:request|url|ip(?:\s+address)?|you)\s+(?:(?:is|was|are|were|has\s+been|have\s+been)\s+)?(?:blocked|rejected)\b",
        r"|\bpermission\s+to\s+access\b|\bunusual\s+traffic\b",
        r"|\bchecking\s+your\s+browser\b|\bverify(?:ing)?\s+(?:that\s+)?you\s+are\s+(?:a\s+)?human\b",
        r"|\bjust\s+a\s+moment\.\.\.",
    ))
    .expect("valid")
});

static TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<title\b[^>]*>(.*?)</title>").expect("valid"));

/// One answer of a site, as compared with the one before it.
#[derive(Debug, Clone)]
pub(crate) struct Answer {
    /// The address asked.
    url: String,
    /// The page states a refusal.
    refuses: bool,
    /// Digest of a short page's text, without the words that carry a digit
    /// (request numbers, addresses and times differ between two answers).
    text: Option<String>,
}

impl Answer {
    pub(crate) fn new(requested: &Url, html: &str) -> Self {
        Self {
            url: requested.to_string(),
            refuses: states_refusal(html),
            text: alike_text(html),
        }
    }
}

/// An address without the trailing slash of its path: both forms are one page.
fn address(url: &str) -> String {
    let Ok(mut parsed) = Url::parse(url) else {
        return url.to_owned();
    };
    let path = parsed.path().trim_end_matches('/').to_owned();
    parsed.set_path(&path);
    parsed.set_fragment(None);
    parsed.to_string()
}

/// What a 200 answer says about its site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reading {
    /// A page.
    Page,
    /// The text another address gave before: ask again later. It counts
    /// neither as the page nor against the site.
    Unclear,
    /// The page states a refusal.
    Refusal,
}

/// The site's last short text and the first address that gave it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Last {
    url: Option<String>,
    text: Option<String>,
}

impl Last {
    /// Reads the site's next answer.
    pub(crate) fn read(&mut self, answer: &Answer) -> Reading {
        if answer.refuses {
            return Reading::Refusal;
        }
        let same_text = answer.text.is_some() && answer.text == self.text;
        if same_text && self.url.as_deref().map(address) != Some(address(&answer.url)) {
            return Reading::Unclear;
        }
        *self = Self {
            url: Some(answer.url.clone()),
            text: answer.text.clone(),
        };
        Reading::Page
    }
}

/// The visible text of a short page. One that asks the reader to sign in is
/// a gate for members and not looked at.
fn short_text(html: &str) -> Option<String> {
    if html.len() > SHORT_HTML {
        return None;
    }
    let seen = UNSEEN.replace_all(html, " ").replace("&nbsp;", " ");
    let text = seen.split_whitespace().collect::<Vec<_>>().join(" ");
    (text.chars().count() <= SHORT_TEXT && !text.contains("로그인")).then_some(text)
}

fn states_refusal(html: &str) -> bool {
    let title = TITLE
        .captures(html)
        .map_or("", |c| c.get(1).unwrap().as_str());
    short_text(html)
        .is_some_and(|text| STATES_REFUSAL.is_match(&text) || STATES_REFUSAL.is_match(title))
}

fn alike_text(html: &str) -> Option<String> {
    if html.contains("<script") && APP_ROOT.is_match(html) {
        return None;
    }
    let text: String = short_text(html)?
        .split(' ')
        .filter(|word| !word.chars().any(|c| c.is_ascii_digit()))
        .collect();
    (text.chars().count() >= ALIKE_FROM)
        .then(|| mazimi_core::application_resources::digest(text.as_bytes()))
}

/// 403 and 429 refuse the visitor, not the page.
pub(crate) fn refuses(status: StatusCode) -> bool {
    matches!(
        status,
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
    )
}

/// The time the site itself names, if it names one.
pub(crate) fn stated_retry(headers: &HeaderMap, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    headers.contains_key(RETRY_AFTER).then(|| {
        super::benefit_pages::retry_at(headers, now)
            .min(now + Duration::days(LONGEST_RETRY_AFTER_DAYS))
    })
}

fn pause_days(pauses_before: i32) -> i64 {
    (1i64 << pauses_before.clamp(0, 3)).min(LONGEST_PAUSE_DAYS)
}

/// The time before which `url`'s site is not asked, if it is paused.
pub(crate) async fn paused(pool: &PgPool, url: &Url) -> Option<DateTime<Utc>> {
    sqlx::query_scalar(
        "SELECT paused_until FROM link_check_hosts WHERE origin=$1 AND paused_until>now()",
    )
    .bind(origin_of(url))
    .fetch_optional(pool)
    .await
    .unwrap_or_else(|error| {
        log("site pause not read", error);
        None
    })
}

/// Leaves `url`'s site alone until the time it named, or for the next pause
/// length. An existing pause is never shortened.
pub(crate) async fn pause(
    pool: &PgPool,
    url: &Url,
    reason: &str,
    stated: Option<DateTime<Utc>>,
) -> DateTime<Utc> {
    let origin = origin_of(url);
    let now = Utc::now();
    let before: i32 =
        sqlx::query_scalar("SELECT pause_count FROM link_check_hosts WHERE origin=$1")
            .bind(&origin)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
            .unwrap_or(0);
    let until = stated.unwrap_or(now + Duration::days(pause_days(before)));
    // A row made here holds no robots.txt answer: dated 1970, so the robots
    // cache reads it as expired.
    let written: Result<(DateTime<Utc>, i32), _> = sqlx::query_as(
        "INSERT INTO link_check_hosts(origin,robots_status,fetched_at,paused_until,pause_reason,pause_count)
         VALUES($1,'unreachable',to_timestamp(0),$2,$3,1)
         ON CONFLICT(origin) DO UPDATE SET pause_reason=excluded.pause_reason,
           paused_until=GREATEST(link_check_hosts.paused_until,excluded.paused_until),
           pause_count=LEAST(link_check_hosts.pause_count+1,1000)
         RETURNING paused_until,pause_count",
    )
    .bind(&origin)
    .bind(until)
    .bind(reason)
    .fetch_one(pool)
    .await;
    tracing::warn!(%origin, reason, %until, "site refuses our visitor; paused");
    let (until, pauses) = written.unwrap_or_else(|error| {
        log("site pause not recorded", error);
        (until, before.saturating_add(1))
    });
    let subject: String = origin.chars().take(200).collect();
    let event = EventCommand {
        fingerprint: &fingerprint(&origin),
        severity: Severity::Warning,
        component: "source_access",
        event_type: "site_refuses_visitor",
        subject_type: Some("origin"),
        subject_id: Some(&subject),
        message: "A site refuses our visitor. No fetcher asks it until the pause is over.",
        details: serde_json::json!({"reason": reason, "paused_until": until, "pauses_in_a_row": pauses}),
    };
    if let Err(error) = record_event(pool, &event).await {
        tracing::warn!(error = %crate::error_safety::persisted_error(&error), "site refusal event not recorded");
    }
    until
}

/// One operator event per site, open until the site answers again.
fn fingerprint(origin: &str) -> String {
    let digest = mazimi_core::application_resources::digest(origin.as_bytes());
    format!("site_refuses_visitor:{digest}")
}

/// What a 200 page is, given the site's answer before it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Page,
    /// [`Reading::Unclear`].
    Unclear,
    /// The site refuses, and is now paused until then.
    Refused(DateTime<Utc>),
}

/// Compares a 200 page with the site's last answer and remembers it.
pub(crate) async fn read(pool: &PgPool, requested: &Url, answer: &Answer) -> Verdict {
    let origin = origin_of(requested);
    let row: Option<(Option<String>, Option<String>, i32)> = sqlx::query_as(
        "SELECT last_url,last_text,pause_count FROM link_check_hosts WHERE origin=$1",
    )
    .bind(&origin)
    .fetch_optional(pool)
    .await
    .unwrap_or_else(|error| {
        log("last answer not read", error);
        None
    });
    let (url, text, pauses) = row.unwrap_or_default();
    let mut last = Last { url, text };
    match last.read(answer) {
        Reading::Refusal => {
            return Verdict::Refused(pause(pool, requested, REFUSED_PAGE, None).await)
        }
        Reading::Unclear => return Verdict::Unclear,
        Reading::Page => {}
    }
    if let Err(error) = sqlx::query(
        "INSERT INTO link_check_hosts(origin,robots_status,fetched_at,last_url,last_text)
         VALUES($1,'unreachable',to_timestamp(0),$2,$3)
         ON CONFLICT(origin) DO UPDATE SET last_url=excluded.last_url,last_text=excluded.last_text,
           pause_count=0",
    )
    .bind(&origin)
    .bind(last.url.filter(|url| url.chars().count() <= 2048))
    .bind(&last.text)
    .execute(pool)
    .await
    {
        log("last answer not recorded", error);
    }
    if pauses > 0 {
        let note = Some("the site gave an ordinary page again");
        if let Err(error) = resolve_event(pool, &fingerprint(&origin), None, note).await {
            tracing::warn!(error = %crate::error_safety::persisted_error(&error), "site refusal event not resolved");
        }
    }
    Verdict::Page
}

fn log(message: &str, error: sqlx::Error) {
    tracing::warn!(error = %crate::error_safety::persisted_error(anyhow::Error::from(error)), "{message}");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page 정부24 gave our visitor for every address on 2026-12-24.
    const REFUSED: &str =
        "<html><head><title>정부24</title></head><body><h1>서비스 접속이 차단되었습니다.</h1>
        <p>현재 접속하신 단말에서는 접속이 불가능합니다.</p><p>No. 20261224-0091</p></body></html>";

    fn answer(url: &str, html: &str) -> Answer {
        Answer::new(&Url::parse(url).unwrap(), html)
    }

    /// What a site that answers these pages in this order is read as.
    fn readings(pages: &[(&str, &str)]) -> Vec<Reading> {
        let mut last = Last::default();
        let read = |(url, html): &(&str, &str)| last.read(&answer(url, html));
        pages.iter().map(read).collect()
    }

    #[test]
    fn a_page_that_states_a_refusal_refuses_at_once() {
        for html in [
            REFUSED,
            "<body>요청하신 페이지가 보안정책에 의해 차단되었습니다. 문의 02-000-0000</body>",
            "<body>귀하의 IP는 접속이 거부되었습니다.</body>",
            "<title>Access Denied</title><body>Reference #18.2f</body>",
            "<body>You don't have permission to access this resource.</body>",
            "<body>The requested URL was rejected. Please consult with your administrator.</body>",
            "<head><title>Just a moment...</title></head><body><div id=\"c\"></div><script src=/c.js></script></body>",
            "<body>계속하려면 사람인지 확인하십시오.</body>",
            "<body>Verify you are human by completing the action below.</body>",
        ] {
            assert_eq!(readings(&[("https://a.kr/1", html)]), [Reading::Refusal], "{html}");
        }
    }

    #[test]
    fn a_page_that_states_no_refusal_never_refuses() {
        for html in [
            "<body>삭제되었거나 존재하지 않는 게시물입니다. 목록으로 돌아가 주세요.</body>",
            "<body>잘못된 접근입니다. 이전 화면으로 돌아가 주시기 바랍니다.</body>",
            "<body>서비스 안정화 작업으로 이용이 제한될 예정이오니 양해 부탁드립니다.</body>",
            "<body>접수가 마감되었습니다. 신청이 거부되었다면 이의신청을 하세요.</body>",
            "<body>스팸 전화 차단 서비스를 신청하세요. 접속 방법 안내.</body>",
            "<body>로봇이 아님을 확인해 주세요 <input name=name> 신청하기</body>",
            "<body>Loading...</body>",
        ] {
            let pages = ["https://a.kr/1", "https://a.kr/2", "https://a.kr/3"].map(|u| (u, html));
            assert!(!readings(&pages).contains(&Reading::Refusal), "{html}");
        }
        // A long page may write about refusals.
        let long = format!("<body>{REFUSED}{}</body>", "공고 안내 ".repeat(500));
        assert_eq!(readings(&[("https://a.kr/1", &long)]), [Reading::Page]);
    }

    #[test]
    fn one_short_text_for_other_addresses_is_a_doubt_and_no_more() {
        use Reading::{Page, Unclear};
        const GONE: &str =
            "<body>삭제되었거나 존재하지 않는 게시물입니다. 목록으로 돌아가 주세요. 1</body>";
        let gone = |n: &str| GONE.replace('1', n);
        let (a, b, c) = (gone("1"), gone("2"), gone("3"));
        let other = GONE.replace("삭제", "이동");
        let (one, two, three) = (
            "https://a.kr/s?id=1",
            "https://a.kr/s?id=2",
            "https://a.kr/s?id=3",
        );
        assert_eq!(
            readings(&[(one, &a), (two, &b), (three, &c), (two, &a), (one, &b)]),
            [Page, Unclear, Unclear, Unclear, Page]
        );
        // Another page in between: the comparison starts again.
        assert_eq!(
            readings(&[(one, &a), (three, &other), (two, &b), (one, &a)]),
            [Page, Page, Page, Unclear]
        );
    }

    #[test]
    fn an_address_with_and_without_its_last_slash_is_one_address() {
        let html = "<body>울산 신혼부부 주거지원 안내 화면입니다. 메뉴를 골라 주세요.</body>";
        let pages = [
            ("https://a.kr/s/house", html),
            ("https://a.kr/s/house/", html),
            ("https://a.kr/s/house#top", html),
        ];
        assert_eq!(readings(&pages), [Reading::Page; 3]);
    }

    #[test]
    fn ordinary_pages_that_look_alike_are_not_a_refusal() {
        let alike = |html: &str| {
            assert_eq!(
                readings(&[
                    ("https://a.kr/1", html),
                    ("https://a.kr/2", html),
                    ("https://a.kr/3", html),
                ]),
                [Reading::Page; 3],
                "{html:.200}"
            )
        };
        // A page drawn by scripts shows nothing yet, or that it is loading.
        alike("<html><head><title>복지로 서비스 상세 안내</title></head><body><noscript>자바스크립트를 켜 주세요 안내</noscript><div id=root></div></body></html>");
        alike("<body><div id=\"wrap\">Loading...</div><script src=/main.js></script></body>");
        alike("<body><div id=\"app\">잠시만 기다려 주세요. 화면을 불러오고 있습니다.</div><script src=/main.js></script></body>");
        alike("<body><p>잠시만 기다려 주세요. 화면을 불러오고 있습니다.</p><div id='view'></div><script src=/main.js></script></body>");
        alike(&format!(
            "<body>복지서비스 상세 안내 화면입니다. 잠시만 기다려 주세요<script>{}</script></body>",
            "x".repeat(SHORT_HTML)
        ));
        // A sign-in gate.
        alike("<body>로그인이 필요한 서비스입니다. 확인을 눌러 주시기 바랍니다</body>");
        // A long page several addresses lead to: sites move and merge pages.
        alike(&format!("<body>{}</body>", "공고 안내 ".repeat(500)));
    }

    /// The stored pages of real sites: none states a refusal, and no two of
    /// them share a short text.
    #[test]
    fn stored_real_pages_never_look_like_a_refusal() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        let mut answers = Vec::new();
        for dir in ["apply_links", "real_pages"] {
            for file in std::fs::read_dir(format!("{root}/{dir}")).unwrap() {
                let path = file.unwrap().path();
                if path.extension().is_some_and(|e| e == "html") {
                    let html = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
                    let url = format!("https://a.kr/{}", answers.len());
                    answers.push((path, answer(&url, &html)));
                }
            }
        }
        assert!(answers.len() > 10, "{}", answers.len());
        for (i, (p, a)) in answers.iter().enumerate() {
            assert!(!a.refuses, "{p:?}");
            for (q, b) in &answers[..i] {
                assert!(a.text.is_none() || a.text != b.text, "{p:?} {q:?}");
            }
        }
    }

    /// Pages a visitor recorded, one JSON object per line (`url`, `ptitle`,
    /// `text`), in the order they were read. Prints every page that is not
    /// read as a page, by text.
    #[test]
    #[ignore = "needs VISITED_PAGES, a file of recorded pages"]
    fn replay_recorded_pages() {
        let file = std::fs::read_to_string(std::env::var("VISITED_PAGES").unwrap()).unwrap();
        let mut last = std::collections::HashMap::<String, Last>::new();
        let mut seen = std::collections::BTreeMap::<String, usize>::new();
        for line in file.lines() {
            let page: serde_json::Value = serde_json::from_str(line).unwrap();
            let part = |key: &str| page[key].as_str().unwrap_or_default().replace('<', "&lt;");
            let url = Url::parse(page["url"].as_str().unwrap()).unwrap();
            let text = part("text");
            let html = format!("<title>{}</title><body>{text}</body>", part("ptitle"));
            let host = last.entry(origin_of(&url)).or_default();
            let reading = host.read(&Answer::new(&url, &html));
            let shown = match reading {
                Reading::Page => String::new(),
                _ => text
                    .split_whitespace()
                    .take(12)
                    .collect::<Vec<_>>()
                    .join(" "),
            };
            *seen.entry(format!("{reading:?} {shown}")).or_default() += 1;
        }
        println!("{seen:#?}");
    }

    #[test]
    fn a_pause_grows_from_a_day_to_a_week_and_a_stated_time_is_kept() {
        assert_eq!([0, 1, 2, 3, 99].map(pause_days), [1, 2, 4, 7, 7]);
        let now = Utc::now();
        let mut headers = HeaderMap::new();
        assert_eq!(stated_retry(&headers, now), None);
        headers.insert(RETRY_AFTER, "7200".parse().unwrap());
        assert_eq!(stated_retry(&headers, now), Some(now + Duration::hours(2)));
        headers.insert(RETRY_AFTER, "999999999".parse().unwrap());
        assert_eq!(stated_retry(&headers, now), Some(now + Duration::days(30)));
        assert!(refuses(StatusCode::FORBIDDEN) && refuses(StatusCode::TOO_MANY_REQUESTS));
        assert!(!refuses(StatusCode::NOT_FOUND) && !refuses(StatusCode::SERVICE_UNAVAILABLE));
    }
}
