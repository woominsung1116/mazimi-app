//! Required documents split from a source's own documents field (v1
//! feedback F6.2a): 온통청년 `sbmsnDcmntCn`, 한국장학재단 `제출서류 상세내용`
//! and 보조금24 `serviceDetail.구비서류`, all served as
//! `programs.submission_documents`.
//!
//! The text is used only when it is a list: at least two items, each
//! started by the same kind of bullet or enumerator (`○`, `①`, `1.`, `가.`, …),
//! or, without any bullet, one per line. Lines under an item that start with
//! another kind of bullet (or none) are that item's description. `※` lines
//! are notes. A heading such as "<공통제출서류>" or "1차 제출서류" is not a
//! document. Grouped texts ("○ 신청인 제출서류" with `-` lines under it, then
//! "○ 공무원 확인 서류(신청인 미제출 서류)" with its own) list the lines under
//! every group title, and each item's description starts with its group
//! title (or the heading line above it), so a qualifier such as "미제출" or
//! "… 신청 시" stays visible next to the document.
//! Names are the source's words minus the leading bullet; `(필수)` /
//! `(선택)`, before or after the name, set `is_required`. Anything else
//! ("별도 문의", one sentence) gives no list, and the raw text stays the
//! guidance.
//!
//! Each item has a [`Role`]: what the notice asks of the applicant, what
//! officials look up, what only some applicants submit, and lines saying
//! that nothing is needed. Only [`Role::Applicant`] is a required document.
//!
//! "해당없음", "없음" and "-" are [`states_none`]. The field is a form box
//! often left at that value, so alone it is "not stated": the notice says
//! nothing is to be submitted only when its application text agrees
//! ([`denies`]), and that text may list documents itself ([`in_application`]).
use crate::display_text::{clean, enumerator_len, is_circled_number, leading_symbol, pieces};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentItem {
    pub name: String,
    /// Detail lines written under the item, joined with `\n`.
    pub description: Option<String>,
    /// `Some(true)` for "(필수)", `Some(false)` for "(선택)".
    pub is_required: Option<bool>,
    pub role: Role,
    /// The group title the item sits under; also the first line of
    /// `description`.
    pub group: Option<String>,
}

/// Who has to do what about one line of a documents text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The applicant submits it.
    #[default]
    Applicant,
    /// Only applicants the line or its group title names submit it
    /// ("위임장(대리인 신청 시)", "해당자 제출 서류").
    Conditional,
    /// Officials look it up ("공무원 확인 서류(신청인 미제출 서류)").
    OfficialCheck,
    /// The line says nothing is needed ("온라인 신청: 별도 구비서류 없음").
    NotNeeded,
}

impl DocumentItem {
    /// The group title when it says more than "documents to submit"
    /// ("농업인 증빙서류", not "신청인 제출서류").
    pub fn qualifier(&self) -> Option<&str> {
        self.group.as_deref().filter(|title| !only(title, PLAIN))
    }
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// `text` without its bracketed parts, and those parts.
fn unbracketed(text: &str) -> (String, Vec<String>) {
    let (mut out, mut inside) = (String::new(), Vec::new());
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '(' => {
                depth += 1;
                if depth == 1 {
                    inside.push(String::new());
                }
            }
            ')' if depth > 0 => depth -= 1,
            _ if depth > 0 => inside.last_mut().expect("opened").push(c),
            _ => out.push(c),
        }
    }
    (out, inside)
}

/// The line as a whole says that nothing is needed: an optional "label:",
/// then only words for "documents" and a negation. A bracket that brings a
/// document back ("없음(다만, 필요시 …)") is no such line.
fn nothing_needed(line: &str) -> bool {
    const NOUNS: &[&str] = &[
        "별도의",
        "별도",
        "추가",
        "제출",
        "구비",
        "증빙",
        "첨부",
        "필요",
        "서류",
        "신청",
        "절차",
        "는",
        "은",
        "이",
        "가",
    ];
    let (outside, inside) = unbracketed(&compact(line));
    if inside
        .iter()
        .any(|part| part.contains("다만") || part.contains("단,") || part.contains("필요시"))
    {
        return false;
    }
    let statement = outside.rsplit([':', '：']).next().unwrap_or_default();
    let statement = statement.trim_end_matches('.');
    let Some(mut rest) = ["해당사항없음", "해당없음", "필요없음", "불필요", "없음"]
        .iter()
        .find_map(|end| statement.strip_suffix(end))
    else {
        return false;
    };
    while let Some(next) = NOUNS.iter().find_map(|noun| rest.strip_prefix(noun)) {
        rest = next;
    }
    rest.is_empty()
}

