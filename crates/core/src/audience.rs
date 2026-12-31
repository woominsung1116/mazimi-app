//! Who a programme is for, read from its stored target text: whether it is
//! youth-relevant, whether an individual can apply at all, and whether it is
//! reserved for a group (seniors, disabled people, veterans, …).
//!
//! A conservative keyword classifier for the personal recommendation list
//! until structured target conditions are ingested. It only excludes the
//! obvious: a youth signal ("청년", "대학생", "구직자", a 만19–39-type age
//! span) always wins over a group term, group terms count only in the title,
//! the first line of the target text or a source's own target tags, and
//! nothing here ever reads as a `Fail` in an eligibility explanation.
//!
//! Inputs are what ingestion already stores:
//! - gov_benefits (보조금24): `지원대상` + `선정기준` as target text, `사용자구분`
//!   as applicant kinds ("개인||법인/시설/단체").
//! - youth_center (온통청년): `addAplyQlfcCndCn` + `plcyAplyMthdCn` as target text.
//! - local/national_welfare (복지로): `trgterIndvdl(Nm)Array` as target tags,
//!   `life(Nm)Array` as life stages.

use std::sync::LazyLock;

use regex::Regex;

use crate::eligibility_text::AgeWays;
use crate::rule_engine::RuleVerdict;
use crate::structural::{CheckKind, StructuralCheck};

/// The stored text of one programme the classifier reads.
#[derive(Debug, Clone, Copy, Default)]
pub struct AudienceText<'a> {
    pub source_type: &'a str,
    pub title: &'a str,
    pub summary: Option<&'a str>,
    /// Free text naming who may apply or be selected.
    pub target: Option<&'a str>,
    /// gov_benefits `사용자구분`, `||`-separated.
    pub applicant_kinds: Option<&'a str>,
    /// 복지로 `trgterIndvdlArray`, comma-separated tags.
    pub target_tags: Option<&'a str>,
    /// 복지로 `lifeArray`, comma-separated life stages.
    pub life_stages: Option<&'a str>,
    pub min_age: Option<i32>,
    pub max_age: Option<i32>,
    /// The ages the text states beside other ways in.
    pub age_ways: AgeWays,
    /// A curator marked the row youth-relevant (`normalized_payload.
    /// youth_relevant`): an adult programme with no youth band or wording
    /// that young people are its main users, such as a city transit pass.
    pub curated_youth: bool,
}

/// A group a programme is reserved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Senior,
    /// 중장년/신중년 (40+).
    MiddleAged,
    Disability,
    Veteran,
    Multicultural,
    Pregnancy,
    FarmFishery,
    Child,
    /// Only a 소상공인/사업자 applies (a youth_fit tier, never read from the
    /// text): inside when the user is self-employed, else unknown (the
    /// profile cannot say "not self-employed").
    SelfEmployed,
    /// Someone no profile answer models: a youth_fit tier (an organisation,
    /// an occupational-disease group, an unstated target) or a text group
    /// ([`UNMODELLED_TERMS`]): always unknown.
    Unmodelled,
}

/// Who may apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applicant {
    /// An individual or household can apply (or nothing says otherwise).
    Individual,
    /// Only a 소상공인/사업자 can apply.
    Business,
    /// Only an institution, municipality, school, corporation or facility.
    Organisation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audience {
    pub youth: bool,
    pub applicant: Applicant,
    /// Groups the programme is reserved for. For a youth-relevant row only
    /// the groups of a lead line that names nobody else.
    pub groups: Vec<Group>,
    /// `groups` is the whole list of who may apply. False when the lead
    /// line, or under a title that names no group the list below it, also
    /// names someone no [`Group`] models ("기초생활수급자, 장애인"): the row
    /// is open to them, so it never hides.
    pub groups_closed: bool,
    /// Groups a youth-relevant row names outside a closed lead line (in the
    /// title or the tags: "장애인 청년 취업지원"): an open reservation. A
    /// known member passes it; anyone else is Unknown with the group's
    /// question, never hidden by it and never passed unchecked (review M1).
    /// Also [`Group::Unmodelled`] for a row for victims
    /// ([`reserved_for_victims`]), youth-relevant or not.
    pub open_groups: Vec<Group>,
    /// What the user must hold (an issuer-paid offer): never read from the
    /// text. [`classify`] leaves it `None`; the loader sets it from the
    /// row's `current_programs.holder_requirement` ([`crate::holder`]).
    pub holder: Option<crate::holder::Holder>,
    /// The row states a holder requirement no code here reads
    /// ([`crate::holder::Holder::unreadable`]): an Unknown check that no
    /// answer resolves.
    pub holder_unreadable: bool,
    /// The stages of military service whose people the row is reserved for
    /// ([`service_stages`]); empty = not reserved by service. It decides
    /// only an answered `military_status`, so nothing stored reads it.
    pub service: Vec<ServiceStage>,
    /// The source's lists name people no group models beside the groups
    /// ("저소득층 및 국가유공자"). `groups_closed` is also false for an item
    /// that names nobody at all, which a stored tier outweighs.
    pub names_others: bool,
    /// The group the text names does not apply: who employs, serves or buries
    /// its members does, or anybody may ([`others_apply`]).
    pub others_apply: bool,
    /// The source names the family, the carers or the household of the group
    /// as users. Nobody is asked whether they have a disabled relative, so a
    /// "no" leaves the row to check ([`Audience::through_family`]).
    pub family: bool,
    /// Whether somebody without a child may use a row stored as one for
    /// children only.
    pub childless: crate::youth_fit::Childless,
    /// The title names people by a circumstance no profile field asks about
    /// ([`CIRCUMSTANCES`]).
    pub circumstance: bool,
    /// Whom the text names, read where [`Self::applicant`] is no individual.
    pub named: crate::applicant_state::Named,
    /// Its text names a business that one person runs.
    pub names_owner: bool,
    /// What the row says its applicant is doing now.
    pub states: crate::applicant_state::States,
    /// The family the title names alone.
    pub family_named: Option<crate::applicant_state::Family>,
    /// The title names newlyweds alone, or with who is about to marry.
    pub newlyweds: bool,
    /// The title is about a leave for one's own small child.
    pub parental_leave: bool,
    /// The lowest age the source states, which an age group is read by.
    pub min_age: Option<i32>,
    /// The ages the text states beside other ways in: being inside meets the
    /// row, being outside leaves it to check.
    pub age_ways: AgeWays,
    /// The title names the group the row is for ("노인 목욕비"), and not as one
    /// of several ("노인 등"). Without it, and without a stated age, the word
    /// "노인" in the text may be about somebody's parents or an insurance
    /// ("노인장기요양보험료").
    pub titled: bool,
    /// The groups of a title whose target names only others ("시각장애인
    /// 일자리" for who uses a 경로당): being one of those others leaves the
    /// title's group to ask about.
    pub title_only: Vec<Group>,
    /// The one age band the summary's first sentence names, for a row no
    /// source gives an age for. Read from prose, so it only ranks.
    pub stated_ages: Option<(i32, i32)>,
    /// For young people alone, without an upper age that says so.
    pub youth_only: Option<YouthOnly>,
    /// The life stages its source files it under.
    pub stages: LifeStages,
    /// For small children by its life stages alone, whatever the family
    /// earns: whoever has one may apply.
    pub small_child: bool,
    /// The groups its source tags it with ([`crate::special_group::tags`]).
    pub tags: Vec<&'static str>,
    /// The groups an age or a child answers that the target lists by their
    /// word alone ("- 노인 (…)"): in a row for recipients of a benefit, who of
    /// them it is for.
    pub listed: Vec<Group>,
}

/// The life stages 복지로 files a row under (`lifeArray`); none for every
/// other source, and for a row for people of any age.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LifeStages {
    infant: bool,
    child: bool,
    teenager: bool,
    young: bool,
    middle_aged: bool,
    old: bool,
    birth: bool,
}

impl LifeStages {
    fn read(raw: &str) -> Self {
        let named = |stage: &str| raw.split(',').any(|item| squash(item) == stage);
        Self {
            infant: named("영유아"),
            child: named("아동"),
            teenager: named("청소년"),
            young: named("청년"),
            middle_aged: named("중장년"),
            old: named("노년"),
            birth: named("임신·출산"),
        }
    }

    /// Whether a grown-up's stage named is the user's, or none is named. Only
    /// ever lifts a row, so the ages are narrow, and a birth, which nobody is
    /// asked about, is nobody's.
    pub fn of_age(self, profile: &AudienceProfile) -> bool {
        if self == Self::default() {
            return true;
        }
        let Some(oldest) = profile.age.filter(|_| !self.birth) else {
            return false;
        };
        let youngest = profile.youngest_age.unwrap_or(oldest);
        let within = |from: i32, to: i32| oldest >= from && youngest <= to;
        // Beside 청소년 alone 청년 are the oldest of them (24 by the law on 청소년).
        let young = if self.teenager && !self.middle_aged {
            TEENAGER
        } else {
            YOUNG
        };
        self.teenager && within(0, TEENAGER)
            || self.young && within(19, young)
            || self.middle_aged && within(MIDDLE_AGE, 64)
            || self.old && within(65, i32::MAX)
    }

    /// Until when the children are that a row is for: they are named, and no
    /// stage of a grown-up but a birth.
    pub fn children_until(self) -> Option<i32> {
        if self.young || self.middle_aged || self.old {
            None
        } else if self.teenager {
            Some(18)
        } else if self.child {
            Some(12)
        } else {
            self.infant.then_some(6)
        }
    }
}

/// The last age the law counts as 청소년.
const TEENAGER: i32 = 24;

/// What says that a row is for young people alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YouthOnly {
    /// Its title and the source's life-stage tag, and no text beside them
    /// names others.
    Stated,
    /// Only one of the two.
    Hinted,
}

/// Up to this age a person is young wherever a source says until when; the
/// widest limits of the catalogue ("49세 이하", "50세 미만") end by
/// [`YOUTH_LIMIT`].
const YOUNG: i32 = 39;
const YOUTH_LIMIT: i32 = 50;

/// [`AudienceText::age_ways`] of a loaded programme.
pub fn age_ways(program: &crate::models::Program) -> AgeWays {
    AgeWays::of(program, YOUNG + 1)
}

impl Audience {
    /// Whether the user's service answer is outside every stage of military
    /// service the row is reserved for.
    pub fn outside_service(&self, profile: &AudienceProfile) -> bool {
        profile.military_status.is_some_and(|status| {
            !self.service.is_empty() && !self.service.iter().any(|s| s.admits(status))
        })
    }

    /// Whether the title names people by something the profile does not say of
    /// this user: a stage of service they were not asked about, or a
    /// circumstance nobody is asked about. No such row is met by age alone.
    pub fn leaves_unasked(&self, profile: &AudienceProfile) -> bool {
        self.circumstance || !self.service.is_empty() && profile.military_status.is_none()
    }

    /// Whether the user is outside every group of the row, which its source
    /// also opens to the family of one: theirs only through a relative.
    pub fn through_family(
        &self,
        tier: Option<crate::youth_fit::Tier>,
        profile: &AudienceProfile,
    ) -> bool {
        self.family && {
            let alone = Self {
                family: false,
                ..self.clone()
            };
            outside_group(&alone, tier, profile)
        }
    }

    /// What says that the row is for young people alone, for a user who is one
    /// wherever a source says until when: of age, and up to the lowest usual
    /// limit.
    pub fn for_the_young(&self, profile: &AudienceProfile) -> Option<YouthOnly> {
        self.youth_only.filter(|_| {
            profile
                .age
                .is_some_and(|oldest| profile.youngest_age.unwrap_or(oldest) >= 19 && oldest <= 34)
        })
    }

    /// Whether an old age the text names is a detail of a row that codes a much
    /// lower one ("이직일 기준 65세 이상"): being that old says nothing for it.
    pub fn names_age_aside(&self) -> bool {
        !self.titled
            && self.min_age.is_some_and(|min| min < MIDDLE_AGE)
            && !self.groups.is_empty()
            && self
                .groups
                .iter()
                .all(|group| matches!(group, Group::Senior | Group::MiddleAged))
    }

    /// Whether the title names old people alone and the user is younger than
    /// any, whatever lower age the source codes ("어르신" from 50).
    pub fn names_older_than(&self, profile: &AudienceProfile) -> bool {
        self.titled && self.groups == [Group::Senior] && profile.age.is_some_and(|age| age < OLD)
    }

    /// Whether the target lists a group the user is in by age or by a child
    /// they said they have.
    pub fn lists(&self, profile: &AudienceProfile, children: Option<i32>) -> bool {
        self.listed.iter().any(|group| match group {
            Group::Senior => profile
                .youngest_age
                .or(profile.age)
                .is_some_and(|age| age >= 65),
            _ => {
                children.is_some_and(|children| children > 0)
                    && profile
                        .age
                        .is_none_or(|age| age <= crate::special_group::SMALL_CHILD_PARENT)
            }
        })
    }

    /// Whether every reading of the user's age is outside `stated_ages`.
    pub fn outside_stated_ages(&self, profile: &AudienceProfile) -> bool {
        self.stated_ages
            .zip(profile.age)
            .is_some_and(|((from, to), oldest)| {
                oldest < from || profile.youngest_age.unwrap_or(oldest) > to
            })
    }
}

/// The age band of `sentence` ("청년(35~39세)"): none when it names two or
/// words a bound another way.
fn stated_ages(sentence: &str) -> Option<(i32, i32)> {
    static BAND: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?:^|[^0-9])([1-9][0-9])세?[~∼～-]만?([1-9][0-9])세(?:$|[^대0-9])")
            .unwrap()
    });
    static AGE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[0-9]세").unwrap());
    let text = squash(sentence);
    let band = BAND.captures(&text)?;
    let age = |i: usize| band.get(i)?.as_str().parse::<i32>().ok();
    let ages = |text: &str| AGE.find_iter(text).count();
    (ages(&text) == ages(&band[0]) && !text.contains("미만"))
        .then(|| age(1).zip(age(2)))
        .flatten()
        .filter(|(from, to)| from < to)
}

/// The profile facts the hard exclusion reads. `None` = not answered.
#[derive(Debug, Clone, Copy, Default)]
pub struct AudienceProfile {
    /// Upper reading of the user's 만 나이 (a bare birth year allows two).
    pub age: Option<i32>,
    /// Lower reading of the user's 만 나이; `None` = the same as `age`. An
    /// age group whose floor falls between the two readings is unknown
    /// (audit 2026-12-09 #10), never decided from the 연 나이.
    pub youngest_age: Option<i32>,
    pub has_disability: Option<bool>,
    pub veteran_family: Option<bool>,
    pub multicultural_family: Option<bool>,
    pub self_employed: bool,
    /// One of [`crate::models::MILITARY_STATUSES`].
    pub military_status: Option<&'static str>,
    /// Carrier, cards and pay apps (`None` inside = not answered).
    pub holdings: crate::holder::Holdings,
}

/// Why the personal list hides a programme regardless of mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudienceExclusion {
    NotIndividual,
    TargetGroup(Group),
}

/// Sources whose every row is meant for young people or students.
const YOUTH_SOURCES: &[&str] = &[
    "youth_center",
    "university_official",
    "corporate_official",
    "scholarship",
];

/// Youth signals that win over any group term. Whitespace is removed before
/// matching.
pub(crate) const YOUTH_TERMS: &[&str] = &[
    "청년",
    "대학생",
    "대학원생",
    "대학(원)생",
    "대학재학",
    "대학교재학",
    "대학신입생",
    "자립준비",
    "보호종료",
];

/// Status words young people share with other ages ("40대 이상 중장년
/// 구직자"): youth only when no group term names someone else.
const WEAK_YOUTH_TERMS: &[&str] = &["구직자", "취업준비", "취준생", "미취업", "사회초년생"];

/// Applicant phrases that say no individual can apply, anywhere in the
/// target text. Whitespace removed.
const ORGANISATION_PHRASES: &[&str] = &[
    "개인신청불가",
    "개인은신청불가",
    "개인신청은불가",
    "개인지원불가",
    "산학협력단",
];

/// Universities as the applicant ("지원대학 4곳"), unless a person noun
/// follows ("지원 대학생", "선정 대학원생", "선정 대학교 재학생").
const UNIVERSITY_APPLICANTS: &[&str] = &["선정대학", "지원대학"];

/// "X 대상" applicant phrases. They name the applicant only as the whole
/// subject of a line (at its start, or right after a 신청자격/지원대상
/// label): "중소기업 대상 채용 연계 프로그램 참여자" is for the 참여자.
const ORGANISATION_SUBJECTS: &[&str] = &[
    "지자체대상",
    "지방자치단체대상",
    "시·군·구대상",
    "시군구대상",
    "기관대상",
    "법인대상",
    "단체대상",
    "기업대상",
    "사업주대상",
    "시설대상",
];

const BUSINESS_SUBJECTS: &[&str] = &["사업자대상", "소상공인대상", "자영업자대상"];

/// Labels that may precede an applicant subject on its line.
const APPLICANT_LABELS: &[&str] = &["신청자격", "지원대상"];

/// Disabled people, the one lexicon this module and [`crate::youth_fit`]
/// read. Not a bare 장애: "연작장애" is a soil problem.
pub(crate) const DISABILITY_TERMS: &[&str] = &["장애인"];

/// Veterans and national-merit families, the one lexicon this module and
/// [`crate::youth_fit`] read: the closed categories of the 보훈 statutes,
/// not a bare 유공자 ("인구증가시책 유공자" are merit awardees).
/// - 국가유공자 등 예우 및 지원에 관한 법률 §4: 순국선열, 애국지사, 전몰군경,
///   전상군경, 순직군경, 공상군경, 무공수훈자, 보국수훈자, 참전유공자, 4·19혁명
///   사망자·부상자·공로자, 순직공무원, 공상공무원 (and the old 상이군경).
/// - 독립유공자예우에 관한 법률: 독립유공자 (순국선열, 애국지사).
/// - 5·18민주유공자예우 및 단체설립에 관한 법률: 5·18민주유공자.
/// - 특수임무유공자 예우 및 단체설립에 관한 법률: 특수임무유공자.
/// - 고엽제후유의증 등 환자지원 및 단체설립에 관한 법률: 고엽제후유(의)증 환자.
/// - 참전유공자 예우 및 단체설립에 관한 법률: 참전유공자 (6·25, 월남).
/// - 보훈보상대상자 지원에 관한 법률: 재해사망·재해부상 군경·공무원.
///
/// Plus 보훈 and 국가유공자, the umbrella words of these laws. Not 제대군인
/// (제대군인지원에 관한 법률): a discharged soldier is not what the
/// `veteran_family` flag asks, so it is a group no profile answer models
/// ([`UNMODELLED_TERMS`], review2 M1).
pub(crate) const VETERAN_TERMS: &[&str] = &[
    "보훈",
    "국가유공자",
    "독립유공자",
    "순국선열",
    "애국지사",
    "전몰군경",
    "전상군경",
    "순직군경",
    "공상군경",
    "상이군경",
    "무공수훈자",
    "보국수훈자",
    "참전",
    "4·19혁명",
    "순직공무원",
    "공상공무원",
    "민주유공자",
    "5·18유공자",
    "특수임무유공자",
    "고엽제",
    "재해사망군경",
    "재해부상군경",
    "재해사망공무원",
    "재해부상공무원",
];

/// Groups a programme can be reserved for that no profile field answers:
/// listed for everyone, never passed ([`Group::Unmodelled`]).
const UNMODELLED_TERMS: &[&str] = &["제대군인"];

/// Circumstances the youth and welfare laws name a group by, which no profile
/// field asks about: read from titles only, and only to rank.
const CIRCUMSTANCES: &[&str] = &[
    "자립준비",
    "보호종료",
    "가족돌봄",
    "고립",
    "은둔",
    "경계선지능",
    "가정밖",
    "학교밖",
    "출소",
    "노숙",
];

/// People a programme names as harmed: no profile field answers it
/// ([`Group::Unmodelled`]). Read from the programmes' own titles and target
/// text: the general noun, as 보훈 is of [`VETERAN_TERMS`], not one word per
/// kind of harm, and the 임차인 forms the 전세사기 notices use for the same
/// people. The law behind those notices is 전세사기피해자 지원 및 주거안정에 관한
/// 특별법 (법률 제21634호); its article text was not read, so nothing here
/// rests on its definitions.
const VICTIM_TERMS: &[&str] = &["피해자", "피해임차인", "피해주택임차인"];

/// Words that open a list of who is left out ("제외대상 : …", "제대군인은
/// 미해당").
const LEFT_OUT: &[&str] = &["제외", "비해당", "미해당"];

/// Whether `text` names a group no profile answer models as eligible, before
/// the first line that leaves someone out: the `veteran_family` answer must
/// not decide such a row.
pub(crate) fn names_unmodelled(text: &str) -> bool {
    text.split(['\n', '\r'])
        .map(squash)
        .take_while(|line| !contains_any(line, LEFT_OUT))
        .any(|line| UNMODELLED_TERMS.iter().any(|term| names_group(&line, term)))
}

