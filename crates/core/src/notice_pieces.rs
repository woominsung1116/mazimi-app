//! The condition text of a notice cut into numbered pieces, the same in the
//! worker (which has them sorted) and in the API (which shows them). Pure:
//! only the programme's source, type and collected payloads decide. The words
//! of a piece are never changed; list symbols become its depth.
use crate::models::Program;
use regex::{Captures, Regex};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, sync::LazyLock};

/// One statement of the notice, in its own words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    /// What the source calls the text the piece is from.
    pub field: &'static str,
    /// The notice's own number ("①", "1."); empty for a list symbol.
    pub number: String,
    pub text: String,
    /// 0 = top; a piece is under the nearest earlier piece of less depth.
    pub depth: u8,
    /// A remark or exception ("※ …", "단, …").
    pub note: bool,
}

/// Longest source text that is read; a notice with a longer one has no pieces.
const MAX_FIELD_BYTES: usize = 24_000;

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}
re!(
    ENUMERATOR,
    r"^(?:\d{1,2}[.)]\s|-\d{1,2}[.)]\s|\(\d{1,2}\)\s|[가나다라마바사아자차카타파하][.)]\s)"
);
re!(NUMERIC_ENTITY, r"&#(\d{2,6});");
re!(TYPE_NUMBER, r"^\d+유형\s*[:)]");
re!(NEXT_CIRCLED, r"^\s*[,~]\s*[①-⑳]");
re!(CIRCLED_COMMA, r"[①-⑳]\s*,$");
re!(LOST_BREAK, r"^- [가-힣(「‘']");
re!(LOST_BREAK_NAMED, r"^- \([가-힣 ]{2,12}(?:기준|요건)\)");
// "<지원제외자>": brackets around nothing but the name of a group.
re!(
    GROUP_TITLE,
    r"^[<《\[〔【(]\s*(?:(?:지원|신청|참여|선정|선발|이용|대상자?|제외자?|자격|기준|요건|조건|사유|제한|불가|우선|우대)\s*)+[>》\]〕】)]"
);
re!(
    POINTER,
    r"^지원 ?대상(자)?(의 내용을|과|와)? ?(참고|동일)[^,]{0,14}$"
);

/// Symbols that start a new piece even in the middle of a line.
const INLINE: &str = "▢▫○●◦❍◯▪■□◆◇◈▣▶►▷▸▹❖※";
/// Symbols a line may start with.
const LEADING: &str = "▢▫＊○●◦•❍◯◎▪■□◆◇◈▣▶►▷▸▹‣⁃❖-–—·∙∘※*⁎\u{fe0e}\u{fe0f}★☆✓✔➢→⇒ㅇ․ㆍ◉";
const HANGUL_NUMBERS: &str = "가나다라마바사아자차카타파하";

fn circled(c: char) -> bool {
    ('①'..='⑳').contains(&c)
}

