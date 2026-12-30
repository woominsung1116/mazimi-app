//! Cross-programme question ("부산 사는 휴학생이 받을 수 있는 장학금?"):
//! a rule-parsed [`SearchIntent`] narrows the SAME recommendation preview
//! the home list uses, run on the saved profile with the question's region
//! and enrollment status in place of the saved ones. The profile is not
//! changed; financial products are excluded as in bundles. No model.
use super::super::{
    application_preparation::Error,
    benefit_comparison::FINANCIAL_PRODUCT_SQL,
    grounded_qa::intent::{self, SearchIntent},
    recommendations,
};
use super::audience;
use crate::assistant_provider::is_out_of_scope;
use mazimi_core::agent::{IntakeStage, SearchAudience, StudyLevel};
use mazimi_core::models::{FilterSummary, RecommendScope, RecommendationItem, UserProfile};
use mazimi_core::youth_fit;
use serde::Serialize;
use sqlx::PgPool;
use std::collections::HashMap;
use uuid::Uuid;

pub const MAX_RESULTS: usize = 5;

/// How a row meets the fields the question names, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TopicMatch {
    /// The row's field is one asked for and its title names it.
    Both,
    /// Another field, but the title names the topic or the question's word
    /// ("어학 응시료" under 취업 for "어학 교육비"): the user's own word in
    /// the title beats a field match alone.
    Title,
    /// The row's field is one asked for.
    Field,
    /// Only the summary mentions it ("월세 실비" in a scholarship): listed
    /// after every on-topic row and never counted as one.
    Mentions,
}

impl TopicMatch {
    pub fn on_topic(self) -> bool {
        self != Self::Mentions
    }
}

#[derive(Serialize)]
pub struct SearchResult {
    #[serde(flatten)]
    pub item: RecommendationItem,
    /// Question keywords the title or summary contains.
    pub matched_keywords: Vec<String>,
    /// Title words are a stronger signal than synonyms or a mention in
    /// the fine print. Computed once per row, kept out of the response.
    #[serde(skip)]
    direct_title_matches: usize,
    #[serde(skip)]
    expense_in_title: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub study_group: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application_check: Option<&'static str>,
    #[serde(skip)]
    route: Option<audience::Route>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub direct_entry: bool,
    /// The youth_fit card label of a demoted row the question asked for
    /// ("아동·청소년 대상일 수 있음"); such rows come after the others.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub youth_fit_label: Option<&'static str>,
    /// `None` when the question names no field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic_match: Option<TopicMatch>,
    /// Days from today (Korea) to the deadline; `None` without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline_days: Option<i64>,
    /// The question named a region and this row is that region's own (not
    /// nationwide): ranked before nationwide rows.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
    /// The row's own regions when they leave out the region the search ran
    /// with (a reviewed regional exception lists it): listed after the
    /// region's rows and labelled, so it never reads as that region's (QA
    /// B11).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub outside_region: Vec<&'static str>,
    /// The question bounds the amount and the row stores none for its
    /// period: listed after the rows that meet the bound, never as meeting
    /// it (audit M6).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub amount_unregistered: bool,
    /// The question bounds the amount and the row stores none for its
    /// period (an amount for another period, or none): listed after.
    #[serde(skip)]
    pub amount_unread: bool,
}

/// A title that says the programme is closed: a closed word ending the
/// title ("2026 청년 인턴 모집 마감", "- 신청 마감") or the whole of a
/// bracket ("(접수마감)", "[마감]"). A closed word with more after it
/// ("신청 마감 연장", "마감일 안내", "신청 마감 D-3", "(신청 마감 2026.11.30)")
/// or a condition before it ("예산소진 시 조기마감") is a date or a rule, not
/// a closure; "사업종료" names who a programme is for ("폐업(사업종료)
/// 소상공인 …") (re-review 4 M2).
pub(crate) fn closed_title(title: &str) -> bool {
    const ENDING: &[&str] = &[
        "신청마감",
        "모집마감",
        "접수마감",
        "마감완료",
        "마감됨",
        "모집종료",
        "접수종료",
        "신청종료",
    ];
    // A bracket holding just these says closed ("(조기 종료)": re-review 7
    // L1).
    const BRACKETED: &[&str] = &["마감", "종료", "조기마감", "조기종료"];
    // Ends with a closed word (or one with a completion ending: "접수마감되었
    // 습니다"), with no date or condition right before it.
    let closes = |text: &str| {
        let text = ["되었습니다", "됐습니다", "되었음", "되었어요", "됐어요"]
            .iter()
            .find_map(|e| text.strip_suffix(e))
            .unwrap_or(text);
        ENDING
            .iter()
            .any(|w| text.strip_suffix(w).is_some_and(|before| !opens(before)))
    };
    let compact: String = title.chars().filter(|c| !c.is_whitespace()).collect();
    let bracketed = [('(', ')'), ('[', ']'), ('【', '】'), ('<', '>')]
        .iter()
        .any(|(open, close)| {
            compact.split(*open).skip(1).any(|rest| {
                rest.split_once(*close)
                    .is_some_and(|(inside, _)| BRACKETED.contains(&inside) || closes(inside))
            })
        });
    // 사업종료 ending the title, bare or as the trailing bracket ("청년 월세
    // 지원 사업종료", "(사업종료)"); mid-title it names who a programme is for
    // ("폐업(사업종료) 소상공인 …") (re-review 6 L1).
    // A trailing bracket may carry a year or 됨 ("(2025년 사업종료)",
    // "(사업종료됨)") (re-review 7 L1).
    let trimmed = compact.trim_end_matches(['.', '!']);
    let trailing_bracket = trimmed
        .strip_suffix([')', ']'])
        .and_then(|t| t.rfind(['(', '[']).map(|at| &t[at + 1..]));
    let ended = trimmed.ends_with("사업종료")
        || trimmed.ends_with("사업종료됨")
        || trailing_bracket.is_some_and(|inside| {
            ["사업종료", "사업종료됨"].contains(&inside) || year_ended(inside)
        });
    closes(compact.trim_end_matches(['.', '!'])) || bracketed || ended
}

/// What right before a closed word makes it a date or a rule, not a
/// closure: a date ("11월 30일", "11.30.", "12/31", "D-3"), a time word
/// ("오늘", "금일", "내일", "모레", "당일", "곧", "이번 주", "다음 주",
/// "매주 금요일", "매월 말일", "월말"), or a
/// condition ("예산소진 시", "선착순", "소진될 경우", "소진 후", "까지")
/// (re-review 5 M3, re-review 6 L1). "조기 신청마감" is closed early, not a
/// condition; "예산소진 시 조기마감" is read by its 시.
/// "2025년사업종료", "2025사업종료": a year, then 사업종료.
fn year_ended(inside: &str) -> bool {
    inside.strip_suffix("사업종료").is_some_and(|year| {
        let digits = year.trim_end_matches('년');
        digits.len() == 4 && digits.chars().all(|c| c.is_ascii_digit())
    })
}

fn opens(before: &str) -> bool {
    let b = before.trim_end_matches(['.', '/', '-', '~']);
    let mut tail = b.chars().rev();
    let last = tail.next();
    let date = last.is_some_and(|c| c.is_ascii_digit())
        || (matches!(last, Some('일' | '월')) && tail.next().is_some_and(|c| c.is_ascii_digit()))
        || before.ends_with("D-");
    date || [
        "시",
        "오늘",
        "금일",
        "내일",
        "모레",
        "당일",
        "곧",
        "이번주",
        "다음주",
        "매주",
        "매월",
        "월말",
        "말일",
        "요일",
        "선착순",
        "경우",
        "후",
        "까지",
    ]
    .iter()
    .any(|w| b.ends_with(w))
}

/// A field with rows when the asked one has none.
#[derive(Debug, Clone, Serialize)]
pub struct NearestField {
    pub field: &'static str,
    pub label: &'static str,
    pub count: usize,
}

/// What the topic filter did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct TopicSummary {
    pub fields: Vec<&'static str>,
    pub labels: Vec<&'static str>,
    /// Rows of the asked fields (or whose title names them).
    pub on_topic: usize,
    /// Rows whose summary alone mentions the topic.
    pub mentions: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nearest: Option<NearestField>,
}