/// A phrase that limits who submits ("해당자", "필요 시", "대리인 신청 시",
/// "…인 경우"). An exemption ("동의 시 생략") limits nobody. Any other "… 시"
/// may be a step everyone goes through ("비용청구 시"), so it counts only for
/// `one` paper's own bracket ("출생증명서(출산 후 신청 시)"); "구입연월 표시"
/// and "용인시" are no condition at all.
fn condition(phrase: &str, one: bool) -> bool {
    let p = compact(phrase);
    if ["생략", "미제출", "불필요", "없음", "대체", "포함"]
        .iter()
        .any(|w| p.contains(w))
    {
        return false;
    }
    let p = ["에한함", "에한하여", "만제출", "만", "제출"]
        .iter()
        .fold(p.as_str(), |p, end| p.strip_suffix(end).unwrap_or(p));
    if ["해당자", "해당시", "필요시", "경우", "경우에"]
        .iter()
        .any(|end| p.ends_with(end))
    {
        return true;
    }
    let when = phrase.trim_end().ends_with(" 시")
        || [
            "신청시",
            "청구시",
            "방문시",
            "동의시",
            "연계시",
            "휴직시",
            "임대시",
        ]
        .iter()
        .any(|end| p.ends_with(end));
    // "신청 시" alone names no case.
    when && (p.contains("대리") || (one && p.chars().count() > 3))
}

/// The role a group title gives the lines under it.
fn group_role(title: &str) -> Role {
    let (outside, inside) = unbracketed(title);
    let words = compact(&outside);
    let exempt = |part: &str| {
        let part = compact(part);
        part.contains("신청인미제출") || part.starts_with("미제출서류")
    };
    if exempt(&words)
        || inside.iter().any(|part| exempt(part))
        || (words.contains("공무원") && words.contains("확인"))
    {
        return Role::OfficialCheck;
    }
    if ["해당자", "해당시", "필요시", "경우", "대리신청"]
        .iter()
        .any(|cue| words.contains(cue))
        || inside.iter().any(|part| condition(part, false))
        || condition(&outside, false)
    {
        Role::Conditional
    } else {
        Role::Applicant
    }
}

/// The role of one item, from its own words and its group title.
fn role(name: &str, group: Option<Role>) -> Role {
    if group == Some(Role::OfficialCheck) || group_role(name) == Role::OfficialCheck {
        return Role::OfficialCheck;
    }
    if nothing_needed(name) {
        return Role::NotNeeded;
    }
    let name = name.trim();
    let (outside, inside) = unbracketed(name);
    let label = outside.split_once([':', '：']).map(|(label, _)| label);
    // The condition is the whole trailing bracket of one paper (after a list
    // it is the last one's), a leading bracket, or the label before a colon.
    let trailing = name.ends_with(')')
        && !outside.contains(',')
        && inside.last().is_some_and(|part| condition(part, true));
    let leading =
        name.starts_with('(') && inside.first().is_some_and(|part| condition(part, false));
    let labelled = label.is_some_and(|l| compact(l).starts_with("대리신청") || condition(l, false));
    if group == Some(Role::Conditional) || trailing || leading || labelled {
        Role::Conditional
    } else {
        Role::Applicant
    }
}

/// Whether `text` holds nothing but `words`.
fn only(text: &str, words: &[&str]) -> bool {
    let text = compact(text);
    let mut rest = text.as_str();
    while let Some(next) = words.iter().find_map(|word| rest.strip_prefix(word)) {
        rest = next;
    }
    rest.is_empty()
}

/// Words of a title that says no more than "documents to submit".
const PLAIN: &[&str] = &[
    "신청인",
    "신청자",
    "신청",
    "민원인",
    "제출",
    "구비",
    "공통",
    "필수",
    "필요",
    "기본",
    "해야",
    "하는",
    "서류",
    "이",
    "가",
    "할",
    "될",
    "시",
    ":",
];

/// A title or a channel standing where a document would ("신청인 제출서류",
/// "본인 신청: 온라인 신청").
fn names_nothing(name: &str) -> bool {
    const CHANNELS: &[&str] = &["방문", "온라인", "우편", "본인"];
    only(name, &[PLAIN, CHANNELS].concat())
}

/// Labels a documents list is written after in an application text.
const LABELS: &[&str] = &[
    "구비서류",
    "제출서류",
    "필요서류",
    "첨부서류",
    "신청서류",
    "증빙서류",
];

/// What follows a documents label on each line of `text` ("- 구비서류 :
/// 신청서, 통장사본" gives "신청서, 통장사본"), with the line itself.
fn labelled(text: &str) -> Vec<(String, String)> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for line in text.lines() {
        for (at, colon) in line.match_indices([':', '：']) {
            let before = compact(&line[..at]);
            if !LABELS.iter().any(|label| before.ends_with(label)) {
                continue;
            }
            let value = line[at + colon.len()..].trim();
            // "(구비서류: 신청서, 신분증)": the bracket closes the value.
            let opened = before.matches('(').count() > before.matches(')').count();
            let value = if opened {
                let mut depth = 0i32;
                let end = value.char_indices().find(|(_, c)| {
                    depth += i32::from(*c == '(') - i32::from(*c == ')');
                    depth < 0
                });
                end.map_or(value, |(i, _)| &value[..i])
            } else {
                value
            };
            out.push((value.trim().to_owned(), clean(line)));
        }
    }
    out
}

/// The application text itself says that no document is needed ("구비서류 :
/// 없음"): every label it has is followed by a negation.
pub fn denies(text: &str) -> bool {
    let values = labelled(text);
    !values.is_empty() && values.iter().all(|(value, _)| nothing_needed(value))
}

