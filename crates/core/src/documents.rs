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
use crate::display_text::{
    clean, enumerator_len, is_circled_number, leading_symbol, names_numbers, pieces, readable,
    uncommon_symbol,
};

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

/// A phrase that covers every new applicant, whatever its shape: the first
/// application ("최초 신청 시", also as one of several cases: "최초 신청
/// 또는 변경 시"), the applicant in person ("본인 신청인 경우"), or a step on
/// the way ("임산부 등록 시", "심사통과 시").
fn everyone(phrase: &str) -> bool {
    const IN_PERSON: &[&str] = &[
        "본인", "신청", "방문", "청구", "직접", "하는", "인", "이", "의", "경우", "시", "제출",
        "구비", "필요", "서류",
    ];
    let first = phrase.split([',', '/']).any(|case| {
        let case = compact(case);
        case.starts_with("최초신청") || case.starts_with("신규신청")
    });
    let p = compact(phrase);
    first
        || (p.starts_with("본인") && only(&p, IN_PERSON))
        || p.ends_with("등록시")
        || p.ends_with("통과시")
}

/// A phrase that limits who submits ("해당자", "필요 시", "대리인 신청 시",
/// "…인 경우"). An exemption ("동의 시 생략") limits nobody. Any other "… 시"
/// may be a step everyone goes through ("비용청구 시"), so it counts only for
/// `one` paper's own bracket ("출생증명서(출산 후 신청 시)"); "구입연월 표시"
/// and "용인시" are no condition at all, nor is one [`everyone`] meets.
fn condition(phrase: &str, one: bool) -> bool {
    if everyone(phrase) {
        return false;
    }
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
    if (!everyone(&outside)
        && ["해당자", "해당시", "필요시", "경우", "대리신청"]
            .iter()
            .any(|cue| words.contains(cue)))
        || inside.iter().any(|part| condition(part, false))
        || condition(&outside, false)
    {
        Role::Conditional
    } else {
        Role::Applicant
    }
}

/// The line asks the applicant for the paper in some case ("미동의시 제출",
/// "직접 제출해야 함", "… 경우 신청인이 제출"), whoever checks it otherwise.
/// "신청인이 제출한 서류" speaks of papers already in.
fn asks_applicant(line: &str) -> bool {
    let line = compact(line);
    ["시제출", "직접제출", "신청인이제출"].iter().any(|ask| {
        line.match_indices(ask).any(|(at, ask)| {
            let after = &line[at + ask.len()..];
            !["한", "불필요", "생략"]
                .iter()
                .any(|w| after.starts_with(w))
        })
    })
}

/// The line says the paper is left out only with the applicant's consent
/// ("동의할 경우 제출생략가능한 서류", "동의한 경우 등본 제출 불필요"): without
/// it, the applicant submits. "사전 동의 필요" says no such thing.
fn waived_with_consent(line: &str) -> bool {
    let line = compact(line);
    line.split_once("동의").is_some_and(|(_, after)| {
        ["생략", "제출불필요", "제출하지않"]
            .iter()
            .any(|w| after.contains(w))
    })
}

/// An official-check line as the papers it names: "공무원 확인 서류: 등본,
/// 초본", or such a title with unread lines under it, gives one item for
/// each, under that title. Every other item comes back as it is.
pub fn official_papers(item: DocumentItem) -> Vec<DocumentItem> {
    if item.role != Role::OfficialCheck || group_role(&item.name) != Role::OfficialCheck {
        return vec![item];
    }
    let (label, content) = item
        .name
        .split_once([':', '：'])
        .unwrap_or((&item.name, ""));
    let below = item
        .description
        .iter()
        .flat_map(|d| d.lines())
        .skip(usize::from(item.group.is_some()));
    let papers: Vec<String> = comma_parts(content)
        .into_iter()
        .chain(below.map(str::to_owned))
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
        .collect();
    if papers.is_empty() {
        return vec![item];
    }
    let label = label.trim();
    let title = match &item.group {
        Some(group) => format!("{group}: {label}"),
        None => label.to_owned(),
    };
    papers
        .into_iter()
        .map(|name| DocumentItem {
            role: if asks_applicant(&name) || waived_with_consent(&name) {
                Role::Conditional
            } else {
                Role::OfficialCheck
            },
            description: Some(title.clone()),
            is_required: None,
            group: Some(title.clone()),
            name,
        })
        .collect()
}

/// Whether `text` names the `paper` as one to hand in: "주민등록등본" in
/// "구비서류 : 신청서, 등본" or "통장사본 함께 제출". Lines on what officials
/// look up or on what is not needed do not count.
pub fn names_paper(text: &str, paper: &str) -> bool {
    let parts = |line: &str| -> Vec<String> {
        compact(line)
            .replace("또는", ",")
            .split([',', '/', ':', '：', '·', 'ㆍ', '(', ')'])
            .map(str::to_owned)
            .collect()
    };
    let (paper, _) = unbracketed(paper);
    let wanted: Vec<String> = parts(&paper)
        .into_iter()
        .map(|p| {
            p.trim_end_matches('등')
                .trim_end_matches('부')
                .trim_end_matches(|c: char| c.is_ascii_digit() || c == '각')
                .to_owned()
        })
        .filter(|p| p.chars().count() >= 2 && names_document(p))
        .collect();
    text.lines()
        .filter(|line| group_role(line) != Role::OfficialCheck)
        .filter(|line| !["불필요", "생략"].iter().any(|no| line.contains(no)))
        .flat_map(parts)
        .any(|part| {
            wanted
                .iter()
                .any(|w| part.contains(w.as_str()) || (part == "등본" && w.ends_with("등본")))
        })
}

