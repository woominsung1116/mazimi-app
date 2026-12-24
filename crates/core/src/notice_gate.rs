//! The last look at a sorted notice before people see it. It knows the
//! notice's own text and the finished lines, and nothing of how they were
//! sorted: it shares no rule with [`crate::notice_rules`], so a mistake there
//! is not repeated here. If the lines could mislead where the notice does not,
//! the whole notice keeps the form it had.
use regex::Regex;
use std::sync::LazyLock;

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}
// Any wording that takes somebody or something out.
re!(
    TAKES_OUT,
    r"제외|불가|제한|금지|않|아니|아님|아닌|안 ?됨|없|못|취소|중단|중지|정지|결격|배제|미지급|부지급|환수|탈락|반납|종료|이외|외의"
);
re!(
    PEOPLE,
    r"(자|인|생|청년|소년|아동|영유아|유아|층|가구|가정|부부|가족|세대|세대주|민|기업|업체|단체|사업장|사업주|근로자|여성|남성|학교|사람|분|산모|임산부|부모|본인|환자|유족|농가|어가|노인|어르신|시설|법인)( ?등)?$"
);
re!(BRACKETS, r"\([^()]*\)");
re!(NAME, r"\s?[:：](\s|$)");
re!(
    MARKS,
    r"^[\s○●◦ㅇ□■▢◇◆▶▷►※*\-–·•∙ㆍ⋅☞☐★☆￭▪①-⑳<\[(]*(\d+[.)]|[가-하][.)])?\s*"
);
re!(ALL, r"모두|동시|각 ?호의 요건");
re!(ONE_OF, r"어느 ?하나|중 ?하나|택 ?1|택일");
// "…중소기업으로 …은 제외"
re!(
    THEN,
    r"(으로|로서|로|이며|이고|인데|이되|지원하며|지원하되|가능하며|가능하나),? "
);
re!(BUT_OUT, r"(은|는) .{0,14}(제외|불가|제한|않)");
re!(ADMITS, r"(인정|포함|가능)(함|됨|합니다|됩니다)?$");
re!(
    LIMITS,
    r"만 |한하|한해|야 |야만|반드시|모두|필수|최대|이내|이상|이하|까지"
);
re!(
    OUT_TITLE,
    r"^(지원|신청|참여|선정|지급)? ?(제외|불가) ?(대상자?|사유|기준)?$|^\S{0,4} ?(미지급|부지급|(지급|지원) ?(중지|중단|정지)|환수)$"
);
re!(
    ENDS_OUT,
    r"(제외|불가|미지급|부지급|(지급|지원) ?(중지|중단|정지))(함|됨|합니다|됩니다)?$"
);
// The sentence has another half, which may well let somebody in.
re!(TWO_HALVES, r"단,|다만|며|되|고 |지만|대상이|경우 |[*:]");

const TARGET: &str = "지원 대상";
const REQUIRED: &str = "필수 조건";
const EXCLUDED: &str = "제외 대상";
const LABELS: [&str; 5] = [
    TARGET,
    REQUIRED,
    EXCLUDED,
    "우선 선발·가산점",
    "공고의 추가 조건",
];
/// Source fields that hold nothing but exclusions.
const EXCLUDING_FIELDS: [&str; 2] = ["참여 제한", "자격제한"];

/// Why a notice keeps its old form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    /// A line without excluding words stands among the excluded alone.
    OnlyExcluded,
    /// Somebody is excluded, and those who may apply are not shown as such.
    NobodyEligible,
    /// One sentence lets in and leaves out, and stands among the excluded.
    BothSides,
    /// Groups of which one is enough stand among the requirements.
    Alternatives,
    /// What the notice also accepts stands among the requirements.
    Admission,
    /// What gets nothing stands among those who may apply.
    Unpaid,
}

impl Reason {
    pub const ALL: [Self; 6] = [
        Self::OnlyExcluded,
        Self::NobodyEligible,
        Self::BothSides,
        Self::Alternatives,
        Self::Admission,
        Self::Unpaid,
    ];
}

/// One shown line under its label.
struct Row<'a> {
    label: &'static str,
    depth: usize,
    note: bool,
    text: &'a str,
}

fn rows(lines: &[String]) -> Vec<Row<'_>> {
    let mut rows = Vec::new();
    for group in lines {
        let Some(label) = LABELS.into_iter().find(|label| group.starts_with(label)) else {
            continue;
        };
        if let Some(text) = group[label.len()..].strip_prefix(": ") {
            rows.push(Row {
                label,
                depth: 0,
                note: false,
                text,
            });
            continue;
        }
        for line in group.lines().skip(1) {
            let text = line.trim_start();
            let depth = (line.len() - text.len()) / 2;
            let note = text.starts_with('※');
            rows.push(Row {
                label,
                depth,
                note,
                text: text.trim_start_matches(['·', '-', '※']).trim_start(),
            });
        }
    }
    rows
}

/// The lines `at` is under, nearest first.
fn parents(rows: &[Row], at: usize) -> Vec<usize> {
    let mut depth = rows[at].depth;
    (0..at)
        .rev()
        .take_while(|k| rows[*k].label == rows[at].label)
        .filter(|k| {
            let up = rows[*k].depth < depth;
            if up {
                depth = rows[*k].depth;
            }
            up
        })
        .collect()
}

fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn bare(text: &str) -> String {
    let text = BRACKETS.replace_all(text, "");
    text.trim_matches([' ', '.', ',', '*', '·']).to_owned()
}

/// The part before a colon, or all of it.
fn name(text: &str) -> &str {
    NAME.find(text)
        .map_or(text, |found| &text[..found.start()])
        .trim()
}

fn of_people(text: &str) -> bool {
    PEOPLE.is_match(&bare(text)) || PEOPLE.is_match(&bare(name(text)))
}

