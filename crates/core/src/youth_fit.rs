//! Whether a catalogue row is for a young individual (`youth_fit`).
//!
//! About a quarter of the visible 보조금24 catalogue is for farms, firms,
//! institutions or people over 40, and about a tenth is for children only
//! (relevance review 2026-10-21). Such rows are demoted, never hidden: they
//! stay searchable and reachable by link, but leave the default catalogue
//! list, the default sort and the recommendation candidates.
//!
//! The rules run in order and the first match wins:
//! - K0 (keep): a source whose every row is for students or young people.
//! - S1 (demote): `사용자구분` has neither 개인 nor 가구 (organisation;
//!   business when 소상공인 is listed), unless the title names a personal
//!   benefit, the text names pre-founders, or it names people served while
//!   the lead line names no organisation. Checked before the youth keeps: an
//!   individual cannot apply, whatever the text says about youth.
//! - Keep (never demoted):
//!   - K1: the recommender's own youth classifier ([`audience::classify`])
//!     says youth, or the title or the lead target line names young people.
//!     So a row the youth recommendations rely on is never demoted.
//!   - K2: the target text names the general public ("누구나", "전국민").
//!   - K3: the target text names pre-founders ("예비창업", "창업팀"), who are
//!     individuals.
//!   - K4: the 보조금24 personal flags name university students.
//!   - K5: the age band reaches young adults: a 보조금24 ceiling of 20-39,
//!     or a target range ending at 20-39 ("만 15~24세 청소년").
//!   - K6: 자활 programmes (low-income adults of any age).
//!   - K7: individual 귀농·귀촌 and young-farmer benefits (귀농, 귀촌,
//!     청년농, 후계농, 창업농) with no age floor above 39.
//! - D1 (disability tier): the title names 장애인, or the source's own
//!   target ([`Reserved`]) is disabled people alone, and the target lists no other group young adults
//!   belong to (한부모, families with children, pregnancy).
//! - V1 (veteran tier): 복지로 tags veterans alone, or the title names 보훈,
//!   국가유공자, 참전 and the like, with the same other-group exception, and never when discharged
//!   soldiers (제대군인) may apply. Shown to veteran-family users.
//! - S5: 진폐 (an occupational disease of retired miners).
//! - Structured 보조금24 fields:
//!   - S2: the personal `supportConditions` flags are only farm, fishery,
//!     livestock or forestry operators.
//!   - S3: the age floor (`JA0110`, else `min_age`) is 60 or more, or 40 or
//!     more and the subject of the lead line, with no OR'd young band ("6~23세 및 65세 이상") or
//!     pregnancy group. When disabled people share the floor's band ("노인·
//!     장애인", "장애인 또는 65세 이상") the row gets the disability tier (D2)
//!     instead.
//!   - S4: school-pupil-only flags (S4a), or an age ceiling (`JA0111`, else
//!     `max_age`) of 18 or less with a child noun in the title (S4b) or with
//!     no parent, pregnancy or household wording (S4c); never when the row
//!     reaches adults (대학, 학생증, 전공과, 다둥이 카드).
//!
//! Tiers: `off_target` (organisation, farm, 40+), `business_only` (shown to
//! self-employed users), `child_only` (shown to likely parents: age 25+ or a
//! household of 3+), `disability_only` and `veteran_only` (shown to users
//! with that profile flag). The catalogue list and the recommendations apply
//! the same exemptions: see [`recommendation_exclusion`] and [`demoted_sql`].
//!
//! There is no title deny-list. The relevance review proposed one (farm,
//! business, elder and facility words), but across holdouts 4-9 it was wrong
//! for 10 of the 21 rows it demoted, against 0.5-6.3% for the structured
//! rules (S2 lowest, S3 highest). 복지로 is collected in full. An explicit
//! older-only or child-only stage affects ranking here, never ingestion.
//!
//! Every [`Decision`] carries the rule that fired and the evidence it read,
//! so a stored verdict can be audited. The stored version
//! ([`classifier_version`]) digests every word list and threshold, here and
//! in [`audience`], so editing one recomputes every row with no manual step;
//! a change to the rule logic itself bumps [`CLASSIFIER_VERSION`].

use crate::audience::{
    self, contains_any, first_line, list_items, squash, youth_age_span, AudienceText, YOUTH_TERMS,
};
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

/// Bump on any change to the rule *logic*. Word lists and thresholds are
/// covered by [`classifier_version`] automatically. v2: `audience::squash`
/// folds full-width digits and signs (audit L8). v3: the veteran lexicon
/// is the statutory category list (`audience::VETERAN_TERMS`, review R-M3).
/// v4: 복지로 central rows are read for a youth signal by [`CENTRAL_TARGET_KEY`].
/// v5: D1, V1 and S5 read one structured target ([`Reserved`]) for 보조금24
/// and 복지로 alike. v6: S4a needs more than the three pupil flags where the
/// notice names no school level ([`says_pupils`]).
pub const CLASSIFIER_VERSION: &str = "youth_fit_v6";

/// The version stored with each verdict: [`CLASSIFIER_VERSION`] plus a
/// digest of every word list and threshold this module and
/// [`audience::classify`] read. Editing any of them changes the stored
/// version, so the worker recomputes every row with no manual step.
pub fn classifier_version() -> &'static str {
    static VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    VERSION.get_or_init(|| {
        let mut hasher = Sha256::new();
        for word in rule_words().iter().chain(audience::rule_words().iter()) {
            hasher.update(word.as_bytes());
            hasher.update([0x1f]);
        }
        let digest = format!("{:x}", hasher.finalize());
        format!("{CLASSIFIER_VERSION}_{}", &digest[..12])
    })
}

/// Every word list and threshold of this module, in a fixed order.
fn rule_words() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut list = |name: &str, words: &[&str]| {
        out.push(format!("#{name}"));
        out.extend(words.iter().map(|w| (*w).to_owned()));
    };
    list("raw_keys", RAW_KEYS);
    list("central_target_key", &[CENTRAL_TARGET_KEY]);
    list("keep_sources", KEEP_SOURCES);
    list("welfare_older", WELFARE_OLDER);
    list("welfare_child", WELFARE_CHILD);
    list("extra_youth_terms", EXTRA_YOUTH_TERMS);
    list("pre_founder_words", PRE_FOUNDER_WORDS);
    list("general_public", GENERAL_PUBLIC);
    list("farm_flags", FARM_FLAGS);
    list("school_flags", SCHOOL_FLAGS);
    list("parent_flags", PARENT_FLAGS);
    list("group_flags", GROUP_FLAGS);
    list("other_groups", OTHER_GROUPS);
    list("personal_flags", PERSONAL_FLAGS);
    list("personal_benefit", PERSONAL_BENEFIT);
    list("person_cues", PERSON_CUES);
    list("org_subjects", ORG_SUBJECTS);
    list("facility_titles", FACILITY_TITLES);
    list("older_words", OLDER_WORDS);
    list("child_nouns", CHILD_NOUNS);
    list("any_student_nouns", ANY_STUDENT_NOUNS);
    list("not_child_title", NOT_CHILD_TITLE);
    list("adult_pupil_terms", ADULT_PUPIL_TERMS);
    list("adult_words", ADULT_WORDS);
    list("pregnancy_words", PREGNANCY_WORDS);
    list("disabled_or", DISABLED_OR);
    list("disabled_people", DISABLED_PEOPLE);
    list("not_eligible_after", NOT_ELIGIBLE_AFTER);
    list("veteran_words", VETERAN_WORDS);
    list("returning_farmer_words", RETURNING_FARMER_WORDS);
    list("occupational_disease", OCCUPATIONAL_DISEASE);
    list("title_only_farmer_words", TITLE_ONLY_FARMER_WORDS);
    list("general_people", GENERAL_PEOPLE);
    list("recipient_words", RECIPIENT_WORDS);
    list("adult_group_words", ADULT_GROUP_WORDS);
    list("not_residents", NOT_RESIDENTS);
    list("recipient_qualifiers", RECIPIENT_QUALIFIERS);
    list("not_residents_before", NOT_RESIDENTS_BEFORE);
    list(
        "self_sufficiency_participants",
        SELF_SUFFICIENCY_PARTICIPANTS,
    );
    out.push(format!(
        "{UNIVERSITY_FLAG};{DISABLED_FLAG};{NO_RESTRICTION_FLAG};{FAMILY_CARD};\
         {SELF_SUFFICIENCY};{SELF_SUFFICIENCY_FIRM};parent{PARENT_AGE};household{PARENT_HOUSEHOLD};\
         adult{ADULT_AGE};band{YOUTH_BAND_LOW}-{YOUTH_MAX_AGE};middle{MIDDLE_AGE};senior{SENIOR_AGE};\
         child{CHILD_MAX_AGE};adult_ceiling{ADULT_CEILING_MIN};range_cap{AGE_RANGE_CAP};age_cap{AGE_CAP};\
         field{MAX_FIELD_CHARS};target{TARGET_CHARS};summary{SUMMARY_CHARS};\
         window{BEFORE_WINDOW}-{AFTER_WINDOW}"
    ));
    out
}

/// Raw-payload keys the classifier reads. The worker selects only these,
/// so a recompute never pulls whole notices.
pub const RAW_KEYS: &[&str] = &[
    "지원대상",
    "선정기준",
    "지원내용",
    "소관기관유형",
    "사용자구분",
    "서비스분야",
    "supportConditions",
    "addAplyQlfcCndCn",
    "plcyAplyMthdCn",
    "trgterIndvdlNmArray",
    "trgterIndvdlArray",
    "lifeNmArray",
    "lifeArray",
];

/// Who a 복지로 central (`national_welfare`) row is for: this key of its
/// `detail` object, the only `detail` field read. `slctCritCn` (selection
/// criteria) is left out: it names exceptions, not applicants. The local
/// catalogue carries no `detail`.
pub const CENTRAL_TARGET_KEY: &str = "tgtrDtlCn";

/// Each raw text field is read up to this many characters.
const MAX_FIELD_CHARS: usize = 4000;
/// Target and summary lengths the recommender's audience check reads.
const TARGET_CHARS: usize = 2000;
const SUMMARY_CHARS: usize = 600;
/// Age thresholds. Each is part of [`classifier_version`].
/// The first adult age ("19세 이상" is an adult floor).
const ADULT_AGE: i64 = 19;
/// The youth band a ceiling or range keeps (K5): 20 to 39.
const YOUTH_BAND_LOW: i64 = 20;
const YOUTH_MAX_AGE: i64 = 39;
/// The first age past youth: floors from here on are 40+ rows (S3).
const MIDDLE_AGE: i64 = 40;
/// A floor this high is a senior row by itself (S3).
const SENIOR_AGE: i64 = 60;
/// A ceiling up to this age is a child row (S4b, S4c).
const CHILD_MAX_AGE: i64 = 18;
/// A pupil-flagged row whose ceiling is this or more reaches adults (S4a).
const ADULT_CEILING_MIN: i64 = 20;
/// Ages at or above these are not real bounds ("120세", "200세").
const AGE_RANGE_CAP: i64 = 100;
const AGE_CAP: i64 = 150;
/// Characters around "장애인" read for an exclusion before it and a
/// preference or organisation after it.
const BEFORE_WINDOW: usize = 12;
const AFTER_WINDOW: usize = 10;

/// What a stored verdict means for the catalogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Verdict {
    /// For a young individual, or nothing says otherwise.
    Fit,
    /// Only an institution, firm, farm operator or older person applies.
    OffTarget,
    /// Only a 소상공인/사업자 applies: relevant to self-employed users.
    BusinessOnly,
    /// The beneficiary is a child (under 19).
    ChildOnly,
    /// For disabled people (alone or with seniors): shown to users whose
    /// profile has the disability flag.
    DisabilityOnly,
    /// For veterans and national-merit families: shown to users whose
    /// profile has the veteran-family flag.
    VeteranOnly,
}

impl Verdict {
    pub const ALL: [Self; 6] = [
        Self::Fit,
        Self::OffTarget,
        Self::BusinessOnly,
        Self::ChildOnly,
        Self::DisabilityOnly,
        Self::VeteranOnly,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fit => "fit",
            Self::OffTarget => "off_target",
            Self::BusinessOnly => "business_only",
            Self::ChildOnly => "child_only",
            Self::DisabilityOnly => "disability_only",
            Self::VeteranOnly => "veteran_only",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == value)
    }

    pub fn demoted(self) -> bool {
        self != Self::Fit
    }

    /// The neutral card label of a demoted row. Hedged on purpose: the
    /// classifier is wrong for a few percent of the rows it demotes.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::Fit => None,
            Self::OffTarget => Some("청년 대상이 아닐 수 있음"),
            Self::BusinessOnly => Some("사업자 대상일 수 있음"),
            Self::ChildOnly => Some("아동·청소년 대상일 수 있음"),
            Self::DisabilityOnly => Some("장애인 대상일 수 있음"),
            Self::VeteranOnly => Some("국가유공자·보훈 대상일 수 있음"),
        }
    }
}

