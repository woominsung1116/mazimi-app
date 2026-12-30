//! What a notice's own text says about who may apply where the source's
//! codes cannot hold it, or contradict it: `normalized_payload.eligibility_text`.
//! The worker reads it when it normalises a row (`mazimi_worker::eligibility_text`);
//! [`crate::structural`] is its only judge. Every fact keeps the words it was
//! read from.
//!
//! None of it can make a user eligible. Text and codes together decide only
//! when they agree; everything else is a check for the user to confirm.
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::applicant_state::{Family, NEWLYWED, SINGLE_PARENT};
use crate::models::{ProfileInput, Program};
use crate::rule_engine::RuleVerdict;
use crate::structural::StructuralProfile;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EligibilityText {
    /// Set only when the stated ages differ from the coded band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub age: Option<AgeText>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_extension: Option<ServiceExtension>,
    /// Ways in for people who do not live in the area.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub area_routes: Vec<AreaRoute>,
}

/// Whole 만 나이, both ends inclusive; `None` = no bound stated.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgeBand {
    pub min: Option<i32>,
    pub max: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgeText {
    /// The band the source codes. `None`: the codes agree with the several
    /// bands the text states ("24세 이하 및 65세 이상" coded 24–65), or give none.
    pub coded: Option<AgeBand>,
    /// Every band the text states; any one admits.
    pub stated: Vec<AgeBand>,
    /// The text states several bands and, beside them, people admitted by
    /// something other than their age ("장애인 및 국가유공자 등"): an age
    /// outside every band refuses nobody. Also set when the source's band
    /// is an entry error and the text stands alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub other_routes: bool,
    /// Those other people, where every one of them could be told: with
    /// `stated` they are all the ways in. Empty when one could not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ways: Vec<OtherWay>,
    pub quote: String,
}

/// People a text lets in whatever their age, whom the profile asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OtherWay {
    Newlywed,
    SingleParent,
    ManyChildren,
    LowIncome,
    Disabled,
    Veteran,
    Multicultural,
}

impl OtherWay {
    /// Who `name` names, which ends in the word for them: what stands before
    /// it only narrows it ("혼인 7년 이내 신혼부부"). `None` for anybody else,
    /// for several joined, and for who is about to be one of them. What its
    /// brackets hold is the caller's to read.
    pub fn named(name: &str) -> Option<Self> {
        static WORDS: LazyLock<Vec<(OtherWay, Regex)>> = LazyLock::new(|| {
            let ends_in = |words: &[&str], tail: &str| {
                let words = words.join("|");
                Regex::new(&format!("(?:^|[^비])(?:{words}){tail}$"))
                    .expect("static pattern compiles")
            };
            let home = "(?:가구|가정|가족|세대)?";
            vec![
                (OtherWay::Newlywed, ends_in(&[NEWLYWED], "")),
                (OtherWay::SingleParent, ends_in(&[SINGLE_PARENT], home)),
                (OtherWay::ManyChildren, ends_in(&["다자녀"], home)),
                (
                    OtherWay::LowIncome,
                    ends_in(
                        &crate::income::RECIPIENT_STATUS,
                        "(?:.*[^비])?(?:수급자|수급권자)",
                    ),
                ),
                (OtherWay::LowIncome, ends_in(&["차상위"], "(?:계층|가구)?")),
                (
                    OtherWay::Disabled,
                    ends_in(crate::audience::DISABILITY_TERMS, ""),
                ),
                (
                    OtherWay::Veteran,
                    ends_in(crate::audience::VETERAN_TERMS, ""),
                ),
                (OtherWay::Multicultural, ends_in(&["다문화"], home)),
            ]
        });
        static JOINED: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"예비|(?:혼인|결혼)\s?예정|[과와,]\s|및|또는|혹은|거나")
                .expect("static pattern compiles")
        });
        static BRACKETS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\([^()]*\)|\[[^\[\]]*\]").expect("static pattern compiles")
        });
        let name = BRACKETS.replace_all(name, "");
        if JOINED.is_match(&name) {
            return None;
        }
        let name = crate::audience::squash(&name);
        WORDS
            .iter()
            .find(|(_, word)| word.is_match(&name))
            .map(|(way, _)| *way)
    }

    /// Whether the person's own answers say they are none of these.
    /// Not answered is no such answer.
    pub fn is_ruled_out_by(self, input: &ProfileInput) -> bool {
        let family = |family: Family| {
            family.verdict(
                input.marital_status.as_deref(),
                input.newlywed,
                input.children_count,
            ) == RuleVerdict::Fail
        };
        match self {
            Self::Newlywed => family(Family::Newlywed),
            Self::SingleParent => family(Family::SingleParent),
            // Two are many at the least.
            Self::ManyChildren => input.children_count.is_some_and(|count| count < 2),
            Self::LowIncome => input.is_low_income_household == Some(false),
            Self::Disabled => input.has_disability == Some(false),
            Self::Veteran => input.veteran_family == Some(false),
            Self::Multicultural => input.is_multicultural_family == Some(false),
        }
    }
}