fn hangul(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// Bytes of the list symbol or enumerator `s` starts with.
fn mark_len(s: &str) -> Option<usize> {
    let mut chars = s.chars();
    let first = chars.next()?;
    let next = chars.next();
    let symbol = circled(first)
        || ('\u{e000}'..='\u{f8ff}').contains(&first)
        || (matches!(first, 'o' | 'O' | 'ㅁ' | 'º') && next.is_some_and(char::is_whitespace))
        || (LEADING.contains(first)
            && !(matches!(first, '-' | '*' | '–') && next.is_some_and(|c| c.is_ascii_digit())));
    if symbol {
        return Some(first.len_utf8());
    }
    let end = ENUMERATOR.find(s)?.end();
    // "26. 1. 1." is a date.
    let rest = s[end..].trim_start();
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let date = first.is_ascii_digit() && digits > 0 && rest[digits..].starts_with('.');
    (!date).then_some(end)
}

fn marked(s: &str) -> bool {
    let s = s.trim_start();
    mark_len(s).is_some() || TYPE_NUMBER.is_match(s)
}

/// Nothing but list symbols: what follows is the text they are for.
fn marked_only(s: &str) -> bool {
    strip_marks(s).1.is_empty()
}

fn group_title(s: &str) -> bool {
    let s = s.trim();
    GROUP_TITLE
        .find(s)
        .is_some_and(|found| found.end() == s.len())
}

/// The marks in front of a text, and the text with single spaces.
fn strip_marks(s: &str) -> (&str, String) {
    let whole = s.trim_start();
    let mut rest = whole;
    while let Some(len) = mark_len(rest) {
        rest = rest[len..].trim_start();
    }
    let marks = whole[..whole.len() - rest.len()].trim();
    (marks, rest.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// A hyphen stuck to the word before it and followed by a space is a line
/// break the source lost.
fn restore_breaks(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut before: Option<char> = None;
    for (at, c) in text.char_indices() {
        let lost = c == '-'
            && before.is_some_and(|b| {
                ((hangul(b) || matches!(b, ')' | ']' | '’')) && LOST_BREAK.is_match(&text[at..]))
                    || (b.is_whitespace() && LOST_BREAK_NAMED.is_match(&text[at..]))
            });
        if lost {
            out.push('\n');
        }
        out.push(c);
        before = Some(c);
    }
    out
}

/// A line cut before every symbol inside it.
fn cut_line(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (at, c) in line.char_indices() {
        if at == start {
            continue;
        }
        let before = line[start..at].trim_end();
        // "… 유지한 자 [지원제외] 농업경영체를 …"
        let title = matches!(c, '<' | '《' | '[' | '〔' | '【')
            && before.len() < at - start
            && !marked_only(before)
            && GROUP_TITLE.is_match(&line[at..]);
        if !(INLINE.contains(c) || circled(c) || title) {
            continue;
        }
        // "(①, ②)", "①,②", "①~③" name other pieces.
        let reference = circled(c)
            && (CIRCLED_COMMA.is_match(before)
                || before.ends_with('~')
                || NEXT_CIRCLED.is_match(&line[at + c.len_utf8()..]));
        if before.is_empty() || before.ends_with(['(', '[', '<']) || reference {
            continue;
        }
        parts.push(&line[start..at]);
        start = at;
    }
    parts.push(&line[start..]);
    parts
}

/// The sentences of a text with single spaces, never cut inside brackets.
fn sentences(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let (mut last, mut second_last) = (None, None);
    for (at, c) in text.char_indices() {
        let next = text[at + c.len_utf8()..].chars().next();
        let ends = c == ' '
            && match last {
                Some('.') => second_last.is_some_and(hangul) && next != Some('('),
                Some('!' | '?') => next.is_some_and(hangul),
                _ => false,
            };
        if ends {
            let part = &text[start..at];
            let count = |c: char| part.matches(c).count();
            if count('(') <= count(')') && count('「') <= count('」') {
                parts.push(part);
                start = at + 1;
            }
        }
        second_last = last;
        last = Some(c);
    }
    parts.push(&text[start..]);
    parts
}

fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The HTML entities collected notices carry ("&lsquo;청년도전지원사업&rsquo;").
fn decode_entities(text: &str) -> String {
    const ENTITIES: &[(&str, &str)] = &[
        ("&lsquo;", "‘"),
        ("&rsquo;", "’"),
        ("&ldquo;", "“"),
        ("&rdquo;", "”"),
        ("&middot;", "·"),
        ("&bull;", "•"),
        ("&nbsp;", " "),
        ("&quot;", "\""),
        ("&#39;", "'"),
        ("&apos;", "'"),
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&amp;", "&"),
    ];
    ENTITIES
        .iter()
        .fold(text.to_owned(), |t, (entity, c)| t.replace(entity, c))
}

fn unescape(text: &str) -> String {
    let text = NUMERIC_ENTITY.replace_all(text, |found: &Captures| {
        let c = found[1].parse().ok().and_then(char::from_u32);
        c.map_or_else(|| found[0].to_owned(), String::from)
    });
    let text = [
        ("&sim;", "~"),
        ("&rarr;", "→"),
        ("&rArr;", "⇒"),
        ("&hellip;", "…"),
    ]
    .iter()
    .fold(text.into_owned(), |text, (entity, c)| {
        text.replace(entity, c)
    });
    decode_entities(&text)
}

/// The items of one text: lines and symbols, with wrapped lines joined, and
/// how far each is set in.
fn items(text: &str) -> Vec<(String, usize)> {
    let text = restore_breaks(&text.replace("\r\n", "\n").replace('\r', "\n"));
    let mut raw: Vec<(&str, bool, usize)> = Vec::new();
    for line in text.split('\n') {
        let indent = line.chars().take_while(|c| c.is_whitespace()).count();
        for (at, part) in cut_line(line).into_iter().enumerate() {
            raw.push((part, at > 0 || indent > 0, indent));
        }
    }
    let any_mark = raw.iter().any(|(part, ..)| marked(part));
    let mut items: Vec<(String, usize)> = Vec::new();
    for (part, set_in, indent) in raw {
        if part.trim().is_empty() {
            continue;
        }
        match items.last_mut() {
            Some((last, _))
                if !marked(part)
                    && !group_title(part)
                    && ((any_mark && set_in) || last.trim_end().ends_with(',')) =>
            {
                last.push(' ');
                last.push_str(part);
            }
            _ => items.push((part.to_owned(), indent)),
        }
    }
    items
}

/// The kind of list a mark belongs to: "1." and "2." are one list.
fn symbol(marks: &str) -> Option<char> {
    let mut chars = marks.chars();
    let first = chars.next()?;
    Some(match first {
        _ if circled(first) => '①',
        _ if first.is_ascii_digit() => '1',
        // "(1)" and "1)" are lists of their own.
        '(' if chars.next().is_some_and(|c| c.is_ascii_digit()) => '(',
        '⁎' | '＊' => '*',
        _ if HANGUL_NUMBERS.contains(first) => '가',
        _ => first,
    })
}

/// Adds the pieces of one field. `seen` holds what earlier fields said.
fn split_field(field: &'static str, text: &str, seen: &mut HashSet<String>, out: &mut Vec<Piece>) {
    let text = unescape(text);
    let text = text.trim_end().trim_start_matches(['\r', '\n']);
    // A text quoted whole is a leftover of the source's export.
    let text = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text);
    let items = items(text);
    let repeated = items
        .iter()
        .filter(|(item, _)| seen.contains(&letters(&strip_marks(item).1)))
        .count();
    // Some notices write one text in two fields.
    let twice = repeated * 2 > items.len();
    let mut here = HashSet::new();
    // The lists that are open: the symbol and how far it is set in.
    let mut open: Vec<(Option<char>, usize)> = Vec::new();
    for (item, indent) in &items {
        let (marks, text) = strip_marks(item);
        if text.is_empty() || says_nothing(&text) {
            continue;
        }
        let mut symbol = symbol(marks);
        // O, o and ㅇ typed for ○, unless set deeper than it.
        if matches!(symbol, Some('O' | 'o' | '○' | '◯'))
            || (symbol == Some('ㅇ') && open.iter().any(|(s, at)| *s == Some('○') && indent <= at))
        {
            symbol = Some('○');
        }
        let exception = ["단,", "(단,", "다만"].iter().any(|w| text.starts_with(w));
        let note = exception || matches!(symbol, Some('※' | '*'));
        let depth = if exception {
            // It goes on from the line before.
            open.len().min(3)
        } else if note {
            open.iter().filter(|(_, at)| at < indent).count().min(3)
        } else if *indent > 0 && marks.is_empty() && group_title(&text) {
            // It stands over the list that is set in as far as it is.
            let at = open.iter().position(|(_, at)| at >= indent);
            open.truncate(at.unwrap_or(open.len()).max(1));
            open.len()
        } else if let Some(at) = open.iter().position(|(s, _)| *s == symbol) {
            open.truncate(at + 1);
            open[at].1 = open[at].1.max(*indent);
            at
        } else {
            open.push((symbol, *indent));
            open.len() - 1
        };
        let parts: Vec<&str> = if field == TERMS {
            text.split(" · ").collect()
        } else {
            vec![&text]
        };
        let sentences = parts.into_iter().flat_map(sentences);
        for (at, sentence) in sentences.enumerate() {
            let sentence = sentence.trim();
            let key = letters(sentence);
            if sentence.is_empty()
                || POINTER.is_match(sentence)
                || (seen.contains(&key) && (twice || key.chars().count() > 8))
            {
                continue;
            }
            here.insert(key);
            let numbered = at == 0
                && marks.chars().any(|c| {
                    c.is_alphanumeric() && !matches!(c, 'o' | 'O' | 'ㅇ' | 'ㅁ' | 'º' | 'ㆍ')
                });
            out.push(Piece {
                field,
                number: if numbered {
                    marks.to_owned()
                } else {
                    String::new()
                },
                text: sentence.to_owned(),
                depth: u8::try_from(depth).unwrap_or(u8::MAX),
                note,
            });
        }
    }
    seen.extend(here);
}

/// The pieces of every condition text of `p`, in reading order.
pub fn split(p: &Program) -> Vec<Piece> {
    split_fields(texts(p).into_iter())
}

/// Every condition text of `p`, each under its source's name.
pub fn texts(p: &Program) -> Vec<(&'static str, &str)> {
    let conditions = p
        .normalized_payload
        .as_ref()
        .and_then(|v| v.get("conditions")?.as_str());
    let raw = p.raw_payload.as_ref();
    fields(&p.source_type, &p.program_type, conditions, raw)
}

/// The field of a text whose terms are separated by " · ".
const TERMS: &str = "이용 조건";

/// The condition texts of a collected record, each under its source's name.
pub fn fields<'a>(
    source_type: &str,
    program_type: &str,
    conditions: Option<&'a str>,
    raw: Option<&'a Value>,
) -> Vec<(&'static str, &'a str)> {
    let field = |path: &[&str]| {
        path.iter()
            .try_fold(raw?, |value, key| value.get(key))?
            .as_str()
    };
    let mut texts: Vec<(&'static str, Option<&str>)> = vec![("조건", conditions)];
    match source_type {
        // Editors string separate terms together with " · ".
        "corporate_official" => texts = vec![(TERMS, conditions)],
        "gov_benefits" => texts.extend([
            ("지원 대상", field(&["지원대상"])),
            ("선정 기준", field(&["선정기준"])),
        ]),
        "youth_center" => {
            texts = vec![
                ("추가 자격", field(&["addAplyQlfcCndCn"])),
                ("참여 제한", field(&["ptcpPrpTrgtCn"])),
                ("소득 기준", field(&["earnEtcCn"])),
            ]
        }
        "national_welfare" => texts.extend([
            ("지원 대상", field(&["detail", "tgtrDtlCn"])),
            ("선정 기준", field(&["detail", "slctCritCn"])),
        ]),
        "scholarship" if program_type == "scholarship" => texts.extend([
            ("특정자격", field(&["특정자격 상세내용"])),
            ("추천필요여부", field(&["추천필요여부 상세내용"])),
            ("자격제한", field(&["자격제한 상세내용"])),
            ("성적기준", field(&["성적기준 상세내용"])),
            ("소득기준", field(&["소득기준 상세내용"])),
            ("지역거주여부", field(&["지역거주여부 상세내용"])),
        ]),
        _ => {}
    }
    texts
        .into_iter()
        .filter_map(|(name, text)| Some((name, text?)))
        .collect()
}

/// The pieces of named texts, in reading order.
pub fn split_fields<'a>(texts: impl Iterator<Item = (&'static str, &'a str)>) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut seen = HashSet::new();
    for (field, text) in texts {
        // A part of a notice must not pass for the whole of it.
        if text.len() > MAX_FIELD_BYTES {
            return Vec::new();
        }
        split_field(field, text, &mut seen, &mut pieces);
    }
    pieces
}

fn says_nothing(text: &str) -> bool {
    matches!(
        letters(text).as_str(),
        "" | "해당없음"
            | "해당사항없음"
            | "없음"
            | "제한없음"
            | "무관"
            | "소득무관"
            | "폐지"
            | "미정"
            | "기타"
            | "null"
            | "기관확인필요"
            | "홈페이지참고"
            | "첨부파일참고"
            | "자세한사항은홈페이지참고"
            | "자세한사항은첨부파일또는홈페이지참고"
    )
}

/// Names these pieces: a sorting belongs to exactly one such text. Any
/// change of the notice, or of how it is cut, gives another hash.
pub fn content_hash(pieces: &[Piece]) -> String {
    let mut hasher = Sha256::new();
    for piece in pieces {
        for part in [piece.field, &piece.number, &piece.text] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part.as_bytes());
        }
        hasher.update([piece.depth, u8::from(piece.note)]);
    }
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut(text: &str) -> Vec<(u8, bool, String)> {
        split_fields([("지원 대상", text)].into_iter())
            .into_iter()
            .map(|p| {
                (
                    p.depth,
                    p.note,
                    format!("{} {}", p.number, p.text).trim().to_owned(),
                )
            })
            .collect()
    }

    fn piece(depth: u8, text: &str) -> (u8, bool, String) {
        (depth, false, text.into())
    }

    #[test]
    fn lists_keep_their_depth_numbers_and_remarks() {
        assert_eq!(
            cut("○ 청년\n - 관내 거주\n   이면서 미취업\n ※ 휴학생 포함\n○ 1. 소득 기준"),
            [
                piece(0, "청년"),
                piece(1, "관내 거주 이면서 미취업"),
                (1, true, "휴학생 포함".into()),
                piece(0, "○ 1. 소득 기준"),
            ]
        );
    }

    #[test]
    fn a_lost_line_break_is_restored_and_a_reference_is_no_list() {
        assert_eq!(
            cut("성적 70점 이상- (소득기준) 9구간 이하- 가족돌봄청년"),
            [
                piece(0, "성적 70점 이상"),
                piece(1, "(소득기준) 9구간 이하"),
                piece(1, "가족돌봄청년"),
            ]
        );
        assert_eq!(cut("①,② 중 하나에 해당하는 자").len(), 1);
        assert_eq!(
            cut("26. 1. 1. 이후 출생자"),
            [piece(0, "26. 1. 1. 이후 출생자")]
        );
    }

    #[test]
    fn entities_are_read_and_empty_statements_are_not_pieces() {
        assert_eq!(
            cut("&#9312; &lsquo;청년&rsquo; &amp; 가족&#9313; 학생"),
            [piece(0, "① ‘청년’ & 가족"), piece(0, "② 학생")]
        );
        assert!(cut("해당없음\n○\n - 제한없음").is_empty());
    }

    /// A part of a notice must not pass for the whole of it.
    #[test]
    fn a_notice_with_a_text_that_is_too_long_has_no_pieces() {
        let long = "가".repeat(MAX_FIELD_BYTES);
        let fields = [("지원 대상", "청년"), ("선정 기준", long.as_str())];
        assert!(split_fields(fields.into_iter()).is_empty());
    }

    #[test]
    fn a_text_written_in_two_fields_is_read_once() {
        let fields = [
            ("추가 자격", "○ 관내 청년\n○ 미취업"),
            ("참여 제한", "○ 관내 청년\n○ 미취업"),
        ];
        assert_eq!(split_fields(fields.into_iter()).len(), 2);
    }
}
