//! Behaviour event aggregation shared by the API (non-member counts) and the
//! worker (member counts rebuilt from raw events), so both fill
//! `behavior_daily_counts` with the same day and dimension.

/// The KST calendar day of `occurred_at`.
pub const DAY_SQL: &str = "(occurred_at AT TIME ZONE 'Asia/Seoul')::date";

/// The one normalized dimension a daily count is split by, from `event_type`
/// and `attrs`: a search's most specific filter (purpose, then category, then
/// provider), an outbound click's link kind, a notification's kind, a
/// benefit result. Empty for every other event.
pub const DIMENSION_SQL: &str = "CASE \
     WHEN event_type IN ('search','search_failed') \
       THEN COALESCE(attrs->>'purpose', attrs->>'category', attrs->>'provider', '') \
     WHEN event_type = 'outbound_click' THEN COALESCE(attrs->>'link_kind', '') \
     WHEN event_type = 'notification_open' THEN COALESCE(attrs->>'kind', '') \
     WHEN event_type = 'benefit_result' THEN COALESCE(attrs->>'result', '') \
     ELSE '' END";

/// Counts below this are shown as "<5" wherever they leave the server.
pub const SMALL_CELL: i64 = 5;

/// Every value a stored dimension can take outside its own list.
pub const OTHER: &str = "other";

/// Push notification kinds the app and worker send (`data.type`).
pub const NOTIFICATION_KINDS: &[&str] = &["program_deadline", "new_match", "custom"];

fn fold(value: &str, mut known: impl Iterator<Item = &'static str>) -> &'static str {
    known.find(|code| *code == value).unwrap_or(OTHER)
}

/// A search's field filter: a field code or `campus`; anything else is
/// `other`. Stored values come only from these lists, so no free text (a
/// search query, a name) can reach a count or a raw event.
pub fn fold_category(value: &str) -> &'static str {
    fold(
        value,
        crate::categories::FIELDS
            .iter()
            .map(|(code, _)| *code)
            .chain(["campus"]),
    )
}

/// A search's provider filter (정책, 장학금, 기업혜택 codes).
pub fn fold_provider(value: &str) -> &'static str {
    fold(
        value,
        crate::categories::PROVIDERS.iter().map(|(code, _)| *code),
    )
}

/// A search's corporate category chip.
pub fn fold_purpose(value: &str) -> &'static str {
    fold(
        value,
        crate::corporate_categories::CATEGORIES
            .iter()
            .map(|(code, _)| *code),
    )
}

/// A notification's kind.
pub fn fold_kind(value: &str) -> &'static str {
    fold(value, NOTIFICATION_KINDS.iter().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_fold_to_their_code_lists() {
        assert_eq!(fold_category("housing"), "housing");
        assert_eq!(fold_category("campus"), "campus");
        assert_eq!(fold_provider("corporate"), "corporate");
        assert_eq!(fold_purpose("food"), "food");
        assert_eq!(fold_kind("program_deadline"), "program_deadline");
        for free in ["kim_minsu", "cheongnyeon_wolse", "Housing", "", "x"] {
            assert_eq!(fold_category(free), OTHER, "{free}");
            assert_eq!(fold_provider(free), OTHER, "{free}");
            assert_eq!(fold_purpose(free), OTHER, "{free}");
            assert_eq!(fold_kind(free), OTHER, "{free}");
        }
    }
}