/// Who a demoted row is for instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    Organisation,
    Business,
    FarmFishery,
    /// 40+ or senior only.
    Elder,
    Child,
    Disability,
    Veteran,
    /// A specific situation: occupational-disease patients and their
    /// families (S5).
    Other,
}

impl Target {
    pub const ALL: [Self; 8] = [
        Self::Organisation,
        Self::Business,
        Self::FarmFishery,
        Self::Elder,
        Self::Child,
        Self::Disability,
        Self::Veteran,
        Self::Other,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Organisation => "organisation",
            Self::Business => "business",
            Self::FarmFishery => "farm_fishery",
            Self::Elder => "elder",
            Self::Child => "child",
            Self::Disability => "disability",
            Self::Veteran => "veteran",
            Self::Other => "other",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == value)
    }
}

/// A stored verdict with its stored target (a reviewed pair wins): what the
/// list and the card read of a row's youth_fit decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tier {
    pub verdict: Verdict,
    pub target: Option<Target>,
}

impl Tier {
    /// The stored columns; `None` when the verdict is not one.
    pub fn parse(verdict: &str, target: Option<&str>) -> Option<Self> {
        Some(Self {
            verdict: Verdict::parse(verdict)?,
            target: target.and_then(Target::parse),
        })
    }
}

/// One verdict with the rule that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub verdict: Verdict,
    /// `None` exactly when the verdict is [`Verdict::Fit`].
    pub target: Option<Target>,
    /// Rule code: `K0`–`K6` or `none` for a kept row, `S1`, `S1b`,
    /// `S2`, `S3`, `S4a`, `S4b`, `D1`, `D2`.
    pub rule: &'static str,
    /// The value the rule read ("JA0110=65", "word=가축"), if any.
    pub evidence: Option<String>,
}

impl Decision {
    fn keep(rule: &'static str) -> Self {
        Self {
            verdict: Verdict::Fit,
            target: None,
            rule,
            evidence: None,
        }
    }

    fn demote(verdict: Verdict, target: Target, rule: &'static str, evidence: String) -> Self {
        Self {
            verdict,
            target: Some(target),
            rule,
            evidence: Some(evidence),
        }
    }
}

/// The stored columns and raw payload of one programme.
#[derive(Debug, Clone, Copy)]
pub struct ProgramFacts<'a> {
    pub source_type: &'a str,
    pub title: &'a str,
    pub summary: Option<&'a str>,
    pub min_age: Option<i32>,
    pub max_age: Option<i32>,
    /// `normalized_payload.youth_relevant` (a curator marked the row youth).
    pub curated_youth: bool,
    /// The raw payload, or any object holding at least its [`RAW_KEYS`].
    pub raw: &'a Value,
}

/// Sources whose every row is for students or young people (K0).
const KEEP_SOURCES: &[&str] = &[
    "scholarship",
    "university_official",
    "corporate_official",
    "fss_financial",
    "government_official",
];

/// Youth words kept in addition to [`YOUTH_TERMS`] (K1). 학교밖청소년
/// programmes reach 24-year-olds and are often typed org-only; 청춘 names
/// youth programmes ("28청춘창업소").
const EXTRA_YOUTH_TERMS: &[&str] = &["학교밖청소년", "청춘"];
/// Pre-founders are individuals (K3).
pub(crate) const PRE_FOUNDER_WORDS: &[&str] = &["예비창업", "창업팀"];

/// The target text names the general public (K2).
const GENERAL_PUBLIC: &[&str] = &[
    "누구나",
    "일반국민",
    "일반인",
    "주민모두",
    "전국민",
    "국민누구나",
    "모든주민",
    "모든국민",
    "구입자",
    "제한없음",
];

const FARM_FLAGS: &[&str] = &["JA0313", "JA0314", "JA0315", "JA0316"];
const SCHOOL_FLAGS: &[&str] = &["JA0317", "JA0318", "JA0319"];
const PARENT_FLAGS: &[&str] = &["JA0301", "JA0302", "JA0303"];
/// Disabled, veteran and patient flags: an age floor next to one of them is
/// one OR'd group of the band.
const GROUP_FLAGS: &[&str] = &["JA0328", "JA0329", "JA0330"];
/// University student (K4).
const UNIVERSITY_FLAG: &str = "JA0320";
/// Disabled person (D1, D2).
const DISABLED_FLAG: &str = "JA0328";
/// Title words naming veterans and national-merit families (V1): the
/// audience lexicon.
const VETERAN_WORDS: &[&str] = audience::VETERAN_TERMS;
/// Individual 귀농·귀촌 settlement and young-farmer benefits are youth
/// relevant (K7), unless an age floor above 39 applies.
const RETURNING_FARMER_WORDS: &[&str] = &["귀농", "귀촌", "청년농"];
/// Young-farmer words that keep a row only from its title (K7).
const TITLE_ONLY_FARMER_WORDS: &[&str] = &["후계농", "창업농"];
/// People who are not disabled, named next to a disability flag (D1) or a
/// child age ceiling (S4c): the row is not for that group alone. 주민 is
/// read by [`names_residents`] ("주민등록" is not a resident).
const GENERAL_PEOPLE: &[&str] = &["일반시민", "일반주민", "관심있는", "관심이있는"];
/// Benefit recipients: on a list item with no disability word (D1, flag
/// only), they are a group of their own ("65세 이상, 장애인, 수급자").
const RECIPIENT_WORDS: &[&str] = &["수급자", "수급권자"];
/// Words that tie recipients to a disability on the same list item.
/// ("수급자의 수선유지급여" names a benefit, "제외" an exclusion).
const RECIPIENT_QUALIFIERS: &[&str] = &["장애", "중", "으로", "수급자의", "제외"];
/// What "주민" heads when it does not name residents (주민등록, 주민센터).
const NOT_RESIDENTS: &[&str] = &["등록", "센터", "번호", "자치", "에게", "우선"];
/// What precedes "주민" when it names a group, not residents (북한이탈주민).
const NOT_RESIDENTS_BEFORE: &[&str] = &["이탈"];
/// Adult groups next to a child age ceiling (S4c): "노인(만60세이상)".
const ADULT_GROUP_WORDS: &[&str] = &["노인", "어르신"];
/// Occupational diseases of retired workers (S5): 진폐 (pneumoconiosis).
const OCCUPATIONAL_DISEASE: &[&str] = &["진폐"];
/// Groups young adults belong to that a disability row may also list
/// ("독거노인, 한부모, 장애인 세대"): such a row is not for disabled people
/// only, so it gets no disability tier.
const OTHER_GROUPS: &[&str] = &[
    "한부모",
    "부자가정",
    "모자가정",
    "조손",
    "소년소녀",
    "다자녀",
    "자녀",
    "임산부",
    "임신부",
    "영유아",
];
/// "해당사항없음": the flags do not restrict anyone.
const NO_RESTRICTION_FLAG: &str = "JA0322";
/// The personal `supportConditions` flags.
const PERSONAL_FLAGS: &[&str] = &[
    "JA0301", "JA0302", "JA0303", "JA0313", "JA0314", "JA0315", "JA0316", "JA0317", "JA0318",
    "JA0319", "JA0320", "JA0326", "JA0327", "JA0328", "JA0329", "JA0330",
];

/// A title naming a personal benefit keeps an org-only row (S1 exception).
const PERSONAL_BENEFIT: &[&str] = &[
    "장학",
    "학자금",
    "자녀",
    "교육비",
    "수당",
    "육영",
    "창조기업",
];
/// People an org-typed row still serves ("관내 주민", "저소득층"): with no
/// organisation named in the lead line, S1 keeps the row. 보조금24 types
/// some personal services 법인/시설/단체 (food banks, facility discounts).
const PERSON_CUES: &[&str] = &[
    "개인",
    "주민",
    "시민",
    "도민",
    "군민",
    "구민",
    "일반인",
    "청소년",
    "저소득",
    "취약계층",
    "수급자",
    "차상위",
    "이용자",
    "소비자",
    "누구나",
];
/// Titles about running a facility ("청소년 수련시설 운영 지원"): the
/// facility applies, so 청소년 there names its users, not the applicant.
const FACILITY_TITLES: &[&str] = &["운영"];
/// An organisation as the subject of the lead target line.
const ORG_SUBJECTS: &[&str] = &[
    "수련관",
    "수련시설",
    "문화의집",
    "개발원",
    "사업주",
    "기업",
    "법인",
    "단체",
    "시설",
    "기관",
    "업체",
    "사업자",
    "조합",
    "협회",
    "지자체",
    "지방자치단체",
    "시군구",
    "시·군·구",
    "학교",
    "어린이집",
    "센터",
    "경영체",
    "작목반",
    "사업장",
    "농가",
    "소상공인",
    "운영자",
    "공동체",
    "마을",
    "아파트",
    "상인",
    "시장",
];
/// Subject words of an age floor (S3).
const OLDER_WORDS: &[&str] = &[
    "어르신",
    "노인",
    "고령",
    "경로",
    "중장년",
    "신중년",
    "효도",
    "효행",
    "장수",
    "100세",
];
const CHILD_NOUNS: &[&str] = &[
    "아동",
    "어린이",
    "영유아",
    "유아",
    "초등",
    "중학",
    "고등",
    "학생",
    "청소년",
    "입학",
    "교복",
    "학교",
];
/// A child-band title that still faces a parent or a care leaver (S4b).
const NOT_CHILD_TITLE: &[&str] = &["자립", "퇴소", "보호종료", "양육", "부모", "대학"];
/// Target words that reach adults on a pupil-flagged row: a 학생증 holder
/// may be a university student, 전공과 is post-secondary special education.
const ADULT_PUPIL_TERMS: &[&str] = &["학생증", "전공과"];
/// 다둥이 행복카드 is held by the parents of a large family.
const FAMILY_CARD: &str = "다둥이";

