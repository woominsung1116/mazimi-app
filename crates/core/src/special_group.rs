//! The special group a source files a row under, and whether a person said
//! they are one of it.
//!
//! A list lifts a row for being widely used, for the income or for the child
//! somebody stated. It may do so only for whom the row is for: a group nobody
//! asked about (illness, pregnancy, a training place), or one the person left
//! open, keeps the row where its other conditions put it. Nothing here hides
//! or lowers a row or changes what its card says.
//!
//! Read from what the sources store: the 보조금24 flags (which leave a set
//! empty when "해당사항없음" is among them), the age band of a child, the target
//! tags and life stages of 복지로, and the groups a target lists line by line.
//! A state only the prose names is not seen here.

use crate::applicant_state::Family;
use crate::audience::{Audience, AudienceProfile, Group};
use crate::models::ProfileInput;
use crate::rule_engine::RuleVerdict;
use crate::youth_fit::{Tier, Verdict};

/// Up to this age a parent may well have a small child, where a row names one
/// by a word alone: the last years most births fall in.
pub(crate) const SMALL_CHILD_PARENT: i32 = 44;
/// How much older than their child a parent is at most, for all but a few.
const GENERATION: i32 = 40;
/// The same for nearly all of them, fathers too.
const LATE_GENERATION: i32 = 45;
/// The age before which nobody is taken to have had a child.
const PARENTHOOD: i32 = 19;
/// Up to this age most parents have a small child: some six years after the
/// age most births fall at.
const YOUNG_PARENT: i32 = 39;
/// Until when a row for children is for them, where only a word says so.
const CHILDHOOD: i32 = 12;
const MINORITY: i32 = 18;

/// The code of each 복지로 target tag, as 보조금24 names the same group.
const TAGS: [(&str, &str); 6] = [
    ("저소득", LOW_INCOME),
    ("한부모", "single_parent_or_grandparent"),
    ("다자녀", MANY_CHILDREN),
    ("장애인", "disabled"),
    ("보훈", "veteran"),
    ("다문화", "multicultural"),
];
pub(crate) const LOW_INCOME: &str = "low_income";
const MANY_CHILDREN: &str = "multi_child";
/// The groups an answer of the profile speaks of, beside [`PUPILS`].
const ASKED: [&str; 8] = [
    LOW_INCOME,
    MANY_CHILDREN,
    "single_parent_or_grandparent",
    "homeless_household",
    "single_person",
    "worker",
    "job_seeker",
    "university_student",
];
const PUPILS: [&str; 3] = [
    "elementary_student",
    "middle_school_student",
    "high_school_student",
];

/// The codes of a 복지로 tag list ("장애인,저소득").
pub fn tags(raw: &str) -> Vec<&'static str> {
    TAGS.iter()
        .filter(|(word, _)| raw.contains(word))
        .map(|(_, code)| *code)
        .collect()
}

/// Whom the source marks a row for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    /// The people and the households named, each "one of these"; empty when
    /// nobody in particular is.
    people: Vec<String>,
    households: Vec<String>,
    /// The age its children are at most, for a row for children.
    child_until: Option<i32>,
    /// Whether its tag for low incomes is asked of whoever has a child too.
    asks_income: bool,
}

/// What a person said of themselves.
#[derive(Debug, Clone, Copy)]
pub struct Said<'a> {
    pub input: &'a ProfileInput,
    pub profile: &'a AudienceProfile,
    /// Known to study at a university now.
    pub student: bool,
}

