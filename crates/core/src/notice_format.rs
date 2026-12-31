//! One condition format for every notice. A model (or an admin) only says
//! which slot each numbered piece of [`crate::notice_pieces`] belongs to;
//! this module checks that answer against the notice and writes the lines
//! people read, all of them in the notice's own words.
//!
//! Display only: nothing here decides eligibility, recommendation or status.
use crate::notice_pieces::Piece;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{collections::HashSet, sync::LazyLock};

/// Bump when the meaning of a stored sorting changes: older ones are not
/// read any more and every notice is sorted again.
pub const SCHEMA_VERSION: i32 = 1;
/// `notice_formats.provider` of a sorting an admin wrote.
pub const ADMIN: &str = "admin";

/// Where a piece goes, in the order the groups are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Slot {
    Target,
    Required,
    Excluded,
    Preferred,
    /// Claims nothing about the piece.
    Other,
    /// Names or introduces the pieces after it and is no condition itself.
    Heading,
}

impl Slot {
    pub const ALL: [Self; 6] = [
        Self::Target,
        Self::Required,
        Self::Excluded,
        Self::Preferred,
        Self::Other,
        Self::Heading,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Target => "지원 대상",
            Self::Required => "필수 조건",
            Self::Excluded => "제외 대상",
            Self::Preferred => "우선 선발·가산점",
            Self::Other => "공고의 추가 조건",
            Self::Heading => "제목",
        }
    }

    /// What a model answers for it.
    pub fn letter(self) -> &'static str {
        match self {
            Self::Target => "T",
            Self::Required => "R",
            Self::Excluded => "X",
            Self::Preferred => "B",
            Self::Other => "N",
            Self::Heading => "H",
        }
    }
}

/// The place of piece `n` (1-based).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sorted {
    pub n: usize,
    pub slot: Slot,
}

/// Why an answer is not used. The text is stored as the failure reason and
/// told to the model when it is asked again; it never quotes the notice or
/// the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Reject {
    #[error("not in the answer format")]
    Format,
    #[error("piece {0} is missing")]
    Missing(usize),
    #[error("piece {0} is there twice")]
    Doubled(usize),
    #[error("there is no piece {0}")]
    Invented(usize),
    #[error("the notice's own words contradict the sorting")]
    Contradicted,
    #[error("no piece was sorted")]
    Unsorted,
}

/// The JSON schema a model's answer for `pieces` pieces is constrained to:
/// every number once, one letter each.
pub fn answer_schema(pieces: usize) -> Value {
    let letters: Vec<&str> = Slot::ALL.iter().map(|slot| slot.letter()).collect();
    let numbers: Vec<String> = (1..=pieces).map(|n| n.to_string()).collect();
    let properties: Map<String, Value> = numbers
        .iter()
        .map(|n| (n.clone(), json!({"type": "string", "enum": letters})))
        .collect();
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": numbers,
        "properties": properties,
    })
}