/// `raw->>'key'`: a string as is, any other non-null value as JSON text,
/// cut to [`MAX_FIELD_CHARS`].
fn raw_text(raw: &Value, key: &str) -> Option<String> {
    let text = match raw.get(key)? {
        Value::Null => return None,
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    Some(text.chars().take(MAX_FIELD_CHARS).collect())
}

/// Python-`int()`-like reading of a `supportConditions` value.
fn int_value(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn joined(parts: [Option<&str>; 2], limit: usize) -> Option<String> {
    let parts: Vec<&str> = parts.into_iter().flatten().collect();
    if parts.is_empty() {
        return None;
    }
    Some(parts.join("\n").chars().take(limit).collect())
}

/// [`CENTRAL_TARGET_KEY`] of a `national_welfare` row.
fn central_target(source_type: &str, raw: &Value) -> Option<String> {
    (source_type == "national_welfare")
        .then(|| raw_text(raw.get("detail")?, CENTRAL_TARGET_KEY))
        .flatten()
}

/// 복지로's local and central catalogues: groups come as tags, not flags.
fn is_welfare(source_type: &str) -> bool {
    matches!(source_type, "local_welfare" | "national_welfare")
}

const TAG_DISABLED: &str = "장애인";
const TAG_VETERAN: &str = "보훈대상자";
const TAG_LOW_INCOME: &str = "저소득";

/// The groups a row is reserved for by its structured target alone:
/// 보조금24's personal flags or 복지로's target tags.
#[derive(Debug, Default)]
struct Reserved {
    /// Disabled people and nobody else.
    disabled: bool,
    /// Veterans and their families and nobody else.
    veteran: bool,
    /// Another group is named that young adults may belong to.
    others: bool,
}

impl Reserved {
    fn of(p: &ProgramFacts, f: &Fields, title: &str) -> Self {
        if !is_welfare(p.source_type) {
            // The veteran flag alone also marks discount lists that name
            // 국가유공자 among many other groups: it reserves nothing.
            let conditions = Conditions::of(p);
            return Self {
                disabled: conditions.restricted()
                    && conditions.on().iter().all(|k| *k == DISABLED_FLAG),
                ..Self::default()
            };
        }
        let tags: Vec<&str> = f
            .tags
            .as_deref()
            .unwrap_or("")
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect();
        Self {
            // 장애인 alone is also set on health insurance and mobility
            // rows for everyone in need: the title has to say it too.
            disabled: tags == [TAG_DISABLED] && title.contains("장애"),
            veteran: tags == [TAG_VETERAN],
            others: tags
                .iter()
                .any(|t| ![TAG_DISABLED, TAG_VETERAN, TAG_LOW_INCOME].contains(t)),
        }
    }
}

/// The text fields read from the raw payload.
struct Fields {
    target: Option<String>,
    selection: Option<String>,
    /// [`CENTRAL_TARGET_KEY`].
    central: Option<String>,
    benefit: Option<String>,
    operator_kind: Option<String>,
    kinds: Option<String>,
    service_field: Option<String>,
    youth_extra: Option<String>,
    youth_method: Option<String>,
    tags: Option<String>,
    life: Option<String>,
}

impl Fields {
    fn read(source_type: &str, raw: &Value) -> Self {
        let gov = source_type == "gov_benefits";
        let welfare = is_welfare(source_type);
        let youth = source_type == "youth_center";
        let pick = |on: bool, key: &str| if on { raw_text(raw, key) } else { None };
        Self {
            target: pick(gov, "지원대상"),
            central: central_target(source_type, raw),
            selection: pick(gov, "선정기준"),
            benefit: pick(gov, "지원내용"),
            operator_kind: pick(gov, "소관기관유형"),
            kinds: pick(gov, "사용자구분"),
            service_field: pick(gov, "서비스분야"),
            youth_extra: pick(youth, "addAplyQlfcCndCn"),
            youth_method: pick(youth, "plcyAplyMthdCn"),
            tags: pick(welfare, "trgterIndvdlNmArray")
                .or_else(|| pick(welfare, "trgterIndvdlArray")),
            life: pick(welfare, "lifeNmArray").or_else(|| pick(welfare, "lifeArray")),
        }
    }
}

/// The recommender's youth verdict for the same row.
fn recommender_youth(p: &ProgramFacts, f: &Fields) -> bool {
    recommender_audience(p, f).youth
}

/// The recommender's audience reading of a row: the same text, cut the same
/// way as the API's `AUDIENCE_COLUMNS` (target 2,000, summary 600).
fn recommender_audience(p: &ProgramFacts, f: &Fields) -> audience::Audience {
    let target = match p.source_type {
        "gov_benefits" => joined([f.target.as_deref(), f.selection.as_deref()], TARGET_CHARS),
        "national_welfare" => joined([f.central.as_deref(), None], TARGET_CHARS),
        "youth_center" => joined(
            [f.youth_extra.as_deref(), f.youth_method.as_deref()],
            TARGET_CHARS,
        ),
        _ => None,
    };
    let summary: Option<String> = p.summary.map(|s| s.chars().take(SUMMARY_CHARS).collect());
    audience::classify(&AudienceText {
        source_type: p.source_type,
        title: p.title,
        summary: summary.as_deref(),
        target: target.as_deref(),
        applicant_kinds: f.kinds.as_deref(),
        target_tags: f.tags.as_deref(),
        life_stages: f.life.as_deref(),
        min_age: p.min_age,
        max_age: p.max_age,
        age_ways: Default::default(),
        curated_youth: p.curated_youth,
    })
}

/// [`audience::classify`] of a loaded programme, read as the list reads its
/// `AUDIENCE_COLUMNS`: what [`audience::membership`] takes on the assistant
/// card, where the row is loaded whole.
pub fn program_audience(program: &crate::models::Program) -> audience::Audience {
    let raw = program.raw_payload.clone().unwrap_or(Value::Null);
    let facts = ProgramFacts {
        source_type: &program.source_type,
        title: &program.title,
        summary: program.summary.as_deref(),
        min_age: program.min_age,
        max_age: program.max_age,
        curated_youth: program
            .normalized_payload
            .as_ref()
            .and_then(|p| p.get("youth_relevant"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        raw: &raw,
    };
    let fields = Fields::read(facts.source_type, facts.raw);
    let mut audience = recommender_audience(&facts, &fields);
    audience.age_ways = audience::age_ways(program);
    audience.holder = program
        .holder_requirement
        .as_deref()
        .and_then(crate::holder::Holder::parse);
    audience.holder_unreadable =
        crate::holder::Holder::unreadable(program.holder_requirement.as_deref());
    audience
}

const WELFARE_OLDER: &[&str] = &["노년", "중장년"];
// 청소년 can include university students. Pregnancy is not age-specific.
const WELFARE_CHILD: &[&str] = &["영유아", "아동"];

/// Only a non-empty, consistently restricted life-stage list is enough.
/// Keep missing, mixed or unknown tags open. A positive youth signal in
/// the notice takes precedence, including when the upstream tag is wrong.
fn welfare_stage(stages: &str) -> Option<Decision> {
    let mut listed = stages
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .peekable();
    listed.peek()?;
    if listed.clone().all(|s| WELFARE_OLDER.contains(&s)) {
        Some(Decision::demote(
            Verdict::OffTarget,
            Target::Elder,
            "W1",
            "older life stages only".into(),
        ))
    } else if listed.all(|s| WELFARE_CHILD.contains(&s)) {
        Some(Decision::demote(
            Verdict::ChildOnly,
            Target::Child,
            "W2",
            "child life stages only".into(),
        ))
    } else {
        None
    }
}

pub fn classify(p: &ProgramFacts) -> Decision {
    if KEEP_SOURCES.contains(&p.source_type) {
        return Decision::keep("K0");
    }
    let gov = p.source_type == "gov_benefits";
    let welfare = is_welfare(p.source_type);
    let f = Fields::read(p.source_type, p.raw);
    let title = squash(p.title);
    let lead = squash(first_line(
        f.target
            .as_deref()
            .or(f.youth_extra.as_deref())
            .unwrap_or(""),
    ));
    let target = squash(f.target.as_deref().unwrap_or(""));
    let target_all = format!("{target}{}", squash(f.selection.as_deref().unwrap_or("")));
    // No individual can apply: demoted even when the text names youth.
    if gov {
        let summary: String = squash(p.summary.unwrap_or(""))
            .chars()
            .take(SUMMARY_CHARS)
            .collect();
        if let Some(decision) = applicant_rule(&f, &title, &lead, &target_all, &summary) {
            return decision;
        }
    }
    let youth_named = p.curated_youth
        || contains_any(&title, YOUTH_TERMS)
        || contains_any(&title, EXTRA_YOUTH_TERMS)
        || contains_any(&lead, YOUTH_TERMS)
        || contains_any(&lead, EXTRA_YOUTH_TERMS)
        || youth_age_span(&title)
        || youth_age_span(&lead);
    if youth_named || recommender_youth(p, &f) {
        return Decision::keep("K1");
    }
    if let Some(decision) = f.life.as_deref().and_then(welfare_stage) {
        return decision;
    }
    if contains_any(&target_all, GENERAL_PUBLIC) {
        return Decision::keep("K2");
    }
    if contains_any(&target_all, PRE_FOUNDER_WORDS) {
        return Decision::keep("K3");
    }
    let conditions = Conditions::of(p);
    if gov && conditions.restricted() && conditions.flag(UNIVERSITY_FLAG) {
        return Decision::keep("K4");
    }
    if gov {
        let floor = int_value(conditions.get("JA0110"));
        let ceiling = int_value(conditions.get("JA0111"));
        if ceiling.is_some_and(|hi| {
            (YOUTH_BAND_LOW..=YOUTH_MAX_AGE).contains(&hi) && floor.is_none_or(|lo| lo <= hi)
        }) {
            return Decision::keep("K5");
        }
    }
    if youth_range(&target_all) {
        return Decision::keep("K5");
    }
    if (title.contains(SELF_SUFFICIENCY) && !title.contains(SELF_SUFFICIENCY_FIRM))
        || contains_any(&target_all, SELF_SUFFICIENCY_PARTICIPANTS)
    {
        return Decision::keep("K6");
    }
    let floor = gov
        .then(|| int_value(conditions.get("JA0110")))
        .flatten()
        .or(p.min_age.map(i64::from));
    // 귀농·귀촌 may be named anywhere; 후계농·창업농 only in the title
    // ("기본형 공익직불금" lists 후계농업경영인 among every farmer).
    if (contains_any(&format!("{title}{target_all}"), RETURNING_FARMER_WORDS)
        || contains_any(&title, TITLE_ONLY_FARMER_WORDS))
        && floor.is_none_or(|lo| lo <= YOUTH_MAX_AGE)
    {
        return Decision::keep("K7");
    }
    // Who the source reserves the row for, from its own codes or tags (one
    // reading for every source), and the text that may name others too.
    let reserved = Reserved::of(p, &f, &title);
    if gov || welfare {
        let raw_target = [
            f.target.as_deref(),
            f.selection.as_deref(),
            f.central.as_deref(),
            p.summary.filter(|_| welfare),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
        let target_all = squash(&raw_target);
        let titled = names_disability(&title);
        if (titled || reserved.disabled)
            && !reserved.others
            && !contains_any(&target_all, OTHER_GROUPS)
            && !names_general_people(&raw_target)
            && (titled || !recipients_listed_alone(&raw_target))
        {
            return Decision::demote(
                Verdict::DisabilityOnly,
                Target::Disability,
                "D1",
                if !reserved.disabled {
                    "title=장애인".to_owned()
                } else if gov {
                    format!("flags={DISABLED_FLAG}")
                } else {
                    format!("tags={TAG_DISABLED}")
                },
            );
        }
        let word = VETERAN_WORDS.iter().find(|w| title.contains(*w));
        // A tag that names veterans alone settles it; a title word still
        // yields to other groups in the text. 복지로 tags discharged soldiers
        // (제대군인) as veterans too, and they are not veteran families.
        if !audience::names_unmodelled(&format!("{title}\n{raw_target}"))
            && (reserved.veteran
                || (word.is_some() && !reserved.others && !contains_any(&target_all, OTHER_GROUPS)))
        {
            return Decision::demote(
                Verdict::VeteranOnly,
                Target::Veteran,
                "V1",
                match word {
                    Some(word) => format!("word={word}"),
                    None => format!("tags={TAG_VETERAN}"),
                },
            );
        }
        if contains_any(&format!("{title}{target_all}"), OCCUPATIONAL_DISEASE) {
            return Decision::demote(
                Verdict::OffTarget,
                Target::Other,
                "S5",
                "word=진폐".to_owned(),
            );
        }
    }
    if gov {
        if let Some(decision) = structured(p, &f, &title, &lead, &target, &target_all) {
            return decision;
        }
    }
    Decision::keep("none")
}

/// S1: `사용자구분` names neither 개인 nor 가구, unless the title names a
/// personal benefit, the text names pre-founders, or it names people served
/// while the lead line names no organisation.
fn applicant_rule(
    f: &Fields,
    title: &str,
    lead: &str,
    target_all: &str,
    summary: &str,
) -> Option<Decision> {
    let kinds: Vec<&str> = f
        .kinds
        .as_deref()
        .unwrap_or("")
        .split("||")
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .collect();
    let facility = contains_any(title, FACILITY_TITLES) || contains_any(title, ORG_SUBJECTS);
    let cues: Vec<&str> = PERSON_CUES
        .iter()
        .copied()
        .filter(|cue| !(facility && *cue == "청소년"))
        .collect();
    let serves_people =
        contains_any(&format!("{target_all}{summary}"), &cues) && !contains_any(lead, ORG_SUBJECTS);
    if kinds.is_empty()
        || kinds.iter().any(|k| *k == "개인" || *k == "가구")
        || contains_any(title, PERSONAL_BENEFIT)
        || contains_any(target_all, PRE_FOUNDER_WORDS)
        || serves_people
    {
        return None;
    }
    let evidence = format!("사용자구분={}", kinds.join("||"));
    Some(if kinds.contains(&"소상공인") {
        Decision::demote(Verdict::BusinessOnly, Target::Business, "S1b", evidence)
    } else {
        Decision::demote(Verdict::OffTarget, Target::Organisation, "S1", evidence)
    })
}

/// Pregnant women share flu shots and other services with seniors (S3).
const PREGNANCY_WORDS: &[&str] = &["임신부", "임산부"];
/// 장애 joined to another group by a conjunction ("어르신 및 장애인",
/// "노인·장애인"): disabled people of any age qualify (D2).
const DISABLED_OR: &[&str] = &[
    "및장애",
    "또는장애",
    "·장애",
    "장애인및",
    "장애인또는",
    "장애인·",
];
/// Target words that put adults on a pupil-flagged row (S4): teachers, the
/// public, care leavers who finished school, missing disabled adults.
const ADULT_WORDS: &[&str] = &[
    "교원",
    "일반인",
    "졸업자",
    "실종장애인",
    "특수교사",
    "자립지원",
];

/// 자활 (self-sufficiency work) participants are low-income adults of any
/// age, young ones included (K6): a 자활 title that is not about 자활기업
/// (firms), or a target naming the participants.
const SELF_SUFFICIENCY: &str = "자활";
const SELF_SUFFICIENCY_FIRM: &str = "자활기업";
const SELF_SUFFICIENCY_PARTICIPANTS: &[&str] = &["자활근로", "자활참여", "자활사업참여"];

/// An age range whose upper end is a young adult age ("만 15~24세 청소년",
/// "9~24세"): the band reaches people of 20-39 (K5).
fn youth_range(text: &str) -> bool {
    ages(text).windows(2).any(|pair| {
        let ((_, _, between), (upper, _, tail)) = (pair[0], pair[1]);
        let joiner = between.strip_prefix('세').unwrap_or(between);
        let joiner = joiner
            .strip_prefix(['~', '∼', '-', '–'])
            .map(|rest| rest.strip_prefix('만').unwrap_or(rest));
        joiner == Some("")
            && (YOUTH_BAND_LOW..=YOUTH_MAX_AGE).contains(&upper)
            && tail.starts_with('세')
    })
}

/// The noun for disabled adults, the audience lexicon ("연작장애" names a
/// soil problem; 장애아, 장애학생 are children and do not lift a child-only
/// row).
const DISABLED_PEOPLE: &[&str] = audience::DISABILITY_TERMS;
/// Words that, right after the noun, make it a preference, an exclusion or
/// an organisation ("장애인 우선", "청각장애인 제외", "장애인체육회").
const NOT_ELIGIBLE_AFTER: &[&str] = &[
    "제외",
    "우선",
    "우대",
    "가점",
    "체육회",
    "단체",
    "협회",
    "시설",
    "기관",
    "복지관",
];

/// The text names disabled people as eligible (D1, D2).
fn names_disability(text: &str) -> bool {
    DISABLED_PEOPLE.iter().any(|noun| {
        text.match_indices(noun).any(|(at, _)| {
            let before: String = text[..at].chars().rev().take(BEFORE_WINDOW).collect();
            let after: String = text[at + noun.len()..].chars().take(AFTER_WINDOW).collect();
            !before.contains("외제") && !contains_any(&after, NOT_ELIGIBLE_AFTER)
        })
    })
}

/// Residents of an area ("관내 주민", "지역주민"), not "주민등록",
/// "주민센터", "주민번호" or "주민자치".
fn names_residents(text: &str) -> bool {
    text.match_indices("주민").any(|(at, word)| {
        let after = &text[at + word.len()..];
        !NOT_RESIDENTS.iter().any(|w| after.starts_with(w))
            && !NOT_RESIDENTS_BEFORE.iter().any(|w| text[..at].ends_with(w))
    })
}

/// Non-disabled people named as eligible (D1): the general public or anyone
/// interested anywhere ("일반시민 무료대여", "수어에 관심 있는 관내 주민"), or
/// residents on a list item that names no disability ("장애인 중 성북구 주민"
/// are disabled residents).
fn names_general_people(raw: &str) -> bool {
    contains_any(&squash(raw), GENERAL_PEOPLE)
        || list_items(raw)
            .iter()
            .any(|item| names_residents(item) && !item.contains("장애"))
}

/// A list item names recipients as a group of their own ("만 65세 이상인 자,
/// 장애인증서 소지자, 국민기초생활보장수급자"), not "등록장애인 중 수급자" or
/// "장애인(…)으로 수급자": no disability, "중" or "으로" on the item.
fn recipients_listed_alone(raw: &str) -> bool {
    list_items(raw).iter().any(|item| {
        contains_any(item, RECIPIENT_WORDS) && !contains_any(item, RECIPIENT_QUALIFIERS)
    })
}

/// Adults named next to a child ceiling (S4c): an adult age floor
/// ("만60세이상"), seniors or residents.
fn names_adults(text: &str) -> bool {
    contains_any(text, ADULT_GROUP_WORDS)
        || names_residents(text)
        || ages(text)
            .iter()
            .any(|(age, _, tail)| *age >= ADULT_AGE && *age < AGE_CAP && tail.starts_with("세이상"))
}

/// Each ASCII digit run of `text` (no whitespace) with its byte offset and
/// the text after it up to the next digit.
fn ages(text: &str) -> Vec<(i64, usize, &str)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..]
        .find(|c: char| c.is_ascii_digit())
        .map(|i| i + at)
    {
        let len = text[start..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len() - start);
        let value = text[start..start + len].parse::<i64>().unwrap_or(i64::MAX);
        let tail_start = start + len;
        let tail_len = text[tail_start..]
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(text.len() - tail_start);
        out.push((value, start, &text[tail_start..tail_start + tail_len]));
        at = tail_start;
    }
    out
}

/// "N세" naming an age, not "N세대" (a household of N generations).
fn is_age(tail: &str) -> bool {
    tail.starts_with('세') && !tail.starts_with("세대")
}

/// An OR'd band that admits people under 40 (`text` has no whitespace):
/// an age under 40 ("6~23세 및 65세 이상", "만13세 이하 어린이"), or an upper
/// bound of 40 or more ("여자 만49세 이하") when no floor names an adult age.
fn young_band(text: &str) -> bool {
    let ages = ages(text);
    if ages
        .iter()
        .any(|(age, _, tail)| *age < MIDDLE_AGE && is_age(tail))
    {
        return true;
    }
    if ages
        .iter()
        .any(|(age, _, tail)| *age >= ADULT_AGE && tail.starts_with("세이상"))
    {
        return false;
    }
    ages.iter().any(|(age, start, tail)| {
        *age >= MIDDLE_AGE
            && (tail.starts_with("세이하") || tail.starts_with("세미만"))
            && !text[..*start].ends_with(['~', '∼', '-', '–'])
    })
}

/// A senior row that also serves people under 40 (S3).
fn serves_young(target_all: &str) -> bool {
    young_band(target_all) || contains_any(target_all, PREGNANCY_WORDS)
}

/// A pupil-flagged row whose target text reaches adults (S4): teachers, the
/// public, or an age range or bound at 19 or above ("13~19세", "9~24세").
fn reaches_adults(target: &str) -> bool {
    if contains_any(target, ADULT_WORDS) {
        return true;
    }
    let ages = ages(target);
    let range = ages.windows(2).any(|pair| {
        let ((_, _, between), (upper, _, tail)) = (pair[0], pair[1]);
        let joiner = between.strip_prefix('세').unwrap_or(between);
        let joiner = joiner
            .strip_prefix(['~', '∼', '-', '–'])
            .map(|rest| rest.strip_prefix('만').unwrap_or(rest));
        joiner == Some("") && (ADULT_AGE..AGE_RANGE_CAP).contains(&upper) && tail.starts_with('세')
    });
    range
        || ages.iter().any(|(age, _, tail)| {
            (ADULT_AGE..MIDDLE_AGE).contains(age)
                && (tail.starts_with("세이하") || tail.starts_with("세까지"))
        })
}

/// A school level below university: "초등", "고교", "초·중·고", "중3", or an
/// education office, which has pupils only ("교육청소년과" is a town's).
static SCHOOL_LEVEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "초등|중학|고등|고교|초[^가-힣]{0,3}중|중[^가-힣]{0,3}고(?:[^가-힣]|생|학)\
         |[초중고][1-6](?:학년|[^0-9%]|$)|교육지원청|교육청(?:[^소]|$)",
    )
    .expect("static pattern compiles")
});
/// University students paid by the notice: an amount or a head count of
/// their own ("대학생 1명"), not "대학생 멘토".
static UNIVERSITY_PAID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("대학생[^가-힣0-9]{0,2}각?[0-9][0-9,]*[만천백]*[원명]")
        .expect("static pattern compiles")
});
/// The nouns of [`CHILD_NOUNS`] a university student is also called by.
const ANY_STUDENT_NOUNS: &[&str] = &["학생", "학교"];