/// The application text itself says that nobody applies ("별도 신청절차
/// 없음", "신청없이 자동적으로 제공", "개인 신청 불필요").
pub fn needs_no_application(text: &str) -> bool {
    let t = compact(text);
    t.match_indices("신청").any(|(at, word)| {
        let after: String = t[at + word.len()..].chars().take(6).collect();
        ["없", "불필요", "불요"].iter().any(|no| after.contains(no))
    })
}

/// The application text speaks of papers at all. Used only to hold back
/// the "nothing to submit" sentence.
pub fn mentions_documents(text: &str) -> bool {
    let t = compact(text);
    ["서류", "신청서", "증빙", "신분증", "사본", "증명서", "등본"]
        .iter()
        .any(|word| t.contains(word))
}

/// The documents an application text lists on its one labelled line
/// ("구비서류 : 신청서, 신분증, 재학증명서(해당자)"), with that line as the
/// note. `None` unless every part reads as a document: two labels are two
/// cases, and a sentence is not a list.
pub fn in_application(text: &str) -> Option<DocumentList> {
    let values = labelled(text);
    let [(value, line)] = values.as_slice() else {
        return None;
    };
    let mut parts = vec![String::new()];
    let mut depth = 0i32;
    for c in value.chars() {
        depth += i32::from(c == '(') - i32::from(c == ')');
        if c == ',' && depth == 0 {
            parts.push(String::new());
        } else {
            parts.last_mut().expect("one part").push(c);
        }
    }
    if depth != 0 {
        return None;
    }
    let mut items: Vec<DocumentItem> = Vec::new();
    for part in parts {
        let part = clean(&part);
        let name = part.strip_suffix(" 등").unwrap_or(&part).trim().to_owned();
        if !names_document(&name) {
            return None;
        }
        if items.iter().any(|item| item.name == name) {
            continue;
        }
        items.push(DocumentItem {
            description: None,
            is_required: required(&name),
            role: role(&name, None),
            group: None,
            name,
        });
    }
    Some(DocumentList {
        items,
        notes: vec![line.clone()],
    })
}

/// A short noun phrase ending in a kind of paper, without its trailing
/// bracket and copy count ("출생증명서(출산 후 신청 시)", "통장 사본 1부").
fn names_document(name: &str) -> bool {
    const PAPERS: &[&str] = &[
        "서",
        "서류",
        "사본",
        "원본",
        "등본",
        "초본",
        "신분증",
        "등록증",
        "증",
        "수첩",
        "카드",
        "영수증",
        "처방전",
        "자료",
        "필증",
        "통장",
        "증명",
        "확인원",
        "증명원",
        "대장",
        "내역",
    ];
    let (outside, _) = unbracketed(name);
    let core = outside.trim();
    let core = core
        .strip_suffix('부')
        .map(|c| c.trim_end_matches(|c: char| c.is_ascii_digit() || c == '각' || c == ' '))
        .unwrap_or(core)
        .trim();
    (2..=40).contains(&core.chars().count()) && PAPERS.iter().any(|paper| core.ends_with(paper))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentList {
    pub items: Vec<DocumentItem>,
    /// `※` notes of the text.
    pub notes: Vec<String>,
}

/// The kind of mark a piece starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    Symbol(char),
    Circled,
    Number,
    Paren,
    Hangul,
    Note,
}

fn mark(piece: &str) -> Option<Mark> {
    let s = piece.trim_start();
    let first = s.chars().next()?;
    if first == '※' {
        return Some(Mark::Note);
    }
    if leading_symbol(s).is_some() {
        return Some(Mark::Symbol(first));
    }
    if is_circled_number(first) {
        return Some(Mark::Circled);
    }
    enumerator_len(s).or_else(|| unspaced_number_len(s))?;
    Some(if first.is_ascii_digit() {
        Mark::Number
    } else if first == '(' {
        Mark::Paren
    } else {
        Mark::Hangul
    })
}

/// "1.신청서", "3.(해당 시) 임대차계약서": a list number written without
/// the space, straight before a Hangul syllable or `(`. Only a documents
/// list reads it this way (display text keeps "25.하반기" as written), and
/// only numbers up to 20.
fn unspaced_number_len(s: &str) -> Option<usize> {
    let digits = s.chars().take_while(char::is_ascii_digit).count();
    let number: u32 = s.get(..digits)?.parse().ok()?;
    let mut rest = s[digits..].chars();
    let closes = matches!(rest.next(), Some('.' | ')'));
    let word = rest
        .next()
        .is_some_and(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c) || c == '(');
    ((1..=20).contains(&number) && closes && word).then_some(digits + 1)
}

/// [`clean`], also removing an [`unspaced_number_len`] number.
fn clean_item(piece: &str) -> String {
    let s = piece.trim_start();
    match unspaced_number_len(s) {
        Some(len) if enumerator_len(s).is_none() => clean(&s[len..]),
        _ => clean(piece),
    }
}

/// "<공통제출서류>", "[추가서류]", "제출서류:", "1차 제출서류": a section
/// title, not a document. A titled entry with a note ("추가서류(필요시)(선택)")
/// is an item the user prepares.
fn heading(name: &str) -> bool {
    let n = name.trim();
    if (n.starts_with('<') && n.ends_with('>')) || (n.starts_with('[') && n.ends_with(']')) {
        return true;
    }
    if n.ends_with(':') {
        return true;
    }
    if n.contains('(') {
        return false;
    }
    let core = n
        .trim_start_matches(|c: char| c.is_ascii_digit() || c == '차')
        .trim();
    matches!(
        core,
        "제출서류"
            | "구비서류"
            | "추가서류"
            | "공통서류"
            | "공통제출서류"
            | "필수서류"
            | "기타서류"
            | "증빙서류"
            | "제출 서류"
            | "추가 서류"
    )
}