/// Whether the row is for people who suffered a harm: its title or a lead
/// line of nobody else names them, or its title speaks of a harm and its
/// target (the summary when there is none) names who suffered it. A mention
/// further down is one route of several and reserves nothing.
fn reserved_for_victims(title: &str, lead: &str, target: &str) -> bool {
    let named = |text: &str| VICTIM_TERMS.iter().any(|term| names_group(text, term));
    let items = list_items_and_conjunctions(lead);
    named(title)
        || (!items.is_empty() && items.iter().all(|item| named(item)))
        || (title.contains("피해") && named(target))
}

/// Group terms, checked in the title and the first line of the target text.
const GROUP_TERMS: &[(Group, &[&str])] = &[
    (
        Group::Senior,
        &[
            "어르신",
            "노인",
            "노년",
            "경로당",
            "경로우대",
            "고령자",
            "장수수당",
            "장수축하",
            "기초연금",
        ],
    ),
    (
        Group::MiddleAged,
        &["중장년", "신중년", "40대이상", "50대이상"],
    ),
    (Group::Disability, DISABILITY_TERMS),
    (Group::Veteran, VETERAN_TERMS),
    (
        Group::Multicultural,
        &["다문화", "결혼이민", "북한이탈", "탈북", "새터민"],
    ),
    (
        Group::Pregnancy,
        &["임산부", "임신", "산모", "출산", "난임", "신생아", "산후"],
    ),
    (
        Group::FarmFishery,
        &[
            "농업인",
            "어업인",
            "농어업인",
            "농어민",
            "농민",
            "어민",
            "농가",
            "축산",
            "임업인",
            "해녀",
            "나잠",
            "영농",
            "수산업",
            "농업경영체",
        ],
    ),
    (
        Group::Child,
        &[
            "영유아",
            "아동",
            "어린이",
            "유아",
            "초등학생",
            "초등생",
            "중학생",
        ],
    ),
    (Group::Unmodelled, UNMODELLED_TERMS),
];

/// Right after a group term, these make it a preference or an exclusion,
/// not the eligible group ("장애인 우선", "기초연금 수급자 제외").
const NOT_EXCLUSIVE: &[&str] = &["우선", "우대", "가점", "제외"];

/// Words that contain a group term without naming the group: "저출산 대응
/// 신혼부부" is not for 산모, "귀농가구" is not a 농가.
const NOT_GROUP_WORDS: &[&str] = &["저출산", "출산율", "귀농가", "귀농민", "귀어가", "축산물"];

/// Every word list and threshold [`classify`] reads, in a fixed order, so a
/// derived classifier (`youth_fit`) can fingerprint them and recompute its
/// stored verdicts when any of them changes.
pub(crate) fn rule_words() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut list = |name: &str, words: &[&str]| {
        out.push(format!("#{name}"));
        out.extend(words.iter().map(|w| (*w).to_owned()));
    };
    list("youth_sources", YOUTH_SOURCES);
    list("youth_terms", YOUTH_TERMS);
    list("weak_youth_terms", WEAK_YOUTH_TERMS);
    list("organisation_phrases", ORGANISATION_PHRASES);
    list("university_applicants", UNIVERSITY_APPLICANTS);
    list("organisation_subjects", ORGANISATION_SUBJECTS);
    list("business_subjects", BUSINESS_SUBJECTS);
    list("applicant_labels", APPLICANT_LABELS);
    list("not_exclusive", NOT_EXCLUSIVE);
    list("not_group_words", NOT_GROUP_WORDS);
    list("list_conjunctions", LIST_CONJUNCTIONS);
    list("victim_terms", VICTIM_TERMS);
    list("left_out", LEFT_OUT);
    for (group, terms) in GROUP_TERMS {
        list(&format!("group_{group:?}"), terms);
    }
    for (tag, group) in TAG_GROUPS {
        out.push(format!("tag={tag}:{group:?}"));
    }
    out.push(format!("list_separators={LIST_SEPARATORS:?}"));
    // Numeric thresholds in classify, youth_age_span and senior_age_floor.
    out.push("band:hi24-45,lo14-29;span:15-29..29-45,upper29-39;senior60-120".to_owned());
    out
}

/// Whether `term` occurs in `text` as the eligible group: some occurrence is
/// not part of a [`NOT_GROUP_WORDS`] word and is not followed, within a few
/// characters, by a preference/exclusion word.
fn names_group(text: &str, term: &str) -> bool {
    text.match_indices(term).any(|(at, _)| {
        let after: String = text[at + term.len()..].chars().take(8).collect();
        !inside_other_word(text, at, term) && !contains_any(&after, NOT_EXCLUSIVE)
    })
}

/// Whether the occurrence of `term` at byte `at` sits inside one of
/// [`NOT_GROUP_WORDS`].
fn inside_other_word(text: &str, at: usize, term: &str) -> bool {
    NOT_GROUP_WORDS.iter().any(|word| {
        word.match_indices(term).any(|(offset, _)| {
            at.checked_sub(offset)
                .and_then(|start| text.get(start..))
                .is_some_and(|rest| rest.starts_with(word))
        })
    })
}

/// The words of [`Group::Multicultural`] for people from North Korea.
const FROM_NORTH_KOREA: &[&str] = &["북한이탈", "탈북", "새터민"];

/// 복지로 target tags that reserve a programme for a flagged group.
const TAG_GROUPS: &[(&str, Group)] = &[
    ("장애인", Group::Disability),
    ("보훈대상자", Group::Veteran),
    ("다문화·탈북민", Group::Multicultural),
];

/// `text` without whitespace, with full-width ASCII forms (`１９`, `～`,
/// `％`, U+FF01–U+FF5E) folded to ASCII as NFKC does, so every number and
/// sign reader sees one spelling.
pub(crate) fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            _ => c,
        })
        .collect()
}

pub(crate) fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

/// Numbers in the text with the (whitespace-free) text that follows each one,
/// up to the next number.
fn numbers(text: &str) -> Vec<(i32, &str)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        let after = &rest[start..];
        let len = after
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(after.len());
        let value = after[..len].parse::<i32>().unwrap_or(i32::MAX);
        let tail = &after[len..];
        let next = tail
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(tail.len());
        out.push((value, &tail[..next]));
        rest = tail;
    }
    out
}

/// A youth age span ("만19~39세", "19세이상34세이하", "18-34세") or a youth
/// upper bound ("만39세이하"). `text` has no whitespace.
pub(crate) fn youth_age_span(text: &str) -> bool {
    let nums = numbers(text);
    for (i, (value, tail)) in nums.iter().enumerate() {
        let year = |s: &str| s.starts_with("세") || s.starts_with("살");
        if (29..=39).contains(value) && year(tail) && tail[3..].starts_with("이하") {
            return true;
        }
        let Some((upper, upper_tail)) = nums.get(i + 1) else {
            continue;
        };
        let joiner = tail.trim_start_matches(['세', '살', '만']);
        let joined = ["~", "∼", "-", "–", "부터", "이상", "에서"]
            .iter()
            .any(|j| joiner.starts_with(j))
            && joiner.chars().count() <= 6;
        if joined && (15..=29).contains(value) && (29..=45).contains(upper) && year(upper_tail) {
            return true;
        }
    }
    false
}

/// "65세이상", "만70세이상": a senior lower bound. `text` has no whitespace.
fn senior_age_floor(text: &str) -> bool {
    numbers(text)
        .iter()
        .any(|(value, tail)| (60..=120).contains(value) && tail.starts_with("세이상"))
}

/// What separates the items of a list of eligible people.
const LIST_SEPARATORS: &[char] = &[',', '，', '·', '/', '\n', '、'];
/// Conjunctions that join list items ("한부모가족 및 다문화가족").
const LIST_CONJUNCTIONS: &[&str] = &["및", "또는", "혹은"];

/// The non-empty items of a list of eligible people split at
/// [`LIST_SEPARATORS`], squashed. The one splitter this module and
/// [`crate::youth_fit`] read lists with.
pub(crate) fn list_items(raw: &str) -> Vec<String> {
    raw.split(LIST_SEPARATORS)
        .map(squash)
        .filter(|item| !item.is_empty())
        .collect()
}

/// [`list_items`] after reading [`LIST_CONJUNCTIONS`] as separators too.
/// Only the audience lead line uses it: youth_fit's demotion rules were
/// measured on holdouts with the separator split, and reading conjunctions
/// there changes a measured verdict (holdout11 #43, "장애인 및 지역주민").
fn list_items_and_conjunctions(raw: &str) -> Vec<String> {
    let mut text = raw.to_owned();
    for word in LIST_CONJUNCTIONS {
        text = text.replace(word, ",");
    }
    list_items(&text)
}

/// The groups a lead target line names, and whether the line also lists
/// people no group models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LeadGroups {
    pub groups: Vec<Group>,
    /// Some list item of the line names no [`GROUP_TERMS`] group.
    pub open: bool,
}

pub(crate) fn lead_groups(line: &str) -> LeadGroups {
    let groups = groups_in(&squash(line));
    let open = !groups.is_empty()
        && list_items_and_conjunctions(line)
            .iter()
            .any(|item| groups_in(item).is_empty() && !of_a_veteran(item, &groups));
    LeadGroups { groups, open }
}

/// Whether a list item is the family of the veterans named beside it
/// ("국가유공자 및 유족"): the `veteran_family` answer covers them. The family
/// of a disabled person is not covered by the disability answer.
fn of_a_veteran(item: &str, groups: &[Group]) -> bool {
    const FAMILY: &[&str] = &["유족", "유가족", "배우자", "가족", "미망인"];
    let item = item.trim_start_matches("그");
    groups.contains(&Group::Veteran)
        && (item.contains(FAMILY[0]) || FAMILY.iter().any(|word| item.starts_with(word)))
}

/// How the list of `target` goes on below its first line: "○ 장애인 ○
/// 국가유공자 ○ 의왕시민" names another group and somebody no group models.
fn list_below(target: &str) -> LeadGroups {
    let mut below = LeadGroups {
        groups: Vec::new(),
        open: false,
    };
    let first = lead_groups(first_line(target)).groups;
    for line in lines_below(target) {
        let read = lead_groups(first_line(line));
        below.open |= read.open || read.groups.is_empty() && !of_a_veteran(&squash(line), &first);
        below.groups.extend(read.groups);
    }
    below
}

/// The items of the list of `target` after its first line. Only lines marked
/// as the first one is are items of that list; what is indented under them
/// explains an item.
fn lines_below(target: &str) -> Vec<&str> {
    #[derive(PartialEq)]
    enum Mark {
        None,
        Number,
        Bullet(char),
    }
    let mark = |line: &str| {
        let mut chars = line.chars();
        match (chars.next(), chars.next()) {
            (Some('0'..='9' | '가'..='하'), Some('.' | ')')) => Mark::Number,
            (Some(first), _) if first.is_alphanumeric() || "「『([".contains(first) => Mark::None,
            // The two circles sources use for one level.
            (Some('ㅇ' | '○' | '◦' | 'o'), _) => Mark::Bullet('○'),
            (Some(first), _) => Mark::Bullet(first),
            (None, _) => Mark::None,
        }
    };
    let mut lines = target
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|line| !line.is_empty());
    // A heading alone on its line stands above the list.
    let heading =
        |line: &&str| !["대상", "지원대상", "신청대상"].contains(&line.trim_end_matches(':'));
    let Some(level) = lines.find(heading).map(mark) else {
        return Vec::new();
    };
    lines.filter(|line| mark(line) == level).collect()
}

/// People no [`Group`] models, as an item of a list of who may apply.
const OTHER_PEOPLE: &[&str] = &[
    "비장애인",
    "저소득층",
    "저소득주민",
    "저소득시민",
    "취약계층",
    "수급자",
    "수급권자",
    "다자녀",
    "다둥이가족",
    "다둥이가정",
    "한부모",
    "조손",
    "청소년",
    "노약자",
    "만성질환자",
    "외국인",
    "외국인근로자",
    "재외국민",
    "영주권자",
    "난민",
    "내원환자",
    "입원환자",
    "일반인",
    "시민",
    "군민",
    "구민",
    "도민",
    "주민",
    "국민",
];

/// Whether the text says that somebody other than the group it names applies:
/// who employs, serves or buries its members, or the general public. Texts
/// without whitespace, `lead` the first line of the target.
fn others_apply(title: &str, summary: &str, target: &str, lead: &str) -> bool {
    static PATTERNS: LazyLock<[Regex; 5]> = LazyLock::new(|| {
        [
            // In a title: aid for employing them, or for whoever serves them.
            "고용(?:장려|촉진|증진|개선|유지|지원금|지원사업|시설)|표준사업장|업소(?:지원|보상)\
             |종사자|활동지원사(?:$|[^업])|(?:지원|수행|제공)인력|생활지원사|요양보호사|활동보조인|옹호인",
            // In a sentence: "노인을 고용한 업체", "지원인력에 대한 처우개선".
            "(?:장애인|노인|어르신|고령자|중장년|신중년)[가-힣]{0,2}[을를](?:신규|계속|직접)?(?:고용|채용)\
             |(?:장애인|노인|고령자|중장년|신중년)(?:신규)?(?:고용|채용)(?:한|하는|하고|사업주|기업|업체)\
             |업소에|(?:종사[자원]|지원사|보조인|보호사|도우미|(?:지원|수행|제공)인력)들?(?:에게|에대한|의?처우)",
            // Whoever it is for has died.
            "장제비|장례|장의비|사망(?:위로|조의)",
            "(?:장제비|장례비용?|장의비)[을를]?(?:지원|지급)",
            // "국민 모두 가능", "수어에 관심 있는 관내 주민"
            "(?m)^[^0-9가-힣]*(?:모든|전)?[가-힣]{0,3}(?:국민|[시도군구]민|주민)(?:모두|누구나)\
             |관심(?:이|을)?(?:있는|있으신|갖고있는|가진)(?:관내|지역|[가-힣]{1,3}[시군구])?(?:주민|[시도군구]민|국민|누구나|일반인)",
        ]
        .map(|pattern| Regex::new(pattern).expect("static pattern compiles"))
    });
    let [aid, sentence, burial, burial_aid, public] = &*PATTERNS;
    // A title that names the staff says nothing where the target goes on to
    // name the group alone.
    aid.is_match(title) && (groups_in(lead).is_empty() || aid.is_match(lead))
        || [title, summary, target]
            .iter()
            .any(|text| sentence.is_match(text))
        // The answer about veterans covers their survivors.
        || !contains_any(title, VETERAN_TERMS)
            && (burial.is_match(title) || burial_aid.is_match(summary))
        || [summary, target].iter().any(|text| public.is_match(text))
}

/// Whether a text names the family, the carers or the household of disabled
/// or old people as users of the programme. That it eases their burden says
/// what it is for, not who uses it.
fn family_uses(title: &str, texts: [&str; 2]) -> bool {
    const RELATIVES: &str = "(?:가족|가정|가구|세대|부모|보호자|배우자|자녀)";
    static PATTERNS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
        let disabled = "장애(?:인|아동|아|우|학생)(?:및|과|와|의|[·,/]|또는)?그?";
        [
            format!("{disabled}{RELATIVES}|부모(?:교육|자질|상담)|봉양|모시는가[정구]"),
            format!(
                "{disabled}{RELATIVES}(?:구성원)?들?(?:에|[을를](?:대상|위)|대상|의|이|$|[,·)\n])\
                 |장애(?:인|아)의양육|보호자(?:1인|1명)|활동보조자|노인가족\
                 |(?:노인|어르신|부모)[을를]?(?:한건물내에서)?(?:모시고|모시는(?:가[정구]|봉양|세대|자)|봉양)"
            ),
            // "가족의 부담 경감", not "가족의 부담 경감 및 복지지원"; what a
            // household may earn; somebody who lives alone.
            format!(
                "{disabled}?{RELATIVES}(?:의|에)?[가-힣·]{{0,12}}\
                 (?:부담|생활안정|의료비|삶의질|소득|세대원)[가-힣·]*\
                 |(?:독[거고]|홀로)[가-힣]{{0,14}}{disabled}(?:가구|세대)"
            ),
            "부담[을의]?(?:경감|완화|감소)및(?:복지|생활|돌봄)?지원".to_owned(),
        ]
        .map(|pattern| Regex::new(&pattern).expect("static pattern compiles"))
    });
    let [titled, named, burden, and_support] = &*PATTERNS;
    titled.is_match(title)
        || texts.iter().any(|text| {
            let text = burden.replace_all(text, |found: &regex::Captures| {
                if and_support.is_match(&found[0]) {
                    found[0].to_owned()
                } else {
                    String::new()
                }
            });
            named.is_match(&text)
        })
}

/// Whether an item of a list, naming no group, names people no group models.
fn other_people(item: &str) -> bool {
    groups_in(item).is_empty()
        // "가족 중 성북구 주민" narrows who was named before it.
        && (!item.contains('중') && OTHER_PEOPLE.iter().any(|term| item.ends_with(term))
            || starts_with_other_people(item))
}

/// "시민과", "수급자 가구", not "주민등록을" or "국민건강보험".
fn starts_with_other_people(item: &str) -> bool {
    let item = ["지역", "관내", "인근"]
        .iter()
        .find_map(|area| item.strip_prefix(area))
        .unwrap_or(item);
    OTHER_PEOPLE.iter().any(|term| {
        item.strip_prefix(term).is_some_and(|rest| {
            !rest.starts_with("등록")
                && (!term.ends_with("민")
                    || rest
                        .chars()
                        .next()
                        .is_none_or(|c| "이을를은는과와등들의에,·(".contains(c)))
        })
    })
}

/// Phrases that let in whoever is not of the group a text names.
const ANYBODY_ELSE: &[&str] = &["포함한국민", "비장애인누구나", "일반시민", "일반주민"];

/// Whom the lists of `text` name beside one of `own`: "노인, 임산부, 장애인들을
/// 위하여", "저소득층 및 국가유공자". Only items of one list count, so a
/// condition on the group's members ("등록장애인 중 수급자") names nobody.
fn named_beside(text: &str, own: &[Group]) -> LeadGroups {
    static JOINS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"및|또는|혹은|(?:과|와)\s|[,，、·ㆍ・‧∙/.]").expect("static pattern compiles")
    });
    static END: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("(?:들|등|세대|가구|가족|가정|본인|자녀|대상자|이용자|소지자)+$")
            .expect("static pattern compiles")
    });
    // A way in by age alone, not a band the members of a group are in.
    static AGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^만?(\d{1,3})세(이상|이하|미만)(?:인?자|아동|어린이|어르신|노인)?$")
            .expect("static pattern compiles")
    });
    #[derive(Clone, Copy, PartialEq)]
    enum Who {
        Of(Group),
        Other,
    }
    let age = |item: &str| {
        AGE.captures(item).map(|found| {
            let from: i32 = found[1].parse().unwrap_or(0);
            if &found[2] == "이상" && from >= 60 {
                Who::Of(Group::Senior)
            } else {
                Who::Other
            }
        })
    };
    // The last item of a list carries the rest of its sentence, the first
    // what stands before it.
    let ends = |item: &str| {
        let item = END.replace(item, "");
        let of = |terms: &[&str]| terms.iter().any(|term| item.ends_with(term));
        if of(OTHER_PEOPLE) {
            return Some(Who::Other);
        }
        GROUP_TERMS
            .iter()
            .find(|(_, terms)| of(terms))
            .map(|(group, _)| Who::Of(*group))
            .or_else(|| age(&item))
    };
    let starts = |item: &str| {
        const BEFORE: usize = 10;
        if let Some(who) = age(item).filter(|_| groups_in(item).is_empty()) {
            return Some(who);
        }
        let group = GROUP_TERMS
            .iter()
            .filter(|(_, terms)| terms.iter().any(|term| names_group(item, term)))
            .filter_map(|(group, terms)| {
                let at = terms.iter().filter_map(|term| item.find(term)).min()?;
                let before = &item[..at];
                (before.chars().count() <= BEFORE
                    && !contains_any(before, &["계층", "저소득", "수급", "차상위", "일반"]))
                .then_some((at, *group))
            })
            .min_by_key(|(at, _)| *at)
            .map(|(_, group)| Who::Of(group));
        if item.starts_with("비장애인") {
            return Some(Who::Other);
        }
        group.or_else(|| other_people(item).then_some(Who::Other))
    };
    let mut beside = LeadGroups {
        groups: Vec::new(),
        open: false,
    };
    for part in list_parts(text) {
        if contains_any(&part, LEFT_OUT) || part.contains("불가") {
            continue;
        }
        let items: Vec<String> = JOINS
            .split(&part)
            .map(squash)
            // "국가유공자와 그 가족 및 지역주민"
            .filter(|item| !["", "가족", "그가족"].contains(&item.as_str()))
            .collect();
        for first in 0..items.len() {
            let Some(who) = ends(&items[first]) else {
                continue;
            };
            let mut list = vec![who];
            for item in &items[first + 1..] {
                let Some(who) = starts(item) else { break };
                list.push(who);
                if ends(item).is_none() {
                    break;
                }
            }
            if list
                .iter()
                .any(|who| matches!(who, Who::Of(g) if own.contains(g)))
            {
                for who in list {
                    match who {
                        Who::Other => beside.open = true,
                        Who::Of(group) => beside.groups.push(group),
                    }
                }
            }
        }
    }
    let all = squash(text);
    beside.open |= contains_any(&all, ANYBODY_ELSE);
    // "노인, 장애인 등 부산광역시민 누구나", "장애인 등 거동불편자"
    static AND_SUCH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("등[가-힣]{0,8}민누구나|등(?:거동불편자|취약계층|교통약자|저소득층)")
            .expect("static pattern compiles")
    });
    beside.open |= AND_SUCH.is_match(&all);
    // "노인성 질병을 가진 65세 미만": the age that opens the row is not the
    // only way in.
    static BELOW: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("[67][0-9]세미만|6[0-4]세이하|노인성질[병환]|초로기|(?:나이|연령)제한없")
            .expect("static pattern compiles")
    });
    beside.open |= own.contains(&Group::Senior) && BELOW.is_match(&all);
    beside
}