/// A model's answer, `{"1": "T", …}`.
pub fn read_answer(answer: &Value) -> Result<Vec<Sorted>, Reject> {
    let answer = answer.as_object().ok_or(Reject::Format)?;
    let mut sorted = Vec::with_capacity(answer.len());
    for (n, letter) in answer {
        let slot = Slot::ALL
            .into_iter()
            .find(|slot| Some(slot.letter()) == letter.as_str())
            .ok_or(Reject::Format)?;
        let n = n.parse().map_err(|_| Reject::Format)?;
        sorted.push(Sorted { n, slot });
    }
    Ok(sorted)
}

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}
re!(EXCEPTION, r"^\(?(단|다만),");
re!(PARENTHESES, r"\([^()]*\)|\[[^\[\]]*\]");
// How a statement ends that only takes away, only prefers, or only admits.
re!(
    ENDS_EXCLUDED,
    r"(?x)((신청|참여|지원|수혜|수급|대출|가입|이용|선정)\ ?(불가(능)?|제한)|제외(됩니다|됨|함|한다|합니다)?|금지)$"
);
re!(
    ENDS_PREFERRED,
    r"(우대|가점|가산점|우선(순위)?)( ?(등|합산|적용|부여|선발|선정|지원|제공|배정))*$"
);
re!(
    ENDS_ADMITTED,
    r"((신청|참여|지원|가입|이용|대출)(이|은)? ?가능|포함)(합니다|함)?$"
);
// Without one of these words, in the piece or in what it is under, nothing
// says that the piece excludes or prefers anybody.
re!(
    MAY_EXCLUDE,
    r"제외|불가|제한|금지|중복|배제|취소|아닌|아님|아닙|않|없|못|미해당|결격"
);
re!(MAY_PREFER, r"우선|우대|가점|가산|순위|배점|순서|먼저");
// What a heading says about the pieces under it.
re!(NAMES_EXCLUDED, r"제외|불가|제한|배제|금지|결격|수 ?없");
// "연령 제한: 만 40세 이상" names a requirement.
re!(
    NO_LIMIT,
    r"제한 ?없|(지역|연령|나이|소득|거주지?|학력) ?제한"
);
re!(NAMES_PREFERRED, r"우선|우대|가점|가산|순위");
re!(NAMES_REQUIRED, r"요건|충족|만족|자격");
// A heading that says no more than the group's own label.
re!(
    PLAIN,
    r"^[\W\d]*(?:(?:기본|세부|지원|신청|선정|선발|이용|사업|참여|입주|대상자?|자격|요건|조건|기준|제외자?|제한|사유|불가|중복수혜|중복|우선|우대|가점|다음과?|아래의?|같습니다|중|하나에|해당하는|경우|요건을|모두|충족|만족하는|사람|및|은|는|의|을|를|에|각|호|[\s:.,()<>〔〕\[\]·\d]+)\s*)+$"
);
// What such a heading must not lose: whether all or any one is asked for.
re!(HOW_MANY, r"모두|어느|하나|각각");
// An exception or a contrast after the main statement.
re!(TURNS, r"[\s,.(]+(단,|다만[\s,])");
re!(CONTRASTS, r"(하며|이며|으며|으나|지만|하되|되며|이나),? ");
re!(DENIED, r"제외|불가|제한|금지|배제|않|아니|없|못");
re!(TAG, r"^\(([^()]{1,16})\)\s*");
re!(NAME, r"^([^:()]{2,16}?) ?: ?\S");

// "전액을 면제한다", "결제한 금액": a verb in 제하다, not a limit.
re!(EXEMPTS, r"(면|공|결|해|삭|억|통|규|복|배|구|강)제한");

/// The words of a text, without those that only seem to be there because two
/// others meet: 보증금|지급 holds no 금지.
pub(crate) fn words(text: &str) -> String {
    [
        ("금지급", "금 지급"),
        ("불가피", "부득이"),
        ("평가점", "평가 점"),
        // The discount for the elderly, no preference among applicants.
        ("경로우대", "경로 우 대"),
        ("국가산", "국가 산"),
        ("추가산", "추가 산"),
        ("공제외", "공제 외"),
        ("무제한", "한도 없음"),
    ]
    .iter()
    .fold(
        EXEMPTS.replace_all(text, "${1}제 한").into_owned(),
        |text, (joined, apart)| text.replace(joined, apart),
    )
}

/// A text without what stands in brackets, unless that is all of it.
pub(crate) fn unbracketed(text: &str) -> String {
    let inside = title(text);
    let once = PARENTHESES.replace_all(inside, "");
    let bare = PARENTHESES.replace_all(&once, "");
    let bare = bare.trim_end_matches(['.', '*', ' ', ':']).trim_start();
    words(if bare.is_empty() { inside } else { bare })
}

