//! Approved official external information services (금융 콘텐츠 운영 E안
//! §2.4). The assistant's external info card and a withheld saved row link
//! only to an entry of [`APPROVED`]: the model, the planner and stored data
//! never supply the URL. An entry carries no eligibility, save, application
//! or deadline state: it points to another service, it is not a benefit.
//!
//! A new service is one more constant here (https, its own host) and one
//! more line in [`APPROVED`]; the tests check both.

use serde::{Deserialize, Serialize};

/// One approved official page, with the card's fixed copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ExternalInfo {
    /// Stable id the app may key on.
    pub key: &'static str,
    /// Top label ("외부 금융정보 서비스").
    pub category_label: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// The institution that runs the page.
    pub institution: &'static str,
    /// The page's own name, on a withheld saved row's button.
    pub button_label: &'static str,
    /// The 비서 card's button (마지미 UI 검토안 19).
    pub assistant_button: &'static str,
    /// The page's general entry; never a product page, never with the
    /// user's profile or search terms.
    pub url: &'static str,
}

/// 금융감독원 금융상품 한눈에: general bank deposit and savings information.
pub const FSS_FINLIFE: ExternalInfo = ExternalInfo {
    key: "fss_finlife",
    category_label: "외부 금융정보 서비스",
    title: "예·적금 상품 비교",
    description: "금리와 가입 조건을 비교할 수 있어요.",
    institution: "금융감독원",
    button_label: "금융상품 한눈에",
    assistant_button: "비교 사이트 열기",
    url: "https://finlife.fss.or.kr/",
};

/// The answer above the card when a product question lists no internal
/// benefit: the card is the answer (마지미 UI 검토안 19).
pub const PRODUCT_ANSWER: &str = "예·적금 금리와 가입 조건은 아래에서 비교할 수 있어요.";

/// Public practice material. No claim about a user's test, price or award.
pub const ETS_TOEIC_SAMPLE: ExternalInfo = ExternalInfo {
    key: "ets_toeic_sample",
    category_label: "공식 학습 자료",
    title: "토익 듣기·읽기 샘플 문제",
    description: "교재를 사기 전에 ETS에서 공개한 샘플 문제로 취약한 유형을 확인해 보세요.",
    institution: "ETS",
    button_label: "ETS 토익 샘플 문제",
    assistant_button: "샘플 문제 열기 (PDF)",
    url: "https://www.ets.org/pdfs/toeic/toeic-listening-reading-sample-test.pdf",
};

/// Every page a card may open.
pub const APPROVED: &[ExternalInfo] = &[FSS_FINLIFE, ETS_TOEIC_SAMPLE];

/// The approved page with this key.
pub fn by_key(key: &str) -> Option<&'static ExternalInfo> {
    APPROVED.iter().find(|info| info.key == key)
}

/// A card as the server sends it: one approved page, serialized in full.
/// Read back (a stored assistant run) by its key only, so a stored row can
/// never carry another URL, and a key no longer approved is dropped
/// ([`approved_cards`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ApprovedCard(pub &'static ExternalInfo);

impl Serialize for ApprovedCard {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

/// `deserialize_with` for a list of [`ApprovedCard`]: each entry's `key`
/// looked up in [`APPROVED`]; every other field is ignored.
pub fn approved_cards<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ApprovedCard>, D::Error> {
    #[derive(serde::Deserialize)]
    struct Key {
        key: String,
    }
    let keys = Vec::<Key>::deserialize(deserializer)?;
    Ok(keys
        .iter()
        .filter_map(|k| by_key(&k.key))
        .map(ApprovedCard)
        .collect())
}

/// The one grey line under an external card shown without any internal
/// benefit (E안 §2.5), chosen by the actual reason. Only these four texts
/// exist; nothing is generated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalNote {
    /// The question asks for a general financial product.
    NotRecommended,
    /// The search ran and found no related benefit.
    NoneRelated,
    /// Related benefits exist, none can be applied for now.
    NoneOpen,
    /// The assistant could not check (no search ran, or it failed).
    OfficialOnly,
}