/// Whether an item of the list `target` lets people in by two bands of age
/// ("7세 이하 및 65세 이상인 자"): no condition on a group, a way of its own.
fn two_age_bands(target: &str) -> bool {
    static BANDS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[^0-9가-힣]*(?:만\s*)?\d+세\s*(?:이하|미만)\s*(?:및|또는|,|과|와)\s*(?:만\s*)?\d+세\s*이상")
            .expect("static pattern compiles")
    });
    target.lines().any(|line| BANDS.is_match(line))
}

/// The sentences of `text`, what stands in brackets and after a colon apart.
/// Brackets right behind a group say which of its members ("등록장애인(만성
/// 질환자 및 18세 미만)"), so they are left out.
fn list_parts(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    // A footnote explains the list, it is none of its items.
    let lines = text
        .split(['\r', '\n'])
        .map(|line| line.split('※').next().unwrap_or(line).replace(". ", "\n"));
    for line in lines.flat_map(|line| {
        line.split(['\n', ':', '*'])
            .map(str::to_owned)
            .collect::<Vec<_>>()
    }) {
        // One buffer for each open bracket.
        let mut open = vec![String::new()];
        for c in line.chars() {
            match c {
                '(' | '（' | '[' => open.push(String::new()),
                ')' | '）' | ']' if open.len() > 1 => {
                    let inside = open.pop();
                    let before = squash(open.last().expect("the line itself"));
                    let of_a_group = GROUP_TERMS
                        .iter()
                        .any(|(_, terms)| terms.iter().any(|term| before.ends_with(term)));
                    parts.extend(inside.filter(|_| !of_a_group));
                }
                _ => open.last_mut().expect("the line itself").push(c),
            }
        }
        parts.extend(open);
    }
    parts
}

pub(crate) fn first_line(text: &str) -> &str {
    text.trim_start_matches(|c: char| c.is_whitespace() || "○ㅇ-·*◦•".contains(c))
        .lines()
        .next()
        .unwrap_or("")
}

/// Groups named as the subject of `text` (no whitespace), ignoring a line
/// that only favours or excludes the group.
pub(crate) fn groups_in(text: &str) -> Vec<Group> {
    let mut groups: Vec<Group> = GROUP_TERMS
        .iter()
        .filter(|(_, terms)| terms.iter().any(|term| names_group(text, term)))
        .map(|(group, _)| *group)
        .collect();
    if senior_age_floor(text) && !groups.contains(&Group::Senior) {
        groups.push(Group::Senior);
    }
    groups
}

/// The groups a title, or a target whose lead line names only groups,
/// reserves a programme for, read as [`classify`] reads them but before its
/// youth reset (which drops them whenever a youth signal is present). For a
/// caller that must tell "youth" from "youth, and reserved for another group
/// too". A lead line that also lists people no group models ("기초생활수급자,
/// 장애인, 청년") is open to them, so it reserves nothing.
pub fn reserved_groups(title: &str, target: Option<&str>) -> Vec<Group> {
    let mut groups = groups_in(&squash(title));
    let lead = lead_groups(first_line(target.unwrap_or("")));
    if !lead.open {
        for group in lead.groups {
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
    }
    groups
}

/// A scholarship can pay a student for helping a named population.
/// Require both an activity and explicit compensation for the work. A
/// group named in the *applicant* text or source tags still applies.
fn paid_service_to_others(title: &str, summary: &str) -> bool {
    let activity = contains_any(
        title,
        &["멘토링", "학습지도", "교육봉사", "튜터링", "돌봄봉사"],
    );
    let compensation = contains_any(
        summary,
        &[
            "활동시급",
            "시간당활동비",
            "활동시간당",
            "멘토활동비",
            "봉사시간당",
            "멘토에게지급",
        ],
    );
    activity && compensation && !contains_any(title, &["전용", "한정", "멘토대상", "멘토만"])
}

/// The part of a 복지로 central target that says who applies. The field is
/// prose, its lines separated by bare carriage returns: remarks in brackets
/// (exceptions, a law's articles) are dropped, and the text ends at the first
/// clause that excludes or limits people, because the lines after it list
/// who may not apply.
fn central_applicants(target: &str) -> String {
    let mut depth = 0usize;
    let plain: String = target
        .chars()
        .filter(|c| match c {
            '(' | '（' => {
                depth += 1;
                false
            }
            ')' | '）' => {
                depth = depth.saturating_sub(1);
                false
            }
            // An unclosed bracket ends with its line.
            '\r' | '\n' => {
                depth = 0;
                true
            }
            _ => depth == 0,
        })
        .collect();
    plain
        .split(['\r', '\n', '※', '*'])
        .take_while(|clause| !clause.contains("제외") && !clause.contains("제한"))
        .map(squash)
        .collect::<Vec<_>>()
        .join("\n")
}

/// A stage of military service a programme is reserved for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceStage {
    /// Called up or enlisting ("입영지원금").
    Joining,
    /// In service, 사회복무요원 included ("군복무 청년 상해보험").
    Serving,
    /// About to be discharged ("전역예정장병").
    Leaving,
    /// 제대군인.
    Discharged,
}

impl ServiceStage {
    /// Whether a user with this `military_status` answer may be in the
    /// stage, now or as the next step of their service.
    fn admits(self, status: &str) -> bool {
        match status {
            "none" => false,
            "planned" => matches!(self, Self::Joining | Self::Serving),
            "discharged" => self == Self::Discharged,
            _ => true,
        }
    }
}

/// The words that name each stage in a title. Each stands on its own or in
/// a known compound: not 옹진군 인재, 심장병, 몰입영어 or 병역명문가 (an honour
/// for a family).
static SERVICE_TITLES: LazyLock<[(ServiceStage, Regex); 4]> = LazyLock::new(|| {
    [
        (
            ServiceStage::Joining,
            r"(?:^|[^가-힣]|병역|현역)입영|병역\s?(?:감면|이행)",
        ),
        (
            ServiceStage::Serving,
            r"(?:^|[^가-힣])군\s?복무|현역(?:병|\s?군인)|사회복무요원|상근예비역|(?:^|[^가-힣]|거주|직업|전입)군인(?:$|[^재])|(?:^|[^가-힣]|군|청년)장병|장기간부(?:$|[^가-힣])",
        ),
        (ServiceStage::Leaving, r"전역\s?예정"),
        (ServiceStage::Discharged, r"제대\s?군인"),
    ]
    .map(|(stage, pattern)| (stage, Regex::new(pattern).expect("static pattern compiles")))
});

/// People a title or lead line lists beside soldiers: one way in of several.
static NOT_SOLDIERS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"학생|주민|시민|국민|일반인|청년|구직자|유공자|보훈|장애인|경찰|소방|공무원|근로자|어르신|노인|수급자",
    )
    .expect("static pattern compiles")
});

/// The stages of service a programme is reserved for, read from its title:
/// target lines name soldiers only among others, in age extensions, bonuses
/// and exclusions. Empty when the title or the first target line lists other
/// people too, or the benefit is a family's (유족, 자녀), an employer's or a
/// pension's: the applicant's own service does not decide those.
fn service_stages(title: &str, target: &str) -> Vec<ServiceStage> {
    // The word soldiers only qualify: "제대군인 채용기업", "군인연금".
    static HELD_BY_OTHERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:군인|장병|현역병|요원)\s?(?:연금|[가-힣]*(?:기업|기관))")
            .expect("static pattern compiles")
    });
    let named = |text: &str| SERVICE_TITLES.iter().any(|(_, words)| words.is_match(text));
    let others = |text: &str| {
        let mut text = text.to_owned();
        for word in LIST_CONJUNCTIONS {
            text = text.replace(word, ",");
        }
        text.split(LIST_SEPARATORS)
            .any(|item| NOT_SOLDIERS.is_match(item) && !named(item))
    };
    let mut stages: Vec<ServiceStage> = SERVICE_TITLES
        .iter()
        .filter(|(_, words)| words.is_match(title))
        .map(|(stage, _)| *stage)
        .collect();
    if stages.is_empty()
        || contains_any(
            title,
            &[
                "유족",
                "자녀",
                "가족",
                "배우자",
                "부모",
                "제외",
                "우대",
                "가점",
            ],
        )
        || HELD_BY_OTHERS.is_match(title)
        || contains_any(&squash(target), &["유족", "자녀교육"])
        || others(title)
        || contains_any(&squash(first_line(target)), &["일반국민", "일반인"])
    {
        return Vec::new();
    }
    // Still open after discharge: a claim on insurance that covered the
    // service, or a payment for an enlistment since a past date.
    static SINCE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"소급|\d\s?\.?\s?부터\s?입영").expect("static pattern compiles")
    });
    if title.contains("보험") || SINCE.is_match(target) {
        stages.push(ServiceStage::Discharged);
    }
    stages
}

pub fn classify(t: &AudienceText) -> Audience {
    let service = service_stages(t.title, t.target.unwrap_or(""));
    // A 복지로 central target names every route of a scheme and the laws
    // behind it. It is read for a youth signal below and reserves nothing:
    // its lead line is no list of who alone may apply.
    let central = if t.source_type == "national_welfare" {
        central_applicants(t.target.unwrap_or(""))
    } else {
        String::new()
    };
    let whole_target = t.target.unwrap_or("");
    let t = &AudienceText {
        target: t.target.filter(|_| t.source_type != "national_welfare"),
        ..*t
    };
    let title = squash(t.title);
    let summary = squash(t.summary.unwrap_or(""));
    let target = squash(t.target.unwrap_or(""));
    let all = format!("{title}\n{summary}\n{target}");

    let life_youth_only = t.life_stages.is_some_and(|stages| {
        let stages: Vec<&str> = stages
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        !stages.is_empty() && stages.iter().all(|s| *s == "청년" || *s == "청소년")
    });
    let stages = LifeStages::read(t.life_stages.unwrap_or(""));
    let tags = crate::special_group::tags(t.target_tags.unwrap_or(""));
    let low_income = tags.contains(&crate::special_group::LOW_INCOME);
    let band_youth = matches!((t.min_age, t.max_age), (lo, Some(hi))
        if (24..=45).contains(&hi) && lo.is_none_or(|lo| (14..=29).contains(&lo)));
    let strong_youth = t.curated_youth
        || YOUTH_SOURCES.contains(&t.source_type)
        || contains_any(&all, YOUTH_TERMS)
        || youth_age_span(&all)
        || life_youth_only
        || band_youth;

    // 보조금24 tags most 청년 창업 programmes 소상공인 or 법인 even when
    // 예비창업자 apply ("창업희망청년", "예비창업자"), so for a youth programme
    // only explicit text ("개인 신청 불가") rules individuals out.
    let applicant = match applicant(t.applicant_kinds, t.target.unwrap_or("")) {
        (_, Basis::Kinds) if strong_youth => Applicant::Individual,
        (applicant, _) => applicant,
    };

    let mut groups = Vec::new();
    let mut lead = lead_groups(first_line(t.target.unwrap_or("")));
    let mut title_groups = groups_in(&title);
    // Who learns about a group is not of it.
    static AND_RESIDENTS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("및[가-힣]*(?:외국인|주민)").expect("static pattern compiles"));
    lead.open |= !title_groups.is_empty()
        && (contains_any(&title, &["인식개선", "이해교육"])
            || lead.groups.is_empty() && AND_RESIDENTS.is_match(&title));
    // A title that names the group says whose the list below it is.
    if title_groups.is_empty() && !lead.groups.is_empty() {
        let below = list_below(t.target.unwrap_or(""));
        lead.open |= below.open;
        lead.groups.extend(below.groups);
    }
    if paid_service_to_others(&title, &summary) {
        title_groups.retain(|g| lead.groups.contains(g));
    }
    static AGE_AND_OTHERS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new("(?:어르신|노인|고령자|중장년)등").expect("static pattern compiles")
    });
    let titled = !title_groups.is_empty() && !AGE_AND_OTHERS.is_match(&title);
    let title_only = if lead.groups.is_empty()
        || strong_youth
        || title_groups.iter().any(|group| lead.groups.contains(group))
    {
        Vec::new()
    } else {
        title_groups.clone()
    };
    for group in title_groups.into_iter().chain(lead.groups.iter().copied()) {
        if !groups.contains(&group) {
            groups.push(group);
        }
    }
    // A tag is a way to find a programme: where the source describes it
    // without a word about the group, the group is left to ask and rules
    // nobody out.
    let described = !(summary.is_empty() && target.is_empty() && central.is_empty());
    let mut tagged_only = Vec::new();
    if let Some(tags) = t.target_tags {
        let tags: Vec<&str> = tags
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        // Reserved only when every tag is a flagged group: "저소득, 장애인"
        // is open to any low-income applicant.
        let tagged: Vec<Group> = tags
            .iter()
            .filter_map(|tag| TAG_GROUPS.iter().find(|(t, _)| t == tag).map(|(_, g)| *g))
            .collect();
        if !tags.is_empty() && tagged.len() == tags.len() {
            let words = groups_in(&format!("{all}\n{central}"));
            for group in tagged {
                if !groups.contains(&group) {
                    groups.push(group);
                    if described && !words.contains(&group) {
                        tagged_only.push(group);
                    }
                }
            }
        }
    }
    // The question is about a multicultural family: a person from North Korea
    // answers it either way, so a row for them stays to be asked about.
    if let Some(at) = groups.iter().position(|g| *g == Group::Multicultural) {
        let named = |terms: &[&str]| contains_any(&all, terms) || contains_any(&central, terms);
        if named(FROM_NORTH_KOREA) {
            groups.push(Group::Unmodelled);
            if !named(&["다문화", "결혼이민"]) {
                groups.remove(at);
            }
        }
    }
    let central_youth = contains_any(&central, YOUTH_TERMS)
        || contains_any(&central, WEAK_YOUTH_TERMS)
        || youth_age_span(&central);
    let youth = strong_youth
        || (groups.is_empty() && (central_youth || contains_any(&all, WEAK_YOUTH_TERMS)));
    // Whoever else the source lets in keeps the row open: a list names them
    // beside the group, in the title, the target or the summary.
    let lines: String = whole_target
        .lines()
        .map(|line| squash(line) + "\n")
        .collect();
    let others_apply = others_apply(&title, &summary, &lines, &squash(first_line(whole_target)));
    let mut names_others = others_apply;
    if !groups.is_empty() {
        for text in [t.title, whole_target, t.summary.unwrap_or("")] {
            let beside = named_beside(text, &groups);
            names_others |= beside.open;
            for group in beside.groups {
                // The laws a central target cites name groups too.
                if central.is_empty() && !groups.contains(&group) {
                    // What a youth row names beside its lead line is no
                    // closed list (below).
                    lead.open |= youth;
                    groups.push(group);
                }
            }
        }
        // "장애인 저소득주민 건강보험료": two items without a sign between.
        static SIDE_BY_SIDE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new("장애인저소득(?:주민|층)").expect("static pattern compiles")
        });
        // Long-term care is for the old and for younger people with an
        // illness of old age (노인장기요양보험법 제2조), whatever the row says.
        names_others |= SIDE_BY_SIDE.is_match(&title)
            || groups.contains(&Group::Senior) && title.contains("장기요양")
            || two_age_bands(whole_target)
            || lines_below(whole_target)
                .iter()
                .map(|line| squash(first_line(line)))
                // Who comes first among the members is no way in.
                .any(|line| !line.contains("순위") && other_people(&line));
        lead.open |= names_others;
    }
    let mut open_groups = Vec::new();
    if youth {
        // A lead line every item of which names a group says who among the
        // young may apply ("만 19~34세 등록 장애인", "등록 장애인 청년"):
        // youth and reserved, capped by [`membership`] (review2 M2). A group
        // named only in the title or the tags ("장애인 청년 취업지원",
        // "청년·장애인 일자리") may be the audience or one route of several:
        // an open reservation, never a closed one (review M1).
        let (closed, open): (Vec<Group>, Vec<Group>) = groups
            .into_iter()
            // "노인" beside the young says who else, not who alone.
            .partition(|group| {
                !lead.open
                    && lead.groups.contains(group)
                    && !matches!(group, Group::Senior | Group::MiddleAged)
            });
        groups = closed;
        open_groups = open;
    } else if !tagged_only.is_empty() {
        groups.retain(|group| !tagged_only.contains(group));
        open_groups = tagged_only;
    }
    // Read after the youth signal, which it does not change.
    let applicants = [&target, &central, &summary]
        .into_iter()
        .find(|text| !text.is_empty())
        .map_or("", String::as_str);
    if reserved_for_victims(&title, first_line(t.target.unwrap_or("")), applicants) {
        open_groups.push(Group::Unmodelled);
    }
    let youth_only = (t.max_age.is_none())
        .then(|| {
            if not_for_the_young_themselves(&title, &format!("{summary}\n{lines}")) {
                return None;
            }
            let titled = title_names_only_the_young(&title);
            let others = [t.summary, t.target]
                .into_iter()
                .flatten()
                .any(|text| names_others_beside_the_young(&squash(text)))
                || summary.contains("청년부부");
            // A title alone may name the young among others: "청년창업
            // 특례보증" is for "소기업, 소상공인" by its text.
            let text = format!("{summary}{lines}");
            let young = text.is_empty() || contains_any(&text, YOUTH_TERMS);
            if titled && life_youth_only && young && !others {
                Some(YouthOnly::Stated)
            } else {
                (titled || life_youth_only).then_some(YouthOnly::Hinted)
            }
        })
        .flatten();
    // Where the source gives no target, the summary of a row for the young
    // says what they do ("미취업 청년의 응시료").
    let told = match t.summary {
        Some(summary) if youth_only.is_some() && whole_target.trim().is_empty() => summary,
        _ => whole_target,
    };
    Audience {
        youth,
        applicant,
        groups,
        groups_closed: !lead.open,
        names_others,
        others_apply,
        family: family_uses(&title, [&summary, &lines]),
        circumstance: contains_any(&title, CIRCUMSTANCES),
        named: {
            use crate::applicant_state::Named;
            let read = || Named::read(t.title, t.summary.unwrap_or(""), whole_target);
            match applicant {
                Applicant::Individual => Named::Person,
                // The source names a business owner, whatever the text adds.
                Applicant::Business if read() == Named::Institution => Named::Owner,
                _ => read(),
            }
        },
        names_owner: crate::applicant_state::Named::names_owner(whole_target),
        states: crate::applicant_state::States::read(t.title, told),
        family_named: crate::applicant_state::Family::read(t.title),
        newlyweds: crate::applicant_state::Family::names_newlyweds(t.title),
        parental_leave: title.contains("육아휴직") || title.contains("육아기"),
        childless: crate::youth_fit::Childless::read(
            t.title,
            t.summary.unwrap_or(""),
            whole_target,
        ),
        open_groups,
        holder: None,
        holder_unreadable: false,
        service,
        min_age: t.min_age.filter(|min| *min > 0),
        age_ways: t.age_ways,
        titled,
        title_only,
        stated_ages: t
            .summary
            .filter(|_| t.min_age.is_none() && t.max_age.is_none())
            .and_then(|text| stated_ages(first_line(text))),
        youth_only,
        stages,
        small_child: stages.infant && stages.children_until().is_some() && !low_income,
        tags,
        listed: listed_groups(whole_target),
    }
}

