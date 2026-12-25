//! The last look at a sorted notice before people see it. It knows the
//! notice's own text and the finished lines, and nothing of how they were
//! sorted: it shares no rule with [`crate::notice_rules`], so a mistake there
//! is not repeated here. What is a list and what is under what it reads
//! from the source as [`crate::notice_pieces`] cuts it. If the lines could mislead where the notice does not,
//! the whole notice keeps the form it had.
use crate::notice_pieces::{split_fields, Piece};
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
re!(ONE_OF, r"어느 ?하나|중 ?하나|택 ?1|택일|(1|한) ?가지 ?이상");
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

// Halves of a line that let in: "…농가 우선 지원, …농가 제외".
re!(
    LETS_IN,
    r"(우선 ?(지원|선정|선발)|한함)(함|됨|합니다|됩니다)?$"
);
// "사실혼 부부 지원 가능", not "참여 제한 가능".
re!(OPEN_TO, r"(지원|신청|참여|이용|사용) ?가능(함|합니다)?$");

// What a condition is called, as opposed to a group or a part of the benefit.
// "…대상" is a group: "성인병 검진 대상: 40세 이상".
re!(
    CONDITION,
    r"(조건|자격|요건|기준|소득|재산|자산|연령|나이|거주|거주지|주소|주소지|기간|기한|학력|취업|성적|주택|병역|경력|매출|업력|신분|근로|재직|사항|시점|지역|국적|상태|면적|보증금|규모|신고|형태)$"
);
re!(LEADING_NAME, r"^[(\[<]([^()\[\]<>]{1,24})[)\]>]\s*\S");
re!(
    NUMBERS,
    r"\d+|첫째|둘째|셋째|넷째|다섯째|이상|이하|미만|초과|만 |[~∼～,]"
);
re!(CASE, r"(경우|때)$");
// "참여 제한요건 : 34세 이하인 자" says who may take part, or who may not.
re!(LIMIT_TITLE, r"제한 ?(요건|조건|기준|자격)$");

re!(
    MEETS,
    r"((이하|이상|미만|이내)(인|의|에 해당하는)? ?(자|사람)|거주자|거주하는 ?(자|사람)|해당자|해당하는 ?(자|사람))$"
);

// A heading over limits on applying: "신청제한", "선정기준(지원 제외)".
re!(
    LIMITS_HEAD,
    r"(^|[(\[]|(^|[\s(\[])(중복 ?)?(신청|지원|참여|선정|지급|이용|가입|수혜|수급) ?)(제한|제외|불가) ?(대상자?|사유|기준|사항|조건|요건)?\s*[)\]]?$"
);
// "다른 법령에 따라 지원금을 받은 경우", "유사 급여를 받고 있는 자".
re!(
    RECEIVED,
    r"(금|금액|급여|수당|연금|지원|보조|혜택|융자|대출|감면|비)(을|를)? ?(이미 |기 ?|중복 ?|중복하여 |별도로 )?(지급|지원)? ?(받은|받는|받고|받았|수령|수급|수혜)"
);
re!(NEVER, r"않|없|아니|아닌|못");

// A title of a section, which says no more than a label does.
re!(
    SECTION,
    r"^(지원|신청|참여|선정|선발|지급|이용|가입|모집|자격|대상|자|요건|조건|기준|제한|제외|불가|사유|필수|기본|세부|추가|사항|내용|우선|순위|가점|우대|및|관련|안내|공통|주요|[\s·/,])+$"
);
re!(
    TO_COME,
    r"\s*(은|는)?\s*(다음|아래)(과|와)? ?(같(습니다|음|다)|각 ?호.*)?[. ]*$"
);
re!(NUMBERED, r"^[\W\d]*[.)]?\s*");
re!(
    OUT_SECTION,
    r"제외|불가|(참여|지원|신청|자격) ?제한|제한 ?(사유|대상)"
);
re!(FIRST_SECTION, r"우선|우대|가점");
// "인공와우* 치료재료": a word explained below. "제외업종*" is the list below.
re!(MARKED_WORD, r"[가-힣]\*.*\S");
re!(ANNOUNCES, r"다음|아래");

// What a limit on income is a limit of.
re!(
    INCOME,
    r"소득|수입|연봉|급여|임금|분위|보험료|수급|차상위|재산|자산|매출"
);

