//! Passage index of one programme, built on the fly from the stored record:
//! the official text columns, whitelisted raw source fields, operator-approved
//! A-09 quotes and two record lines (registered window and amounts).
//!
//! Computed per request rather than stored: a programme's text is bounded
//! (each field is cut at [`MAX_FIELD_CHARS`]), splitting and scoring take
//! microseconds, and a stored index would need invalidation on every
//! collection run. Ids are `<field>.<n>` (`summary.0`, `raw.sprtTrgtCn.1`,
//! `record.window`), stable while the field text is unchanged.
use super::text;
use crate::assistant_provider::Topic;
use crate::services::evidence::text_label;
use chrono::{DateTime, Utc};
use mazimi_core::models::{CheckEvidence, EvidenceCheck, EvidenceKind, Program};
use serde::Serialize;
use serde_json::Value;

const MAX_FIELD_CHARS: usize = 2_000;
const MAX_PASSAGE_CHARS: usize = 300;
const LONG_SENTENCE_CHARS: usize = 160;
const CLAUSE_TARGET_CHARS: usize = 120;
const MAX_PASSAGES: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PassageSection {
    Summary,
    Benefit,
    Conditions,
    Method,
    Documents,
    Screening,
    Period,
    Other,
}

impl PassageSection {
    /// The assistant topic a passage of this section answers.
    pub fn topic(self) -> Option<Topic> {
        match self {
            Self::Summary | Self::Benefit => Some(Topic::Summary),
            Self::Conditions => Some(Topic::Eligibility),
            Self::Method | Self::Screening => Some(Topic::Steps),
            Self::Documents => Some(Topic::Documents),
            Self::Period => Some(Topic::Deadline),
            Self::Other => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PassageKind {
    /// A sentence of the stored notice text, verbatim (contacts masked).
    OfficialText,
    /// An operator-approved A-09 quote not already contained in the text.
    ApprovedQuote,
    /// A registered column (window, amount) formatted as one line.
    Record,
}

/// Char offsets (Unicode scalar values, not UTF-16 units) into `text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Highlight {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Passage {
    pub id: String,
    pub text: String,
    pub highlights: Vec<Highlight>,
    pub section: PassageSection,
    pub kind: PassageKind,
    pub source_label: String,
    /// The passage is a collected public notice's own text (its label says
    /// 공고 원문); false for a row in our own words and for a record.
    pub original: bool,
    pub captured_at: Option<DateTime<Utc>>,
    /// Set when an operator approved a quote inside this passage.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<DateTime<Utc>>,
}

/// Raw upstream text fields worth quoting, in index order. Other raw keys
/// (codes, URLs, contacts, counters, unknown new fields) are not quoted:
/// an explicit whitelist keeps provenance-only payload out of answers.
const RAW_FIELDS: &[(&str, PassageSection, &str)] = &[
    // 온통청년
    ("plcyExplnCn", PassageSection::Summary, "정책 설명"),
    ("plcySprtCn", PassageSection::Benefit, "지원 내용"),
    ("sprtTrgtCn", PassageSection::Conditions, "지원 대상"),
    (
        "addAplyQlfcCndCn",
        PassageSection::Conditions,
        "추가 신청 자격",
    ),
    (
        "ptcpPrpTrgtCn",
        PassageSection::Conditions,
        "참여 제한 대상",
    ),
    ("earnEtcCn", PassageSection::Conditions, "소득 조건"),
    ("plcyAplyMthdCn", PassageSection::Method, "신청방법"),
    ("sbmsnDcmntCn", PassageSection::Documents, "제출서류"),
    ("srngMthdCn", PassageSection::Screening, "심사방법"),
    ("aplyYmd", PassageSection::Period, "신청 기간"),
    ("etcMttrCn", PassageSection::Other, "기타 사항"),
    // 정부24
    ("서비스목적요약", PassageSection::Summary, "서비스 목적"),
    ("지원대상", PassageSection::Conditions, "지원 대상"),
    ("선정기준", PassageSection::Conditions, "선정 기준"),
    ("지원내용", PassageSection::Benefit, "지원 내용"),
    ("지원유형", PassageSection::Benefit, "지원 유형"),
    ("신청방법", PassageSection::Method, "신청방법"),
    ("신청기한", PassageSection::Period, "신청 기한"),
    ("구비서류", PassageSection::Documents, "제출서류"),
    // 한국사회보장정보원 복지서비스
    ("servDgst", PassageSection::Summary, "서비스 요약"),
    ("sprtCycNm", PassageSection::Benefit, "지원 주기"),
    ("srvPvsnNm", PassageSection::Benefit, "제공 유형"),
    ("aplyMtdNm", PassageSection::Method, "신청방법"),
];

fn bounded(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= MAX_PASSAGE_CHARS {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(MAX_PASSAGE_CHARS).collect();
    cut.push('…');
    cut
}

fn is_bullet(c: char) -> bool {
    matches!(
        c,
        '○' | '●' | '◦' | '•' | '▪' | '■' | '□' | '◇' | '◆' | '※' | '▶' | '►'
    ) || ('\u{2460}'..='\u{2473}').contains(&c)
}

fn content_chars(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// Split long sentences at `, ` / `; ` into clauses of about
/// [`CLAUSE_TARGET_CHARS`].
fn clauses(sentence: &str) -> Vec<String> {
    if sentence.chars().count() <= LONG_SENTENCE_CHARS {
        return vec![sentence.to_owned()];
    }
    let mut out = Vec::new();
    let mut current = String::new();
    let mut rest = sentence;
    while let Some(at) = rest.find([',', ';']) {
        let (head, tail) = rest.split_at(at + 1);
        current.push_str(head);
        rest = tail;
        if current.chars().count() >= CLAUSE_TARGET_CHARS {
            out.push(current.trim().to_owned());
            current.clear();
        }
    }
    current.push_str(rest);
    if !current.trim().is_empty() {
        out.push(current.trim().to_owned());
    }
    out
}

/// Sentences of a field: one per line, then at sentence enders (`.`, `!`,
/// `?` followed by a space or the end; `2026.10.01` stays whole) and before
/// bullet marks. Long sentences become clauses.
pub(crate) fn split_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    for line in normalized.lines() {
        let line = line.trim().trim_start_matches(['-', '*']).trim();
        let chars: Vec<char> = line.chars().collect();
        let mut current = String::new();
        for (i, &c) in chars.iter().enumerate() {
            if is_bullet(c) && !current.trim().is_empty() {
                sentences.push(std::mem::take(&mut current));
            }
            if is_bullet(c) {
                continue;
            }
            current.push(c);
            if super::text::ends_sentence(&chars, i) {
                sentences.push(std::mem::take(&mut current));
            }
        }
        if !current.trim().is_empty() {
            sentences.push(current);
        }
    }
    sentences
        .iter()
        .map(|s| mazimi_core::display_text::without_symbols(s).trim_end())
        .flat_map(clauses)
        .filter(|s| content_chars(s) >= 2)
        .collect()
}

struct Builder<'a> {
    program: &'a Program,
    passages: Vec<Passage>,
    /// Fields taken so far, each with the topic it answers.
    seen_fields: Vec<(Option<Topic>, String)>,
    /// Different sentences taken so far, at most [`MAX_PASSAGES`].
    sentences: usize,
}

impl Builder<'_> {
    fn field(&mut self, key: &str, section: PassageSection, label: &str, value: Option<&str>) {
        let Some(value) = value
            .map(|v| mazimi_worker::enrichment::redact_bounded(v, MAX_FIELD_CHARS))
            .filter(|v| !v.trim().is_empty())
        else {
            return;
        };
        let normalized = (section.topic(), text::compact(&value).0);
        if self.seen_fields.contains(&normalized) {
            return;
        }
        self.seen_fields.push(normalized);
        let source_label = text_label(self.program, Some(label));
        for (n, sentence) in split_sentences(&value).into_iter().enumerate() {
            self.push(Passage {
                id: format!("{key}.{n}"),
                text: bounded(&sentence),
                highlights: Vec::new(),
                section,
                kind: PassageKind::OfficialText,
                source_label: source_label.clone(),
                original: crate::services::evidence::is_original(self.program),
                captured_at: self.program.last_synced_at,
                approved_at: None,
            });
        }
    }

    /// The detail page's 신청 방법, one passage per line or step
    /// ([`crate::services::application_procedure::derive`]). The contact and
    /// office are the institution's own public ones, as that page shows
    /// them, so they are not masked.
    fn procedure(&mut self, program: &Program) {
        let policy =
            crate::services::application_policy::with_resources(program, Default::default());
        let procedure = crate::services::application_procedure::derive(program, &policy);
        let mut lines = procedure.text_lines();
        // Steps in order are one route: a step alone does not say how to get
        // there. As many as fit share a passage.
        let route = procedure.ordered && procedure.steps.len() > 1;
        if route {
            let steps = lines.split_off(lines.len() - procedure.steps.len());
            let mut joined: Vec<(String, &'static str)> = Vec::new();
            for (step, source) in steps {
                match joined.last_mut() {
                    Some((text, from))
                        if *from == source
                            && text.chars().count() + step.chars().count() + 3
                                <= MAX_PASSAGE_CHARS =>
                    {
                        text.push_str(" → ");
                        text.push_str(&step);
                    }
                    _ => joined.push((step, source)),
                }
            }
            lines.extend(joined);
        }
        let mut n = 0;
        for (line, source) in lines {
            let label = match source {
                "전화문의" | "rprsCtadr" => "문의처",
                "접수기관" | "접수기관명" => "접수기관",
                "온라인신청사이트URL" | "aplyUrlAddr" | "destination" => "신청 사이트",
                "screening_method" | "srngMthdCn" => "심사방법",
                _ => "신청방법",
            };
            let masked;
            let line = if label == "신청방법" || label == "심사방법" {
                masked = mazimi_worker::enrichment::redact_bounded(&line, MAX_FIELD_CHARS);
                &masked
            } else {
                &line
            };
            // A route or a "label: value" line reads whole; prose by sentence.
            let whole = label != "신청방법" || route || line.contains(": ");
            let parts = if whole && line.chars().count() <= MAX_PASSAGE_CHARS {
                vec![line.clone()]
            } else {
                split_sentences(line)
            };
            for text in parts {
                self.push(Passage {
                    id: format!("method.{n}"),
                    text: bounded(&text),
                    highlights: Vec::new(),
                    section: PassageSection::Method,
                    kind: PassageKind::OfficialText,
                    source_label: text_label(self.program, Some(label)),
                    original: crate::services::evidence::is_original(self.program),
                    captured_at: self.program.last_synced_at,
                    approved_at: None,
                });
                n += 1;
            }
        }
    }

    /// A sentence that a second field repeats is kept once for each topic, so
    /// that no topic loses its answer to another one. An answer quotes it once
    /// ([`super::retrieval::retrieve`]).
    fn push(&mut self, passage: Passage) {
        let key = text::compact(&passage.text).0;
        let mut repeated = false;
        for kept in &self.passages {
            if text::compact(&kept.text).0 == key {
                if kept.section.topic() == passage.section.topic() {
                    return;
                }
                repeated = true;
            }
        }
        // A repeat takes no other sentence's place.
        if !repeated {
            if self.sentences >= MAX_PASSAGES {
                return;
            }
            self.sentences += 1;
        }
        self.passages.push(passage);
    }
}

fn check_key(check: EvidenceCheck) -> (&'static str, PassageSection) {
    match check {
        EvidenceCheck::Age => ("age", PassageSection::Conditions),
        EvidenceCheck::Region => ("region", PassageSection::Conditions),
        EvidenceCheck::Enrollment => ("enrollment", PassageSection::Conditions),
        EvidenceCheck::HardRule => ("hard_rule", PassageSection::Conditions),
        EvidenceCheck::ApplicationWindow => ("application_window", PassageSection::Period),
        EvidenceCheck::Documents => ("documents", PassageSection::Documents),
    }
}

fn kst(at: DateTime<Utc>) -> String {
    at.with_timezone(&chrono::FixedOffset::east_opt(9 * 3600).expect("KST offset"))
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

/// "1,234,567".
pub(crate) fn grouped(amount: u64) -> String {
    let digits = amount.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn won(amount: i32) -> String {
    let sign = if amount < 0 { "-" } else { "" };
    format!("{sign}{}원", grouped(amount.unsigned_abs().into()))
}

fn records(program: &Program) -> Vec<Passage> {
    let record = |id: &str, section, label: &str, text: String| Passage {
        id: id.to_owned(),
        text,
        highlights: Vec::new(),
        section,
        kind: PassageKind::Record,
        source_label: format!("마지미 등록 정보 · {label}"),
        original: false,
        captured_at: Some(program.updated_at),
        approved_at: None,
    };
    let mut out = Vec::new();
    let window = match (program.application_start_at, program.effective_deadline()) {
        (Some(start), Some(end)) => Some(format!(
            "등록된 신청 기간: {} ~ {} (한국 시간)",
            kst(start),
            kst(end)
        )),
        (None, Some(end)) => Some(format!("등록된 신청 마감: {} (한국 시간)", kst(end))),
        (Some(start), None) => Some(format!("등록된 신청 시작: {} (한국 시간)", kst(start))),
        (None, None) => None,
    };
    if let Some(text) = window {
        out.push(record(
            "record.window",
            PassageSection::Period,
            "신청 기간",
            text,
        ));
    }
    // Each amount keeps its own period; they are never added up. A corporate
    // offer's amounts are no support money (pays_support).
    let paid = mazimi_core::pays_support(&program.program_type);
    let amounts: Vec<String> = [
        program
            .benefit_amount_monthly
            .map(|n| format!("월 {}", won(n))),
        program
            .benefit_amount_semester
            .map(|n| format!("학기당 {}", won(n))),
        program
            .benefit_amount_once
            .map(|n| format!("1회 {}", won(n))),
    ]
    .into_iter()
    .flatten()
    .filter(|_| paid)
    .collect();
    if !amounts.is_empty() {
        out.push(record(
            "record.amount",
            PassageSection::Benefit,
            "지원 금액",
            format!("등록된 지원 금액: {}", amounts.join(" · ")),
        ));
    }
    out
}

/// Every passage of a programme, in index order. `evidence` is the
/// programme's citation set from `services::evidence::load`.
pub fn build(program: &Program, evidence: &[CheckEvidence]) -> Vec<Passage> {
    let mut builder = Builder {
        program,
        passages: Vec::new(),
        seen_fields: Vec::new(),
        sentences: 0,
    };
    builder.field(
        "summary",
        PassageSection::Summary,
        "요약",
        program.summary.as_deref(),
    );
    let conditions = program
        .normalized_payload
        .as_ref()
        .and_then(|p| p.get("conditions"))
        .and_then(Value::as_str);
    builder.field(
        "conditions",
        PassageSection::Conditions,
        "지원 조건",
        conditions,
    );
    builder.procedure(program);
    // A lone "해당없음" is an unfilled box, not an answer about documents.
    let filled = |text: &&str| !mazimi_core::documents::states_none(Some(text));
    builder.field(
        "documents",
        PassageSection::Documents,
        "제출서류",
        program.submission_documents.as_deref().filter(filled),
    );
    builder.field(
        "screening",
        PassageSection::Screening,
        "심사방법",
        program.screening_method.as_deref(),
    );
    if let Some(raw) = program.raw_payload.as_ref().filter(|r| r.is_object()) {
        for (key, section, label) in RAW_FIELDS {
            // The procedure passages above, or its channel codes.
            if *section == PassageSection::Method {
                continue;
            }
            let value = raw[*key].as_str().map(str::trim).filter(|v| {
                !v.starts_with("http://")
                    && !v.starts_with("https://")
                    && content_chars(v) >= 2
                    && (*section != PassageSection::Documents || filled(v))
            });
            builder.field(&format!("raw.{key}"), *section, label, value);
        }
        // 복지로 중앙: the target and selection texts the detail page shows.
        for (key, label) in [("tgtrDtlCn", "지원 대상"), ("slctCritCn", "선정 기준")] {
            builder.field(
                &format!("raw.{key}"),
                PassageSection::Conditions,
                label,
                raw["detail"][key].as_str(),
            );
        }
    }
    let mut approved_counts = std::collections::HashMap::new();
    for cited in evidence {
        let item = &cited.evidence;
        let (EvidenceKind::AiExtractedApproved, Some(quote)) = (item.kind, item.quote.as_deref())
        else {
            continue;
        };
        let needle = text::compact(quote.trim_end_matches('…')).0;
        if needle.is_empty() {
            continue;
        }
        let mut quoted = false;
        for existing in &mut builder.passages {
            if text::compact(&existing.text).0.contains(&needle) {
                existing.approved_at = existing.approved_at.or(item.approved_at);
                quoted = true;
            }
        }
        if quoted {
            continue;
        }
        let (key, section) = check_key(cited.check);
        let n = approved_counts.entry(key).or_insert(0usize);
        builder.push(Passage {
            id: format!("approved.{key}.{n}"),
            text: bounded(quote),
            highlights: Vec::new(),
            section,
            kind: PassageKind::ApprovedQuote,
            source_label: item.source_label.clone(),
            original: crate::services::evidence::is_original(program),
            captured_at: item.captured_at,
            approved_at: item.approved_at,
        });
        *n += 1;
    }
    for record in records(program) {
        builder.push(record);
    }
    builder.passages
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use mazimi_core::models::Evidence;
    use serde_json::json;

    pub(crate) fn program(fields: Value) -> Program {
        let mut base = json!({
            "id": uuid::Uuid::nil(), "program_type": "policy", "source_type": "youth_center",
            "source_id": "R1", "title": "부산 청년 월세 지원", "summary": null, "provider_name": null,
            "official_url": "https://www.youthcenter.go.kr/x", "program_status": "active",
            "application_start_at": null, "application_end_at": null,
            "benefit_amount_monthly": null, "benefit_amount_semester": null,
            "benefit_amount_once": null, "region_scope": null, "school_scope": null,
            "tags": null, "raw_payload": null, "normalized_payload": null, "min_age": null, "max_age": null,
            "regions": null, "deadline_at": null, "benefit_valid_until": null, "is_active": true,
            "last_synced_at": "2026-10-01T00:00:00Z", "created_at": "2026-09-01T00:00:00Z",
            "updated_at": "2026-10-02T00:00:00Z", "company_name": null, "company_logo_url": null,
            "benefit_category": null, "provider_kind": null, "application_steps": null,
            "application_method": null, "submission_documents": null, "screening_method": null
        });
        for (key, value) in fields.as_object().unwrap() {
            base[key] = value.clone();
        }
        serde_json::from_value(base).unwrap()
    }

    #[test]
    fn sentences_split_at_enders_bullets_and_lines_but_not_dates() {
        let text = "부산 거주 청년. 신청기간: 2026.10.01 ~ 2027.12.31\n○ 무주택자 ○ 소득 8분위 이하\n- 신분증";
        assert_eq!(
            split_sentences(text),
            [
                "부산 거주 청년.",
                "신청기간: 2026.10.01 ~ 2027.12.31",
                "무주택자",
                "소득 8분위 이하",
                "신분증"
            ]
        );
        assert_eq!(
            split_sentences("ㅁ대상: 청년\nㅇ (월세) 1억원 이하"),
            ["대상: 청년", "(월세) 1억원 이하"]
        );
        let long = format!(
            "{}, {}, {}",
            "가".repeat(100),
            "나".repeat(100),
            "다".repeat(30)
        );
        let parts = split_sentences(&long);
        assert_eq!(parts.len(), 2, "{parts:?}");
        assert!(parts.iter().all(|p| p.chars().count() <= 240));
    }

    /// 8cc58d1a (장기간부 도약적금), the whole texts: the conditions repeat what
    /// the support text says, so a question about them found no condition.
    #[test]
    fn a_repeated_sentence_stays_in_each_topic() {
        let support = "ㅇ가입대상 : 관련법령 시행(26.2.3) 이후 중·장기복무 확정/선발자부터 가입가능\n(가입 적용 특례) 25.12.1일 이후 장기복무 선발(임명)된 자부터 가입 가능\n 1. 임관시 중·장기복무 확정자(장교, 부사관)\n   - 임관 시 최소 6~10년 의무복무 확정자[단, 군가산복무지원금(군 장학금) 수령자 제외]\n단기복무로 임관하는 3사관학교, 간호사관학교 졸업자가 장기복무에 선발되더라도 26년 1월 1일 이후 임관자부터 가입대상으로 적용함 (3사관학교 및 간호사관학교의 경우 장기복무선발을 기준으로 가입자격이 부여되지 않고 , 임관과 동시에 졸업생 전원에게 가입자격을 부여함)\n항공과학고등학교 졸업 후 임관한 부사관, 임관시 장기복무 부사관으로 선발되어 임관한 부사관\n  2. 단기복무자 중 장기복무선발자(장교, 부사관)\n   - 군 가산복무지원금 수령자도 장기복무 선발 시 가입 가능\nㅇ 가입 기간 및 가입 가능 기한 : 36 개월\n   - 장기복무 명령 발령 해당 일부터 다음 월의(12일)까지만 가입 가능\n      ex) 26. 3. 1. 임관자는 26. 3. 1.~ 12. / 26. 4. 1. ~ 12. 가입가능\nㅇ 가입한도 :  1인 1계좌, 최소 10만원 ~ 월 최대 30만원(1만원 단위 납입 가능)\nㅇ 가입혜택 : 기본금리 5.5% 과세 (은행 및 군인공제회 우대금리 별도) + 재정지원금(원금의 100% 지원)\n   - 매월 개인 적금계정으로 본인 납입금의 100% 매칭한 재정지원금이 적립되며,적립된 재정지원금에서 발생하는 이자를 포함하여 만기 시 개인에게 지급";
        let conditions = "* 가입대상 : 관련법령 시행(26.2.3) 이후 중·장기복무 확정/선발자부터 가입가능\n(가입 적용 특례) 25.12.1일 이후 장기복무 선발(임명)된 자부터 가입 가능\n ① 임관시 중·장기복무 확정자(장교, 부사관)\n임관 시 최소 6~10년 의무복무 확정자[단, 군가산복무지원금(군 장학금) 수령자 제외]\n단기복무로 임관하는 3사관학교, 간호사관학교 졸업자가 장기복무에 선발되더라도 26년 1월 1일 이후 임관자부터 가입대상으로 적용함 (3사관학교 및 간호사관학교의 경우 장기복무선발을 기준으로 가입자격이 부여되지 않고 , 임관과 동시에 졸업생 전원에게 가입자격을 부여함)\n항공과학고등학교 졸업 후 임관한 부사관, 임관시 장기복무 부사관으로 선발되어 임관한 부사관\n ② 단기복무자 중 장기복무선발자(장교, 부사관)\n군 가산복무지원금 수령자도 장기복무 선발 시 가입 가능";
        let p = program(json!({
            "summary": support,
            "raw_payload": {"plcySprtCn": support, "addAplyQlfcCndCn": conditions},
        }));
        let all = build(&p, &[]);
        let of = |topic| -> Vec<&str> {
            all.iter()
                .filter(|p| p.section.topic() == Some(topic))
                .map(|p| p.text.as_str())
                .collect()
        };
        let who = "임관시 중·장기복무 확정자(장교, 부사관)";
        for topic in [Topic::Summary, Topic::Eligibility] {
            assert_eq!(of(topic).iter().filter(|t| **t == who).count(), 1);
        }
        // An answer quotes the sentence once, as the topic asked for.
        let question = "장교 부사관 확정자 자격이 어떻게 돼?";
        let found = super::super::retrieval::retrieve(question, &[Topic::Eligibility], &all);
        let quoted: Vec<&Passage> = found.ranked.iter().map(|r| &all[r.index]).collect();
        assert_eq!(quoted.iter().filter(|p| p.text == who).count(), 1);
        assert_eq!(quoted[0].section, PassageSection::Conditions);
    }

    #[test]
    fn a_corporate_offer_has_no_support_amount_passage() {
        let p = program(json!({
            "program_type": "corporate_benefit",
            "summary": "대학생 인증 시 매월 5,000원 할인 쿠폰을 드립니다.",
            "benefit_amount_monthly": 5000
        }));
        assert!(build(&p, &[]).iter().all(|p| p.id != "record.amount"));
    }

    #[test]
    fn passages_have_stable_ids_labels_and_masked_contacts() {
        let p = program(json!({
            "summary": "부산 거주 만 19~34세 청년에게 월 최대 20만원 월세를 지원합니다. 문의 010-1234-5678",
            "application_method": "온라인 신청",
            "submission_documents": "신분증, 임대차계약서",
            "raw_payload": {"sprtTrgtCn": "무주택 청년", "plcyAplyMthdCn": "온라인 신청",
                            "aplyUrlAddr": "https://young.busan.go.kr", "zipCd": "26110"},
            "application_end_at": "2026-12-31T14:59:59Z",
            "benefit_amount_monthly": 200000
        }));
        let passages = build(&p, &[]);
        let ids: Vec<_> = passages.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "summary.0",
                "summary.1",
                "method.0",
                "documents.0",
                "raw.sprtTrgtCn.0",
                "record.window",
                "record.amount"
            ]
        );
        assert!(
            !passages[1].text.contains("1234-5678"),
            "{}",
            passages[1].text
        );
        assert_eq!(passages[3].source_label, "온통청년 공고 원문 · 제출서류");
        assert_eq!(
            passages[5].text,
            "등록된 신청 마감: 2026-12-31 23:59 (한국 시간)"
        );
        assert_eq!(passages[6].text, "등록된 지원 금액: 월 200,000원");
        assert_eq!(passages[6].kind, PassageKind::Record);
    }

    #[test]
    fn approved_quotes_mark_their_sentence_or_become_passages() {
        let p = program(json!({"summary": "만 19세~34세 청년 대상."}));
        let approved = |quote: &str, check| CheckEvidence {
            check,
            evidence: Evidence {
                kind: EvidenceKind::AiExtractedApproved,
                quote: Some(quote.into()),
                source_label: "온통청년 공고 원문 · 요약".into(),
                source_url: None,
                captured_at: None,
                approved_at: Some(Utc::now()),
                subject: None,
            },
            rule_field: None,
        };
        let passages = build(
            &p,
            &[
                approved("만 19세~34세", EvidenceCheck::Age),
                approved("소득분위 8분위 이하", EvidenceCheck::HardRule),
            ],
        );
        assert!(passages[0].approved_at.is_some());
        assert_eq!(passages[1].id, "approved.hard_rule.0");
        assert_eq!(passages[1].kind, PassageKind::ApprovedQuote);
        assert_eq!(passages[1].section, PassageSection::Conditions);
    }

    /// The office, site and phone the detail page shows are answerable, and
    /// a lone "해당없음" is no answer about documents.
    #[test]
    fn the_detail_page_procedure_is_what_the_assistant_reads() {
        let p = program(json!({
            "source_type": "gov_benefits",
            "application_method": "방문신청",
            "submission_documents": "해당없음",
            "raw_payload": {
                "전화문의": "계룡시청 가족돌봄과/042-840-3614",
                "접수기관": "주소지 면·동 행정복지센터",
                "신청방법": "방문신청",
                "구비서류": "해당없음",
                "detail": {"신청방법": "○ 방문 신청\r\n - 구비서류 지참 후 창구 접수"}
            }
        }));
        let policy = crate::services::application_policy::with_resources(&p, Default::default());
        let shown: Vec<String> = crate::services::application_procedure::derive(&p, &policy)
            .text_lines()
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        let read: Vec<String> = build(&p, &[])
            .into_iter()
            .filter(|p| p.section == PassageSection::Method)
            .map(|p| p.text)
            .collect();
        assert_eq!(read, shown);
        assert!(!build(&p, &[])
            .iter()
            .any(|p| p.section == PassageSection::Documents));
        let answer = |question: &str| {
            crate::services::grounded_qa::answer(&crate::services::grounded_qa::Inputs {
                question,
                previous_topic: None,
                program: &p,
                program_university_id: None,
                facts: Default::default(),
                overall: crate::services::grounded_qa::verdict::Overall {
                    status: mazimi_core::rule_engine::RuleVerdict::Unknown,
                    summary: "",
                    income: None,
                    overridden: &[],
                },
                evidence: &[],
            })
        };
        for (question, expected) in [
            ("문의 전화번호 알려줘", "042-840-3614"),
            ("신청 어디서 해?", "행정복지센터"),
        ] {
            let found = answer(question);
            assert!(
                found.passages.iter().any(|p| p.text.contains(expected)),
                "{question}: {:?}",
                found.passages.iter().map(|p| &p.text).collect::<Vec<_>>()
            );
        }
    }
}
