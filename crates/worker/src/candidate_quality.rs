//! First-party discovery is a lead, never a reason to keep a promotion
//! current. Publication, monitored holds and application history have their
//! own lifecycles. These rules must not change them.
use chrono::{Datelike, Duration, NaiveDate, Utc};
use regex::Regex;
use std::sync::LazyLock;

/// No retries or date resets just because a seed or search returned the same
/// URL again. Only a successful read of the detail, a new observed offer, or
/// an explicit manual submission may renew it. Keep the canonical key so
/// repeated searches cannot turn an old event into a new one.
pub const LEAD_EVIDENCE_SQL: &str = r#"GREATEST(
    c.discovered_at, c.last_successful_check_at,
    CASE WHEN c.http_status IN (200,304) AND c.content_hash IS NOT NULL THEN c.last_checked_at END,
    CASE WHEN c.discovered_via IN ('manual','user_submission') THEN c.last_discovered_at END,
    (SELECT max(e.last_seen_at) FROM corporate_intake_offers e
     WHERE e.candidate_id=c.id AND e.kind='new_offer' AND e.status='observed')
)"#;

pub fn fresh_lead_sql() -> String {
    format!(
        "({LEAD_EVIDENCE_SQL} >= GREATEST(now() - interval '30 days',
        (SELECT x.last_attempt_at + interval '1 microsecond' FROM corporate_intake_state x
         WHERE x.candidate_id=c.id AND x.last_outcome IN
                ('offer_ended','offer_ended_scan','article_too_old','stale_page'))))"
    )
}

/// Only unconnected review leads age out. Actual published benefits,
/// monitored sources, and maintained partner entry points keep their jobs.
/// The only aliases used here are literals in the worker's own queries.
pub(crate) fn collection_sql(alias: &str) -> String {
    debug_assert!(matches!(alias, "c" | "c3"));
    format!(
        "(c.status <> 'review' OR c.program_id IS NOT NULL OR {fresh}
          OR EXISTS (SELECT 1 FROM program_source_monitors pm WHERE pm.candidate_id=c.id)
          OR EXISTS (SELECT 1 FROM corporate_doors door WHERE door.candidate_id=c.id)
          OR EXISTS (SELECT 1 FROM program_source_holds ph WHERE ph.candidate_id=c.id AND ph.resolved_at IS NULL))", fresh = fresh_lead_sql()
    ).replace("c.", &format!("{alias}."))
}

pub fn today() -> NaiveDate {
    (Utc::now() + Duration::hours(9)).date_naive()
}

static OPENING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:[가-힣a-z0-9]+(?:호점|지점|점|매장)|매장|지점|매장명|신규\s*매장)\s*(?:[!·\-:|]\s*)?(?:신규\s*|그랜드\s*|리뉴얼\s*|재\s*)?(?:오픈|개점|개장|open\b)|(?:신규\s*매장|신규점|신규\s*지점|매장\s*오픈)\s*(?:안내|소식)").expect("branch opening")
});
static VALUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)할인|무료|쿠폰|증정|적립|캐시백|환급|지원금|사은품|특가|[0-9]\s*\+\s*[0-9]|[0-9]\s*%|discount|giveaway|free\b").expect("concrete offer")
});
static SUMMER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^가-힣a-z])(?:썸머|서머|여름|summer)\s*(?:이벤트|행사|세일|페스타|프로모션|시즌|할인|특가|쿠폰|캠페인|페스티벌|방학\s*(?:이벤트|특가|할인)|패스|위크|sale\b|event\b|festival\b|pass\b|$)").expect("summer campaign")
});
static LIVE_TERM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"상시|연중|기간\s*연장|[~～〜]\s*(?:20\d{2}\s*[./년-]\s*)?\d{1,2}\s*[./월-]\s*\d{1,2}|(?:\d{1,2}\s*월\s*)?\d{1,2}\s*일\s*까지|20\d{2}[./-]\d{1,2}[./-]\d{1,2}\s*까지").expect("explicit term")
});

/// For a *new* lead's own title or link caption only. A season alone
/// cannot retire a published programme. A specific current period wins
/// over a campaign name.
pub fn skip_title(title: &str, on: NaiveDate) -> bool {
    let title = title.trim();
    if title.is_empty() {
        return false;
    }
    (OPENING.is_match(title) && !VALUE.is_match(title))
        || crate::corporate_auto::resilience::listing_ended(title, on)
        || (!(5..=9).contains(&on.month()) && SUMMER.is_match(title) && !LIVE_TERM.is_match(title))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_branch_notice_is_not_a_deal_and_season_does_not_override_a_date() {
        let winter = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        for title in [
            "공차 선릉점 오픈",
            "공차 선릉점 신규 오픈 안내",
            "강남역점 그랜드 OPEN!",
            "신규 매장 안내",
            "CGV 썸머",
            "CGV SUMMER SALE",
            "CGV 여름방학 이벤트",
            "공차 무료 쿠폰 이벤트 기간 2026.07.03 ~ 2026.08.31",
            "종료된 이벤트입니다",
        ] {
            assert!(skip_title(title, winter), "{title}");
        }
        for title in [
            "공차 선릉점 오픈 기념 1+1",
            "선릉점 오픈 기념 20% 할인",
            "매장 방문 시 무료 쿠폰",
            "오픈소스 개발자 지원",
            "서머너즈 워",
            "여름학기 장학금 신청 안내",
            "CGV 썸머 할인 2026.08.01 ~ 2026.12.31",
            "토익 준비 무료 강좌 2026.12.20까지",
            "기사시험 접수 준비",
        ] {
            assert!(!skip_title(title, winter), "{title}");
        }
        assert!(!skip_title(
            "CGV 썸머 이벤트",
            NaiveDate::from_ymd_opt(2026, 7, 1).unwrap()
        ));
    }
}
