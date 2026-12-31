//! Display normalizer for collected text (v1 feedback F4.5, F5.6).
//!
//! Sources format summaries and conditions in many ways (`○`, `ㅇ`, `-`,
//! `①`, `1.`, wrapped lines, inline bullets). [`normalize`] turns one text
//! into clean items for display. It **adds no words and drops no content**:
//! it only removes leading list symbols and collapses whitespace. The stored
//! text is never changed.
//!
//! Rules, applied in order:
//! 0. Character codes (`&#9312;`, `&lsquo;`) become their characters, and
//!    characters that print nothing are dropped ([`readable`]).
//! 1. Line breaks (`\r\n`, `\r`, `\n`) split the text into lines, and an
//!    inline bullet (`○` and the like, `※`, `①`…`⑳`) in the middle of a line
//!    starts a new piece there.
//! 2. When any piece starts with a list symbol or an enumerator, pieces
//!    without one continue the item before them (a wrapped line). Without
//!    any symbol, every line is its own item.
//! 3. Each item loses its leading symbols and enumerators (`1.`, `1)`,
//!    `(1)`, `가.`, `가)`, when a space follows), and its whitespace
//!    collapses to single spaces. Items without a letter or a digit ("-+",
//!    ".") are dropped.
//! 4. A single item without symbols is split into sentences after `.`
//!    following a Hangul syllable ("…다.", "…함."), or after `!` / `?`,
//!    when whitespace follows. Dates and decimals ("26. 1. 1.", "1.5")
//!    never split.
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// The cleaned form of one text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisplayText {
    /// The items joined with `\n`; `None` when the text is absent or blank.
    pub display: Option<String>,
    /// The items; render them as bullets when there are several.
    pub lines: Vec<String>,
}

/// Symbols that start a new item even in the middle of a line, and so at its
/// start too. Word-joining marks (`·`, `-`, `‧`) are not among them.
const INLINE: &str = "○●◦❍◯▪■□◆◇◈▣▶►▷▸▹❖※";
/// Symbols that are a list symbol at the start of an item only.
const LEADING: &str = "•◎‣⁃-–—·∙*★☆✓✔➢→⇒ㅇ";
/// As [`INLINE`] and [`LEADING`], met in few notices ([`uncommon_symbol`]).
const INLINE_UNCOMMON: &str = "◉◌▫☐▢◻◼◽◾❏❐⬛⬜￭∎";
const LEADING_UNCOMMON: &str = "⦁⚬⚪⚫－‐‑∘‧․･・〮ㆍ．＊⁎∗⁕⁜✅✿⇨☞▲▴▼\u{fe0e}\u{fe0f}";

/// Hangul syllables used as enumerators (`가.`, `나)`).
const HANGUL_ENUM: &[char] = &[
    '가', '나', '다', '라', '마', '바', '사', '아', '자', '차', '카', '타', '파', '하',
];

pub(crate) fn is_circled_number(c: char) -> bool {
    ('\u{2460}'..='\u{2473}').contains(&c)
}

/// Every number or letter in a circle ("❷", "㉮"). Those beyond
/// [`is_circled_number`] start an item and stay in its text.
fn is_enclosed(c: char) -> bool {
    matches!(c, '\u{2460}'..='\u{24FF}' | '\u{2776}'..='\u{2793}' | '\u{3260}'..='\u{327B}')
}

fn is_hangul_syllable(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c)
}

/// A letter no Korean word is written with alone ("ㅁ", "ㅇ").
fn is_jamo(c: char) -> bool {
    ('\u{3131}'..='\u{318E}').contains(&c)
}

/// Whether `s` starts with a lone jamo typed for a list symbol ("ㅁ대상",
/// "ㅁ(신청방법)"). "ㄱ." and "ㄱ)" are numbers, "ㄱ, ㄴ" and "ㅠㅠ" are
/// themselves, and a house is "ㅁ자형".
fn jamo_symbol(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(is_jamo)
        && chars.next().is_some_and(|next| {
            next.is_whitespace()
                || next.is_alphanumeric() && !is_jamo(next)
                || "([{<（［〈《「『【〔｢'\"‘“".contains(next)
        })
        && !chars.as_str().starts_with("형")
}

/// Whether `c` starts a new item wherever it stands.
pub fn inline_symbol(c: char) -> bool {
    INLINE.contains(c) || INLINE_UNCOMMON.contains(c)
}