#[derive(Serialize)]
pub struct Search {
    pub version: u8,
    pub intent: SearchIntent,
    /// Out of scope (state changes, hypotheticals, calculations): no search.
    pub unsupported: bool,
    /// Nothing narrowed the search; results are the saved profile's top list.
    pub intent_empty: bool,
    pub required_profile_fields: Vec<&'static str>,
    pub filter_summary: Option<FilterSummary>,
    /// Listed programmes that also match the question's type and keywords.
    pub total_candidates: usize,
    pub results: Vec<SearchResult>,
    pub not_found: bool,
    pub notice: String,
    /// `None` when the question names no field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub topic: Option<TopicSummary>,
    /// The region the search ran with (the question's, else the profile's).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region_label: Option<&'static str>,
    /// The saved profile's region, when the question named another one: the
    /// answer says so instead of asserting the asked one (re-review 4 H2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_region_label: Option<&'static str>,
    /// The question named a region the user has not saved: rows carry no
    /// residence reason and the answer says the region as its basis.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub region_basis: bool,
    /// The question's own content words (ones some catalogue title has)
    /// that no listed row matches, title or summary: the answer says so
    /// before the field's rows (PR #20 review H3: "전세사기" listed every housing row as if
    /// it had been found).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unmatched_words: Vec<String>,
}

/// Provider tabs a requested programme type stands for. Policy and
/// scholarship requests read the stored provider tabs, so a housing-type
/// policy is a 정책 and a scholarship filed as a policy is a 장학금.
fn provider_of(program_type: &str) -> Option<&'static str> {
    match program_type {
        "policy" => Some("policy"),
        "scholarship" => Some("scholarship"),
        _ => None,
    }
}

/// Whether `item` is one of the requested programme types.
pub(crate) fn provider_matches(types: &[&str], item: &RecommendationItem) -> bool {
    types.is_empty()
        || types.contains(&item.program_type.as_str())
        || types.iter().any(|t| {
            provider_of(t).is_some_and(|p| item.categories.provider_categories.iter().any(|c| c == p))
        })
        // "할인" asks for both offer types: a corporate scholarship counts.
        || (types.contains(&"corporate_benefit")
            && types.contains(&"campus_benefit")
            && item.categories.provider_categories.iter().any(|c| c == "corporate"))
}

// 교통비 shares the broad 생활 field with culture and care. Require
// evidence of fares before presenting a card for a fare-only request.
// Preserve multi-topic searches and never infer personal eligibility.
fn fare_only(intent: &SearchIntent) -> bool {
    let fare = |w: &str| {
        matches!(
            w,
            "교통비" | "대중교통비" | "교통요금" | "대중교통요금" | "통학비" | "버스비"
        )
    };
    intent.study_focus.is_none()
        && intent.keywords.iter().any(|w| fare(w))
        && intent.keywords.iter().all(|w| {
            fare(w)
                || matches!(
                    w.as_str(),
                    "청년"
                        | "학생"
                        | "대학생"
                        | "대중교통"
                        | "교통"
                        | "할인"
                        | "환급"
                        | "지원"
                        | "혜택"
                )
        })
}

fn fare_evidence(title: &str, summary: Option<&str>) -> bool {
    let compact = |s: &str| s.split_whitespace().collect::<String>().to_lowercase();
    let text = compact(title);
    let detail = compact(summary.unwrap_or_default());
    if [
        "교통비제외",
        "교통비미지원",
        "교통비는제외",
        "교통비지원없",
        "교통비지원불가",
        "교통비를제외",
        "교통비지원종료",
    ]
    .iter()
    .any(|s| text.contains(s) || detail.contains(s))
    {
        return false;
    }
    if [
        "교통비",
        "교통요금",
        "버스비",
        "교통카드",
        "교통패스",
        "통학비",
        "버스요금",
        "지하철요금",
        "기후동행",
        "k-패스",
        "k패스",
        "모두의카드",
        "대중교통할인",
    ]
    .iter()
    .any(|w| text.contains(w))
    {
        return true;
    }
    [
        "교통비",
        "교통요금",
        "대중교통이용금액",
        "대중교통요금",
        "버스요금",
        "지하철요금",
    ]
    .iter()
    .any(|word| {
        detail.match_indices(word).any(|(index, _)| {
            let suffix = &detail[index + word.len()..];
            let suffix = suffix.strip_prefix(['을', '를']).unwrap_or(suffix);
            [
                "지원",
                "지급",
                "환급",
                "할인",
                "보조",
                "바우처",
                "절감",
                "감면",
            ]
            .iter()
            .any(|verb| suffix.starts_with(verb))
        })
    })
}

/// How `item` meets `fields` (see [`TopicMatch`]); `None` = off topic.
pub(crate) fn topic_match(
    fields: &[&str],
    soft: &SearchIntent,
    item: &RecommendationItem,
    summary: Option<&str>,
) -> Option<TopicMatch> {
    use mazimi_core::categories::field_cues_in;
    let field = item
        .categories
        .field_category
        .as_deref()
        .is_some_and(|f| fields.contains(&f));
    let title = fields
        .iter()
        .any(|f| !field_cues_in(f, &item.title).is_empty())
        || !intent::matched_keywords(soft, &item.title, None).is_empty();
    let mentions = summary.is_some_and(|s| {
        fields.iter().any(|f| !field_cues_in(f, s).is_empty())
            || !intent::matched_keywords(soft, "", Some(s)).is_empty()
    });
    match (field, title) {
        (true, true) => Some(TopicMatch::Both),
        (true, false) => Some(TopicMatch::Field),
        (false, true) => Some(TopicMatch::Title),
        (false, false) if mentions => Some(TopicMatch::Mentions),
        _ => None,
    }
}

/// The keywords a named field already covers ("월세" under 주거): they also
/// make a title on topic.
fn covered_keywords(intent: &SearchIntent) -> SearchIntent {
    let mut covered = SearchIntent::default();
    for (keyword, forms) in intent.keywords.iter().zip(&intent.keyword_forms) {
        if !intent.fields.is_empty()
            && mazimi_core::categories::fields_named(keyword)
                .iter()
                .any(|f| intent.fields.contains(f))
        {
            covered.keywords.push(keyword.clone());
            covered.keyword_forms.push(forms.clone());
        }
    }
    covered
}

fn notice(intent: &SearchIntent) -> String {
    let mut applied: Vec<&str> = Vec::new();
    let semester = intent
        .audience
        .and_then(|s| s.semester)
        .map(|n| format!("{n}학기"));
    applied.extend(intent.region_label);
    if let Some(scope) = intent.audience {
        applied.extend(scope.level.map(|level| match level {
            StudyLevel::Secondary => "고등학생",
            StudyLevel::Undergraduate => "학부",
            StudyLevel::Graduate => "대학원",
            StudyLevel::Masters => "석사과정",
            StudyLevel::Doctoral => "박사과정",
            StudyLevel::Integrated => "석박사 통합과정",
        }));
        applied.extend(semester.as_deref());
        if intent.enrollment_label.is_none() {
            applied.extend(scope.intake.map(|stage| match stage {
                IntakeStage::Entering => "신입생",
                IntakeStage::Continuing => "재학 중",
            }));
        }
        applied.extend(scope.awards_only.then_some("장학금"));
        applied.extend(scope.direct_only.then_some("개인 접수"));
    }
    applied.extend(intent.enrollment_label);
    // A compact reminder on an empty search, including any inherited
    // constraints. Retain the full warning for unsupported exclusions.
    if intent.audience.is_some_and(|a| a.awards_only)
        && intent.negated.is_empty()
        && intent.keywords.is_empty()
        && intent.amount_min.is_none()
        && intent.deadline_within_days.is_none()
    {
        return applied.join(" · ");
    }
    let fields: Vec<&str> = intent
        .fields
        .iter()
        .filter_map(|f| mazimi_core::categories::field_label(f))
        .collect();
    let fields = fields.join("·");
    if !fields.is_empty() {
        applied.push(&fields);
    }
    let keywords = intent.keywords.join("·");
    if !keywords.is_empty() {
        applied.push(&keywords);
    }
    let amount = intent
        .amount_min
        .map(|min| intent::amount_label(i64::from(min), intent.amount_period))
        .unwrap_or_default();
    if !amount.is_empty() {
        applied.push(&amount);
    }
    let lead = if applied.is_empty() {
        "질문에서 좁힐 조건을 찾지 못해 저장한 프로필로 찾았어요.".to_owned()
    } else {
        format!(
            "질문에 적은 조건({})으로 찾았어요. 저장한 프로필은 바꾸지 않았어요.",
            applied.join(" · ")
        )
    };
    // An exclusion the question asked for is not applied: said, never a
    // silent filter (audit M1).
    let negated = if intent.negated.is_empty() {
        String::new()
    } else {
        format!(" ‘{}’ 빼기는 적용하지 않았어요.", intent.negated.join("·"))
    };
    // The not-final note belongs to the answer that lists rows, once.
    format!("{lead}{negated} 예금·대출 같은 금융상품은 제외해요.")
}

