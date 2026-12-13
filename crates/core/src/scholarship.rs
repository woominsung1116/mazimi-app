//! Explicit, round-scoped corrections for the scholarship feed. Never use a
//! previous intake's notice or assume the foundation's deadline is the student's.
pub mod education;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    pub label: String,
    pub url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Round {
    provider: String,
    title: String,
    start: String,
    end: String,
    applicant_until: Option<DateTime<Utc>>,
    pub period: String,
    pub method: String,
    pub notes: Vec<String>,
    pub notices: Vec<Notice>,
}

impl Round {
    pub fn limit(&self, end: Option<DateTime<Utc>>) -> Option<DateTime<Utc>> {
        end.into_iter().chain(self.applicant_until).min()
    }
}

static ROUNDS: LazyLock<Vec<Round>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("scholarship_rounds.json"))
        .expect("reviewed scholarship rounds")
});

pub fn reviewed_round(p: &Value) -> Option<&'static Round> {
    ROUNDS.iter().find(|r| {
        p["운영기관명"] == r.provider
            && p["상품명"] == r.title
            && p["모집시작일"] == r.start
            && p["모집종료일"] == r.end
    })
}

pub fn for_program(p: &crate::models::Program) -> Option<&'static Round> {
    if p.source_type != "scholarship" || p.program_type != "scholarship" {
        return None;
    }
    reviewed_round(p.raw_payload.as_ref()?)
        .filter(|r| p.provider_name.as_deref() == Some(r.provider.as_str()) && p.title == r.title)
}

/// This intake has a conflicting monetary unit. Never guess the corrected amount.
pub fn suspect_amount(p: &crate::models::Program, line: &str) -> bool {
    p.source_type == "scholarship"
        && p.title == "남원의 별 특별장학생"
        && p.provider_name.as_deref() == Some("춘향장학재단")
        && line.contains("400백만원")
}

pub fn screening(raw: &Value) -> Option<String> {
    let s = raw["선발방법 상세내용"].as_str()?.trim();
    (!matches!(
        s.trim_start_matches(['○', '※', ' ']),
        "" | "-"
            | "해당없음"
            | "해당 없음"
            | "없음"
            | "기관확인필요"
            | "자세한 사항은 홈페이지 참고"
            | "자세한 사항은 첨부파일 또는 홈페이지 참고"
    ))
    .then(|| s.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounds_match_only_the_reviewed_intake_and_never_extend_a_deadline() {
        for r in ROUNDS.iter() {
            let mut p = serde_json::json!({"운영기관명": r.provider,"상품명": r.title,"모집시작일":r.start,"모집종료일":r.end});
            assert!(std::ptr::eq(reviewed_round(&p).unwrap(), r));
            assert!(!r.notices.is_empty());
            for n in &r.notices {
                assert!(crate::source_policy::canonicalize_public_https_url(&n.url).is_ok());
            }
            let earlier = "2026-09-08T15:00:00Z".parse().unwrap();
            assert_eq!(r.limit(Some(earlier)), Some(earlier));
            p["모집종료일"] = "2027-12-14".into();
            assert!(reviewed_round(&p).is_none());
        }
    }
}