/// Whether a jamo at `at`, inside `line`, opens an item: a consonant with
/// spaces around it, or any after a comma. A typing error ("만 15세 ㅇ후",
/// "두 ㄴ주") does not, nor does a list of them ("ㄱ, ㄴ").
pub fn inline_jamo(line: &str, at: usize) -> bool {
    let (before, rest) = line.split_at(at);
    let mut chars = rest.chars();
    before.ends_with(char::is_whitespace)
        && jamo_symbol(rest)
        && !before
            .trim_end_matches(|c: char| c == ',' || c.is_whitespace())
            .ends_with(is_jamo)
        && (before.trim_end().ends_with(',')
            || chars.next().is_some_and(|c| ('ㄱ'..='ㅎ').contains(&c))
                && chars.next().is_some_and(char::is_whitespace))
}

/// Length in bytes of a leading enumerator (`1. `, `1) `, `(1) `, `가. `,
/// `가) `), including the space after it. A date ("26. 1. 1.") is not one.
pub(crate) fn enumerator_len(s: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let space_after = |i: usize| chars.get(i).is_some_and(|(_, c)| c.is_whitespace());
    let end = |i: usize| chars.get(i).map_or(s.len(), |(b, _)| *b);
    let digits = chars.iter().take_while(|(_, c)| c.is_ascii_digit()).count();
    if (1..=2).contains(&digits)
        && matches!(chars.get(digits), Some((_, '.' | ')')))
        && space_after(digits + 1)
    {
        // "26. 1. 1." is a date: the next token is another number + '.'.
        let rest = s[end(digits + 1)..].trim_start();
        let next_digits = rest.chars().take_while(char::is_ascii_digit).count();
        let date = next_digits > 0 && rest[next_digits..].starts_with('.');
        return (!date).then(|| end(digits + 2));
    }
    // "-1. " after a circled number ("⑥-1. 혼인관계증명서").
    if chars.first().is_some_and(|(_, c)| *c == '-') {
        let inner = chars[1..]
            .iter()
            .take_while(|(_, c)| c.is_ascii_digit())
            .count();
        if (1..=2).contains(&inner)
            && matches!(chars.get(1 + inner), Some((_, '.' | ')')))
            && space_after(2 + inner)
        {
            return Some(end(3 + inner));
        }
    }
    if chars.first().is_some_and(|(_, c)| *c == '(') {
        let inner = chars[1..]
            .iter()
            .take_while(|(_, c)| c.is_ascii_digit())
            .count();
        if (1..=2).contains(&inner)
            && matches!(chars.get(1 + inner), Some((_, ')')))
            && space_after(2 + inner)
        {
            return Some(end(3 + inner));
        }
    }
    if chars.first().is_some_and(|(_, c)| HANGUL_ENUM.contains(c))
        && matches!(chars.get(1), Some((_, '.' | ')')))
        && space_after(2)
    {
        return Some(end(3));
    }
    None
}

/// Whether the text starts with a list symbol or an enumerator.
pub(crate) fn starts_with_marker(s: &str) -> bool {
    let s = s.trim_start();
    let Some(first) = s.chars().next() else {
        return false;
    };
    leading_symbol(s).is_some()
        || is_enclosed(first)
        || enumerator_len(s).is_some()
        || type_label(s)
}

/// "1유형:", "2유형)": a numbered type that starts an item. It is content,
/// so it starts a new item but is never removed.
fn type_label(s: &str) -> bool {
    let digits = s.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && {
        let rest = &s[digits..];
        rest.starts_with("유형") && rest["유형".len()..].trim_start().starts_with([':', ')'])
    }
}

/// Byte length of one leading list symbol, if any: the one definition every
/// reader of a list uses. `-`, `*` and `▲` count only when no digit follows
/// ("-10%" is a number).
pub(crate) fn leading_symbol(s: &str) -> Option<usize> {
    let mut chars = s.chars();
    let first = chars.next()?;
    let next = chars.next();
    // Letters used as bullets ("o 신청자격") count only with a space after
    // them, as does the "?" a lost symbol became; a degree sign also before
    // a word. Private-use glyphs are bullet fonts ("").
    let letter_bullet = matches!(first, 'o' | 'O' | 'º' | '˚' | '?' | '？')
        && next.is_some_and(|c| {
            c.is_whitespace() || matches!(first, 'º' | '˚') && is_hangul_syllable(c)
        });
    let private_use =
        ('\u{E000}'..='\u{F8FF}').contains(&first) || ('\u{F0000}'..).contains(&first);
    let listed =
        inline_symbol(first) || LEADING.contains(first) || LEADING_UNCOMMON.contains(first);
    if !(listed || letter_bullet || private_use || jamo_symbol(s)) {
        return None;
    }
    if matches!(first, '-' | '*' | '–' | '－' | '‐' | '‑' | '＊' | '▲')
        && next.is_some_and(|c| c.is_ascii_digit())
    {
        return None;
    }
    Some(first.len_utf8())
}