impl Marks {
    /// `child_until`: the upper age the source codes, where it ends in
    /// childhood.
    pub fn of(
        audience: &Audience,
        tier: Option<Tier>,
        people: Vec<String>,
        households: Vec<String>,
        child_until: Option<i32>,
        limits_income: bool,
    ) -> Self {
        let pupils = !people.is_empty() && people.iter().all(|p| PUPILS.contains(&p.as_str()));
        let children_only = tier.is_some_and(|tier| tier.verdict == Verdict::ChildOnly)
            || audience.groups == [Group::Child] && !audience.names_others;
        // Beside a child a tag says who comes first ("한부모", "다자녀"). A low
        // income is asked of the others too, unless it is one tag of several
        // on a row that is for children alone and codes no income.
        let one_of_several = children_only && audience.tags.len() > 1 && !limits_income;
        Self {
            asks_income: audience.tags.contains(&LOW_INCOME) && !one_of_several,
            child_until: child_until
                .or(audience.stages.children_until())
                .or((pupils || children_only).then_some(if pupils { MINORITY } else { CHILDHOOD })),
            people,
            households,
        }
    }

    /// The special people the row names.
    pub fn people(&self) -> &[String] {
        &self.people
    }

    /// Whether the source names a group that is no low income and no stage of
    /// school: for a row for recipients another one beside them.
    pub fn names_others(&self, audience: &Audience) -> bool {
        let marked = self.people.iter().chain(&self.households);
        marked
            .map(String::as_str)
            .chain(audience.tags.iter().copied())
            .any(|code| code != LOW_INCOME && !PUPILS.contains(&code))
    }

    /// Whether the person is one of those the row is for, by their answers.
    pub fn met_by(&self, audience: &Audience, said: &Said) -> bool {
        let child = self.child_until.is_some();
        let tagged = |code: &&str| said.is(code, self);
        let tags = audience.tags.is_empty()
            || child && !self.asks_income
            || audience.tags.iter().any(tagged);
        let any = |codes: &[String]| codes.is_empty() || codes.iter().any(|c| said.is(c, self));
        let whom = if child {
            self.for_their_child(said)
        } else {
            audience.stages.of_age(said.profile)
        };
        whom && tags
            && any(&self.people)
            && any(&self.households)
            && (audience.listed.is_empty()
                || audience.lists(said.profile, said.input.children_count))
    }

    /// Whether the source marks the row for people in a job alone and they
    /// said they have none.
    pub fn asks_for_a_job(&self, said: &Said) -> bool {
        !self.people.is_empty()
            && self.people.iter().all(|code| code == "worker")
            && matches!(
                said.input.employment_status.as_deref(),
                Some("unemployed" | "preparing" | "student")
            )
    }

    /// Whether the row is for a group that no answer can speak of: every code
    /// its source marks is one nobody is asked about.
    pub fn never_asked(&self, audience: &Audience) -> bool {
        let unasked = |code: &str| !ASKED.contains(&code) && !PUPILS.contains(&code);
        let codes = || {
            let marked = self.people.iter().chain(&self.households);
            marked
                .map(String::as_str)
                .chain(audience.tags.iter().copied())
        };
        codes().next().is_some()
            && codes().all(unasked)
            && self.child_until.is_none()
            && audience.listed.is_empty()
    }

    /// Whether they said they have a child that likely is of the age the row
    /// is for, or are that young themselves.
    fn for_their_child(&self, said: &Said) -> bool {
        self.child_until.is_some_and(|until| {
            let young = said.profile.age.is_some_and(|age| age <= until);
            young || said.children(1) && !outgrown(said.profile, until + GENERATION)
        })
    }

    /// Whether the row is for a child who may be too old for it, as nobody is
    /// asked the age: neither do most people of the parent's age have a small
    /// one, nor is every child of theirs below its limit.
    pub fn child_age_open(&self, said: &Said) -> bool {
        self.child_past(said, PARENTHOOD) && said.profile.age.is_some_and(|age| age > YOUNG_PARENT)
    }

    /// Whether the children the person stated are surely too old for the row:
    /// having one then says nothing for it. How many they have still does.
    pub fn child_outgrown(&self, said: &Said) -> bool {
        self.child_past(said, LATE_GENERATION)
    }

    fn child_past(&self, said: &Said, years: i32) -> bool {
        self.child_until
            .is_some_and(|until| said.children(1) && outgrown(said.profile, until + years))
            && !(self.households.iter().any(|h| h == MANY_CHILDREN) && said.is(MANY_CHILDREN, self))
    }
}

