//! A refusal stops every further request to the whole site, across runs.
//!
//! A site refuses in two ways. By status: 403 or 429. Or with an ordinary
//! 200 page, which is recognised by structure and not by its words: three
//! different addresses of one site, asked one after the other, show the same
//! short text. After two the site is left in doubt: that answer counts for
//! nothing, and the link keeps the result it had. A page that several
//! addresses lead to says nothing by itself: sites move and merge pages.
//!
//! The pause and the last answers live in `link_check_hosts`, one row per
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

/// Visible characters of a short page. The refusal this rule was written
/// for has 35. Below that stand the waiting texts of pages drawn by scripts
/// ("Loading...").
const SHORT_TEXT: std::ops::RangeInclusive<usize> = 20..=1_000;
/// A page that carries its content in scripts is not short, however little
/// of it is visible before they run.
const SHORT_HTML: usize = 30_000;
/// The reason of a pause for pages alike, and the failure code of a link that
/// got one.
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

/// Different addresses in a row with one short text that make a refusal.
const REFUSED_ADDRESSES: usize = 3;

/// One answer of a site, as compared with the ones before it.
#[derive(Debug, Clone)]
pub(crate) struct Answer {
    /// The address asked.
    url: String,
    /// Digest of a short page's text, without the words that carry a digit
    /// (request numbers, addresses and times differ between two refusals).
    text: Option<String>,
}