/// Whether the list symbol `s` starts with is one a notice seldom builds its
/// list on. It is removed like the others, but a checklist read by it would
/// drop the papers named in the lines without one ([`crate::documents`]).
pub(crate) fn uncommon_symbol(s: &str) -> bool {
    let mut chars = s.chars();
    let (Some(first), next) = (chars.next(), chars.next()) else {
        return false;
    };
    let common = INLINE.contains(first)
        || LEADING.contains(first)
        || ('\u{E000}'..='\u{F8FF}').contains(&first)
        || matches!(first, 'o' | 'ㅁ' | 'º') && next.is_some_and(char::is_whitespace);
    leading_symbol(s).is_some() && !common
}

/// `s` without its leading list symbols; a number stays.
pub fn without_symbols(s: &str) -> &str {
    let mut s = s.trim_start();
    while let Some(len) = leading_symbol(s) {
        s = s[len..].trim_start();
    }
    s
}

/// Remove every leading symbol and enumerator, then collapse whitespace.
pub(crate) fn clean(item: &str) -> String {
    clean_traced(item).0
}

/// What joins the numbers of a reference to items: "①,②", "①~⑦".
const JOINS: [char; 5] = [',', '~', '∼', '～', '〜'];

/// Whether `s` starts with several circled numbers it speaks of ("①~③의
/// 경우"), and not with the number of an item.
pub(crate) fn names_numbers(s: &str) -> bool {
    s.strip_prefix(is_circled_number)
        .and_then(|rest| rest.trim_start().strip_prefix(JOINS))
        .is_some_and(|rest| rest.trim_start().starts_with(is_circled_number))
}

/// [`clean`] and the leading text it removed.
fn clean_traced(item: &str) -> (String, &str) {
    let mut s = item.trim_start();
    loop {
        if let Some(len) = leading_symbol(s) {
            s = s[len..].trim_start();
        } else if names_numbers(s) {
            break;
        } else if s.chars().next().is_some_and(is_circled_number) {
            let len = s.chars().next().map_or(0, char::len_utf8);
            s = s[len..].trim_start();
        } else if let Some(len) = enumerator_len(s) {
            s = s[len..].trim_start();
        } else {
            break;
        }
    }
    let removed = &item[..item.len() - s.len()];
    (s.split_whitespace().collect::<Vec<_>>().join(" "), removed)
}

/// A line split at inline bullets: each piece keeps its bullet.
pub(crate) fn pieces(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in line.char_indices() {
        let before = line[start..i].trim_end();
        // "(※ 참고)": a symbol right after an opening bracket is quoted.
        // "①,②,③" names items, it does not start them: a bare number
        // stands on the other side of the comma ("① 신청서, ②" is a list).
        // So does "①~⑦".
        let named_before = before
            .strip_suffix(JOINS)
            .is_some_and(|s| s.trim_end().ends_with(is_circled_number));
        let listed = is_circled_number(c) && (named_before || names_numbers(&line[i..]));
        if i > start
            && !listed
            && (inline_symbol(c) || is_circled_number(c) || inline_jamo(line, i))
            && !before.trim().is_empty()
            && !before.ends_with(['(', '[', '<'])
        {
            out.push(&line[start..i]);
            start = i;
        }
    }
    out.push(&line[start..]);
    out
}

