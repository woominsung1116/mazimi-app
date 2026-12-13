//! Read bounded *eligibility* fields, separately for positive and negative
//! subjects. Titles, grade lists and prose have different strengths.
use super::{any, compact, Evidence};
use chrono::{Datelike, NaiveDate};
use mazimi_core::{
    agent::{IntakeStage, SearchAudience, StudyLevel},
    notice_dates,
};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Default, Debug)]
struct Levels {
    secondary: bool,
    undergrad: bool,
    grad: bool,
    masters: bool,
    doctoral: bool,
    integrated: bool,
}

static TERM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"대학[1-9][0-9]?학[기년]").unwrap());
impl Levels {
    fn read(text: &str) -> Self {
        // School lists arrive concatenated, e.g. 기술대학 + 원격대학. A prior
        // degree, a postdoc or a student's parent is not a current student.
        let s = compact(text)
            .replace("원격대학", "|")
            .replace("전문대학원", "대학원")
            .replace("대학원대학", "|")
            .replace("학부모", "|")
            .replace("박사후", "|")
            .replace("석사학위소지", "|")
            .replace("박사학위소지", "|")
            .replace("석박사통합", "통합과정")
            .replace("석박통합", "통합과정")
            .replace("석사박사통합", "통합과정");
        let combined = any(
            &s,
            &[
                "대학(원)",
                "대학/대학원",
                "대학및대학원",
                "대학생및대학원생",
            ],
        );
        Self {
            secondary: any(&s, &["고등학생", "고등학교재학", "고교생", "고등학교학생"]),
            undergrad: combined
                || any(
                    &s,
                    &[
                        "학부",
                        "대학생",
                        "대학교재학",
                        "전문대생",
                        "전문대학",
                        "4년제",
                        "학사과정",
                        "대학신입생",
                    ],
                )
                || TERM.is_match(&s),
            grad: combined || any(&s, &["대학원", "석박"]),
            masters: s.contains("석사") || s.contains("석박"),
            doctoral: s.contains("박사") || s.contains("석박"),
            integrated: s.contains("통합과정"),
        }
    }
    fn any_grad(self) -> bool {
        self.grad || self.masters || self.doctoral || self.integrated
    }
    fn matches(self, requested: StudyLevel) -> Option<bool> {
        if !(self.secondary || self.undergrad || self.any_grad()) {
            return None;
        }
        let generic = self.grad && !self.masters && !self.doctoral && !self.integrated;
        Some(match requested {
            StudyLevel::Secondary => self.secondary,
            StudyLevel::Undergraduate => self.undergrad,
            StudyLevel::Graduate => self.any_grad(),
            StudyLevel::Masters => self.masters || generic,
            StudyLevel::Doctoral => self.doctoral || generic,
            StudyLevel::Integrated => self.integrated || generic,
        })
    }

    fn excludes(self, level: StudyLevel) -> bool {
        // "박사 제외" narrows a broad graduate search, it does not empty it.
        if level == StudyLevel::Graduate {
            self.grad && !self.masters && !self.doctoral && !self.integrated
        } else {
            self.matches(level) == Some(true)
        }
    }
}

static EXCLUSION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?:대학원생?|대학원입학예정자?|학부생?|대학생|석사|박사|석박사?통합|석박통합|고등학생|신입생|재학생|휴학생?|졸업생?)(?:학위)?(?:과정)?(?:재학)?(?:생)?(?:에한해|은|는|을|를|이|가)?(?:신청|지원|접수|선발|대상)?(?:에서)?(?:제외|불가|대상아님|불가능|미포함|금지|할수없)"
).unwrap()
});
static BREAK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:[\r\n※○■▪●▶•;；|]|\s[-*]\s|다만,|단,|다\.\s)").unwrap());
static NEGATIVE_HEAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^(?:지원|신청|선발|참여|수혜)?(?:제외|불가|제한)(?:되는)?(?:자|대상(?:자)?|조건|대학|학생|사항)?(?:은|은다음과같음)?[:：\-]?"
).unwrap()
});