/// The main statement without brackets, closing marks and what a notice adds
/// as an exception: "농가를 대상으로 하며 미참여 농가는 제외" says whom it is for.
pub(crate) fn main_clause(text: &str) -> String {
    let once = PARENTHESES.replace_all(text, "");
    let text = words(&PARENTHESES.replace_all(&once, ""));
    let turn = TURNS.find(&text).filter(|turn| {
        let before = &text[..turn.start()];
        before.chars().filter(|c| c.is_alphanumeric()).count() > 1
    });
    let contrast = || {
        CONTRASTS.find(&text).filter(|contrast| {
            !DENIED.is_match(&text[..contrast.start()]) && DENIED.is_match(&text[contrast.end()..])
        })
    };
    let end = match turn.or_else(contrast) {
        Some(found) => found.start(),
        None => text.len(),
    };
    text[..end]
        .trim_end_matches(['.', '*', ' ', ','])
        .to_owned()
}

/// A heading's remark in brackets does not decide what the heading says.
pub(crate) fn names_excluded(heading: &str) -> bool {
    let heading = unbracketed(heading);
    NAMES_EXCLUDED.is_match(&heading) && !NO_LIMIT.is_match(&heading)
}

/// A heading that adds nothing to the label of the group it is in.
fn silent(heading: &str) -> bool {
    PLAIN.is_match(heading) && !says_how_many(heading) && !heading.contains("중복")
}

/// Whether a heading asks for all, or for any one, of what it is over.
pub(crate) fn says_how_many(heading: &str) -> bool {
    HOW_MANY.is_match(heading)
}

/// Lets somebody in again: alone under the exclusions it would say the
/// opposite of the notice.
fn lets_in(text: &str) -> bool {
    ENDS_ADMITTED.is_match(&main_clause(text))
}

/// Every piece exactly once, in reading order.
fn placed(pieces: &[Piece], answer: Vec<Sorted>) -> Result<Vec<Sorted>, Reject> {
    let mut places: Vec<Option<Sorted>> = vec![None; pieces.len()];
    for sorted in answer {
        let n = sorted.n;
        let place = n
            .checked_sub(1)
            .and_then(|at| places.get_mut(at))
            .ok_or(Reject::Invented(n))?;
        if place.replace(sorted).is_some() {
            return Err(Reject::Doubled(n));
        }
    }
    let placed = places.into_iter().enumerate();
    placed
        .map(|(at, place)| place.ok_or(Reject::Missing(at + 1)))
        .collect()
}

/// For every piece the headings it is under, outermost first. A heading holds
/// what follows it in its field until a heading or a piece not deeper than
/// what it started with.
pub(crate) fn headings(pieces: &[Piece], heading: &dyn Fn(usize) -> bool) -> Vec<Vec<usize>> {
    let mut over: Vec<Vec<usize>> = vec![Vec::new(); pieces.len()];
    for at in (0..pieces.len()).filter(|at| heading(*at)) {
        let mut first: Option<u8> = None;
        for next in at + 1..pieces.len() {
            let depth = pieces[next].depth;
            if pieces[next].field != pieces[at].field
                // "우선선발 기준은 다음과 같습니다." "(경제적 수준)" are one above the other.
                || (heading(next) && depth <= pieces[at].depth && next > at + 1)
                || first.is_some_and(|first| depth < first)
            {
                break;
            }
            first.get_or_insert(depth);
            over[next].push(at);
        }
    }
    over
}

/// The piece `at` is set under in the notice.
pub(crate) fn above(pieces: &[Piece], at: usize) -> Option<usize> {
    (0..at)
        .rev()
        .take_while(|above| pieces[*above].field == pieces[at].field)
        // An exception is about the line before it, not over the list after it.
        .filter(|above| !EXCEPTION.is_match(&pieces[*above].text) || pieces[at].note)
        .find(|above| pieces[*above].depth < pieces[at].depth)
}