pub async fn search(pool: &PgPool, user: Uuid, question: &str) -> Result<Search, Error> {
    if is_out_of_scope(question) {
        let mut response = empty(intent::parse(question));
        response.intent = SearchIntent::default();
        response.unsupported = true;
        response.notice = "이 질문은 혜택 찾기로 답할 수 없는 요청이에요. 프로필·알림·신청 상태는 바꾸지 않았어요.".into();
        return Ok(response);
    }
    search_with_intent(pool, user, intent::parse(question)).await
}

fn empty(intent: SearchIntent) -> Search {
    Search {
        version: 1,
        intent_empty: intent.is_empty(),
        notice: notice(&intent),
        intent,
        unsupported: false,
        required_profile_fields: Vec::new(),
        filter_summary: None,
        total_candidates: 0,
        results: Vec::new(),
        not_found: false,
        topic: None,
        region_label: None,
        saved_region_label: None,
        region_basis: false,
        unmatched_words: Vec::new(),
    }
}

/// A row's display meta, as the candidate query reads it.
type RowMeta = (
    Option<String>,
    bool,
    Option<String>,
    Option<String>,
    youth_fit::RowAges,
);

/// The candidate list one profile reading gives: the recommendation preview
/// and the rows' summaries and youth_fit facts. A relaxed re-search in the
/// same run changes only the filters after it (window, keywords, type), so
/// it reuses this instead of scoring the catalogue again (code review M6).
#[derive(Clone)]
pub struct Candidates {
    key: (String, Option<String>, String),
    scope: Option<SearchAudience>,
    enrollment: Option<&'static str>,
    facts: HashMap<Uuid, audience::Evidence>,
    items: Vec<RecommendationItem>,
    filter_summary: FilterSummary,
    meta: HashMap<Uuid, RowMeta>,
    /// Each row's own region list (empty = nationwide).
    regions: HashMap<Uuid, Vec<String>>,
    gate: youth_fit::GateProfile,
    region: &'static str,
    /// The saved profile's region (canonical code), if any.
    saved: Option<&'static str>,
    /// Each row's stored one-off amount (`benefit_amount_once`, support
    /// money only), which the list's items do not carry.
    once_amounts: HashMap<Uuid, i32>,
}

/// One run's [`Candidates`].
pub type SearchCache = Option<Candidates>;

/// The search behind [`search`] for an intent that is already structured
/// (the agent's typed `search_benefits` arguments).
pub async fn search_with_intent(
    pool: &PgPool,
    user: Uuid,
    intent: SearchIntent,
) -> Result<Search, Error> {
    search_with_cache(pool, user, intent, &mut None).await
}

/// [`search_with_intent`] reusing `cache` when the profile reading (region,
/// enrollment status, requested youth_fit targets) is the cached one.
pub async fn search_with_cache(
    pool: &PgPool,
    user: Uuid,
    intent: SearchIntent,
    cache: &mut SearchCache,
) -> Result<Search, Error> {
    let mut response = empty(intent);
    // Relevance reranker (ASSISTANT_SEARCH_RERANK_ENABLED): the query vector
    // off the async runtime; filter_candidates then reranks from cached
    // programme vectors.
    let rerank = match crate::services::relevance::global()
        .filter(|_| response.intent.study_focus.is_none())
    {
        Some(relevance) => {
            let words = rerank_words(&response.intent);
            let r = relevance.clone();
            let w = words.clone();
            tokio::task::spawn_blocking(move || r.query_vector(&w))
                .await
                .ok()
                .flatten()
                .map(|query| (relevance, query, words))
        }
        None => None,
    };
    let key = (
        response.intent.region.unwrap_or("").to_owned(),
        response.intent.enrollment_status.map(str::to_owned),
        format!(
            "{:?}:{:?}:{:?}:{:?}",
            response.intent.audience,
            response.intent.program_types.as_slice() == ["scholarship"],
            youth_fit::requested_targets(&response.intent.keywords.join(" ")),
            response.intent.study_focus
        ),
    );
    if let Some(cached) = cache.as_ref().filter(|c| c.key == key) {
        let cached = cached.clone();
        return Ok(filter_candidates(response, cached, rerank.as_ref()));
    }
    let mut tx = pool.begin().await.map_err(crate::errors::internal_error)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;
    let profile = sqlx::query_as::<_, UserProfile>("SELECT * FROM user_profiles WHERE user_id=$1")
        .bind(user)
        .fetch_optional(&mut *tx)
        .await
        .map_err(crate::errors::internal_error)?;
    let birth_year = profile.as_ref().and_then(|p| p.birth_year);
    let region = response.intent.region.or_else(|| {
        profile
            .as_ref()
            .and_then(|p| p.region_code.as_deref())
            .and_then(mazimi_core::canonical_region_code)
    });
    if birth_year.is_none() {
        response.required_profile_fields.push("birth_year");
    }
    if region.is_none() {
        response.required_profile_fields.push("region_code");
    }
    let (Some(mut profile), Some(region)) = (profile, region) else {
        tx.commit().await.map_err(crate::errors::internal_error)?;
        return Ok(response);
    };
    if birth_year.is_none() {
        tx.commit().await.map_err(crate::errors::internal_error)?;
        return Ok(response);
    }
    // A saved 시·군·구 belongs to the saved sido; a question about another
    // sido drops it rather than sending a district outside the region.
    let saved = profile
        .region_code
        .as_deref()
        .and_then(mazimi_core::canonical_region_code);
    if saved != Some(region) {
        profile.city_code = None;
    }
    let saved_enrollment = profile
        .enrollment_status
        .as_deref()
        .and_then(mazimi_core::canonical_enrollment_status);
    profile.region_code = Some(region.to_owned());
    if let Some(status) = response.intent.enrollment_status {
        profile.enrollment_status = Some(status.to_owned());
    }
    // Profile fields the question names and the user has not saved: the
    // decision reads them as the search's basis, never as met (audit H3,
    // arch review M3).
    let mut assumed: Vec<&str> = Vec::new();
    if response.intent.region.is_some() && saved != Some(region) {
        assumed.push("region_code");
    }
    if response
        .intent
        .enrollment_status
        .is_some_and(|asked| saved_enrollment != Some(asked))
    {
        assumed.push("enrollment_status");
    }
    // A degree named for this search can differ from a saved qualification.
    // Do not reuse an old school, academic year or major in that case.
    let saved_type = profile
        .school_type
        .as_deref()
        .and_then(mazimi_core::education::canonical_school_type);
    let scholarships = response.intent.program_types.as_slice() == ["scholarship"];
    let students =
        response.intent.study_focus == Some(mazimi_core::agent::StudyFocus::StudentBenefits);
    let mut scope = response.intent.audience;
    if scholarships || students || scope.is_some() {
        let saved_level = match saved_type {
            Some("graduate") => Some(StudyLevel::Graduate),
            Some("university" | "college") => Some(StudyLevel::Undergraduate),
            Some("high_school") => Some(StudyLevel::Secondary),
            _ => None,
        };
        let mut effective = scope.unwrap_or_default();
        if effective.level.is_none() && (scholarships || students || effective.awards_only) {
            effective.level = saved_level;
        }
        if effective.level.is_some() || scope.is_some() || (scholarships && !students) {
            effective.awards_only |= scholarships && !students;
            scope = Some(effective);
        }
        if let Some(level) = effective
            .level
            .filter(|level| saved_level.is_none_or(|old| old.school_type() != level.school_type()))
        {
            if saved_type.is_some() {
                profile.school_name = None;
                profile.school_year = None;
                profile.major_group = None;
            }
            profile.school_type = Some(level.school_type().into());
            assumed.extend(["school_type", "education_stage"]);
        }
    }
    let input = super::bundles::profile_input(profile)
        .ok_or_else(|| crate::errors::internal_error("Validated profile missing fields"))?;
    // Demoted youth_fit rows (farms, firms, children, …) are left out unless
    // the question clearly asks for their target ("축산 농가", "아이 교육비").
    let requested = youth_fit::requested_targets(&response.intent.keywords.join(" "));
    let gate = recommendations::youth_fit_gate_for(&input);
    let city = input.city_code.clone();
    let recommendation = recommendations::preview_with(
        &mut tx,
        user,
        input,
        RecommendScope::All,
        &requested,
        &assumed,
    )
    .await?;
    let ids: Vec<Uuid> = recommendation.items.iter().map(|i| i.program_id).collect();
    type Meta = (
        Uuid,
        Option<String>,
        bool,
        Option<String>,
        Option<String>,
        Option<i32>,
        Option<i32>,
        String,
    );
    type MetaValue = RowMeta;
    let meta: HashMap<Uuid, MetaValue> = sqlx::query_as::<_, Meta>(&format!(
        "SELECT programs.id,
                    CASE WHEN $2 AND programs.source_type = 'gov_benefits'
                         THEN concat_ws(' ', summary, programs.raw_payload->>'지원내용')
                         ELSE summary END, {FINANCIAL_PRODUCT_SQL},
                    COALESCE(yf.reviewed_verdict, yf.verdict),
                    CASE WHEN yf.reviewed_verdict IS NULL THEN yf.target ELSE yf.reviewed_target END,
                    programs.min_age, programs.max_age, programs.title
             FROM programs LEFT JOIN program_youth_fit yf ON yf.program_id = programs.id
             WHERE programs.id = ANY($1)"
    ))
    .bind(&ids)
    .bind(response.intent.study_focus.is_some())
    .fetch_all(&mut *tx)
    .await
    .map_err(crate::errors::internal_error)?
    .into_iter()
    .map(|(id, summary, financial, fit, target, min, max, title)| {
        let ages = youth_fit::RowAges::new(min, max, &title).with(
            youth_fit::Childless::read(&title, summary.as_deref().unwrap_or(""), ""),
        );
        (id, (summary, financial, fit, target, ages))
    })
    .collect();
    let mut once_amounts: HashMap<Uuid, i32> = HashMap::new();
    let regions: HashMap<Uuid, Vec<String>> = sqlx::query_as::<
        _,
        (Uuid, Option<Vec<String>>, Option<i32>, String),
    >(
        "SELECT id, regions, benefit_amount_once, program_type FROM programs WHERE id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await
    .map_err(crate::errors::internal_error)?
    .into_iter()
    .map(|(id, regions, once, program_type)| {
        // A corporate offer's amounts are no support money.
        if let Some(once) = once.filter(|_| mazimi_core::pays_support(&program_type)) {
            once_amounts.insert(id, once);
        }
        (id, regions.unwrap_or_default())
    })
    .collect();
    let facts = if let Some(scope) = scope {
        let ids: Vec<_> = recommendation
            .items
            .iter()
            .filter(|item| {
                if scope.awards_only {
                    audience::award(item)
                } else {
                    provider_matches(&response.intent.program_types, item)
                }
            })
            .map(|item| item.program_id)
            .collect();
        let location = scope
            .direct_only
            .then_some(mazimi_core::structural::StructuralProfile {
                region_code: Some(region),
                city_code: city.as_deref(),
                ..Default::default()
            });
        audience::evidence(&mut tx, &ids, location)
            .await
            .map_err(crate::errors::internal_error)?
    } else {
        HashMap::new()
    };
    tx.commit().await.map_err(crate::errors::internal_error)?;
    let candidates = Candidates {
        key,
        scope,
        facts,
        enrollment: response.intent.enrollment_status.or(saved_enrollment),
        items: recommendation.items,
        filter_summary: recommendation.filter_summary,
        meta,
        regions,
        gate,
        region,
        saved,
        once_amounts,
    };
    *cache = Some(candidates.clone());
    Ok(filter_candidates(response, candidates, rerank.as_ref()))
}

// Restrict recommendations to the requested expense or student group.
// A language score in the eligibility requirements is not financial help.
fn study_group(
    intent: &SearchIntent,
    item: &RecommendationItem,
    summary: Option<&str>,
) -> Option<&'static str> {
    use mazimi_core::agent::StudyFocus;
    let title = item
        .title
        .split_whitespace()
        .collect::<String>()
        .to_lowercase();
    match intent.study_focus? {
        StudyFocus::StudentBenefits => {
            if item.program_type == "scholarship" || title.contains("장학") {
                Some("장학금")
            } else if item.program_type == "campus_benefit"
                || ["대학생", "재학생", "학자금", "학생할인", "등록금", "기숙사"]
                    .iter()
                    .any(|w| title.contains(w))
            {
                Some("학생 혜택")
            } else {
                None
            }
        }
        StudyFocus::ExamCosts => {
            let (ko, en) = match intent.keywords.first()?.as_str() {
                "토익" => ("토익", "toeic"),
                "토플" => ("토플", "toefl"),
                "오픽" => ("오픽", "opic"),
                _ => return None,
            };
            let text = title
                + " "
                + &summary
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect::<String>()
                    .to_lowercase();
            let has = |words: &[&str]| words.iter().any(|word| text.contains(word));
            // TOEIC Speaking has separate fees. A passing
            // score for a job or award does not identify a covered exam.
            let subject = text
                .replace("토익스피킹", "")
                .replace("toeicspeaking", "")
                .replace("토익스픽", "");
            let named = (subject.contains(ko) || subject.contains(en))
                && !(ko == "오픽" && subject.contains("topic") && !subject.contains(ko))
                && !text.contains(&format!("{ko}제외"))
                && !has(&[
                    "점이상",
                    "점이하",
                    "가산점",
                    "우대사항",
                    "어학능력소지자",
                    "기준점수",
                ]);
            if !named && has(&[ko, en]) {
                return None;
            }
            if !named
                && (!has(&["어학", "공인영어", "외국어"])
                    || has(&[
                        "토익", "toeic", "토플", "toefl", "오픽", "opic", "텝스", "teps",
                    ]))
            {
                return None;
            }
            if has(&[
                "응시료",
                "응시비",
                "접수비",
                "시험비",
                "응시수수료",
                "응시지원금",
            ]) && !has(&["응시료제외", "응시료미지원", "응시료본인부담"])
            {
                Some(if named {
                    "응시료"
                } else {
                    "응시료 · 대상 시험 확인"
                })
            } else if named
                && has(&[
                    "수강료",
                    "인강",
                    "강의",
                    "강좌",
                    "특강",
                    "교재",
                    "학습비",
                    "교육비",
                ])
                && !has(&["채용", "어학성적소지자"])
            {
                Some("강의·교재")
            } else {
                None
            }
        }
    }
}

