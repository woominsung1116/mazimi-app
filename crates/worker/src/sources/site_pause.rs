//! A refusal stops every further request to the whole site, across runs.
//!
//! A site refuses in two ways. By status: 403 or 429. Or with an ordinary
//! 200 page, which is recognised by structure and not by its words: two
//! different addresses of one site, asked one after the other, give the
//! same short page or end at the same other address. One removed notice
//! therefore never pauses its site; two in a row can, for a day.
//!
//! The pause and the last answer live in `link_check_hosts`, one row per
//! origin, so every fetcher and every later run sees them. The first pause
//! lasts a day (or the site's own Retry-After), each further one without an
//! ordinary answer in between twice as long, up to a week.
use crate::link_resolver::{check::origin_of, classify::is_login_url};
use crate::operations::{record_event, resolve_event, EventCommand, Severity};
use chrono::{DateTime, Duration, Utc};
use mazimi_core::application_resources::is_generic_portal;
use regex::Regex;
use reqwest::{
    header::{HeaderMap, RETRY_AFTER},
    StatusCode, Url,
};
use sqlx::PgPool;
use std::sync::LazyLock;

/// Visible characters of a short page. The refusal this rule was written
/// for has 35; the shortest real pages in the same audit differ from each
/// other at any length.
const SHORT_TEXT: std::ops::RangeInclusive<usize> = 10..=1_000;
/// A page that carries its content in scripts is not short, however little
/// of it is visible before they run.
const SHORT_HTML: usize = 30_000;
const LONGEST_PAUSE_DAYS: i64 = 7;
/// The longest Retry-After taken at its word.
const LONGEST_RETRY_AFTER_DAYS: i64 = 30;

/// Markup whose content is not the page's visible text.
static UNSEEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?is)<head\b.*?</head>|<script\b.*?</script>|<style\b.*?</style>|<noscript\b.*?</noscript>|<!--.*?-->|<[^>]+>",
    )
    .expect("valid")
});

/// One answer of a site, as compared with the next one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Answer {
    /// The address asked.
    url: String,
    /// Where it ended, when that is another page (a sign-in page or the
    /// site's home says nothing about a refusal).
    end: Option<String>,
    /// Digest of a short page's text, without the words that carry a digit
    /// (request numbers, addresses and times differ between two refusals).
    text: Option<String>,
}

impl Answer {
    pub(crate) fn new(requested: &Url, final_url: &str, html: &str) -> Self {
        let elsewhere = final_url != requested.as_str()
            && !is_login_url(final_url)
            && !is_generic_portal(final_url);
        Self {
            url: requested.to_string(),
            end: elsewhere.then(|| final_url.to_string()),
            text: short_text(html),
        }
    }

    /// The two answers are the same page, given for what the caller knows to
    /// be different addresses.
    fn same_page(&self, other: &Self) -> bool {
        (self.text.is_some() && self.text == other.text)
            || (self.end.is_some()
                && self.end == other.end
                && self.end.as_ref() != Some(&self.url)
                && self.end.as_ref() != Some(&other.url))
    }

    /// `self` came right after `previous` and shows that the site refuses.
    pub(crate) fn repeats(&self, previous: &Self) -> bool {
        self.url != previous.url && self.same_page(previous)
    }
}