#[derive(Default)]
struct Clauses {
    positive: String,
    negative: Vec<String>,
}
impl Clauses {
    fn add(&mut self, raw: &str) {
        for part in BREAK.split(raw) {
            let s = compact(part);
            let s = s.trim_matches(['(', ')', '[', ']', '＊', '*', '-', '▶', '・', ' ']);
            if s.is_empty() {
                continue;
            }
            if NEGATIVE_HEAD.is_match(s) && !s.starts_with("제한없") {
                self.negative.push(s.into());
                continue;
            }
            // Preserve the affirmative half of inline exceptions (e.g.
            // "대학원생(박사과정 제외)"). A stand-alone negative clause can
            // instead govern a list or a complete subordinate clause.
            let negative = any(s, &["제외", "불가", "할수없", "대상아님", "미포함", "금지"]);
            if negative {
                let stripped = EXCLUSION.replace_all(s, |caps: &regex::Captures<'_>| {
                    self.negative.push(caps[0].to_owned());
                    "|"
                });
                if any(
                    &stripped,
                    &["제외", "불가", "할수없", "대상아님", "미포함", "금지"],
                ) {
                    // Do not turn a degree mentioned anywhere in a negative
                    // clause into permission. Check the head of a scoped
                    // list, not a degree from the preceding positive clause.
                    let subject = stripped
                        .rsplit(['|', '(', ':', '：'])
                        .next()
                        .unwrap_or_default();
                    self.negative.push(subject.to_string());
                    continue;
                }
                self.positive.push_str(&stripped);
            } else {
                self.positive.push_str(s);
            }
            self.positive.push('|');
        }
    }

    fn contradicts(
        &self,
        level: Option<StudyLevel>,
        intake: Option<IntakeStage>,
        enrollment: Option<&str>,
    ) -> bool {
        self.negative.iter().any(|s| {
            // A status can qualify a degree ("박사 휴학생") or be one
            // alternative in a list ("박사, 휴학생"). Keep them separate.
            s.split([',', '、', '/']).any(|part| {
                let exclusion = Levels::read(part);
                if level.is_some_and(|l| exclusion.matches(l) == Some(false)) {
                    return false;
                }
                if !any(part, &["휴학", "졸업", "신입", "입학예정", "재학생"]) {
                    return level.is_some_and(|l| exclusion.excludes(l));
                }
                (enrollment == Some("on_leave") && part.contains("휴학"))
                    || (enrollment == Some("graduated") && part.contains("졸업"))
                    || (intake == Some(IntakeStage::Entering) && any(part, &["신입", "입학예정"]))
                    || (intake == Some(IntakeStage::Continuing) && part.contains("재학생"))
            })
        })
    }
}

/// Preserve the subject of enrollment and intake clauses. A mixed notice
/// can admit new applicants on one course and returning students on another.
/// A clause without a degree still qualifies the overall audience.
fn course_clauses(text: &str, level: Option<StudyLevel>) -> std::borrow::Cow<'_, str> {
    let text = text.trim_matches('|');
    let Some(level) = level else {
        return text.into();
    };
    if !text.contains([',', '、', '|', '/']) && !any(text, &["또는", "및", "생과"]) {
        return text.into();
    }
    text.split([',', '、', '|', '/'])
        .flat_map(|term| term.split("또는"))
        .flat_map(|term| term.split("및"))
        .flat_map(|term| term.split_inclusive("생과"))
        .filter(|term| !term.is_empty() && Levels::read(term).matches(level) != Some(false))
        .collect::<Vec<_>>()
        .join("|")
        .into()
}