impl ExternalNote {
    pub const ALL: [Self; 4] = [
        Self::NotRecommended,
        Self::NoneRelated,
        Self::NoneOpen,
        Self::OfficialOnly,
    ];

    /// The stable key, for a stored note.
    pub fn key(self) -> &'static str {
        match self {
            Self::NotRecommended => "not_recommended",
            Self::NoneRelated => "none_related",
            Self::NoneOpen => "none_open",
            Self::OfficialOnly => "official_only",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Self::NotRecommended => "※ 금융 관련 규정상 특정 예·적금 상품을 추천하기 어려워요.",
            Self::NoneRelated => "※ 현재 확인된 관련 혜택이 없어요.",
            Self::NoneOpen => "※ 현재 신청 가능한 관련 혜택이 없어요.",
            Self::OfficialOnly => "※ 정확한 안내를 위해 공식 정보 페이지로 연결해 드려요.",
        }
    }
}

/// A note is sent as its text; a stored run keeps its key
/// ([`ExternalNote::key`], written by the API's store) and reads it back
/// through [`stored_note`], so the text shown is always today's.
impl Serialize for ExternalNote {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.text())
    }
}

/// Reads a stored note by key (or by a current text); anything else is
/// `None`, so an odd stored value never fails the whole stored run.
pub fn stored_note<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ExternalNote>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    let read = |s: &str| {
        ExternalNote::ALL
            .into_iter()
            .find(|n| n.key() == s || n.text() == s)
    };
    Ok(match value {
        Some(serde_json::Value::String(s)) => read(&s),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every approved page is a plain https URL on its own public host: no
    /// credentials, port, query or fragment that could carry user data.
    #[test]
    fn approved_pages_are_plain_https() {
        let mut keys = std::collections::HashSet::new();
        for info in APPROVED {
            assert!(keys.insert(info.key), "duplicate key {}", info.key);
            let url = url::Url::parse(info.url).unwrap();
            assert_eq!(url.scheme(), "https", "{}", info.url);
            assert!(url.username().is_empty() && url.password().is_none());
            assert!(url.port().is_none() && url.query().is_none() && url.fragment().is_none());
            let host = url.host_str().unwrap();
            assert!(host.contains('.') && host.parse::<std::net::IpAddr>().is_err());
            for text in [
                info.category_label,
                info.title,
                info.description,
                info.institution,
                info.button_label,
                info.assistant_button,
            ] {
                assert!(!text.trim().is_empty());
            }
        }
        assert_eq!(FSS_FINLIFE.url, "https://finlife.fss.or.kr/");
    }

    /// A stored card is read back by key: its stored URL is never used, and
    /// an unknown key is dropped.
    #[test]
    fn a_stored_card_is_read_back_from_the_allowlist() {
        #[derive(serde::Deserialize)]
        struct Holder {
            #[serde(deserialize_with = "approved_cards")]
            cards: Vec<ApprovedCard>,
        }
        let stored = serde_json::json!({"cards": [
            {"key": "fss_finlife", "url": "https://evil.example/"},
            {"key": "unknown", "url": "https://evil.example/"}
        ]});
        let read: Holder = serde_json::from_value(stored).unwrap();
        assert_eq!(read.cards, vec![ApprovedCard(&FSS_FINLIFE)]);
        let sent = serde_json::to_value(read.cards[0]).unwrap();
        assert_eq!(sent["url"], "https://finlife.fss.or.kr/");
        assert_eq!(sent["button_label"], "금융상품 한눈에");
        assert_eq!(sent["assistant_button"], "비교 사이트 열기");
    }

    #[test]
    fn the_notes_are_the_four_decided_texts() {
        assert_eq!(
            [
                ExternalNote::NotRecommended,
                ExternalNote::NoneRelated,
                ExternalNote::NoneOpen,
                ExternalNote::OfficialOnly
            ]
            .map(ExternalNote::text),
            [
                "※ 금융 관련 규정상 특정 예·적금 상품을 추천하기 어려워요.",
                "※ 현재 확인된 관련 혜택이 없어요.",
                "※ 현재 신청 가능한 관련 혜택이 없어요.",
                "※ 정확한 안내를 위해 공식 정보 페이지로 연결해 드려요.",
            ]
        );
    }
}