/// The groups an age or a child answers whose word is all a line of `target`
/// says before a bracket.
fn listed_groups(target: &str) -> Vec<Group> {
    let items: Vec<String> = target
        .lines()
        .map(line_subject)
        .map(|line| line.split(['(', ':']).next().unwrap_or("").to_owned())
        .collect();
    GROUP_TERMS
        .iter()
        .filter(|(group, _)| matches!(group, Group::Senior | Group::Child))
        .filter(|(_, terms)| items.iter().any(|item| terms.contains(&item.as_str())))
        .map(|(group, _)| *group)
        .collect()
}

/// Whether the title (no whitespace) names 청년 and nobody beside them:
/// "청년 월세 지원", not "신혼부부 및 청년", "청년·여성" or "청년과 어르신".
fn title_names_only_the_young(title: &str) -> bool {
    title.contains("청년") && !names_others_beside_the_young(title) && groups_in(title).is_empty()
}

/// Whether a title for the young is about whom a business hires, or its text
/// opens the row to every resident. Texts without whitespace.
fn not_for_the_young_themselves(title: &str, text: &str) -> bool {
    static PATTERNS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        [
            "(?m)청년[가-힣]{0,6}[을를](?:정규직)?(?:신규)?(?:채용|고용)(?:한|시|하는|하고)\
             |일자리를창출한|인건비지원을통해기업의|기업\\d+개사\
             |대상\\)?:?(?:[가-힣]{0,12}및)?[가-힣]{0,4}[시군구도]민|[시군구도]민으로서",
            "(?:하는|인)자(?:에|를|$)",
        ]
        .map(|pattern| Regex::new(pattern).expect("static pattern compiles"))
    });
    let [others, whoever] = &*PATTERNS;
    title.contains("청년")
        && (contains_any(title, &["고용연계", "강소기업"])
            || others.is_match(text)
            || !text.contains("청년") && whoever.is_match(text))
}

/// Whether `text` (no whitespace) names somebody beside 청년: "신혼부부·청년",
/// "저소득층, 청년, 신혼부부".
fn names_others_beside_the_young(text: &str) -> bool {
    static BESIDE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            "청년(?:층)?(?:[·ㆍ,/&+]|및|과|와|또는)|(?:[·ㆍ,/&+]|및|과|와|또는)청년|신혼|여성",
        )
        .expect("static pattern compiles")
    });
    BESIDE.is_match(text)
}

/// What the applicant verdict was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Basis {
    /// The source's structured applicant kinds (`사용자구분`).
    Kinds,
    /// An explicit phrase in the target text, or nothing at all.
    Text,
}

/// `target` is the stored target text, line breaks intact.
fn applicant(kinds: Option<&str>, target: &str) -> (Applicant, Basis) {
    if let Some(kinds) = kinds.filter(|k| !k.trim().is_empty()) {
        let kinds: Vec<&str> = kinds.split("||").map(str::trim).collect();
        let applicant = if kinds.iter().any(|k| *k == "개인" || *k == "가구") {
            Applicant::Individual
        } else if kinds.contains(&"소상공인") {
            Applicant::Business
        } else if kinds.contains(&"법인/시설/단체") {
            Applicant::Organisation
        } else {
            Applicant::Individual
        };
        return (applicant, Basis::Kinds);
    }
    let squashed = squash(target);
    let university = UNIVERSITY_APPLICANTS.iter().any(|name| {
        squashed.match_indices(name).any(|(at, _)| {
            let after: String = squashed[at + name.len()..].chars().take(4).collect();
            !after.contains('생')
        })
    });
    let subjects: Vec<String> = target.lines().map(line_subject).collect();
    let subject_is = |phrases: &[&str]| {
        subjects
            .iter()
            .any(|subject| phrases.iter().any(|p| subject.starts_with(p)))
    };
    let applicant = if contains_any(&squashed, ORGANISATION_PHRASES)
        || university
        || subject_is(ORGANISATION_SUBJECTS)
    {
        Applicant::Organisation
    } else if subject_is(BUSINESS_SUBJECTS) {
        Applicant::Business
    } else {
        Applicant::Individual
    };
    (applicant, Basis::Text)
}

/// One target line without bullets, whitespace or a leading
/// [`APPLICANT_LABELS`] label: "○ 지원대상 : 기관 대상" → "기관대상".
fn line_subject(line: &str) -> String {
    let line =
        squash(line.trim_start_matches(|c: char| c.is_whitespace() || "○ㅇ-·*◦•".contains(c)));
    let rest = APPLICANT_LABELS
        .iter()
        .find_map(|label| line.strip_prefix(label))
        .unwrap_or(&line);
    rest.trim_start_matches([':', '：', ')', ']', '-'])
        .to_owned()
}

/// Whether no individual can apply (in any mode): an organisation-only row,
/// or a business-only row for a user who is not self-employed. Who among
/// individuals the row is reserved for is [`membership`].
pub fn hard_exclusion(audience: &Audience, profile: &AudienceProfile) -> Option<AudienceExclusion> {
    match audience.applicant {
        Applicant::Organisation => Some(AudienceExclusion::NotIndividual),
        Applicant::Business if !profile.self_employed => Some(AudienceExclusion::NotIndividual),
        _ => None,
    }
}

/// The user's membership of one group: `Pass` known inside, `Fail` known
/// outside, `Unknown` otherwise. The one reading of a group against a
/// profile. Groups with no profile answer (pregnancy, farming, children)
/// are always unknown.
fn group_membership(group: Group, audience: &Audience, profile: &AudienceProfile) -> RuleVerdict {
    // A lower age the row states beats the one its word stands for ("중장년
    // 1인가구" from 34); one below the middle age is another group's.
    // Nor does an age beside other ways in leave anybody out.
    let says_so = !audience.age_ways.others && (audience.min_age.is_some() || audience.titled);
    let by_age = |word: i32| {
        let from = audience.min_age.map_or(word, |min| min.min(word));
        let member = if from < MIDDLE_AGE { word } else { from };
        match (profile.youngest_age.or(profile.age), profile.age) {
            (Some(youngest), _) if youngest >= member => RuleVerdict::Pass,
            (_, Some(oldest)) if oldest < from && says_so => RuleVerdict::Fail,
            _ => RuleVerdict::Unknown,
        }
    };
    let by_flag = |flag: Option<bool>| match flag {
        Some(true) => RuleVerdict::Pass,
        Some(false) => RuleVerdict::Fail,
        None => RuleVerdict::Unknown,
    };
    match group {
        Group::Senior => by_age(OLD),
        Group::MiddleAged => by_age(MIDDLE_AGE),
        Group::Disability => by_flag(profile.has_disability),
        Group::Veteran => by_flag(profile.veteran_family),
        Group::Multicultural => by_flag(profile.multicultural_family),
        Group::SelfEmployed if profile.self_employed => RuleVerdict::Pass,
        Group::Pregnancy
        | Group::FarmFishery
        | Group::Child
        | Group::SelfEmployed
        | Group::Unmodelled => RuleVerdict::Unknown,
    }
}

/// Where the middle-aged ("중장년") begin.
const MIDDLE_AGE: i32 = 40;
/// The first age some row calls old.
const OLD: i32 = 60;

/// The group a stored youth_fit tier reserves a row for, read with its
/// stored target: one closed part of [`membership`]. `None` for a fit row.
pub fn tier_group(tier: crate::youth_fit::Tier) -> Option<Group> {
    use crate::youth_fit::{Target, Verdict};
    let by_target = |target: Option<Target>| match target {
        Some(Target::FarmFishery) => Group::FarmFishery,
        Some(Target::Child) => Group::Child,
        Some(Target::Disability) => Group::Disability,
        Some(Target::Veteran) => Group::Veteran,
        Some(Target::Business) => Group::SelfEmployed,
        Some(Target::Elder | Target::Organisation | Target::Other) | None => Group::Unmodelled,
    };
    match tier.verdict {
        Verdict::Fit => None,
        Verdict::OffTarget => Some(by_target(tier.target)),
        Verdict::BusinessOnly => Some(Group::SelfEmployed),
        Verdict::ChildOnly => Some(Group::Child),
        Verdict::DisabilityOnly => Some(Group::Disability),
        Verdict::VeteranOnly => Some(Group::Veteran),
    }
}

/// The groups a profile flag answers, with the flag's field in
/// [`crate::rule_engine::FIELDS`].
const GROUP_FIELDS: [(Group, &str); 3] = [
    (Group::Disability, "has_disability"),
    (Group::Veteran, "veteran_family"),
    (Group::Multicultural, "is_multicultural_family"),
];

/// The profile field that answers a group.
fn group_field(group: Group) -> Option<&'static str> {
    GROUP_FIELDS
        .iter()
        .find(|(g, _)| *g == group)
        .map(|(_, field)| *field)
}

/// Whether `field` is a profile flag that declares membership of a group
/// ([`GROUP_FIELDS`]): left unanswered on a row that asks it, the row is
/// for a group the user has not declared.
pub fn is_group_field(field: &str) -> bool {
    GROUP_FIELDS.iter().any(|(_, f)| *f == field)
}

/// Whether a user may belong to who a programme is reserved for: the
/// audience groups read from its text and its stored youth_fit tier with its
/// target ([`tier_group`]). One check beside the structural checks
/// ([`crate::structural::CheckKind::Audience`]); the list and the assistant
/// card both take it from here, so a reserved row's status never exceeds
/// it, whatever keeps the row listed (an exempt profile, a question that
/// asks for the target). Construct with [`membership`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Membership {
    checks: Vec<StructuralCheck>,
}

impl Membership {
    /// The audience checks (none for a row reserved for nobody): `Pass`
    /// (known inside a group), `Fail` (a closed list the user is known to be
    /// outside of), or `Unknown` once per unanswered flag that would settle
    /// it, else once with no field ("지원 대상" to confirm).
    pub fn checks(&self) -> &[StructuralCheck] {
        &self.checks
    }

    /// The list hides the row: the user is known outside every group.
    pub fn hides(&self) -> bool {
        self.checks.iter().any(|c| c.status == RuleVerdict::Fail)
    }
}

/// Whether the user is known, by an answer or their age, to be outside the
/// group the row is reserved for: the part of [`membership`] about who the
/// user is, without what they hold. A list to browse leaves such a row out;
/// nothing unanswered ever does.
pub fn outside_group(
    audience: &Audience,
    tier: Option<crate::youth_fit::Tier>,
    profile: &AudienceProfile,
) -> bool {
    reserved_checks(audience, tier, profile)
        .iter()
        .any(|check| check.status == RuleVerdict::Fail)
}

/// Whether an answer, not the age, puts the user outside the group. An age
/// alone leaves a row at the end of a list: a relative may be looking for the
/// person it is for.
pub fn closed_by_answer(
    audience: &Audience,
    tier: Option<crate::youth_fit::Tier>,
    profile: &AudienceProfile,
) -> bool {
    outside_group(audience, tier, profile)
        && outside_group(
            audience,
            tier,
            &AudienceProfile {
                age: None,
                youngest_age: None,
                ..*profile
            },
        )
}

/// The membership check of a row. `audience` is its [`classify`] result;
/// `tier` its stored youth_fit verdict and target. Pass = known inside a
/// modelled group; Fail = a closed list known outside every group, or a
/// reserved tier the profile answers against; Unknown = everything else,
/// including an open list ([`Audience::groups_closed`]) and an unanswered
/// flag.
pub fn membership(
    audience: &Audience,
    tier: Option<crate::youth_fit::Tier>,
    profile: &AudienceProfile,
) -> Membership {
    let mut checks = reserved_checks(audience, tier, profile);
    if audience.outside_service(profile) {
        return Membership { checks };
    }
    // The holder requirement is one more condition that must admit
    // (review C2): Pass when held, Fail (hidden) when answered "no",
    // otherwise Unknown with the field as the missing check.
    if let Some(holder) = &audience.holder {
        checks.push(StructuralCheck {
            kind: CheckKind::Audience,
            status: profile.holdings.verdict(holder),
            missing_field: (profile.holdings.verdict(holder) == RuleVerdict::Unknown)
                .then_some(holder.field.name()),
            unresolved_scope: false,
            exposure_only: false,
            exception: false,
        });
    }
    if audience.holder_unreadable {
        checks.push(StructuralCheck {
            kind: CheckKind::Audience,
            status: RuleVerdict::Unknown,
            missing_field: None,
            unresolved_scope: true,
            exposure_only: false,
            exception: false,
        });
    }
    Membership { checks }
}

/// The checks of who the row is reserved for: the stage of service, the
/// groups of its text and its stored tier. Known outside by the service
/// answer settles the row; one that fits adds nothing, for length of service
/// or rank is asked too.
fn reserved_checks(
    audience: &Audience,
    tier: Option<crate::youth_fit::Tier>,
    profile: &AudienceProfile,
) -> Vec<StructuralCheck> {
    if audience.outside_service(profile) {
        return vec![StructuralCheck {
            kind: CheckKind::Audience,
            status: RuleVerdict::Fail,
            missing_field: None,
            unresolved_scope: false,
            exposure_only: false,
            exception: false,
        }];
    }
    // (group, closed): text groups close with the list. A tier is the
    // classifier's hedged reading ("…일 수 있음"), so it closes only on a
    // flag the user answered against it; on age or anything else it admits
    // (Pass) or stays Unknown, never a stated mismatch (review-final H-1).
    let mut parts: Vec<Vec<(Group, bool)>> = Vec::new();
    if !audience.groups.is_empty() {
        parts.push(
            audience
                .groups
                .iter()
                .map(|group| (*group, audience.groups_closed))
                .collect(),
        );
    }
    if !audience.open_groups.is_empty() {
        parts.push(audience.open_groups.iter().map(|g| (*g, false)).collect());
    }
    if let Some(group) = tier.and_then(tier_group) {
        // The age a row for older people states decides it, as the age check;
        // without one the user's age says only that they may be meant. An age
        // beside other ways in decides it for those inside.
        let inside = audience.age_ways.older.is_some_and(|band| {
            profile
                .age
                .is_some_and(|oldest| band.holds(profile.youngest_age.unwrap_or(oldest), oldest))
        });
        let by_age = tier.is_some_and(|t| t.target == Some(crate::youth_fit::Target::Elder))
            && (inside || audience.min_age.is_some_and(|min| min > YOUNG));
        if !by_age {
            // The tier has one group per row. A "no" to it rules nobody out who is,
            // or may be, in another group the same list of the text names, as far
            // as an answer tells: children or farmers are never known. An age
            // beside veterans is one more condition ("65세 이상 참전유공자"). Where
            // the text lets in people no group models, or names groups but not
            // this one, a "no" rules nobody out.
            let answered_flag = group_field(group).is_some();
            let closed = answered_flag
                && !audience.names_others
                && (audience.groups.is_empty() || audience.groups.contains(&group));
            let named = [&audience.groups, &audience.open_groups]
                .into_iter()
                .filter(|list| answered_flag && list.contains(&group))
                .flatten()
                .filter(|g| match g {
                    Group::Senior | Group::MiddleAged => group != Group::Veteran,
                    Group::SelfEmployed => profile.self_employed,
                    _ => group_field(**g).is_some(),
                });
            let groups = std::iter::once(&group).chain(named);
            parts.push(groups.map(|g| (*g, closed)).collect());
        }
    }
    if !audience.title_only.is_empty() {
        parts.push(audience.title_only.iter().map(|g| (*g, false)).collect());
    }
    let mut checks = group_checks(&parts, audience, profile);
    if let Some(status) = beyond_youth(audience, profile) {
        checks.push(StructuralCheck {
            kind: CheckKind::Audience,
            status,
            missing_field: None,
            unresolved_scope: false,
            exposure_only: false,
            exception: false,
        });
    }
    checks
}

/// A row for young people alone that states no upper age, for someone who may
/// be beyond it: known above every limit of the catalogue, or to be asked.
/// `None`: young, or not such a row.
fn beyond_youth(audience: &Audience, profile: &AudienceProfile) -> Option<RuleVerdict> {
    let only = audience.youth_only?;
    let oldest = profile.age.filter(|age| *age > YOUNG)?;
    let youngest = profile.youngest_age.unwrap_or(oldest);
    Some(if only == YouthOnly::Stated && youngest > YOUTH_LIMIT {
        RuleVerdict::Fail
    } else {
        RuleVerdict::Unknown
    })
}

/// The checks of the reserved-group parts: none when the row is reserved
/// for nobody.
fn group_checks(
    parts: &[Vec<(Group, bool)>],
    audience: &Audience,
    profile: &AudienceProfile,
) -> Vec<StructuralCheck> {
    if parts.is_empty() {
        return Vec::new();
    }
    // Each part is one "reserved for any of these" list; all must admit.
    let verdicts: Vec<RuleVerdict> = parts
        .iter()
        .map(|groups| {
            let each: Vec<RuleVerdict> = groups
                .iter()
                .map(|(group, _)| group_membership(*group, audience, profile))
                .collect();
            let closed = groups.iter().all(|(_, closed)| *closed);
            if each.contains(&RuleVerdict::Pass) {
                RuleVerdict::Pass
            } else if closed
                && each.iter().all(|v| *v == RuleVerdict::Fail)
                // The other answers are about the family already.
                && !(audience.family
                    && groups
                        .iter()
                        .any(|(group, _)| matches!(group, Group::Disability | Group::Senior)))
            {
                RuleVerdict::Fail
            } else {
                RuleVerdict::Unknown
            }
        })
        .collect();
    let check = |status, missing_field| StructuralCheck {
        kind: CheckKind::Audience,
        status,
        missing_field,
        unresolved_scope: false,
        exposure_only: false,
        exception: false,
    };
    let checks = if verdicts.contains(&RuleVerdict::Fail) {
        vec![check(RuleVerdict::Fail, None)]
    } else if verdicts.iter().all(|v| *v == RuleVerdict::Pass) {
        vec![check(RuleVerdict::Pass, None)]
    } else {
        // The unanswered flags of the undecided parts, in FIELDS order.
        let mut asks: Vec<&'static str> = parts
            .iter()
            .zip(&verdicts)
            .filter(|(_, v)| **v == RuleVerdict::Unknown)
            .flat_map(|(groups, _)| groups.iter())
            .filter(|(group, _)| {
                group_membership(*group, audience, profile) == RuleVerdict::Unknown
            })
            .filter_map(|(group, _)| group_field(*group))
            .collect();
        asks.sort_by_key(|field| {
            crate::rule_engine::FIELDS
                .iter()
                .position(|spec| spec.name == *field)
        });
        asks.dedup();
        if asks.is_empty() {
            vec![check(RuleVerdict::Unknown, None)]
        } else {
            asks.into_iter()
                .map(|field| check(RuleVerdict::Unknown, Some(field)))
                .collect()
        }
    };
    checks
}

/// Whether the title itself names young people ("청년 월세", "대학생 학자금",
/// "만19~39세"): a stronger ranking signal than a youth source or target text.
pub fn youth_title(title: &str) -> bool {
    let title = squash(title);
    contains_any(&title, YOUTH_TERMS) || youth_age_span(&title)
}

/// Whether the row is for the user's own age group, and whether its title
/// says so: young people up to [`YOUNG`], older people by the groups an age
/// meets.
pub fn own_age_group(audience: &Audience, title: &str, profile: &AudienceProfile) -> (bool, bool) {
    if in_youth(profile) {
        return (audience.youth, youth_title(title));
    }
    let own = |group: &Group| {
        matches!(group, Group::Senior | Group::MiddleAged)
            && group_membership(*group, audience, profile) == RuleVerdict::Pass
    };
    (
        audience.groups.iter().any(own),
        groups_in(&squash(title)).iter().any(own),
    )
}

/// Whether the list for young people is the user's own; an unknown age keeps
/// it.
pub fn in_youth(profile: &AudienceProfile) -> bool {
    profile.age.is_none_or(|age| age <= YOUNG)
}

/// Persona interests used for ranking only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Persona {
    pub student: bool,
    pub job_seeker: bool,
    pub renter: bool,
}

const STUDENT_TERMS: &[&str] = &["장학", "학자금", "등록금", "교육", "교재", "수강", "대학생"];
const JOB_TERMS: &[&str] = &[
    "취업",
    "구직",
    "일자리",
    "채용",
    "면접",
    "자격증",
    "직업훈련",
    "인턴",
];
const HOUSING_TERMS: &[&str] = &["월세", "전세", "주거", "임대", "보증금", "주택"];

/// Whether the programme serves one of the persona's interests: student →
/// scholarships/education, job-seeker → employment, renter → housing.
pub fn persona_match(persona: &Persona, program_type: &str, title: &str) -> bool {
    let title = squash(title);
    (persona.student
        && (matches!(program_type, "scholarship" | "campus_benefit")
            || contains_any(&title, STUDENT_TERMS)))
        || (persona.job_seeker && (program_type == "employment" || contains_any(&title, JOB_TERMS)))
        || (persona.renter && (program_type == "housing" || contains_any(&title, HOUSING_TERMS)))
}

/// Whether a programme is an award for students: its type says so and its
/// name does too. A foundation's list also holds living costs for families,
/// typed with its awards.
pub fn student_award(program_type: &str, title: &str) -> bool {
    matches!(program_type, "scholarship" | "campus_benefit")
        && contains_any(&squash(title), STUDENT_TERMS)
}