/// An explicit eligibility field can narrow an overview. Merely mentioning
/// a degree in a title is not enough when a stronger field contradicts it.
pub(super) fn matches_study(
    scope: SearchAudience,
    enrollment: Option<&str>,
    award: bool,
    title: &str,
    summary: &str,
    fact: &Evidence,
) -> bool {
    let SearchAudience {
        level,
        intake,
        semester,
        ..
    } = scope;
    let mut target = Clauses::default();
    target.add(&fact.target);
    let mut other = Clauses::default();
    // Youth-center participation restrictions are negative even if the
    // payload contains just a noun. They never grant a positive match.
    other.negative.extend(
        BREAK
            .split(&fact.excluded)
            .map(compact)
            .filter(|v| !v.is_empty()),
    );
    other.add(title);
    let heading = other.positive.clone();
    other.add(&fact.qualifiers);
    other.add(summary);
    other.add(&fact.years);
    if [&target, &other]
        .iter()
        .any(|c| c.contradicts(level, intake, enrollment))
    {
        return false;
    }
    let positive = &target.positive;
    let cohort = course_clauses(positive, level);
    if matches!(enrollment, Some("on_leave" | "graduated"))
        && any(&cohort, &["재학생", "재학중", "재학자"])
        && !any(
            &cohort,
            if enrollment == Some("on_leave") {
                &["휴학", "재적"]
            } else {
                &["졸업", "수료"]
            },
        )
    {
        return false;
    }
    let decoded = mazimi_core::scholarship::education::grades(&fact.years);
    if let (Some(rows), Some(level)) = (&decoded, level) {
        let compatible = rows
            .iter()
            .any(|grade| grade.admits(level, intake, semester));
        if !compatible {
            return false;
        }
    }
    if let Some(level) = level {
        let grades = Levels::read(&fact.years).matches(level);
        let schools = Levels::read(&fact.types).matches(level);
        let stated = Levels::read(positive).matches(level);
        let heading = Levels::read(title).matches(level);
        let description = Levels::read(summary).matches(level);
        let heading_strict = any(
            title,
            &[
                "전용",
                "한정",
                "과정",
                "학부",
                "대학원",
                "박사",
                "석사",
                "고등학생",
            ],
        );
        let target_strict = any(
            positive,
            &[
                "전용",
                "한함",
                "만지원",
                "한하여",
                "과정",
                "학부",
                "석사",
                "박사",
                "대학원",
            ],
        );
        if (heading_strict && heading == Some(false)) || (target_strict && stated == Some(false)) {
            return false;
        }
        let hierarchy = grades.or(stated).or(schools).or(heading).or(description);
        let codes: Vec<_> = fact
            .school_codes
            .split(',')
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .collect();
        // Unknown, 기타 and 제한없음 do not create a restriction.
        let coded = (!codes.is_empty())
            .then(|| {
                codes
                    .iter()
                    .map(|c| mazimi_core::education::school_stage(c))
                    .collect::<Option<Vec<_>>>()
            })
            .flatten()
            .map(|v| mazimi_core::education::admitted_education_stages(&v));
        let stage = match level {
            StudyLevel::Secondary => "hs_enrolled",
            StudyLevel::Undergraduate => "univ_enrolled",
            _ => "postgrad",
        };
        if coded.is_some_and(|v| !v.contains(&stage)) {
            return false;
        }
        let supported = hierarchy
            .or_else(|| (stage == "postgrad" && codes.contains(&"0049008")).then_some(true));
        if supported == Some(false) || (award && supported.is_none()) {
            return false;
        }
    }
    if let Some(intake) = intake {
        // The decoded list has already been tested row by row. Flattening
        // it here would reapply the stage of one row to all the others.
        let years = if decoded.is_some() && level.is_some() {
            String::new()
        } else {
            compact(&fact.years)
        };
        let conditions = format!(
            "{}|{cohort}|{}",
            course_clauses(&heading, level),
            course_clauses(&years, level)
        );
        let entering = any(
            &conditions,
            &["신입생", "입학예정", "입학자", "진학예정", "신입학"],
        );
        let continuing = any(
            &conditions,
            &["재학생", "재학중", "재학자", "학기이상", "계속장학생"],
        );
        if matches!(intake, IntakeStage::Continuing) && entering && !continuing
            || matches!(intake, IntakeStage::Entering) && continuing && !entering
        {
            return false;
        }
    }
    true
}

// Read only the source's dedicated application period. A date in a notice
// body may instead be a payment date. Uncertain wording never verifies an
// intake. When multiple full ranges are given, every range matters.
static SHORT_YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"['’‘](\d{2})\s*([년.\-/])").unwrap());
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Period {
    Absent,
    Within,
    Outside,
    Unclear,
}