/// The field a shown line is from and the lines of the source before it.
fn found<'a>(source: &[(&'a str, &'a str)], text: &str) -> Option<(&'a str, Vec<&'a str>)> {
    let key = letters(text);
    if key.is_empty() {
        return None;
    }
    let lines = |body: &'a str| -> Vec<&'a str> {
        body.lines()
            .filter(|line| !line.trim().is_empty())
            .collect()
    };
    let starts = |line: &str| {
        let line = letters(&MARKS.replace(line, ""));
        line.starts_with(&key) || (line.chars().count() > 8 && key.starts_with(&line))
    };
    let place = |is: &dyn Fn(&str) -> bool| {
        source.iter().find_map(|(field, body)| {
            let lines = lines(body);
            let at = lines.iter().position(|line| is(line))?;
            Some((*field, lines[..at].to_vec()))
        })
    };
    place(&starts).or_else(|| place(&|line| letters(line).contains(&key)))
}

/// Whether the source has said nothing yet of exclusions where `text` stands.
fn before_any_exclusion(source: &[(&str, &str)], text: &str) -> bool {
    found(source, text).is_some_and(|(field, before)| {
        !EXCLUDING_FIELDS.contains(&field) && !before.iter().any(|line| TAKES_OUT.is_match(line))
    })
}

/// "…중소기업으로 공공기관은 제외": one sentence for who may apply and who not.
fn both_sides(text: &str) -> bool {
    let text = BRACKETS.replace_all(text, "");
    let both = THEN.find_iter(&text).any(|then| {
        PEOPLE.is_match(&text[..then.start()]) && BUT_OUT.is_match(&text[then.end()..])
    });
    both
}

/// The first reason to keep the old form of a notice, if any: `source` is its
/// condition texts with the names of their fields, `lines` the new form.
pub fn keeps_old(source: &[(&str, &str)], lines: &[String]) -> Option<(Reason, String)> {
    let rows = rows(lines);
    Reason::ALL
        .into_iter()
        .find_map(|reason| breaks(reason, source, &rows).map(|text| (reason, text)))
}

/// The line that breaks one rule.
fn breaks(reason: Reason, source: &[(&str, &str)], rows: &[Row]) -> Option<String> {
    let under = |label: &'static str| (0..rows.len()).filter(move |at| rows[*at].label == label);
    let row = |at: usize| rows[at].text;
    let at = match reason {
        Reason::OnlyExcluded => under(EXCLUDED).find(|at| {
            let text = row(*at);
            if rows[*at].note
                || TAKES_OUT.is_match(text)
                || parents(rows, *at)
                    .iter()
                    .any(|up| TAKES_OUT.is_match(row(*up)))
            {
                return false;
            }
            let elsewhere = || rows.iter().filter(|other| other.label != EXCLUDED);
            if elsewhere().any(|other| other.text == text) {
                return false;
            }
            // "차상위계층" over an exclusion, when "차상위계층: …" may apply.
            let over = rows
                .get(at + 1)
                .is_some_and(|next| next.label == EXCLUDED && next.depth > rows[*at].depth);
            let name_of_other =
                over && of_people(text) && elsewhere().any(|other| name(other.text) == text);
            name_of_other || before_any_exclusion(source, text)
        }),
        Reason::NobodyEligible => {
            let eligible = |at: &usize| {
                !rows[*at].note && !TAKES_OUT.is_match(row(*at)) && of_people(row(*at))
            };
            let hidden = under(EXCLUDED).next().is_some()
                && under(TARGET).next().is_none()
                && !under(REQUIRED).any(|at| eligible(&at));
            (0..rows.len()).find(|at| hidden && rows[*at].label != EXCLUDED && eligible(at))
        }
        Reason::BothSides => under(EXCLUDED).find(|at| both_sides(row(*at))),
        Reason::Alternatives => {
            let dropped = source
                .iter()
                .flat_map(|(_, body)| body.lines())
                .find(|line| {
                    let line = MARKS.replace(line, "");
                    line.chars().count() <= 60
                        && ONE_OF.is_match(&line)
                        && !rows
                            .iter()
                            .any(|row| letters(row.text).contains(&letters(&line)))
                });
            if let Some(line) = dropped {
                return Some(line.trim().to_owned());
            }
            under(REQUIRED).find(|at| {
                let ups = parents(rows, *at);
                let group = |k: usize| {
                    !rows[k].note
                        && rows[k].depth == rows[*at].depth
                        && PEOPLE.is_match(&bare(name(row(k))))
                };
                group(*at)
                    && !ups.iter().any(|up| ALL.is_match(row(*up)))
                    && under(REQUIRED).any(|k| k != *at && group(k) && parents(rows, k) == ups)
            })
        }
        Reason::Admission => under(REQUIRED).find(|at| {
            let text = bare(row(*at));
            !rows[*at].note && ADMITS.is_match(&text) && !LIMITS.is_match(&text)
        }),
        Reason::Unpaid => under(TARGET).chain(under(REQUIRED)).find(|at| {
            let text = bare(row(*at));
            if rows[*at].note {
                return false;
            }
            if TAKES_OUT.is_match(&text) {
                return ENDS_OUT.is_match(&text)
                    && !TWO_HALVES.is_match(&text)
                    && !both_sides(&text);
            }
            let title = found(source, row(*at)).and_then(|(_, before)| {
                before.into_iter().rev().find_map(|line| {
                    let line = MARKS.replace(line, "");
                    let line = line.trim_matches([' ', '>', ']', ')', ':']).to_owned();
                    (line.chars().count() <= 16).then_some(line)
                })
            });
            title.is_some_and(|title| OUT_TITLE.is_match(&title))
        }),
    };
    at.map(|at| row(at).to_owned())
}