const TARGET: &str = "지원 대상";
const REQUIRED: &str = "필수 조건";
const EXCLUDED: &str = "제외 대상";
const ALSO: &str = "공고의 추가 조건";
const FIRST: &str = "우선 선발·가산점";
const LABELS: [&str; 5] = [TARGET, REQUIRED, EXCLUDED, FIRST, ALSO];
/// The source field whose name says what its amounts are.
const INCOME_FIELD: &str = "소득 기준";
/// Written as one running line and cut at its dots, so never a list.
const TERMS_FIELD: &str = "이용 조건";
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
    /// Members of one list stand partly as eligible, partly as required.
    Split,
    /// Cases or brackets of which each is enough stand among the requirements.
    Cases,
    /// A line under one of several groups is shown without its group.
    Orphan,
    /// What may be meant as a requirement stands among the excluded.
    UnclearTitle,
    /// Amounts from the income field stand as a requirement of no name.
    NoMeasure,
    /// Money already received, under limits on applying, stands as asked for.
    Received,
    /// One line stands twice in a block: what told the two apart is gone.
    Repeated,
    /// A line is shown without the group, part or limit it is under.
    LostParent,
    /// An exclusion from one named entry of a list reads as one from all.
    Between,
    /// Entries of one list stand partly as eligible, partly as neither.
    Divided,
}

impl Reason {
    pub const ALL: [Self; 16] = [
        Self::OnlyExcluded,
        Self::NobodyEligible,
        Self::BothSides,
        Self::Alternatives,
        Self::Admission,
        Self::Unpaid,
        Self::Split,
        Self::Cases,
        Self::Orphan,
        Self::UnclearTitle,
        Self::NoMeasure,
        Self::Received,
        Self::Repeated,
        Self::LostParent,
        Self::Between,
        Self::Divided,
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

/// "…농가 우선 지원, …농가 제외": the two halves side by side.
fn halves(text: &str) -> bool {
    let inner = text.strip_prefix('(').and_then(|t| t.strip_suffix(')'));
    let text = BRACKETS.replace_all(inner.unwrap_or(text), "");
    let ends = |end: &Regex| {
        text.split([',', ';', '/'])
            .any(|half| end.is_match(&bare(half)))
    };
    ends(&LETS_IN) && ends(&ENDS_OUT)
}

/// The label a section title stands for, if it is no more than a title:
/// `Some(None)` for "신청자격" or "지원내용", which limit nothing.
fn section(text: &str) -> Option<Option<&'static str>> {
    let text = NUMBERED.replace(text, "");
    let text = bare(&TO_COME.replace(&text, ""));
    let text = text.trim_matches([' ', ':', '<', '>', '[', ']', '(', ')', '.']);
    if text.chars().count() > 20 || !(text.is_empty() || SECTION.is_match(text)) {
        None
    } else if OUT_SECTION.is_match(text) {
        Some(Some(EXCLUDED))
    } else {
        Some(FIRST_SECTION.is_match(text).then_some(FIRST))
    }
}

/// The lists of the source, and where each of their lines is shown.
struct Lists {
    pieces: Vec<Piece>,
    parent: Vec<Option<usize>>,
    /// The rows of each piece, if they are all under one label.
    shown: Vec<Vec<usize>>,
}

impl Lists {
    fn new(source: &[(&'static str, &str)], rows: &[Row]) -> Self {
        let pieces = split_fields(source.iter().copied());
        let parent = (0..pieces.len())
            .map(|at| {
                (0..at)
                    .rev()
                    .take_while(|up| pieces[*up].field == pieces[at].field)
                    .find(|up| pieces[*up].depth < pieces[at].depth)
            })
            .collect();
        let keys: Vec<String> = rows.iter().map(|row| letters(row.text)).collect();
        let shown = pieces
            .iter()
            .map(|piece| {
                let key = letters(&piece.text);
                let at: Vec<usize> = (0..rows.len()).filter(|at| keys[*at] == key).collect();
                let one = at.iter().all(|k| rows[*k].label == rows[at[0]].label);
                if one {
                    at
                } else {
                    Vec::new()
                }
            })
            .collect();
        Self {
            pieces,
            parent,
            shown,
        }
    }

    /// The label a piece is shown under, unless it is a note.
    fn label(&self, rows: &[Row], at: usize) -> Option<&'static str> {
        let row = &rows[*self.shown[at].first()?];
        (!row.note).then_some(row.label)
    }

    /// The other members of the list `at` is in.
    fn siblings(&self, at: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.pieces.len()).filter(move |k| {
            *k != at
                && self.pieces[*k].field == self.pieces[at].field
                && self.pieces[*k].depth == self.pieces[at].depth
                && self.parent[*k] == self.parent[at]
        })
    }

    /// The label a piece is shown under, as a line or as a note. A text that
    /// stands under two labels is missing from neither.
    fn stands(&self, rows: &[Row], at: usize) -> Option<&'static str> {
        Some(rows[*self.shown[at].first()?].label)
    }

    fn is_leaf(&self, at: usize) -> bool {
        !self.parent.contains(&Some(at))
    }