pub(super) fn period(period: &str, today: NaiveDate) -> Period {
    if period.trim().is_empty() {
        return Period::Absent;
    }
    if any(
        &compact(period),
        &[
            "매년",
            "수시",
            "상시",
            "별도",
            "예산",
            "추가모집",
            "연장",
            "기관별",
            "학교별",
            "상이",
        ],
    ) {
        return Period::Unclear;
    }
    let normalized = SHORT_YEAR.replace_all(period, "20$1$2");
    let dates = notice_dates::find_dates(&normalized, today.year());
    let chars: Vec<_> = normalized.chars().collect();
    // A single labelled end can rule out a past intake. Without a start
    // it can never prove an open one. Ignore unlabeled publication dates,
    // relative years, open-ended starts and dates for other activities.
    if let [end] = dates.as_slice() {
        let prefix = compact(&chars[..end.start].iter().collect::<String>());
        let prefix = prefix.trim_end_matches([':', '：']);
        let tail = notice_dates::after_weekday(&chars, end);
        let suffix = compact(&chars[tail..].iter().collect::<String>());
        let suffix = suffix.trim_end_matches('.');
        let until = matches!(suffix, "까지" | "마감" | "까지마감")
            || (suffix.is_empty()
                && (prefix.ends_with(['~', '∼', '〜'])
                    || ["마감", "마감일", "기한"]
                        .iter()
                        .any(|p| prefix.ends_with(p))));
        if !end.yearless
            && end.date < today
            && until
            && !any(
                prefix,
                &["공고일", "발표", "지급", "활동", "운영", "사업기간"],
            )
        {
            return Period::Outside;
        }
        return Period::Unclear;
    }
    if dates.is_empty() || !dates.len().is_multiple_of(2) {
        return Period::Unclear;
    }
    let mut found = false;
    for pair in dates.chunks_exact(2) {
        let (start, end) = (pair[0], pair[1]);
        if start.yearless
            || end.date < start.date
            || !notice_dates::range_joint(&chars[start.end..end.start].iter().collect::<String>())
        {
            return Period::Unclear;
        }
        // The date alone cannot clear a time-specific boundary today.
        // The exact timestamps in the database are a separate requirement.
        if [start, end].iter().any(|date| {
            date.date == today
                && chars[date.end..notice_dates::after_weekday(&chars, date)].contains(&':')
        }) {
            return Period::Unclear;
        }
        found |= (start.date..=end.date).contains(&today);
    }
    if found {
        Period::Within
    } else {
        Period::Outside
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StudyLevel::*;

    fn matches(level: StudyLevel, evidence: &Evidence) -> bool {
        matches_study(
            SearchAudience {
                level: Some(level),
                ..Default::default()
            },
            Some("enrolled"),
            true,
            "학업장학금",
            "",
            evidence,
        )
    }

    #[test]
    fn grade_lists_cover_specific_degrees_and_override_school_catalogues() {
        let all = [
            Secondary,
            Undergraduate,
            Graduate,
            Masters,
            Doctoral,
            Integrated,
        ];
        for (grades, expected) in [
            ("고교생", vec![Secondary]),
            (
                "전문대학원생",
                vec![Graduate, Masters, Doctoral, Integrated],
            ),
            ("대학2학기대학4학기대학신입생", vec![Undergraduate]),
            ("석사신입생(1학기)석사2학기이상", vec![Graduate, Masters]),
            ("박사과정", vec![Graduate, Doctoral]),
            ("석·박사 통합과정", vec![Graduate, Integrated]),
            (
                "박사과정석사2학기이상대학3학기",
                vec![Undergraduate, Graduate, Masters, Doctoral],
            ),
            (
                "대학(원)생",
                vec![Undergraduate, Graduate, Masters, Doctoral, Integrated],
            ),
            ("대학원생", vec![Graduate, Masters, Doctoral, Integrated]),
        ] {
            let fact = Evidence {
                years: grades.into(),
                types: "4년제기술대학원격대학일반대학원전문대학원".into(),
                ..Default::default()
            };
            for level in all {
                assert_eq!(
                    matches(level, &fact),
                    expected.contains(&level),
                    "{level:?} {grades}"
                );
            }
        }
        let adjacent = Evidence {
            types: "기술대학원격대학4년제".into(),
            ..Default::default()
        };
        assert!(!matches(Masters, &adjacent));
        assert!(matches(Undergraduate, &adjacent));
    }

    #[test]
    fn the_subject_and_polarity_of_a_clause_matter() {
        for (source, masters, doctoral) in [
            ("", false, false),
            ("대학 재학생 중 장학위원회 추천자", false, false),
            ("대학원생 제외", false, false),
            (
                "대학생 ※ 제외 대상 : 휴학생, 대학원생, 졸업생",
                false,
                false,
            ),
            (
                "전문대학 재학생 * 석사학위 과정에 재학 중인 경우는 제외",
                false,
                false,
            ),
            ("대학원생(박사과정 제외)", true, false),
            ("대학원 재학생 ※ 학부생은 지원 불가", true, true),
            ("박사과정 재학생 (석사과정생 제외)", false, true),
            ("석사과정 재학생\n- 휴학생 제외", true, false),
            ("석사·박사 과정생", true, true),
            ("대학(원)생 중 학부생 제외", true, true),
            ("학부생과 대학원생은 신청 대상에서 제외", false, false),
            ("박사후 연구원", false, false),
            ("석사학위 소지자", false, false),
        ] {
            let e = Evidence {
                target: source.into(),
                ..Default::default()
            };
            assert_eq!(matches(Masters, &e), masters, "석사 {source}");
            assert_eq!(matches(Doctoral, &e), doctoral, "박사 {source}");
        }
        let e = Evidence {
            excluded: "대학원생".into(),
            target: "대학(원)생".into(),
            ..Default::default()
        };
        assert!(!matches(Masters, &e));
        assert!(matches(Undergraduate, &e));
    }

    #[test]
    fn entry_and_continuation_do_not_form_a_cross_product() {
        for (left, a) in [
            ("학부", Undergraduate),
            ("석사과정", Masters),
            ("박사과정", Doctoral),
        ] {
            for (right, b) in [
                ("학부", Undergraduate),
                ("석사과정", Masters),
                ("박사과정", Doctoral),
            ] {
                if a == b {
                    continue;
                }
                for join in [", ", " / ", " 및 ", "\n", " 또는 ", "과 "] {
                    let target = format!("{left} 신입생{join}{right} 재학생");
                    let fact = Evidence {
                        target,
                        ..Default::default()
                    };
                    for (level, is_new) in [(a, true), (b, false)] {
                        for (stage, allowed) in [
                            (IntakeStage::Entering, is_new),
                            (IntakeStage::Continuing, !is_new),
                        ] {
                            let scope = SearchAudience {
                                level: Some(level),
                                intake: Some(stage),
                                ..Default::default()
                            };
                            assert_eq!(
                                matches_study(scope, None, true, "연구 장학", "", &fact),
                                allowed,
                                "{} {scope:?}",
                                fact.target
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn enrollment_is_separate_from_degree_and_from_the_current_application_window() {
        for (t, admission, current, leave) in [
            ("대학원 신입생", true, false, false),
            ("대학원 재학생\n※ 휴학생은 제외", false, true, false),
            ("대학원 재학생 및 신입생 (휴학생 포함)", true, true, true),
            ("대학원 재학생 (신입생은 제외)", false, true, false),
        ] {
            let e = Evidence {
                target: t.into(),
                ..Default::default()
            };
            for (stage, status, expected) in [
                (IntakeStage::Entering, None, admission),
                (IntakeStage::Continuing, Some("enrolled"), current),
                (IntakeStage::Continuing, Some("on_leave"), leave),
            ] {
                assert_eq!(
                    matches_study(
                        SearchAudience {
                            level: Some(Masters),
                            intake: Some(stage),
                            ..Default::default()
                        },
                        status,
                        true,
                        "장학금",
                        "",
                        &e
                    ),
                    expected,
                    "{t} {status:?}"
                );
            }
        }
    }

    #[test]
    fn a_single_deadline_only_proves_closure_and_does_not_open_an_intake() {
        let day = |d| NaiveDate::from_ymd_opt(2028, 4, d).unwrap();
        for end in [
            "2028. 4. 8.(토) 15:00 까지",
            "제출 기한 : 2028년 4월 8일",
            "접수 마감일: '28. 4. 8.",
            "∼ 2028-04-08",
        ] {
            assert_eq!(period(end, day(9)), Period::Outside, "{end}");
            for d in [7, 8] {
                assert_eq!(period(end, day(d)), Period::Unclear, "{end}");
            }
        }
        for text in [
            "2028. 4. 8.(토) 15:00부터",
            "2028. 4. 8. ~",
            "신청기한: 4. 8.까지",
            "발표는 2028. 4. 8.까지",
            "활동 기간 ~ 2028-04-08",
            "2028-04-08까지 연장 예정",
        ] {
            assert_eq!(period(text, day(9)), Period::Unclear, "{text}");
        }
        let times = "2028. 4. 1.(토) 10:00 ~ 4. 8.(토) 10:00";
        assert_eq!(period(times, day(1)), Period::Unclear);
        assert_eq!(period(times, day(5)), Period::Within);
        assert_eq!(period(times, day(8)), Period::Unclear);
        assert_eq!(period(times, day(9)), Period::Outside);
    }

    #[test]
    fn range_boundaries_are_inclusive_and_a_later_round_can_reopen() {
        let text = "1차 '28. 1. 2.(일) ~ 1. 12.(수), 2차 ’28. 4. 6. ~ 4. 8.";
        let date = |m, d| NaiveDate::from_ymd_opt(2028, m, d).unwrap();
        for (month, day, closed) in [
            (1, 1, true),
            (1, 2, false),
            (1, 12, false),
            (2, 1, true),
            (4, 7, false),
            (4, 9, true),
        ] {
            assert_eq!(
                period(text, date(month, day)) == Period::Outside,
                closed,
                "{month}/{day}"
            );
        }
        for ambiguous in [
            "기관별 공고 확인",
            "상시",
            "2. 1. ~ 3. 1.",
            "매년 9월",
            "2028.04.05. 공고",
        ] {
            assert_eq!(period(ambiguous, date(12, 31)), Period::Unclear);
        }
    }
}