/// Whether something besides the three pupil flags says that a row flagged
/// for pupils is for them. 보조금24 providers tick 초·중·고 together for
/// "학생", so all three on a row with no age limit, from no education office,
/// and with a text that names no level do not make it one for children; nor
/// do the flags where the text pays university students as well.
fn says_pupils(p: &ProgramFacts, f: &Fields, title_target: &str, flags: usize, aged: bool) -> bool {
    let benefit = squash(f.benefit.as_deref().unwrap_or(""));
    if UNIVERSITY_PAID.is_match(&benefit) {
        return false;
    }
    let names = |text: &str| SCHOOL_LEVEL.is_match(text);
    aged || flags < SCHOOL_FLAGS.len()
        || f.operator_kind.as_deref() == Some("교육청")
        || CHILD_NOUNS
            .iter()
            .any(|noun| !ANY_STUDENT_NOUNS.contains(noun) && title_target.contains(noun))
        || names(title_target)
        || names(&benefit)
        || names(&squash(f.selection.as_deref().unwrap_or("")))
        || names(&squash(p.summary.unwrap_or("")))
}

/// The `supportConditions` object of a 보조금24 row.
struct Conditions<'a>(Option<&'a Value>);

impl<'a> Conditions<'a> {
    fn of(p: &ProgramFacts<'a>) -> Self {
        Self(p.raw.get("supportConditions").filter(|c| c.is_object()))
    }

    fn get(&self, key: &str) -> Option<&'a Value> {
        self.0.and_then(|c| c.get(key))
    }

    fn flag(&self, key: &str) -> bool {
        self.get(key).is_some_and(|v| v.as_str() == Some("Y"))
    }

    /// The personal flags that are set.
    fn on(&self) -> Vec<&'static str> {
        PERSONAL_FLAGS
            .iter()
            .copied()
            .filter(|k| self.flag(k))
            .collect()
    }

    /// Some personal flag restricts the row (and 해당사항없음 is unset).
    fn restricted(&self) -> bool {
        !self.flag(NO_RESTRICTION_FLAG) && !self.on().is_empty()
    }
}

/// S2–S4 on 보조금24 fields.
fn structured(
    p: &ProgramFacts,
    f: &Fields,
    title: &str,
    lead: &str,
    target: &str,
    target_all: &str,
) -> Option<Decision> {
    let conditions = Conditions::of(p);
    let flag = |key: &str| conditions.flag(key);
    let on = conditions.on();
    let restricted = conditions.restricted();
    let only = |set: &[&str]| on.iter().all(|k| set.contains(k));

    // A 귀촌 household need not farm.
    if restricted && only(FARM_FLAGS) && !title.contains("귀촌") && !target_all.contains("귀촌인")
    {
        return Some(Decision::demote(
            Verdict::OffTarget,
            Target::FarmFishery,
            "S2",
            format!("flags={}", on.join(",")),
        ));
    }

    let floor = int_value(conditions.get("JA0110")).or(p.min_age.map(i64::from));
    let ceiling = int_value(conditions.get("JA0111")).or(p.max_age.map(i64::from));
    if let Some(floor) = floor.filter(|lo| (MIDDLE_AGE..=AGE_CAP).contains(lo)) {
        let or_group = on.len() <= 3 && on.iter().any(|k| GROUP_FLAGS.contains(k));
        // A floor of 60 or more is the subject by itself (치매 검진 60+).
        let subject = floor >= SENIOR_AGE
            || format!("{lead}{title}").contains(&format!("{floor}세"))
            || contains_any(&format!("{title}{lead}"), OLDER_WORDS);
        // A flag counts only on a short restricted list (not 해당사항없음).
        let disabled = (restricted && on.len() <= 3 && on.contains(&DISABLED_FLAG))
            || lead.contains("장애")
            || contains_any(target_all, DISABLED_OR)
            || names_disability(target_all);
        if subject
            && !serves_young(target_all)
            && !(disabled && contains_any(target_all, OTHER_GROUPS))
        {
            // "노인·장애인": seniors and disabled people share the
            // disability tier; another OR'd group keeps the row.
            if disabled {
                return Some(Decision::demote(
                    Verdict::DisabilityOnly,
                    Target::Disability,
                    "D2",
                    format!("JA0110={floor}"),
                ));
            }
            if !or_group {
                return Some(Decision::demote(
                    Verdict::OffTarget,
                    Target::Elder,
                    "S3",
                    format!("JA0110={floor}"),
                ));
            }
        }
    }

    let title_target = format!("{title}{target}");
    let family_card = format!("{title}{lead}").contains(FAMILY_CARD);
    // An age ceiling of 20 or more on pupil flags reaches adults (a 34-year
    // disabled student); 19 is the usual ceiling of a high-school band.
    let adult_ceiling = ceiling.is_some_and(|hi| (ADULT_CEILING_MIN..AGE_RANGE_CAP).contains(&hi));
    let aged = floor.is_some_and(|lo| lo > 0) || ceiling.is_some_and(|hi| hi < AGE_RANGE_CAP);
    if restricted
        && only(SCHOOL_FLAGS)
        && says_pupils(p, f, &title_target, on.len(), aged)
        && !adult_ceiling
        && !title_target.contains("대학")
        && !contains_any(&title_target, ADULT_PUPIL_TERMS)
        && !reaches_adults(target)
        && !family_card
        && (contains_any(&title_target, CHILD_NOUNS) || title_target.contains("장학"))
    {
        return Some(Decision::demote(
            Verdict::ChildOnly,
            Target::Child,
            "S4a",
            format!("flags={}", on.join(",")),
        ));
    }
    if let Some(ceiling) = ceiling.filter(|hi| *hi <= CHILD_MAX_AGE) {
        let parent_facing = (!flag(NO_RESTRICTION_FLAG)
            && on.iter().any(|k| PARENT_FLAGS.contains(k)))
            || f.service_field.as_deref() == Some("임신·출산");
        if !parent_facing
            && !family_card
            && !contains_any(target, ADULT_PUPIL_TERMS)
            && !reaches_adults(target)
            && contains_any(title, CHILD_NOUNS)
            && !contains_any(title, NOT_CHILD_TITLE)
        {
            return Some(Decision::demote(
                Verdict::ChildOnly,
                Target::Child,
                "S4b",
                format!("JA0111={ceiling}"),
            ));
        }
        // A structured ceiling under 19 with no child noun ("아토피 치료비"):
        // still a child row unless it reaches parents or adults.
        if !parent_facing
            && !family_card
            && !contains_any(target, ADULT_PUPIL_TERMS)
            && !reaches_adults(target)
            && !contains_any(title, NOT_CHILD_TITLE)
            && !contains_any(&format!("{title}{target_all}"), PARENT_WORDS)
            && !names_adults(target_all)
        {
            return Some(Decision::demote(
                Verdict::ChildOnly,
                Target::Child,
                "S4c",
                format!("ceiling={ceiling}"),
            ));
        }
    }
    None
}