    /// Whether a piece is shown away from something above it that says for
    /// whom, or of what, it is.
    fn lost_parent(&self, rows: &[Row], at: usize) -> bool {
        let Some(label) = self.stands(rows, at) else {
            return false;
        };
        let mut up = self.parent[at];
        while let Some(over) = up {
            let text = &self.pieces[over].text;
            let key = letters(text);
            let under_it = self.shown[at].iter().any(|row| {
                parents(rows, *row).iter().any(|k| {
                    let shown = letters(rows[*k].text);
                    !shown.is_empty() && key.starts_with(&shown)
                })
            });
            let explains = self.parent[at] == Some(over) && MARKED_WORD.is_match(text);
            if under_it || explains {
                return false;
            }
            let title = section(text);
            let carried = title.is_some_and(|says| says.is_none_or(|says| says == label));
            // With one group there is nothing to mix up.
            let limits = matches!(self.stands(rows, over), Some(EXCLUDED | FIRST))
                || matches!(title, Some(Some(_)));
            let beside = self.siblings(over).any(|k| {
                !matches!(self.stands(rows, k), Some(EXCLUDED | FIRST))
                    && section(&self.pieces[k].text).is_none()
            });
            if !carried && (limits || beside) {
                return true;
            }
            up = self.parent[over];
        }
        false
    }

    /// Whether an entry of a list of the eligible is shown as neither
    /// eligible nor required.
    fn divided(&self, rows: &[Row], at: usize) -> bool {
        let piece = &self.pieces[at];
        if self.stands(rows, at) != Some(ALSO) || piece.field == TERMS_FIELD {
            return false;
        }
        // "지원내용" over lines of its own opens another section.
        if !self.is_leaf(at) && section(&piece.text).is_some() {
            return false;
        }
        let eligible: Vec<usize> = self
            .siblings(at)
            .filter(|k| self.stands(rows, *k) == Some(TARGET))
            .collect();
        // "다음의 입주자 자격을 만족하는 자에게 공급": over the groups after it.
        let announces = self.is_leaf(at)
            && ANNOUNCES.is_match(&piece.text)
            && eligible.len() > 1
            && eligible.iter().all(|k| *k > at && !self.is_leaf(*k));
        !eligible.is_empty() && !announces
    }

    fn ups(&self, at: usize) -> impl Iterator<Item = &str> {
        std::iter::successors(self.parent[at], |up| self.parent[*up])
            .map(|up| self.pieces[up].text.as_str())
    }

    /// "취업성공수당: …" or "(철분제) …"; empty without a name.
    fn name(&self, at: usize) -> String {
        let text = &self.pieces[at].text;
        let named = match NAME.find(text) {
            Some(colon) if text[..colon.start()].chars().count() <= 24 => &text[..colon.start()],
            _ => LEADING_NAME
                .captures(text)
                .map_or("", |name| name.get(1).unwrap().as_str()),
        };
        bare(named)
    }