/// A sorting an admin wrote: complete and well-formed. The admin read the
/// notice, so its words are not held against it.
pub fn check_admin(pieces: &[Piece], sorting: &Value) -> Result<Vec<Sorted>, Reject> {
    let sorting = serde_json::from_value(sorting.clone()).map_err(|_| Reject::Format)?;
    placed(pieces, sorting)
}

/// A model's sorting: every piece exactly once and nothing the notice's own
/// words contradict. A single contradicted piece goes to the neutral slot; an
/// answer that is mostly wrong is not used at all.
pub fn check(pieces: &[Piece], sorting: Vec<Sorted>) -> Result<Vec<Sorted>, Reject> {
    let mut sorted = placed(pieces, sorting)?;
    for (piece, place) in pieces.iter().zip(&mut sorted) {
        let text = &piece.text;
        if matches!(place.slot, Slot::Target | Slot::Required)
            && PLAIN.is_match(text)
            && !names_excluded(text)
            && !NAMES_PREFERRED.is_match(text)
        {
            place.slot = Slot::Heading;
        }
    }
    let over = headings(pieces, &|at| sorted[at].slot == Slot::Heading);
    let contradicted: Vec<usize> = (0..pieces.len())
        .filter(|at| {
            let main = main_clause(&pieces[*at].text);
            // The piece with everything the notice puts it under.
            let context = || {
                let mut text = format!("{} {}", pieces[*at].field, words(&pieces[*at].text));
                let mut next = above(pieces, *at);
                while let Some(at) = next {
                    text.push_str(&words(&pieces[at].text));
                    next = above(pieces, at);
                }
                for heading in &over[*at] {
                    text.push_str(&words(&pieces[*heading].text));
                }
                text
            };
            let under_exclusion = || {
                over[*at].last().is_some_and(|heading| {
                    names_excluded(&pieces[*heading].text) && !ENDS_ADMITTED.is_match(&main)
                })
            };
            match sorted[*at].slot {
                Slot::Target | Slot::Required => {
                    ENDS_EXCLUDED.is_match(&main)
                        || ENDS_PREFERRED.is_match(&main)
                        || under_exclusion()
                }
                Slot::Excluded => {
                    ENDS_PREFERRED.is_match(&main)
                        || (lets_in(&pieces[*at].text)
                            && above(pieces, *at)
                                .is_none_or(|up| sorted[up].slot != Slot::Excluded))
                        || !MAY_EXCLUDE.is_match(&context())
                }
                Slot::Preferred => {
                    ENDS_EXCLUDED.is_match(&main) || !MAY_PREFER.is_match(&context())
                }
                Slot::Other | Slot::Heading => false,
            }
        })
        .collect();
    if contradicted.len() > 1 && contradicted.len() * 2 > pieces.len() {
        return Err(Reject::Contradicted);
    }
    for at in contradicted {
        sorted[at].slot = Slot::Other;
    }
    if sorted
        .iter()
        .all(|place| matches!(place.slot, Slot::Other | Slot::Heading))
    {
        return Err(Reject::Unsorted);
    }
    Ok(sorted)
}

/// A heading without the brackets around the whole of it.
pub(crate) fn title(text: &str) -> &str {
    let mut text = text.trim().trim_end_matches([' ', ':']);
    for (open, close) in [
        ('(', ')'),
        ('<', '>'),
        ('[', ']'),
        ('〔', '〕'),
        ('《', '》'),
        ('【', '】'),
    ] {
        let Some(inner) = text.strip_prefix(open).and_then(|t| t.strip_suffix(close)) else {
            continue;
        };
        let mut depth = 0i32;
        let closes_early = inner.chars().any(|c| {
            depth += i32::from(c == open) - i32::from(c == close);
            depth < 0
        });
        if !closes_early {
            text = inner.trim();
        }
    }
    text
}

