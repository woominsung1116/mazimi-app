//! Korea Student Aid Foundation school & year codes arrive in lists with
//! or without separators. Consume the *entire* list. Never impose a hard
//! school constraint from the first recognisable prefix.
use crate::agent::{IntakeStage, StudyLevel};

fn list<T>(text: &str, read: impl Fn(&str) -> Option<(T, &str)>) -> Option<Vec<T>> {
    let raw = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>();
    let mut rest = raw.trim_matches([',', '·', 'ㆍ', ';', '/']);
    let mut result = Vec::new();
    while !rest.is_empty() {
        let (item, tail) = read(rest)?;
        if tail.len() >= rest.len() {
            return None;
        }
        rest = tail.trim_start_matches([',', '·', 'ㆍ', ';', '/']);
        result.push(item);
    }
    (!result.is_empty()).then_some(result)
}

/// Only names the current school-type vocabulary can represent. In
/// particular, unclassified schools and "제한없음" invalidate a restrictive
/// list, even alongside a known prefix.
pub fn school_types(text: &str) -> Option<Vec<&'static str>> {
    list(text, |rest| {
        for (token, code) in [
            ("전문대학원", "graduate"),
            ("일반대학원", "graduate"),
            ("특수대학원", "graduate"),
            ("대학원", "graduate"),
            ("4년제(5~6년제포함)", "university"),
            ("4년제", "university"),
            ("전문대(2~3년제)", "college"),
            ("전문대학", "college"),
            ("전문대", "college"),
        ] {
            if let Some(tail) = rest.strip_prefix(token) {
                return Some((code, tail));
            }
        }
        None
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grade {
    pub level: StudyLevel,
    pub stage: Option<IntakeStage>,
    semester: Option<Semester>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Semester {
    Only(u8),
    From(u8),
}

impl Grade {
    /// Each grade is one alternative. A stage or semester on a doctoral
    /// row cannot satisfy a requirement on a master's row.
    pub fn admits(
        &self,
        level: StudyLevel,
        stage: Option<IntakeStage>,
        semester: Option<u8>,
    ) -> bool {
        if self.level != level
            && !(level == StudyLevel::Graduate && self.level.school_type() == "graduate")
        {
            return false;
        }
        if self.stage.zip(stage).is_some_and(|(a, b)| a != b) {
            return false;
        }
        match self.semester.zip(semester) {
            Some((Semester::Only(expected), n)) => n == expected,
            Some((Semester::From(minimum), n)) => n >= minimum,
            None => true,
        }
    }
}

fn one_grade(rest: &str) -> Option<(Grade, &str)> {
    use IntakeStage::*;
    use StudyLevel::*;
    for (prefix, level) in [
        ("석박사통합", Integrated),
        ("석박통합", Integrated),
        ("석·박사통합", Integrated),
        ("석사", Masters),
        ("박사", Doctoral),
        ("대학", Undergraduate),
    ] {
        let Some(tail) = rest.strip_prefix(prefix) else {
            continue;
        };
        if let Some(tail) = tail.strip_prefix("신입생") {
            return Some((
                Grade {
                    level,
                    stage: Some(Entering),
                    semester: Some(Semester::Only(1)),
                },
                tail.strip_prefix("(1학기)").unwrap_or(tail),
            ));
        }
        if level != Undergraduate {
            if let Some(tail) = tail.strip_prefix("과정") {
                return Some((
                    Grade {
                        level,
                        stage: None,
                        semester: None,
                    },
                    tail,
                ));
            }
        }
        let digits = tail.trim_start_matches(|c: char| c.is_ascii_digit());
        let n = tail[..tail.len() - digits.len()].parse::<u8>().ok()?;
        if !(1..=12).contains(&n) {
            return None;
        }
        let tail = digits.strip_prefix("학기")?;
        // A semester number describes study after enrolment. Only a
        // named new intake explicitly admits prospective students.
        let stage = (n > 1).then_some(Continuing);
        let (semester, rest) = match tail.strip_prefix("이상") {
            Some(rest) => (Semester::From(n), rest),
            None => (Semester::Only(n), tail),
        };
        return Some((
            Grade {
                level,
                stage,
                semester: Some(semester),
            },
            rest,
        ));
    }
    None
}

pub fn grades(text: &str) -> Option<Vec<Grade>> {
    list(text, one_grade)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delimiters_and_order_cannot_drop_a_group() {
        let tokens = [
            "4년제(5~6년제 포함)",
            "일반대학원",
            "전문대(2~3년제)",
            "전문대학원",
        ];
        let years = [
            "대학신입생",
            "대학8학기 이상",
            "박사과정",
            "석사신입생(1학기)",
            "석사2학기이상",
        ];
        for sep in ["", ",", ", ", " · ", "/"] {
            let schools = school_types(&tokens.join(sep)).unwrap();
            assert_eq!(schools, ["university", "graduate", "college", "graduate"]);
            let parsed = grades(&years.join(sep)).unwrap();
            assert_eq!(parsed.len(), years.len());
            assert_eq!(parsed[2].level, StudyLevel::Doctoral);
            assert_eq!(parsed[4].stage, Some(IntakeStage::Continuing));
            assert_eq!(parsed[3].stage, Some(IntakeStage::Entering));
        }
    }
    #[test]
    fn each_semester_range_is_attached_to_its_degree() {
        use StudyLevel::*;
        let rules = grades("박사신입생석사2학기석사4학기이상대학3학기").unwrap();
        for n in 1..=12 {
            for (level, ok) in [
                (Undergraduate, n == 3),
                (Masters, n == 2 || n >= 4),
                (Doctoral, n == 1),
                (Integrated, false),
                (Graduate, n != 3),
            ] {
                assert_eq!(rules.iter().any(|r| r.admits(level, None, Some(n))), ok);
            }
        }
    }
    #[test]
    fn partial_recognition_never_turns_into_a_restriction() {
        for suffix in [
            "원격대학",
            "기술대학원격대학",
            "미확인",
            "제한없음",
            "(주의)",
        ] {
            assert!(school_types(&format!("4년제{suffix}")).is_none());
            assert!(grades(&format!("석사과정{suffix}")).is_none());
        }
        assert!(grades("대학13학기").is_none());
        assert!(grades("대학원신입생").is_none());
    }
}