/// "신청인 제출서류", "공무원 확인 가능 서류(신청인 미제출 서류)": a title
/// naming a group of documents. Only a piece with its own marked lines
/// under it is read this way; a lone "임업인 증빙서류" is a document.
fn group_title(name: &str) -> bool {
    if heading(name) {
        return true;
    }
    let n = name.trim();
    // "50% 감면 : 신분증 등 관련 증빙서류": a label and its content.
    if n.split_once(':')
        .is_some_and(|(_, after)| !after.trim().is_empty())
    {
        return false;
    }
    // A trailing "(…)" qualifies the group, it does not name a document.
    let n = match n.strip_suffix(')').and_then(|rest| rest.rfind('(')) {
        Some(open) if open > 0 => n[..open].trim_end(),
        _ => n,
    };
    n.ends_with("서류")
}

fn required(name: &str) -> Option<bool> {
    let n = name.trim();
    if n.ends_with("(필수)") || n.starts_with("(필수)") {
        Some(true)
    } else if n.ends_with("(선택)") || n.starts_with("(선택)") {
        Some(false)
    } else {
        None
    }
}

/// The explicit "nothing to submit" values a documents field holds instead
/// of a list: "해당없음", "없음" or a lone "-", with any bullet, spacing or
/// final full stop. Other wording ("별도 문의", "구비서류 없음") is guidance
/// and stays the source's text.
const NONE_STATEMENTS: &[&str] = &["해당없음", "없음"];

/// Whether a documents field holds one of the "nothing" values
/// ([`NONE_STATEMENTS`]). Not a statement by the notice on its own: the
/// source's form puts it there when nobody filled the box in. An absent or
/// blank text is missing data, never this state.
pub fn states_none(text: Option<&str>) -> bool {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return false;
    };
    if text
        .chars()
        .all(|c| matches!(c, '-' | '–' | '—') || c.is_whitespace())
    {
        return true;
    }
    let compact: String = clean(text).chars().filter(|c| !c.is_whitespace()).collect();
    NONE_STATEMENTS.contains(&compact.trim_end_matches('.'))
}

/// Mark choice: an enumerator kind used at least twice, else the first
/// bullet kind used at least twice, else the first mark.
fn choose(marks: &[Mark]) -> Option<Mark> {
    let repeated = |m: &Mark| marks.iter().filter(|o| *o == m).count() >= 2;
    let enumerator = |m: &Mark| !matches!(m, Mark::Symbol(_));
    marks
        .iter()
        .find(|m| enumerator(m) && repeated(m))
        .or_else(|| marks.iter().find(|m| repeated(m)))
        .or(marks.first())
        .copied()
}

/// The mark kind of group titles, when the text is grouped: a kind whose
/// pieces with marked lines of another kind under them are at least two, or
/// all of its pieces, every such piece being a [`group_title`] ("○ 신청인 제출서류\n- 신분증\n-
/// 신청서\n○ 공무원 확인 서류\n- 주민등록등본"). Pieces of that kind
/// without lines under them stay items.
fn group_kind(pieces: &[(&str, Option<Mark>)]) -> Option<Mark> {
    let mut kinds: Vec<Mark> = Vec::new();
    for (_, m) in pieces {
        if let Some(m) = m.filter(|m| *m != Mark::Note && !kinds.contains(m)) {
            kinds.push(m);
        }
    }
    kinds.into_iter().find(|kind| {
        let parents: Vec<&str> = pieces
            .iter()
            .enumerate()
            .filter(|(i, (_, m))| {
                *m == Some(*kind)
                    && pieces[i + 1..]
                        .iter()
                        .find(|(_, next)| *next != Some(Mark::Note))
                        .is_some_and(|(_, next)| next.is_some_and(|n| n != *kind))
            })
            .map(|(_, (p, _))| *p)
            .collect();
        let all = pieces.iter().filter(|(_, m)| *m == Some(*kind)).count();
        // Groups come in twos or more, or every piece of the kind is one: a
        // single titled entry among plain items ("3. 증빙서류(아래 중
        // 1개)" with ① cases under it) is an item with its description.
        (parents.len() >= 2 || parents.len() == all)
            && parents.iter().all(|p| group_title(&clean(p)))
    })
}