/// The topic words a search is reranked against: its keywords and the
/// labels of the fields it names.
fn rerank_words(intent: &SearchIntent) -> Vec<String> {
    intent
        .keywords
        .iter()
        .cloned()
        .chain(
            intent
                .fields
                .iter()
                .filter_map(|f| mazimi_core::categories::field_label(f))
                .map(str::to_owned),
        )
        .collect()
}

type Rerank = (
    std::sync::Arc<crate::services::relevance::Relevance>,
    Vec<f32>,
    Vec<String>,
);

/// The question's filters and ranking over a candidate list.
fn filter_candidates(
    mut response: Search,
    candidates: Candidates,
    rerank: Option<&Rerank>,
) -> Search {
    let Candidates {
        scope,
        facts,
        enrollment,
        items,
        filter_summary,
        meta,
        regions,
        gate,
        region,
        saved,
        once_amounts,
        ..
    } = candidates;
    // A region the question names: its own programmes before nationwide ones
    // (no region, or every sido) (holdout round 4).
    let asked_region = response.intent.region;
    response.filter_summary = Some(filter_summary);
    response.region_label = Some(mazimi_core::region_label(region));
    response.saved_region_label = saved
        .filter(|s| *s != region)
        .map(mazimi_core::region_label);
    // The question names a region the user has not saved (another sido, or
    // none saved): the profile was read as living there only to search, so
    // no row says it meets "{region} 거주" (re-review 5 H2). The answer
    // says the region as the question's basis instead.
    let unsaved_region = asked_region.is_some() && saved != Some(region);
    response.region_basis = unsaved_region;
    response.intent.audience = scope;
    response.notice = notice(&response.intent);
    let awards = scope.is_some_and(|s| s.awards_only);
    let intent = &response.intent;
    let soft = covered_keywords(intent);
    let require_fare = fare_only(intent);
    // Free-text words rank; they never filter as an AND (QA B3: a typo or a
    // leftover ending emptied searches another word answered). A named field
    // is the topic: its rows stay, ranked by the words, and words no row
    // matches are reported (`unmatched_words`). With no field named (a
    // programme type, a deadline window or "the earliest" is no topic), the
    // words are the topic: a row is a candidate only when its title says
    // one of them (an OR; PR #20 review H2/H3). Meaning (the encoder, when
    // on) re-ranks and drops under its floor; it never admits a row no word
    // matches. Nothing left is an honest "찾지 못했어요".
    let words_only = intent.fields.is_empty() && !intent.keywords.is_empty();
    // The catalogue vocabulary the asked words are judged against: every
    // candidate's title (rows the filters drop included) and the field
    // labels. Titles name what a programme is for; summaries are prose whose
    // verbs and quantifiers ("덜어주", "하나") would pass as topics. A word that
    // occurs nowhere in it is noise (a typo, a verb or particle left in) and
    // is never quoted back; a topic word the catalogue knows but no listed
    // row has is reported (`unmatched_words`).
    let vocabulary: String = items
        .iter()
        .map(|item| item.title.clone())
        .chain(
            mazimi_core::categories::FIELDS
                .iter()
                .map(|(_, label)| (*label).to_owned()),
        )
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<String>()
        .to_lowercase();
    let asked_words: Vec<(String, Vec<String>)> = intent
        .keywords
        .iter()
        .cloned()
        .zip(intent.keyword_forms.iter().cloned())
        .collect();
    let fields = intent.fields.clone();
    let today = mazimi_core::seoul_date(chrono::Utc::now());
    let mut pool_fields: HashMap<&'static str, usize> = HashMap::new();
    let mut results: Vec<SearchResult> = Vec::new();
    for item in items {
        let (summary, financial, fit, target, ages) = meta
            .get(&item.program_id)
            .map(|(s, f, v, t, ages)| (s.as_deref(), *f, v.as_deref(), t.as_deref(), *ages))
            .unwrap_or_default();
        // Labelled (and listed last) only when the row is listed because
        // the question asked for its target; a row the user's own profile
        // keeps is a normal result.
        let verdict = fit.and_then(youth_fit::Verdict::parse);
        let requested_only = verdict.is_some_and(|v| {
            youth_fit::recommendation_exclusion(
                v,
                target.and_then(youth_fit::Target::parse),
                gate,
                ages,
                &[],
            )
            .is_some()
        });
        if financial || !awards && !provider_matches(&intent.program_types, &item) {
            continue;
        }
        // An excluded region filters the rows' regions, not the profile: a
        // row local to excluded regions leaves, nationwide rows stay. It is
        // read after the cache, so a cached preview never skips it.
        let row_regions = regions.get(&item.program_id);
        if !intent.excluded_regions.is_empty()
            && row_regions.is_some_and(|list| {
                !list.is_empty()
                    && list.len() < 17
                    && list.iter().all(|r| {
                        mazimi_core::canonical_region_code(r)
                            .is_some_and(|code| intent.excluded_regions.contains(&code))
                    })
            })
        {
            continue;
        }
        let route = if let Some(scope) = scope {
            if item.eligibility_status == "fail"
                || row_regions.is_some_and(|list| {
                    !list.is_empty()
                        && !list
                            .iter()
                            .any(|code| mazimi_core::canonical_region_code(code) == Some(region))
                })
            {
                continue;
            }
            let Some(fact) = facts.get(&item.program_id) else {
                continue;
            };
            let Some(route) = audience::assess(scope, &item, summary, fact, enrollment, today)
            else {
                continue;
            };
            Some(route)
        } else {
            None
        };
        // A row whose own title says it is closed is no candidate.
        if closed_title(&item.title) {
            continue;
        }
        if require_fare && !fare_evidence(&item.title, summary) {
            continue;
        }
        let matched_keywords = intent::matched_keywords(intent, &item.title, summary);
        // An unconfirmed special population is not a general match. Keep
        // the row discoverable when the user names its subject directly.
        if awards
            && mazimi_core::condition_review::reserved_for_undeclared_group(&item.remaining_checks)
            && intent::matched_keywords(intent, &item.title, None).is_empty()
        {
            continue;
        }
        // Words alone name what the row is: its title says one of them (QA
        // B12: "카카오" listed a counselling row whose summary mentions
        // 카카오톡). A summary mention only ranks.
        if words_only && intent::matched_keywords(intent, &item.title, None).is_empty() {
            continue;
        }
        let deadline_days = item
            .deadline
            .as_deref()
            .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .map(|d| (d - today).num_days());
        if scope.is_some() && deadline_days.is_some_and(|d| d < 0) {
            continue;
        }
        // A calendar period of Korean days (audit M2): "다음 달" is the 1st
        // to the last of next month.
        if let Some(to) = intent.deadline_within_days {
            let from = i64::from(intent.deadline_from_days.unwrap_or(0));
            if !deadline_days.is_some_and(|d| (from..=i64::from(to)).contains(&d)) {
                continue;
            }
        }
        if intent.earliest && deadline_days.is_none_or(|d| d < 0) {
            continue;
        }
        // A stated lower bound on the amount (audit M6): the stored amount
        // of the period it names (any stored period without one).
        let mut amount_unregistered = false;
        let mut amount_unread = false;
        if let Some(min) = intent.amount_min {
            let once = once_amounts.get(&item.program_id).copied();
            let any_amount = item.benefit_amount_monthly.is_some()
                || item.benefit_amount_semester.is_some()
                || once.is_some();
            let stored: Vec<i32> = match intent.amount_period {
                Some("monthly") => vec![item.benefit_amount_monthly],
                Some("semester") => vec![item.benefit_amount_semester],
                Some("once") => vec![once],
                _ => vec![
                    item.benefit_amount_monthly,
                    item.benefit_amount_semester,
                    once,
                ],
            }
            .into_iter()
            .flatten()
            .collect();
            // Meets: listed. Below: dropped. An amount stored only for
            // another period cannot be compared with the bound, and listed
            // it would read as meeting it: dropped (round-3 review L-9). No
            // amount at all: listed after, labelled.
            if stored.is_empty() && any_amount {
                continue;
            } else if stored.is_empty() {
                amount_unread = true;
                amount_unregistered = true;
            } else if !stored.iter().any(|amount| *amount >= min) {
                continue;
            }
        }
        if let Some(field) = item.categories.field_category.as_deref().and_then(|f| {
            mazimi_core::categories::FIELDS
                .iter()
                .find(|(c, _)| *c == f)
        }) {
            *pool_fields.entry(field.0).or_default() += 1;
        }
        let study_group = study_group(intent, &item, summary);
        let topic = if intent.study_focus.is_some() {
            if study_group.is_none() || deadline_days.is_some_and(|d| d < 0) {
                continue;
            }
            Some(TopicMatch::Title)
        } else if awards {
            Some(TopicMatch::Title)
        } else if fields.is_empty() {
            None
        } else {
            match topic_match(&fields, &soft, &item, summary) {
                Some(topic) => Some(topic),
                None => continue,
            }
        };
        let item_id = item.program_id;
        let (direct_title_matches, expense_in_title) =
            if intent.study_focus.is_some() || matched_keywords.is_empty() {
                (0, false)
            } else {
                let title = item
                    .title
                    .split_whitespace()
                    .collect::<String>()
                    .to_lowercase();
                let direct = matched_keywords
                    .iter()
                    .filter(|k| k.chars().count() >= 2 && title.contains(k.as_str()));
                let expense = direct
                    .clone()
                    .any(|k| k.chars().count() >= 3 && k.ends_with(['비', '료']));
                (direct.count(), expense)
            };
        results.push(SearchResult {
            direct_title_matches,
            expense_in_title,
            study_group,
            application_check: route
                .filter(|_| {
                    awards || scope.is_some_and(|s| s.direct_only) || audience::award(&item)
                })
                .map(audience::Route::label),
            direct_entry: route == Some(audience::Route::Direct),
            route,
            item,
            matched_keywords,
            youth_fit_label: verdict
                .filter(|_| requested_only)
                .and_then(youth_fit::Verdict::label),
            topic_match: topic,
            deadline_days,
            local: asked_region.is_some_and(|r| {
                regions.get(&item_id).is_some_and(|list| {
                    !list.is_empty() && list.len() < 17 && list.iter().any(|x| x == r)
                })
            }),
            outside_region: regions
                .get(&item_id)
                .filter(|list| !list.is_empty() && !list.iter().any(|x| x == region))
                .map(|list| {
                    list.iter()
                        .filter_map(|x| mazimi_core::canonical_region_code(x))
                        .map(mazimi_core::region_label)
                        .collect()
                })
                .unwrap_or_default(),
            amount_unregistered,
            amount_unread,
        });
    }
    // On-topic rows first (field and title, title, field, then summary
    // mentions), then rows matching more question words, then labelled rows
    // after equally matching ones: an asked-for child row ("자녀 교복") is
    // not cut behind rows that match one word. A closing-soon search orders
    // by deadline within that. Stable: the recommendation order holds within
    // each group.
    let by_deadline = intent.deadline_within_days.is_some() || intent.earliest;
    results.sort_by_key(|r| {
        (
            r.amount_unread,
            awards && r.route == Some(audience::Route::District),
            r.topic_match,
            r.route,
            !r.outside_region.is_empty(),
            !r.local,
            !r.expense_in_title,
            std::cmp::Reverse(r.direct_title_matches),
            std::cmp::Reverse(r.matched_keywords.len()),
            r.youth_fit_label.is_some(),
            if by_deadline { r.deadline_days } else { None },
        )
    });
    if awards {
        // Two national feeds often index the same undated scheme under
        // "name" and "name 지원". Keep the highest ranked card. Do not
        // collapse a dated intake, another provider, or a regional award.
        let mut seen = std::collections::HashSet::new();
        results.retain(|r| {
            let Some(provider) = r
                .item
                .provider_name
                .as_deref()
                .filter(|v| !v.trim().is_empty())
            else {
                return true;
            };
            let national = regions.get(&r.item.program_id).is_some_and(|codes| {
                codes.is_empty() || codes.len() == mazimi_core::agent::REGION_CODES.len()
            });
            if !national || r.item.deadline.is_some() {
                return true;
            }
            let key = r
                .item
                .title
                .trim()
                .trim_end_matches(" 지원")
                .split_whitespace()
                .collect::<String>();
            seen.insert((provider.trim().to_owned(), key))
        });
    }
    if intent.study_focus == Some(mazimi_core::agent::StudyFocus::ExamCosts) {
        // Two feeds can carry the same local award. Only collapse a shared
        // record URL and title, never two similar offers from different cities.
        let mut seen = std::collections::HashSet::new();
        results.retain(|r| {
            let Some(url) = r.item.official_url.as_deref() else {
                return true;
            };
            if !(url.contains("svcId=")
                || url.contains("/rcvfvrSvc/dtlEx/")
                || url.contains("/ythPlcyDetail/"))
            {
                return true;
            }
            seen.insert((r.item.title.clone(), url.to_owned(), r.study_group))
        });
    }
    if !fields.is_empty() {
        let on_topic = results
            .iter()
            .filter(|r| r.topic_match.is_some_and(TopicMatch::on_topic))
            .count();
        let nearest = (on_topic == 0)
            .then(|| {
                let asked = fields[0];
                let count = |f: &str| pool_fields.get(f).copied().unwrap_or(0);
                mazimi_core::categories::nearest_fields(asked)
                    .iter()
                    .copied()
                    .find(|f| count(f) > 0)
                    .or_else(|| {
                        mazimi_core::categories::FIELDS
                            .iter()
                            .map(|(c, _)| *c)
                            .filter(|c| !fields.contains(c))
                            .max_by_key(|c| count(c))
                            .filter(|c| count(c) > 0)
                    })
                    .map(|f| NearestField {
                        field: f,
                        label: mazimi_core::categories::field_label(f).unwrap_or(f),
                        count: count(f),
                    })
            })
            .flatten();
        response.topic = Some(TopicSummary {
            labels: fields
                .iter()
                .filter_map(|f| mazimi_core::categories::field_label(f))
                .collect(),
            fields,
            on_topic,
            mentions: results.len() - on_topic,
            nearest,
        });
    }
    // The generic embedding floor is for a single topic. Preserve both
    // halves of a mixed search within the same region and eligibility tier.
    if intent.study_focus.is_some() {
        let uncertain = |r: &SearchResult| r.study_group == Some("응시료 · 대상 시험 확인");
        results.sort_by_key(|r| {
            (
                !r.outside_region.is_empty(),
                r.youth_fit_label.is_some(),
                uncertain(r),
            )
        });
        if let Some(first) = results.first() {
            if let Some(index) = results.iter().position(|r| {
                r.study_group != first.study_group
                    && !uncertain(r)
                    && r.outside_region == first.outside_region
                    && r.youth_fit_label == first.youth_fit_label
                    && r.amount_unread == first.amount_unread
                    && r.item.eligibility_status == first.item.eligibility_status
            }) {
                results[1..=index].rotate_right(1);
            }
        }
    } else if let Some((relevance, query, words)) = rerank {
        // Tiers: the rules' topic groups, in their order.
        let mut tier = 0u8;
        let candidates: Vec<crate::services::relevance::Candidate<'_>> = results
            .iter()
            .enumerate()
            .map(|(i, r)| {
                if i > 0
                    && (results[i - 1].topic_match != r.topic_match
                        || results[i - 1].route != r.route)
                {
                    tier = tier.saturating_add(1);
                }
                crate::services::relevance::Candidate {
                    id: r.item.program_id,
                    title: &r.item.title,
                    summary: meta.get(&r.item.program_id).and_then(|m| m.0.as_deref()),
                    tier,
                }
            })
            .collect();
        // The floor only with keywords and no deadline window.
        let may_drop =
            !response.intent.keywords.is_empty() && response.intent.deadline_within_days.is_none();
        let order = relevance
            .rerank_with(query, words, &candidates, may_drop)
            .order;
        let mut slots: Vec<Option<SearchResult>> = results.into_iter().map(Some).collect();
        results = order.into_iter().filter_map(|i| slots[i].take()).collect();
    }
    // Words of the question's own no listed row matches (a field search).
    if !words_only && intent.study_focus.is_none() {
        response.unmatched_words = asked_words
            .into_iter()
            .filter(|(word, forms)| {
                forms.iter().any(|f| vocabulary.contains(f.as_str()))
                    && !results.iter().any(|r| r.matched_keywords.contains(word))
            })
            .map(|(word, _)| word)
            .collect();
    }
    // The one that closes first, among the rows that answer the question:
    // on topic (never a summary-only mention) and in the searched region
    // (PR #20 review H2: a welfare row mentioning 주거 won by closing first).
    if response.intent.earliest {
        results.retain(|r| {
            r.topic_match.is_none_or(TopicMatch::on_topic) && r.outside_region.is_empty()
        });
        results.sort_by_key(|r| r.deadline_days);
        results.truncate(1);
    }
    response.total_candidates = results.len();
    results.truncate(MAX_RESULTS);
    response.not_found = results.is_empty();
    response.results = results;
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use mazimi_core::models::{FilterSummary, RecommendationItem};

    fn item(reasons: &[&str]) -> RecommendationItem {
        RecommendationItem {
            eligibility_status: "unknown".into(),
            program_id: Uuid::new_v4(),
            title: "대구 청년 월세 지원".into(),
            title_display: String::new(),
            program_type: "policy".into(),
            summary_display: None,
            provider_name: None,
            company_name: None,
            match_score: 50,
            benefit_amount_monthly: None,
            benefit_amount_semester: None,
            deadline: None,
            reasons: reasons.iter().map(|r| (*r).to_owned()).collect(),
            missing_checks: vec![],
            official_url: None,
            application_method: None,
            submission_documents: None,
            screening_method: None,
            evidence: vec![],
            conditions_verified: false,
            verified: false,
            remaining_checks: Vec::new(),
            district_scope_pending: false,
            window: None,
            categories: Default::default(),
            conditions: Default::default(),
            place: Default::default(),
            closing_week: None,
        }
    }

    fn titled(title: &str, field: Option<&str>) -> RecommendationItem {
        let mut row = item(&[]);
        row.title = title.into();
        row.categories.field_category = field.map(str::to_owned);
        row
    }

    fn search_rows(args: mazimi_core::agent::SearchArgs, rows: Vec<RecommendationItem>) -> Search {
        let candidates = Candidates {
            key: (String::new(), None, String::new()),
            scope: None,
            enrollment: None,
            facts: HashMap::new(),
            items: rows,
            filter_summary: FilterSummary::default(),
            meta: HashMap::new(),
            regions: HashMap::new(),
            gate: youth_fit::GateProfile::default(),
            region: "busan",
            saved: Some("busan"),
            once_amounts: HashMap::new(),
        };
        filter_candidates(empty(intent::from_parts(&args)), candidates, None)
    }

    fn titles(search: &Search) -> Vec<&str> {
        search
            .results
            .iter()
            .map(|r| r.item.title.as_str())
            .collect()
    }

    #[test]
    fn transit_costs_need_more_than_an_overlapping_category() {
        assert!(!fare_evidence("활동비 지원 (교통비 제외)", None));
        let query = crate::agent::args::search("교통비 지원 혜택 추천해줘", true);
        assert!(fare_only(&intent::from_parts(&query)), "{query:?}");
        let rows = search_rows(
            query,
            vec![
                titled("서울청년 문화패스", Some("living")),
                titled("공동생활가정 보호", Some("living")),
                titled("대학생 교통비 환급", Some("living")),
            ],
        );
        assert_eq!(titles(&rows), ["대학생 교통비 환급"]);
        assert!(fare_evidence(
            "청년 이동 지원",
            Some("대중교통 요금을 환급해 드립니다")
        ));
        assert!(!fare_evidence("장애인 보조기기 구입", Some("교통비 제외")));
        assert!(!fare_only(&intent::parse("교통비랑 월세 지원 찾아줘")));
    }

    #[test]
    fn direct_title_words_beat_broad_synonyms_and_false_substrings() {
        let rows = |field: &str, word: &str, a: &str, b: &str| {
            search_rows(
                mazimi_core::agent::SearchArgs {
                    fields: vec![field.into()],
                    keywords: vec![word.into()],
                    ..Default::default()
                },
                vec![titled(a, None), titled(b, None)],
            )
        };
        let care = search_rows(
            mazimi_core::agent::SearchArgs {
                keywords: vec!["거동".into(), "간병비".into()],
                ..Default::default()
            },
            vec![
                titled("거동불편 어르신 식사배달", None),
                titled("간병비 지급", None),
            ],
        );
        assert_eq!(titles(&care)[0], "간병비 지급");
        let bus = rows("living", "버스", "커피 멤버스 적립", "시내버스 환급");
        assert_eq!(titles(&bus), ["시내버스 환급"]);
        let rent = rows("housing", "월세", "주거안전 지원", "청년 월세 지원");
        assert_eq!(titles(&rent)[0], "청년 월세 지원");
        let books = search_rows(
            mazimi_core::agent::SearchArgs {
                keywords: vec!["책".into()],
                ..Default::default()
            },
            vec![
                titled("청년 정책 지원", None),
                titled("청소년 도서 구입비", None),
            ],
        );
        assert_eq!(titles(&books), ["청소년 도서 구입비"]);
    }

    /// QA B3: a word no row has (a leftover ending, "맞으") no longer
    /// empties a field search: words rank, they never AND-filter.
    #[test]
    fn keywords_rank_a_field_search_and_never_filter_it() {
        let args = mazimi_core::agent::SearchArgs {
            fields: vec!["housing".into()],
            keywords: vec!["월세".into(), "맞으".into()],
            ..Default::default()
        };
        let found = search_rows(
            args,
            vec![
                titled("청년 이사비 지원", Some("housing")),
                titled("청년 월세 지원", Some("housing")),
            ],
        );
        assert_eq!(titles(&found), ["청년 월세 지원", "청년 이사비 지원"]);
        assert!(!found.not_found);
    }

    /// QA B3, B12: with words alone, a row must match one of them (an OR,
    /// so a junk word does not empty the search), and nothing matching is an
    /// honest "not found", never the profile's unrelated rows.
    #[test]
    fn a_words_only_search_lists_matching_rows_or_nothing() {
        let rows = || {
            vec![
                titled("청소년 상담 지원", Some("welfare")),
                titled("청년 월세 지원", Some("housing")),
            ]
        };
        let either = mazimi_core::agent::SearchArgs {
            keywords: vec!["돈이".into(), "월세".into()],
            ..Default::default()
        };
        assert_eq!(titles(&search_rows(either, rows())), ["청년 월세 지원"]);
        let none = mazimi_core::agent::SearchArgs {
            keywords: vec!["카카오".into()],
            ..Default::default()
        };
        let found = search_rows(none, rows());
        assert!(found.results.is_empty() && found.not_found);
        // A summary mention is no match for words alone, and a programme
        // type ("지원금": policy) is no topic.
        let mut mentioned = titled("청소년상담1388 온라인상담 지원", Some("welfare"));
        mentioned.program_id = Uuid::from_u128(7);
        let mut meta = HashMap::new();
        meta.insert(
            mentioned.program_id,
            (
                Some("카카오톡으로 상담해요".to_owned()),
                false,
                None,
                None,
                Default::default(),
            ),
        );
        let candidates = Candidates {
            key: (String::new(), None, String::new()),
            scope: None,
            enrollment: None,
            facts: HashMap::new(),
            items: vec![mentioned],
            filter_summary: FilterSummary::default(),
            meta,
            regions: HashMap::new(),
            gate: youth_fit::GateProfile::default(),
            region: "busan",
            saved: Some("busan"),
            once_amounts: HashMap::new(),
        };
        let kakao = mazimi_core::agent::SearchArgs {
            keywords: vec!["카카오".into()],
            program_types: vec!["policy".into()],
            ..Default::default()
        };
        let found = filter_candidates(empty(intent::from_parts(&kakao)), candidates, None);
        assert!(found.results.is_empty() && found.not_found);
    }

    fn closing_in(mut row: RecommendationItem, days: i64) -> RecommendationItem {
        let today = mazimi_core::seoul_date(chrono::Utc::now());
        row.deadline = Some(
            (today + chrono::Duration::days(days))
                .format("%Y-%m-%d")
                .to_string(),
        );
        row
    }

    fn with_summaries(
        rows: Vec<(RecommendationItem, Option<&str>)>,
    ) -> (Vec<RecommendationItem>, HashMap<Uuid, RowMeta>) {
        let mut meta = HashMap::new();
        let items = rows
            .into_iter()
            .map(|(mut row, summary)| {
                row.program_id = Uuid::new_v4();
                meta.insert(
                    row.program_id,
                    (
                        summary.map(str::to_owned),
                        false,
                        None,
                        None,
                        Default::default(),
                    ),
                );
                row
            })
            .collect();
        (items, meta)
    }

    fn search_meta(
        args: mazimi_core::agent::SearchArgs,
        rows: Vec<(RecommendationItem, Option<&str>)>,
    ) -> Search {
        let (items, meta) = with_summaries(rows);
        let candidates = Candidates {
            key: (String::new(), None, String::new()),
            scope: None,
            enrollment: None,
            facts: HashMap::new(),
            items,
            filter_summary: FilterSummary::default(),
            meta,
            regions: HashMap::new(),
            gate: youth_fit::GateProfile::default(),
            region: "busan",
            saved: Some("busan"),
            once_amounts: HashMap::new(),
        };
        filter_candidates(empty(intent::from_parts(&args)), candidates, None)
    }

    #[test]
    fn cost_support_is_not_a_score_requirement() {
        let found = search_meta(
            mazimi_core::agent::SearchArgs {
                study_focus: Some(mazimi_core::agent::StudyFocus::ExamCosts),
                fields: vec!["education".into()],
                keywords: vec!["토익".into()],
                ..Default::default()
            },
            vec![
                (titled("청년 채용 교육비", None), Some("토익 750점 이상")),
                (titled("어학시험 응시료 지원", None), None),
                (titled("토플 어학시험 응시료 지원", None), None),
                (titled("토익스피킹 응시료 지원", None), None),
                (titled("시험비 지원", None), Some("토익 700점 이상 채용자")),
                (
                    titled("온실가스 교육비 지원", None),
                    Some("어학능력 소지자(TOEIC 등)"),
                ),
                (
                    titled("자격시험 지원", Some("employment")),
                    Some("TOEIC 응시료 지원"),
                ),
                (titled("토익 응시비 지원", None), None),
                (titled("온라인 토익 무료 강의", None), None),
                (
                    titled("청년 취업 역량 강화", None),
                    Some("면접대비반, 토익특강"),
                ),
            ],
        );
        let groups: Vec<_> = found.results.iter().filter_map(|r| r.study_group).collect();
        // Mix the top two, then respect the normal relevance order.
        assert_eq!(groups.len(), 5);
        assert_eq!(&groups[..2], ["응시료", "강의·교재"]);
        assert_eq!(groups.last(), Some(&"응시료 · 대상 시험 확인"));
        let mut matches: Vec<_> = found
            .results
            .iter()
            .map(|r| (r.item.title.as_str(), r.study_group.unwrap()))
            .collect();
        matches.sort();
        let mut expected = vec![
            ("자격시험 지원", "응시료"),
            ("토익 응시비 지원", "응시료"),
            ("온라인 토익 무료 강의", "강의·교재"),
            ("청년 취업 역량 강화", "강의·교재"),
            ("어학시험 응시료 지원", "응시료 · 대상 시험 확인"),
        ];
        expected.sort();
        assert_eq!(matches, expected);
    }

    #[test]
    fn exam_support_collapses_an_identical_record_but_keeps_other_regions() {
        let args = mazimi_core::agent::SearchArgs {
            study_focus: Some(mazimi_core::agent::StudyFocus::ExamCosts),
            fields: vec!["education".into()],
            keywords: vec!["토익".into()],
            ..Default::default()
        };
        let row = |id| {
            let mut r = titled("토익 응시료 지원", None);
            r.official_url = Some(format!("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{id}"));
            (r, None)
        };
        let found = search_meta(args, vec![row(12), row(12), row(13)]);
        assert_eq!(found.results.len(), 2);
        assert_ne!(
            found.results[0].item.official_url,
            found.results[1].item.official_url
        );
    }

    #[test]
    fn student_search_mixes_categories_and_omits_unrelated_education() {
        let found = search_meta(
            mazimi_core::agent::SearchArgs {
                study_focus: Some(mazimi_core::agent::StudyFocus::StudentBenefits),
                fields: vec!["education".into()],
                keywords: vec!["장학금".into()],
                ..Default::default()
            },
            vec![
                (titled("학기 장학금", None), None),
                (titled("성적 장학금", None), None),
                (titled("청년 취업 교육", Some("education")), None),
                (titled("대학생 교통 할인", Some("transport")), None),
            ],
        );
        let groups: Vec<_> = found.results.iter().filter_map(|r| r.study_group).collect();
        assert_eq!(groups, ["장학금", "학생 혜택", "장학금"]);
    }

    /// PR #20 review H2: "the earliest" is the earliest row that answers the
    /// question: on topic (never a summary mention) and, with words alone,
    /// one whose title says them.
    #[test]
    fn the_earliest_is_on_topic_and_keeps_the_words() {
        let housing = mazimi_core::agent::SearchArgs {
            fields: vec!["housing".into()],
            earliest: true,
            ..Default::default()
        };
        let found = search_meta(
            housing,
            vec![
                (
                    closing_in(titled("청년 상담 지원", Some("welfare")), 3),
                    Some("주거 상담도 해요"),
                ),
                (
                    closing_in(titled("청년 월세 지원", Some("housing")), 20),
                    None,
                ),
            ],
        );
        assert_eq!(titles(&found), ["청년 월세 지원"]);
        let kakao = mazimi_core::agent::SearchArgs {
            keywords: vec!["카카오".into()],
            earliest: true,
            ..Default::default()
        };
        let found = search_meta(
            kakao,
            vec![(
                closing_in(titled("청소년 상담 지원", Some("welfare")), 2),
                None,
            )],
        );
        assert!(found.results.is_empty() && found.not_found);
    }

    /// PR #20 review H3: with no field, a deadline window keeps the words as
    /// the topic (a regression on main otherwise); with a field, the rows
    /// stay and the words no row matches are reported.
    #[test]
    fn words_stay_the_topic_without_a_field_and_are_reported_with_one() {
        let window = mazimi_core::agent::SearchArgs {
            keywords: vec!["카카오".into()],
            deadline_within_days: Some(7),
            ..Default::default()
        };
        let found = search_meta(
            window,
            vec![
                (
                    closing_in(titled("청소년 상담 지원", Some("welfare")), 3),
                    None,
                ),
                (
                    closing_in(titled("청년 월세 지원", Some("housing")), 5),
                    None,
                ),
            ],
        );
        assert!(found.results.is_empty() && found.not_found);
        let field = mazimi_core::agent::SearchArgs {
            fields: vec!["housing".into()],
            keywords: vec!["전세사기".into()],
            ..Default::default()
        };
        // The catalogue knows "전세사기" (a closed row the filters drop), but
        // no listed row has it: reported.
        let found = search_meta(
            field,
            vec![
                (titled("청년 월세 지원", Some("housing")), None),
                (
                    titled("전세사기 피해 지원 (접수마감)", Some("housing")),
                    None,
                ),
            ],
        );
        assert_eq!(titles(&found), ["청년 월세 지원"]);
        assert_eq!(found.unmatched_words, ["전세사기"]);
        // "월세 지원금 받을수잇는거 알랴줘": a token the catalogue never has
        // ("알랴줘", left in by the keyword reader) is noise: never reported,
        // so never quoted back.
        let junk = mazimi_core::agent::SearchArgs {
            fields: vec!["housing".into()],
            keywords: vec!["월세".into(), "알랴줘".into()],
            ..Default::default()
        };
        let found = search_meta(
            junk,
            vec![
                (titled("청년 월세 지원", Some("housing")), None),
                (titled("청년 이사비 지원", Some("housing")), None),
            ],
        );
        assert!(
            found.unmatched_words.is_empty(),
            "{:?}",
            found.unmatched_words
        );
        // "학비 부담 덜어주는 장학금" (held-out x08): a verb that only summary
        // prose has (here a row of another field) is not a topic, so it is
        // never quoted back either.
        let prose = mazimi_core::agent::SearchArgs {
            fields: vec!["education".into()],
            keywords: vec!["덜어주".into()],
            ..Default::default()
        };
        let found = search_meta(
            prose,
            vec![
                (titled("우수학생 장학금", Some("education")), None),
                (
                    titled("청년 월세 지원", Some("housing")),
                    Some("주거비 부담을 덜어주는 지원"),
                ),
            ],
        );
        assert_eq!(titles(&found), ["우수학생 장학금"]);
        assert!(
            found.unmatched_words.is_empty(),
            "{:?}",
            found.unmatched_words
        );
    }

    #[test]
    fn closed_titles_are_read_and_conditional_ones_are_not() {
        for title in [
            "청년 월세 지원(접수마감)",
            "[마감] 장학생 모집",
            "2026 청년 인턴 모집 마감",
            "청년 저축 - 신청 마감",
            "청년 인턴 [모집종료]",
            "청년 문화패스 (추가모집 접수마감)",
            // Re-review 5 M3 (written for that review).
            "청년 월세 지원 (사업종료)",
            // Re-review 6 L1 (written for that review): closed.
            "청년 월세 지원 사업종료",
            "청년 장학금 - 접수마감되었습니다",
            "청년 장학금 (조기 신청마감)",
            "청년 수당 사업 종료",
            // Re-review 7 L1 (written for that review): closed.
            "청년 문화 (조기 종료)",
            "청년 문화 (조기종료)",
            "청년 해외 (사업종료됨)",
            "청년 저축 (2025년 사업종료)",
            "청년 장학금 (조기마감)",
            "청년 해외 사업종료됨",
        ] {
            assert!(closed_title(title), "{title}");
        }
        for title in [
            "청년 저축 [예산소진 시 조기마감]",
            "보호종료아동 자립수당",
            "[2026년 마감] 청년 저축",
            "마감 임박 장학금",
            // Re-review 4 M2 (written for that review): open programmes.
            "청년 월세 신청 마감 연장 안내",
            "청년 월세 접수마감 연장",
            "모집 마감일 안내 - 청년 인턴",
            "청년 창업 지원 (신청 마감 2026.11.30)",
            "청년 면접수당 (예산 소진 시 접수 마감)",
            "청년 교통비 (예산소진시 모집마감)",
            "신청종료일 연장 청년 저축",
            "청년수당 신청 마감 D-3",
            "폐업(사업종료) 소상공인 재기 지원",
            "마감재 지원",
            // Re-review 5 M3 (written for that review): a date or condition
            // before the word.
            "청년 인턴 11월 30일 신청 마감",
            "청년수당 (11.30. 접수마감)",
            "청년 인턴 (12/31 모집마감)",
            "청년 문화패스 (오늘 신청마감)",
            "청년 저축 - 곧 신청 마감",
            "청년 월세 지원 (선착순 모집마감)",
            "(예산 소진될 경우 접수마감)",
            "(예산 소진 후 접수마감)",
            // Re-review 6 L1 (written for that review): open.
            "청년 일자리 (금일 신청마감)",
            "청년 교통비 (내일 접수마감)",
            "청년 교통비 (이번 주 접수마감)",
            "청년 창업 (매월 말일 접수마감)",
            "청년 월세 (당일 접수마감)",
            // Re-review 7 L1 (written for that review): open.
            "청년 대출 (월말 접수마감)",
            "청년 대출 (다음 주 접수마감)",
            "청년 대출 (모레 접수마감)",
            "청년 공간 매주 금요일 접수마감",
        ] {
            assert!(!closed_title(title), "{title}");
        }
    }

    #[test]
    fn an_amount_bound_compares_stored_amounts() {
        let amount = |title: &str, monthly: Option<i32>| {
            let mut row = titled(title, Some("living"));
            row.program_id = Uuid::new_v4();
            row.benefit_amount_monthly = monthly;
            row
        };
        let args = mazimi_core::agent::SearchArgs {
            program_types: vec!["policy".into()],
            amount_min: Some(300_000),
            amount_period: Some("monthly".into()),
            ..Default::default()
        };
        let found = search_rows(
            args,
            vec![
                amount("미등록 지원", None),
                {
                    // Round 2 (code L-6): an amount for another period is
                    // not "no amount".
                    let mut row = amount("학기 지원", None);
                    row.benefit_amount_semester = Some(1_000_000);
                    row
                },
                amount("월 20만원 지원", Some(200_000)),
                amount("월 50만원 지원", Some(500_000)),
            ],
        );
        assert_eq!(
            titles(&found),
            ["월 50만원 지원", "미등록 지원"],
            "round 3: a semester-only row is not comparable with a monthly bound"
        );
        assert!(!found.results[0].amount_unregistered);
        assert!(found.results[1].amount_unregistered);
    }
}