/// A heading goes along only into a group it says nothing false about.
pub(crate) fn fits(heading: &str, slot: Slot) -> bool {
    if names_excluded(heading) {
        slot == Slot::Excluded
    } else if NAMES_PREFERRED.is_match(heading) {
        matches!(slot, Slot::Preferred | Slot::Other)
    } else if NAMES_REQUIRED.is_match(heading) {
        matches!(slot, Slot::Target | Slot::Required | Slot::Other)
    } else {
        true
    }
}

/// Whether a heading would be shown with none of the pieces it is over.
pub(crate) fn parted(heading: &str, under: impl Iterator<Item = Slot>) -> bool {
    let mut under = under.peekable();
    let text = title(heading);
    under.peek().is_some()
        && !silent(heading)
        && !text.contains(':')
        && !under.any(|slot| fits(text, slot))
}

/// "대상자", "지원기준": a title that adds nothing to a group's label.
pub(crate) fn says_no_more_than_a_label(text: &str) -> bool {
    PLAIN.is_match(text)
}

/// A heading that stands over nothing.
fn alone(text: &str) -> String {
    match title(text) {
        whole if whole == text.trim() => tidy(whole),
        inside => inside.to_owned(),
    }
}

/// "(소득기준) 중위소득 …" reads "소득기준: 중위소득 …".
fn tidy(text: &str) -> String {
    let text = text.trim_end_matches([',', ' ']);
    match TAG.captures(text) {
        Some(tag) if tag[0].len() < text.len() => {
            format!("{}: {}", &tag[1], &text[tag[0].len()..])
        }
        _ => text.to_owned(),
    }
}

/// One shown line: how deep, and the text with its mark.
struct Row {
    depth: usize,
    note: bool,
    text: String,
}