#[cfg(test)]
mod tests {
    /// Rows of the inspection of 6572515: the source names a way in that no
    /// "no" and no age closes, in the title, the target or the summary. The
    /// counterexamples below name a condition on the group's own members.
    /// A row lifted for its stage is lifted at the ages most of its people are.
    #[test]
    fn a_stage_is_of_the_ages_most_of_its_people_are() {
        for (stages, age, want) in [
            ("", 72, true),
            ("청년", 30, true),
            ("청년", 45, false),
            ("아동,청소년,청년", 22, true),
            ("아동,청소년,청년", 38, false),
            ("청소년,청년,중장년,노년", 30, true),
            ("중장년", 45, true),
            ("노년", 60, false),
            ("노년", 72, true),
            ("임신 · 출산", 33, false),
        ] {
            let profile = AudienceProfile {
                age: Some(age),
                ..Default::default()
            };
            assert_eq!(
                LifeStages::read(stages).of_age(&profile),
                want,
                "{stages}, {age}"
            );
        }
    }

    #[test]
    fn a_row_goes_only_when_every_way_into_it_is_closed() {
        let read = |title: &str, target: &str, summary: &str, tags: Option<&str>, min_age| {
            classify(&AudienceText {
                // A central row's target is read apart from the others.
                source_type: if target.starts_with("권역") {
                    "national_welfare"
                } else {
                    "local_welfare"
                },
                title,
                target: Some(target).filter(|text| !text.is_empty()),
                summary: Some(summary).filter(|text| !text.is_empty()),
                target_tags: tags,
                min_age,
                ..Default::default()
            })
        };
        let tagged = Some("장애인");
        let old = "치매 감별검사가 필요한 만 60세 이상인 자(초로기 환자도 선정 가능)";
        for (title, target, summary, tags, min_age) in [
            // 4ac410a8, b5c5aa66, ab268d8d, 73f50040, 35ba87b0, 72c75538,
            // 636dc0db, cbb376ee, aaa31cd9, 8b4e8ffa
            ("세종 이응패스 도입", "", "* 일반 시민 이용료 2만원 / 어르신(만 70세 이상), 청소년(만 13세 ~ 만 80세), 장애인(장애인 등록자)은 패스 이용료 무료", tagged, None),
            ("영동군 농어촌버스 무료 이용 확대", "", "교통약자(어린이, 청소년, 장애인, 70세이상)에게 농어촌버스 요금을 지원", tagged, None),
            ("제주교통복지카드 운영", "", "65세이상 어르신 및 국가유공자, 등록장애인, 어린이, 청소년 등 대중교통이용 시 버스요금 면제", Some("장애인,보훈대상자"), None),
            ("특별교통수단도입운영(교통약자콜택시)", "", "장애인, 노약자, 임산부 등에 교통복지 서비스를 제공하여", tagged, None),
            ("영동군 교통약자 바우처 택시 운영", "", "지원 범위를 확대(임산부, 비휠체어 이용 중증장애인)하여 특별교통수단을 보완", tagged, None),
            ("저소득취약계층 건강보험료지원", "", "취약계층(장애인,한부모, 만성질환등)에 대한 국민건강보험료 지원", tagged, None),
            ("방문의료지원사업", "", "거동이 불편한 노인, 장애인, 만성질환자 등이 자신의 집에서", tagged, None),
            ("울진군 의료원 외래접수비 감면", "", "- 6세 미만 아동과 장애인 환자에게 기초진료비(진찰료)를 지원하여", tagged, None),
            ("행복한 가정 이루기 합동결혼식", "", "괴산군민과 외국인 근로자, 다문화가족들과 함께 할 수 있는", Some("다문화·탈북민"), None),
            ("웹정보접근성제고", "", "장애인을 포함한 국민 모두가 공평하게 정보화의 혜택을", tagged, None),
            // 75affb53, e1ff8c2c, 161074ae, f97b34f3, 5214c37f, e07786ac, 522dcbc4
            ("저소득층 및 다문화.다자녀 가족 자녀 학습활동비 지원", "", "", None, None),
            ("도시가스 미공급지역 취약계층 및 국가유공자 연료비 지원사업", "", "", None, None),
            ("저소득층 및 국가유공자 등 명절 위문", "", "", None, None),
            ("저소득층  및 보훈가족 위문품 구입", "", "", None, None),
            ("수도요금감면(수급자,장애인)", "", "", None, None),
            ("기초수급자 및 장애인 등 수도감면", "", "", None, None),
            ("장애인 저소득주민 건강보험료 지원", "", "", None, None),
            // a1d0c516, 139625f5, d0d174df, b9f67724, 75e0bde3, 5faa7cfb
            ("국가유공자 등의 국가정원의 관람료 면제", "○ 국빈․외교사절단 및 그 수행자\r\n\r\n○ 7세 이하 및 65세 이상인 자(신분증 등 소지자)\r\n○ 등록된 장애인", "", None, None),
            ("장애인 보장구 수리 및 대여사업", "○ 보장구 수리 : 등록 장애인\n\n○ 보장구 무료대여 : 일반시민", "", None, None),
            ("장애인 보장구 무료대여 및 수리사업", "", "순천시 등록 장애인과 시민의 생활 속 이동권을 보장하고", None, None),
            ("장애인 결혼상담서비스", "○ 만남과 결혼을 원하는 장애인, 비장애인 누구나", "", None, None),
            // 5a56a5d3, 865e8bdf, 4662991c, 177f8a50: the word is an insurance,
            // a hospital, one group of several or somebody's parents.
            ("노인등 도서민 여객선 운임지원 사업", "", "도서지역 거주 74세 이상, 청소년 등에게 요금지원", None, None),
            ("서구 저소득층 건강보험료 지원", "", "국민건강보험료 및 노인장기요양 보험료 지원", None, None),
            ("효도수당(진주시4세대이상가정) 지원", "○ 4세대 이상 가정(만70세 이상의 직계존속)", "경로효친 4세대 이상 노인 모시는 가정", None, None),
            ("입원환자 간병비 지원", "군립노인전문병원 입원환자", "", None, None),
            // 628a3bd1, ff1c168d
            ("다문화가정 청소년 직업교육훈련", "대상\n- 전국의 다문화가정 청소년\n- 재외국민, 영주권자, 난민의 청소년 자녀", "", None, None),
            ("권역재활병원 공공재활프로그램 운영지원", "권역재활병원 내원 환자 및 지역사회 장애인으로 공공재활 프로그램이 필요한 사람에게", "", tagged, None),
            // e73f8d1f, 923413ec
            ("장애인 등 거동불편자 우유 지원", "○ 저소득층 중 홀로 생활하는 장애인 등 거동불편자", "", None, None),
            ("장애인 및 지역주민 재활기구 무료대여", "○ 양구관내 장애인 및 지역주민", "", None, None),
            ("장애인 체력단련센터 운영", "", "○ 지원대상: 장애인 및 장애인가족, 수급자 등 저소득 시민", None, None),
            ("장애인 특별운송사업", "", "교통약자인 노인, 임산부, 장애인들을 위하여 정기적으로", None, None),
            // 543cc9a9, 2eed4500, f3cbce2c
            ("재가급여", "○ 65세 이상 노인 및 노인성 질병을 가진 65세 미만의 국민으로서", "", None, Some(65)),
            ("치매감별검사비 지원", old, "어르신의 치매를 조기 발견", None, Some(60)),
            ("어르신 국가예방접종 지원사업", "○ 인플루엔자 예방접종지원사업\n  - 대 상 자: 65세 이상 어르신, 임신부, 14세 이하 어린이 접종지원", "", None, Some(65)),
        ] {
            let audience = read(title, target, summary, tags, min_age);
            assert!(!outside_group(&audience, None, &NOBODY), "{title}: {audience:?}");
        }
        for (title, target, summary, tags, min_age) in [
            ("저소득 국가유공자 및 유족 위문", "", "", None, None),
            (
                "저소득장애인 진단서 발급비 지원",
                "",
                "저소득 장애인 및 그 가족의 부담 경감",
                None,
                None,
            ),
            (
                "장애인 냉난방비",
                "○ 등록장애인 중 기초생활수급자",
                "",
                None,
                None,
            ),
            ("저소득층 청각장애인 재활지원", "", "", None, None),
            // 5c33766f: which disabled people
            (
                "장애인 의료비 지원",
                "○ 차상위 경감대상자인 등록장애인(만성질환자 및 18세 미만 등록장애인)",
                "",
                None,
                None,
            ),
            (
                "자치회관 수강료 감면(국가유공자)",
                "등록된 국가유공자 및 가족 중 성북구 주민",
                "",
                None,
                None,
            ),
            (
                "저소득 재가노인 식사배달",
                "○ 거동불편 등으로 결식이 우려되는 저소득 노인",
                "",
                None,
                None,
            ),
            (
                "보훈위문금 지급",
                "○ 국가유공자 및 유족, 참전유공자",
                "",
                None,
                None,
            ),
            (
                "전동보장구 수리",
                "",
                "관내 등록장애인의 전동보장구 수리비 지원",
                tagged,
                None,
            ),
            (
                "경로당 이용 지원",
                "○ 만 65세 이상 어르신",
                "",
                None,
                Some(65),
            ),
        ] {
            let audience = read(title, target, summary, tags, min_age);
            assert!(
                outside_group(&audience, None, &NOBODY),
                "{title}: {audience:?}"
            );
        }
        // 3bbd712d, c8f54ac6: the one group a tier stores is not all of them.
        let tier = Some(crate::youth_fit::Tier {
            verdict: crate::youth_fit::Verdict::DisabilityOnly,
            target: Some(crate::youth_fit::Target::Disability),
        });
        let senior = AudienceProfile {
            age: Some(68),
            ..NOBODY
        };
        for (title, target, min_age) in [
            (
                "도시철도 무임승차",
                "○ 65세 이상 노인, 장애인, 국가유공자",
                Some(65),
            ),
            ("장애인 보장구 대여", "○ 장애인, 65세 이상 어르신", Some(65)),
        ] {
            let audience = read(title, target, "", None, min_age);
            assert!(
                !outside_group(&audience, tier, &senior),
                "{title}: {audience:?}"
            );
        }
        // One modelled way each, both closed.
        let ticket = read("공연 할인", "○ 장애인, 국가유공자", "", None, None);
        assert!(outside_group(&ticket, tier, &NOBODY), "{ticket:?}");
        let relative = AudienceProfile {
            veteran_family: None,
            ..NOBODY
        };
        assert!(!outside_group(&ticket, tier, &relative));
        // ad816a6c: who uses a 경로당 is old, not therefore blind.
        let massage = read(
            "시각장애인 일자리",
            "○ 관내 경로당 이용 대상자",
            "경로당 이용자를 대상으로 시각장애인 안마서비스 제공",
            None,
            Some(65),
        );
        let unasked = AudienceProfile {
            has_disability: None,
            ..senior
        };
        let checks = membership(&massage, tier, &unasked);
        assert_eq!(
            (checks.checks()[0].status, checks.checks()[0].missing_field),
            (RuleVerdict::Unknown, Some("has_disability"))
        );
    }

    /// The group a title or a sentence names is whom others employ, serve,
    /// care for or bury, or the source lets the general public in: a "no"
    /// closes none of these. What names the family or the household of a
    /// disabled person stays through them alone.
    #[test]
    fn a_no_closes_no_row_that_others_apply_for() {
        let age = |age| AudienceProfile {
            age: Some(age),
            ..NOBODY
        };
        let read = |title: &str, target: &str, summary: &str| {
            classify(&AudienceText {
                source_type: "local_welfare",
                title,
                target: Some(target).filter(|text| !text.is_empty()),
                summary: Some(summary).filter(|text| !text.is_empty()),
                ..Default::default()
            })
        };
        let ways = |title: &str, target: &str, summary: &str| {
            let audience = read(title, target, summary);
            (
                outside_group(&audience, None, &age(45)),
                audience.through_family(None, &age(45)),
            )
        };
        let everybody = "○ 국민 모두 가능(다만, 일반국민은 진료비 감면 혜택 없음)\n\n○ 진료비 감면 대상자\n - (100% 감면) 애국지사, 전상군경, 공상군경\n - (90% 감면) 참전유공자";
        for (title, target, summary) in [
            // d15c3b5b, 8973fee8, 51c93c10, dad37017
            ("노인고용촉진장려금 지원", "○ 도내에 주소지를 둔 65세 이상 노인을 고용한 경우\n- 사업자등록을한 상시 근로자수 50인 미만의 사업체", "65세 이상 노인을 고용한 업체에  분기별 고용촉진장려금 지원"),
            ("경로우대이용업소지원", "", "경로우대 이용업소에 보상금 지급"),
            ("중장년 취업지원프로젝트", "", "중장년을 신규채용한 제주도내 중소기업에 인건비 지원"),
            ("경로우대업소 보상", "", "지역 어르신들에게 이미용 및 목욕 이용요금 할인서비스를 제공함으로써"),
            // 2236d36e and six more, 7dcd0d0c
            ("의료 서비스(광주보훈병원)", everybody, "국가유공자와 그 가족 및 지역주민에게 진료와 재활서비스 제공"),
            ("보훈휴양원 휴양시설 제공 서비스", "○ 국민 모두 가능(다만, 일반국민은 할인 혜택 없음)\n\n○ 객실 할인 혜택 대상자\n - (70% 할인) 국가유공자 미망인", "보훈복지 대상자에게 충주보훈휴양원 이용요금 감면(대상자별 상이)"),
            // c76f4908, d2280b8f
            ("청각장애인 수어 교육", "○ 수어에 관심 있는 관내 주민", "수어에 관심 있는 주민에게 무료 수어교육 지원"),
            ("장애인복지센터 운영", "", "장애인 및 지역주민의 복지증진과 여가활동"),
            // ba6bd27e, e3a2b0b8, de0362e1, 634d4b6a
            ("영광군 장애인복지서비스 지원인력 장기근속 수당", "", "장애인복지서비스 지원 기관에 근무하는 복지서비스 지원인력에 대한 처우개선으로"),
            ("독거 중증장애인 활동보조 가산수당 지원", "", "활동보조인에게 가산수당을 지급하여 기피현상을 완화하고"),
            ("장애인활동지원사 종합건강검진비 지원", "○ 장애인활동지원사", ""),
            ("노인맞춤돌봄서비스사업 수행인력 교통비 지원", "", ""),
            // 85ccfb5d
            ("장수노인 장제비 지원사업", "", "군민의 장례비용 부담 경감을 위한 장제비 지원 장제비 지원"),
        ] {
            assert_eq!(ways(title, target, summary), (false, false), "{title}");
        }
        for (title, target, summary) in [
            // a5bdabd1, 270180bb, a90d323c, f134e087, b1296bea
            (
                "장애인가족지원센터 긴급돌봄서비스",
                "",
                "돌봄이 필요한 장애인의 주 돌봄 제공자인 가족구성원의 부재 시, 장애당사자에게",
            ),
            (
                "장애인가족휴식",
                "",
                "장애인가족의 휴식지원과 유대관계 강화",
            ),
            (
                "발달장애인 등 생필품 지원사업",
                "",
                "발달장애인 및 그 가족의 일상적인 양육부담 경감 및 복지지원",
            ),
            (
                "지적장애인평생교육 및 부모자질 함양교육 운영",
                "",
                "발달장애인과 그 가족에 대한 평생 복지를 제공하며",
            ),
            (
                "공주시한마음장학회 장애인가정자녀 장학생 선발",
                "○ 장애인가정자녀장학생",
                "장애인가정자녀 학생에게 장학금 지급",
            ),
            // fa43673a, c4c9e97c, c08da660, 6a4419d5, c599ed69
            (
                "심한장애인 가구 상하수도요금 감면 지원",
                "",
                "심한 장애인가구 경제적 부담 경감",
            ),
            (
                "장애인가구 냉난방비",
                "",
                "기초생활 수급 중증 장애인가구에 냉난방비 지원으로 생활안정 도모",
            ),
            (
                "장애인생활지원금",
                "",
                "생활이 어려운 저소득 장애인 가구에게 일정한 생활지원금을 지급함으로써",
            ),
            (
                "사회적약자 미술관 입장료 면제",
                "국가유공자, 장애인, 중증장애인(보호자 1인 포함)",
                "",
            ),
            (
                "어르신 봉양수당지급",
                "",
                "어르신을 봉양하는 가구주에게 봉양수당을 지급하여",
            ),
        ] {
            assert_eq!(ways(title, target, summary), (false, true), "{title}");
        }
        for (title, target, summary) in [
            // 9a9d2b19, 172da252, bafa30a2, a8db5207, 04ee623b, 9c33c1aa,
            // 72073c81, 42594162, f920bf11, e7c46f31
            (
                "노인 백내장 수술비 지원",
                "○ 대상: 관할지역 주민으로 백내장 수술이 필요한 어르신",
                "",
            ),
            (
                "장애인활동지원 시 추가사업",
                "",
                "장애인의 자립생활 지원을 통해 가족의 부담 경감 및  장애인의 삶의 질 제고",
            ),
            (
                "장애인활동지원 시 추가지원",
                "",
                "중증장애인의 자립생활 지원 및 가족의 부담 경감",
            ),
            (
                "청각장애인 인공달팽이관 수술지원",
                "",
                "청각기능 회복 및 장애인 가정의 의료비 부담 경감 도모",
            ),
            (
                "효사랑 안마사업",
                "▢ 18세 이상 등록 시각장애인 중 안마사 자격인증을 받은 자",
                "미취업 시각장애인 안마사를 고용, 경로당 등 복지시설 이용 어르신에게",
            ),
            (
                "장애인 이미용 서비스 지원 사업",
                "",
                "거동이 불편한 중증장애인의 가정을 방문하여 이미용 서비스를 지원",
            ),
            (
                "장애인 주택개조사업",
                "",
                "등록장애인 가구의 소득이 전년도 도시근로자 가구당 월평균 소득액 이하인 자",
            ),
            (
                "100세 장수축하금 지원",
                "",
                "100세를 맞이하는 노인에 대한 공경과 예우를 표하고, '어르신을 잘 모시는 제주 조성'",
            ),
            (
                "여성장애인 양육지원금 지급",
                "",
                "여성장애인에게 양육지원금 지급",
            ),
            (
                "재가장애인 무료급식 지원",
                "",
                "수급자/차상위계층 중 독거 장애인 가구에 무료급식 지원",
            ),
            // 723f49f2, bc50f4: who is employed or buried is of the group.
            (
                "중증장애인지원고용",
                "",
                "독립적인 직업생활영위가 어려운 중증장애인의 고용 증진을 위해",
            ),
            (
                "국가보훈대상자 장례서비스",
                "",
                "국가보훈대상자 사망 시 장례용품 지원",
            ),
        ] {
            assert_eq!(ways(title, target, summary), (true, false), "{title}");
        }
    }

    /// 440a7f and 6f9d03: "다문화가정 여부" does not ask whether somebody comes
    /// from North Korea, so neither answer decides a row for them.
    #[test]
    fn the_multicultural_answer_does_not_decide_rows_for_people_from_north_korea() {
        let status = |title: &str, target: &str, answer| {
            let profile = AudienceProfile {
                multicultural_family: Some(answer),
                ..NOBODY
            };
            reserved_checks(&classify(&gov(title, target, "개인")), None, &profile)[0].status
        };
        let title = "북한이탈주민 교육지원금 지원";
        for answer in [true, false] {
            assert_eq!(
                status(title, "○ 북한이탈주민 대학생", answer),
                RuleVerdict::Unknown
            );
        }
        let family = "○ 다문화가족 학령기 자녀";
        assert_eq!(status("진로설계 지원", family, false), RuleVerdict::Fail);
        assert_eq!(status("진로설계 지원", family, true), RuleVerdict::Pass);
        let both = "○ 다문화가족, 북한이탈주민";
        assert_eq!(status("정착 지원", both, false), RuleVerdict::Unknown);
        assert_eq!(status("정착 지원", both, true), RuleVerdict::Pass);
    }

