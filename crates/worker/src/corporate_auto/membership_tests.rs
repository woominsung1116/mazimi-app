//! Points memberships (`Scope::Membership`): the reader, the template and
//! the whole intake check. Fixtures: `tests/fixtures/membership_20261212/`
//! (official pages as served to a plain request on 2026-12-12).

use crate::corporate_auto::bootstrap::{
    self, extract_offer, extract_offer_scoped, Decision, MembershipBrand, MembershipScope, Scope,
};
use crate::corporate_auto::doors::registry::normalize;
use crate::corporate_auto::evidence::{self, PageEvidence};
use crate::corporate_auto::intake::{check_offer, gate_of, Checked};
use crate::corporate_auto::{publish, reextract};
use chrono::NaiveDate;
use serde_json::json;
use uuid::Uuid;

const PAGES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/membership_20261212"
);

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 12).unwrap()
}

fn scope(names: &[&str]) -> Scope {
    scope_among(names, &[])
}

/// `names` are the scope's brands; `others` every other brand we know.
fn scope_among(names: &[&str], others: &[&str]) -> Scope {
    Scope::Membership(MembershipScope {
        others: others.iter().map(|name| normalize(name)).collect(),
        brands: names
            .iter()
            .enumerate()
            .map(|(i, name)| MembershipBrand {
                brand_id: Uuid::from_u128(i as u128 + 1),
                name: name.to_string(),
                names: vec![normalize(name)],
            })
            .collect(),
    })
}

fn page(body: &str) -> String {
    let filler =
        "매장 안내와 영업 시간, 고객센터 연락처, 개인정보 처리방침과 이용약관을 확인하세요. "
            .repeat(12);
    format!("<html><head><title>멤버십</title></head><body><main>{body}</main><footer><p>{filler}</p></footer></body></html>")
}

