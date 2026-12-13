//! The same audience reading for the assistant, cross-programme search,
//! and later clarifications. Callers supply the user's affirmative text.
use mazimi_core::agent::{IntakeStage, SearchAudience, StudyLevel};

fn any(s: &str, terms: &[&str]) -> bool {
    terms.iter().any(|word| s.contains(word))
}

fn compact(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, ',' | '.' | '?' | '!' | '·' | 'ㆍ'))
        .collect()
}

pub(crate) fn level(s: &str) -> Option<StudyLevel> {
    use StudyLevel::*;
    if any(s, &["석박통합", "석박사통합", "통합과정"]) {
        return Some(Integrated);
    }
    let current = s
        .replace("석사학위소지", "|")
        .replace("박사학위소지", "|")
        .replace("석사졸업후", "|")
        .replace("박사후", "|");
    let s = current.as_str();
    let master = s.contains("석사") || s.contains("석박");
    let doctor = s.contains("박사") || s.contains("석박");
    let grad = s.replace("원격대학", "").contains("대학원");
    // "대학생" also names a product category (e.g. student pricing).
    // It is not evidence that someone is in a bachelor's programme.
    let undergrad = s.replace("학부모", "").contains("학부") || any(s, &["학사과정", "전문대생"]);
    if (master || doctor || grad) && undergrad {
        return None;
    }
    match (master, doctor) {
        (true, true) => Some(Graduate),
        (true, false) => Some(Masters),
        (false, true) => Some(Doctoral),
        _ if grad => Some(Graduate),
        _ if undergrad => Some(Undergraduate),
        _ if any(s, &["고등학생", "고교생", "고등학교재학"]) => Some(Secondary),
        _ => None,
    }
}

pub(crate) fn stage(s: &str) -> Option<IntakeStage> {
    // A time adverb modifies the adjacent phrase. "지금 신청" says
    // nothing about which intake the student belongs to.
    let declared_course = ["지금", "현재"].iter().any(|when| {
        s.split(when).skip(1).any(|rest| {
            let rest = rest.strip_prefix("대학원").unwrap_or(rest);
            ["석사", "박사", "석박통합", "석박사통합", "학사"]
                .iter()
                .any(|degree| {
                    rest.strip_prefix(degree)
                        .is_some_and(|r| r.starts_with("과정"))
                })
        })
    });
    if any(s, &["입학예정", "신입생", "신입학", "진학예정", "진학준비"]) {
        Some(IntakeStage::Entering)
    } else if declared_course || any(s, &["재학", "다니", "다녀", "과정중", "수학중"]) {
        Some(IntakeStage::Continuing)
    } else {
        None
    }
}

/// An ordinal belongs to a course only when the course names it.
/// Never borrow a year, a calendar semester or an eligibility threshold.
pub(crate) fn course_semester(s: &str) -> Option<u8> {
    let mut found = None;
    for (pos, _) in s.match_indices("학기") {
        let left = &s[..pos];
        let name = left.trim_end_matches(|c: char| c.is_ascii_digit());
        let digits = &left[name.len()..];
        if digits.is_empty() || digits.len() > 2 {
            continue;
        }
        let course = name.strip_suffix("과정").unwrap_or(name);
        if !["대학원", "학사", "학부", "석사", "박사", "통합"]
            .iter()
            .any(|d| course.ends_with(d))
        {
            continue;
        }
        let after = &s[pos + "학기".len()..];
        if ["이상", "이하", "부터", "까지", "이내"]
            .iter()
            .any(|bound| after.starts_with(bound))
        {
            continue;
        }
        let n = digits.parse::<u8>().ok()?;
        if !(1..=12).contains(&n) || found.is_some_and(|other| n != other) {
            return None;
        }
        found = Some(n);
    }
    found
}

/// General exclusion parsing removes the waived requirement along with
/// "without". Keep this single *constraint* from the original request.
/// It does not imply the applicant has consented to an action.
pub(crate) fn without_nomination(text: &str) -> bool {
    let s = compact(text);
    any(&s, &["신청", "접수", "지원", "장학"])
        && any(
            &s,
            &["추천없이", "추천서없이", "선발없이", "학교를거치지않고"],
        )
}

pub(crate) fn search_scope(positive: &str, original: &str) -> Option<SearchAudience> {
    let mut scope = audience(positive);
    if without_nomination(original) {
        scope.get_or_insert_with(Default::default).direct_only = true;
    }
    scope
}

/// Derive from the affirmative part of the user's own words. Never take a
/// degree or a permission from a model plan.
pub(crate) fn audience(positive: &str) -> Option<SearchAudience> {
    let s = compact(positive);
    let level = level(&s);
    // Form the constraint from a subject and a filing verb. "본인인증",
    // "개인정보" and "직접 수령" carry no application constraint.
    let direct_only = ["개인", "본인", "직접", "바로"].iter().any(|actor| {
        s.split(actor).skip(1).any(|tail| {
            let tail = tail.strip_prefix(['이', '가', '별']).unwrap_or(tail);
            let tail = tail.strip_prefix("직접").unwrap_or(tail);
            let tail = tail.strip_prefix("온라인").unwrap_or(tail);
            ["신청", "접수", "지원"].iter().any(|v| tail.starts_with(v))
        })
    });
    let semester = level.and_then(|_| course_semester(&s));
    let intake = stage(&s).or_else(|| semester.filter(|&n| n > 1).map(|_| IntakeStage::Continuing));
    let award = any(
        &s,
        &["장학", "학업장려금", "연구장려금", "학비지원", "등록금지원"],
    );
    if level.is_none() && !direct_only && !(award && intake.is_some()) {
        return None;
    }
    Some(SearchAudience {
        level,
        intake,
        semester,
        direct_only,
        awards_only: award
            && !any(
                &s,
                &[
                    "혜택도",
                    "혜택이랑",
                    "장학금이나",
                    "장학금또는",
                    "장학금말고",
                ],
            ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_terms_and_minimums_never_become_student_facts() {
        for course in ["학부", "석사과정", "박사", "석박사 통합과정"] {
            for n in 1..=12 {
                let statement = format!("지금 {course} {n}학기야");
                assert_eq!(audience(&statement).unwrap().semester, Some(n));
                for other in [
                    format!("{course} 장학금 {n}학기"),
                    format!("2027년 {n}학기 {course} 장학금"),
                    format!("{course} {n}학기 이상"),
                ] {
                    assert_eq!(audience(&other).unwrap().semester, None, "{other}");
                }
            }
        }
    }

    #[test]
    fn a_subject_is_neither_a_service_name_nor_a_prior_degree() {
        assert!(audience("대학생 할인").is_none());
        assert!(audience("학부모 재취업 지원").is_none());
        assert!(audience("본인인증이 필요한 개인 정보 안내").is_none());
        assert!(audience("박사후 연구자").is_none());
        assert_eq!(
            audience("석사 학위 소지한 박사과정 재학생").unwrap().level,
            Some(StudyLevel::Doctoral)
        );
        assert!(!audience("대학원생 근로장려금").unwrap().awards_only);
        assert!(
            audience("본인이 온라인 접수할 수 있는 장학금")
                .unwrap()
                .direct_only
        );
    }
}