/// The checklist of a documents text, or `None` when it is not a list.
pub fn split(text: Option<&str>) -> Option<DocumentList> {
    let text = text?.replace("\r\n", "\n").replace('\r', "\n");
    // (piece, split off inside a line)
    let raw: Vec<(&str, bool)> = text
        .lines()
        .flat_map(|line| {
            pieces(line)
                .into_iter()
                .enumerate()
                .map(|(i, piece)| (piece, i > 0))
        })
        .filter(|(p, _)| !p.trim().is_empty())
        .collect();
    let marked_pieces: Vec<(&str, Option<Mark>)> = raw.iter().map(|(p, _)| (*p, mark(p))).collect();
    let group = group_kind(&marked_pieces);
    // A group title with lines under it is not an item; the item mark is
    // chosen among the other kinds.
    let is_group_title = |i: usize| {
        group.is_some()
            && marked_pieces[i].1 == group
            && marked_pieces[i + 1..]
                .iter()
                .find(|(_, next)| *next != Some(Mark::Note))
                .is_some_and(|(_, next)| next.is_some_and(|n| Some(n) != group))
    };
    let marks: Vec<Mark> = marked_pieces
        .iter()
        .filter_map(|(_, m)| *m)
        .filter(|m| *m != Mark::Note && Some(*m) != group)
        .collect();
    let primary = choose(&marks).or(group);
    let mut list = DocumentList::default();
    // (name, description lines, group title) of the items so far.
    let mut items: Vec<(String, Vec<String>, Option<String>)> = Vec::new();
    // The group title the next items sit under. It opens each item's
    // description, so "공무원 확인 가능 서류(신청인 미제출 서류)" or "양수
    // 검사비 지원 신청 시 제출 서류" stays with the documents it qualifies.
    let mut under: Option<String> = None;
    // The item later unmarked lines describe; a group title or a heading
    // line ends it.
    let mut current: Option<usize> = None;
    // An inline ※ note that ends with (필수)/(선택) marks the item it follows.
    let mut marked: Vec<(usize, bool)> = Vec::new();
    for (index, (piece, inline)) in raw.into_iter().enumerate() {
        let cleaned = clean_item(piece);
        if cleaned.is_empty() {
            continue;
        }
        let m = marked_pieces[index].1;
        if m == Some(Mark::Note) {
            if let (true, Some(flag), false) = (inline, required(&cleaned), items.is_empty()) {
                marked.push((items.len() - 1, flag));
            }
            list.notes.push(cleaned);
            continue;
        }
        if is_group_title(index) {
            current = None;
            under = Some(cleaned);
            continue;
        }
        let starts_item = match primary {
            Some(kind) => m == Some(kind) || (m.is_some() && m == group),
            // No bullets at all: one item per line.
            None => true,
        };
        if starts_item {
            let context = if m.is_some() && m == group {
                // A childless piece of the group kind is not under a group.
                under = None;
                Vec::new()
            } else {
                under.iter().cloned().collect()
            };
            let title = context.first().cloned();
            items.push((cleaned, context, title));
            current = Some(items.len() - 1);
        } else if m.is_none() && heading(&cleaned) {
            // "<해당 세대 제출>": a heading line describes no item; it
            // qualifies the items after it, as a group title does.
            current = None;
            under = Some(
                cleaned
                    .trim_matches(|c| matches!(c, '<' | '>' | '[' | ']'))
                    .trim()
                    .to_owned(),
            );
        } else if let Some(description) = current.and_then(|i| items.get_mut(i)) {
            description.1.push(cleaned);
        }
        // Text before the first item (an intro or a heading) is not a
        // document; the raw text is still served.
    }
    let roles: Vec<Role> = items
        .iter()
        .map(|(name, _, title)| {
            let title = title.as_deref();
            role(name, title.map(group_role))
        })
        .collect();
    list.items = items
        .into_iter()
        .enumerate()
        .filter(|(_, (name, lines, title))| {
            // A title that holds lines of its own is kept with them.
            !heading(name) && (lines.len() > usize::from(title.is_some()) || !names_nothing(name))
        })
        .map(|(index, (name, description, group))| DocumentItem {
            role: roles[index],
            group,
            is_required: required(&name).or_else(|| {
                marked
                    .iter()
                    .find(|(i, _)| *i == index)
                    .map(|(_, flag)| *flag)
            }),
            description: (!description.is_empty()).then(|| description.join("\n")),
            name,
        })
        .collect();
    // A name listed twice is one item (the first, with its details).
    let mut seen: Vec<String> = Vec::new();
    list.items.retain(|item| {
        let fresh = !seen.contains(&item.name);
        if fresh {
            seen.push(item.name.clone());
        }
        fresh
    });
    (list.items.len() >= 2).then_some(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<String> {
        split(Some(text))
            .map(|l| l.items.into_iter().map(|i| i.name).collect())
            .unwrap_or_default()
    }

    #[test]
    fn prod_lists_split_into_items() {
        // 한국장학재단: inline ○ list with a trailing ※ note.
        let list = split(Some("○ 장학생 신청서(개인정보이용동의서 포함)○ 재학증명서○ 부모 또는 본인의 통장사본※ 자세한 사항은 첨부파일 또는 홈페이지 참고")).unwrap();
        assert_eq!(
            list.items
                .iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>(),
            [
                "장학생 신청서(개인정보이용동의서 포함)",
                "재학증명서",
                "부모 또는 본인의 통장사본"
            ]
        );
        assert_eq!(list.notes, ["자세한 사항은 첨부파일 또는 홈페이지 참고"]);
        // 온통청년: numbered items with - detail lines.
        let list = split(Some("1. 주민등록초본\n- 2026년 발급분\n- 발급 시 발급대상자 본인 및 전체 발급\n\n2. 소득금액증명원\n- 2026년 발급분")).unwrap();
        assert_eq!(list.items[0].name, "주민등록초본");
        assert_eq!(
            list.items[0].description.as_deref(),
            Some("2026년 발급분\n발급 시 발급대상자 본인 및 전체 발급")
        );
        assert_eq!(list.items[1].name, "소득금액증명원");
        // One per line, with (필수)/(선택).
        let list = split(Some(
            "시험 결제영수증(필수)\n통장사본(본인명의)(필수)\n주민등록등본(선택)\n추가서류(필요시)(선택)",
        ))
        .unwrap();
        // "추가서류(필요시)(선택)" is an item the user prepares.
        assert_eq!(list.items.len(), 4);
        assert_eq!(list.items[3].name, "추가서류(필요시)(선택)");
        assert_eq!(list.items[3].is_required, Some(false));
        assert_eq!(list.items[0].is_required, Some(true));
        assert_eq!(list.items[2].is_required, Some(false));
        // A heading line and circled numbers.
        assert_eq!(
            names(
                "○ 제출서류\n① 신청서(서식1)\n② 서약서 및 개인정보 동의서(서식2)\n③ 주민등록등본"
            ),
            [
                "신청서(서식1)",
                "서약서 및 개인정보 동의서(서식2)",
                "주민등록등본"
            ]
        );
        assert_eq!(
            names("<공통제출서류>\n ① 임대 신청서(서식 1)\n ② 영농계획서(서식 2)"),
            ["임대 신청서(서식 1)", "영농계획서(서식 2)"]
        );
        // Hangul enumerators under a ○ intro: the intro is not a document.
        assert_eq!(
            names("○ 지원 시: 해당 서류(가~마) 모두 제출한 경우에만 접수 가능\n가. 우울증 치료비 지원 신청서 1부(서식 1)\n나. 개인정보 수집·이용·제공 동의서 1부(서식 2)"),
            ["우울증 치료비 지원 신청서 1부(서식 1)", "개인정보 수집·이용·제공 동의서 1부(서식 2)"]
        );
        // ○ items with - details: the first repeated kind leads.
        let list = split(Some("○ 신청서\n- 서식 1\n- 날인\n○ 통장 사본")).unwrap();
        assert_eq!(
            list.items
                .iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>(),
            ["신청서", "통장 사본"]
        );
        assert_eq!(list.items[0].description.as_deref(), Some("서식 1\n날인"));
        // Plain - list.
        assert_eq!(
            names("- 국/영문 신청서 각 1부\n- 재학(졸업) 증명서(국/영문 각 1부)"),
            ["국/영문 신청서 각 1부", "재학(졸업) 증명서(국/영문 각 1부)"]
        );
    }

    #[test]
    fn review_cases_split_cleanly() {
        // "⑥-1." is one enumerator.
        assert_eq!(
            names("⑤ 주민등록등본\n⑥ 가족관계증명서\n⑥-1. 혼인관계증명서"),
            ["주민등록등본", "가족관계증명서", "혼인관계증명서"]
        );
        // An inline ※ note keeps the item's (필수).
        let list = split(Some("○ 신청서 ※ 서식 1 (필수)\n○ 통장 사본")).unwrap();
        assert_eq!(list.items[0].name, "신청서");
        assert_eq!(list.items[0].is_required, Some(true));
        assert_eq!(list.items[1].is_required, None);
        assert_eq!(list.notes, ["서식 1 (필수)"]);
        // A bare heading line is still not a document.
        assert_eq!(
            names("○ 추가서류\n○ 재학증명서\n○ 성적증명서"),
            ["재학증명서", "성적증명서"]
        );
    }

    #[test]
    fn a_repeated_item_is_listed_once() {
        assert_eq!(
            names("신청서(필수)\n추가서류(필요시)(선택)\n통장 사본(필수)\n추가서류(필요시)(선택)"),
            ["신청서(필수)", "추가서류(필요시)(선택)", "통장 사본(필수)"]
        );
    }

    #[test]
    fn grouped_lists_give_the_lines_under_each_title() {
        assert_eq!(
            names("○ 필수서류\n- 신청서\n- 통장 사본\n○ 추가서류(해당자)\n- 가족관계증명서"),
            ["신청서", "통장 사본", "가족관계증명서"]
        );
        // A group kind piece without lines under it is still an item.
        assert_eq!(
            names(
                "○ 신청서\n○ 통장사본\n○ 추가서류\n - 가족관계증명서\n○ 해당자 서류\n - 재학증명서"
            ),
            ["신청서", "통장사본", "가족관계증명서", "재학증명서"]
        );
        // One titled entry among plain items is an item with a description
        // (here the ① lines are cases of people, not documents).
        assert_eq!(
            names("1. 신청서\n2. 동의서\n3. 증빙서류(아래 중 1개)\n① 상담센터가 인정하는 자\n② 의료기관이 인정하는 자"),
            ["신청서", "동의서", "증빙서류(아래 중 1개)"]
        );
        // "label : content" is not a group title.
        assert_eq!(
            names("○ 50% 감면 : 유족증 등 관련 증빙서류\n-국가유공자\n-장애인\n○ 30% 감면 : 주민등록등본 등 관련 증빙서류\n-다자녀"),
            ["50% 감면 : 유족증 등 관련 증빙서류", "30% 감면 : 주민등록등본 등 관련 증빙서류"]
        );
        // A piece with lines that is not a group title keeps them as its
        // description (the ae42… sample: "출산 … 증빙자료" with - lines).
        let list = split(Some(
            "① 신분 확인서류\n - 신분증\n② 소득 증빙자료\n - 건강보험료 납부확인서",
        ))
        .unwrap();
        assert_eq!(list.items.len(), 2);
        assert_eq!(
            list.items[1].description.as_deref(),
            Some("건강보험료 납부확인서")
        );
        // An unmarked heading line ends the item before it.
        let list = split(Some(
            "- 신청서\n- 통장사본\n<해당 세대 제출>\n- 가족관계증명서",
        ))
        .unwrap();
        assert_eq!(list.items[1].description, None);
        assert_eq!(list.items.len(), 3);
        // ... and qualifies the items after it.
        assert_eq!(list.items[2].description.as_deref(), Some("해당 세대 제출"));
        // The group title opens each item's description.
        let list = split(Some("○ 신청인 제출서류\n- 신분증\n  · 원본 지참\n○ 공무원 확인 서류(신청인 미제출 서류)\n- 주민등록등본\n- 장애인증명서")).unwrap();
        let described: Vec<_> = list
            .items
            .iter()
            .map(|i| i.description.as_deref())
            .collect();
        assert_eq!(
            described,
            [
                Some("신청인 제출서류\n원본 지참"),
                Some("공무원 확인 서류(신청인 미제출 서류)"),
                Some("공무원 확인 서류(신청인 미제출 서류)")
            ]
        );
    }

    #[test]
    fn numbers_without_a_space_enumerate() {
        assert_eq!(
            names("1.신청서\n2.통장 사본\n3.(해당 시) 임대차계약서"),
            ["신청서", "통장 사본", "(해당 시) 임대차계약서"]
        );
        // A number above 20 is not one, and display text is untouched.
        assert_eq!(
            names("25.하반기 모집\n26.상반기 모집"),
            ["25.하반기 모집", "26.상반기 모집"]
        );
        assert_eq!(
            crate::display_text::normalize(Some("25.하반기 모집")).lines,
            ["25.하반기 모집"]
        );
        // A decimal is not an enumerator.
        assert_eq!(
            names("1.5배 지원\n2.5배 지원"),
            ["1.5배 지원", "2.5배 지원"]
        );
    }

    #[test]
    fn a_leading_required_mark_counts() {
        let list = split(Some("- (필수) 신청서\n- (선택) 통장 사본\n- 등본")).unwrap();
        let flags: Vec<_> = list.items.iter().map(|i| i.is_required).collect();
        assert_eq!(flags, [Some(true), Some(false), None]);
    }

    #[test]
    fn a_line_says_who_submits() {
        let role_of = |text: &str, name: &str| {
            split(Some(text))
                .unwrap()
                .items
                .into_iter()
                .find(|i| i.name == name)
                .unwrap()
                .role
        };
        // 산모·신생아 건강관리: the second group is looked up by officials.
        let text = "○ 신청인 제출서류\n- 신분증\n- 신청서\n○ 공무원 확인가능 서류(신청인 미제출 서류)\n- 주민등록등본\n- 건강보험료 납부확인서";
        assert_eq!(role_of(text, "신분증"), Role::Applicant);
        assert_eq!(role_of(text, "주민등록등본"), Role::OfficialCheck);
        // 곡성군 청년창업: a line saying nothing is needed is no document.
        let text = "- 신청서\n- 온라인신청:별도구비서류없음\n- 위임장(대리인 신청 시)\n- 주민등록등본(행정정보공동이용 동의시 미제출)";
        assert_eq!(
            role_of(text, "온라인신청:별도구비서류없음"),
            Role::NotNeeded
        );
        assert_eq!(role_of(text, "위임장(대리인 신청 시)"), Role::Conditional);
        assert_eq!(
            role_of(text, "주민등록등본(행정정보공동이용 동의시 미제출)"),
            Role::Applicant
        );
        for line in [
            "대리 신청: 해당없음(온라인 신청)",
            "별도 제출 서류 없음",
            "온라인 신청: 별도 구비서류 없음.",
            "미등록견 : 서류없음(7,000원)",
            "해당사항 없음.",
        ] {
            assert_eq!(role(line, None), Role::NotNeeded, "{line}");
        }
        for line in [
            "사실증명원(소득신고 사실 없음/국세청 발급)",
            "소득신고 사실 없음 증명원",
            "없음 ( 다만, 필요시 가족관계증명서(상세) 제출)",
            "생활안정대부 : 제출서류 없음, 다만 긴급자금 신청자는 별도 서류 제출",
            "신청서(정부24 신청시 제출 필요없음)",
            "산모수첩(보건소 임산부 등록되어있는 경우 미제출)",
            "신분증 등(대리 신청의 경우 대상자 및 대리인 신분증 포함)",
            "신청서(신청 시)",
        ] {
            assert_eq!(role(line, None), Role::Applicant, "{line}");
        }
        for line in [
            "사업자등록증(해당자)",
            "주주명부 사본(해당 시)",
            "기타 사실 확인을 위해 필요한 서류(해당자에 한함)",
            "(필요시)외국인등록증 사본",
            "대리신청: 가족관계증명서 및 대리인 신분증",
            "부모의 주민등록주소지가 다른 경우 : 가족관계증명서",
        ] {
            assert_eq!(role(line, None), Role::Conditional, "{line}");
        }
        // Unclear or everyone's step: the applicant's, with its words kept.
        for line in [
            "구입영수증(판매점명, 상품명, 구입연월 표시)",
            "임신확인서 또는 산모수첩(분만예정일 명시)",
            "의무기록(경기 용인시, 전북 익산시)",
            "보조금 신청시 : 보조금 신청서, 계량확인서",
            "(사업완료 시) 세금계산서, 입금내역 통장사본",
            "입소 신청서, 주민등록등본, 검사 결과지(필요시)",
        ] {
            assert_eq!(role(line, None), Role::Applicant, "{line}");
        }
        for (title, role) in [
            ("신청 시 제출서류", Role::Applicant),
            ("비용청구시 제출서류", Role::Applicant),
            ("해당자 제출 서류", Role::Conditional),
            ("보호자가 신청하는 경우의 필요 서류", Role::Conditional),
            (
                "공무원 확인가능 서류(신청인 미제출 서류)",
                Role::OfficialCheck,
            ),
        ] {
            assert_eq!(group_role(title), role, "{title}");
        }
        assert!(names_nothing("신청인 제출서류") && names_nothing("방문 신청"));
        assert!(!names_nothing("신청서") && !names_nothing("필요서류 목록표"));
    }

    #[test]
    fn an_application_text_lists_or_denies_documents() {
        let listed = |text: &str| {
            in_application(text).map(|l| {
                l.items
                    .into_iter()
                    .map(|i| (i.name, i.role))
                    .collect::<Vec<_>>()
            })
        };
        let item = |name: &str, role| (name.to_owned(), role);
        // 부산동구 고등학생 교복구입비 지원 (구비서류 field: 해당없음).
        let text = "○ 방문 신청\r\n - 주민센터 : 거주지 관할 읍면동 주민센터에 방문 신청\r\n - 구비서류 : 신분증, 신청서, 재학증명서(해당자)";
        assert_eq!(
            listed(text),
            Some(vec![
                item("신분증", Role::Applicant),
                item("신청서", Role::Applicant),
                item("재학증명서(해당자)", Role::Conditional)
            ])
        );
        assert_eq!(
            in_application(text).unwrap().notes,
            ["구비서류 : 신분증, 신청서, 재학증명서(해당자)"]
        );
        // 기초수급자 생일떡: the label sits inside a bracket.
        assert_eq!(
            listed("- 주민센터 : 읍면사무소 방문신청(구비서류: 수급자증명서, 신분증)"),
            Some(vec![
                item("수급자증명서", Role::Applicant),
                item("신분증", Role::Applicant)
            ])
        );
        for unread in [
            "- 구비서류 : 사업신청서 등 증빙서류 제출",
            "- 구비서류 :\n ㆍ혼인신고 했을 시 : 등본1부",
            "- 구비서류 : 계룡시 인구증가 시책 지원",
            "서류 제출(방문, 메일, 우편)",
            "구비서류: 신청서\n제출서류: 신분증",
        ] {
            assert_eq!(listed(unread), None, "{unread}");
            assert!(!denies(unread), "{unread}");
            assert!(mentions_documents(unread), "{unread}");
        }
        assert!(denies("○ 방문 신청\n - 구비서류 : 없음"));
        assert!(!denies("방문 신청"));
        for none in [
            "○ 개인 신청절차 없음\r\n - 별도 신청 불요",
            "해당 서비스는 신청없이 자격대상자에게 자동적으로 제공됩니다.",
            "○ 개인 신청불필요 - 개별 학교에서 담당교사가 일괄 신청",
        ] {
            assert!(needs_no_application(none), "{none}");
        }
        assert!(!needs_no_application("○ 온라인 신청 : 전북시민대학"));
        assert!(!mentions_documents(
            "해당 서비스는 신청없이 자동적으로 제공됩니다."
        ));
    }

    #[test]
    fn none_statements() {
        for text in [
            "해당없음",
            "해당 없음",
            "해당없음\u{3000}",
            "○ 해당없음",
            "없음",
            "없음.",
            "-",
            " - ",
            "–",
        ] {
            assert!(states_none(Some(text)), "{text:?}");
        }
        for text in [
            "",
            "  ",
            "별도 문의",
            "구비서류 없음",
            "신청서 외 추가서류 없음",
            "해당없음\n○ 신청서",
            "- 신청서",
            "○ 신분증\n○ 해당없음",
        ] {
            assert!(!states_none(Some(text)), "{text:?}");
        }
        assert!(!states_none(None));
        assert_eq!(split(Some("해당없음")), None);
    }

    #[test]
    fn non_lists_give_nothing() {
        for text in [
            "해당없음",
            "별도 문의",
            "상환유예 신청 증빙서류 등",
            "아산시 거주 확인(등초본) 및 관내 대학 재학증명서",
            "※ 홈페이지 참고",
            "",
        ] {
            assert_eq!(split(Some(text)), None, "{text}");
        }
        assert_eq!(split(None), None);
    }
}