fn kinds(html: &str, scope: &Scope) -> Result<Vec<(&'static str, String)>, &'static str> {
    extract_offer_scoped(html, today(), scope).map(|offer| {
        offer
            .facts
            .iter()
            .map(|f| (f.kind, f.value.to_string()))
            .collect()
    })
}

/// The pure chain of intake on one page under `scope`.
fn decide(html: &str, url: &str, scope: &Scope) -> Result<Checked, String> {
    let offer = extract_offer_scoped(html, today(), scope).map_err(|r| format!("reader_a:{r}"))?;
    let brand = offer.scope_brand.clone().unwrap_or_default();
    let text = evidence::visible_text(html);
    let decision = Decision {
        candidate_ids: vec!["c".into()],
        url: url.into(),
        final_url: None,
        domain: "example".into(),
        brand: Some(brand.clone()),
        brand_id: None,
        domain_id: None,
        outcome: "proposal".into(),
        http_status: Some(200),
        page_title: None,
        offer: Some(offer),
        visible_chars: Some(text.chars().count()),
        page_hash: Some(PageEvidence::from_visible_text(&text).hash()),
        page_text: Some(text),
        page_html: Some(html.to_string()),
        scope: scope.clone(),
    };
    let attempt = reextract::gate_offer(decision, json!({}), publish::PAGE_ENDING_SCAN);
    let Some(decision) = attempt.decision.filter(|_| attempt.outcome == "proposal") else {
        return Err(format!("{}:{}", gate_of(&attempt.outcome), attempt.outcome));
    };
    check_offer(&decision, &brand, &brand).map_err(|(gate, detail)| format!("{gate}:{detail}"))
}

const EARN: &str = "메가MGC커피 매장에서 결제 금액의 0.5%가 CJ ONE 포인트로 적립됩니다.";
const SPEND: &str = "메가MGC커피에서 1,000P 이상 보유 시 10P 단위로 사용 가능합니다.";

fn section(lines: &[&str]) -> String {
    let body: String = lines.iter().map(|l| format!("<p>{l}</p>")).collect();
    page(&format!(
        "<section><h2>멤버십 포인트 안내</h2>{body}</section>"
    ))
}

#[test]
fn a_membership_is_its_rate_its_spending_unit_and_its_balance_on_lines_naming_the_brand() {
    let mega = scope(&["메가MGC커피"]);
    let html = section(&[EARN, SPEND]);
    // The student and youth reader never read it: the gap this kind closes.
    assert_eq!(
        extract_offer(&html, today()).unwrap_err(),
        "no_student_youth_offer"
    );
    assert_eq!(
        kinds(&html, &mega).unwrap(),
        [
            ("accrual_percent", "\"0.5\"".to_string()),
            ("point_use_min", "1000".to_string()),
            ("point_use_unit", "10".to_string()),
        ]
    );
    let offer = extract_offer_scoped(&html, today(), &mega).unwrap();
    assert!(bootstrap::is_membership(&offer));
    assert_eq!(offer.scope_brand.as_deref(), Some("메가MGC커피"));
    // Other wordings official pages use.
    for (line, expected) in [
        (
            "메가MGC커피 0.1% (1,000원당 1P) 적립",
            vec![("accrual_percent", "\"0.1\"")],
        ),
        (
            "메가MGC커피 결제금액의 2% 적립",
            vec![("accrual_percent", "\"2\"")],
        ),
        (
            "메가MGC커피 보유 포인트는 10포인트 단위로 현금처럼 사용 가능하다.",
            vec![("point_use_unit", "10")],
        ),
    ] {
        let read = kinds(&section(&[line]), &mega).unwrap_or_else(|e| panic!("{line}: {e}"));
        let expected: Vec<(&str, String)> = expected
            .into_iter()
            .map(|(k, v)| (k, v.to_string()))
            .collect();
        assert_eq!(read, expected, "{line}");
    }
}

#[test]
fn what_is_not_one_brands_own_rate_is_not_read() {
    let mega = scope(&["메가MGC커피"]);
    for line in [
        // No brand of the scope is named.
        "결제 금액의 0.5%가 포인트로 적립됩니다.",
        // Another brand's line.
        "이마트24 매장에서 결제 금액의 0.1%가 포인트로 적립됩니다.",
        // An upper bound, a multiple and a discount are not the rate.
        "메가MGC커피 최대 5% 적립",
        "메가MGC커피 포인트 최대 100배 적립 혜택",
        "메가MGC커피 10% 할인 및 적립",
        // The rate must be bound to the earning itself.
        "메가MGC커피 적립 포인트의 50% 이상 사용 시 혜택",
        // Link text names another page.
        "<a href=\"/x\">메가MGC커피 0.5% 적립</a>",
    ] {
        assert_eq!(
            kinds(&section(&[line]), &mega).unwrap_err(),
            "no_membership_offer",
            "{line}"
        );
    }
    // Two brands of one scope, each with its own line, are two offers.
    let two = scope(&["메가MGC커피", "이마트24"]);
    assert_eq!(
        kinds(
            &section(&[
                EARN,
                "이마트24 매장에서 결제 금액의 0.1%가 포인트로 적립됩니다."
            ]),
            &two
        )
        .unwrap_err(),
        "multi_offer_page"
    );
    // Even at the same rate: whose it is cannot be one title.
    assert_eq!(
        kinds(
            &section(&[
                EARN,
                "이마트24 매장에서 결제 금액의 0.5%가 포인트로 적립됩니다."
            ]),
            &two
        )
        .unwrap_err(),
        "multi_offer_page"
    );
    // A line naming both binds neither.
    assert_eq!(
        kinds(
            &section(&["메가MGC커피와 이마트24 결제 금액의 0.5% 적립"]),
            &two
        )
        .unwrap_err(),
        "no_membership_offer"
    );
    // Two rates for one brand (a tier table) are two offers.
    assert_eq!(
        kinds(
            &section(&[EARN, "메가MGC커피 VIP 회원은 결제 금액의 1% 적립"]),
            &mega
        )
        .unwrap_err(),
        "multi_offer_page"
    );
    // The guards every reader shares still apply: an ended offer.
    assert_eq!(
        kinds(&section(&[EARN, "본 이벤트는 종료되었습니다."]), &mega).unwrap_err(),
        "offer_ended"
    );
}

#[test]
fn a_dated_page_older_than_a_year_is_not_read_and_an_undated_one_is_current() {
    let mega = scope(&["메가MGC커피"]);
    let dated = |date: &str| {
        section(&[EARN, SPEND]).replace(
            "<head>",
            &format!("<head><meta property=\"article:published_time\" content=\"{date}T09:00:00+09:00\">"),
        )
    };
    assert_eq!(bootstrap::STALE_AFTER_DAYS, 365);
    assert!(kinds(&section(&[EARN, SPEND]), &mega).is_ok());
    assert!(kinds(&dated("2026-06-01"), &mega).is_ok());
    assert_eq!(
        kinds(&dated("2025-12-01"), &mega).unwrap_err(),
        "stale_page"
    );
    assert_eq!(
        kinds(&dated("2023-03-02"), &mega).unwrap_err(),
        "stale_page"
    );
}

#[test]
fn the_shown_text_is_the_template_of_the_facts_and_passes_the_whole_intake_check() {
    let mega = scope(&["메가MGC커피"]);
    let checked = decide(&section(&[EARN, SPEND]), "https://brand.example/m", &mega).unwrap();
    assert_eq!(checked.title, "메가MGC커피 포인트 0.5% 적립");
    assert_eq!(
        checked.summary,
        "포인트 0.5% 적립 혜택을 받을 수 있습니다. 포인트는 1,000P 이상 보유 시 10P 단위로 사용할 수 있습니다."
    );
    // The facts are the page's own sentences.
    assert!(
        checked.quotes.iter().any(|q| q.contains(EARN)),
        "{:?}",
        checked.quotes
    );
    assert!(
        checked.quotes.iter().any(|q| q.contains(SPEND)),
        "{:?}",
        checked.quotes
    );
    // The rate alone, and the spending unit alone.
    let rate = decide(&section(&[EARN]), "https://brand.example/m", &mega).unwrap();
    assert_eq!(
        (rate.title.as_str(), rate.summary.as_str()),
        (
            "메가MGC커피 포인트 0.5% 적립",
            "포인트 0.5% 적립 혜택을 받을 수 있습니다."
        )
    );
    let unit = decide(
        &section(&["메가MGC커피에서 보유 포인트는 10P 단위로 사용 가능합니다."]),
        "https://brand.example/m",
        &mega,
    )
    .unwrap();
    assert_eq!(
        (unit.title.as_str(), unit.summary.as_str()),
        (
            "메가MGC커피 포인트 10P 단위 사용",
            "포인트는 10P 단위로 사용할 수 있습니다."
        )
    );
}

/// Official pages as served on 2026-12-12. Each is refused by a gate that
/// existed before this kind: the reader adds a kind of offer, never a way
/// around a guard.
#[test]
fn real_official_pages_are_read_and_still_held_to_every_existing_gate() {
    let read = |file: &str, names: &[&str]| {
        let html = std::fs::read_to_string(format!("{PAGES}/{file}")).unwrap();
        let scope = scope(names);
        (
            kinds(&html, &scope),
            decide(&html, "https://brand.example/m", &scope).map(|c| c.title),
        )
    };
    // H.Point's partner table: 현대백화점's own line states 0.1%, and the
    // rows of other partners state 0.1% and 0.2% on lines that name no
    // brand. Whose those are cannot be told from the line, so the page is
    // several offers.
    let (facts, decision) = read(
        "h-point.co.kr_introduce_shopping.html",
        &["H.Point", "현대백화점", "교보문고"],
    );
    assert_eq!(facts.unwrap_err(), "multi_offer_page");
    assert_eq!(decision.unwrap_err(), "reader_a:multi_offer_page");
    // A newsroom article published 2025-03-11, more than a year ago: not
    // read, whatever newer dates its sidebar shows for other articles.
    let (facts, decision) = read("cjnews.cj.net_emart24.html", &["이마트24"]);
    assert_eq!(facts.unwrap_err(), "stale_page");
    assert_eq!(decision.unwrap_err(), "reader_a:stale_page");
    // A brand's own front page states a rate on a line that names no brand
    // of the scope: not read.
    let (facts, _) = read("nenechicken.com_index.html", &["네네치킨"]);
    assert_eq!(facts.unwrap_err(), "no_membership_offer");
}

/// Code review HIGH-1: a range states no one rate, so neither end is read.
#[test]
fn a_range_of_rates_is_not_a_rate() {
    let mega = scope(&["메가MGC커피"]);
    for line in [
        "메가MGC커피 결제 금액의 0.1~0.5% 적립",
        "메가MGC커피 결제 금액의 0.1%~0.5% 적립",
        "메가MGC커피 결제 금액의 0.1 ~ 0.5% 적립",
        "메가MGC커피 결제 금액의 0.1%-0.5% 적립",
        "메가MGC커피 결제 금액의 0.1∼0.5%가 포인트로 적립됩니다.",
        "메가MGC커피 보유 포인트는 10~100P 단위로 사용 가능합니다.",
        "메가MGC커피에서 1,000~5,000P 이상 보유 시 사용 가능합니다.",
    ] {
        assert_eq!(
            kinds(&section(&[line]), &mega).unwrap_err(),
            "no_membership_offer",
            "{line}"
        );
    }
    // A range beside the rate is not the rate's: the rate is still read.
    assert_eq!(
        kinds(
            &section(&["메가MGC커피 만 14~18세 회원도 결제 금액의 0.5% 적립"]),
            &mega
        )
        .unwrap(),
        [("accrual_percent", "\"0.5\"".to_string())]
    );
}

/// Code review HIGH-2: a brand is named by its whole name only, and a line
/// that names any other brand we know is not the scope's brand's alone.
#[test]
fn a_brand_is_named_by_its_whole_name_and_alone() {
    let rate = |who: &str| format!("{who} 결제 금액의 0.1%가 포인트로 적립됩니다.");
    // 이마트24 is another brand: its line is never 이마트's.
    let emart = scope_among(&["이마트"], &["이마트24"]);
    assert_eq!(
        kinds(&section(&[&rate("이마트24 매장에서")]), &emart).unwrap_err(),
        "no_membership_offer"
    );
    assert_eq!(
        kinds(&section(&[&rate("이마트 매장에서")]), &emart).unwrap(),
        [("accrual_percent", "\"0.1\"".to_string())]
    );
    // A Latin name inside a word names no one.
    let cu = scope(&["CU"]);
    for word in [
        "Focus 멤버십",
        "Discussion 회원",
        "customer 등급",
        "SCU 매장",
    ] {
        assert_eq!(
            kinds(&section(&[&rate(word)]), &cu).unwrap_err(),
            "no_membership_offer",
            "{word}"
        );
    }
    for named in ["CU에서", "CU 매장에서", "편의점 CU의"] {
        assert_eq!(
            kinds(&section(&[&rate(named)]), &cu).unwrap(),
            [("accrual_percent", "\"0.1\"".to_string())],
            "{named}"
        );
    }
    // A line that also names a brand outside the scope binds no one.
    let mega = scope_among(&["메가MGC커피"], &["스타벅스", "이마트24"]);
    assert_eq!(
        kinds(&section(&[&rate("메가MGC커피와 스타벅스에서")]), &mega).unwrap_err(),
        "no_membership_offer"
    );
    // Another brand's own line is neither read nor counted against ours.
    assert_eq!(
        kinds(
            &section(&[
                EARN,
                "이마트24 매장에서 결제 금액의 0.1%가 포인트로 적립됩니다."
            ]),
            &mega
        )
        .unwrap(),
        [("accrual_percent", "\"0.5\"".to_string())]
    );
}

/// Code review HIGH-3: the page's declared publication date dates it; a
/// sidebar's dates of other articles never make an old article current.
#[test]
fn a_declared_publication_date_wins_over_dates_in_the_markup() {
    let mega = scope(&["메가MGC커피"]);
    let sidebar = "<aside><ul><li><a href=\"/n/9\">다른 소식</a><div class=\"entry-pop-date\">2026.12.10</div></li></ul><article><time datetime=\"2026-12-09\">2026.12.09</time></article></aside>";
    let body = section(&[EARN, SPEND]).replace("</main>", &format!("{sidebar}</main>"));
    let declared = |head: &str| body.replace("<head>", &format!("<head>{head}"));
    for head in [
        "<meta property=\"article:published_time\" content=\"2025-03-11T10:57:32+09:00\">",
        "<script type=\"application/ld+json\">{\"@type\":\"NewsArticle\",\"datePublished\":\"2025-03-11T10:57:32+09:00\"}</script>",
    ] {
        assert_eq!(
            kinds(&declared(head), &mega).unwrap_err(),
            "stale_page",
            "{head}"
        );
    }
    let byline = body.replace("<section>", "<p>게시일 2025.03.11</p><section>");
    assert_eq!(kinds(&byline, &mega).unwrap_err(), "stale_page");
    // A declared modification still counts: an article kept up to date is current.
    let kept = declared(
        "<meta property=\"article:published_time\" content=\"2025-03-11T10:57:32+09:00\"><meta property=\"article:modified_time\" content=\"2026-11-01T09:00:00+09:00\">",
    );
    assert!(kinds(&kept, &mega).is_ok());
    // A page that declares nothing is dated by its markup, as before.
    assert_eq!(
        bootstrap::page_dates(&body).0,
        vec![
            NaiveDate::from_ymd_opt(2026, 12, 9).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 10).unwrap()
        ]
    );
    let old_markup = body
        .replace("2026.12.10", "2025.01.10")
        .replace("2026-12-09", "2025-01-09");
    assert_eq!(kinds(&old_markup, &mega).unwrap_err(), "stale_page");
}