impl Answer {
    pub(crate) fn new(requested: &Url, html: &str) -> Self {
        Self {
            url: requested.to_string(),
            text: short_text(html),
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

/// What an ordinary-looking answer says about its site.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reading {
    /// A page.
    Page,
    /// The text another address just gave: a refusal, or two pages alike.
    /// It counts neither as the page nor against the site.
    Unclear,
    Refusal,
}

/// The addresses that gave one short text, in a row; one address and no text
/// after any other page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Series {
    urls: Vec<String>,
    text: Option<String>,
}

impl Series {
    /// Reads the site's next answer. `refusing`: it was paused and has given
    /// no ordinary page since, so the same text still refuses.
    pub(crate) fn read(&mut self, answer: &Answer, refusing: bool) -> Reading {
        if answer.text.is_none() || answer.text != self.text {
            *self = Self {
                urls: vec![answer.url.clone()],
                text: answer.text.clone(),
            };
            return Reading::Page;
        }
        let asked = address(&answer.url);
        if self.urls.len() < REFUSED_ADDRESSES && self.urls.iter().all(|u| address(u) != asked) {
            self.urls.push(answer.url.clone());
        }
        match self.urls.len() {
            _ if refusing => Reading::Refusal,
            0 | 1 => Reading::Page,
            n if n < REFUSED_ADDRESSES => Reading::Unclear,
            _ => Reading::Refusal,
        }
    }
}

fn short_text(html: &str) -> Option<String> {
    if html.len() > SHORT_HTML || (html.contains("<script") && APP_ROOT.is_match(html)) {
        return None;
    }
    let text: String = UNSEEN
        .replace_all(html, " ")
        .replace("&nbsp;", " ")
        .split_whitespace()
        .filter(|word| !word.chars().any(|c| c.is_ascii_digit()))
        .collect();
    // A short page that asks the reader to sign in is a gate, not a refusal.
    (SHORT_TEXT.contains(&text.chars().count()) && !text.contains("로그인"))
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
           last_urls=CASE WHEN $4 THEN link_check_hosts.last_urls ELSE '{}' END,
           last_text=CASE WHEN $4 THEN link_check_hosts.last_text END,
           paused_until=GREATEST(link_check_hosts.paused_until,excluded.paused_until),
           pause_count=LEAST(link_check_hosts.pause_count+1,1000)
         RETURNING paused_until,pause_count",
    )
    .bind(&origin)
    .bind(until)
    .bind(reason)
    // A refusal by status says nothing about the pages read before it.
    .bind(reason == REFUSED_PAGE)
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

/// The answers of a site that turned out to refuse.
pub(crate) struct Refusal {
    pub(crate) until: DateTime<Utc>,
    /// The addresses that got the same text just before, and since when:
    /// what they were read as in that time was no answer either.
    pub(crate) urls: Vec<String>,
    pub(crate) since: DateTime<Utc>,
}

/// What a 200 page is, given the site's answers before it.
pub(crate) enum Verdict {
    Page,
    /// [`Reading::Unclear`]: ask again later.
    Unclear,
    /// The site refuses, and is now paused.
    Refused(Refusal),
}

/// Compares a 200 page with the site's last answers and remembers it.
pub(crate) async fn read(pool: &PgPool, requested: &Url, answer: &Answer) -> Verdict {
    let origin = origin_of(requested);
    type Row = (Vec<String>, Option<String>, Option<DateTime<Utc>>, i32);
    let last: Option<Row> = sqlx::query_as(
        "SELECT last_urls,last_text,last_since,pause_count FROM link_check_hosts WHERE origin=$1",
    )
    .bind(&origin)
    .fetch_optional(pool)
    .await
    .unwrap_or_else(|error| {
        log("last answers not read", error);
        None
    });
    let (urls, text, since, pauses) = last.unwrap_or_default();
    let mut series = Series { urls, text };
    let reading = series.read(answer, pauses > 0);
    let since = since
        .filter(|_| reading != Reading::Page)
        .unwrap_or_else(Utc::now);
    series.urls.retain(|url| url.chars().count() <= 2048);
    if let Err(error) = sqlx::query(
        "INSERT INTO link_check_hosts(origin,robots_status,fetched_at,last_urls,last_text,last_since)
         VALUES($1,'unreachable',to_timestamp(0),$2,$3,$4)
         ON CONFLICT(origin) DO UPDATE SET last_urls=excluded.last_urls,last_text=excluded.last_text,
           last_since=excluded.last_since,
           pause_count=CASE WHEN $5 THEN 0 ELSE link_check_hosts.pause_count END",
    )
    .bind(&origin)
    .bind(&series.urls)
    .bind(&series.text)
    .bind(since)
    .bind(reading == Reading::Page)
    .execute(pool)
    .await
    {
        log("last answers not recorded", error);
    }
    match reading {
        Reading::Page => {}
        Reading::Unclear => return Verdict::Unclear,
        Reading::Refusal => {
            return Verdict::Refused(Refusal {
                until: pause(pool, requested, REFUSED_PAGE, None).await,
                urls: series.urls,
                since,
            })
        }
    }
    let paused_before = pauses > 0;
    if paused_before {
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
        let mut series = Series::default();
        let read = |(url, html): &(&str, &str)| series.read(&answer(url, html), false);
        pages.iter().map(read).collect()
    }

    #[test]
    fn the_same_short_page_for_three_addresses_is_a_refusal() {
        use Reading::{Page, Refusal, Unclear};
        let numbered = |n: &str| REFUSED.replace("0091", n);
        let (a, b, c) = (numbered("1"), numbered("2"), numbered("3"));
        let (one, two, three) = (
            "https://a.kr/s?id=1",
            "https://a.kr/s?id=2",
            "https://a.kr/s?id=3",
        );
        assert_eq!(
            readings(&[(one, &a), (two, &b), (three, &c), (one, &a)]),
            [Page, Unclear, Refusal, Refusal]
        );
        // One address asked again shows nothing about the site.
        assert_eq!(
            readings(&[(one, &a), (one, &b), (two, &c), (one, &a), (two, &b)]),
            [Page, Page, Unclear, Unclear, Unclear]
        );
        // Another page in between: the count starts again.
        let other = REFUSED.replace("차단되었습니다", "종료되었습니다");
        assert_eq!(
            readings(&[
                (one, &a),
                (two, &b),
                (three, &other),
                (three, &c),
                (two, &b)
            ]),
            [Page, Unclear, Page, Page, Unclear]
        );
        // After a pause the same text refuses at once, whoever gets it.
        let mut series = Series::default();
        series.read(&answer(one, &a), false);
        assert_eq!(series.read(&answer(one, &b), true), Refusal);
        assert_eq!(series.read(&answer(one, &other), true), Page);
    }

    #[test]
    fn an_address_with_and_without_its_last_slash_is_one_address() {
        let pages = [
            ("https://a.kr/s/house", REFUSED),
            ("https://a.kr/s/house/", REFUSED),
            ("https://a.kr/s/house#top", REFUSED),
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

    /// The stored pages of real sites: no two of them share a
    /// short text.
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
            for (q, b) in &answers[..i] {
                assert!(a.text.is_none() || a.text != b.text, "{p:?} {q:?}");
            }
        }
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