/// The role of one item, from its own words and its group title. The
/// notice's own "(필수)" or "(선택)" says more than a condition in the line.
fn role(name: &str, group: Option<Role>) -> Role {
    if group == Some(Role::OfficialCheck) || group_role(name) == Role::OfficialCheck {
        return Role::OfficialCheck;
    }
    if nothing_needed(name) {
        return Role::NotNeeded;
    }
    match required(name) {
        Some(false) => return Role::Applicant,
        Some(true) if group != Some(Role::Conditional) => return Role::Applicant,
        _ => {}
    }
    let name = name.trim();
    let (outside, inside) = unbracketed(name);
    let label = outside.split_once([':', '：']).map(|(label, _)| label);
    // The condition is the whole trailing bracket of one paper (after a list
    // or an alternative it may be the last one's alone, unless it names the
    // person: "등록증 및 자격증 사본(해당자)"), a leading bracket, or the
    // label before a colon.
    let several = outside.contains("또는") || outside.contains(" 및 ");
    let trailing = name.ends_with(')')
        && !outside.contains(',')
        && inside.last().is_some_and(|part| {
            condition(part, true) && (!several || compact(part).starts_with("해당자"))
        });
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
/// 없음", "신청없이 자동적으로 제공", "개인 신청 불필요"), and nothing else in
/// it: no way to apply all the same ("방문 신청 : 주민센터", "동주민센터에
/// 신청하시면") and no paper that brings the benefit ("계약서 제출시
/// 자동지급"). A school or an office applying is no way for the applicant.
pub fn needs_no_application(text: &str) -> bool {
    let t = compact(text);
    let mut denied = false;
    for (at, word) in t.match_indices("신청") {
        let after = &t[at + word.len()..];
        let near: String = after.chars().take(6).collect();
        if ["없", "불필요", "불요"].iter().any(|no| near.contains(no)) {
            denied = true;
        } else if t[..at].ends_with("방문")
            || t[..at].ends_with("온라인")
            || after.starts_with("하시면")
        {
            return false;
        }
    }
    denied && !t.contains("제출시")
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
/// cases, and a sentence is not a list. `None` too when the text is in
/// titled parts ("<구매방법>", "<가맹점 등록>"), as the line speaks for one of
/// them, or asks for an application form the line leaves out.
pub fn in_application(text: &str) -> Option<DocumentList> {
    let values = labelled(text);
    let [(value, line)] = values.as_slice() else {
        return None;
    };
    let titled = |l: &&str| bracketed(l.trim());
    if text.lines().filter(titled).count() >= 2 {
        return None;
    }
    let names_form = |t: &str| {
        t.match_indices("신청서")
            .any(|(at, form)| !t[at + form.len()..].starts_with('류'))
    };
    if names_form(text) && !names_form(value) {
        return None;
    }
    if value.matches('(').count() != value.matches(')').count() {
        return None;
    }
    let mut items: Vec<DocumentItem> = Vec::new();
    for part in comma_parts(value) {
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

/// `text` split at the commas outside brackets.
fn comma_parts(text: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut depth = 0i32;
    for c in text.chars() {
        depth += i32::from(c == '(') - i32::from(c == ')');
        if c == ',' && depth <= 0 {
            parts.push(String::new());
        } else {
            parts.last_mut().expect("one part").push(c);
        }
    }
    parts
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
    if uncommon_symbol(s) || names_numbers(s) {
        return None;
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

/// The whole line in "<…>" or "[…]".
fn bracketed(line: &str) -> bool {
    (line.starts_with('<') && line.ends_with('>')) || (line.starts_with('[') && line.ends_with(']'))
}

/// "<공통제출서류>", "[추가서류]", "제출서류:", "1차 제출서류": a section
/// title, not a document. A titled entry with a note ("추가서류(필요시)(선택)")
/// is an item the user prepares.
fn heading(name: &str) -> bool {
    let n = name.trim();
    if bracketed(n) {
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

/// "공통서류", "공통 서류(주거안정비 신청)": the title of the papers every
/// applicant of the notice brings.
fn common_title(name: &str) -> bool {
    let (outside, _) = unbracketed(name);
    outside.contains("공통") && outside.trim_end().ends_with("서류") && only(&outside, PLAIN)
}

/// How many of the numbered papers are enough: "①~③ 중 택1".
const CHOICE: &[&str] = &[
    "①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩", ",", "~", "∼", "～", "〜", "중", "택", "1",
    "2", "3",
];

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
    // So does "①~③ 중 택1".
    let n = match n.find(is_circled_number) {
        Some(at) if names_numbers(&n[at..]) && only(&n[at..], CHOICE) => n[..at].trim_end(),
        _ => n,
    };
    n.ends_with("서류")
}

fn required(name: &str) -> Option<bool> {
    let n = name.trim();
    let marked = |marks: [&str; 2]| marks.iter().any(|m| n.starts_with(m) || n.ends_with(m));
    if marked(["(필수)", "[필수]"]) {
        Some(true)
    } else if marked(["(선택)", "[선택]"]) {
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
/// without lines under them stay items. A "*" line amid
/// the papers (their mark stands before it and after it) is a note to the
/// one it follows, never a title.
fn group_kind(pieces: &[(&str, Option<Mark>)]) -> Option<Mark> {
    let mut kinds: Vec<Mark> = Vec::new();
    let mut star_is_note = false;
    for (i, (_, m)) in pieces.iter().enumerate() {
        if let Some(m) = m.filter(|m| *m != Mark::Note && !kinds.contains(m)) {
            kinds.push(m);
            if m == Mark::Symbol('*') {
                let next = pieces[i + 1..].iter().find_map(|(_, next)| *next);
                star_is_note = next.is_some_and(|n| n != m && kinds.contains(&n));
            }
        }
    }
    kinds.retain(|m| *m != Mark::Symbol('*') || !star_is_note);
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

/// A number of copies, "1부", "각 1부".
fn copies(word: &str) -> bool {
    word.trim_matches('.').strip_suffix('부').is_some_and(|n| {
        !n.is_empty()
            && n.trim_start_matches('각')
                .chars()
                .all(|c| c.is_ascii_digit())
    })
}

/// Whether a line has a paper among its words ("신청서 1부, 통장사본 1부,"):
/// only "증명서 발급 시" speaks of a paper without asking for it.
fn asks_for_papers(line: &str) -> bool {
    line.split(|c: char| c.is_whitespace() || ",/()[]「」:：".contains(c))
        .any(|word| names_document(word) && !word.ends_with("서류") || copies(word))
        && !["시", "경우"]
            .iter()
            .any(|end| line.trim_end().ends_with(end))
}

/// "신청서, 신분증 사본 각 1부" names papers as one paper does, and
/// "대리인, 외국인인 경우 가족관계증명서" one paper with its case before it.
/// `copied`: so does "사업장 전경 및 투자설비 등 현장 사진 1부".
fn is_paper(line: &str, copied: bool) -> bool {
    let line = line.trim_end_matches(['.', '*']);
    let (outside, _) = unbracketed(line);
    let outside: Vec<char> = outside.trim().chars().collect();
    let end: String = outside[outside.len().saturating_sub(40)..].iter().collect();
    names_document(&end)
        || copied && end.split_whitespace().last().is_some_and(copies)
        || comma_parts(line)
            .iter()
            .all(|part| names_document(part.trim()))
}

/// An item that is only a title ("공통", "방문신청", "1. 본인이 신청") over
/// lines that name papers, as those papers under that title. Every other
/// item comes back as it is: a paper with details, a title whose lines name
/// no paper. A line that names none stays with the paper above it.
/// `common`: the notice lists its common papers under a title of their own.
/// `titles`: see [`read`].
fn titled_papers(item: DocumentItem, common: bool, titles: bool) -> Vec<DocumentItem> {
    // "공통서류" over papers is their title, not one paper more.
    let title_only = titles && (heading(&item.name) || common_title(&item.name));
    // "소득증빙서류" and "신분증(아래 중 1개)" are papers whatever stands below.
    // So is "신청서 1부, 통장사본 1부," written over a further paper.
    if (names_document(&item.name) && !title_only)
        || asks_for_papers(&item.name)
        || !matches!(item.role, Role::Applicant | Role::Conditional)
    {
        return vec![item];
    }
    let lines: Vec<&str> = item
        .description
        .iter()
        .flat_map(|d| d.lines())
        .skip(usize::from(item.group.is_some()))
        .collect();
    let paper = |line: &str| is_paper(line, titles);
    // "신청인 제출서류" straight under the title says no more than it does
    // ("신청자" may stand beside "담당자"). "공통서류" there points to the
    // common papers, which have their own title in the same list.
    let mut lines = lines;
    if lines.len() > 1
        && names_nothing(lines[0])
        && lines[0].ends_with("서류")
        && (!titles || common || !common_title(lines[0]))
    {
        lines.remove(0);
    }
    // Further down it is a title of its own. The marks that tell what it
    // covers are gone here, so the item stays whole.
    if lines
        .iter()
        .any(|line| heading(line) || names_nothing(line))
    {
        return vec![item];
    }
    // The first line decides too: text that explains the title comes first.
    let papers = lines.iter().filter(|line| paper(line)).count();
    if !lines.first().is_some_and(|line| paper(line)) || papers * 2 < lines.len() {
        return vec![item];
    }
    let name = item.name.trim_end_matches([':', '：']).trim();
    let title = match &item.group {
        Some(group) => format!("{group}: {name}"),
        None => name.to_owned(),
    };
    let title_role = match (item.role, group_role(name)) {
        (Role::Conditional, _) | (_, Role::Conditional) => Role::Conditional,
        _ => Role::Applicant,
    };
    let mut out: Vec<DocumentItem> = Vec::new();
    // "공무원 확인가능 서류" over the last papers: officials look those up.
    let mut checked: Option<String> = None;
    for (at, line) in lines.iter().copied().enumerate() {
        if at + 1 < lines.len() && group_title(line) && group_role(line) == Role::OfficialCheck {
            let line = line.trim_start_matches(['O', 'o']).trim_start();
            checked = Some(format!("{title}: {line}"));
            continue;
        }
        if let (Some(title), true) = (&checked, paper(line)) {
            out.push(DocumentItem {
                role: role(line, Some(Role::OfficialCheck)),
                is_required: required(line),
                description: Some(title.clone()),
                group: Some(title.clone()),
                name: line.to_owned(),
            });
            continue;
        }
        match out.last_mut() {
            Some(above) if !paper(line) => {
                let details = above.description.get_or_insert_with(String::new);
                details.push('\n');
                details.push_str(line);
            }
            _ => out.push(DocumentItem {
                role: role(line, Some(title_role)),
                // "선택" over the papers says it of each.
                is_required: required(line).or(match compact(name).as_str() {
                    "선택" | "선택서류" => Some(false),
                    _ => item.is_required,
                }),
                description: Some(title.clone()),
                group: Some(title.clone()),
                name: line.to_owned(),
            }),
        }
    }
    out
}

/// The checklist of a documents text, or `None` when it is not a list. The
/// papers under titles of any mark are listed only when that reading is clear:
/// every item it adds is a paper by its own words and no title was in doubt.
/// Else the text is read by its one item mark.
pub fn split(text: Option<&str>) -> Option<DocumentList> {
    let text = readable(text?).replace("\r\n", "\n").replace('\r', "\n");
    let (plain, _) = read(&text, false);
    let (titled, sure) = read(&text, true);
    let known = |item: &DocumentItem| {
        let mut items = plain.iter().flat_map(|list| &list.items);
        items.any(|old| {
            old.name.trim_end_matches([' ', ':', '：']) == item.name
                // A title with its papers in its own lines adds none.
                || old.group.as_ref() == Some(&item.name)
        })
    };
    // "… 경우 추가서류" is a title, whatever stands before it, and
    // "(보증인의 신분증 사본 첨부), 가족관계증명서" the rest of a sentence.
    let a_paper = |name: &str| {
        let parts = comma_parts(name);
        is_paper(name, true)
            && !name.split_whitespace().last().is_some_and(heading)
            && !parts
                .iter()
                .any(|part| unbracketed(part).0.trim().is_empty())
    };
    let clear = |list: &DocumentList| {
        let mut items = list.items.iter();
        items.all(|item| known(item) || a_paper(&item.name))
    };
    if sure && titled.as_ref().is_some_and(clear) {
        titled
    } else {
        plain
    }
}

/// One reading of a documents text, and whether every title in it was plain.
/// `titles`: papers whose mark is not the item mark are read under their
/// titles; else only the pieces with the item mark are items.
fn read(text: &str, titles: bool) -> (Option<DocumentList>, bool) {
    let mut sure = true;
    // (piece, split off inside a line, first after a blank line)
    let mut raw: Vec<(&str, bool, bool)> = Vec::new();
    let mut blank = false;
    for line in text.lines() {
        let parts = pieces(line).into_iter().enumerate();
        for (i, piece) in parts.filter(|(_, p)| !p.trim().is_empty()) {
            raw.push((piece, i > 0, std::mem::take(&mut blank)));
        }
        blank |= line.trim().is_empty();
    }
    let marked_pieces: Vec<(&str, Option<Mark>)> =
        raw.iter().map(|(p, _, _)| (*p, mark(p))).collect();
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
    // How many items stood before the heading line that set `under`, when it
    // states a condition: a blank line after an item of its own closes it, so
    // that "[…인 경우]" does not reach the general papers after it.
    let mut headed: Option<usize> = None;
    // The item later unmarked lines describe; a group title or a heading
    // line ends it.
    let mut current: Option<usize> = None;
    // The mark of the papers straight under a title, when it is not the item
    // mark: "- 출생증명서" under "○ 신청인 제출서류" in a text whose items are
    // "1." and "2.".
    let mut opened: Option<Mark> = None;
    // The mark of the heading line that set `under`.
    let mut title_mark: Option<Mark> = None;
    // An entry over group titles ("○ 근로활동불가 모형" over "1. 공통서류" and
    // "2. 추가서류") with its mark: it opens their names.
    let mut outer: Option<(Mark, String)> = None;
    let mut outers: Vec<String> = Vec::new();
    // The mark of the last item.
    let mut last_mark: Option<Mark> = None;
    // An inline ※ note that ends with (필수)/(선택) marks the item it follows.
    let mut marked: Vec<(usize, bool)> = Vec::new();
    // Items whose own note asks the applicant for them in some case.
    let mut asked: Vec<usize> = Vec::new();
    for (index, (piece, inline, after_blank)) in raw.into_iter().enumerate() {
        let cleaned = clean_item(piece);
        if cleaned.is_empty() {
            continue;
        }
        let m = marked_pieces[index].1;
        if m == Some(Mark::Note) {
            if let (true, Some(flag), false) = (inline, required(&cleaned), items.is_empty()) {
                marked.push((items.len() - 1, flag));
            }
            if waived_with_consent(&cleaned) {
                // Said of every paper under the title.
                asked.extend((0..items.len()).filter(|i| items[*i].2 == under));
            } else if let (Some(item), true) = (current, asks_applicant(&cleaned)) {
                asked.push(item);
            }
            list.notes.push(cleaned);
            continue;
        }
        if outer.as_ref().is_some_and(|(mark, _)| m == Some(*mark)) {
            outer = None;
            under = None;
        }
        if is_group_title(index) {
            let above = current.filter(|_| titles).filter(|i| {
                let (name, lines, title) = &items[*i];
                lines.is_empty()
                    && title.is_none()
                    && !names_document(name)
                    && !asks_for_papers(name)
                    && !name.contains(':')
            });
            if let (Some(i), Some((mark, false))) =
                (above, last_mark.map(|k| (k, Some(k) == group)))
            {
                let (name, _, _) = items.remove(i);
                outers.push(name.clone());
                outer = Some((mark, name));
            }
            current = None;
            opened = None;
            title_mark = None;
            under = Some(match &outer {
                Some((_, over)) => format!("{over}: {cleaned}"),
                None => cleaned,
            });
            headed = None;
            continue;
        }
        // The next piece of another mark, when it is the next one at all.
        let below = marked_pieces[index + 1..]
            .iter()
            .find(|(_, next)| *next != Some(Mark::Note))
            .filter(|(_, next)| next.is_some() && *next != m);
        let own = titles && m.is_some() && m != primary && m != group;
        let first_seen = |mark: Option<Mark>| marked_pieces.iter().position(|(_, m)| *m == mark);
        // "○ 전세보증금반환보증 보증료 지원" stands like a title and has the
        // word of a paper.
        sure &= !(own && m == title_mark && below.is_some() && asks_for_papers(&cleaned));
        if own
            && (m == title_mark
                || (opened.is_some()
                    && !cleaned.contains(':')
                    && first_seen(m) < first_seen(opened)))
            && below.is_some()
            && !asks_for_papers(&cleaned)
        {
            // "○ 사망" after "○ 공통서류" and its papers: the next title.
            current = None;
            opened = None;
            headed = None;
            under = Some(cleaned);
            continue;
        }
        // The lines straight under the title, when a paper is among them or
        // among what stands below the first ("맞벌이가정" over its papers).
        // "보건소에서" ends like "신청서" and is a place.
        let names_one = |p: &str| asks_for_papers(&clean(p).replace("에서 ", " "));
        let mut run = marked_pieces[index..]
            .iter()
            .take_while(|(_, next)| *next == m || matches!(next, None | Some(Mark::Note)));
        if own
            && current.is_none()
            && under.is_some()
            && (run.any(|(p, next)| *next == m && names_one(p))
                || below.is_some_and(|(p, next)| *next != primary && names_one(p)))
        {
            opened = m;
        }
        let starts_item = match primary {
            _ if opened.is_some() && m == opened => true,
            Some(kind) => m == Some(kind) || (m.is_some() && m == group),
            // No bullets at all: one item per line.
            None => true,
        };
        if starts_item {
            if after_blank && headed.is_some_and(|before| items.len() > before) {
                under = None;
                headed = None;
            }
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
            last_mark = m;
            if m == primary {
                opened = None;
            }
        } else if heading(&cleaned) && (m.is_none() || titles && current.is_none()) {
            // "<해당 세대 제출>": a heading line describes no item; it
            // qualifies the items after it, as a group title does.
            current = None;
            opened = None;
            title_mark = m.or(title_mark);
            let title = cleaned
                .trim_matches(|c| matches!(c, '<' | '>' | '[' | ']'))
                .trim_end_matches(|c| titles && matches!(c, ' ' | ':' | '：'))
                .trim();
            headed = (group_role(title) == Role::Conditional).then_some(items.len());
            under = Some(title.to_owned());
        } else if let Some(description) = current.and_then(|i| items.get_mut(i)) {
            description.1.push(cleaned);
        }
        // Text before the first item (an intro or a heading) is not a
        // document; the raw text is still served.
    }
    let roles: Vec<Role> = items
        .iter()
        .enumerate()
        .map(|(index, (name, _, title))| {
            let role = role(name, title.as_deref().map(group_role));
            let submitted = asks_applicant(name) || waived_with_consent(name);
            // An unread title with papers of its own is judged by them
            // ([`official_papers`]).
            let title_line = group_role(name) == Role::OfficialCheck;
            if role == Role::OfficialCheck && !title_line && (submitted || asked.contains(&index)) {
                Role::Conditional
            } else {
                role
            }
        })
        .collect();
    list.items = items
        .into_iter()
        .enumerate()
        // A heading over papers is the title of those papers, and
        // "최종학력증명서 :" is the paper its lines explain.
        .filter(|(_, (name, lines, title))| {
            let first = lines.get(usize::from(title.is_some()));
            !heading(name)
                || titles
                    && first.is_some_and(|line| {
                        // "접수부서 : 보건소" names an office.
                        let said = line.rsplit([':', '：']).next().unwrap_or(line);
                        asks_for_papers(name) || asks_for_papers(said) || names_document(line)
                    })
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
            name: name
                .trim_end_matches(|c| titles && matches!(c, ' ' | ':' | '：'))
                .to_owned(),
        })
        .collect();
    // A name listed twice is one item (the first, with its details), unless
    // only the later one is the applicant's: a paper officials look up for an
    // online application may be one to bring on a visit.
    let ours = |item: &DocumentItem| matches!(item.role, Role::Applicant | Role::Conditional);
    // A title over papers is no paper, and what two entries of the text ask
    // for ("모형 A", "모형 B") is asked of each.
    let entry = |item: &DocumentItem| {
        let group = item.group.as_deref()?;
        outers.iter().position(|o| {
            group
                .strip_prefix(o.as_str())
                .is_some_and(|rest| rest.starts_with(": "))
        })
    };
    let mut once: Vec<DocumentItem> = Vec::new();
    for item in std::mem::take(&mut list.items) {
        match once.iter_mut().find(|kept| {
            kept.name == item.name && !heading(&item.name) && entry(kept) == entry(&item)
        }) {
            Some(kept) if ours(&item) && !ours(kept) => *kept = item,
            Some(_) => {}
            None => once.push(item),
        }
    }
    // One paper under two titles is asked of two kinds of applicant: both stay.
    let common = once.iter().any(|item| {
        item.group.as_deref().is_some_and(common_title)
            || (common_title(&item.name) && item.description.is_some() && item.group.is_none())
    });
    list.items = once
        .into_iter()
        .flat_map(|item| titled_papers(item, common, titles))
        .collect();
    // A title without lines of its own is no paper, but it counted as an
    // entry: "신청인 제출서류" over one line of papers is still a list.
    let entries = list.items.len();
    list.items.retain(|item| {
        let lines = item.description.iter().flat_map(|d| d.lines()).count();
        lines > usize::from(item.group.is_some()) || !names_nothing(&item.name)
    });
    let list = (entries >= 2 && !list.items.is_empty()).then_some(list);
    (list, sure)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(text: &str) -> Vec<String> {
        split(Some(text))
            .map(|l| l.items.into_iter().map(|i| i.name).collect())
            .unwrap_or_default()
    }

    /// Production 2026-12-24: 584 titles in 297 notices stood as papers to
    /// prepare, with the papers in their description only.
    #[test]
    fn a_title_over_papers_gives_the_papers() {
        let names = |text: &str| -> Vec<(String, Option<String>)> {
            split(Some(text))
                .unwrap()
                .items
                .into_iter()
                .map(|i| (i.name, i.group))
                .collect()
        };
        let under = |name: &str, group: &str| (name.to_owned(), Some(group.to_owned()));
        assert_eq!(
            names("○ 공통\n - 신청서 1부\n - 통장사본\n○ 해당자\n - 가족관계증명서\n   세대가 다른 경우"),
            [
                under("신청서 1부", "공통"),
                under("통장사본", "공통"),
                under("가족관계증명서", "해당자"),
            ]
        );
        let list = split(Some(
            "○ 공통\n - 신청서 1부\n○ 해당자\n - 가족관계증명서\n   세대가 다른 경우",
        ))
        .unwrap();
        assert_eq!(list.items[1].role, Role::Conditional);
        assert_eq!(
            list.items[1].description.as_deref(),
            Some("해당자\n세대가 다른 경우")
        );
        // Each kind of applicant keeps its own paper.
        assert_eq!(
            names("○ 독립유공자\n - 국가보훈등록증\n○ 참전유공자\n - 국가보훈등록증"),
            [
                under("국가보훈등록증", "독립유공자"),
                under("국가보훈등록증", "참전유공자")
            ]
        );
        // The case a paper is for stays with that paper.
        assert_eq!(
            names("○ 공통\n - 통장사본\n - 대리인, 외국인인 경우 가족관계증명서(해당자)\n○ 신분증"),
            [
                under("통장사본", "공통"),
                under("대리인, 외국인인 경우 가족관계증명서(해당자)", "공통"),
                ("신분증".to_owned(), None)
            ]
        );
        // A title among the lines is never dropped as a paper.
        assert_eq!(
            split(Some("1. 온라인 신청: 통장사본\n2. 방문 신청\n○ 필수: 신분증\n○ 신청인 제출서류\n- 통장사본"))
                .unwrap()
                .items[1]
                .description
                .as_deref(),
            Some("필수: 신분증\n신청인 제출서류\n통장사본")
        );
        // Papers written in one item are papers, whatever paper follows.
        assert_eq!(
            names("○ 신청서 1부, 참전유공자증 사본 1부,\n - 가족관계증명서 1부\n○ 위임장 1부\n - 위임자 신분증\n○ 증명서 발급 시\n - 신분증"),
            [
                ("신청서 1부, 참전유공자증 사본 1부,".to_owned(), None),
                ("위임장 1부".to_owned(), None),
                under("신분증", "증명서 발급 시"),
            ]
        );
        // A paper keeps its details, and a title over no paper its words.
        assert_eq!(
            names("○ 신분증\n - 주민등록증\n○ 보장항목별 안내\n - 상담센터 문의"),
            [
                ("신분증".to_owned(), None),
                ("보장항목별 안내".to_owned(), None)
            ]
        );
    }

    /// 1b61602e, cc3f863a: the sign goes, the papers over it stay.
    #[test]
    fn an_uncommon_symbol_is_removed_but_builds_no_list() {
        let names = |text| -> Vec<String> {
            let list = split(Some(text)).unwrap();
            list.items.into_iter().map(|i| i.name).collect()
        };
        assert_eq!(
            names("보험금청구서, 신분증\n▼대리수령 시 추가 서류\n위임장"),
            ["보험금청구서, 신분증", "대리수령 시 추가 서류", "위임장"]
        );
        assert_eq!(
            names("2. 방문신청\nO 신청인 제출서류\n - 신분증\n - 통장사본"),
            ["신분증", "통장사본"]
        );
    }

    /// 6680544b (출산지원금 지원), the whole text: the papers straight under a
    /// title whose mark is not that of the items were nowhere.
    #[test]
    fn papers_under_a_title_are_listed_whatever_their_mark() {
        let list = split(Some("1. 온라인 신청: 별도 구비서류 없음\r\n\r\n2. 방문신청\r\n  ○ 필수: 신분증(외국인인 경우 외국인등록증)\r\n\r\n  ○ 신청인 제출서류\r\n    - 출생증명서\r\n    - 통장사본\r\n\r\n  ○ 공무원 확인가능 서류(신청인 미제출 서류)\r\n    - 주민등록등본\r\n    - 기본증명서(상세)\r\n    - 가족관계증명서\r\n    - 외국인등록사실증명서\r\n   ※ 행정정보공동이용 사전 동의 필요")).unwrap();
        let has = |group: &str, name: &str| {
            let mut items = list.items.iter();
            assert!(items.any(|i| i.group.as_deref() == Some(group) && i.name == name));
        };
        for name in ["출생증명서", "통장사본"] {
            has("신청인 제출서류", name);
        }
        has("공무원 확인가능 서류(신청인 미제출 서류)", "주민등록등본");
    }

    /// Whole texts whose titles cannot be told from their papers: they are
    /// read by their one item mark, with fewer papers and none wrong.
    #[test]
    fn a_doubtful_title_adds_no_papers() {
        let cases: [(&str, &[&str]); 5] = [
            // 89098a01: a title "2-1) … 추가서류" would be a paper, and its papers asked of everybody.
            ("○ 공통서류\r\n- 보험금 청구서\r\n- 사고경위서 \r\n- 개인정보처리동의서\r\n- 사고자 기준 주민등록 등본 또는 초본(주소변동 및 전출입 일자 표시)\r\n  ※외국인은 외국인등록 사실증명서(체류지 변동 포함)\r\n- 신분증 사본(공제금 수령인)\r\n- 통장 사본(공제금 수령인)\r\n- 기타 담보별 청구 서류\r\n [사고사자 미성년자인 경우]\r\n-  미성년자 본인의 기본증명서 및 가족관계증명서, 법정대리인(부모 중 대표 1인에 위임 시 위임장 및 위임하는 자의 인감증명서)의 신분증 사본 통장 사본\r\n\r\n○ 사망\r\n 1) 필수서류\r\n  - 사망진단서(시체검안서)\r\n  - 제적등본(여성의 경우 배우자 기준)\r\n  - 혼인관계증명서(상세)\r\n  - 가족관계 증명서(상세)\r\n  - 입건 전 조사 결과보고서\r\n  - 기타 상해 입증 서류\r\n 2-1) 다수의 법정상속인 중 1인이 대표로 수령하는 경우 추가서류\r\n  - 위임장(인감도장 날인 또는 본인 서명)\r\n  - 위임자 인감증명서 또는 본인서명사실확인서(서명한 경우)\r\n  - 위암자 모두의 개인(신용)정보 처리 동의서\r\n 2-2) 개명, 친권, 주민등록번호 변동 등이 발생한 법정상속인의 경우\r\n  - 각 공제수익자(법정상속인)의 기본증명서\r\n\r\n○ 후유장해\r\n 1) 필수서류 \t\r\n  - 입건 전 조사결과 보고서\r\n  - (교통)사고사실확인원(입건 전 조사결과 보고서 발급 불가 시) \r\n  - 기타 상해입증서류\r\n[1번과 2번 중 택 1]\r\n 1. 후유장해 진단서(AMA식) : 약관상 장해분류표에 따른 장해판정 필요 \r\n  - 장해진단명 및 발생시기 \r\n  - 장해의 내용과 그 정도 \r\n  - 사고와의 인과관계 및 사고의 관여도 \r\n  - 향후 치료의 문제 및 호전도 등\r\n 2. (일반)진단서로 대체가 가능한 경우 \r\n  - 만성신부전 : 혈액투석(최초 투석일, 환자 상태 기재) \r\n  - 사지절단(절단부위 명시) : X-RAY 영상CD \r\n  - 인공관절치환술(치환일자, 부위 명시) : 수술 기록지 \r\n  - 신장·안구적출(적출일자, 부위 명시) : 수술 기록지 \r\n  - 장기전절제(절제일자, 부위 명시) : 수술 기록지", &["후유장해 진단서(AMA식) : 약관상 장해분류표에 따른 장해판정 필요", "(일반)진단서로 대체가 가능한 경우"]),
            // 92c727d0: "보증보험" papers would stand under the title before theirs.
            ("□ 신청인제출서류\r\n ○ 공통서류\r\n※ 서식은 공고문(아래 링크)에서 다운로드하여 작성\r\nhttps://www.incheon.go.kr/IC010101/view?nttNo=2046421\r\n\r\n 1. 신청서(서식1)       \r\n 2. 개인정보 수집·이용 등 동의서(서식3)\r\n 3. 주민등록등본(주민등록번호 전부 포함 제출, 1개월 내 발급)\r\n 4. 전세사기피해자등 결정문 사본(이자신청 제외)\r\n 5. 신청인 통장 사본\r\n 6. 신분증      ※ 대리인 방문시 대리인 신분증, 신청인 신분증(사본) 지참\r\n 7. 위임장(서식4) ※ 대리인 방문시 해당\r\n \r\n○ 월세     ※ 새로운 민간주택으로 이사한 자 신청(공공주택은 해당없음)\r\n  1. 가족관계증명서(주민등록번호 전부 포함 제출, 1개월 내 발급) \r\n   - 본인 기준, 부 기준, 모 기준 각 1부\r\n  2. 임대차(월세)계약서 사본(임대차계약신고필증 또는 확정일자 포함)\r\n  3. 월세납부 증빙서류(계좌이체확인증, 카드결제 또는 인터넷 결제내역), 임대인 발행 영수증\r\n  4. 행정정보 공동이용 신청서(서식5)\r\n\r\n○  전세피해임차인 버팀목대출 이자 지원     ※ 전세피해임차인 버팀목 신규 또는 대환대출만 해당\r\n  1. 대출사실확인서(은행에서 발행한 금융거래확인서 제출)\r\n  2. 대출이자납부 증빙서류 (대출이자납부내역서 등) \r\n  3. 행정정보 공동이용 신청서(서식5)\r\n\r\n○ 전세보증금반환보증 보증료 지원\r\n  1. 전세보증금반환보증 가입보증서 사본(보증기관에서 발행한 확인서)\r\n  2. 전세보증금반환 보증료 납부 증빙서류(카드영수증, 현금영수증 등)\r\n     * HUG와 SGI의 경우 보증서에 보증료 기재되어 있어 별도 증빙서류 불필요\r\n  3. 임대차(월세)계약서 사본(임대차계약신고필증 또는 확정일자 포함)\r\n\r\n□  공무원 확인가능 서류\r\n  - 주민등록등본  ( ※ 행정정보공동이용 사전동의 필요)", &["신청서(서식1)", "개인정보 수집·이용 등 동의서(서식3)", "주민등록등본(주민등록번호 전부 포함 제출, 1개월 내 발급)", "전세사기피해자등 결정문 사본(이자신청 제외)", "신청인 통장 사본", "신분증", "위임장(서식4)", "가족관계증명서(주민등록번호 전부 포함 제출, 1개월 내 발급)", "임대차(월세)계약서 사본(임대차계약신고필증 또는 확정일자 포함)", "월세납부 증빙서류(계좌이체확인증, 카드결제 또는 인터넷 결제내역), 임대인 발행 영수증", "행정정보 공동이용 신청서(서식5)", "대출사실확인서(은행에서 발행한 금융거래확인서 제출)", "대출이자납부 증빙서류 (대출이자납부내역서 등)", "전세보증금반환보증 가입보증서 사본(보증기관에서 발행한 확인서)", "전세보증금반환 보증료 납부 증빙서류(카드영수증, 현금영수증 등)"]),
            // cd90b632: "[주거증빙]" and an explanation would be papers.
            ("- 신청서 및 서약서, 동의서\r\n- [주거증빙] \r\n   (전   세) 주택계약서(확정일자 必) 사본 또는 전세권 설정 등기\r\n   (매   입) 주택계약서 사본 또는 부동산등기부등본\r\n [대출증빙] 금융권 발행 주택자금대출 확인서류\r\n   → 관련서류를 통해 대출의 용도, 금액, 잔액, 기간, 이자납부내역\r\n      (당해연도) 확인이 가능한 것\r\n-  [무주택증빙]  ※ 미성년자를 포함한 모든 세대원 각 1부 제출\r\n   (전   세) 전국 기준 재산세(주택), 취득세(부동산) 미과세증명서\r\n   (매   입) \r\n    · 주택소유자 : 전국기준 재산세(주택), 취득세(부동산) 미과세증명서,\r\n      충북 기준(보은군 제외) 재산세(주택), 취득세(부동산) 미과세증명서,\r\n      보은군 기준 재산세(주택), 취득세(부동산) 과세증명서\r\n    · 주택소유자 외 : 전국기준 재산세(주택), 취득세(부동산) 미과세증명서\r\n- [소득증빙] 건강·장기요양보험료 납부확인서, 자격득실확인서\r\n- [지원대상자] 통장사본 및 신분증 사본", &["신청서 및 서약서, 동의서", "[소득증빙] 건강·장기요양보험료 납부확인서, 자격득실확인서", "[지원대상자] 통장사본 및 신분증 사본"]),
            // 2ccde4f0: the report after the work would be a paper.
            ("❍ 사업신청 : 읍면사무소로 신청 \r\n \r\n❍신청인 제출 서류 \r\n    - 공통 : ①신청서 ②견적서(타견적 포함) \r\n    - 작목반 : 작목반 관리카드(2025. 9월 기준) 및 회원별 신청내역\r\n    - 영농조합법인 : 사업자등록증, 법인등기부등본 및 회원별 신청내역\r\n    - 가공식품업체 : 사업자등록증, 식품허가증, 주요1품목 원재료 원산지 증명서(증명서 없는 경우 원재료 제공자 거래(판매)확인서), 매출증빙서류(재무재표 또는 부가가치세 과세표준증명원)  \r\n\r\n❍ 공무원 확인가능 서류\r\n    - 없음 \r\n\r\n\r\n  ❍ 완료보고\r\n    - 사업완료 후에 해당 읍면에서는 납품된 포장재 물량을 현지 확인→ 공급 당일 검수확인서 작성(상하차 차량사진 필수)\r\n    - 구비서류 : 정산보고서, 청구서, 통장사본, 전자세금계산서, 제작·구입계약서, 자부담입금확인서, 공급·검수확인서, 사진대지, 업체사업자등록증 등", &["신청서", "견적서(타견적 포함)"]),
            // fa332eea: where to apply would be a paper.
            ("- 긴급돌봄 신청은 해당 읍, 면, 동 행정복지센터로 접수 \r\n- 구비서류\r\n · 사회보장급여(사회서비스이용권) 신청서\r\n · 개인정보 수집 및 이용·제공 동의서 \r\n · 사회서비스 이용자 준수사항 안내확인 동의서\r\n · 신청 당사자의 신분증\r\n · 신청 자격요건 필요 서류 등 \r\n  * 자세한 사항은 지자체(읍 · 면 · 동)에 문의", &[]),
        ];
        for (text, listed) in cases {
            assert_eq!(names(text), listed);
        }
    }

    /// 88c33a9f (서울시 난임부부 시술비 지원), the whole text: what the notice
    /// says under "안내사항" is no paper.
    #[test]
    fn remarks_under_a_title_are_no_papers() {
        let list = split(Some("[기본서류] \r\n 1. 난임부부 시술비 지원 신청서(지정 서식_ 온라인 신청 시 해당 정보 입력)\r\n 2. 난임진단서(최초 신청 시 제출 내용 최종 지원 시까지 갈음) \r\n   - 정부 지정 난임시술 의료기관의 난임시술 의사가 발급한 진단서만 인정\r\n   - 체외수정(신선․동결배아)과 인공수정용 진단서는 각 시술별 지원신청 시 따로 제출\r\n   - 사실혼 관계 부부의 경우, 난임진단서없이 신청은 가능하나, 시술 종료 후 비용청구 전까지 진단서를 별도 제출 받아야 함\r\n 3. 부부 모두의 건강보험증 사본(또는 건강보험자격확인서) 각 1부\r\n 4. 주민등록등본(추가 상세 가족관계증명서_부부 거주지가 상이한 경우 부부관계 확인)\r\n 5. 개인정보 제공동의(서), 행정정보 공동이용 동의(서)*\r\n    ※「전자정법」에 따라 행정정보 공동이용 확인 동의 시 3~4 서류 제출 생략\r\n\r\n[추가서류] \r\n 6. 사실혼의 경우 1년 이상 사실상 혼인관계 증빙 서류\r\n   - 당사자 시술동의서, 당사자별 주민등록등본 및 가족관계증명서(상세), 사실혼 관계 증명 공문서(또는 사실혼 확인보증서 및 보증인 신분증 사본) 등\r\n   - 단, 건강보험 적용만을 위한 사실상 혼인관계 인정은 부부 중 최소한 한 명은 건강보험 가입이 되어 있어야 하며, 건강보험 가입자에 한하여 난임시술 급여 적용 가능\r\n 7. 당사자 중 1인의 외국인의 경우(부부 모두 건강보험가입 및 보험료 고지여부가 확인되어야 함)\r\n   - 1년 이상 체류 증빙 자료(외국인등록사실증명 또는 국내거주 신고사실 증명서) 등\r\n\r\n< 안내사항 >\r\n  - 신청정보 허위 기재 시 지원 대상에서 제외, 지급된 지원 비용 환수 조치 함\r\n  - 시술비 지원 후 보건소에서 임신결과, 출산확인(출생아) 등 시술 사후 질문에 대해 성실히 응답해야 함\r\n  - 시술관련 개인정보는 통계 등 정부와 지자체 정책과 관련해서만 활용\r\n  - 본 안내문에 명시되지 않는 내용은 거주지 자치구 보건소 상담 및 문의를 통해 확인 필요")).unwrap();
        assert_eq!(list.items.len(), 7);
        let titled = |i: &DocumentItem| i.group.as_deref() == Some("안내사항");
        assert!(!list.items.iter().any(titled));
        // 9a82799b (임산부 및 영유아 영양제 지원): two ways to apply, no list.
        assert_eq!(split(Some("○ 온라인 신청 : 정부24시\r\n○ 오프라인 신청 :\r\n접수부서 : 주민등록 주소지 관할 읍면동 행정복지센터 및 보건소\r\n구비서류 : 신분증, 산모수첩 또는 임신확인서 지참")), None);
    }

    /// 37b8fcdb (화성시민안전보험), the whole text: the common papers were
    /// nowhere, and every later title only pointed to them.
    #[test]
    fn common_papers_are_listed_under_their_own_title() {
        let text = "○ 공통서류\r\n -  보험금 청구서 및 개인정보 동의서 1부\r\n - 주민등록초본 1부 (외국인의 경우 외국인등록증 1부 및 외국인등록 사실증명서/국내거소신고사실증명서 중 1부)\r\n - 통장사본\r\n - 신분증사본\r\n - 초진의무기록지 또는 의무기록사본(사고 상황 기재)\r\n - 미성년자의 경우 주민등록등본, 보호자(수취인)의 통장사본 및 신분증사본\r\n \r\n○ 상해의료비\r\n  - 공통서류\r\n  - 진료비 영수증 또는 납입확인서(카드영수증 불가)\r\n  -  진료비 세부내역서\r\n  - 진료확인서 또는 진단서(한국질병분류번호 기재)\r\n  - 스쿨존/실버존 교통사고의 경우: 교통사고 사실 확인원\r\n  - 사고 경위에 따라 기관으로부터 사고 확인서 또는 추가 서류 (요청 시)\r\n\r\n○ 상해사망장례비\r\n  - 공통서류\r\n  - 사망진단서 및 시체검안서\r\n  - 기본증명서(사망사실기재, 망인 기준)\r\n  - 장례비 영수증, 화장시설 비용 영수증\r\n  - 그 외 보험금 상속관련 서류 (가족관계증명서, 혼인증명서 등)";
        let list = split(Some(text)).unwrap();
        let shown: Vec<(&str, &str)> = list
            .items
            .iter()
            .map(|i| (i.group.as_deref().unwrap_or(""), i.name.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("공통서류", "보험금 청구서 및 개인정보 동의서 1부"),
                ("공통서류", "주민등록초본 1부 (외국인의 경우 외국인등록증 1부 및 외국인등록 사실증명서/국내거소신고사실증명서 중 1부)"),
                ("공통서류", "통장사본"),
                ("공통서류", "신분증사본"),
                ("공통서류", "초진의무기록지 또는 의무기록사본(사고 상황 기재)"),
                ("공통서류", "미성년자의 경우 주민등록등본, 보호자(수취인)의 통장사본 및 신분증사본"),
                ("상해의료비", "진료비 영수증 또는 납입확인서(카드영수증 불가)"),
                ("상해의료비", "진료비 세부내역서"),
                ("상해의료비", "진료확인서 또는 진단서(한국질병분류번호 기재)"),
                ("상해의료비", "스쿨존/실버존 교통사고의 경우: 교통사고 사실 확인원"),
                ("상해의료비", "사고 경위에 따라 기관으로부터 사고 확인서 또는 추가 서류 (요청 시)"),
                ("상해사망장례비", "사망진단서 및 시체검안서"),
                ("상해사망장례비", "기본증명서(사망사실기재, 망인 기준)"),
                ("상해사망장례비", "장례비 영수증, 화장시설 비용 영수증"),
                ("상해사망장례비", "그 외 보험금 상속관련 서류 (가족관계증명서, 혼인증명서 등)"),
            ]
        );
        // A notice that only points to papers it does not list keeps the words.
        let list = split(Some(
            "○ 상해의료비\n - 공통서류\n - 진료비 영수증\n○ 장례비\n - 공통서류\n - 사망진단서",
        ))
        .unwrap();
        for item in &list.items {
            assert!(item.description.as_deref().unwrap().contains("공통서류"));
        }
    }

    /// cc3f863a, the whole field: the title under "방문신청" asks for nothing
    /// itself, and the papers officials look up are not the applicant's.
    #[test]
    fn titles_inside_a_titled_item_keep_its_papers_apart() {
        let list = split(Some("1. 온라인 신청 : 불가\r\n\r\n2. 방문신청\r\n\r\nO 신청인 제출서류\r\n - 신분증(필수)\r\n - 건강보험자격확인서(기초수급자, 차상위 계층 미해당시)\r\n - 건강보험료납부확인서(기초수급자, 차상위 계층 미해당시)\r\n - 위기사유별 확인서류(건강보험자격득실확인서, 출소증명서 등)\r\n\r\nO공무원 확인가능 서류\r\n - 기초생활수급자 증명서\r\n - 차상위계층확인서")).unwrap();
        let shown: Vec<(&str, Role)> = list
            .items
            .iter()
            .map(|i| (i.name.as_str(), i.role))
            .collect();
        assert_eq!(
            shown,
            [
                ("온라인 신청 : 불가", Role::Applicant),
                ("신분증(필수)", Role::Applicant),
                (
                    "건강보험자격확인서(기초수급자, 차상위 계층 미해당시)",
                    Role::Conditional
                ),
                (
                    "건강보험료납부확인서(기초수급자, 차상위 계층 미해당시)",
                    Role::Conditional
                ),
                (
                    "위기사유별 확인서류(건강보험자격득실확인서, 출소증명서 등)",
                    Role::Applicant
                ),
                ("기초생활수급자 증명서", Role::OfficialCheck),
                ("차상위계층확인서", Role::OfficialCheck),
            ]
        );
        assert_eq!(
            list.items[5].group.as_deref(),
            Some("방문신청: 공무원 확인가능 서류")
        );
    }

    /// 3071850f, the whole field: "증빙서류①~③ 중 택1" is the title of the
    /// papers below it, not a detail of the one above.
    #[test]
    fn a_title_may_say_how_many_of_its_papers_are_enough() {
        let list = split(Some("1순위 : 정서 및 행동에 문제가 있는 자녀의 부모, 임신부 중 정신건강 증진센터, 동주민센터, 자치구 사례관리대상자, 보건소 돌봄서비스 의뢰자\r\n*제출 증빙서류 ①~⑥중 택1\r\n※ 부모인 경우 자녀 명의의 서류 필요   //  임신부인 경우 임신부 본인 명의의 서류 필요\r\n①의사진단서 / 소견서   ②임상심리사 소견서  ③청소년상담사 소견서   ④ 정신건강복지센터장 추천서   ⑤아동청소년심리지원서비스 이용자\r\n⑥정신건강 증진센터 등 의뢰 공문\r\n\r\n2순위 : 부모 스스로 정서상의 문제를 가지고 있는 경우. 우울증 검사 점수가 높거나 산후 우울증을 앓은 경험이 있는 임신부\r\n*부모인 경우 증빙서류①~③ 중 택1\r\n①의사소견서 / 진단서 ②임상심리사 소견서 ③정신건강복지센터장 소견서 \r\n*임신부인 경우 증빙서류 (①, ② 모두 필요)\r\n①임신 중 받았던 우울증 검사 결과지\r\n② 의사진단서(또는 치료 이력을 증빙할 수 있는 서류 등)\r\n\r\n3순위 : 초산인 임신부\r\n*증빙서류 (①, ② 모두 필요)\r\n①임신 확인증\r\n② 주민등록등본(초산 확인용도)")).unwrap();
        let under = |name: &str| {
            let item = list.items.iter().find(|i| i.name == name).unwrap();
            item.group.as_deref().unwrap()
        };
        assert_eq!(under("의사진단서 / 소견서"), "제출 증빙서류 ①~⑥중 택1");
        assert_eq!(
            under("정신건강 증진센터 등 의뢰 공문"),
            "제출 증빙서류 ①~⑥중 택1"
        );
        assert_eq!(
            under("정신건강복지센터장 소견서"),
            "부모인 경우 증빙서류①~③ 중 택1"
        );
        assert_eq!(
            under("임신 중 받았던 우울증 검사 결과지"),
            "임신부인 경우 증빙서류 (①, ② 모두 필요)"
        );
        assert_eq!(under("임신 확인증"), "증빙서류 (①, ② 모두 필요)");
        assert!(list
            .items
            .iter()
            .all(|i| i.name != "~" && i.name != "중 택1"));
    }

    /// c2affb4f, d89cfae4: a range of numbers a line starts with is what it
    /// speaks of.
    #[test]
    fn a_range_of_numbers_at_the_start_stays_whole() {
        let list = split(Some("① 신분증\n② 통장사본\n③ 등본\n * ②~③의 경우 해당하는 자만 제출\n ※ ①~②번 서류는 홈페이지에서 내려 받아 작성")).unwrap();
        assert_eq!(
            list.items[2].description.as_deref(),
            Some("②~③의 경우 해당하는 자만 제출")
        );
        assert_eq!(list.notes, ["①~②번 서류는 홈페이지에서 내려 받아 작성"]);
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
        // Numbers after commas on one line are a list all the same.
        assert_eq!(
            names("① 신청서, ② 이력서, ③ 통장사본"),
            ["신청서,", "이력서,", "통장사본"]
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

    /// Production rows whose papers every applicant hands in, once read as
    /// papers of only some applicants (programme id prefixes in comments).
    #[test]
    fn a_paper_everyone_submits_is_not_conditional() {
        for line in [
            // d56269a9, fd5e130c, 2707d490, f2f1dedd, fb00b009, 80f757de: the first application.
            "난임시술용 진단서(최초 신청시/단 시술유형이 다를 경우 제출)",
            "신분증 또는 주민등록등본 1부(주소지 확인,최초 신청 시)",
            "대상자 본인 명의 입금 통장사본1부(최초 신청 또는 변경 시)",
            "통신요금명세서(최초신청시)",
            "육아휴직확인서(최초 신청 시, 휴직대상아동 변경 시)",
            "사업자 등록증 사본 1부 (최초 신청시, 변동사항 발생시 및 매해 1분기 신청시)",
            "바우처카드 발급 신청서(신규 신청 대상자의 경우)",
            // 8dc44c14, d022ec5c: the applicant in person.
            "본인신분증(본인 신청인 경우)",
            "본인신분증(본인인 경우)",
            // 9bfba26b, 2e2342c2: a step on the way.
            "임신확인서(임산부 등록 시)",
            "환자 본인 통장 사본 1부(심사통과 시)",
            // 77d7231c: marked required.
            "[필수] 신청관련 자격별 기타 증빙서류(창업기업 확인서, 사업자등록증명원, 법인등기사항전부증명서(법인인 경우), 주주명부(법인인 경우))",
            // d3e5ab1a, ff9aab4b: the bracket is about the last of several papers.
            "가족수 확인을 위한 서류 : 주민등록등본 또는 가족관계증명서(다문화가정 등 등본으로 가족 확인 수 불가한 경우)",
            "신청서 및 재학증명서(필요시)",
        ] {
            assert_eq!(role(line, None), Role::Applicant, "{line}");
        }
        for line in [
            // Not the applicant in person, or not a first application alone.
            "대상자와의 관계를 증명할 수 있는 서류 1부.(본인이 신청하지 못하는 경우)",
            "토지사용승낙서(본인 토지가 아닐 경우)",
            "난임시술 가능성에 대한 의사 소견서(건강보험 적용 횟수가 초과된 난임부부의 경우 건보초과형 최초 신청 시)",
            // "해당자" speaks of the person, so of every paper before it.
            "영업신고증 및 사업자등록증 사본(해당자)",
            // a904fdbb: each line of an either/or pair names its own case.
            "(소득이 있는 경우) 국세청 소득금액 증명원 1부 : 신청자 및 배우자",
            "(소득이 없는 경우) 소득없음 사실증명원 1부 : 신청자 및 배우자",
        ] {
            assert_eq!(role(line, None), Role::Conditional, "{line}");
        }
        assert_eq!(group_role("본인이 신청하는 경우 구비서류"), Role::Applicant);
        // [선택] is the notice's own word for optional, [필수] for required;
        // under a conditional title, required still means "of those".
        let list = split(Some(
            "1. [필수] 신청서\n2. [선택] 가점사항 증빙서류(해당 시)\n3. [선택] IR자료",
        ))
        .unwrap();
        assert_eq!(
            list.items
                .iter()
                .map(|i| (i.is_required, i.role))
                .collect::<Vec<_>>(),
            [
                (Some(true), Role::Applicant),
                (Some(false), Role::Applicant),
                (Some(false), Role::Applicant)
            ]
        );
        assert_eq!(
            role("위임장(필수)", Some(Role::Conditional)),
            Role::Conditional
        );
    }

    #[test]
    fn a_paper_looked_up_in_one_part_and_submitted_in_another_is_the_applicants() {
        let list = split(Some("○ 공무원 확인 서류\n- 주민등록등본\n- 장애인증명서\n○ 방문 신청 제출서류\n- 신청서\n- 주민등록등본")).unwrap();
        let roles: Vec<(&str, Role)> = list
            .items
            .iter()
            .map(|i| (i.name.as_str(), i.role))
            .collect();
        assert_eq!(
            roles,
            [
                ("주민등록등본", Role::Applicant),
                ("장애인증명서", Role::OfficialCheck),
                ("신청서", Role::Applicant)
            ]
        );
    }

    /// Under an official-check title, a line or its own note may still ask the
    /// applicant for the paper: 7f8dc50e 다자녀가정 학자금, 890e07d6 인구증가
    /// 기업체, 4170e6f4 산모·신생아 건강관리.
    #[test]
    fn an_official_check_the_applicant_submits_in_some_case_is_conditional() {
        let list = split(Some("○ 신청인 제출서류\n- 신청서\n○ 공무원 확인가능 서류(신청인 미제출 서류)\n- 주민등록등본(초본) : 행정정보공동이용 미동의 시에는 직접 제출해야 함\n- 주민등록 초본(단, 개인정보등 동의할 경우. 미동의시 제출)\n- (산후 신청의 경우) 출생증명서\n※ 단, 출생신고 전인 경우 신청인이 제출\n- 장애인증명서\n- 신청인이 제출한 서류를 기반으로 위원회 개최\n- 개인정보 활용에 동의한 경우 가족관계증명서 제출 불필요")).unwrap();
        let roles: Vec<Role> = list.items.iter().map(|i| i.role).collect();
        assert_eq!(
            roles,
            [
                Role::Applicant,
                Role::Conditional,
                Role::Conditional,
                Role::Conditional,
                Role::OfficialCheck,
                Role::OfficialCheck,
                // Waived only with consent.
                Role::Conditional
            ]
        );
    }

    /// 354abe70 귀농·귀향인 영농 지원: the title is dropped, its papers stay.
    #[test]
    fn one_line_of_papers_under_a_title_is_a_list() {
        assert_eq!(
            names("○ 신청인 제출서류\n○ 귀농귀촌신고서, 사업신청서, 견적서"),
            ["귀농귀촌신고서, 사업신청서, 견적서"]
        );
        assert!(split(Some("○ 온라인 신청\n○ 방문신청")).is_none());
    }

    #[test]
    fn a_note_or_a_finished_heading_titles_no_later_paper() {
        // 141e2dce 발달장애인 긴급돌봄: the "*" line is a note to ③.
        let list = split(Some("① 이용신청서 1부\n② 개인정보 제공동의서 1부\n③ 주민등록표등본 1부\n* 2촌 밖의 보호자의 경우 실질적 주 돌봄자임을 확인할 수 있는 증빙서류\n④ 장애인복지카드 사본\n⑤ 긴급돌봄 상황 증빙서류")).unwrap();
        assert_eq!(list.items.len(), 5);
        assert!(list
            .items
            .iter()
            .all(|i| i.role == Role::Applicant && i.group.is_none()));
        assert_eq!(
            list.items[2].description.as_deref(),
            Some("2촌 밖의 보호자의 경우 실질적 주 돌봄자임을 확인할 수 있는 증빙서류")
        );
        // f2f1dedd: a "*" line that opens the text is its title.
        let list = split(Some("* 구비서류\n- 신청서\n- 육아휴직확인서")).unwrap();
        assert_eq!(list.items[0].group.as_deref(), Some("구비서류"));
        // eec46f55 아토피 의료비: so does one that opens the papers of a part.
        let list = split(Some("- 보습제: 연 1회\n  * 신청시 구비서류\n  1. 진단서 1부\n  2. 등본 1부\n- 의료비: 연 15만원\n  * 신청시 구비서류\n  1. 영수증 1부\n  2. 통장사본 1부")).unwrap();
        assert!(list
            .items
            .iter()
            .all(|i| i.group.as_deref() == Some("신청시 구비서류")));
        // 05120550 금정구 구민안전보험: a blank line closes "[…인 경우]".
        let list = split(Some("○신청인 제출서류(직접제출)\n- 공제금 청구서\n- 신분증 사본\n[사고자가 미성년자인 경우]\n- 미성년자 본인의 기본증명서\n\n- 기타 증빙자료(각 담보별 요청 서류에 따름)")).unwrap();
        let roles: Vec<Role> = list.items.iter().map(|i| i.role).collect();
        assert_eq!(
            roles,
            [
                Role::Applicant,
                Role::Applicant,
                Role::Conditional,
                Role::Applicant
            ]
        );
        assert_eq!(list.items[3].group, None);
        // 4ee41c57: any other heading keeps its papers across blank lines.
        let list = split(Some("[의료비 신청]\n- 검사비\n\n- 치과 치료비")).unwrap();
        assert_eq!(list.items[1].group.as_deref(), Some("의료비 신청"));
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
            // 62bd98e7 목포사랑상품권: the shop's papers, not the buyer's.
            "<구매방법>\n- 본인신분증 지참\n\n<가맹점 등록>\n신청방법 : 동 행정복지센터 방문\n구비서류 : 신청서, 신분증, 사업자등록증",
            // 574e2e86 과수계약재배, fb41cfbc 가족사진: the text asks for an
            // application form the line leaves out.
            " - 증빙서류*를 첨부하여 출하비 지원신청서(별지 제1호 서식) 제출\n * 증빙서류 : 인증서, 계약서",
            " - 신청방법: 부 또는 모(보호자)가 직접 신청서 접수\n - 구비서류: 신분증",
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
        for applied in [
            // a3977207 기초생활보장수급자 이사비용, edba8b55 냉난방비, e3c3fa46 무상교복.
            "○ 개인 신청절차 없음\r\n - 전입신고후 계약서 제출시 자동지급",
            "해당 서비스는 신청없이 자격대상자에게 자동적으로 제공되나, 관할 동주민센터에 신청하시면 지원이 가능합니다.",
            "○ 방문 신청\n - 주민센터 : 거주지 읍면사무소 신청\n\n○ 개인 신청절차 없음\n - 관내 학교에서 대상자 취합 후 일괄 신청",
        ] {
            assert!(!needs_no_application(applied), "{applied}");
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