/// Words that put a parent, a pregnancy or a household on a row with a
/// child age ceiling (S4c): such a row is not for the child alone.
const PARENT_WORDS: &[&str] = &[
    "부모",
    "보호자",
    "임신",
    "임산부",
    "출산",
    "산모",
    "가정",
    "가구",
    "세대",
    "양육",
    "자녀를둔",
];

/// SHA-256 over everything [`classify`] reads. With the stored version it
/// decides whether a row needs recomputing.
pub fn input_hash(p: &ProgramFacts) -> String {
    let mut hasher = Sha256::new();
    let mut field = |value: &str| {
        hasher.update(value.as_bytes());
        hasher.update([0x1f]);
    };
    field(p.source_type);
    field(p.title);
    field(
        &p.summary
            .map(|s| s.chars().take(SUMMARY_CHARS).collect::<String>())
            .unwrap_or_default(),
    );
    field(&format!(
        "{:?}|{:?}|{}",
        p.min_age, p.max_age, p.curated_youth
    ));
    for key in RAW_KEYS {
        field(&raw_text(p.raw, key).unwrap_or_default());
    }
    field(&central_target(p.source_type, p.raw).unwrap_or_default());
    format!("{:x}", hasher.finalize())
}

/// Why a recommendation list leaves a demoted row out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exclusion {
    /// No individual applies (institution, firm).
    NotIndividual,
    /// Reserved for farm operators, older people or children.
    TargetGroup,
}

/// The profile facts the recommendation gate reads.
#[derive(Debug, Clone, Copy, Default)]
pub struct GateProfile {
    pub self_employed: bool,
    /// The profile's disability flag; `None` = not answered.
    pub has_disability: Option<bool>,
    /// The profile's veteran-family flag; `None` = not answered.
    pub veteran_family: Option<bool>,
    /// Upper reading of the user's 만 나이; `None` = unknown.
    pub age: Option<i32>,
    /// The profile's household size; `None` = not answered.
    pub household_size: Option<i32>,
    /// How many children the user has; `None` = not answered.
    pub children_count: Option<i32>,
}

/// What a row itself says about ages, for the verdicts an age decides.
#[derive(Debug, Clone, Copy, Default)]
pub struct RowAges {
    min: Option<i32>,
    max: Option<i32>,
    /// The title names the middle-aged ("중장년", "신중년").
    middle_aged: bool,
    childless: Childless,
}

/// Whether a row stored as one for children only leaves somebody without a
/// child a way in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Childless {
    /// A child who is there is the only way in.
    #[default]
    Never,
    /// A birth, an adoption or a foster child, which may be on the way, or a
    /// relative's child.
    Expecting,
    /// The text names no child, or grown-ups beside one: the stored verdict
    /// is not the row's.
    Anyone,
}

impl Childless {
    /// Read from what the row says of who it is for.
    pub fn read(title: &str, summary: &str, target: &str) -> Self {
        static PATTERNS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
            [
                "아동|영유아|영아|유아|아이|어린|미아|미숙아|소년|자녀|초등|중학|고등|중고|중·고\
                 |학생|학교|유치원|보육|신생아|양육|육아|키즈|다둥이|둘째|셋째|손자|손녀|입학\
                 |교복|출생|취학|부모|돌봄|드림스타트|1[0-9]세|(?:^|[^0-9])[0-9]세|개월",
                // Who looks after the children for pay, or any resident.
                "(?:아이돌보미|보육교사)들?(?:에게|의?처우|에대한|의식비|의?수당)\
                 |결혼이[주민](?:여성|자)(?:일자리|취업)\
                 |(?:[^탈]주민|[시도군구국]민)(?:에게|또는|을위한)|[시도군구국]민\\(",
                "조부모|손주|임신부|임산부|산모|임부|태아|예비부모|난임|출산(?:가정|예정)\
                 |양육하기를희망|위탁[가-힣&&[^아]]{0,9}(?:가정|가구|세대|부모)|조카|(?:친족|친인척)(?:포함|이|도|등)",
                "출산|출생|임신|임산부|산모|난임|신생아|입양(?:가정)?(?:축하|장려|촉진)",
            ]
            .map(|pattern| Regex::new(pattern).expect("static pattern compiles"))
        });
        static JOINS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"및|또는|(?:과|와)\s|[,·ㆍ/○\n]").expect("static pattern compiles")
        });
        let [child, grown_up, expecting, birth] = &*PATTERNS;
        let text = squash(&format!("{title}\n{summary}\n{target}"));
        let title = squash(title);
        // "6세 미만 아동 및 장애인": a group in the list of who may apply that
        // no word of its item makes a child, under a title that names none
        // ("청소년문화센터" is a place, "실종아동 등" names others). In a text
        // about a school the groups are the pupils' ("한부모가정" by 학생).
        let list = if target.trim().is_empty() {
            summary
        } else {
            target
        };
        let titled = child.is_match(&title.replace("청소년", "").replace("아동등", ""));
        let group = !titled
            && !contains_any(&text, &["학생", "학교"])
            && JOINS.split(list).map(squash).any(|item| {
                !child.is_match(&item)
                    && audience::groups_in(&item)
                        .iter()
                        .any(|group| *group != audience::Group::Child)
            });
        // "학생 및 교사", "이용아동, 어린이집, 보육교사".
        let staff = JOINS
            .split(list)
            .any(|item| matches!(squash(item).as_str(), "교사" | "보육교사" | "교직원"));
        if birth.is_match(&title) || expecting.is_match(&text) {
            Self::Expecting
        } else if !child.is_match(&text) || grown_up.is_match(&text) || group || staff {
            Self::Anyone
        } else {
            Self::Never
        }
    }
}

impl RowAges {
    pub fn new(min: Option<i32>, max: Option<i32>, title: &str) -> Self {
        let title = squash(title);
        Self {
            min,
            max,
            middle_aged: contains_any(&title, &["중장년", "신중년", "장년층"]),
            childless: Childless::Never,
        }
    }

    pub fn with(self, childless: Childless) -> Self {
        Self { childless, ..self }
    }

    /// Whether "no children" says that a row for children only is not theirs.
    pub fn needs_a_child(self) -> bool {
        self.childless == Childless::Never
    }

    /// The age from which a row for older people may be the user's: the one
    /// it states, else where the group it names begins.
    fn elder_from(self) -> i32 {
        self.min
            .filter(|min| i64::from(*min) >= MIDDLE_AGE)
            .unwrap_or(if self.middle_aged {
                MIDDLE_AGE as i32
            } else {
                SENIOR_AGE as i32
            })
    }

    /// Whether the row states up to which age it is for, and `age` is in it.
    fn is_the_child(self, age: i32) -> bool {
        self.min.is_none_or(|min| age >= min) && self.max.is_some_and(|max| age <= max)
    }
}

impl GateProfile {
    /// Without an answer about children, age [`PARENT_AGE`]+ or a household
    /// of [`PARENT_HOUSEHOLD`]+ stands in for "may be a parent".
    pub fn likely_parent(&self) -> bool {
        self.age.is_some_and(|age| age >= PARENT_AGE)
            || self
                .household_size
                .is_some_and(|size| size >= PARENT_HOUSEHOLD)
    }

    /// Whether a row for children only can be this user's: for a child they
    /// have (or may have); without one, as the child it is for.
    fn child_row(&self, ages: RowAges) -> bool {
        match self.children_count {
            None => self.likely_parent(),
            Some(0) if ages.needs_a_child() => self.age.is_some_and(|age| ages.is_the_child(age)),
            Some(0) => self.likely_parent() || self.age.is_some_and(|age| ages.is_the_child(age)),
            Some(_) => true,
        }
    }
}

/// From this age a user may be a parent (see [`GateProfile::likely_parent`]).
pub const PARENT_AGE: i32 = 25;
/// From this household size a user may be a parent.
pub const PARENT_HOUSEHOLD: i32 = 3;

/// Whether a recommendation list leaves out a row with this stored verdict.
/// A 소상공인-only row stays for a self-employed user, a child-only row for a
/// parent or a child of its age ([`GateProfile::child_row`]), a row for older
/// people from the age it states ([`RowAges::elder_from`]), and a row whose
/// target the user asked for (`requested`, see
/// [`requested_targets`]) stays.
pub fn recommendation_exclusion(
    verdict: Verdict,
    target: Option<Target>,
    profile: GateProfile,
    ages: RowAges,
    requested: &[Target],
) -> Option<Exclusion> {
    if target.is_some_and(|t| requested.contains(&t)) {
        return None;
    }
    match verdict {
        Verdict::Fit => None,
        Verdict::BusinessOnly if profile.self_employed => None,
        Verdict::BusinessOnly => Some(Exclusion::NotIndividual),
        Verdict::OffTarget => match target {
            Some(Target::Organisation | Target::Business) => Some(Exclusion::NotIndividual),
            Some(Target::Elder) if profile.age.is_some_and(|age| age >= ages.elder_from()) => None,
            _ => Some(Exclusion::TargetGroup),
        },
        Verdict::ChildOnly if profile.child_row(ages) => None,
        Verdict::ChildOnly if ages.childless == Childless::Anyone && profile.age.is_some() => None,
        Verdict::ChildOnly => Some(Exclusion::TargetGroup),
        // One group is all a verdict stores; the row may name more. Whom a
        // "no" rules out is read with the text ([`audience::outside_group`]).
        Verdict::DisabilityOnly | Verdict::VeteranOnly => None,
    }
}

/// Question words that clearly ask for one demoted target.
const REQUEST_WORDS: &[(Target, &[&str])] = &[
    (
        Target::FarmFishery,
        &[
            "농업", "농가", "농민", "농어", "축산", "가축", "어업", "어민", "어선", "수산", "양식",
            "양봉", "임업", "영농", "귀농", "귀어", "한우",
        ],
    ),
    (
        Target::Business,
        &[
            "소상공인",
            "자영업",
            "사업자",
            "중소기업",
            "가게",
            "점포",
            "사장님",
        ],
    ),
    (
        Target::Elder,
        &[
            "어르신",
            "노인",
            "부모님",
            "할머니",
            "할아버지",
            "고령",
            "경로",
            "중장년",
            "노후",
        ],
    ),
    (
        Target::Child,
        &[
            // Not a bare 아이 (아이디어) or 딸 (딸기).
            "우리아이",
            "아이교육",
            "아이돌봄",
            "아이양육",
            "아동",
            "자녀",
            "어린이",
            "영유아",
            "유아",
            "초등",
            "중학생",
            "고등학생",
            "육아",
            "학부모",
        ],
    ),
    (Target::Organisation, &["법인", "지자체"]),
    (Target::Disability, &["장애"]),
    (Target::Veteran, &["보훈", "유공자", "참전"]),
];

/// Demoted targets a free-text question clearly asks for ("축산 농가
/// 지원금", "아이 교육비"). Assistant search lists rows of these targets
/// after the others instead of leaving them out.
pub fn requested_targets(question: &str) -> Vec<Target> {
    let text = squash(question);
    REQUEST_WORDS
        .iter()
        .filter(|(_, words)| contains_any(&text, words))
        .map(|(target, _)| *target)
        .collect()
}

/// Whether a stored verdict demotes a row for this viewer, whatever ages the
/// row states.
pub fn demoted(verdict: Verdict, viewer: GateProfile) -> bool {
    recommendation_exclusion(verdict, None, viewer, RowAges::default(), &[]).is_some()
}

/// Whether a stored verdict names disabled people or veteran families, and
/// `viewer` has not said they are one.
pub fn flag_tier(verdict: Verdict, viewer: GateProfile) -> bool {
    match verdict {
        Verdict::DisabilityOnly => viewer.has_disability != Some(true),
        Verdict::VeteranOnly => viewer.veteran_family != Some(true),
        _ => false,
    }
}

/// SQL predicate: the programme `id_expr` has a stored verdict that demotes it
/// for this viewer ([`demoted`]; the API decides the ages a row states per
/// row): the same exemptions as the recommendation gate
/// ([`recommendation_exclusion`] with no requested target), so a
/// self-employed viewer keeps business rows and a likely parent child rows.
/// A reviewed verdict wins over the computed one; a row with no stored
/// verdict yet is not demoted. Binds nothing.
pub fn demoted_sql(id_expr: &str, viewer: GateProfile) -> String {
    let shown: Vec<String> = Verdict::ALL
        .into_iter()
        .filter(|v| !demoted(*v, viewer))
        .map(|v| format!("'{}'", v.as_str()))
        .collect();
    format!(
        "EXISTS (SELECT 1 FROM program_youth_fit yf_d WHERE yf_d.program_id = {id_expr} \
         AND COALESCE(yf_d.reviewed_verdict, yf_d.verdict) NOT IN ({}))",
        shown.join(", ")
    )
}