impl AgeBand {
    /// Whether every age from `youngest` to `oldest` is inside.
    pub fn holds(&self, youngest: i32, oldest: i32) -> bool {
        self.min.is_none_or(|min| youngest >= min) && self.max.is_none_or(|max| oldest <= max)
    }
}

impl AgeText {
    /// The highest age any band admits; `None` when one has no ceiling.
    pub fn upper(&self) -> Option<i32> {
        self.coded
            .iter()
            .chain(&self.stated)
            .map(|b| b.max)
            .collect::<Option<Vec<i32>>>()?
            .into_iter()
            .max()
    }

    /// The bands as a user reads them ("6~23세, 65세 이상").
    pub fn display(&self) -> String {
        self.stated
            .iter()
            .map(|band| match (band.min, band.max) {
                (Some(min), Some(max)) => format!("{min}~{max}세"),
                (Some(min), None) => format!("{min}세 이상"),
                (None, Some(max)) => format!("{max}세 이하"),
                (None, None) => "제한 없음".to_owned(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// How the ages of a text that also admits people by something else
/// ([`AgeText::other_routes`]) bear on who the row is for: they refuse nobody.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AgeWays {
    /// Such a text: an age outside its bands leaves another way in.
    pub others: bool,
    /// The band of older people it states, the widest if several.
    pub older: Option<AgeBand>,
}

impl AgeWays {
    /// `older_from`: the first age that is no longer a young one.
    pub fn of(program: &Program, older_from: i32) -> Self {
        let Some(age) = EligibilityText::of(program)
            .and_then(|text| text.age)
            .filter(|age| age.other_routes)
        else {
            return Self::default();
        };
        Self {
            others: true,
            older: age
                .stated
                .into_iter()
                .filter(|band| band.min.is_some_and(|min| min >= older_from))
                .min_by_key(|band| band.min),
        }
    }
}

/// The upper age rises for people who did military service. How much of it
/// one person gets depends on their months of service, which no profile
/// answer holds, so it is never more than a check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceExtension {
    /// The most years the limit rises by.
    pub years: i32,
    /// The highest age itself, when the notice states that instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_age: Option<i32>,
    pub quote: String,
}

impl ServiceExtension {
    /// The highest age the extension reaches over the plain limit `upper`.
    pub fn upper(&self, upper: i32) -> i32 {
        self.max_age.unwrap_or(upper + self.years).max(upper)
    }
}

/// How the applicant belongs to the area, other than living there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    /// Works or runs a business there.
    Worker,
    /// Studies there.
    Student,
    /// Is active or spends their days there (활동, 생활권).
    Active,
    /// Will move there.
    FutureResident,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaRoute {
    pub relation: Relation,
    pub quote: String,
}

/// The sidos that share a land border or a commuter rail or road link.
const NEIGHBOURS: &[(&str, &[&str])] = &[
    ("seoul", &["gyeonggi", "incheon"]),
    ("incheon", &["seoul", "gyeonggi"]),
    (
        "gyeonggi",
        &["seoul", "incheon", "gangwon", "chungbuk", "chungnam"],
    ),
    ("gangwon", &["gyeonggi", "chungbuk", "gyeongbuk"]),
    (
        "chungbuk",
        &[
            "gyeonggi",
            "gangwon",
            "chungnam",
            "sejong",
            "daejeon",
            "jeonbuk",
            "gyeongbuk",
        ],
    ),
    (
        "chungnam",
        &["gyeonggi", "chungbuk", "sejong", "daejeon", "jeonbuk"],
    ),
    ("sejong", &["chungnam", "chungbuk", "daejeon"]),
    ("daejeon", &["chungnam", "chungbuk", "sejong"]),
    (
        "jeonbuk",
        &["chungnam", "chungbuk", "jeonnam", "gyeongbuk", "gyeongnam"],
    ),
    ("jeonnam", &["jeonbuk", "gwangju", "gyeongnam"]),
    ("gwangju", &["jeonnam"]),
    (
        "gyeongbuk",
        &[
            "gangwon",
            "chungbuk",
            "jeonbuk",
            "gyeongnam",
            "daegu",
            "ulsan",
        ],
    ),
    ("daegu", &["gyeongbuk", "gyeongnam"]),
    (
        "gyeongnam",
        &["jeonbuk", "jeonnam", "gyeongbuk", "daegu", "busan", "ulsan"],
    ),
    ("busan", &["gyeongnam", "ulsan"]),
    ("ulsan", &["busan", "gyeongnam", "gyeongbuk"]),
];

fn neighbours(region: &str) -> &'static [&'static str] {
    NEIGHBOURS
        .iter()
        .find(|(sido, _)| *sido == region)
        .map_or(&[], |(_, near)| near)
}

/// The `(min, max)` age the source coded, for readers that classify a row by
/// its code: the served columns also hold the ages the text states, and are
/// empty when the two leave a gap.
pub fn coded_ages(program: &Program) -> (Option<i32>, Option<i32>) {
    EligibilityText::of(program)
        .and_then(|text| text.age?.coded)
        .map_or((program.min_age, program.max_age), |band| {
            (band.min, band.max)
        })
}

/// The band that says for which ages the row is, to a user between `youngest`
/// and `oldest`: the served columns, else, where they are empty because the
/// text gives each group its own, the narrowest stated one the user is inside.
/// One without a lower end is left out: "22세 미만" is mostly a child of the
/// household that applies.
pub fn band_for(program: &Program, youngest: i32, oldest: i32) -> AgeBand {
    let served = AgeBand {
        min: program.min_age,
        max: program.max_age,
    };
    if served != AgeBand::default() {
        return served;
    }
    EligibilityText::of(program)
        .and_then(|text| text.age)
        .into_iter()
        .flat_map(|age| age.stated)
        .filter(|band| band.min.is_some() && band.holds(youngest, oldest))
        .min_by_key(|band| band.max.unwrap_or(i32::MAX) - band.min.unwrap_or(0))
        .unwrap_or_default()
}

/// Whether every way in was read, and the person's own answers close each of
/// them: any age from `youngest` to `oldest` is outside the bands, and nobody
/// the text names beside them is they.
pub fn every_way_is_closed(
    program: &Program,
    input: &ProfileInput,
    youngest: i32,
    oldest: i32,
) -> bool {
    outside_every_band(program, youngest, oldest)
        && EligibilityText::of(program)
            .and_then(|text| text.age)
            .is_some_and(|age| {
                !age.ways.is_empty() && age.ways.iter().all(|way| way.is_ruled_out_by(input))
            })
}

/// Whether every age from `youngest` to `oldest` is outside the bands of a
/// text that states any, and outside the code held against it.
fn outside_every_band(program: &Program, youngest: i32, oldest: i32) -> bool {
    EligibilityText::of(program)
        .and_then(|text| text.age)
        .is_some_and(|age| {
            !age.stated.is_empty()
                && age.coded.iter().chain(&age.stated).all(|band| {
                    band.min.is_some_and(|min| oldest < min)
                        || band.max.is_some_and(|max| youngest > max)
                })
        })
}

impl EligibilityText {
    pub fn of(program: &Program) -> Option<Self> {
        let value = program
            .normalized_payload
            .as_ref()?
            .get("eligibility_text")
            .filter(|v| !v.is_null())?;
        Self::parse(value)
    }

    fn parse(value: &Value) -> Option<Self> {
        Self::deserialize(value).ok()
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether a user living outside the programme's area could still
    /// belong to it by a route the notice states. The profile does not say
    /// where a user works, so distance stands in for it:
    ///
    /// - a worker route needs a job or business, and the area in the user's
    ///   own or a neighbouring sido; an unanswered job reaches the own sido;
    /// - a student route follows the user's school when its sido is known,
    ///   wherever the user lives; an unknown school reads as a workplace;
    /// - activity and a planned move say nothing the profile can support, so
    ///   they reach the user's own sido only.
    pub fn admits_from_outside(&self, program: &Program, profile: &StructuralProfile) -> bool {
        if self.area_routes.is_empty() {
            return false;
        }
        let (Some(home), Some(listed)) = (
            profile.region_code.and_then(crate::canonical_region_code),
            program.regions.as_ref(),
        ) else {
            return false;
        };
        let lists = |region: &str| listed.iter().any(|r| r == region);
        let own = lists(home);
        let near = own || neighbours(home).iter().any(|r| lists(r));
        let employment = profile
            .employment_status
            .and_then(crate::canonical_employment_status);
        let enrollment = profile
            .enrollment_status
            .and_then(crate::canonical_enrollment_status);
        self.area_routes.iter().any(|route| match route.relation {
            Relation::Worker => match employment {
                Some("employed" | "new_hire" | "self_employed") => near,
                None => own,
                Some(_) => false,
            },
            Relation::Student => match (enrollment, employment) {
                (Some("enrolled" | "on_leave" | "research_student"), _) | (_, Some("student")) => {
                    match profile.school_region {
                        Some(school) => lists(school),
                        None => near,
                    }
                }
                (None, None) => own,
                _ => false,
            },
            Relation::Active | Relation::FutureResident => own,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rule_engine::RuleVerdict::{self, *};
    use crate::structural::{structural_checks_at, test_program, CheckKind, StructuralCheck};
    use serde_json::json;

    fn today() -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(2026, 12, 24).unwrap()
    }

    fn program(regions: &[&str], districts: &[&str], text: Value) -> Program {
        let mut p = test_program("policy");
        p.regions = Some(regions.iter().map(|r| r.to_string()).collect());
        p.region_districts = Some(districts.iter().map(|d| d.to_string()).collect());
        p.normalized_payload = Some(json!({ "eligibility_text": text }));
        p
    }

    fn scope(p: &Program, profile: &StructuralProfile) -> Vec<(CheckKind, RuleVerdict, bool)> {
        structural_checks_at(p, None, profile, today())
            .iter()
            .filter(|c| matches!(c.kind, CheckKind::Region | CheckKind::District))
            .map(|c| (c.kind, c.status, c.exception))
            .collect()
    }

    fn hidden(checks: &[(CheckKind, RuleVerdict, bool)]) -> bool {
        checks.iter().any(|(_, status, _)| *status == Fail)
    }

    fn born(year: i32) -> StructuralProfile<'static> {
        StructuralProfile {
            birth_year: Some(year),
            birth_date: chrono::NaiveDate::from_ymd_opt(year, 1, 2),
            ..Default::default()
        }
    }

    fn age(p: &Program, profile: &StructuralProfile) -> StructuralCheck {
        structural_checks_at(p, None, profile, today())
            .into_iter()
            .find(|c| c.kind == CheckKind::Age)
            .expect("an age check")
    }

    /// 울산 "주민등록을 두거나, 관내 기업에 재직중인 청년": a worker next
    /// door may be one, a job seeker or a worker far away is not shown it.
    #[test]
    fn a_worker_route_reaches_commuting_distance_only() {
        let p = program(
            &["ulsan"],
            &[],
            json!({"area_routes": [{"relation": "worker", "quote": "관내 기업에 재직중인"}]}),
        );
        let from = |region, employment| {
            scope(
                &p,
                &StructuralProfile {
                    region_code: Some(region),
                    employment_status: employment,
                    ..Default::default()
                },
            )
        };
        assert_eq!(
            from("gyeongnam", Some("employed")),
            [(CheckKind::Region, Unknown, true)]
        );
        assert!(hidden(&from("gyeongnam", Some("unemployed"))));
        assert!(hidden(&from("gyeongnam", None)));
        assert!(hidden(&from("seoul", Some("employed"))));
        assert_eq!(
            from("ulsan", Some("unemployed")),
            [(CheckKind::Region, Pass, false)]
        );
    }

    /// 사하구 "거주‧활동 청년" for a 사상구 resident, and not for 울산.
    #[test]
    fn an_activity_route_stays_in_the_own_sido() {
        let p = program(
            &["busan"],
            &["26380"],
            json!({"area_routes": [{"relation": "active", "quote": "거주‧활동 청년"}]}),
        );
        let from = |region, city| {
            scope(
                &p,
                &StructuralProfile {
                    region_code: Some(region),
                    city_code: Some(city),
                    ..Default::default()
                },
            )
        };
        assert_eq!(
            from("busan", "26530"),
            [
                (CheckKind::Region, Pass, false),
                (CheckKind::District, Unknown, true)
            ]
        );
        assert!(hidden(&from("ulsan", "31110")));
    }

    #[test]
    fn a_student_route_follows_the_school() {
        let p = program(
            &["daejeon"],
            &[],
            json!({"area_routes": [{"relation": "student", "quote": "대전광역시 소재 대학"}]}),
        );
        let student = |region, school_region| {
            scope(
                &p,
                &StructuralProfile {
                    region_code: Some(region),
                    enrollment_status: Some("enrolled"),
                    school_region,
                    ..Default::default()
                },
            )
        };
        assert!(!hidden(&student("jeju", Some("daejeon"))));
        assert!(hidden(&student("sejong", Some("seoul"))));
        assert!(!hidden(&student("sejong", None)));
        assert!(hidden(&student("jeju", None)));
        let graduate = StructuralProfile {
            region_code: Some("sejong"),
            enrollment_status: Some("graduated"),
            ..Default::default()
        };
        assert!(hidden(&scope(&p, &graduate)));
    }

    /// 고흥 "만 30세 이하" coded up to 20: only where both agree is it decided.
    #[test]
    fn a_contradicted_band_decides_only_where_text_and_code_agree() {
        let mut p = program(
            &[],
            &[],
            json!({"age": {"coded": {"min": null, "max": 20},
                           "stated": [{"min": null, "max": 30}], "quote": "만 30세 이하"}}),
        );
        p.max_age = Some(30);
        assert_eq!(age(&p, &born(2006)).status, Pass);
        let between = age(&p, &born(2001));
        assert_eq!((between.status, between.exception), (Unknown, false));
        assert_eq!(between.missing_field, None);
        assert_eq!(age(&p, &born(1995)).status, Fail);
    }

    /// 고궁 "만24세 이하 및 만65세 이상" coded 24–65: two bands, no column.
    #[test]
    fn several_bands_leave_out_the_ages_between_them() {
        let p = program(
            &[],
            &[],
            json!({"age": {"coded": null, "stated": [{"min": null, "max": 24},
                           {"min": 65, "max": null}], "quote": "만24세 이하 및 만65세 이상"}}),
        );
        for (year, expected) in [(2004, Pass), (1990, Fail), (1950, Pass)] {
            assert_eq!(age(&p, &born(year)).status, expected, "{year}");
        }
    }

    /// 고궁 관람료 (de8df90f, 3c9de758): 24세 이하, 65세 이상, 장애인 및
    /// 국가유공자, 다자녀 부모. At 36 the bands say no and the list goes on.
    #[test]
    fn an_age_outside_every_band_is_open_when_other_groups_are_listed() {
        let text = |coded: Value| {
            json!({"age": {"coded": coded, "other_routes": true,
                "stated": [{"min": null, "max": 24}, {"min": 65, "max": null}],
                "quote": "만24세 이하 및 만65세 이상"}})
        };
        for coded in [Value::Null, json!({"min": 65, "max": null})] {
            let p = program(&[], &[], text(coded));
            let check = age(&p, &born(1990));
            assert_eq!((check.status, check.exception), (Unknown, false));
            assert_eq!(age(&p, &born(1950)).status, Pass);
        }
        // Stored rows without the field read as before.
        let old: AgeText =
            serde_json::from_value(json!({"coded": null, "stated": [], "quote": ""}))
                .expect("old rows parse");
        assert!(!old.other_routes);
        assert!(!serde_json::to_string(&old)
            .unwrap()
            .contains("other_routes"));
    }

    /// The people a list names, told by the word it ends in.
    #[test]
    fn a_way_in_is_told_by_the_word_that_names_it() {
        use OtherWay::*;
        for (name, way) in [
            ("신혼부부", Some(Newlywed)),
            (
                "혼인신고일 기준 7년 이내 신혼부부(만 49세 이하)",
                Some(Newlywed),
            ),
            ("저소득 한부모가족", Some(SingleParent)),
            ("다자녀 가정", Some(ManyChildren)),
            ("국민기초생활보장법에 따른 수급자", Some(LowIncome)),
            ("의료급여 수급권자", Some(LowIncome)),
            ("차상위계층", Some(LowIncome)),
            ("심한 장애인", Some(Disabled)),
            ("국가유공자(본인)", Some(Veteran)),
            ("다문화가족", Some(Multicultural)),
            // Somebody else, somebody not yet so, or more than one.
            ("예비신혼부부", None),
            // What a bracket adds is read apart from the name.
            ("(예비)신혼부부", Some(Newlywed)),
            ("혼인 예정인 신혼부부", None),
            ("입주할 예정인 신혼부부", Some(Newlywed)),
            ("청년 외", None),
            ("비장애인", None),
            ("의료급여 비수급자", None),
            ("구직급여 수급자", None),
            ("장애인이 있는 세대", None),
            ("국가유공자의 유족", None),
            ("장애인 등", None),
            ("청년과 신혼부부", None),
            ("대학생", None),
        ] {
            assert_eq!(OtherWay::named(name), way, "{name}");
        }
    }

    /// Outside the ages, a row is closed only by an answer against each way in.
    #[test]
    fn a_way_in_is_closed_by_an_answer_and_by_nothing_else() {
        let closed = |ways: &[&str], answers: Value, age| {
            let p = program(
                &[],
                &[],
                json!({"age": {"coded": null, "other_routes": true, "ways": ways,
                    "stated": [{"min": 19, "max": 39}], "quote": "만 19~39세"}}),
            );
            let mut input = json!({"region_code": "seoul", "is_low_income_household": null,
                "has_disability": null, "veteran_family": null, "is_multicultural_family": null});
            for (field, answer) in answers.as_object().unwrap() {
                input[field] = answer.clone();
            }
            let input: ProfileInput = serde_json::from_value(input).unwrap();
            every_way_is_closed(&p, &input, age, age)
        };
        for (way, against, theirs) in [
            (
                "newlywed",
                json!({"marital_status": "unmarried"}),
                json!({"marital_status": "married", "newlywed": true}),
            ),
            (
                "single_parent",
                json!({"marital_status": "unmarried", "children_count": 0}),
                json!({"marital_status": "unmarried", "children_count": 1}),
            ),
            (
                "many_children",
                json!({"children_count": 1}),
                json!({"children_count": 2}),
            ),
            (
                "low_income",
                json!({"is_low_income_household": false}),
                json!({"is_low_income_household": true}),
            ),
            (
                "disabled",
                json!({"has_disability": false}),
                json!({"has_disability": true}),
            ),
            (
                "veteran",
                json!({"veteran_family": false}),
                json!({"veteran_family": true}),
            ),
            (
                "multicultural",
                json!({"is_multicultural_family": false}),
                json!({"is_multicultural_family": true}),
            ),
        ] {
            assert!(closed(&[way], against.clone(), 66), "{way}");
            assert!(
                !closed(&[way], against.clone(), 30),
                "{way} within the ages"
            );
            assert!(!closed(&[way], theirs, 66), "{way} is theirs");
            assert!(!closed(&[way], json!({}), 66), "{way} is not answered");
            // One way closed leaves the other.
            let other = if way == "disabled" {
                "veteran"
            } else {
                "disabled"
            };
            assert!(!closed(&[way, other], against, 66), "{way}, {other}");
        }
        // Not every way could be told.
        assert!(!closed(&[], json!({"marital_status": "unmarried"}), 66));
    }

    /// 청약통장 19–34 "병역기간 최대 6년 인정".
    #[test]
    fn a_service_extension_is_a_check_above_the_limit() {
        let mut p = program(
            &[],
            &[],
            json!({"service_extension": {"years": 6, "quote": "병역기간 최대 6년 인정"}}),
        );
        (p.min_age, p.max_age) = (Some(19), Some(34));
        let at = |year, military_status| {
            let c = age(
                &p,
                &StructuralProfile {
                    military_status,
                    ..born(year)
                },
            );
            (c.status, c.exception)
        };
        assert_eq!(at(1992, Some("discharged")), (Pass, false));
        assert_eq!(at(1990, Some("discharged")), (Unknown, true));
        assert_eq!(at(1990, None), (Unknown, true));
        assert_eq!(at(1990, Some("none")), (Fail, false));
        assert_eq!(at(1986, Some("discharged")), (Unknown, true));
        assert_eq!(at(1985, Some("discharged")), (Fail, false));
        // Below the floor service changes nothing.
        assert_eq!(at(2010, Some("serving")), (Fail, false));
    }

    #[test]
    fn a_stated_highest_age_replaces_the_years() {
        let extension = |max_age| ServiceExtension {
            years: 6,
            max_age,
            quote: String::new(),
        };
        assert_eq!(extension(Some(42)).upper(39), 42);
        assert_eq!(extension(None).upper(39), 45);
        assert_eq!(extension(Some(30)).upper(39), 39);
    }

    #[test]
    fn neighbours_are_mutual() {
        for (sido, near) in NEIGHBOURS {
            for other in *near {
                assert!(neighbours(other).contains(sido), "{sido} {other}");
            }
        }
    }
}