    /// Texts of 2c0bb4 (주차장), 117f04 (의왕), 3cd473 (전형료), 454bb1 (공연),
    /// 17702f (교통약자) and 1ad300 (산재): a "no" to disability and veteran
    /// family rules nobody out of a list that goes on to name others, nor of
    /// a row only a source's tag puts there. A list of those groups alone, and
    /// a title that names the group, still do.
    #[test]
    fn a_list_that_names_others_below_its_first_line_is_open_to_them() {
        let out = |title: &str, target: &str| {
            outside_group(&classify(&gov(title, target, "개인")), None, &NOBODY)
        };
        for (title, target) in [
            ("금은모래지구 주차장 요금 감면", "○ 장애인\r\n○ 경형자동차 소지자\r\n○ 국가유공자"),
            ("공영주차장 요금 감면", "국가유공자\r\n경차\r\n저공해자동차\r\n장애인"),
            (
                "문화시설 이용요금 감면(의왕스카이레일)",
                "○ 장애인복지 카드 소지자\n\n○ 국가유공자증 소지자\n\n○ 의왕시민, 의왕시 소재 기업체 종사자 임직원",
            ),
            (
                "대학입학전형료 면제·감액",
                "○ 「국가보훈 기본법」 제3조제2호에 따른 국가보훈대상자\n○ 「국민기초생활 보장법」 제2조제2호에 따른 수급자",
            ),
            (
                "기획공연·전시 관람료 할인",
                "○ 복지할인 100% : 장애인, 국가유공자, 상이군경\n○ 복지할인 50% : 장애인, 국가유공자, 기초생활수급자",
            ),
            (
                "교통약자 이동지원",
                "1. 장애의 정도가 심한 장애인\n2. 임산부로서 대중교통수단의 이용이 어려운 사람",
            ),
            // e0cc77, 03b7ec, 6c03bf, 3d8cfd: beside the group, not of it.
            ("장애인활동지원사 종합건강검진비 지원", ""),
            ("장애인고용장려금", ""),
            (
                "다문화 가족 및 국내체류 외국인 대상 운전면허교실 운영 지원",
                "○ 이주여성, 외국인 근로자 중심",
            ),
            ("다문화 이해 교육 제공", "○ 다문화에 대한 관심을 갖고 있는 노원구 주민"),
        ] {
            assert!(!out(title, target), "{title}");
        }
        for (title, target) in [
            (
                "사회적약자 미술관 입장료 면제",
                "국가유공자, 장애인, 중증장애인",
            ),
            (
                "문화시설 주차요금 감면",
                "○ 장애인\n - 증명서를 지참한 사람\n○ 국가유공자",
            ),
            ("장애인 자립 지원", "○ 등록장애인\n○ 자립을 희망하는 사람"),
            ("장애인 활동지원사업 추가시간 지원", "○ 중증장애인"),
        ] {
            assert!(out(title, target), "{title}");
        }
        let tagged = |title: &str, summary: &str| {
            let audience = classify(&AudienceText {
                source_type: "national_welfare",
                title,
                summary: Some(summary),
                target_tags: Some("장애인"),
                ..Default::default()
            });
            outside_group(&audience, None, &NOBODY)
        };
        assert!(!tagged(
            "산재근로자 보험급여",
            "업무상 재해를 당한 근로자와 그 유족을 지원합니다."
        ));
        assert!(tagged(
            "직업능력개발운영",
            "15세 이상 장애인의 훈련을 지원합니다."
        ));
    }

    /// "청년 월세 지원" without an age (381 current rows): nothing changes for
    /// the young, it is asked about from 40 and over from 51. A title that
    /// names others beside the young says nothing against anybody.
    #[test]
    fn a_title_for_the_young_alone_ends_with_youth() {
        let read = |title: &str, life_stages, summary, age| {
            let audience = classify(&AudienceText {
                title,
                summary,
                life_stages,
                source_type: "local_welfare",
                ..Default::default()
            });
            let profile = AudienceProfile {
                age: Some(age),
                youngest_age: Some(age),
                ..Default::default()
            };
            let checks = reserved_checks(&audience, None, &profile);
            (
                checks.first().map(|check| check.status),
                outside_group(&audience, None, &profile),
            )
        };
        let status = |title: &str, life_stages, age| read(title, life_stages, None, age);
        let title = "영천시 청년근로자 월세 지원";
        let young = Some("청년");
        assert_eq!(status(title, young, 39), (None, false));
        assert_eq!(
            status(title, young, 50),
            (Some(RuleVerdict::Unknown), false)
        );
        assert_eq!(status(title, young, 51).0, Some(RuleVerdict::Fail));
        // A title alone never fails anybody: 05f5d915 ("만19세 이상"),
        // fcea03f2 ("연령 기준: 무관"); cda1b3a2 is tagged for all adults,
        // 65bf6583 names newlyweds beside the young.
        assert_eq!(status(title, None, 70).0, Some(RuleVerdict::Unknown));
        assert_eq!(
            status("청년기술창업수당", Some("청년, 중장년, 노년"), 70).0,
            Some(RuleVerdict::Unknown)
        );
        let summary = Some("신혼부부·청년 1인가구의 주거 마련 지원");
        assert_eq!(
            read("청년 주택자금 대출이자 지원", young, summary, 70).0,
            Some(RuleVerdict::Unknown)
        );
        // 957992c2, 709ef071, cad1de28, 3591dd1f: the text names others.
        for (title, summary) in [
            (
                "제천시 청년창업 특례보증 지원사업",
                "소기업, 소상공인의 재정적 부담 경감을 통한 유능한 지역인재 확보",
            ),
            (
                "원주시 정착 청년 4배 통장",
                "관내 기업에 재직 중인 근로자의 실질 임금 수준을 개선하고",
            ),
            (
                "전입 청년 이사비용 지원사업",
                "○ 우리군 지역 전입 세대 대상 이사 시 발생하는 실비를 지원하여",
            ),
            (
                "청년부부주택수당 지원",
                "무주택 청년부부(한부모가족)에게 주거비 지원을 통한 경제적 부담 완화로",
            ),
        ] {
            let found = read(title, young, Some(summary), 56);
            assert_eq!(found, (Some(RuleVerdict::Unknown), false), "{title}");
        }
        for title in [
            "신혼부부 및 청년 전월세 대출이자 지원사업",
            "완주군 청년·신혼부부·다자녀가구 주택 전세자금 대출이자 지원",
            "「일하는 기쁨」 청년·여성 일자리지원",
        ] {
            assert_eq!(status(title, None, 70), (None, false), "{title}");
        }
        // edc09d8e, faf2c78f, dd598771, 9c01d686: whom a business hires.
        // 9a0c2168, 015ece05, fb24e490: any resident.
        for (title, life, summary) in [
            ("청년고용연계자금", None, "청년 소상공인의 경영활성화 및 청년 일자리를 창출한 소상공인 지원"),
            ("청년일자리 강소기업 선정 지원사업", None, "○ 지원대상 : 정부인증을 준비 중인 관내 중소·중견기업 10개사"),
            ("제주 콘텐츠 청년 일자리 빌드업 지원사업", young, "정규직 청년 일자리를 창출하고, 일정 기간 인건비 지원을 통해 기업의 초기 채용 부담을 완화하여"),
            ("청년 취업지원 희망프로젝트", None, "각 사업에 참여하는 청년을 정규직 채용 시 인건비 일부 지원"),
            ("경산청년지식놀이터", None, "ㅇ (대상) 경산시민"),
            ("청년고리 로컬마켓", None, "ㅇ (대상) 관내 청년창업가 및 관내 시민"),
            ("고시원 등 거주청년 주거상향 지원", None, "열악한 환경에서 3개월 이상 거주하는 자에 대하여"),
        ] {
            assert_eq!(read(title, life, Some(summary), 60), (None, false), "{title}");
        }
        // 4b414596: the young are hired, and get the benefit.
        assert_eq!(
            read(
                "부산청년 취업성공풀패키지 지원",
                young,
                Some("부산지역 기업에 취업한 청년들에게"),
                60
            )
            .0,
            Some(RuleVerdict::Fail)
        );
        // 406d5285: what it spares a business is background.
        assert_eq!(
            read(
                "성남시 청년 면접준비 지원사업",
                young,
                Some("면접을 포기하는 구직 청년들이 많음, 면접불참으로 인해 기업의 채용비용 증가"),
                60
            )
            .0,
            Some(RuleVerdict::Fail)
        );
        assert_eq!(
            status("마음건강 지원", Some("청년"), 70).0,
            Some(RuleVerdict::Unknown)
        );
    }

    /// A programme for victims is reserved for people no profile answer
    /// describes: it asks for the target and never hides, and its youth
    /// reading does not change.
    #[test]
    fn a_programme_for_victims_is_an_open_reservation() {
        let row = |title, target, summary, source_type| AudienceText {
            title,
            target,
            summary,
            source_type,
            ..Default::default()
        };
        for (r, youth) in [
            // Named by the title, whatever the lead line says.
            (
                row(
                    "부산 전세피해 임차인 월세 지원",
                    Some("ㅇ 아래 요건을 모두 충족하는 자\n- 전세사기피해자로 결정된 자"),
                    None,
                    "youth_center",
                ),
                true,
            ),
            (
                row("청년 범죄피해자 지원", None, None, "gov_benefits"),
                true,
            ),
            // The title says harm, the target who suffered it.
            (
                row(
                    "강서구 전세피해지원금(청년 월세) 지원",
                    Some("① 강서구 주민\n② 전세사기피해자 또는 전세피해확인서 발급자"),
                    None,
                    "gov_benefits",
                ),
                true,
            ),
            // No target text: the summary stands in for it.
            (
                row(
                    "석면피해구제급여",
                    None,
                    Some("건강피해자에게 구제급여를 지급"),
                    "national_welfare",
                ),
                false,
            ),
            // The lead line names victims alone.
            (
                row(
                    "힐링론",
                    Some("금융피해자로서 연소득 4천만원 이하인 자"),
                    None,
                    "gov_benefits",
                ),
                false,
            ),
        ] {
            let read = classify(&r);
            assert_eq!(read.open_groups, [Group::Unmodelled], "{}", r.title);
            assert_eq!(read.youth, youth, "{}", r.title);
            let m = membership(&read, None, &AudienceProfile::default());
            assert!(!m.hides(), "{}", r.title);
            assert!(m.checks().iter().all(|c| c.status == RuleVerdict::Unknown));
        }
        for r in [
            row(
                "전세사기 피해 예방 아카데미",
                None,
                Some("피해 취약 계층인 청년층 교육"),
                "youth_center",
            ),
            // Victims are one route of several, or only favoured.
            row(
                "긴급 주거 지원",
                Some("ㅇ 위기 사유가 있는 사람\n- 가정폭력 피해자\n- 실직자"),
                None,
                "gov_benefits",
            ),
            row(
                "법률 상담",
                Some("기초생활수급자, 범죄피해자 등 취약계층"),
                None,
                "gov_benefits",
            ),
            row("임대주택 공급(피해자 우선)", None, None, "gov_benefits"),
        ] {
            let read = classify(&r);
            assert!(
                !read.open_groups.contains(&Group::Unmodelled),
                "{}",
                r.title
            );
            assert!(!read.groups.contains(&Group::Unmodelled), "{}", r.title);
        }
    }

    #[test]
    fn compensation_for_mentoring_is_not_a_personal_characteristic() {
        for (who, kind) in [
            ("장애인", Group::Disability),
            ("다문화가정", Group::Multicultural),
        ] {
            let title = format!("{who} 학생 학습지도 멘토링 장학금");
            let row = AudienceText {
                title: &title,
                summary: Some("학생 멘토 활동 시급 지급"),
                ..Default::default()
            };
            let r = classify(&row);
            assert!(!r.groups.contains(&kind) && !r.open_groups.contains(&kind));
            for restricted in [
                AudienceText {
                    summary: None,
                    ..row
                },
                AudienceText {
                    target: Some(who),
                    ..row
                },
            ] {
                let r = classify(&restricted);
                assert!(r.groups.contains(&kind) || r.open_groups.contains(&kind));
            }
        }
    }

    #[test]
    fn reserved_groups_are_read_before_the_youth_reset() {
        use super::{reserved_groups, Group};
        assert_eq!(
            reserved_groups("행복적금", Some("만 19세~34세 장애인")),
            [Group::Disability]
        );
        assert_eq!(
            reserved_groups("장애인 청년 적금", None),
            [Group::Disability]
        );
        assert!(reserved_groups("청년 적금", Some("기초생활수급자, 장애인, 청년")).is_empty());
        assert!(reserved_groups("청년 적금", Some("만 19세~34세 개인")).is_empty());
    }

    use super::*;

    /// What the list does with a row: no individual applies, or the user is
    /// known outside every group it is reserved for.
    fn hidden(audience: &Audience, profile: &AudienceProfile) -> Option<AudienceExclusion> {
        hard_exclusion(audience, profile).or_else(|| {
            membership(audience, None, profile)
                .hides()
                .then(|| AudienceExclusion::TargetGroup(audience.groups[0]))
        })
    }

    /// Review R-H2: every reserved lead list the review probed is either
    /// hidden (known outside) or Unknown (listed, capped); none is ever Pass
    /// for a 26-year-old with no group, answered or not.
    #[test]
    fn a_reserved_row_never_passes_for_a_non_member() {
        let answered_no = AudienceProfile {
            age: Some(26),
            ..NOBODY
        };
        let unanswered = AudienceProfile {
            military_status: None,
            age: Some(26),
            youngest_age: None,
            has_disability: None,
            veteran_family: None,
            multicultural_family: None,
            self_employed: false,
            holdings: crate::holder::Holdings::UNANSWERED,
        };
        for (title, target) in [
            ("보장구 지원", "○ 장애인(지체, 뇌병변)"),
            ("재활 지원", "○ 지체·뇌병변 장애인"),
            ("생활 지원", "○ 관내 거주 장애인, 관내 등록"),
            ("돌봄 지원", "○ 장애인/보호자"),
            ("돌봄 지원", "○ 등록 장애인 및 보호자"),
            ("가족 지원", "○ 장애인 및 그 가족"),
            ("의료 지원", "○ 국가유공자 및 유족"),
            ("기념 지원", "○ 5·18민주유공자 및 유족"),
            ("정착 지원", "○ 북한이탈주민 및 그 자녀"),
            ("정착 지원", "○ 결혼이민자 및 귀화자"),
            ("일자리 지원", "○ 40대 이상 중장년 구직자 및 재직자"),
            (
                "중장년내일센터",
                "○ 40대 이상 중장년 구직자, 재직자(퇴직예정자) 및 중장년 고용예정 사업주",
            ),
            ("장애인 보조기기 지원", "○ 등록 장애인"),
        ] {
            let audience = classify(&gov(title, target, "개인"));
            assert!(!audience.groups.is_empty(), "{target}: {audience:?}");
            for profile in [&answered_no, &unanswered] {
                let m = membership(&audience, None, profile);
                assert!(!m.checks().is_empty(), "{target}");
                assert!(
                    m.checks().iter().all(|c| c.status != RuleVerdict::Pass),
                    "{target}: {m:?}"
                );
            }
            // Unanswered flags never hide.
            let m = membership(&audience, None, &unanswered);
            let age_only = audience
                .groups
                .iter()
                .all(|g| matches!(g, Group::Senior | Group::MiddleAged));
            if !age_only {
                assert!(!m.hides(), "{target}: {m:?}");
            }
        }
        // The unanswered flag is the question; an open list with none asks
        // for 지원 대상 (no field).
        let disabled = classify(&gov("장애인 보조기기 지원", "○ 등록 장애인", "개인"));
        let m = membership(&disabled, None, &unanswered);
        assert_eq!(
            m.checks()
                .iter()
                .map(|c| c.missing_field)
                .collect::<Vec<_>>(),
            [Some("has_disability")]
        );
        let middle = classify(&gov(
            "일자리 지원",
            "○ 40대 이상 중장년 구직자 및 재직자",
            "개인",
        ));
        let m = membership(&middle, None, &answered_no);
        assert_eq!(
            m.checks()
                .iter()
                .map(|c| (c.status, c.missing_field))
                .collect::<Vec<_>>(),
            [(RuleVerdict::Unknown, None)]
        );
        // A known member passes; the youth_fit tier reads the same flag.
        let yes = AudienceProfile {
            has_disability: Some(true),
            ..unanswered
        };
        assert_eq!(
            membership(&disabled, None, &yes).checks()[0].status,
            RuleVerdict::Pass
        );
        let none = classify(&gov("생활 지원", "○ 관내 거주자", "개인"));
        let tier = Some(crate::youth_fit::Tier {
            verdict: crate::youth_fit::Verdict::DisabilityOnly,
            target: Some(crate::youth_fit::Target::Disability),
        });
        assert_eq!(
            membership(&none, tier, &unanswered).checks()[0].missing_field,
            Some("has_disability")
        );
        assert!(membership(&none, tier, &answered_no).hides());
        assert!(membership(&none, None, &answered_no).checks().is_empty());
    }

    /// Review M-2 (final code review): every demoted tier is a closed part of
    /// who the row is for, read with its stored target, so a row the list
    /// keeps because the question asked for its target (or the profile is
    /// exempt) is capped by the same check and never passes for a user not
    /// known to be in that group.
    #[test]
    fn every_demoted_tier_caps_the_row_by_its_target() {
        use crate::youth_fit::{Target, Verdict};
        let plain = classify(&gov("생활 지원", "○ 관내 거주자", "개인"));
        let young = AudienceProfile {
            age: Some(26),
            ..AudienceProfile::default()
        };
        let older = AudienceProfile {
            age: Some(45),
            ..AudienceProfile::default()
        };
        let tier = |verdict, target| Some(crate::youth_fit::Tier { verdict, target });
        // Unknown for everyone: no profile answers farming, children, or an
        // unmodelled target; an organisation-only row admits no individual.
        for (verdict, target) in [
            (Verdict::OffTarget, Some(Target::FarmFishery)),
            (Verdict::OffTarget, Some(Target::Other)),
            (Verdict::OffTarget, Some(Target::Organisation)),
            (Verdict::OffTarget, None),
            (Verdict::ChildOnly, Some(Target::Child)),
            (Verdict::BusinessOnly, Some(Target::Business)),
        ] {
            for profile in [&young, &older] {
                let m = membership(&plain, tier(verdict, target), profile);
                assert_eq!(
                    m.checks()
                        .iter()
                        .map(|c| (c.status, c.missing_field))
                        .collect::<Vec<_>>(),
                    [(RuleVerdict::Unknown, None)],
                    "{verdict:?} {target:?}"
                );
            }
        }
        // Older people: the age the row states decides it, elsewhere (the age
        // check). Without one nobody is known to be inside, at 45 or at 70,
        // and nobody is a stated mismatch (the tier is a hedged reading).
        let elder = tier(Verdict::OffTarget, Some(Target::Elder));
        let old = AudienceProfile {
            age: Some(70),
            ..AudienceProfile::default()
        };
        for profile in [&young, &older, &old] {
            let m = membership(&plain, elder, profile);
            assert!(!m.hides());
            assert_eq!(m.checks()[0].status, RuleVerdict::Unknown);
            let stated = Audience {
                min_age: Some(65),
                ..plain.clone()
            };
            assert!(membership(&stated, elder, profile).checks().is_empty());
        }
        // A self-employed user is inside a business-only row.
        let own = AudienceProfile {
            self_employed: true,
            ..young
        };
        assert_eq!(
            membership(
                &plain,
                tier(Verdict::BusinessOnly, Some(Target::Business)),
                &own
            )
            .checks()[0]
                .status,
            RuleVerdict::Pass
        );
        // A fit row is reserved for nobody.
        assert!(membership(&plain, tier(Verdict::Fit, None), &young)
            .checks()
            .is_empty());
    }