    fn find(&self, reason: Reason, rows: &[Row]) -> Option<usize> {
        let is = |at: usize, label| self.label(rows, at) == Some(label);
        let one_is_enough = |at: usize| !self.ups(at).any(|up| ALL.is_match(up));
        (0..self.pieces.len()).find(|at| {
            let at = *at;
            match reason {
                Reason::Split => {
                    let named = |k: usize| CONDITION.is_match(&self.name(k));
                    if !is(at, REQUIRED) || !one_is_enough(at) {
                        return false;
                    }
                    // "소득기준: …" holds for the whole list, unless one line is enough.
                    let for_all = named(at) && !self.ups(at).any(|up| ONE_OF.is_match(up));
                    let groups = self.siblings(at).filter(|k| is(*k, TARGET)).count();
                    // One group and its conditions, one of them named.
                    let joint =
                        groups == 1 && self.siblings(at).any(|k| is(k, REQUIRED) && named(k));
                    // "취업애로청년: …" once as who may apply, once as asked of all.
                    let part = self.name(at);
                    let twice = !part.is_empty()
                        && !named(at)
                        && (0..self.pieces.len()).any(|k| is(k, TARGET) && self.name(k) == part);
                    // "(연령기준) …" beside "(사회적특성) …" under one heading.
                    let bracketed = |k: usize| LEADING_NAME.is_match(&self.pieces[k].text);
                    let kinds = self.parent[at].is_some()
                        && bracketed(at)
                        && self.siblings(at).any(|k| is(k, TARGET) && bracketed(k));
                    twice || kinds || (groups > 0 && !for_all && !joint)
                }
                Reason::Cases => {
                    let text = |k: usize| self.pieces[k].text.as_str();
                    let case = |k: usize| is(k, REQUIRED) && CASE.is_match(&bare(text(k)));
                    // "만 6~12세" beside "만 13~18세".
                    let measure = |k: usize| letters(&NUMBERS.replace_all(text(k), ""));
                    let bracket = |k: usize| {
                        is(k, REQUIRED) && NUMBERS.is_match(text(k)) && measure(k) == measure(at)
                    };
                    is(at, REQUIRED)
                        && one_is_enough(at)
                        && self
                            .siblings(at)
                            .any(|k| (case(at) && case(k)) || bracket(k))
                }
                Reason::Orphan => {
                    let Some(up) = self.parent[at] else {
                        return false;
                    };
                    let (Some(own), Some(group)) = (self.label(rows, at), self.label(rows, up))
                    else {
                        return false;
                    };
                    let key = letters(&self.pieces[up].text);
                    let under_it = |row: &usize| {
                        parents(rows, *row).iter().any(|k| {
                            let shown = letters(rows[*k].text);
                            !shown.is_empty() && key.starts_with(&shown)
                        })
                    };
                    // What stands under the last label claims nothing.
                    own != group
                        && own != ALSO
                        && self.siblings(up).any(|k| is(k, group))
                        && !self.shown[at].iter().all(under_it)
                }
                Reason::LostParent => self.lost_parent(rows, at),
                Reason::Between => {
                    let entry = |k: usize| {
                        self.stands(rows, k) == Some(TARGET)
                            && NAME.is_match(&self.pieces[k].text)
                            && self.siblings(at).any(|other| other == k)
                    };
                    self.stands(rows, at) == Some(EXCLUDED)
                        && !NAME.is_match(&self.pieces[at].text)
                        && at > 0
                        && at + 1 < self.pieces.len()
                        && entry(at - 1)
                        && entry(at + 1)
                }
                Reason::Divided => self.divided(rows, at),
                Reason::NoMeasure => {
                    let piece = &self.pieces[at];
                    is(at, REQUIRED)
                        && piece.field == INCOME_FIELD
                        && piece.text.contains(|c: char| c.is_ascii_digit())
                        && !INCOME.is_match(&piece.text)
                }
                Reason::Received => {
                    let piece = &self.pieces[at];
                    let limits = EXCLUDING_FIELDS.contains(&piece.field)
                        || self.ups(at).any(|up| {
                            let up = up.trim_end_matches([' ', ':', '：']);
                            up.chars().count() <= 24 && LIMITS_HEAD.is_match(up)
                        });
                    (is(at, REQUIRED) || is(at, TARGET))
                        && limits
                        && RECEIVED.is_match(&piece.text)
                        && !NEVER.is_match(&piece.text)
                }
                _ => {
                    let text = self.pieces[at].text.as_str();
                    let mut titles = self.ups(at).chain([text]).map(|up| bare(name(up)));
                    // "제외대상", then "65세 이상인 자": left out, or let in?
                    let says = NAME.splitn(text, 2).last().unwrap_or(text);
                    let meets = MEETS.is_match(&bare(says)) && !TAKES_OUT.is_match(says);
                    is(at, EXCLUDED) && (meets || titles.any(|title| LIMIT_TITLE.is_match(&title)))
                }
            }
        })
    }
}

/// The first reason to keep the old form of a notice, if any: `source` is its
/// condition texts with the names of their fields, `lines` the new form.
pub fn keeps_old(source: &[(&'static str, &str)], lines: &[String]) -> Option<(Reason, String)> {
    let rows = rows(lines);
    let lists = Lists::new(source, &rows);
    Reason::ALL
        .into_iter()
        .find_map(|reason| breaks(reason, source, &rows, &lists).map(|text| (reason, text)))
}

/// The line that breaks one rule.
fn breaks(reason: Reason, source: &[(&str, &str)], rows: &[Row], lists: &Lists) -> Option<String> {
    let under = |label: &'static str| (0..rows.len()).filter(move |at| rows[*at].label == label);
    let row = |at: usize| rows[at].text;
    let at = match reason {
        Reason::OnlyExcluded => under(EXCLUDED).find(|at| {
            let text = row(*at);
            let over = rows
                .get(at + 1)
                .is_some_and(|next| next.label == EXCLUDED && next.depth > rows[*at].depth);
            if over && rows[*at].depth == 0 && OPEN_TO.is_match(&bare(text)) {
                return true;
            }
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
        Reason::BothSides => under(EXCLUDED).find(|at| both_sides(row(*at)) || halves(row(*at))),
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
        Reason::Repeated => (0..rows.len()).find(|at| {
            let top = |k: usize| rows[k].depth == 0 && !rows[k].note;
            top(*at) && under(rows[*at].label).any(|k| k < *at && top(k) && row(k) == row(*at))
        }),
        Reason::Split
        | Reason::Cases
        | Reason::Orphan
        | Reason::UnclearTitle
        | Reason::NoMeasure
        | Reason::Received
        | Reason::LostParent
        | Reason::Between
        | Reason::Divided => {
            return lists
                .find(reason, rows)
                .map(|at| lists.pieces[at].text.clone());
        }
    };
    at.map(|at| row(at).to_owned())
}