fn short_text(html: &str) -> Option<String> {
    if html.len() > SHORT_HTML {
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

/// What an ordinary-looking answer turned out to be.
pub(crate) struct Refusal {
    pub(crate) until: DateTime<Utc>,
    /// The address that got the same page just before: that page was no
    /// answer either.
    pub(crate) previous: String,
}

/// Compares a 200 page with the site's last answer and remembers it.
/// `Some`: the site refuses, and is now paused.
pub(crate) async fn read(pool: &PgPool, requested: &Url, answer: &Answer) -> Option<Refusal> {
    let origin = origin_of(requested);
    type Row = (Option<String>, Option<String>, Option<String>, i32);
    let last: Option<Row> = sqlx::query_as(
        "SELECT last_url,last_end,last_text,pause_count FROM link_check_hosts WHERE origin=$1",
    )
    .bind(&origin)
    .fetch_optional(pool)
    .await
    .unwrap_or_else(|error| {
        log("last answer not read", error);
        None
    });
    let paused_before = last.as_ref().is_some_and(|row| row.3 > 0);
    if let Some((Some(url), end, text, pauses)) = last {
        let previous = Answer { url, end, text };
        // After a pause the same page still refuses, whichever address gets it.
        if answer.repeats(&previous) || (pauses > 0 && answer.same_page(&previous)) {
            return Some(Refusal {
                until: pause(pool, requested, "refused_page", None).await,
                previous: previous.url,
            });
        }
    }
    let cut = |s: &Option<String>| s.clone().filter(|s| s.chars().count() <= 2048);
    if let Err(error) = sqlx::query(
        "INSERT INTO link_check_hosts(origin,robots_status,fetched_at,last_url,last_end,last_text)
         VALUES($1,'unreachable',to_timestamp(0),$2,$3,$4)
         ON CONFLICT(origin) DO UPDATE SET last_url=excluded.last_url,last_end=excluded.last_end,
           last_text=excluded.last_text,pause_count=0",
    )
    .bind(&origin)
    .bind(cut(&Some(answer.url.clone())))
    .bind(cut(&answer.end))
    .bind(&answer.text)
    .execute(pool)
    .await
    {
        log("last answer not recorded", error);
    }
    if paused_before {
        let note = Some("the site gave an ordinary page again");
        if let Err(error) = resolve_event(pool, &fingerprint(&origin), None, note).await {
            tracing::warn!(error = %crate::error_safety::persisted_error(&error), "site refusal event not resolved");
        }
    }
    None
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

    fn answer(url: &str, final_url: &str, html: &str) -> Answer {
        Answer::new(&Url::parse(url).unwrap(), final_url, html)
    }

    #[test]
    fn the_same_short_page_for_two_addresses_is_a_refusal() {
        let a = answer("https://a.kr/s?id=1", "https://a.kr/s?id=1", REFUSED);
        let b = answer(
            "https://a.kr/s?id=2",
            "https://a.kr/s?id=2",
            &REFUSED.replace("0091", "0092"),
        );
        assert!(b.repeats(&a));
        // One address asked twice shows nothing about the site.
        assert!(!a.repeats(&a));
        // Another text is another page.
        let other = REFUSED.replace("차단되었습니다", "종료되었습니다");
        assert!(!answer("https://a.kr/s?id=3", "https://a.kr/s?id=3", &other).repeats(&a));
    }

    #[test]
    fn two_addresses_that_end_at_one_page_are_a_refusal() {
        let long = format!("<body>{}</body>", "막힘 안내 ".repeat(6_000));
        let a = answer("https://a.kr/1", "https://a.kr/block", &long);
        let b = answer("https://a.kr/2", "https://a.kr/block", &long);
        assert!(b.repeats(&a));
        for end in ["https://a.kr/", "https://a.kr/login.do", "https://a.kr/2"] {
            let a = answer("https://a.kr/1", end, &long);
            let b = answer("https://a.kr/2", end, &long);
            assert!(!b.repeats(&a), "{end}");
        }
        // The address itself, and an alias that leads to it.
        let own = answer("https://a.kr/block", "https://a.kr/block", &long);
        assert!(!a.repeats(&own) && !own.repeats(&a));
    }

    #[test]
    fn ordinary_pages_that_look_alike_are_not_a_refusal() {
        let twice = |html: &str| {
            answer("https://a.kr/2", "https://a.kr/2", html).repeats(&answer(
                "https://a.kr/1",
                "https://a.kr/1",
                html,
            ))
        };
        // A page drawn by scripts shows nothing yet.
        assert!(!twice(
            "<html><head><title>복지로 서비스 상세 안내</title></head><body><noscript>자바스크립트를 켜 주세요 안내</noscript><div id=root></div></body></html>"
        ));
        assert!(!twice(&format!(
            "<body>복지서비스 상세 안내 화면입니다<script>{}</script></body>",
            "x".repeat(SHORT_HTML)
        )));
        // A sign-in gate.
        assert!(!twice("<body>로그인이 필요한 서비스입니다. 확인</body>"));
        // A long page.
        assert!(!twice(&format!(
            "<body>{}</body>",
            "공고 안내 ".repeat(500)
        )));
    }

    /// The stored pages of real sites: no two of them, in any order, read as
    /// one site refusing.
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
                    answers.push((path, answer(&url, &url, &html)));
                }
            }
        }
        assert!(answers.len() > 10, "{}", answers.len());
        for (i, (p, a)) in answers.iter().enumerate() {
            for (q, b) in &answers[..i] {
                assert!(!a.repeats(b), "{p:?} {q:?}");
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