/// Whether every reading of the age is above `last`.
fn outgrown(profile: &AudienceProfile, last: i32) -> bool {
    profile
        .youngest_age
        .or(profile.age)
        .is_some_and(|age| age > last)
}

impl Said<'_> {
    fn children(&self, at_least: i32) -> bool {
        self.input
            .children_count
            .is_some_and(|children| children >= at_least)
    }

    /// Whether an answer says they are in the group `code`. `false` too for
    /// one nobody is asked about.
    fn is(&self, code: &str, row: &Marks) -> bool {
        let input = self.input;
        let work = input.employment_status.as_deref();
        match code {
            LOW_INCOME => {
                input.is_low_income_household == Some(true)
                    || crate::income::in_the_lowest_band(input.income_median_band.as_deref())
            }
            "disabled" => input.has_disability == Some(true),
            "veteran" => input.veteran_family == Some(true),
            "multicultural" => input.is_multicultural_family == Some(true),
            "single_parent_or_grandparent" => {
                Family::SingleParent.verdict(
                    input.marital_status.as_deref(),
                    input.newlywed,
                    input.children_count,
                ) == RuleVerdict::Pass
            }
            MANY_CHILDREN => self.children(2),
            "homeless_household" => input.homeless_household == Some(true),
            "single_person" => input.household_size == Some(1),
            "worker" => matches!(work, Some("employed" | "new_hire")),
            "job_seeker" => matches!(work, Some("unemployed" | "preparing")),
            "university_student" => self.student,
            _ if PUPILS.contains(&code) => row.for_their_child(self),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audience::{classify, AudienceText};
    use serde_json::json;

    /// 5214c37f, 33cca5f9 and e693b4ff name others beside recipients, 99310175
    /// (their pupils) does not. 7ba64be7: a child of somebody of 41 may be too
    /// old; 77a7cf3a, for a child of one year, is for a parent of 30.
    #[test]
    fn others_beside_recipients_and_the_age_of_a_child_are_read_from_the_codes() {
        let marks = |people: &str, households: &str, child| {
            let audience = classify(&AudienceText::default());
            let list = |s: &str| -> Vec<String> {
                s.split(',')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            Marks::of(
                &audience,
                None,
                list(people),
                list(households),
                child,
                false,
            )
        };
        let tagged = |raw: &str| {
            let mut audience = classify(&AudienceText::default());
            audience.tags = tags(raw);
            audience
        };
        for (people, households, raw, want) in [
            ("", "", "장애인, 저소득", true),
            ("disabled", "", "", true),
            ("", "north_korean_defector", "", true),
            ("", "", "저소득", false),
            ("elementary_student,high_school_student", "", "", false),
            ("", "", "", false),
        ] {
            let marks = marks(people, households, None);
            assert_eq!(
                marks.names_others(&tagged(raw)),
                want,
                "{people}{households}{raw}"
            );
        }
        for (age, until, open, outgrown) in [
            (30, 1, false, false),
            (39, 1, false, false),
            (40, 1, true, false),
            (41, 12, true, false),
            (36, 18, false, false),
            (47, 18, true, false),
            // 1593c042, a row for children up to 6.
            (47, 6, true, false),
            (52, 6, true, true),
        ] {
            let profile = AudienceProfile {
                age: Some(age),
                ..Default::default()
            };
            let input = serde_json::from_value(
                json!({"birth_year": 1980, "region_code": "seoul", "children_count": 1}),
            )
            .unwrap();
            let said = Said {
                input: &input,
                profile: &profile,
                student: false,
            };
            let marks = marks("", "", Some(until));
            assert_eq!(marks.child_age_open(&said), open, "{age}, {until}");
            assert_eq!(marks.child_outgrown(&said), outgrown, "{age}, {until}");
        }
    }

    /// A row, as its source marks it, and somebody by their answers.
    #[test]
    fn a_row_is_for_whoever_said_they_are_one_of_its_group() {
        let recipients = "생계급여 수급자\n- 노인\n- 영유아\n- 장애인";
        let person = |age: i32, answers: serde_json::Value| (age, answers);
        let nothing = || json!({});
        // tags, stages, target, people, households, a child's age, who, theirs?
        for (tags, stages, target, people, households, child, (age, answers), want) in [
            ("", "", "", "", "", None, person(45, nothing()), true),
            // An income alone is not the group its lines name.
            (
                "",
                "",
                recipients,
                "",
                "",
                None,
                person(24, json!({"income_median_band": "le50"})),
                false,
            ),
            (
                "",
                "",
                recipients,
                "",
                "",
                None,
                person(72, json!({"income_median_band": "le50"})),
                true,
            ),
            (
                "",
                "",
                recipients,
                "",
                "",
                None,
                person(34, json!({"children_count": 1})),
                true,
            ),
            (
                "",
                "",
                recipients,
                "",
                "",
                None,
                person(47, json!({"children_count": 1})),
                false,
            ),
            // One child does not make a baby likely at 47.
            (
                "",
                "",
                "",
                "",
                "",
                Some(1),
                person(38, json!({"children_count": 1})),
                true,
            ),
            ("", "", "", "", "", Some(1), person(38, nothing()), false),
            (
                "",
                "",
                "",
                "",
                "",
                Some(6),
                person(47, json!({"children_count": 1})),
                false,
            ),
            (
                "",
                "",
                "",
                "",
                "",
                Some(7),
                person(47, json!({"children_count": 1})),
                true,
            ),
            (
                "",
                "",
                "",
                "",
                "",
                Some(7),
                person(48, json!({"children_count": 1})),
                false,
            ),
            (
                "",
                "",
                "",
                "",
                "",
                Some(18),
                person(47, json!({"children_count": 1})),
                true,
            ),
            ("", "", "", "", "", Some(18), person(17, nothing()), true),
            (
                "",
                "영유아,임신 · 출산",
                "",
                "",
                "",
                None,
                person(33, json!({"marital_status": "married"})),
                false,
            ),
            (
                "",
                "영유아,임신 · 출산",
                "",
                "",
                "",
                None,
                person(33, json!({"children_count": 1})),
                true,
            ),
            // Beside a child the tags say who comes first.
            (
                "다자녀,장애인",
                "영유아,아동",
                "",
                "",
                "",
                None,
                person(38, json!({"children_count": 1})),
                true,
            ),
            (
                "저소득",
                "영유아,아동",
                "",
                "",
                "",
                None,
                person(38, json!({"children_count": 1})),
                false,
            ),
            (
                "저소득",
                "청년,중장년,노년",
                "",
                "",
                "",
                None,
                person(45, nothing()),
                false,
            ),
            (
                "저소득",
                "청년,중장년,노년",
                "",
                "",
                "",
                None,
                person(45, json!({"income_median_band": "le50"})),
                true,
            ),
            (
                "저소득",
                "아동,청소년,청년",
                "",
                "",
                "",
                None,
                person(38, json!({"income_median_band": "le50"})),
                false,
            ),
            (
                "장애인,저소득",
                "",
                "",
                "",
                "",
                None,
                person(45, json!({"has_disability": true})),
                true,
            ),
            // Never asked, or not said.
            (
                "",
                "",
                "",
                "patient",
                "",
                None,
                person(45, json!({"income_median_band": "le50"})),
                false,
            ),
            (
                "",
                "",
                "",
                "patient,job_seeker",
                "",
                None,
                person(45, json!({"employment_status": "unemployed"})),
                true,
            ),
            ("", "", "", "worker", "", None, person(63, nothing()), false),
            (
                "",
                "",
                "",
                "",
                "multi_child",
                None,
                person(41, json!({"children_count": 1})),
                false,
            ),
            (
                "",
                "",
                "",
                "",
                "multi_child",
                None,
                person(41, json!({"children_count": 3})),
                true,
            ),
        ] {
            let audience = classify(&AudienceText {
                title: "생활 지원",
                target: Some(target),
                target_tags: Some(tags),
                life_stages: Some(stages),
                ..Default::default()
            });
            let codes = |list: &str| -> Vec<String> {
                list.split(',')
                    .filter(|c| !c.is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            let marks = Marks::of(
                &audience,
                None,
                codes(people),
                codes(households),
                child,
                false,
            );
            let mut fields = json!({"birth_year": 2000, "region_code": "seoul"});
            for (field, answer) in answers.as_object().unwrap() {
                fields[field] = answer.clone();
            }
            let said = Said {
                input: &serde_json::from_value(fields).unwrap(),
                profile: &AudienceProfile {
                    age: Some(age),
                    youngest_age: Some(age),
                    ..Default::default()
                },
                student: false,
            };
            assert_eq!(
                marks.met_by(&audience, &said),
                want,
                "{tags}, {stages}, {people}, {households}, {child:?}: {age}, {answers}"
            );
        }
    }

    /// A tag for low incomes beside others says who comes first, unless the
    /// source codes an income too. A row all of whose groups nobody is asked
    /// about is never theirs, and no answer could make it so.
    #[test]
    fn a_tag_and_a_code_say_what_an_answer_can_settle() {
        let row = |tags: &str, stages: &str, people: &[&str], limits_income, verdict| {
            let audience = classify(&AudienceText {
                title: "생활 지원",
                target_tags: Some(tags),
                life_stages: Some(stages),
                ..Default::default()
            });
            let people = people.iter().map(|&code| code.to_owned()).collect();
            let tier = Some(Tier {
                verdict,
                target: None,
            });
            let marks = Marks::of(&audience, tier, people, Vec::new(), None, limits_income);
            (audience, marks)
        };
        let input = json!({"birth_year": 1988, "region_code": "seoul", "children_count": 1});
        let said = Said {
            input: &serde_json::from_value(input).unwrap(),
            profile: &AudienceProfile {
                age: Some(38),
                youngest_age: Some(38),
                ..Default::default()
            },
            student: false,
        };
        let several = "다문화·탈북민,장애인,저소득,한부모·조손";
        for (tags, limits_income, verdict, want) in [
            (several, false, Verdict::ChildOnly, true),
            (several, true, Verdict::ChildOnly, false),
            // "저소득층 자녀의 교육기회": for others than children too.
            (several, false, Verdict::Fit, false),
            ("저소득", false, Verdict::ChildOnly, false),
        ] {
            let (audience, marks) = row(tags, "영유아,아동", &[], limits_income, verdict);
            assert_eq!(
                marks.met_by(&audience, &said),
                want,
                "{tags}, {limits_income}"
            );
        }
        for (people, work, want) in [
            (&["worker"][..], "unemployed", true),
            (&["worker"], "student", true),
            (&["worker"], "employed", false),
            // Rows for people in work often take who runs a business.
            (&["worker"], "self_employed", false),
            (&["worker", "job_seeker"], "unemployed", false),
            (&[], "unemployed", false),
        ] {
            let mut input = said.input.clone();
            input.employment_status = Some(work.into());
            let (_, marks) = row("", "", people, false, Verdict::Fit);
            let said = Said {
                input: &input,
                ..said
            };
            assert_eq!(marks.asks_for_a_job(&said), want, "{people:?}, {work}");
        }
        for (tags, people, want) in [
            ("", &["patient"][..], true),
            ("장애인", &["patient"], true),
            ("장애인,저소득", &["patient"], false),
            ("", &["patient", "job_seeker"], false),
            ("", &[], false),
        ] {
            let (audience, marks) = row(tags, "", people, true, Verdict::Fit);
            assert_eq!(marks.never_asked(&audience), want, "{tags}, {people:?}");
        }
    }
}