/// The groups people read: one text per slot, its label first; a single piece
/// without a name of its own follows the label, others are a list under it. Pieces keep the notice's
/// order, so an order of preference stays as written. Every piece is shown,
/// except a heading that says no more than the group's own label.
pub fn render(pieces: &[Piece], sorted: &[Sorted]) -> Vec<String> {
    let over = headings(pieces, &|at| sorted[at].slot == Slot::Heading);
    let slot = |at: usize| sorted[at].slot;
    let named = |at: usize| !silent(&pieces[at].text);
    // Requirements under several headings of the notice stay under them, in
    // one group with whom they are for.
    let holding: HashSet<usize> = (0..pieces.len())
        .filter(|at| matches!(slot(*at), Slot::Target | Slot::Required))
        .flat_map(|at| over[at].iter().copied())
        .filter(|heading| named(*heading))
        .collect();
    let merged = holding.len() >= 2;
    let mut shown: HashSet<usize> = HashSet::new();
    let mut groups = Vec::new();
    for group in Slot::ALL {
        if group == Slot::Heading || (group == Slot::Required && merged) {
            continue;
        }
        let same = |at: usize| {
            slot(at) == group || (merged && group == Slot::Target && slot(at) == Slot::Required)
        };
        // A heading no group could take along is still the notice's word.
        let will_show = |heading: usize| {
            shown.contains(&heading)
                || (fits(title(&pieces[heading].text), group)
                    && (heading..pieces.len()).any(|at| same(at) && over[at].contains(&heading)))
        };
        let taken: Vec<usize> = (0..pieces.len())
            .filter(|at| {
                same(*at)
                    || (group == Slot::Other
                        && slot(*at) == Slot::Heading
                        && named(*at)
                        && !will_show(*at))
            })
            .collect();
        let mut rows: Vec<Row> = Vec::new();
        // What the last row is under, itself last.
        let mut path: Vec<(usize, String)> = Vec::new();
        for at in taken {
            let mut chain: Vec<(usize, String)> = Vec::new();
            for heading in over[at].iter().copied().filter(|h| named(*h)) {
                let text = title(&pieces[heading].text);
                let text = if fits(text, group) {
                    shown.insert(heading);
                    text
                } else {
                    // "신청자격 : 다음 요건을 …" keeps only its name.
                    match text.split_once(':') {
                        Some((name, rest)) if NAMES_REQUIRED.is_match(rest) => name.trim(),
                        _ => continue,
                    }
                };
                if !text.is_empty() && chain.iter().all(|(_, t)| t != text) {
                    chain.push((heading, text.to_owned()));
                }
            }
            // "자산기준 : …" over "영구임대주택" and its lines: a statement with a
            // name of its own heads the headings under it, where it is shown.
            let on = chain
                .first()
                .and_then(|(heading, _)| above(pieces, *heading))
                .filter(|line| {
                    NAME.captures(&pieces[*line].text)
                        .is_some_and(|name| !PLAIN.is_match(name[1].trim()))
                })
                .and_then(|line| path.iter().position(|(k, _)| *k == line));
            if let Some(level) = on {
                chain.splice(0..0, path[..=level].iter().cloned());
            }
            let up = above(pieces, at)
                .filter(|up| !(*up..at).any(|between| slot(between) == Slot::Heading));
            if let Some(up) = up {
                if let Some(level) = path.iter().position(|(k, _)| *k == up).filter(|_| same(up)) {
                    chain = path[..=level].to_vec();
                } else if let Some(name) = NAME.captures(&pieces[up].text) {
                    // Its line went to another group: only that line's name.
                    let name = name[1].trim();
                    if !same(up)
                        && fits(name, group)
                        && !PLAIN.is_match(name)
                        && chain.iter().all(|(_, t)| t != name)
                    {
                        chain.push((up, name.to_owned()));
                    }
                }
            }
            let kept = path
                .iter()
                .zip(&chain)
                .take_while(|(a, b)| a.0 == b.0)
                .count();
            for (depth, (_, text)) in chain.iter().enumerate().skip(kept) {
                rows.push(Row {
                    depth,
                    note: false,
                    text: text.clone(),
                });
            }
            rows.push(Row {
                depth: chain.len(),
                note: (pieces[at].note || (group == Slot::Excluded && lets_in(&pieces[at].text)))
                    && chain.last().map(|(k, _)| *k) == up
                    && up.is_some(),
                text: if slot(at) == Slot::Heading {
                    alone(&pieces[at].text)
                } else {
                    tidy(&pieces[at].text)
                },
            });
            chain.push((at, String::new()));
            path = chain;
        }
        groups.push((group, rows));
    }
    groups
        .into_iter()
        .filter_map(|(group, rows)| match rows.as_slice() {
            [] => None,
            [only] if !NAME.is_match(&only.text) => {
                Some(format!("{}: {}", group.label(), only.text))
            }
            rows => Some(
                std::iter::once(group.label().to_owned())
                    .chain(rows.iter().map(|row| {
                        let depth = row.depth.min(3);
                        let mark = match (row.note, depth) {
                            (true, _) => "※",
                            (_, 0) => "·",
                            _ => "-",
                        };
                        format!("{}{mark} {}", "  ".repeat(depth), row.text)
                    }))
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
        })
        .collect()
}

/// [`render`], but only when every statement of the notice is there once and
/// in its own words; else the caller keeps the form it had.
pub fn lines(pieces: &[Piece], sorted: &[Sorted]) -> Option<Vec<String>> {
    let lines = render(pieces, sorted);
    verify(pieces, sorted, &lines).ok().map(|()| lines)
}

/// Compares the written lines with the notice, knowing nothing of how they
/// were made.
pub fn verify(pieces: &[Piece], sorted: &[Sorted], lines: &[String]) -> Result<(), &'static str> {
    let mut rows: Vec<&str> = Vec::new();
    for line in lines {
        let label = Slot::ALL
            .iter()
            .find_map(|slot| line.strip_prefix(slot.label()));
        let text = label.ok_or("a group has no label")?;
        match text.strip_prefix(": ") {
            Some(only) => rows.push(only),
            None => rows.extend(
                text.split('\n')
                    .skip(1)
                    .map(|row| row.trim_start().trim_start_matches(['·', '-', '※']))
                    .map(|row| row.strip_prefix(' ').unwrap_or(row)),
            ),
        }
    }
    for (piece, place) in pieces.iter().zip(sorted) {
        let heading = place.slot == Slot::Heading;
        let text = if heading {
            title(&piece.text).to_owned()
        } else {
            tidy(&piece.text)
        };
        let found = rows
            .iter()
            .position(|row| *row == text || (heading && *row == alone(&piece.text)));
        match found {
            // A heading may stand in several groups.
            Some(_) if heading => {}
            Some(at) => {
                rows.swap_remove(at);
            }
            None if heading && silent(&piece.text) => {}
            None => return Err("a statement is missing"),
        }
    }
    // What is left are names of headings and of the line a piece was under.
    let named = |row: &&str| {
        pieces
            .iter()
            .zip(sorted)
            .any(|(piece, _)| title(&piece.text).starts_with(*row) && !row.is_empty())
    };
    if rows.iter().all(named) {
        Ok(())
    } else {
        Err("a line is not the notice's")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(depth: u8, field: &'static str, text: &str) -> Piece {
        Piece {
            field,
            number: String::new(),
            text: text.into(),
            depth,
            note: false,
        }
    }

    fn notice() -> Vec<Piece> {
        vec![
            piece(0, "지원 대상", "관내 거주 청년"),
            piece(1, "지원 대상", "(소득기준) 중위소득 150% 이하"),
            piece(0, "선정 기준", "우선 선발"),
            piece(1, "선정 기준", "1순위 기초생활수급자"),
            piece(1, "선정 기준", "2순위 차상위계층"),
            piece(0, "선정 기준", "타 지자체 수혜자는 신청 불가"),
        ]
    }

    fn ask(pieces: &[Piece], letters: &str) -> Result<Vec<Sorted>, Reject> {
        let answer: Map<String, Value> = letters
            .chars()
            .enumerate()
            .map(|(at, c)| ((at + 1).to_string(), json!(c.to_string())))
            .collect();
        check(pieces, read_answer(&Value::Object(answer))?)
    }

    fn slots(pieces: &[Piece], letters: &str) -> String {
        let sorted = ask(pieces, letters).unwrap();
        sorted.iter().map(|place| place.slot.letter()).collect()
    }

    #[test]
    fn a_sorted_notice_reads_in_one_format_with_its_own_words() {
        let sorted = ask(&notice(), "TRHBBX").unwrap();
        assert_eq!(
            render(&notice(), &sorted),
            [
                "지원 대상: 관내 거주 청년",
                "필수 조건\n· 소득기준: 중위소득 150% 이하",
                "제외 대상: 타 지자체 수혜자는 신청 불가",
                "우선 선발·가산점\n· 1순위 기초생활수급자\n· 2순위 차상위계층",
            ]
        );
    }

    #[test]
    fn missing_doubled_and_invented_pieces_are_refused() {
        let mut rows =
            read_answer(&json!({"1": "T", "2": "R", "3": "H", "4": "B", "5": "B"})).unwrap();
        assert_eq!(check(&notice(), rows.clone()), Err(Reject::Missing(6)));
        rows.push(Sorted {
            n: 3,
            slot: Slot::Target,
        });
        assert_eq!(check(&notice(), rows), Err(Reject::Doubled(3)));
        for n in [0, 7, usize::MAX] {
            let answer = json!({ n.to_string(): "T" });
            let read = read_answer(&answer).unwrap();
            assert_eq!(check(&notice(), read), Err(Reject::Invented(n)));
        }
    }

    #[test]
    fn anything_but_the_answer_format_is_refused() {
        for bad in [
            json!(null),
            json!(["T"]),
            json!({"1": "eligible"}),
            json!({"1": null}),
            json!({"-1": "T"}),
            json!({"summary": "모두 신청 가능"}),
            json!({"1": {"slot": "T", "text": "전액 지원"}}),
        ] {
            assert_eq!(read_answer(&bad), Err(Reject::Format), "{bad}");
        }
    }

    #[test]
    fn a_piece_its_own_words_contradict_becomes_neutral() {
        for (letters, checked) in [
            ("TRHBBR", "TRHBBN"),
            ("TRHBBB", "TRHBBN"),
            ("XRHBBX", "NRHBBX"),
            ("TBHBBX", "TNHBBX"),
        ] {
            assert_eq!(slots(&notice(), letters), checked);
        }
        // Where the field says so, a bare name is an exclusion.
        assert_eq!(slots(&[piece(0, "참여 제한", "기존 수혜자")], "X"), "X");
        // What the notice lists under an exclusion is not a requirement.
        let listed = [
            piece(0, "지원 대상", "관내 청년"),
            piece(0, "지원 대상", "지원 제외"),
            piece(1, "지원 대상", "주택 소유자"),
        ];
        assert_eq!(slots(&listed, "THR"), "THN");
    }

    /// "지원기준" alone states nothing: shown as a requirement it would be an
    /// empty one.
    #[test]
    fn a_bare_title_is_a_heading_whatever_the_model_says() {
        let titled = [
            piece(0, "지원 대상", "지원기준"),
            piece(1, "지원 대상", "관내 청년"),
            piece(0, "지원 대상", "중복 지원 제한"),
        ];
        for (letters, checked) in [("RTX", "HTX"), ("TTX", "HTX"), ("HTR", "HTN")] {
            assert_eq!(slots(&titled, letters), checked);
        }
    }

    /// What a notice's text made the model answer cannot turn requirements
    /// into exclusions.
    #[test]
    fn an_answer_that_is_mostly_contradicted_or_says_nothing_is_refused() {
        let plain = [
            piece(0, "지원 대상", "관내 청년"),
            piece(0, "지원 대상", "미취업자"),
            piece(0, "지원 대상", "중위소득 150% 이하"),
        ];
        assert_eq!(ask(&plain, "XXX"), Err(Reject::Contradicted));
        assert_eq!(ask(&plain, "NNN"), Err(Reject::Unsorted));
        assert_eq!(ask(&plain, "HHH"), Err(Reject::Unsorted));
    }

    #[test]
    fn an_admin_may_place_a_piece_against_its_words_but_not_lose_one() {
        let mut rows: Vec<Value> = (1..=6)
            .map(|n| json!({"n": n, "slot": "required"}))
            .collect();
        let sorted = check_admin(&notice(), &json!(rows)).unwrap();
        assert_eq!(sorted[5].slot, Slot::Required);
        rows.pop();
        assert_eq!(
            check_admin(&notice(), &json!(rows)),
            Err(Reject::Missing(6))
        );
    }

    /// However a notice is sorted, each of its statements is shown, and only
    /// headings that repeat the label are left out.
    #[test]
    fn no_sorting_loses_a_statement_of_the_notice() {
        let pieces = notice();
        for code in 0..6usize.pow(6) {
            let sorted: Vec<Sorted> = (0..6)
                .map(|at| Sorted {
                    n: at + 1,
                    slot: Slot::ALL[code / 6usize.pow(at as u32) % 6],
                })
                .collect();
            let shown = render(&pieces, &sorted).join("\n");
            for (at, piece) in pieces.iter().enumerate() {
                let text = tidy(&piece.text);
                let plain = sorted[at].slot == Slot::Heading && PLAIN.is_match(&piece.text);
                assert!(plain || shown.contains(&text), "{sorted:?}\n{shown}");
            }
        }
    }

    #[test]
    fn the_schema_allows_every_number_once_and_the_known_letters() {
        let schema = answer_schema(2);
        assert_eq!(schema["required"], json!(["1", "2"]));
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(
            schema["properties"]["2"]["enum"],
            json!(["T", "R", "X", "B", "N", "H"])
        );
    }
}