/// Sentences of a single paragraph (rule 4).
fn sentences(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    for (i, c) in chars.iter().enumerate() {
        current.push(*c);
        let next_space = chars.get(i + 1).is_some_and(|n| n.is_whitespace());
        let ends = match c {
            '.' => i > 0 && is_hangul_syllable(chars[i - 1]),
            '!' | '?' => true,
            _ => false,
        };
        if ends && next_space {
            out.push(std::mem::take(&mut current));
        }
    }
    out.push(current);
    out.into_iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

/// `text` with its HTML character codes decoded once and without characters
/// that print nothing: controls, zero-width characters, and the private-use
/// symbols of a word processor's font. One of those at the start of a line is
/// a bullet and stays one.
pub(crate) fn readable(text: &str) -> String {
    static CODE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"&(?:#(\d{1,7})|#[xX]([0-9a-fA-F]{1,6})|([a-z]{2,6}));").unwrap()
    });
    let decoded = CODE.replace_all(text, |code: &Captures| {
        let number = |group: usize, radix| {
            let digits = code.get(group)?.as_str();
            char::from_u32(u32::from_str_radix(digits, radix).ok()?)
        };
        let named = || {
            Some(match code.get(3)?.as_str() {
                "lsquo" => '‘',
                "rsquo" => '’',
                "ldquo" => '“',
                "rdquo" => '”',
                "middot" => '·',
                "bull" => '•',
                "hellip" => '…',
                "sim" | "tilde" => '~',
                "ndash" | "mdash" => '–',
                "nbsp" => ' ',
                "quot" => '"',
                "apos" => '\'',
                "lt" => '<',
                "gt" => '>',
                "amp" => '&',
                _ => return None,
            })
        };
        number(1, 10)
            .or_else(|| number(2, 16))
            .or_else(named)
            .map_or_else(|| code[0].to_owned(), String::from)
    });
    let mut out = String::with_capacity(decoded.len());
    let mut line_is_blank = true;
    for c in decoded.chars() {
        let shown = match c {
            '\u{AD}' | '\u{200B}' | '\u{200E}' | '\u{200F}' | '\u{2060}' | '\u{FEFF}' => continue,
            '\u{E000}'..='\u{F8FF}' if line_is_blank => c,
            '\u{F0000}'..='\u{10FFFD}' if line_is_blank => '•',
            '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFD}' => ' ',
            '\n' | '\r' | '\t' => c,
            c if c.is_control() => ' ',
            c => c,
        };
        line_is_blank = shown == '\n' || (line_is_blank && shown.is_whitespace());
        out.push(shown);
    }
    out
}

/// Whether a collected value tells the reader nothing: no letter or digit,
/// or "see elsewhere". The name of a field is not here: among other lines
/// "신청 기한" is the heading of the next one.
pub fn says_nothing(value: &str) -> bool {
    let word: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    !word.chars().any(char::is_alphanumeric)
        || matches!(
            word.as_str(),
            "해당없음"
                | "없음"
                | "미정"
                | "기타"
                | "기관확인필요"
                | "자세한사항은홈페이지참고"
                | "null"
                | "홈페이지참고"
                | "첨부파일참고"
                | "자세한사항은첨부파일또는홈페이지참고"
        )
}

/// Clean `text` for display (see the module rules).
pub fn normalize(text: Option<&str>) -> DisplayText {
    normalize_traced(text).0
}

/// Rules 1 and 2: the items of `text`, and whether any has a list symbol.
fn items(text: &str) -> (bool, Vec<String>) {
    let text = readable(text).replace("\r\n", "\n").replace('\r', "\n");
    // (piece, continues a line: indented or after an inline split)
    let raw: Vec<(&str, bool)> = text
        .lines()
        .flat_map(|line| {
            let indented = line.starts_with(char::is_whitespace);
            pieces(line)
                .into_iter()
                .enumerate()
                .map(move |(i, piece)| (piece, i > 0 || indented))
        })
        .collect();
    let marked = raw.iter().any(|(p, _)| starts_with_marker(p));
    let mut items: Vec<String> = Vec::new();
    for (piece, indented) in raw {
        if piece.trim().is_empty() {
            continue;
        }
        match items.last_mut() {
            // A wrapped line (indented, unmarked) continues its item; a
            // line at column 0 is the source's own line break.
            Some(last) if marked && indented && !starts_with_marker(piece) => {
                last.push(' ');
                last.push_str(piece);
            }
            _ => items.push(piece.to_owned()),
        }
    }
    (marked, items)
}

/// One item of [`outline`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    /// The source's own number ("①", "1.", "(2)"); empty for a symbol.
    pub number: String,
    pub text: String,
    /// 0 for a line of the list itself, one more for each list it is under,
    /// by the list symbols.
    pub depth: usize,
    /// A remark on the item before it ("※ …", "* …", "단, …").
    pub note: bool,
}