    /// Production rows: the classifier has one group per row ("disability
    /// only"), the notice may name more (5ca25fa3, 6e82b67b). A "no" to the
    /// one rules out only who is in none of the others.
    #[test]
    fn a_tier_rules_nobody_out_whom_the_same_list_names() {
        use crate::youth_fit::{Target, Verdict};
        let tier = |verdict, target| {
            let target = Some(target);
            Some(crate::youth_fit::Tier { verdict, target })
        };
        let disability = tier(Verdict::DisabilityOnly, Target::Disability);
        let ticket = classify(&gov(
            "공연티켓할인(장애인,국가유공자)",
            "○ 장애인복지카드\r\n\r\n○ 국가유공자증 소지자",
            "개인",
        ));
        let lessons = classify(&gov(
            "국민체육센터 배드민턴 강습요금 감면",
            "동해시 불우 청소년, 국민 기초 생활수급자, 보훈대상자, 장애인, 어린이, 경로우대자, 군인",
            "개인",
        ));
        let first = |audience: &Audience, tier, profile: &AudienceProfile| {
            let read = membership(audience, tier, profile);
            (read.checks()[0].status, read.checks()[0].missing_field)
        };
        let veteran = |veteran_family| AudienceProfile {
            veteran_family,
            ..NOBODY
        };
        // The lessons are for welfare recipients too, whom no answer tells.
        for (audience, neither) in [
            (&ticket, RuleVerdict::Fail),
            (&lessons, RuleVerdict::Unknown),
        ] {
            for (answer, expected) in [
                (Some(true), (RuleVerdict::Pass, None)),
                (None, (RuleVerdict::Unknown, Some("veteran_family"))),
                (Some(false), (neither, None)),
            ] {
                assert_eq!(first(audience, disability, &veteran(answer)), expected);
            }
        }
        let senior = AudienceProfile {
            age: Some(68),
            ..NOBODY
        };
        assert_eq!(
            first(&lessons, disability, &senior),
            (RuleVerdict::Pass, None)
        );
        assert!(membership(&ticket, disability, &senior).hides());
        // dde203d1: the age is asked of the veterans, not instead.
        let pension = classify(&gov("참전명예수당", "○ 만 65세 이상 참전유공자", "개인"));
        assert!(pension.groups.contains(&Group::Senior), "{pension:?}");
        let veterans_only = tier(Verdict::VeteranOnly, Target::Veteran);
        assert!(membership(&pension, veterans_only, &senior).hides());
        // 4769724c: no answer tells who is a child, so the "no" stands.
        let care = classify(&gov(
            "장애인 활동지원(시비추가사업)",
            "○ 장애인활동지원 대상자 중 점수 300점(아동260점) 이상인 중증장애인",
            "개인",
        ));
        assert_eq!(care.groups, [Group::Disability, Group::Child]);
        assert!(membership(&care, disability, &NOBODY).hides());
        // 3ff3bc7d: a children's row does not pass an adult for a disability.
        let implant = classify(&gov("청각장애아동 인공달팽이관 수술비 지원", "", "개인"));
        let disabled = AudienceProfile {
            has_disability: Some(true),
            ..NOBODY
        };
        assert_eq!(
            first(&implant, tier(Verdict::ChildOnly, Target::Child), &disabled).0,
            RuleVerdict::Unknown
        );
        // d7421321: beside a list that never names its group the tier is a
        // guess ("보청기"); it asks, and the "no" rules nobody out.
        let hearing = classify(&gov(
            "노인 보청기 지원",
            "○ 나주시에 거주하고 있는 만 65세 이상 노인",
            "개인",
        ));
        assert_eq!(first(&hearing, disability, &senior).0, RuleVerdict::Unknown);
        assert!(membership(&hearing, disability, &NOBODY).hides());
    }

    /// Review C2: an issuer offer (sponsor brand with a holder key) is
    /// three-state on the holder field, alone or beside a reserved group.
    #[test]
    fn a_holder_offer_is_three_state_on_its_holder_field() {
        use crate::holder::{Holder, Holdings};
        let skt = Holder::parse("telecom_carrier:skt").unwrap();
        let mut offer = classify(&AudienceText {
            source_type: "corporate_official",
            title: "SKT 청년 혜택 CGV 영화 50% 할인",
            ..Default::default()
        });
        offer.holder = Some(skt);
        let unanswered = AudienceProfile {
            age: Some(24),
            ..AudienceProfile::default()
        };
        let m = membership(&offer, None, &unanswered);
        assert!(!m.hides());
        assert_eq!(
            m.checks()
                .iter()
                .map(|c| (c.status, c.missing_field))
                .collect::<Vec<_>>(),
            [(RuleVerdict::Unknown, Some("telecom_carrier"))]
        );
        let other = AudienceProfile {
            holdings: Holdings::from_answers(Some("kt"), None, None),
            ..unanswered
        };
        assert!(
            membership(&offer, None, &other).hides(),
            "answered no: hidden"
        );
        let holds = AudienceProfile {
            holdings: Holdings::from_answers(Some("skt"), None, None),
            ..unanswered
        };
        let m = membership(&offer, None, &holds);
        assert!(!m.hides());
        assert_eq!(m.checks()[0].status, RuleVerdict::Pass);
        // Beside a reserved group both must admit: the group's unanswered
        // flag and the holder are each asked.
        let mut reserved = classify(&gov("보장구 지원", "○ 등록 장애인", "개인"));
        reserved.holder = Some(skt);
        let fields: Vec<_> = membership(&reserved, None, &unanswered)
            .checks()
            .iter()
            .map(|c| c.missing_field)
            .collect();
        assert_eq!(fields, [Some("has_disability"), Some("telecom_carrier")]);
        assert!(membership(&reserved, None, &other).hides());
        // A row with no holder requirement is unchanged.
        let plain = classify(&gov("생활 지원", "○ 관내 거주자", "개인"));
        assert!(membership(&plain, None, &other).checks().is_empty());
    }

    /// Code review M-11: a holder requirement this build cannot read is an
    /// unanswerable Unknown check, never "no requirement".
    #[test]
    fn an_unreadable_holder_requirement_is_never_no_requirement() {
        use crate::holder::Holder;
        assert!(Holder::unreadable(Some("telecom_carrier:xyz")));
        assert!(Holder::unreadable(Some("loyalty_card:abc")));
        assert!(!Holder::unreadable(Some("telecom_carrier:skt")));
        assert!(!Holder::unreadable(None));
        assert!(!Holder::unreadable(Some(" ")));
        let mut offer = classify(&AudienceText {
            source_type: "corporate_official",
            title: "CGV 영화 50% 할인",
            ..Default::default()
        });
        offer.holder_unreadable = true;
        let answered = AudienceProfile {
            age: Some(24),
            ..AudienceProfile::default()
        };
        let m = membership(&offer, None, &answered);
        assert!(!m.hides());
        let statuses: Vec<RuleVerdict> = m.checks().iter().map(|c| c.status).collect();
        assert_eq!(statuses, [RuleVerdict::Unknown]);
        assert!(m.checks()[0].unresolved_scope);
    }

