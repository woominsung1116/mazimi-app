//! Whether a web page is about one programme: it names it.

/// Words every programme title shares; they say nothing about which one.
const COMMON_TITLE_WORDS: &[&str] = &[
    "청년",
    "지원",
    "사업",
    "지원사업",
    "신청",
    "모집",
    "운영",
    "프로그램",
    "안내",
    "공고",
    "대상",
    "참여자",
    "및",
    "등",
    "위한",
    "사업안내",
    "지원금",
    "서비스",
];

/// Distinctive words of a programme title (year, common words and
/// one-character words removed).
fn distinctive_words(title: &str) -> Vec<String> {
    title
        .split(|c: char| !c.is_alphanumeric())
        .map(|w| w.trim_end_matches('년').to_string())
        .filter(|w| w.chars().count() >= 2 && !w.chars().all(|c| c.is_ascii_digit()))
        .filter(|w| !COMMON_TITLE_WORDS.contains(&w.as_str()))
        .collect()
}

/// The target page names the programme: one of its distinctive words
/// appears in the page title (spaces ignored).
pub fn names_programme(programme: &str, page_title: &str) -> bool {
    let title: String = page_title.chars().filter(|c| !c.is_whitespace()).collect();
    distinctive_words(programme)
        .iter()
        .any(|w| title.contains(w.as_str()))
}

/// The page's own content names the programme: a distinctive word in its
/// title, or every one of them in its text. A site's front page, a list or
/// another programme's notice shares a word at most in passing. `text` is
/// the page's visible text; a page without content names nothing.
pub fn page_names_programme(programme: &str, page_title: &str, text: &str) -> bool {
    if names_programme(programme, page_title) {
        return true;
    }
    let bare = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let text = bare(text);
    let words = distinctive_words(programme);
    if words.is_empty() {
        // "청년 지원 사업": only the whole title says which one.
        let title = bare(programme);
        return !title.is_empty() && text.contains(&title);
    }
    words.iter().all(|w| text.contains(w.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Agency pages 온통청년 programmes link (visited 2026-12-24).
    #[test]
    fn a_page_is_about_a_programme_only_when_it_names_it() {
        let named = |programme, title, text| page_names_programme(programme, title, text);
        assert!(named(
            "청년콘텐츠 우수인재양성",
            "인천청년정책-청년콘텐츠 우수인재양성 | 인천청년포털",
            ""
        ));
        // The title is the site's; the body carries the notice.
        assert!(named(
            "2026년 동구 소상공인 맞춤형 경영컨설팅",
            "전남광주 청년정책 검색",
            "동구 소상공인 맞춤형 경영 컨설팅 지원대상 : 관내 소상공인"
        ));
        assert!(!named(
            "청춘가 청년주거지 운영",
            "의성군 온라인청년플랫폼",
            "공지사항 청년주거단지 안내"
        ));
        assert!(!named("청년 창업자 세무정보 제공", "영세납세자지원단", ""));
        assert!(named("청년 지원 사업", "시청", "2026 청년 지원사업 모집"));
        assert!(!named("청년 지원 사업", "시청", "청년 공간 안내"));
    }
}