/// The items of [`normalize`] with their place in the list: an item whose
/// symbol differs from the first item's is under the one before it.
pub fn outline(text: &str) -> Vec<OutlineItem> {
    // Dots some notices use as list symbols at the start of a line.
    let text = text
        .replace('◉', "○")
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .map(|line| match line.trim_start().strip_prefix(['․', 'ㆍ']) {
            Some(rest) => format!("· {rest}"),
            None => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let (marked, lines) = items(&text);
    // A line that ends in a comma goes on in the next one.
    let mut items: Vec<String> = Vec::new();
    for line in lines {
        match items.last_mut() {
            Some(last) if last.trim_end().ends_with(',') && !starts_with_marker(&line) => {
                last.push(' ');
                last.push_str(&line);
            }
            _ => items.push(line),
        }
    }
    let mut top = None;
    // The symbol of each open list, and the depth a symbol was first seen at.
    let mut open: Vec<Option<char>> = Vec::new();
    let mut seen: Vec<(Option<char>, usize)> = Vec::new();
    let mut out = Vec::new();
    for item in &items {
        let (text, removed) = clean_traced(item);
        if text.is_empty() {
            continue;
        }
        let removed = removed.trim();
        let symbol = removed.chars().next().map(|c| match c {
            c if is_circled_number(c) => '①',
            c if c.is_ascii_digit() => '1',
            c if HANGUL_ENUM.contains(&c) => '가',
            c => c,
        });
        let top = *top.get_or_insert(symbol);
        let remark = ["단,", "(단,", "다만"].iter().any(|w| text.starts_with(w));
        // "(34세 이하)" alone on a line is about the line before it.
        let aside =
            symbol.is_none() && text.starts_with('(') && text.find(')') == Some(text.len() - 1);
        let sub = !out.is_empty() && (remark || aside || (symbol.is_some() && symbol != top));
        let note = sub && (remark || matches!(symbol, Some('※' | '*' | '＊')));
        let depth = if !sub {
            0
        } else if note || aside {
            open.len()
        } else {
            let known = open.iter().position(|s| *s == symbol).or_else(|| {
                let first = seen.iter().find(|(s, _)| *s == symbol)?;
                Some(first.1.min(open.len()))
            });
            known.unwrap_or(open.len()).max(1)
        };
        if !(note || aside && sub) {
            open.truncate(depth);
            open.push(symbol);
            seen.push((symbol, depth));
        }
        let number = removed.trim_start_matches(|c: char| {
            !(c.is_ascii_digit() || c == '(' || is_circled_number(c) || HANGUL_ENUM.contains(&c))
        });
        out.push(OutlineItem {
            number: number.to_owned(),
            text,
            depth,
            note,
        });
    }
    match out.as_slice() {
        [only] if !marked => sentences(&only.text)
            .into_iter()
            .map(|text| OutlineItem {
                text,
                ..only.clone()
            })
            .collect(),
        _ => out,
    }
}

/// [`normalize`] and every piece of text it removed (for the lossless
/// test).
fn normalize_traced(text: Option<&str>) -> (DisplayText, Vec<String>) {
    let Some(text) = text else {
        return (DisplayText::default(), Vec::new());
    };
    let (marked, items) = items(text);
    let mut removed = Vec::new();
    let mut lines: Vec<String> = items
        .iter()
        .map(|item| {
            let (line, gone) = clean_traced(item);
            removed.push(gone.to_owned());
            line
        })
        .filter(|s| s.chars().any(char::is_alphanumeric))
        .collect();
    if !marked && lines.len() == 1 {
        lines = sentences(&lines[0]);
    }
    (
        DisplayText {
            display: (!lines.is_empty()).then(|| lines.join("\n")),
            lines,
        },
        removed,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn lines(text: &str) -> Vec<String> {
        normalize(Some(text)).lines
    }

    /// Every non-space character of the input is in the output or in the
    /// leading text the rules removed: counted per character, so a dropped
    /// digit or letter fails.
    fn assert_lossless(input: &str) -> DisplayText {
        use std::collections::BTreeMap;
        let (out, removed) = normalize_traced(Some(input));
        let count = |texts: &[&str]| {
            let mut m: BTreeMap<char, usize> = BTreeMap::new();
            for t in texts {
                for c in t.chars().filter(|c| !c.is_whitespace()) {
                    *m.entry(c).or_default() += 1;
                }
            }
            m
        };
        let mut kept: Vec<&str> = out.lines.iter().map(String::as_str).collect();
        kept.extend(removed.iter().map(String::as_str));
        assert_eq!(count(&[input]), count(&kept), "{input:?} → {:?}", out.lines);
        // What was removed is only list symbols and enumerators.
        for gone in &removed {
            for c in gone.chars().filter(|c| !c.is_whitespace()) {
                assert!(
                    LEADING.contains(c)
                        || LEADING_UNCOMMON.contains(c)
                        || inline_symbol(c)
                        || is_circled_number(c)
                        || c.is_ascii_digit()
                        || HANGUL_ENUM.contains(&c)
                        || matches!(c, '.' | ')' | '(' | 'o' | 'O' | 'º' | '˚')
                        || is_jamo(c)
                        || ('\u{E000}'..='\u{F8FF}').contains(&c),
                    "removed {c:?} from {input:?}"
                );
            }
        }
        out
    }

    #[test]
    fn the_lossless_check_catches_a_dropped_digit() {
        let (out, removed) = normalize_traced(Some("○ 월 20만원"));
        assert_eq!(out.lines, ["월 20만원"]);
        assert_eq!(removed, ["○ "]);
        // A broken output (one digit short) does not balance.
        let text = "○ 월 20만원";
        let count = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).count();
        assert_ne!(count(text), count("월 2만원") + count(&removed.concat()));
    }

    #[test]
    fn source_lines_at_column_zero_stay_apart() {
        // An unmarked line after a bulleted one is its own line unless
        // indented (a wrap).
        assert_eq!(
            lines("○ 지원대상: 청년\n지원내용: 월 20만원\n  (최대 12개월)"),
            ["지원대상: 청년", "지원내용: 월 20만원 (최대 12개월)"]
        );
        // Latin o, ㅁ, º and bullet-font glyphs are bullets.
        assert_eq!(
            lines("o 신청자격\nㅁ 프로그램명: 청년와락\nº 기간 3개월\n\u{F0A7} 문의처"),
            ["신청자격", "프로그램명: 청년와락", "기간 3개월", "문의처"]
        );
        // "ok" and "ㅁㅁ" are not bullets.
        assert_eq!(lines("ok 사인"), ["ok 사인"]);
        // "1유형:" starts an item and stays.
        assert_eq!(
            lines("1유형: 저소득 청년\n2유형: 일반 청년"),
            ["1유형: 저소득 청년", "2유형: 일반 청년"]
        );
    }

    /// 0b233204, 1908057d, 79929f92, 8cd1bcd2, 3071850f, 2f6f76e0.
    #[test]
    fn a_lone_jamo_is_a_list_symbol_with_or_without_a_space() {
        let loan = "ㅁ대상: 만 19~34세 무주택 청년\n ㅇ (월세) 보증금 1억원 이하\nㅁ보증한도*: (전세) 최대 2억원\n *대출한도와 동일\nㅁ기타조건: 은행 확인";
        assert_lossless(loan);
        assert_eq!(
            lines(loan),
            [
                "대상: 만 19~34세 무주택 청년",
                "(월세) 보증금 1억원 이하",
                "보증한도*: (전세) 최대 2억원",
                "대출한도와 동일",
                "기타조건: 은행 확인"
            ]
        );
        let shown = outline(loan);
        assert!(shown.iter().all(|item| item.number.is_empty()), "{shown:?}");
        for (text, want) in [
            ("ㅁ(신청방법)", &["(신청방법)"][..]),
            ("ㆍ2km 범위 내", &["2km 범위 내"]),
            (
                "ㆍ「국민건강보험법」 가입자",
                &["「국민건강보험법」 가입자"],
            ),
            (
                "1인당 130만원, ㅇ 특수학교 장학, ㅇ대학 장학",
                &["1인당 130만원,", "특수학교 장학,", "대학 장학"],
            ),
            ("1년 이내 ㅇ (보청기) 신청", &["1년 이내", "(보청기) 신청"]),
            ("▢ 기간: 상시 ◾ 대상: 청년", &["기간: 상시", "대상: 청년"]),
            ("º숲속 태교", &["숲속 태교"]),
            ("? 대 상 : 구민", &["대 상 : 구민"]),
            (
                "⇨ 인건비 지원\n ❷ 인재 연결",
                &["인건비 지원", "❷ 인재 연결"],
            ),
            // Numbers, words and typing errors stay.
            ("ㄱ. 방문\nㄴ) 우편", &["ㄱ. 방문", "ㄴ) 우편"]),
            ("ㄱ, ㄴ 항목", &["ㄱ, ㄴ 항목"]),
            ("ㅁ자형 주택", &["ㅁ자형 주택"]),
            ("만 15세 ㅇ후 보호조치", &["만 15세 ㅇ후 보호조치"]),
            ("두 ㄴ주 양육자", &["두 ㄴ주 양육자"]),
            ("배우자ㆍ직계존속", &["배우자ㆍ직계존속"]),
            ("▲10% 감액", &["▲10% 감액"]),
        ] {
            assert_eq!(lines(text), want, "{text:?}");
        }
    }

    #[test]
    fn thirty_prod_texts_lose_only_symbols_and_whitespace() {
        let fixture: Value =
            serde_json::from_str(include_str!("../tests/fixtures/display_text_prod.json")).unwrap();
        let cases = fixture["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 30);
        for case in cases {
            let text = case["text"].as_str().unwrap();
            let out = normalize(Some(text));
            assert!(!out.lines.is_empty(), "{text:?}");
            for line in &out.lines {
                assert!(!starts_with_marker(line), "{line:?} from {text:?}");
                assert!(!line.contains("  ") && line.trim() == line, "{line:?}");
                assert!(!line.contains('\n'));
            }
            assert_eq!(out.display.as_deref(), Some(out.lines.join("\n").as_str()));
            assert_lossless(text);
        }
    }

    #[test]
    fn prod_examples_read_as_expected() {
        // gov_benefits: one bullet.
        assert_eq!(
            lines("○ 산모건강관리사 이용 시, 비용의 본인부담금 90% 지원(50만원 한도내)"),
            ["산모건강관리사 이용 시, 비용의 본인부담금 90% 지원(50만원 한도내)"]
        );
        // Word-joining marks stay ("구축‧운영", "초·중·고").
        assert_eq!(
            lines("고립·은둔형 청소년 원스톱 지원체계 구축‧운영"),
            ["고립·은둔형 청소년 원스톱 지원체계 구축‧운영"]
        );
        // A trailing \r\n and a "-" in the middle of a sentence.
        assert_eq!(
            lines("고등학생, 대학생 - 성적우수, 저소득, 특정분야별 장학금 지원 \r\n"),
            ["고등학생, 대학생 - 성적우수, 저소득, 특정분야별 장학금 지원"]
        );
        // ㅇ bullets with nested - lines.
        assert_eq!(
            lines(" ㅇ (사업 기간) 2004년 ~ 계속사업 \n\n ㅇ (사업 대상) 저소득층, 청년\n   - (시행 방법) 국비지원"),
            [
                "(사업 기간) 2004년 ~ 계속사업",
                "(사업 대상) 저소득층, 청년",
                "(시행 방법) 국비지원"
            ]
        );
        // A plain first line, dated sub-bullets (never split), ▹ and an
        // inline ※ note.
        assert_eq!(
            lines("전세사기 피해 예방\r\n- (사업기간) 26. 1. 1. ~ 예산 소진 시까지\r\n ▹무주택  ※ 본인, 배우자 모두 무주택"),
            [
                "전세사기 피해 예방",
                "(사업기간) 26. 1. 1. ~ 예산 소진 시까지",
                "무주택",
                "본인, 배우자 모두 무주택"
            ]
        );
        // A wrapped line continues its bullet.
        assert_eq!(
            lines("○ 중증장애인들이 일상생활을 영위하는데 필요한 서비스를 적절하게 제공\n    함으로써 기본적인 생활보장\n"),
            ["중증장애인들이 일상생활을 영위하는데 필요한 서비스를 적절하게 제공 함으로써 기본적인 생활보장"]
        );
        // ❍ bullets.
        assert_eq!(
            lines("❍ 취업 시 인센티브를 지원\n❍ 지원금을 홍천사랑카드로 지급"),
            ["취업 시 인센티브를 지원", "지원금을 홍천사랑카드로 지급"]
        );
        // Inline ○ list (한국장학재단 제출서류).
        assert_eq!(
            lines(
                "○ 장학생 신청서○ 재학증명서○ 2026년 1학기 성적증명서※ 자세한 사항은 홈페이지 참고"
            ),
            [
                "장학생 신청서",
                "재학증명서",
                "2026년 1학기 성적증명서",
                "자세한 사항은 홈페이지 참고"
            ]
        );
        // A paragraph splits into sentences; decimals and dates do not.
        assert_eq!(
            lines("지원하기 위함. 금리는 1.5%입니다. 기간은 26. 1. 1.부터예요!"),
            [
                "지원하기 위함.",
                "금리는 1.5%입니다.",
                "기간은 26. 1. 1.부터예요!"
            ]
        );
        // Enumerators.
        assert_eq!(
            lines("1. 주민등록초본\n - 2026년 발급분\n2. 소득금액증명원"),
            ["주민등록초본", "2026년 발급분", "소득금액증명원"]
        );
        assert_eq!(
            lines("가. 신청서 1부\n나) 서약서\n(3) 동의서\n① 통장 ② 신분증"),
            ["신청서 1부", "서약서", "동의서", "통장", "신분증"]
        );
        // A negative number is not a bullet; a quoted note stays inline.
        assert_eq!(lines("-10% 할인"), ["-10% 할인"]);
        assert_eq!(
            lines("○ 월 20만원 지원(※ 예산 소진 시 종료)"),
            ["월 20만원 지원(※ 예산 소진 시 종료)"]
        );
    }

    #[test]
    fn numbers_named_in_a_row_start_no_item() {
        assert_eq!(
            normalize(Some("<지원대상> ①,②,③ 전부\n① 시에 거주\n② 육아휴직")).lines,
            ["<지원대상> ①,②,③ 전부", "시에 거주", "육아휴직"]
        );
        // 방과후보육료지원 (4e7fecca), 언론인 해외 장기연수 (d89cfae4)
        for whole in [
            "차상위 기준의 ①~⑦까지의 유형중 어느 하나에도",
            "제출 서류는 ② ∼ ⑥번",
        ] {
            assert_eq!(normalize(Some(whole)).lines, [whole]);
        }
        // A comma alone does not make a reference of a list.
        assert_eq!(
            normalize(Some("① 신청서, ② 이력서, ③ 통장사본")).lines,
            ["신청서,", "이력서,", "통장사본"]
        );
    }

    #[test]
    fn an_outline_keeps_numbers_and_depth() {
        let rows = outline("1. 신청인 요건\n - 18세 이상\n ※ 서류 필요\n2. 사업장 요건");
        let rows: Vec<_> = rows
            .iter()
            .map(|r| (r.number.as_str(), r.text.as_str(), r.depth, r.note))
            .collect();
        assert_eq!(
            rows,
            [
                ("1.", "신청인 요건", 0, false),
                ("", "18세 이상", 1, false),
                ("", "서류 필요", 2, true),
                ("2.", "사업장 요건", 0, false),
            ]
        );
    }

    #[test]
    fn absent_or_blank_text_has_nothing_to_show() {
        assert_eq!(normalize(None), DisplayText::default());
        assert_eq!(normalize(Some("  \n ○ \n")), DisplayText::default());
    }

    #[test]
    fn character_codes_and_unprintable_symbols_are_not_shown() {
        assert_eq!(lines("&#9312; 신청 &#9313; 심사"), ["신청", "심사"]);
        assert_eq!(
            lines("&lsquo;26년 1&sim;3월 &amp; 상시"),
            ["‘26년 1~3월 & 상시"]
        );
        assert_eq!(lines("AT&T; &unknown;"), ["AT&T; &unknown;"]);
        assert_eq!(
            lines("\u{F0A0} 청년\u{F09E}신혼\u{200B}부부"),
            ["청년 신혼부부"]
        );
        assert_eq!(lines("\u{F02FC} 만 19세\u{1E} 이상"), ["만 19세 이상"]);
    }

    #[test]
    fn a_text_without_words_is_no_text() {
        for text in ["-+", ".", "- \n -", "()"] {
            assert_eq!(normalize(Some(text)), DisplayText::default(), "{text:?}");
        }
        assert!(says_nothing(" 해당 없음") && says_nothing("-") && says_nothing("미정"));
        assert!(!says_nothing("상시") && !says_nothing("신청 기한"));
    }
}