/// Code review MEDIUM-1: a tier table is several offers even when only one
/// of its lines names the brand, or its other rate sits in a parenthesis.
#[test]
fn rates_on_lines_that_name_no_brand_and_in_parentheses_are_tiers() {
    let mega = scope_among(&["메가MGC커피"], &["이마트24"]);
    for lines in [
        vec![EARN, "우수 회원은 결제 금액의 1% 적립"],
        vec!["메가MGC커피 결제 금액의 0.5% (우수 회원 1%) 적립"],
        vec!["메가MGC커피 결제 금액의 0.5% 적립 (앱 결제 시 1% 적립)"],
    ] {
        assert_eq!(
            kinds(&section(&lines), &mega).unwrap_err(),
            "multi_offer_page",
            "{lines:?}"
        );
    }
    // The same rate said again is one rate.
    assert_eq!(
        kinds(
            &section(&[EARN, "결제 금액의 0.5% 적립 (결제 금액의 0.5%)"]),
            &mega
        )
        .unwrap(),
        [("accrual_percent", "\"0.5\"".to_string())]
    );
}

/// Code review MEDIUM-4: a membership page that states a period is a
/// promotion: a period without its year refuses, and one with a year must
/// pass the article check every dated offer passes.
#[test]
fn a_rate_of_a_period_is_a_promotion_held_to_the_dated_checks() {
    let mega = scope(&["메가MGC커피"]);
    assert_eq!(
        kinds(&section(&[EARN, "행사 기간: 12월 1일 ~ 12월 31일"]), &mega).unwrap_err(),
        "period_without_year"
    );
    let dated = section(&[EARN, "행사 기간: 2026.12.01 ~ 2026.12.31"]);
    assert_eq!(kinds(&dated, &mega).unwrap_err(), "article_undated");
    let published = |date: &str| {
        dated.replace(
            "<head>",
            &format!("<head><meta property=\"article:published_time\" content=\"{date}T09:00:00+09:00\">"),
        )
    };
    assert_eq!(
        kinds(&published("2026-06-01"), &mega).unwrap_err(),
        "article_too_old"
    );
    let offer = extract_offer_scoped(&published("2026-12-01"), today(), &mega).unwrap();
    assert_eq!(offer.end_date, NaiveDate::from_ymd_opt(2026, 12, 31));
}