    fn gov<'a>(title: &'a str, target: &'a str, kinds: &'a str) -> AudienceText<'a> {
        AudienceText {
            source_type: "gov_benefits",
            title,
            target: Some(target),
            applicant_kinds: Some(kinds),
            ..Default::default()
        }
    }

    fn youth<'a>(title: &'a str, target: &'a str) -> AudienceText<'a> {
        AudienceText {
            source_type: "youth_center",
            title,
            target: Some(target),
            ..Default::default()
        }
    }

    /// Where the source gives no target, the summary of a row for the young
    /// says what they do now; of any other row it is not read.
    #[test]
    fn the_summary_tells_the_state_of_a_row_for_the_young_without_a_target() {
        let against = |title, summary, target, life, work| {
            let text = AudienceText {
                title,
                summary: Some(summary),
                target,
                source_type: "local_welfare",
                life_stages: Some(life),
                ..Default::default()
            };
            let states = classify(&text).states;
            states.verdict(None, Some(work)).is_some()
        };
        let card = "중소기업에 근무하는 청년근로자의 복지 지원";
        let exam = "미취업 청년에게 응시료를 지원";
        // 6c552ff1, 66960897, bfcce924; the last is for every young person.
        let allowance = "청년구직활동수당 지원사업";
        let costs = "청년의 취업을 장려하고 실질적인 취업활동이 되도록 구직활동비 지원";
        let stay = "청년일자리 근속장려금 지원사업";
        let growth = "구직활동 및 지역사회 참여를 돕는 프로그램";
        for (title, summary, target, life, work, want) in [
            (allowance, "", None, "청년", "employed", true),
            (allowance, "", None, "청년", "unemployed", false),
            ("청년내일희망카드", costs, None, "청년", "employed", true),
            ("청년내일희망카드", costs, None, "청년", "unemployed", false),
            (stay, "", None, "청년", "unemployed", true),
            (stay, "", None, "청년", "student", true),
            (stay, "", None, "청년", "employed", false),
            (
                "청년 응시료 지원",
                "구직청년 지원",
                None,
                "청년",
                "employed",
                true,
            ),
            ("청년성장 프로젝트", growth, None, "청년", "employed", false),
            ("청년 기쁨카드 지원", card, None, "청년", "student", true),
            ("청년 기쁨카드 지원", card, None, "청년", "employed", false),
            ("청년 응시료 지원", exam, None, "청년", "employed", true),
            ("청년 응시료 지원", exam, None, "청년", "unemployed", false),
            (
                "청년 응시료 지원",
                exam,
                Some("관내 거주 청년"),
                "청년",
                "employed",
                false,
            ),
            ("응시료 지원", exam, None, "중장년", "employed", false),
        ] {
            assert_eq!(
                against(title, summary, target, life, work),
                want,
                "{title}, {work}"
            );
        }
    }

    fn welfare<'a>(title: &'a str, tags: &'a str, life: &'a str) -> AudienceText<'a> {
        AudienceText {
            source_type: "local_welfare",
            title,
            target_tags: Some(tags),
            life_stages: Some(life),
            ..Default::default()
        }
    }

    /// A 24-year-old who answered "no" to every group flag.
    /// Audit 2026-12-09 #10: an age group whose floor lies between the two
    /// readings of a bare birth year is unknown; it was decided from the
    /// 연 나이 (the upper reading) and passed a 59-year-old as 60+.
    #[test]
    fn an_age_group_on_the_birth_year_boundary_is_unknown() {
        let old = classify(&gov("노인 목욕비 지원", "", "개인"));
        // 3e68c3ca codes 50 and older.
        let aged = |age| AudienceProfile {
            age: Some(age),
            ..NOBODY
        };
        assert!(old.names_older_than(&aged(54)));
        assert!(!old.names_older_than(&aged(60)));
        let middle = classify(&gov("중장년 취업 지원", "", "개인"));
        let boundary = AudienceProfile {
            age: Some(60),
            youngest_age: Some(59),
            ..NOBODY
        };
        assert_eq!(
            group_membership(Group::Senior, &old, &boundary),
            RuleVerdict::Unknown
        );
        assert_eq!(
            group_membership(Group::MiddleAged, &middle, &boundary),
            RuleVerdict::Pass
        );
        let exact = AudienceProfile {
            age: Some(60),
            youngest_age: None,
            ..NOBODY
        };
        assert_eq!(
            group_membership(Group::Senior, &old, &exact),
            RuleVerdict::Pass
        );
        let younger = AudienceProfile {
            age: Some(59),
            youngest_age: Some(58),
            ..NOBODY
        };
        assert_eq!(
            group_membership(Group::Senior, &old, &younger),
            RuleVerdict::Fail
        );
    }

    const NOBODY: AudienceProfile = AudienceProfile {
        military_status: None,
        youngest_age: None,
        age: Some(24),
        has_disability: Some(false),
        veteran_family: Some(false),
        multicultural_family: Some(false),
        self_employed: false,
        holdings: crate::holder::Holdings::UNANSWERED,
    };

    /// Real titles and target text from the 2026-10-12 accuracy audit
    /// (`reco-accuracy-audit.md`), with the outcome the list must reach for a
    /// 20-30 year old with no group flags.
    #[test]
    fn audit_rows_table() {
        use AudienceExclusion::*;
        let cases: Vec<(&str, AudienceText, bool, Option<AudienceExclusion>)> = vec![
            // ── wrong group (audit F1) ──
            // Pregnancy, farming and child rows have no profile flag, so they
            // are not hidden here; being non-youth, the youth scope leaves
            // them out (review H4).
            (
                "02f62504",
                gov("100세 어르신 장수축하물품 지원", "○ 관내 거주 100세 도래 어르신", "개인"),
                false,
                Some(TargetGroup(Group::Senior)),
            ),
            (
                "02563373",
                gov("나잠어업인 진료비 지원", "○ 나잠어업인(해녀)", "개인"),
                false,
                None,
            ),
            (
                "0292c298",
                gov("산모·신생아 건강관리 지원", "○ 출산가정", "개인"),
                false,
                None,
            ),
            (
                "e9dd1ccd",
                gov("고엽제후유의증환자 수당", "○ 고엽제후유의증 환자", "개인"),
                false,
                Some(TargetGroup(Group::Veteran)),
            ),
            (
                "01fca3d4",
                gov("어린이 눈건강 검진", "○ 만 12세 이하 어린이", "개인"),
                false,
                None,
            ),
            (
                "97eb7411",
                gov("어르신 무임교통", "○ 만 72세 이상 시민", "개인"),
                false,
                Some(TargetGroup(Group::Senior)),
            ),
            (
                "3cfb0ca7",
                gov("예방약품 등 지원", "○ 가축 백신, 방제약품, 질병 컨설팅, 등이 필요한 축산농가", "개인"),
                false,
                None,
            ),
            // ── not individual (audit F1) ──
            (
                "a5868825",
                gov("장애인고용장려금지원", "○ 장애인을 고용한 사업주", "법인/시설/단체"),
                false,
                Some(NotIndividual),
            ),
            (
                "333bd46f",
                gov("전통시장 안전관리패키지", "○ 시장단위 전통시장·상점가", "소상공인"),
                false,
                Some(NotIndividual),
            ),
            (
                "b03ddc0d",
                gov("청소년 수련시설 운영 지원", "○ 공공 청소년수련관, 청소년문화의집 등", "법인/시설/단체"),
                false,
                Some(NotIndividual),
            ),
            (
                "010bf65e",
                youth("AI·스마트도시 혁신인재육성", "대학 4곳 대상으로 지원(개인 신청 불가) / 지원대학 4곳 대상(개인 신청 불가)"),
                true,
                Some(NotIndividual),
            ),
            (
                "52966617",
                youth("예비예술인 현장역량 강화지원(예비예술인지원)", "ㅇ 신청자격 : 「산업교육진흥 및 산학연협력촉진에 관한 법률」에 근거한 산학협력단이 대표단체로서 구성된 컨소시엄"),
                true,
                Some(NotIndividual),
            ),
            // ── youth programmes that must stay (audit recall) ──
            (
                "c7323b31",
                gov("청년월세 지원", "○ 부모님과 별도 거주하는 무주택자로서 만 19~34세 청년", "개인"),
                true,
                None,
            ),
            (
                "030863bc",
                gov("국가장학금 Ⅰ유형", "○ 대한민국 국적의 국내 대학 재학생 중 소득 8구간 이하 대학생", "개인"),
                true,
                None,
            ),
            (
                "7fe1309d",
                gov("국민취업지원제도", "○ 15~69세 구직자 중 가구 중위소득 60% 이하", "개인"),
                true,
                None,
            ),
            (
                "3d84e4bd",
                gov("부산 대학생 학자금 대출이자 지원", "○ 부산 거주 대학생", "개인"),
                true,
                None,
            ),
            // A shared status word does not make a 중장년 programme youth
            // (found in the first local re-run, 092cdb6b). Not hidden
            // either since audit H3: whether "40대 이상 중장년" also governs
            // "재직자" cannot be read from the list, and an open reading
            // never hides. The youth scope still leaves it out.
            (
                "092cdb6b",
                gov("중장년내일센터", "○ 40대 이상 중장년 구직자, 재직자(퇴직예정자) 및 중장년 고용예정 사업주", "개인"),
                false,
                None,
            ),
            (
                "구직",
                gov("구직자 취업역량 강화", "○ 관내 구직자", "개인"),
                true,
                None,
            ),
            // 청년 창업: tagged 소상공인/법인 but open to 예비창업자 (kept).
            (
                "6511ed9f",
                gov("청년 골목창업 지원", "서울특별시 거주 외식업 창업희망청년(만19세~39세)", "소상공인"),
                true,
                None,
            ),
            (
                "770cc52d",
                gov("청년 소모임 활동 지원", "해남군 내 거주하고 있는 청년 3인 이상으로 이루어진 소모임", "법인/시설/단체"),
                true,
                None,
            ),
            // A youth signal wins over a group term.
            (
                "청년농",
                gov("청년창업농 영농정착지원", "○ 만 18세 이상 만 40세 미만 청년 농업인", "개인"),
                true,
                None,
            ),
            (
                "자립준비",
                gov("보호종료아동 자립수당", "○ 아동양육시설 보호종료 후 5년 이내 자립준비청년", "개인"),
                true,
                None,
            ),
            // A group term that only favours or excludes is not the target.
            (
                "우대",
                gov("주민 생활안정 지원", "○ 관내 거주 주민 (장애인 우선)", "개인||가구"),
                false,
                None,
            ),
            (
                "제외",
                gov("주민 생활안정 지원", "○ 관내 거주 주민(기초연금 제외)", "개인||가구"),
                false,
                None,
            ),
            (
                "포함",
                gov("어르신 돌봄 지원", "○ 만 65세 이상 노인(독거노인 포함)", "개인"),
                false,
                Some(TargetGroup(Group::Senior)),
            ),
            // A general individual programme is neither youth nor excluded.
            (
                "6704f3ba",
                gov("전국민 마음투자 지원사업", "○ 우울·불안 등 정서적 어려움이 있는 국민", "개인"),
                false,
                None,
            ),
            // 복지로 tags: reserved only when every tag is a flagged group.
            (
                "bokjiro-장애",
                welfare("장애인 보조기기 지원", "장애인", "청년, 중장년, 노년"),
                false,
                Some(TargetGroup(Group::Disability)),
            ),
            (
                "bokjiro-저소득",
                welfare("저소득층 에너지바우처", "저소득, 장애인", "청년, 중장년, 노년"),
                false,
                None,
            ),
            (
                "bokjiro-청년",
                welfare("청년 마음건강 바우처", "", "청년"),
                true,
                None,
            ),
            (
                "bokjiro-생애",
                welfare("구직급여", "", "청년"),
                true,
                None,
            ),
            // Review H2: organisation phrases inside ordinary youth text.
            (
                "H2-지원대학생",
                youth("학자금 대출이자 지원", "학자금 대출 지원 대학생 중 성적 우수자"),
                true,
                None,
            ),
            (
                "H2-선정대학생",
                youth("우수 대학생 장학금", "최종 선정 대학생에게 지급"),
                true,
                None,
            ),
            (
                "H2-기업대상",
                youth("일자리 연계 지원", "중소기업 대상 채용 연계 프로그램 참여자"),
                true,
                None,
            ),
            (
                "H2-기업대상-gov",
                AudienceText {
                    source_type: "gov_benefits",
                    title: "채용 연계 지원",
                    target: Some("중소기업 대상 채용 연계 프로그램 참여자"),
                    ..Default::default()
                },
                false,
                None,
            ),
            // A labelled organisation line still rules individuals out.
            (
                "H2-label",
                AudienceText {
                    source_type: "gov_benefits",
                    title: "시설 환경개선 지원",
                    target: Some("○ 지원대상: 기관 대상\n○ 선정기준: 노후도"),
                    ..Default::default()
                },
                false,
                Some(NotIndividual),
            ),
            // Review H3: group terms inside other words.
            (
                "H3-귀농가구",
                gov("귀농가구 주택구입 지원", "○ 귀농가구", "개인"),
                false,
                None,
            ),
            (
                "H3-저출산",
                gov("저출산 대응 신혼부부 주거비 지원", "○ 저출산 대응 신혼부부", "개인"),
                false,
                None,
            ),
        ];
        let failures: Vec<String> = cases
            .into_iter()
            .filter_map(|(id, text, want_youth, want_exclusion)| {
                let audience = classify(&text);
                let exclusion = hidden(&audience, &NOBODY);
                (audience.youth != want_youth || exclusion != want_exclusion)
                    .then(|| format!("{id}: {exclusion:?} {audience:?}"))
            })
            .collect();
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Review H1: a list of groups hides a programme only when the user is in
    /// none of them.
    #[test]
    fn group_lists_exclude_only_when_no_group_matches() {
        let disabled = AudienceProfile {
            age: Some(25),
            has_disability: Some(true),
            ..NOBODY
        };
        let either = classify(&gov(
            "장애인·어르신 이동지원",
            "○ 장애인, 65세 이상 어르신",
            "개인",
        ));
        assert!(either.groups.contains(&Group::Senior), "{either:?}");
        assert!(either.groups.contains(&Group::Disability), "{either:?}");
        assert_eq!(hidden(&either, &disabled), None);
        assert_eq!(
            hidden(&either, &NOBODY),
            Some(AudienceExclusion::TargetGroup(Group::Senior))
        );

        let tagged = classify(&welfare("이동 지원", "장애인, 보훈대상자", "청년, 노년"));
        assert_eq!(tagged.groups, vec![Group::Disability, Group::Veteran]);
        assert_eq!(hidden(&tagged, &disabled), None);
        assert!(hidden(&tagged, &NOBODY).is_some());
    }

    /// Audit M5: an unanswered flag is unknown, as in the rule engine: it
    /// never hides its group. Only an answered "no" does.
    #[test]
    fn an_unanswered_flag_never_hides_its_group() {
        let unanswered = AudienceProfile {
            has_disability: None,
            veteran_family: None,
            multicultural_family: None,
            ..NOBODY
        };
        for text in [
            welfare("장애인 보조기기 지원", "장애인", "청년, 노년"),
            gov("국가유공자 의료지원", "○ 국가유공자", "개인"),
            gov("다문화가족 방문교육", "○ 다문화가족", "개인"),
        ] {
            let audience = classify(&text);
            assert!(!audience.groups.is_empty(), "{audience:?}");
            assert_eq!(hidden(&audience, &unanswered), None, "{audience:?}");
            assert!(hidden(&audience, &NOBODY).is_some(), "{audience:?}");
        }
        // Age groups read the age, which every list has.
        let senior = classify(&gov("어르신 일자리", "○ 만 65세 이상", "개인"));
        assert!(hidden(&senior, &unanswered).is_some());
    }

    /// Audit H3: a lead line that lists a flagged group beside a group the
    /// profile cannot answer (수급자, 차상위, 한부모, 저소득) is open to that
    /// other group too, so it never hides the row.
    #[test]
    fn a_flagged_group_listed_beside_unmodelled_groups_never_hides() {
        for (title, target) in [
            ("에너지바우처", "○ 기초생활수급자, 차상위계층, 장애인"),
            ("가족 지원", "○ 저소득 한부모가족 및 다문화가족"),
            ("생활 지원", "○ 장애인, 국가유공자, 기초생활수급자"),
            ("생활 지원", "○ 장애인 또는 기초생활수급자"),
        ] {
            let audience = classify(&gov(title, target, "개인"));
            assert!(!audience.groups.is_empty(), "{target}: {audience:?}");
            assert_eq!(hidden(&audience, &NOBODY), None, "{target}: {audience:?}");
        }
        // Every item a flagged group: still reserved.
        let closed = classify(&gov("이동 지원", "○ 장애인, 국가유공자", "개인"));
        assert!(hidden(&closed, &NOBODY).is_some(), "{closed:?}");
        // A group named only in the title stays closed.
        let titled = classify(&gov("장애인 보조기기 지원", "○ 관내 거주자", "개인"));
        assert_eq!(
            hidden(&titled, &NOBODY),
            Some(AudienceExclusion::TargetGroup(Group::Disability))
        );
    }

    /// Audit M6: the group words are one lexicon shared with youth_fit. A
    /// bare 유공자 names merit awardees, not veterans; a bare 장애 names a
    /// soil problem ("연작장애") as readily as people.
    #[test]
    fn merit_awardees_are_not_veterans() {
        let merit = classify(&gov(
            "인구증가시책 유공자 지원",
            "○ 관내 다자녀 가정",
            "개인",
        ));
        assert!(!merit.groups.contains(&Group::Veteran), "{merit:?}");
        assert_eq!(hidden(&merit, &NOBODY), None);
        let soil = classify(&gov("연작장애 예방 지원", "○ 관내 농가", "개인"));
        assert!(!soil.groups.contains(&Group::Disability), "{soil:?}");
        // The real groups still read.
        let veteran = classify(&gov("독립유공자 후손 지원", "○ 독립유공자 후손", "개인"));
        assert_eq!(veteran.groups, vec![Group::Veteran]);
        let disabled = classify(&gov("장애인 보장구 지원", "○ 등록 장애인", "개인"));
        assert_eq!(disabled.groups, vec![Group::Disability]);
    }

    /// Review R-M3: every statutory veteran category reads as the veteran
    /// group (title and lead line), and none of them as anything else. The
    /// list is pinned as a set (review2-verify gap 3: a removed term must
    /// fail here, not only change what the loop below iterates).
    #[test]
    fn veteran_terms_are_the_statutory_categories() {
        let statutory: std::collections::BTreeSet<&str> = [
            "보훈",
            "국가유공자",
            "독립유공자",
            "순국선열",
            "애국지사",
            "전몰군경",
            "전상군경",
            "순직군경",
            "공상군경",
            "상이군경",
            "무공수훈자",
            "보국수훈자",
            "참전",
            "4·19혁명",
            "순직공무원",
            "공상공무원",
            "민주유공자",
            "5·18유공자",
            "특수임무유공자",
            "고엽제",
            "재해사망군경",
            "재해부상군경",
            "재해사망공무원",
            "재해부상공무원",
        ]
        .into_iter()
        .collect();
        assert_eq!(
            VETERAN_TERMS
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>(),
            statutory
        );
        for term in VETERAN_TERMS {
            let audience = classify(&gov(&format!("{term} 지원"), &format!("○ {term}"), "개인"));
            assert_eq!(
                audience.groups,
                vec![Group::Veteran],
                "{term}: {audience:?}"
            );
        }
    }

    /// Review2 M2: a youth word does not clear a group the whole lead line
    /// names; the row is youth and reserved, never passed for a non-member.
    /// A group named only beside young people, or as a preference, still
    /// clears.
    #[test]
    fn a_youth_row_keeps_a_group_its_lead_line_names_alone() {
        let unanswered = AudienceProfile {
            age: Some(26),
            ..AudienceProfile::default()
        };
        for (title, target) in [
            ("장애인 청년 인턴 지원", "○ 만 19~34세 등록 장애인"),
            ("청년 장애인 고용장려금", "○ 등록 장애인 청년"),
        ] {
            let audience = classify(&gov(title, target, "개인"));
            assert!(audience.youth, "{title}");
            assert_eq!(audience.groups, [Group::Disability], "{title}");
            let m = membership(&audience, None, &unanswered);
            assert_eq!(
                m.checks()
                    .iter()
                    .map(|c| (c.status, c.missing_field))
                    .collect::<Vec<_>>(),
                [(RuleVerdict::Unknown, Some("has_disability"))],
                "{title}"
            );
            assert!(membership(&audience, None, &NOBODY).hides(), "{title}");
        }
        for (title, target) in [
            ("청년 일자리", "○ 청년 및 장애인"),
            ("청년 일자리", "○ 만 19~34세 청년(장애인 우대)"),
            ("청년·장애인 일자리 지원", "○ 만 19~34세 미취업자"),
            ("대학생 학자금", "○ 대학생·청년"),
        ] {
            let audience = classify(&gov(title, target, "개인"));
            assert!(
                audience.youth && audience.groups.is_empty(),
                "{title} {target}"
            );
        }
    }

    /// Review M1: a group a youth row names only in its title is an open
    /// reservation: a non-member is never passed unchecked (Unknown with
    /// the group's question), an answered "no" is never hidden by it, and
    /// a known member passes.
    #[test]
    fn a_youth_rows_title_group_is_an_open_reservation() {
        let unanswered = AudienceProfile {
            age: Some(26),
            ..AudienceProfile::default()
        };
        let member = AudienceProfile {
            age: Some(26),
            has_disability: Some(true),
            ..AudienceProfile::default()
        };
        for title in [
            "장애인 청년 취업지원",
            "보훈가족 청년 장학금",
            "다문화가족 청년 취업 지원",
            "청년 농업인 영농정착 지원",
        ] {
            let audience = classify(&gov(title, "○ 만 18~39세 미취업자", "개인"));
            assert!(audience.youth, "{title}");
            let m = membership(&audience, None, &unanswered);
            assert!(
                m.checks().iter().all(|c| c.status != RuleVerdict::Pass) && !m.checks().is_empty(),
                "{title}: {:?}",
                m.checks()
            );
            assert!(!membership(&audience, None, &NOBODY).hides(), "{title}");
        }
        let disability = classify(&gov(
            "장애인 청년 취업지원",
            "○ 만 18~39세 미취업자",
            "개인",
        ));
        assert!(membership(&disability, None, &member)
            .checks()
            .iter()
            .all(|c| c.status == RuleVerdict::Pass));
    }

    /// Review2 M1: a discharged soldier is not a veteran family; 제대군인 is
    /// reserved (never passes) but no profile flag answers it.
    #[test]
    fn a_discharged_soldier_row_asks_no_veteran_flag() {
        for (title, target) in [
            ("의무복무 제대군인 지원", "○ 의무복무 제대군인"),
            ("제대군인 취업지원", "○ 10년 이상 장기복무 제대군인 본인"),
        ] {
            let audience = classify(&gov(title, target, "개인"));
            assert_eq!(audience.groups, [Group::Unmodelled], "{title}");
            for profile in [&NOBODY, &AudienceProfile::default()] {
                let m = membership(&audience, None, profile);
                assert_eq!(
                    m.checks()
                        .iter()
                        .map(|c| (c.status, c.missing_field))
                        .collect::<Vec<_>>(),
                    [(RuleVerdict::Unknown, None)],
                    "{title}"
                );
            }
        }
    }

    /// Review H3: a group term inside another word names no group.
    #[test]
    fn group_terms_inside_other_words_are_not_groups() {
        let farm = classify(&gov("귀농가구 주택구입 지원", "○ 귀농가구", "개인"));
        assert!(!farm.groups.contains(&Group::FarmFishery), "{farm:?}");
        let low_birth = classify(&gov(
            "저출산 대응 신혼부부 주거비 지원",
            "○ 저출산 대응 신혼부부",
            "개인",
        ));
        assert!(
            !low_birth.groups.contains(&Group::Pregnancy),
            "{low_birth:?}"
        );
        // The real groups still read.
        let farm = classify(&gov("예방약품", "○ 축산농가", "개인"));
        assert_eq!(farm.groups, vec![Group::FarmFishery]);
        let birth = classify(&gov("출산 축하금", "○ 출산가정", "개인"));
        assert_eq!(birth.groups, vec![Group::Pregnancy]);
    }

    /// Review H4: pregnancy, farming and child programmes have no profile
    /// flag to match, so they are never hidden as a target group. They stay
    /// non-youth, so only the default youth scope leaves them out.
    #[test]
    fn groups_without_a_profile_flag_never_exclude() {
        for (text, group) in [
            (
                gov("산모·신생아 건강관리 지원", "○ 출산가정", "개인"),
                Group::Pregnancy,
            ),
            (
                gov("나잠어업인 진료비 지원", "○ 나잠어업인(해녀)", "개인"),
                Group::FarmFishery,
            ),
            (
                gov("어린이 눈건강 검진", "○ 만 12세 이하 어린이", "개인"),
                Group::Child,
            ),
        ] {
            let audience = classify(&text);
            assert_eq!(audience.groups, vec![group], "{audience:?}");
            assert!(!audience.youth, "{audience:?}");
            assert_eq!(hidden(&audience, &NOBODY), None, "{audience:?}");
        }
        // Mixed with a flagged group the user is not in: still not hidden.
        let mixed = classify(&gov("장애아동 재활 지원", "○ 장애아동", "개인"));
        assert_eq!(hidden(&mixed, &NOBODY), None, "{mixed:?}");
    }

    #[test]
    fn flags_unlock_their_group_and_self_employment_unlocks_business() {
        let disability = classify(&welfare("장애인 보조기기 지원", "장애인", "청년, 노년"));
        let flagged = AudienceProfile {
            has_disability: Some(true),
            ..NOBODY
        };
        assert_eq!(hidden(&disability, &flagged), None);
        assert!(hidden(&disability, &NOBODY).is_some());

        let veteran = classify(&gov("국가유공자 의료지원", "○ 국가유공자 및 유족", "개인"));
        let family = AudienceProfile {
            veteran_family: Some(true),
            ..NOBODY
        };
        assert_eq!(hidden(&veteran, &family), None);

        let senior = classify(&gov("어르신 일자리", "○ 만 65세 이상", "개인"));
        let old = AudienceProfile {
            age: Some(66),
            ..NOBODY
        };
        assert_eq!(hidden(&senior, &old), None);

        let market = classify(&gov("소상공인 경영안정자금", "○ 소상공인", "소상공인"));
        let owner = AudienceProfile {
            self_employed: true,
            ..NOBODY
        };
        assert_eq!(hidden(&market, &owner), None);
        assert_eq!(
            hidden(&market, &NOBODY),
            Some(AudienceExclusion::NotIndividual)
        );
        // Mixed applicant kinds keep individuals in.
        let mixed = classify(&gov("창업 지원", "○ 예비창업자", "개인||법인/시설/단체"));
        assert_eq!(mixed.applicant, Applicant::Individual);
    }

    /// Review M3: 동백패스 is open to every adult from 만 19세 with no upper
    /// age and no youth wording; only the curator's flag makes it youth.
    #[test]
    fn curated_youth_flag_marks_an_adult_programme_youth() {
        let pass = AudienceText {
            source_type: "government_official",
            title: "동백패스 (부산 대중교통 요금 환급)",
            summary: Some("만 19세 이상이 동백전 교통카드로 부산 대중교통을 이용하면 환급"),
            min_age: Some(19),
            ..Default::default()
        };
        assert!(!classify(&pass).youth);
        let curated = AudienceText {
            curated_youth: true,
            ..pass
        };
        assert!(classify(&curated).youth);
    }

    #[test]
    fn age_spans_read_as_youth_only_in_the_youth_band() {
        for youth in [
            "만19~39세",
            "만 19세 ~ 만 39세",
            "19세이상34세이하",
            "18-34세",
            "만 39세 이하",
            "만18세부터 만34세까지",
            // Audit L8: full-width digits and signs read as ASCII.
            "만１９세~３９세",
            "만 １９세 ～ ３９세",
        ] {
            assert!(youth_age_span(&squash(youth)), "{youth}");
        }
        assert!(senior_age_floor(&squash("만 ６５세 이상")));
        for not in [
            "만 12세 이하",
            "50~65세",
            "65세 이상",
            "2025~2026년",
            "1~3세",
        ] {
            assert!(!youth_age_span(&squash(not)), "{not}");
        }
        assert!(senior_age_floor(&squash("만 65세 이상")));
        assert!(!senior_age_floor(&squash("만 19세 이상")));
    }

    #[test]
    fn youth_titles() {
        assert!(youth_title("청년월세 지원사업"));
        assert!(youth_title("대학생 학자금 대출이자 지원"));
        assert!(!youth_title("도심융합특구 조성"));
        assert!(!youth_title("청소년 수련시설 운영 지원"));
    }

    #[test]
    fn persona_categories() {
        let student = Persona {
            student: true,
            ..Default::default()
        };
        assert!(persona_match(&student, "scholarship", "x"));
        assert!(persona_match(
            &student,
            "benefit",
            "대학생 학자금 대출이자 지원"
        ));
        assert!(!persona_match(&student, "housing", "청년 월세 지원"));
        let seeker = Persona {
            job_seeker: true,
            ..Default::default()
        };
        assert!(persona_match(&seeker, "employment", "x"));
        assert!(persona_match(&seeker, "benefit", "구직청년 자격증 응시료"));
        let renter = Persona {
            renter: true,
            ..Default::default()
        };
        assert!(persona_match(&renter, "benefit", "청년월세 지원"));
        assert!(!persona_match(&Persona::default(), "scholarship", "장학금"));
    }

    /// a01a72e2, fada6436, and a row that names nobody the profile leaves
    /// open: an unasked condition is one to check until it is answered.
    #[test]
    fn a_condition_nobody_answered_is_left_to_check() {
        let read = |title, target| {
            classify(&AudienceText {
                title,
                target: Some(target),
                ..Default::default()
            })
        };
        let nobody = AudienceProfile::default();
        let served = AudienceProfile {
            military_status: Some("serving"),
            ..Default::default()
        };
        let soldiers = read(
            "전역예정군인 재취업 지원",
            "○ 전역예정장병\n○ 전역예정장병 누구나 지원 가능",
        );
        assert!(soldiers.leaves_unasked(&nobody));
        assert!(!soldiers.leaves_unasked(&served));
        let slow = read("경계선지능청년지원", "선정된 지자체/운영기관 통해 신청");
        assert!(slow.leaves_unasked(&served));
        assert!(!read("청년월세 지원사업", "만 19~34세 청년").leaves_unasked(&nobody));
    }

    /// Titles and target texts of production rows.
    #[test]
    fn service_programmes_are_decided_by_the_service_answer() {
        // (title, target, who keeps it of planned, serving, discharged)
        for (title, target, keeps) in [
            // 4733a61c
            (
                "군 복무기간 이자면제 지원",
                "ㅇ 학자금대출을 받은 군 복무자",
                [true, true, false],
            ),
            // 9080f97f
            ("군인 금연 지원", "○ 군인", [true, true, false]),
            // 95179454, 11cfd872
            ("현역병 문화체육활동지원", "", [true, true, false]),
            (
                "철원군 거주군인 체육시설 이용 지원사업",
                "",
                [true, true, false],
            ),
            // 334c0f32, 8cc58d1a
            ("장병내일준비적금 지원", "", [true, true, false]),
            ("장기간부 도약적금", "", [true, true, false]),
            // 6ea11328: officers left out, still for soldiers alone
            (
                "전입현역병 휴가비",
                "※ 간부 군인, 전입정착금 지원대상자는 제외",
                [true, true, false],
            ),
            // e0afabac
            (
                "생계유지곤란자 병역감면",
                "현역병 입영통지된 사람",
                [true, true, false],
            ),
            // 9f2089fc
            (
                "광명시 입영지원금 지급",
                "입영(소집)하는 광명시민",
                [true, true, false],
            ),
            // 2059dfba, 5ac348e5: enlisted since a past date
            (
                "남양주시 입영지원금 지급",
                "입영 전 신청하지 못한 입영자(소급적용)",
                [true, true, true],
            ),
            (
                "과천시 입영지원금 지급",
                "2025.1.1. 부터 입영(소집)하는 현역병",
                [true, true, true],
            ),
            // 680152bd, 24959328: a claim outlives the service
            ("군복무 인천청년 상해보험 지원", "", [true, true, true]),
            (
                "태안 사회복무요원 보상 및 배상책임 보험",
                "",
                [true, true, true],
            ),
            // fa43f707, a01a72e2
            (
                "전역예정장병 취업활동지원",
                "전역예정장병",
                [false, true, false],
            ),
            (
                "전역예정군인 재취업 지원",
                "○ 전역예정장병 누구나 지원 가능",
                [false, true, false],
            ),
            // 0784e8ba, 2d9213dc, 1e1e9e69: a soldier now is a 제대군인 next
            ("제대군인대부지원(나라사랑대출)", "", [false, true, true]),
            ("제대군인 주택우선공급", "", [false, true, true]),
            (
                "제대군인 대부지원",
                "학자금 대부(본인 또는 자녀가 국내의 전문대학 이상에 입학)",
                [false, true, true],
            ),
        ] {
            let audience = classify(&AudienceText {
                title,
                target: Some(target),
                ..Default::default()
            });
            let hidden = |military_status| {
                membership(
                    &audience,
                    None,
                    &AudienceProfile {
                        military_status,
                        ..Default::default()
                    },
                )
                .hides()
            };
            assert!(!hidden(None), "{title}");
            assert!(hidden(Some("none")), "{title}");
            for (status, keep) in ["planned", "serving", "discharged"].into_iter().zip(keeps) {
                assert_eq!(!hidden(Some(status)), keep, "{title} {status}");
            }
        }
    }

    #[test]
    fn service_as_one_way_in_or_a_look_alike_reserves_nothing() {
        for (title, target) in [
            // 7e70413d, e7b0191c, 08e43bac
            ("포천시 전입대학생 및 제대군인 지원금", ""),
            ("포천시 전입 대학생 및 정착 제대군인 지원 사업", ""),
            ("장병 인권상담 지원", "○ 장병, 군무원, 일반 국민"),
            // 6cdb59d9, 58d3beab, 02d20722: a family's benefit
            ("군인 재해보상 유족급여 지급", ""),
            (
                "제대군인 교육지원",
                "○ 자녀교육지원: 제대군인의 고등학교 재학 자녀",
            ),
            (
                "장기복무제대군인수업료지원",
                "(자녀교육지원) 고등학교에 재학하는 자녀",
            ),
            // c7a8c8f7
            ("군인및군인자녀대학학자금대부", ""),
            ("군인 자녀 장학금", ""),
            ("현역병 부모 심리상담", ""),
            // An employer, an institution, a pension's holders
            ("제대군인 채용기업 지원", ""),
            ("사회복무요원 배치기관 지원", ""),
            ("군인연금 수급자 대부", ""),
            // 5a2b921f, b64ee130, 9de8f683
            ("성북구 평생학습센터 수강료 감면(병역명문가)", ""),
            (
                "경기도 병역명문가 의료비 감면",
                "○ 병역명문가 본인 및 직계존비속",
            ),
            ("병역명문가 선양사업", "모두 현역복무 등을 성실히 마친 가문"),
            // Not soldiers
            ("옹진군인재육성재단 인재장학금 지급", ""),
            ("청도군인재육성 장학금 지급(기타)", ""),
            ("완주군인재육성재단 애향장학금", ""),
            ("포천시 전입대학생 지원", ""),
            ("심장병 환자 의료비 지원", ""),
            ("몰입영어 캠프", ""),
            // 2e918b39, 69652bed, 0ef532a6, 07834869: age, condition,
            // exclusion, one of a list
            (
                "청년정책조정위원회 전문위원회 설치",
                "병역 이행자에 대해 군 복무 기간별로 연령 상한을 연장",
            ),
            ("부산 청년농업인 영농정착 지원", "병역필 또는 면제자"),
            ("보훈명예수당", "국가유공자(장기복무제대군인 제외)"),
            (
                "남구국민체육센터 강습 할인",
                "국민기초생활수급자, 장기복무 제대군인, 가임여성",
            ),
        ] {
            for source_type in ["gov_benefits", "national_welfare"] {
                let audience = classify(&AudienceText {
                    source_type,
                    title,
                    target: Some(target),
                    ..Default::default()
                });
                assert_eq!(audience.service, [], "{title} {source_type}");
            }
        }
    }
}