/// SQL predicate: the programme `id_expr` is stored as one for disabled
/// people or veteran families, and `viewer` has not said they are one.
pub fn flag_tier_sql(id_expr: &str, viewer: GateProfile) -> String {
    let tiers: Vec<String> = Verdict::ALL
        .into_iter()
        .filter(|v| flag_tier(*v, viewer))
        .map(|v| format!("'{}'", v.as_str()))
        .collect();
    if tiers.is_empty() {
        return "false".to_owned();
    }
    format!(
        "EXISTS (SELECT 1 FROM program_youth_fit yf_t WHERE yf_t.program_id = {id_expr} \
         AND COALESCE(yf_t.reviewed_verdict, yf_t.verdict) IN ({}))",
        tiers.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Verify finding F10 (mutation a3): the assistant card's audience
    /// carries the row's holder requirement, so an SKT-paid offer is
    /// 확인 필요 asking 통신사 when unanswered and hidden for a KT answer.
    #[test]
    fn the_assistant_card_reads_the_holder_requirement() {
        use crate::audience::{membership, AudienceProfile};
        use crate::holder::{Holder, Holdings};
        let mut program = crate::structural::test_program("corporate_benefit");
        program.source_type = "corporate_official".into();
        program.title = "SK텔레콤 · 공차 10% 할인".into();
        program.holder_requirement = Some("telecom_carrier:skt".into());
        let audience = program_audience(&program);
        assert_eq!(audience.holder, Holder::parse("telecom_carrier:skt"));
        let unanswered = AudienceProfile {
            age: Some(24),
            ..AudienceProfile::default()
        };
        let m = membership(&audience, None, &unanswered);
        assert!(!m.hides());
        assert!(m
            .checks()
            .iter()
            .any(|c| c.missing_field == Some("telecom_carrier")));
        let kt = AudienceProfile {
            holdings: Holdings::from_answers(Some("kt"), None, None),
            ..unanswered
        };
        assert!(membership(&audience, None, &kt).hides());
    }

    /// 복지로 rows carry the group as a tag: 055f42be, e3d21910, 9e58a733
    /// were served as open to everyone (audit ING-4).
    #[test]
    fn welfare_tags_reserve_a_row_as_flags_do() {
        let decide = |title: &str, summary: &str, tags: &str| {
            let raw = json!({ "trgterIndvdlNmArray": tags });
            let d = classify(&ProgramFacts {
                source_type: "local_welfare",
                title,
                summary: Some(summary),
                min_age: None,
                max_age: None,
                curated_youth: false,
                raw: &raw,
            });
            (d.rule, d.verdict)
        };
        let fit = Verdict::Fit;
        for (title, summary, tags, rule, verdict) in [
            (
                "참전유공자 사망위로금 지급",
                "",
                "보훈대상자",
                "V1",
                Verdict::VeteranOnly,
            ),
            (
                "간호수당",
                "국가유공자의 생활 안정",
                "보훈대상자",
                "V1",
                Verdict::VeteranOnly,
            ),
            (
                "장애수당 추가 지급",
                "생활안정 도모",
                "장애인",
                "D1",
                Verdict::DisabilityOnly,
            ),
            (
                "저소득층 건강보험료 지원",
                "저소득층 생활안정",
                "장애인",
                "none",
                fit,
            ),
            (
                "교통약자 특별교통수단 운영",
                "교통약자의 이동권 보장",
                "장애인",
                "none",
                fit,
            ),
            (
                "장애인·한부모 세대 지원",
                "",
                "장애인,한부모·조손",
                "none",
                fit,
            ),
            (
                "장애인 가족 지원",
                "장애인과 한부모 가정",
                "장애인",
                "none",
                fit,
            ),
            ("장애 청년 자립 지원", "", "장애인", "K1", fit),
            // 16b797ec, ed0d68cd, 7ce7e163: named to be left out.
            (
                "보훈명예수당 지원",
                "도에 주소를 둔 주요 국가보훈대상자\r\n※ 제외대상 : 보국수훈자, 제대군인",
                "보훈대상자",
                "V1",
                Verdict::VeteranOnly,
            ),
            (
                "보훈예우수당 신청",
                "용산구에 거주하는 국가보훈대상자 (제대군인은 미해당)",
                "보훈대상자",
                "V1",
                Verdict::VeteranOnly,
            ),
            (
                "국가보훈대상자 취업능력개발지원",
                "다음에 해당하는 경우 지원에서 제외합니다.\r제대군인",
                "보훈대상자",
                "V1",
                Verdict::VeteranOnly,
            ),
            // 02d20722, 36559fba, e19f07df: tagged as veterans, for
            // discharged soldiers.
            (
                "장기복무제대군인수업료지원",
                "장기복무 제대군인에 대한 교육비 지원으로 생활안정을 도모합니다.",
                "보훈대상자",
                "none",
                fit,
            ),
            (
                "장기복무제대군인 취업지원",
                "10년 이상 복무하고 전역한 장기복무 제대군인의 원활한 사회복귀를 위해 취업을 지원합니다.",
                "보훈대상자",
                "none",
                fit,
            ),
            (
                "중장기복무 제대군인 무료법률 구조지원",
                "제대군인이 사회적응 과정에서 겪는 법률문제를 대한법률구조공단을 통해 무료로 지원합니다.",
                "보훈대상자",
                "none",
                fit,
            ),
        ] {
            assert_eq!(decide(title, summary, tags), (rule, verdict), "{title}");
        }
    }

    /// 복지로's central catalogue names the applicant only in
    /// `detail.tgtrDtlCn`: 국가장학금 says 대학생 there and nowhere else.
    #[test]
    fn a_central_welfare_row_is_read_by_its_target_text() {
        let mut program = crate::structural::test_program("policy");
        program.source_type = "national_welfare".into();
        program.title = "국가장학금(Ⅰ, Ⅱ유형)".into();
        program.raw_payload = Some(json!({ "detail": {
            "tgtrDtlCn": "대한민국 국적을 소지한 국내 대학의 학자금 지원 9구간 이하 대학생 중 최소한의 성적 및 이수학점 기준을 충족하는 경우에 지원합니다.* 단, Ⅱ유형은 대학 자체기준으로 선발",
            "slctCritCn": "장애인 및 자립준비청년은 성적 기준을 적용하지 않습니다."
        } }));
        let audience = program_audience(&program);
        assert!(audience.youth);
        assert!(audience.groups.is_empty(), "{:?}", audience.groups);

        // The selection criteria name exceptions, not who applies.
        program.title = "학자금 지원".into();
        program.raw_payload = Some(json!({ "detail": {
            "tgtrDtlCn": "소득 하위 70% 가구",
            "slctCritCn": "자립준비청년은 소득 기준을 적용하지 않습니다."
        } }));
        assert!(!program_audience(&program).youth);
    }

    /// The central target is prose: a law's name, an exclusion or a group
    /// listed among others is not who the row is for.
    #[test]
    fn a_central_target_adds_a_youth_signal_and_no_reservation() {
        let read = |title: &str, tags: Option<&str>, target: &str| {
            let mut program = crate::structural::test_program("policy");
            program.source_type = "national_welfare".into();
            program.title = title.into();
            program.raw_payload = Some(json!({
                "trgterIndvdlNmArray": tags, "detail": { "tgtrDtlCn": target }
            }));
            program_audience(&program)
        };
        let audience = read(
            "아동통합서비스지원(드림스타트사업)",
            None,
            "0세 이상 12세 이하 취약계층 아동\r가족돌봄아동 등 위기아동청년 지원에 관한 법률에 따른 아동",
        );
        assert!(!audience.youth && !audience.groups.is_empty());
        let excluded = [
            "보호처분을 받은 사람\r아래 해당되는 참여자 제외됩니다.\r취업자\r대학 · 대학원생",
            "만 18세 이상인 자 ※ 고교·대학(2년제 포함) 재학생은 신청자격 제한(다만, 야간대학생은 제외)",
        ];
        for target in excluded {
            assert!(!read("취업지원사업", None, target).youth, "{target}");
        }
        let loan = read(
            "버팀목전세자금대출",
            None,
            "부부합산 연소득 5천만원 이하(출산가구 1.3억원) 무주택 세대주",
        );
        assert!(!loan.youth && loan.groups.is_empty(), "{:?}", loan.groups);
        // An exception inside brackets does not undo the applicant it follows.
        let lease = "[일반] 무주택세대구성원, 장애인\r[청년] 무주택자인 대학생, 19세~39세 청년(단, 혼인 중인 자는 제외)";
        let lease = read("기존주택 전세임대주택 지원사업", None, lease);
        assert!(lease.youth && lease.groups.is_empty());
    }

    #[test]
    fn a_changed_central_target_text_changes_the_input_hash() {
        let hash = |target: &str| {
            let raw = json!({ "detail": { "tgtrDtlCn": target } });
            input_hash(&ProgramFacts {
                source_type: "national_welfare",
                title: "학자금 지원",
                summary: None,
                min_age: None,
                max_age: None,
                curated_youth: false,
                raw: &raw,
            })
        };
        assert_ne!(hash("대학생"), hash("고령자"));
    }

    fn gov(title: &str, raw: Value) -> Decision {
        classify(&ProgramFacts {
            source_type: "gov_benefits",
            title,
            summary: None,
            min_age: None,
            max_age: None,
            curated_youth: false,
            raw: &raw,
        })
    }

    #[test]
    fn verdict_and_target_codes_round_trip() {
        for v in Verdict::ALL {
            assert_eq!(Verdict::parse(v.as_str()), Some(v));
            assert_eq!(v.label().is_some(), v.demoted());
        }
        for t in Target::ALL {
            assert_eq!(Target::parse(t.as_str()), Some(t));
        }
        assert_eq!(Verdict::parse("off"), None);
    }

    #[test]
    fn structured_rules_fire_with_auditable_evidence() {
        let d = gov(
            "가축분뇨 처리 지원",
            json!({"사용자구분": "법인/시설/단체", "지원대상": "축산농가"}),
        );
        assert_eq!(
            (d.verdict, d.target, d.rule),
            (Verdict::OffTarget, Some(Target::Organisation), "S1")
        );
        assert_eq!(d.evidence.as_deref(), Some("사용자구분=법인/시설/단체"));

        let d = gov("경영 컨설팅", json!({"사용자구분": "소상공인"}));
        assert_eq!((d.verdict, d.rule), (Verdict::BusinessOnly, "S1b"));

        let d = gov(
            "벼 재배 지원",
            json!({"사용자구분": "개인", "supportConditions": {"JA0313": "Y"}}),
        );
        assert_eq!(
            (d.verdict, d.target, d.rule),
            (Verdict::OffTarget, Some(Target::FarmFishery), "S2")
        );

        let d = gov(
            "교통비 지원",
            json!({"사용자구분": "개인", "지원대상": "만 65세 이상 주민",
                   "supportConditions": {"JA0110": 65, "JA0111": 150}}),
        );
        assert_eq!((d.rule, d.evidence.as_deref()), ("S3", Some("JA0110=65")));

        let d = gov(
            "중학교 신입생 교복 지원",
            json!({"사용자구분": "개인", "supportConditions": {"JA0318": "Y", "JA0111": "15"}}),
        );
        assert_eq!((d.verdict, d.rule), (Verdict::ChildOnly, "S4a"));
    }

    #[test]
    fn keep_overrides_win_over_every_demotion_rule() {
        // A youth word in the title keeps a row an individual applies for.
        assert_eq!(
            gov(
                "청년 창업 지원",
                json!({"사용자구분": "개인||법인/시설/단체"})
            )
            .rule,
            "K1"
        );
        assert_eq!(
            gov(
                "지역화폐 할인",
                json!({"사용자구분": "소상공인", "지원대상": "구입자 누구나"})
            )
            .rule,
            "K2"
        );
        assert_eq!(
            gov(
                "창업 교육",
                json!({"사용자구분": "소상공인", "지원대상": "소상공인 및 예비창업자"})
            )
            .rule,
            "K3"
        );
        // A farming household that need not farm.
        assert_eq!(
            gov(
                "귀촌 가구 정착 지원",
                json!({"사용자구분": "개인", "supportConditions": {"JA0313": "Y"}})
            )
            .verdict,
            Verdict::Fit
        );
        // Disabled people OR'd with seniors share the disability tier.
        assert_eq!(
            gov(
                "장애인 또는 65세 이상 이동 지원",
                json!({"사용자구분": "개인",
                "지원대상": "장애인 또는 65세 이상",
                "supportConditions": {"JA0110": 65}})
            )
            .verdict,
            Verdict::DisabilityOnly
        );
        let scholarship = classify(&ProgramFacts {
            source_type: "scholarship",
            title: "축산 장학금",
            summary: None,
            min_age: None,
            max_age: None,
            curated_youth: false,
            raw: &json!({}),
        });
        assert_eq!(scholarship.rule, "K0");
    }

    #[test]
    fn welfare_life_stage_changes_relevance_only_on_strong_evidence() {
        let check = |title: &str, summary: &str, stage: Option<&str>, expected| {
            for (source_type, key) in [
                ("local_welfare", "lifeNmArray"),
                ("national_welfare", "lifeArray"),
            ] {
                let d = classify(&ProgramFacts {
                    source_type,
                    title,
                    summary: Some(summary),
                    raw: &json!({(key): stage}),
                    min_age: None,
                    max_age: None,
                    curated_youth: false,
                });
                assert_eq!(d.verdict, expected, "{source_type} {title} {stage:?}");
            }
        };
        check("국가장학금(Ⅰ, Ⅱ유형)", "", None, Verdict::Fit);
        check(
            "청년 자격증 시험 응시료 지원",
            "",
            Some("중장년"),
            Verdict::Fit,
        );
        check("장학금", "재학 중인 대학생", Some("중장년"), Verdict::Fit);
        check("돌봄", "", Some("노년, 중장년"), Verdict::OffTarget);
        check("돌봄", "", Some("아동, 영유아"), Verdict::ChildOnly);
        for stage in [
            "",
            " , ",
            "아동,청소년",
            "영유아,임신 · 출산",
            "청년,노년",
            "중장년,기타",
        ] {
            check("생활비", "", Some(stage), Verdict::Fit);
        }
    }

    #[test]
    fn titles_alone_never_demote() {
        let welfare = classify(&ProgramFacts {
            source_type: "local_welfare",
            title: "어르신 교통비",
            summary: None,
            min_age: None,
            max_age: None,
            curated_youth: false,
            raw: &json!({}),
        });
        assert_eq!((welfare.verdict, welfare.rule), (Verdict::Fit, "none"));
        assert_eq!(
            gov("임산부 친환경농산물 꾸러미", json!({"사용자구분": "개인"})).verdict,
            Verdict::Fit
        );
        assert_eq!(
            gov("중소기업 R&D 보증", json!({"사용자구분": "개인"})).verdict,
            Verdict::Fit
        );
    }

    #[test]
    fn senior_floor_with_another_or_band_is_kept_or_shared() {
        let floor = |target: &str| {
            gov(
                "어르신 지원",
                json!({"사용자구분": "개인", "지원대상": target, "supportConditions": {"JA0110": 65}}),
            )
            .verdict
        };
        assert_eq!(floor("○ 만 65세 이상 노인"), Verdict::OffTarget);
        assert_eq!(floor("○ 6~23세 및 65세 이상 시민"), Verdict::Fit);
        assert_eq!(floor("○ 65세 이상 어르신\n○ 임신부"), Verdict::Fit);
        assert_eq!(
            floor("○ 65세 이상 어르신 및 장애인"),
            Verdict::DisabilityOnly
        );
        // "3세대" is a household, not an age.
        assert_eq!(
            floor("○ 65세 이상 노인을 모시는 3세대 가정"),
            Verdict::OffTarget
        );
    }

    #[test]
    fn pupil_rows_that_reach_adults_are_kept() {
        let pupils = |target: &str, ceiling: i64| {
            gov(
                "학생 지원",
                json!({"사용자구분": "개인", "지원대상": target,
                       "supportConditions": {"JA0319": "Y", "JA0111": ceiling}}),
            )
            .verdict
        };
        assert_eq!(pupils("○ 고등학생", 19), Verdict::ChildOnly);
        assert_eq!(pupils("○ 13~19세 청소년", 120), Verdict::Fit);
        assert_eq!(pupils("○ 장애인 학생", 34), Verdict::Fit);
        assert_eq!(pupils("○ 학생 및 교원", 120), Verdict::Fit);
    }

    /// All three pupil flags and no age: only a named level, an education
    /// office or a child in the text makes the row one for children.
    #[test]
    fn pupil_flags_alone_do_not_make_a_row_for_children() {
        let row = |title: &str, operator: &str, target: &str, benefit: &str, conditions: Value| {
            gov(
                title,
                json!({"사용자구분": "개인", "소관기관유형": operator, "지원대상": target,
                       "지원내용": benefit, "supportConditions": conditions}),
            )
            .verdict
        };
        let all = json!({"JA0110": 0, "JA0111": 120, "JA0317": "Y", "JA0318": "Y", "JA0319": "Y"});
        let open = |title, target, benefit| row(title, "시군구", target, benefit, all.clone());
        for (title, target, benefit) in [
            (
                "성적우수 장학생 선발",
                "○ 성적이 우수한 자",
                "○ 장학금 지급",
            ),
            (
                "장학재단 장학금(이사장 추천)",
                "○ 각 기관(부서)의 추천을 받아 결정 예정",
                "○ 지역내 소재 학교 재학중인 학생, 학교밖청소년, 자립준비청년",
            ),
            (
                "화상외국어 교육",
                "○ 관내 거주 및 학교 학생",
                "○ 주관 : 시청 교육청소년과",
            ),
            (
                "동 장학회 장학금 지원",
                "○ 3년 이상 거주하고 있는 학생",
                "○ 선발인원 6명(고등학생 5명, 대학생 1명)",
            ),
        ] {
            assert_eq!(open(title, target, benefit), Verdict::Fit, "{title}");
        }
        for (title, target, benefit) in [
            (
                "장학재단 장학금(예체능·특기)",
                "○ 시 교육청의 추천을 받아 결정 예정",
                "○ 선발방법 : 추천제(시교육청)",
            ),
            ("진로진학코칭", "초6, 중, 고 학생 및 학부모", "상담"),
            ("후식 지원", "○ 관내학교 학생", "10개교(초,중,고학교)학생"),
            ("청소년 방과후 지원", "맞벌이 가정", "학습지원"),
            (
                "멘토링 학생 지원",
                "○ 관내 학교 학생",
                "초등학생을 대학생 멘토와 1:1로 연결",
            ),
        ] {
            assert_eq!(open(title, target, benefit), Verdict::ChildOnly, "{title}");
        }
        // An education office, an age limit, or one level alone.
        let title = "장학생 선발";
        assert_eq!(
            row(title, "교육청", "○ 성적 우수자", "", all.clone()),
            Verdict::ChildOnly
        );
        for conditions in [
            json!({"JA0110": 7, "JA0111": 18, "JA0317": "Y", "JA0318": "Y", "JA0319": "Y"}),
            json!({"JA0110": 0, "JA0111": 120, "JA0319": "Y"}),
        ] {
            assert_eq!(
                row(title, "시군구", "○ 성적 우수자", "", conditions),
                Verdict::ChildOnly
            );
        }
    }

    /// Rows the catalogue stores as for children only (local welfare rows
    /// have no target text): "no children" closes the ones a child who is
    /// there is the only way into.
    #[test]
    fn no_children_closes_only_what_needs_a_child_who_is_there() {
        use Childless::{Anyone, Expecting, Never};
        for (want, title, summary, target) in [
            // 02bf0a2d, b3b198c6, ced5cb4a, d2ba44cc
            (
                Expecting,
                "태아 기형아 검사(쿼드) 지원 사업",
                "우리 시 임신부를 대상으로 태아 기형아 검사비를 지원하여",
                "",
            ),
            (
                Expecting,
                "산후조리비 지원",
                "출산가정의 산모들에게 산후조리비를 지원",
                "",
            ),
            (
                Expecting,
                "은평구 드림스타트",
                "신체/건강, 인지/언어, 정서/행동, 부모/가족",
                "만 12세 이하(초등학생 이하) 취약계층 아동 및 가족, 임산부",
            ),
            (
                Expecting,
                "군산형 가사서비스 지원사업",
                "임산부, 맞벌이, 한부모, 다자녀 가정 대상 가사서비스 지원으로",
                "",
            ),
            // 5ea9779b, 6e2043c6, 9c9b28a1, 7b737bbd; 2764e738
            (
                Expecting,
                "입양가정 입양축하금 지원",
                "입양을 축하하기 위하여 입양가정에 지원",
                "",
            ),
            (
                Expecting,
                "입양아동 가족지원 (입양축하금)",
                "보호가 필요한 아동을 입양한 가정에",
                "",
            ),
            (
                Expecting,
                "충청남도 입양축하금 지원",
                "입양아동의 복지증진 강화",
                "",
            ),
            (
                Expecting,
                "입양가정 입양장려금 지원",
                "보호대상 아동의 건전한 입양",
                "",
            ),
            (
                Expecting,
                "충남형 가족돌봄 지원사업",
                "양육 공백 가정에서 조부모(4촌 이내 친족 포함)가 손자녀를 돌볼 경우",
                "",
            ),
            // cbcf8ab2, 4ef1f02c, ccbd7317, 38bda1b4
            (
                Anyone,
                "저소득층 선택 예방접종사업",
                "저소득층에게 민간 의료기관에서만 실시하는 선택예방 접종(A형간염)을 무료로 지원",
                "",
            ),
            (
                Anyone,
                "영아종일제등전담아이돌보미지원",
                "아이돌보미의 식비 등 복리후생성 수당 지급과",
                "",
            ),
            (
                Anyone,
                "저소득주민특별지원",
                "저소득주민에게 자녀교통비, 월동대책비 지원",
                "○ 자녀교통비 지원\n○ 월동대책비 지원",
            ),
            (
                Anyone,
                "차량사업소 견학",
                "신청한 국민에게 차량사업소 견학 프로그램 제공",
                "○ 어린이 및 중·고생, 성인",
            ),
            // 2b850eb6: a grandparent; 66cf9ec1: work for immigrant women
            (
                Expecting,
                "울부심 생활+ 조부모 손주 돌봄 수당",
                "영아와 유아 사이의 양육 공백을 해소하여",
                "",
            ),
            (
                Anyone,
                "다문화가족 안정적 정착 지원",
                "결혼이주여성 일자리 창출 및 지역아동센터 아동의 기초영어지도",
                "",
            ),
            // fd0aaf45, 0064744a, 71dbbc02, 404fcaa4, 23: a school, a nursery
            (
                Never,
                "입양아동의 입학준비금 지원",
                "요보호아동의 관내 입양 촉진과 건전한 양육지원을 통하여",
                "",
            ),
            (Never, "입양아동 교육비 지원", "입양가정을 지원함으로써", ""),
            (
                Never,
                "다자녀학생 방과후학교 자유수강권 지원",
                "",
                "출산 또는 입양으로 셋 이상 자녀를 양육하는 가정의 자녀",
            ),
            (
                Never,
                "입양 및 가정위탁아동 지원",
                "",
                "○ 위탁아동 : 만18세 미만의 아동",
            ),
            (
                Never,
                "어린이집 입학준비금 지원",
                "출산장려 및 영유아교육비 부담 경감으로",
                "",
            ),
            // f09941c8, cbb376ee, f7094798, 1a7e55c4: a group beside the child
            (
                Anyone,
                "기초진료비 지원",
                " 6세 미만 아동 및 장애인에게 군의료원 기초진료비 지원",
                "○ 울진군의료원을 방문하는  6세 미만 아동 및 장애인 등록된 자",
            ),
            (
                Anyone,
                "울진군 의료원 외래접수비 감면",
                "-  6세 미만 아동과 장애인 환자에게 기초진료비(진찰료)를 지원하여",
                "",
            ),
            (
                Anyone,
                "실종아동 등 보호 및 지원",
                "아동 및 장애인(지적·자폐성·정신)의 실종예방 교육 및 홍보, 장기실종 가족지원을 통해",
                "",
            ),
            (
                Anyone,
                "청소년문화센터 수강료 감면",
                "",
                "○ 국민기초생활수급자\r\n○ 장애인복지카드 소지자\r\n○ 국가유공자 자녀",
            ),
            // 6ff56b17, 7e56a17c, e0d38309: a list of homes, the group's own
            // children, pupils of a school
            (
                Never,
                "아동발달지원계좌(디딤씨앗통장) 지원",
                "",
                "○ 보호대상 아동 : 만 18세 미만의 아동양육시설, 가정위탁, 공동생활가정 아동",
            ),
            (
                Never,
                "중증여성장애인 육아보조수당",
                "취약계층인 여성장애인에게 육아보조수당을 지원하여",
                "",
            ),
            (
                Never,
                "기숙형고 저소득층 기숙사비 지원",
                "",
                "○ 국가보훈대상자 또는 그 자녀\n○ 기숙형 고등학교 재학생",
            ),
            // 131f8ce3, 08a99268, fca8d846: who takes a child in, a nephew
            (
                Expecting,
                "가정위탁 양육 지원",
                "요보호아동을 보호, 양육하기를 희망하는 가정에 위탁 양육함으로써",
                "",
            ),
            (
                Expecting,
                "가정위탁아동 양육보조금 지원",
                "요보호아동을 위탁하는 가정에 대한 지원으로 아동의 건전한 성장 도모",
                "",
            ),
            (
                Expecting,
                "농업인자녀 학자금 지원",
                "",
                "직접 부양하는 손자녀, 조카, 동생이 있는 농어업인",
            ),
            // c6e80ebd, 2290d962: the household that takes one in
            (
                Expecting,
                "가정위탁세대 어린이날 위문 격려금 지급",
                "",
                "○ 가정위탁세대",
            ),
            // 8cc1c87e, 8094e203: the staff beside the children
            (
                Anyone,
                "청소년비즈쿨",
                "",
                "○ 비즈쿨 운영학교(센터) 학생 및 교사, 일반 학생 등",
            ),
            (
                Anyone,
                "누리과정 보육료 지원",
                "",
                "○ 어린이집 이용아동(만3~5세),어린이집,보육교사",
            ),
            // 3499565e: the residents, most of them parents
            (
                Anyone,
                "대구광역시 아동돌봄사업 안내",
                "",
                "대구시민(초등학생 학부모나 아동이 대다수이며, 특히 다자녀 가구 등의 학부모나 아동)",
            ),
            (
                Never,
                "다함께 돌봄 사업",
                "맞벌이 가구 등의 육아부담을 경감합니다.",
                "",
            ),
        ] {
            assert_eq!(Childless::read(title, summary, target), want, "{title}");
        }
        let shown = |childless, age| {
            let profile = GateProfile {
                age: Some(age),
                children_count: Some(0),
                ..GateProfile::default()
            };
            let ages = RowAges::new(None, None, "").with(childless);
            let child = Some(Target::Child);
            recommendation_exclusion(Verdict::ChildOnly, child, profile, ages, &[]).is_none()
        };
        assert_eq!(
            [Never, Expecting, Anyone].map(|c| shown(c, 31)),
            [false, true, true]
        );
        assert_eq!(
            [Never, Expecting, Anyone].map(|c| shown(c, 20)),
            [false, false, true]
        );
    }

    /// 73983a6d (기초연금), c404c892 (노인일자리), 4b317a2b (교육급여) and a
    /// row that names old people without an age.
    #[test]
    fn age_and_children_decide_the_rows_for_the_old_and_for_children() {
        let shown = |verdict, target, min, max, title, age, children_count| {
            let profile = GateProfile {
                age,
                children_count,
                ..GateProfile::default()
            };
            let ages = RowAges::new(min, max, title).with(Childless::read(title, "", "아동"));
            recommendation_exclusion(verdict, Some(target), profile, ages, &[]).is_none()
        };
        let elder = |min, title, age| {
            shown(
                Verdict::OffTarget,
                Target::Elder,
                min,
                None,
                title,
                Some(age),
                None,
            )
        };
        assert!(elder(Some(65), "기초연금", 65) && !elder(Some(65), "기초연금", 64));
        assert!(elder(Some(60), "노인일자리 및 사회활동 지원", 61));
        assert!(elder(None, "저소득 노인 건강보험료 지원", 60));
        assert!(!elder(None, "저소득 노인 건강보험료 지원", 45));
        assert!(elder(None, "중장년 내일센터", 45) && !elder(None, "중장년 내일센터", 39));
        assert!(!shown(
            Verdict::OffTarget,
            Target::Elder,
            Some(65),
            None,
            "",
            None,
            None
        ));
        // Still nobody's: a farm, an organisation.
        for target in [Target::FarmFishery, Target::Organisation] {
            assert!(!shown(
                Verdict::OffTarget,
                target,
                None,
                None,
                "",
                Some(70),
                None
            ));
        }
        let child = |min, max, age, children| {
            shown(
                Verdict::ChildOnly,
                Target::Child,
                min,
                max,
                "",
                Some(age),
                children,
            )
        };
        assert!(child(None, None, 22, Some(1)) && !child(None, None, 22, None));
        assert!(child(None, None, 31, None) && !child(None, None, 31, Some(0)));
        assert!(child(Some(6), Some(19), 16, Some(0)) && !child(Some(6), Some(12), 16, Some(0)));
        // Nobody said they are the child: not without an answer, nor where
        // the row states no age.
        assert!(!child(Some(6), Some(19), 16, None) && !child(None, None, 16, Some(0)));
        // 98ca2512, 0423f2dc: "no children" does not say none is on the way.
        for title in ["출산장려금", "산모신생아 건강관리사 지원 확대"] {
            let (birth, child) = (Verdict::ChildOnly, Target::Child);
            assert!(shown(birth, child, None, None, title, Some(34), Some(0)));
            assert!(!shown(birth, child, None, None, title, Some(20), None));
        }
    }

    #[test]
    fn recommendation_gate_keeps_self_employed_parents_disabled_and_requested() {
        use Exclusion::*;
        let young = GateProfile {
            age: Some(22),
            ..GateProfile::default()
        };
        let parent = GateProfile {
            age: Some(31),
            ..GateProfile::default()
        };
        let owner = GateProfile {
            self_employed: true,
            age: Some(22),
            ..GateProfile::default()
        };
        let disabled = GateProfile {
            has_disability: Some(true),
            age: Some(22),
            ..GateProfile::default()
        };
        let answered_no = GateProfile {
            has_disability: Some(false),
            veteran_family: Some(false),
            age: Some(22),
            ..GateProfile::default()
        };
        let gate = |v, t, p, r: &[Target]| recommendation_exclusion(v, t, p, RowAges::default(), r);
        let org = Some(Target::Organisation);
        assert_eq!(gate(Verdict::Fit, None, young, &[]), None);
        assert_eq!(
            gate(Verdict::OffTarget, org, owner, &[]),
            Some(NotIndividual)
        );
        let farm = Some(Target::FarmFishery);
        assert_eq!(
            gate(Verdict::OffTarget, farm, young, &[]),
            Some(TargetGroup)
        );
        let biz = Some(Target::Business);
        assert_eq!(
            gate(Verdict::BusinessOnly, biz, young, &[]),
            Some(NotIndividual)
        );
        assert_eq!(gate(Verdict::BusinessOnly, biz, owner, &[]), None);
        let child = Some(Target::Child);
        assert_eq!(
            gate(Verdict::ChildOnly, child, young, &[]),
            Some(TargetGroup)
        );
        assert_eq!(
            gate(Verdict::ChildOnly, child, GateProfile::default(), &[]),
            Some(TargetGroup)
        );
        assert_eq!(gate(Verdict::ChildOnly, child, parent, &[]), None);
        assert_eq!(
            gate(Verdict::ChildOnly, child, young, &[Target::Child]),
            None
        );
        let dis = Some(Target::Disability);
        // A "no" is read with the text, which may name more than the tier
        // does (`audience::outside_group`).
        assert_eq!(gate(Verdict::DisabilityOnly, dis, answered_no, &[]), None);
        assert_eq!(gate(Verdict::DisabilityOnly, dis, disabled, &[]), None);
        // Audit M5: an unanswered flag never hides its tier.
        assert_eq!(gate(Verdict::DisabilityOnly, dis, young, &[]), None);
        let vet = Some(Target::Veteran);
        assert_eq!(gate(Verdict::VeteranOnly, vet, young, &[]), None);
        assert_eq!(gate(Verdict::VeteranOnly, vet, answered_no, &[]), None);
    }

    #[test]
    fn org_only_rows_stay_demoted_even_when_the_text_names_youth() {
        let d = gov(
            "학교밖청소년 직업역량강화 프로그램",
            json!({"사용자구분": "법인/시설/단체", "지원대상": "○ 만 15~24세 학교밖청소년"}),
        );
        assert_eq!((d.verdict, d.rule), (Verdict::OffTarget, "S1"));
        // The same youth terms keep a row an individual applies for.
        let d = gov(
            "학교밖청소년 직업역량강화 프로그램",
            json!({"사용자구분": "개인", "지원대상": "○ 학교밖청소년"}),
        );
        assert_eq!(d.rule, "K1");
        // Pre-founders and people served are individuals.
        assert_eq!(
            gov(
                "창업 교육",
                json!({"사용자구분": "소상공인", "지원대상": "소상공인 및 예비창업자"})
            )
            .verdict,
            Verdict::Fit
        );
    }

    #[test]
    fn youth_bands_and_self_sufficiency_keep_individual_rows() {
        let rule = |title: &str, raw: Value| gov(title, raw).rule;
        assert_eq!(
            rule(
                "상담 지원",
                json!({"사용자구분": "개인", "지원대상": "○ 만 9~24세 청소년"})
            ),
            "K5"
        );
        assert_eq!(
            rule(
                "직업 훈련",
                json!({"사용자구분": "개인",
                "supportConditions": {"JA0110": 15, "JA0111": 24}})
            ),
            "K5"
        );
        assert_eq!(rule("자활지원", json!({"사용자구분": "개인"})), "K6");
        assert_eq!(
            rule(
                "근로 지원",
                json!({"사용자구분": "개인", "지원대상": "○ 자활근로 참여자"})
            ),
            "K6"
        );
    }

    #[test]
    fn disabled_targets_get_the_disability_tier() {
        let tier = |title: &str, raw: Value| {
            let d = gov(title, raw);
            (d.verdict, d.rule)
        };
        assert_eq!(
            tier("장애인 보조기기 지원", json!({"사용자구분": "개인"})),
            (Verdict::DisabilityOnly, "D1")
        );
        assert_eq!(
            tier(
                "보조기기 지원",
                json!({"사용자구분": "개인", "supportConditions": {"JA0328": "Y"}})
            ),
            (Verdict::DisabilityOnly, "D1")
        );
        // Seniors and disabled people together: disability tier, not off.
        assert_eq!(
            tier(
                "의치 보철",
                json!({"사용자구분": "개인", "지원대상": "○ 65세 이상 노인 및 장애인",
                "supportConditions": {"JA0110": 65}})
            ),
            (Verdict::DisabilityOnly, "D2")
        );
        // An excluded group is not an eligible one.
        assert_eq!(
            tier(
                "보청기 지원",
                json!({"사용자구분": "개인", "지원대상": "○ 70세 이상 노인\n- 청각장애인 제외",
                "supportConditions": {"JA0110": 70}})
            ),
            (Verdict::OffTarget, "S3")
        );
        // An organisation-only disability row is still off-target.
        assert_eq!(
            tier(
                "장애인기업 판로 지원",
                json!({"사용자구분": "법인/시설/단체"})
            ),
            (Verdict::OffTarget, "S1")
        );
    }

    /// Every numeric threshold is part of the stored version: changing one
    /// recomputes every row.
    #[test]
    fn rule_words_carry_every_threshold() {
        let words = rule_words().join(";");
        for needle in [
            format!("adult{ADULT_AGE}"),
            format!("band{YOUTH_BAND_LOW}-{YOUTH_MAX_AGE}"),
            format!("middle{MIDDLE_AGE}"),
            format!("senior{SENIOR_AGE}"),
            format!("child{CHILD_MAX_AGE}"),
            format!("adult_ceiling{ADULT_CEILING_MIN}"),
            format!("range_cap{AGE_RANGE_CAP}"),
            format!("age_cap{AGE_CAP}"),
            format!("field{MAX_FIELD_CHARS}"),
            format!("target{TARGET_CHARS}"),
            format!("summary{SUMMARY_CHARS}"),
            format!("window{BEFORE_WINDOW}-{AFTER_WINDOW}"),
            format!("parent{PARENT_AGE}"),
            format!("household{PARENT_HOUSEHOLD}"),
        ] {
            assert!(words.contains(&needle), "{needle} missing");
        }
    }

    #[test]
    fn requested_targets_read_clear_question_words_only() {
        assert_eq!(
            requested_targets("축산 농가 지원금 알려줘"),
            vec![Target::FarmFishery]
        );
        assert_eq!(
            requested_targets("우리 아이 교육비 지원"),
            vec![Target::Child]
        );
        assert_eq!(requested_targets("소상공인 대출"), vec![Target::Business]);
        assert!(requested_targets("부산 사는 휴학생 장학금").is_empty());
        assert!(requested_targets("청년 월세 지원").is_empty());
        assert!(requested_targets("딸기 아이디어 공모").is_empty());
    }

    #[test]
    fn input_hash_tracks_inputs_not_unread_fields() {
        let facts = |raw: &Value| {
            input_hash(&ProgramFacts {
                source_type: "gov_benefits",
                title: "t",
                summary: None,
                min_age: None,
                max_age: None,
                curated_youth: false,
                raw,
            })
        };
        let base = facts(&json!({"지원대상": "a"}));
        assert_eq!(base, facts(&json!({"지원대상": "a", "문의처": "unread"})));
        assert_ne!(base, facts(&json!({"지원대상": "b"})));
        assert_eq!(base.len(), 64);
    }

    #[test]
    fn demoted_predicate_prefers_the_reviewed_verdict() {
        let answered_no = GateProfile {
            has_disability: Some(false),
            veteran_family: Some(false),
            ..GateProfile::default()
        };
        let sql = demoted_sql("programs.id", answered_no);
        assert!(sql.contains("yf_d.program_id = programs.id"));
        assert!(sql.contains(
            "COALESCE(yf_d.reviewed_verdict, yf_d.verdict) \
             NOT IN ('fit', 'disability_only', 'veteran_only')"
        ));
        assert!(!sql.contains('$'));
        let disabled = GateProfile {
            has_disability: Some(true),
            ..answered_no
        };
        // The tiers of a flag not answered "yes" come after the others.
        assert!(flag_tier_sql("p.id", disabled).contains("IN ('veteran_only')"));
        assert!(flag_tier_sql("p.id", GateProfile::default())
            .contains("IN ('disability_only', 'veteran_only')"));
        let both = GateProfile {
            veteran_family: Some(true),
            ..disabled
        };
        assert_eq!(flag_tier_sql("p.id", both), "false");
    }
}
