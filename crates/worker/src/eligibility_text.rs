//! Reads the facts of [`mazimi_core::eligibility_text`] from a notice's own
//! condition text when a row is normalised: the age bands it states, an
//! upper age raised for military service, and the ways in for people who do
//! not live in the area. Also answers whether the text says what a source
//! code says ([`states_employment`] and the like).
//!
//! A reading fires only on a plain construction and abstains otherwise. What
//! it finds can only turn a decided check into an open one, except where it
//! agrees with the source's codes.
use mazimi_core::eligibility_text::{
    AgeBand, AgeText, AreaRoute, EligibilityText, Relation, ServiceExtension,
};
use regex::Regex;
use std::sync::LazyLock;

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("static pattern compiles"));
    };
}

/// The last `n` characters before byte `at` on its line.
fn before(text: &str, at: usize, n: usize) -> &str {
    let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let head = &text[line..at];
    let from = head.char_indices().rev().nth(n - 1).map_or(0, |(i, _)| i);
    &head[from..]
}

/// The first `n` characters from byte `at` on its line.
fn after(text: &str, at: usize, n: usize) -> &str {
    let tail = text[at..].split('\n').next().unwrap_or("");
    let to = tail.char_indices().nth(n).map_or(tail.len(), |(i, _)| i);
    &tail[..to]
}

fn quote(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ── the notice as a list ────────────────────────────────────────────────────

re!(
    MARKER,
    r"^\s*(?:([○◯□■◇◆ㅇ•▶►❍◦●▪☞※*·‧ㆍ?–-])|(\(?\d{1,2}[.)]|\(?[가-하][.)])|([①-⑳]))\s*"
);

/// One line of a notice, with its place in the outline its bullets draw.
pub(crate) struct Item<'a> {
    pub(crate) text: &'a str,
    pub(crate) note: bool,
    pub(crate) parent: Option<usize>,
}

/// The lines of `text` as an outline: a bullet not used by an open level
/// starts a level under the line before it, a bullet in use returns to it.
pub(crate) fn items(text: &str) -> Vec<Item<'_>> {
    let mut out: Vec<Item> = Vec::new();
    let mut open: Vec<(String, usize)> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let (kind, body) = match MARKER.captures(line) {
            Some(c) => {
                let kind = match (c.get(1), c.get(3)) {
                    (Some(bullet), _) => bullet.as_str().to_owned(),
                    (None, Some(_)) => "①".to_owned(),
                    _ => "1.".to_owned(),
                };
                (kind, &line[c.get(0).expect("group 0").end()..])
            }
            None => (String::new(), line),
        };
        if let Some(level) = open.iter().position(|(k, _)| *k == kind) {
            open.truncate(level);
        }
        out.push(Item {
            text: body.trim(),
            note: kind == "※",
            parent: open.last().map(|(_, at)| *at),
        });
        open.push((kind, out.len() - 1));
    }
    out
}

/// One entry of the people a line lists.
struct Entry<'a> {
    text: &'a str,
    /// Joined to the entry before it by 및.
    and: bool,
}

/// The entries of the list `line` writes out. A separator inside brackets
/// belongs to the entry it is in, and one after words that name nobody yet
/// joins parts of one clause ("주소 및 거소를 둔 사람", "거주, 관내 학교
/// 재학 중인 학생").
fn entries(line: &str) -> Vec<Entry<'_>> {
    let mut depth = 0i32;
    let mut out = Vec::new();
    let mut from = 0;
    let mut skip = 0;
    let mut and = false;
    for (at, c) in line.char_indices() {
        if at < skip {
            continue;
        }
        match c {
            '(' | '[' | '「' | '｢' | '『' => depth += 1,
            ')' | ']' | '」' | '｣' | '』' => depth -= 1,
            _ => {}
        }
        if depth > 0 {
            continue;
        }
        let rest = &line[at..];
        let word = ["또는 ", "혹은 ", "및 ", ",", "/"]
            .iter()
            .find(|w| rest.starts_with(**w) && (w.len() == 1 || line[..at].ends_with([' ', ')'])));
        if let Some(word) = word.filter(|_| names_people(&line[from..at])) {
            out.push(Entry {
                text: line[from..at].trim(),
                and,
            });
            and = word.starts_with('및');
            skip = at + word.len();
            from = skip;
        }
    }
    out.push(Entry {
        text: line[from..].trim(),
        and,
    });
    out.retain(|e| !e.text.is_empty());
    out
}

re!(EXCLUDES, r"제외|불가|않는\s?자");
re!(BRACKETS, r"\([^()]*\)|\[[^\[\]]*\]");
// What a Korean noun phrase for people ends in.
re!(
    PEOPLE,
    r"(?:자|인|민|생|청년|사람|분|부부|가구|가족|가정|세대|부모|여성|남성|남녀|어르신|아동|어린이|유족|군경|회원|장병|농가|임신부|임산부|직원)(?:\s?(?:등|본인))?[\s.,;:]*$"
);

// Heads that only look like one. A bare 본인 continues the sentence before it
// ("입학한 학생으로 공고일 현재 본인 또는 보호자가 …").
re!(
    NOT_PEOPLE,
    r"(?:라인|승인|확인|법인|요인|원인|할인|이자|융자|투자|발생|위생|부분|신분|처분|(?:^|\s)본인)[\s.,;:]*$"
);

/// Whether the phrase names people: its head, brackets aside, is a noun for
/// them.
pub(crate) fn names_people(phrase: &str) -> bool {
    let bare = BRACKETS.replace_all(phrase, "");
    let bare = bare.trim();
    let head = bare.strip_suffix("본인").map(str::trim_end);
    !EXCLUDES.is_match(bare)
        && (PEOPLE.is_match(bare) && !NOT_PEOPLE.is_match(bare)
            || head.is_some_and(|h| PEOPLE.is_match(h) && !NOT_PEOPLE.is_match(h)))
}

// ── ages ────────────────────────────────────────────────────────────────────

re!(
    AGE_RANGE,
    r"(?:만\s?)?(\d{1,2})\s?세?\s?(?:이상|부터)?\s?[~∼〜～–-]\s{0,2}(?:만\s?)?(\d{1,2})\s?세\s?(이하|미만|까지)?|(?:만\s?)?(\d{1,2})\s?세\s?이상\s?[~∼,]?\s?(?:이고\s?|부터\s?)?(?:만\s?)?(\d{1,2})\s?세\s?(이하|미만|까지)"
);
re!(
    AGE_BOUND,
    r"(?:만\s?)?(\d{1,2})\s?세\s?(이상|이하|미만|초과|까지|이내)"
);
// Whose age it is, when not the applicant's.
re!(
    OTHER_PERSON,
    r"자녀|막내|부모|보호자|배우자|부양|손자|영유아|영아|유아|아동|아기|태아|신생아|형제|가구원|세대원|직계|신입생|입양"
);
// A bound on part of the benefit, a preference or an exclusion.
re!(NOT_A_CONDITION, r"제외|불가|㎡|경우|우선|우대|가점");
re!(
    SERVICE,
    r"군\s?복무|병역|제대\s?군인|군필|의무\s?복무|복무\s?기간"
);

/// Nobody below this applies for a public service themselves
/// (`eligibility_codes`): a band under it is a child's.
const APPLIES_FROM: i32 = 13;
const OPEN_ENDED: i32 = 99;

struct StatedBand<'a> {
    band: AgeBand,
    quote: &'a str,
}

/// The bands `text` states about the applicant's age. An age in a list of
/// people left out is none, whether it leaves out everybody of that age or
/// narrows one group ("대규모기업 근로자(만 45세 미만)"). Where it is open what
/// they are left out of, only the age of everybody is none.
fn stated_bands(text: &str) -> Vec<StatedBand<'_>> {
    let items = items(text);
    let listed = (0..items.len())
        .filter(|at| is_left_out(&items, *at))
        .map(|at| items[at].text);
    let left_out: Vec<std::ops::Range<usize>> = listed
        .chain(left_out(text).iter().map(|entry| entry.words))
        .map(|words| {
            let from = words.as_ptr() as usize - text.as_ptr() as usize;
            from..from + words.len()
        })
        .collect();
    let mut found = Vec::new();
    let mut read: Vec<(usize, usize)> = Vec::new();
    let mut add = |band: AgeBand, start: usize, end: usize| {
        let ordered = !matches!((band.min, band.max), (Some(lo), Some(hi)) if lo > hi);
        let digits = text[..start].ends_with(|c: char| c.is_ascii_digit() || c == '.');
        let lead = before(text, start, 14);
        let tail = after(text, end, 14);
        let someone_else =
            OTHER_PERSON.is_match(lead) || OTHER_PERSON.is_match(after(text, end, 8));
        if ordered
            && !digits
            && !left_out.iter().any(|words| words.contains(&start))
            && !someone_else
            && !SERVICE.is_match(before(text, start, 24))
            && !NOT_A_CONDITION.is_match(tail)
            && !lead.contains("(단")
            && band.max.is_none_or(|hi| hi >= APPLIES_FROM)
        {
            found.push(StatedBand {
                band,
                quote: &text[start..end],
            });
        }
    };
    let int = |s: &str| s.parse::<i32>().ok();
    for c in AGE_RANGE.captures_iter(text) {
        let whole = c.get(0).expect("group 0");
        let (lo, hi, sign) = match (c.get(1), c.get(4)) {
            (Some(lo), _) => (lo, c.get(2), c.get(3)),
            (None, Some(lo)) => (lo, c.get(5), c.get(6)),
            _ => continue,
        };
        let below = sign.is_some_and(|s| s.as_str() == "미만");
        let max = hi
            .and_then(|m| int(m.as_str()))
            .map(|n| n - i32::from(below));
        read.push((whole.start(), whole.end()));
        add(
            AgeBand {
                min: int(lo.as_str()),
                max,
            },
            whole.start(),
            whole.end(),
        );
    }
    for c in AGE_BOUND.captures_iter(text) {
        let whole = c.get(0).expect("group 0");
        if read.iter().any(|(s, e)| (*s..*e).contains(&whole.start())) {
            continue;
        }
        let Some(n) = int(&c[1]) else { continue };
        let band = match &c[2] {
            "이상" => (Some(n), None),
            "초과" => (Some(n + 1), None),
            "미만" => (None, Some(n - 1)),
            _ => (None, Some(n)),
        };
        add(
            AgeBand {
                min: band.0,
                max: band.1,
            },
            whole.start(),
            whole.end(),
        );
    }
    found
}

/// The ages of `band` from 0 to [`OPEN_ENDED`], a side the text leaves open
/// closed by the coded band `within`: "39세 이하" says nothing of the floor.
fn ages_of(band: &AgeBand, within: &AgeBand) -> std::ops::RangeInclusive<i32> {
    let top = |max: Option<i32>| max.unwrap_or(OPEN_ENDED).min(OPEN_ENDED);
    let lo = band.min.or(within.min).unwrap_or(0);
    let hi = band.max.map_or_else(|| top(within.max), |hi| top(Some(hi)));
    // An open side beyond the coded band stays open ("65세 이상" on a row
    // coded up to 24).
    let hi = if hi < lo && band.max.is_none() {
        OPEN_ENDED
    } else {
        hi
    };
    let lo = if hi < lo && band.min.is_none() { 0 } else { lo };
    lo..=hi
}

/// The bands of `found`, each once, and the words they were read from.
fn distinct(found: &[StatedBand]) -> (Vec<AgeBand>, String) {
    let mut bands: Vec<AgeBand> = Vec::new();
    let mut quotes: Vec<String> = Vec::new();
    for b in found {
        if !bands.contains(&b.band) {
            bands.push(b.band);
        }
        let q = quote(b.quote);
        if !quotes.contains(&q) {
            quotes.push(q);
        }
    }
    (bands, quotes.join(", "))
}

/// The age fact of a row whose code is no statement about age: the text's
/// own. No code confirms it, so it admits but refuses nobody.
fn age_text_alone(texts: &[&str]) -> Option<AgeText> {
    let found: Vec<StatedBand> = texts.iter().flat_map(|t| stated_bands(t)).collect();
    let (stated, quote) = distinct(&found);
    (!stated.is_empty()).then_some(AgeText {
        coded: None,
        other_routes: true,
        stated,
        quote,
    })
}

/// The age fact of a row coded `coded`, `None` when the text states no age
/// or says the same.
fn age_text(texts: &[&str], coded: AgeBand) -> Option<AgeText> {
    if coded.min.is_none() && coded.max.is_none() {
        return None;
    }
    if matches!((coded.min, coded.max), (Some(lo), Some(hi)) if lo > hi) {
        return None;
    }
    let bands: Vec<StatedBand> = texts.iter().flat_map(|t| stated_bands(t)).collect();
    // "65세 미만" beside a code of 65세 이상, or "30세 미만" beside 30세 이상,
    // is the complement of the code: an exclusion, or a group that needs more
    // than its age (노인성 질병 under 65). It is not a second band.
    let complement = |b: &AgeBand| match (b.min, b.max) {
        (None, Some(max)) => coded.min == Some(max + 1),
        (Some(min), None) => coded.max == Some(min - 1),
        _ => false,
    };
    let bands: Vec<StatedBand> = bands.into_iter().filter(|b| !complement(&b.band)).collect();
    if bands.is_empty() {
        return left_out_to_check(texts, coded);
    }
    let (stated, quote) = distinct(&bands);
    // "65세 이하" beside a code of 65세 이상: the upper bound was entered as
    // the lower one. The text stands alone. A code with both bounds is a band,
    // and the words are about one group in it ("18세 이하의 미혼모").
    if let (Some(min), None) = (coded.min, coded.max) {
        if stated.iter().any(|b| (b.min, b.max) == (None, Some(min)))
            && !stated.iter().any(|b| b.min == Some(min))
        {
            return Some(AgeText {
                coded: None,
                other_routes: true,
                quote,
                stated,
            });
        }
    }
    // "24세 이하 및 65세 이상" coded as 24–65: the code holds the two inner
    // bounds, so text and code state the same two bands.
    if let (Some(lo), Some(hi)) = (coded.min, coded.max) {
        let young = stated.iter().any(|b| b.max == Some(lo));
        let old = stated.iter().any(|b| (b.min, b.max) == (Some(hi), None));
        let inside = stated
            .iter()
            .any(|b| b.max.is_none_or(|m| m > lo) && b.min.is_none_or(|m| m < hi));
        if young && old && !inside {
            return Some(AgeText {
                coded: None,
                other_routes: names_people_beside_ages(texts),
                quote,
                stated,
            });
        }
    }
    let by_code: Vec<i32> =
        (coded.min.unwrap_or(0)..=coded.max.unwrap_or(OPEN_ENDED).min(OPEN_ENDED)).collect();
    let mut by_text: Vec<i32> = stated.iter().flat_map(|b| ages_of(b, &coded)).collect();
    by_text.sort_unstable();
    by_text.dedup();
    if by_code == by_text {
        return None;
    }
    // Bounds the text leaves open are the code's: store them closed, so the
    // reader needs no rule of its own.
    let stated: Vec<AgeBand> = stated
        .iter()
        .map(|b| {
            let ages = ages_of(b, &coded);
            AgeBand {
                min: (*ages.start() > 0).then_some(*ages.start()),
                max: (*ages.end() < OPEN_ENDED).then_some(*ages.end()),
            }
        })
        .collect();
    Some(AgeText {
        coded: Some(coded),
        other_routes: stated.len() > 1 && names_people_beside_ages(texts),
        stated,
        quote,
    })
}

re!(ANY_AGE, r"\d\s?세");

/// Whether a list that states an age band also has an entry that states none
/// and names people: they are admitted by something else. A list of
/// conditions, which names the age as one of them ("(연령 기준) …"), or a list
/// of exclusions is not a list of people. What 및 joins to an entry with an
/// age may share it ("만 75세 이상 수급자 및 차상위 대상자").
fn names_people_beside_ages(texts: &[&str]) -> bool {
    let other = |text: &str| !ANY_AGE.is_match(text) && names_people(text);
    let mut beside = false;
    for text in texts {
        let items = items(text);
        for item in &items {
            let Some(band) = stated_bands(item.text).first().map(|b| b.quote) else {
                continue;
            };
            let lead = &item.text[..item.text.find(band).unwrap_or(0)];
            let parent = item.parent.map_or("", |p| items[p].text);
            if AGE_LABEL.is_match(lead) || AGE_LABEL.is_match(parent) {
                return false;
            }
            if EXCLUDES.is_match(parent) {
                continue;
            }
            beside |= entries(item.text).iter().any(|e| !e.and && other(e.text))
                || items
                    .iter()
                    .any(|i| i.parent == item.parent && !i.note && other(i.text));
        }
    }
    beside
}

// Groups a benefit lists beside each other, wider than [`PEOPLE`].
re!(
    LISTED_GROUP,
    r"(?:자|인|민|생|청년|사람|분|부부|가구|가족|가정|세대|부모|여성|남성|남녀|아동|어린이|유아|청소년|유족|군경|회원|장병|농가|임신부|임산부|직원|계층)(?:\s?(?:등|본인))?[\s.,;:]*$"
);
re!(
    CITED_LAW,
    r"[「｢][^」｣]*[」｣](?:에\s?(?:따른|의한|의하여))?"
);
// An entry that is the senior group and nothing else: "65세 이상인 사람",
// "경로우대자", "만65세 이상 노인세대", not "65세 이상 기초생활수급자".
re!(
    SENIORS,
    r"^(?:주민등록상\s*)?(?:(?:만\s?)?\d\d\s?세\s?이상(?:의|인)?\s?)?(?:고령\s?)?(?:노인|어르신|고령자|경로|경로자|경로우대|경로우대자|경로우대대상자|사람|자|시민|주민)?(?:\s?(?:세대|가구|가정))?(?:\s?등)?$"
);
re!(SENIOR_WORD, r"\d\s?세|노인|어르신|고령|경로");
// The same at the end of a clause that binds the whole list ("최저보험료
// 이하인 노인, 장애인, 한부모세대").
re!(
    ENDS_IN_SENIORS,
    r"(?:^|\s)(?:(?:만\s?)?\d\d\s?세\s?이상(?:의|인)?\s?)?(?:노인|어르신|고령자|경로자|경로우대자?|\d\d\s?세\s?이상(?:인 (?:사람|자))?)(?:\s?(?:세대|가구|가정))?$"
);

/// `phrase` without its brackets, nested ones too.
fn bare(phrase: &str) -> String {
    let mut out = phrase.to_owned();
    loop {
        let next = BRACKETS.replace_all(&out, "").into_owned();
        if next == out {
            return out.trim().to_owned();
        }
        out = next;
    }
}

fn is_group(phrase: &str) -> bool {
    let bare = bare(phrase);
    LISTED_GROUP.is_match(&bare) && !NOT_PEOPLE.is_match(&bare) && !EXCLUDES.is_match(&bare)
}

fn ends_in_seniors(phrase: &str) -> bool {
    ENDS_IN_SENIORS.is_match(&bare(phrase))
}

fn is_seniors(phrase: &str) -> bool {
    let named = CITED_LAW.replace_all(phrase, "");
    let named = bare(named.split([':', '：']).next().unwrap_or(""));
    let mut named = named.trim_matches([' ', '.', ',', ';']).to_owned();
    if named.chars().count() < 14 {
        named.retain(|c| c != ' ');
    }
    SENIORS.is_match(&named) && SENIOR_WORD.is_match(&named)
}

/// The groups `line` lists, cut at a separator that follows one.
fn listed_groups(line: &str) -> Vec<&str> {
    let mut depth = 0i32;
    let (mut out, mut from, mut skip) = (Vec::new(), 0, 0);
    for (at, c) in line.char_indices() {
        if at < skip {
            continue;
        }
        match c {
            '(' | '[' | '「' | '｢' | '『' => depth += 1,
            ')' | ']' | '」' | '｣' | '』' => depth -= 1,
            _ => {}
        }
        if depth > 0 {
            continue;
        }
        let rest = &line[at..];
        let word = ["또는 ", "혹은 ", "및 ", ",", "/", "·", "ㆍ"]
            .iter()
            .find(|word| rest.starts_with(**word))
            .filter(|_| is_group(&line[from..at]) || ends_in_seniors(&line[from..at]));
        if let Some(word) = word {
            out.push(line[from..at].trim());
            skip = at + word.len();
            from = skip;
        }
    }
    out.push(line[from..].trim());
    out.retain(|group| !group.is_empty());
    out
}

/// The line of a notice that names seniors as one of three or more groups
/// ("국가유공자, 장애인, 65세 이상 노인", or a bullet each): the age is that
/// group's, not a condition of the others. A list of conditions, which
/// labels the age or asks for residence, is not a list of groups.
pub fn seniors_are_one_of_several(texts: &[&str]) -> Option<String> {
    let other = |phrase: &str| {
        is_group(phrase) && !is_seniors(phrase) && !SENIOR_WORD.is_match(&bare(phrase))
    };
    for text in texts {
        let items = items(text);
        for (at, item) in items.iter().enumerate() {
            let parent = item.parent.map_or("", |p| items[p].text);
            let label = item.text.split(')').next().unwrap_or("");
            if item.note || AGE_LABEL.is_match(before(label, label.len(), 12)) {
                continue;
            }
            if AGE_LABEL.is_match(parent) || EXCLUDES.is_match(parent) {
                continue;
            }
            let groups = listed_groups(item.text);
            let named = groups.iter().any(|g| is_seniors(g))
                || (groups.len() >= 3 && groups.iter().any(|g| ends_in_seniors(g)));
            if !named {
                continue;
            }
            let beside: Vec<&Item> = items
                .iter()
                .enumerate()
                .filter(|(i, other)| *i != at && other.parent == item.parent && !other.note)
                .map(|(_, other)| other)
                .collect();
            if beside.iter().any(|i| bare(i.text).ends_with("거주자")) {
                continue;
            }
            let inside = groups
                .iter()
                .filter(|g| !ends_in_seniors(g) && other(g))
                .count();
            let lines = beside
                .iter()
                .filter(|i| {
                    let label = i.text.split([':', '：']).next().unwrap_or("");
                    let first = listed_groups(i.text).first().copied().unwrap_or("");
                    other(first) || (other(label) && !SENIOR_WORD.is_match(&bare(first)))
                })
                .count();
            if inside + lines >= 2 {
                return Some(quote(item.text));
            }
        }
    }
    None
}

re!(UNDER, r"(?:만\s?)?(\d\d)\s?세\s?(?:미만|이하)");
// "65세 미만은 제외", "65세 미만 연령에서 접종했다면", "65세 미만자는 타 사업
// 이용", "65세 미만은 문의": left out, or sent elsewhere.
re!(
    NOT_ADMITTED,
    r"제외|불가|했다면|않|없|아님|아닌|아니|타\s?사업|다른|별도|문의"
);
// "65세 이상 노인 및 노인성 질병을 가진 (65세 미만)".
re!(
    JOINED_TO_SENIORS,
    r"이상[^.※\n]{0,30}(?:및|또는|혹은|거나)[^.※(\n]{0,45}$"
);
// "만 60세 미만인 자도 입소가능", "(만 60세 미만으로 … 경우 포함)".
re!(LET_IN, r"^[^.\n]{0,60}(?:가능|포함)");
/// "○ 지원 제외 대상자" is a heading; a longer line above is an item.
const HEADING: usize = 20;
// "65세 미만은", "65세 미만인 자는": says something about them.
re!(TOPIC, r"^(?:\s?인?\s?(?:자|사람|분))?(?:은|는)");

/// The words that let in people below a senior's coded bound: joined to the
/// seniors, let in by name, or an item of the list of their own. "65세 이하"
/// beside no "65세 이상" says the code is an upper bound. About the applicant
/// and the same age, with no word that leaves them out before or after.
pub fn younger_admitted(texts: &[&str], min: i32) -> Option<String> {
    texts.iter().find_map(|text| {
        let seniors = Regex::new(&format!(r"{min}\s?세\s?이상")).expect("a number");
        UNDER
            .captures_iter(text)
            .filter(|c| c[1].parse() == Ok(min))
            .filter_map(|c| c.get(0))
            .find(|m| {
                let mut lines = text[..m.start()].rsplit('\n');
                let line = lines.next().unwrap_or_default();
                // The heading, or the item, above an item.
                let above = lines.next().unwrap_or_default();
                // A bracket or a new sentence speaks of something else.
                let same = |c: char| !matches!(c, '(' | ')' | '.' | '※');
                let next = after(text, m.end(), 60);
                let next = &next[..next.find(|c| !same(c)).unwrap_or(next.len())];
                let lead = before(line, line.len(), 20);
                let lead = &lead[lead.rfind(|c| !same(c)).unwrap_or(0)..];
                let item = line.chars().all(|c| !c.is_alphanumeric() && c != '※');
                let under_exclusion =
                    item && above.chars().count() <= HEADING && NOT_ADMITTED.is_match(above);
                let let_in = JOINED_TO_SENIORS.is_match(line)
                    || LET_IN.is_match(next)
                    || (item && !TOPIC.is_match(next))
                    || (m.as_str().ends_with("이하") && !seniors.is_match(text));
                let_in
                    && !NOT_ADMITTED.is_match(next)
                    && !NOT_ADMITTED.is_match(lead)
                    && !under_exclusion
                    && !OTHER_PERSON.is_match(before(text, m.start(), 8))
                    && !OTHER_PERSON.is_match(after(text, m.end(), 6))
            })
            .map(|m| {
                quote(&format!(
                    "{}{}{}",
                    before(text, m.start(), 20),
                    m.as_str(),
                    after(text, m.end(), 20)
                ))
            })
    })
}

// "지원 제외 대상", "※ 제외대상", "소득심사 제외 대상", "참여 제한", and
// nothing else, or with the people behind it: "제외 대상 : 65세 이상, …".
re!(
    LEFT_OUT_HEADING,
    r"^[^가-힣0-9]*(?:(?:[가-힣]+\s?){0,3}제외|(?:신청|참여)\s?제한)\s?(?:대상)?\s?자?(?:[^가-힣0-9]*$|\s?[)\]]?\s?[:：])"
);
// Of these, left out of the benefit itself: no other noun before 제외, which
// may spare people a payment or a duty ("본인부담 제외 대상").
re!(
    OF_THE_BENEFIT,
    r"^[^가-힣0-9]*(?:(?:(?:지원|신청|참여|가입|선정)\s?(?:대상)?\s?)?제외|(?:신청|참여)\s?제한)\s?(?:대상)?\s?자?[^가-힣0-9]*$"
);
// "만 75세 이상자 등", "65세 이상은 국가예방접종지원 대상", and nothing else.
re!(
    WHOLE_AGE,
    r"^(?:만\s?)?(\d{2,3})\s?세\s?이상(?:인)?\s?(?:자|사람|분)?(?:\s?등)?(?:(?:은|는)\s[가-힣\s]*지원\s?대상)?[\s.]*$"
);
// "(1961.1.1. 이전 출생)" repeats the age.
re!(BIRTHS, r"\([^()]*출생[^()]*\)");
re!(EXCEPTION, r"단[\s,]|다만|예외|가능|허용|포함");
/// Below this whoever is left out may be a parent who applies for a child.
const LEFT_OUT_FROM: i32 = 20;

/// The words of `text` that head a list of people left out.
fn left_out_heading(text: &str) -> Option<&str> {
    LEFT_OUT_HEADING.find(text).map(|heading| heading.as_str())
}

/// Whether `items[at]` stands in a list of people left out of the benefit:
/// under such a heading, at any depth, or behind it on its own line.
fn is_left_out(items: &[Item], at: usize) -> bool {
    std::iter::successors(Some(at), |at| items[*at].parent)
        .filter_map(|at| left_out_heading(items[at].text))
        .any(|heading| OF_THE_BENEFIT.is_match(heading))
}

/// An entry of a list of people left out that is everybody from `age` on.
struct LeftOut<'a> {
    age: i32,
    words: &'a str,
    /// Out of the whole benefit, without an exception. Else it is open what
    /// they are left out of, and the age refuses nobody.
    certain: bool,
}

/// The ages from which on `text` leaves everybody out. Certain only under a
/// heading [`OF_THE_BENEFIT`] on the outermost level that nothing follows on
/// that level: one below or before another section may be that section's.
fn left_out(text: &str) -> Vec<LeftOut<'_>> {
    let items = items(text);
    let mut out = Vec::new();
    for (at, item) in items.iter().enumerate() {
        let own = left_out_heading(item.text);
        let above = item
            .parent
            .and_then(|p| Some((p, left_out_heading(items[p].text)?)));
        let Some((head, heading)) = own.map(|own| (at, own)).or(above) else {
            continue;
        };
        let of_the_whole = OF_THE_BENEFIT.is_match(heading)
            && items[head].parent.is_none()
            && !items[head + 1..].iter().any(|item| item.parent.is_none())
            && !items.iter().any(|below| below.parent == Some(at));
        let mut depth = 0i32;
        let outside = |c: char| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            c == ',' && depth == 0
        };
        for words in item.text[own.map_or(0, str::len)..].split(outside) {
            let Some(whole) = WHOLE_AGE.captures(&bare(words)).map(|c| c[1].to_owned()) else {
                continue;
            };
            let Ok(age) = whole.parse() else { continue };
            if age < LEFT_OUT_FROM {
                continue;
            }
            let named = Regex::new(&format!(r"(?:^|\D){age}\s?세")).expect("a number");
            let from = words.as_ptr() as usize - text.as_ptr() as usize;
            out.push(LeftOut {
                age,
                words,
                certain: of_the_whole
                    && named.find_iter(text).count() == 1
                    && !BIRTHS.replace_all(words, "").contains('(')
                    && !EXCEPTION.is_match(&text[from..]),
            });
        }
    }
    out
}

/// The age from which on the texts leave everybody out for certain, and the
/// words that say so.
pub fn left_out_from(texts: &[&str]) -> Option<(i32, String)> {
    let all = texts.iter().flat_map(|text| left_out(text));
    all.filter(|entry| entry.certain)
        .map(|entry| (entry.age, quote(entry.words)))
        .min()
}

/// The age fact of a row whose text states no age but leaves out, open in
/// what of, everybody from an age on that the code admits: theirs to check,
/// and nobody else's.
fn left_out_to_check(texts: &[&str], coded: AgeBand) -> Option<AgeText> {
    let all = texts.iter().flat_map(|text| left_out(text));
    let entry = all.min_by_key(|entry| entry.age)?;
    let admitted =
        coded.min.is_none_or(|min| min < entry.age) && coded.max.is_none_or(|max| max >= entry.age);
    admitted.then(|| AgeText {
        coded: Some(coded),
        stated: vec![AgeBand {
            min: coded.min,
            max: Some(entry.age - 1),
        }],
        other_routes: false,
        quote: quote(entry.words),
    })
}

re!(
    NO_AGE_LIMIT,
    r"(?:연령|나이)\s?(?:제한\s?(?:이\s?)?없|(?:에\s?)?(?:무관|관계\s?없|상관\s?없)|\s?:\s?(?:무관|제한\s?없))"
);

/// The words that say a group the notice names has no age limit
/// ("신혼부부 : 연령 제한 없음"). About the applicant, not a child.
pub fn group_without_age_limit(texts: &[&str]) -> Option<String> {
    texts.iter().find_map(|text| {
        NO_AGE_LIMIT
            .find_iter(text)
            .find(|m| !OTHER_PERSON.is_match(before(text, m.start(), 6)))
            .map(|m| quote(&format!("{}{}", before(text, m.start(), 20), m.as_str())))
    })
}

/// Whether an entry that states an age stands beside one that states none
/// ("(청년) 만18세~39세", "(신혼부부) 혼인신고일 7년이내"). Not where the age is
/// named as one condition of several ("(나이) …").
fn is_one_groups_age(texts: &[&str]) -> bool {
    texts.iter().any(|text| {
        let items = items(text);
        items.iter().enumerate().any(|(at, item)| {
            let Some(band) = stated_bands(item.text).first().map(|b| b.quote) else {
                return false;
            };
            let lead = &item.text[..item.text.find(band).unwrap_or(0)];
            let parent = item.parent.map_or("", |p| items[p].text);
            !AGE_LABEL.is_match(lead)
                && !AGE_LABEL.is_match(parent)
                && items.iter().enumerate().any(|(i, other)| {
                    i != at
                        && other.parent == item.parent
                        && !other.note
                        && stated_bands(other.text).is_empty()
                })
        })
    })
}

/// The band to serve in `min_age`/`max_age`, which every client shows and
/// other lists filter by: it holds the coded and the stated ages, so a
/// contradicted code is never shown as the limit. Several bands with a gap
/// between them have no such pair, nor has the age of one group where no code
/// gives one for everybody.
fn served_band(age: &AgeText, texts: &[&str]) -> AgeBand {
    if age.coded.is_none() && age.other_routes && is_one_groups_age(texts) {
        return AgeBand::default();
    }
    let mut bands: Vec<(i32, i32)> = age
        .coded
        .iter()
        .chain(&age.stated)
        .map(|b| (b.min.unwrap_or(0), b.max.unwrap_or(OPEN_ENDED)))
        .collect();
    bands.sort_unstable();
    let (lo, mut hi) = bands[0];
    for (start, end) in &bands[1..] {
        if *start > hi + 1 {
            return AgeBand::default();
        }
        hi = hi.max(*end);
    }
    AgeBand {
        min: (lo > 0).then_some(lo),
        max: (hi < OPEN_ENDED).then_some(hi),
    }
}

// ── military service ────────────────────────────────────────────────────────

// 연장·가산·상향·연동 of an age limit say it by themselves; 인정 and 포함
// also follow "경력" and "근무 기간", so the clause must be about an age.
re!(
    SERVICE_RAISES,
    r"(?:군\s?복무|병역|제대\s?군인|군필|의무\s?복무|복무\s?기간)[^.\n]{0,40}?(?:연장|가산|상향|연동|인정|포함|\d{2}\s?세\s?까지|산정[^.\n]{0,6}제외)"
);
re!(AGE_LABEL, r"연령|나이");
re!(AGE_WORD, r"연령|나이|\d\s?세|출생");
re!(
    OTHER_PERIOD,
    r"경력|거주\s?기간|재직\s?기간|근무\s?기간|재학|졸업|혼인|명문가|미필|병역\s?필"
);
re!(
    SERVICE_YEARS,
    r"(\d{1,2})\s?(년|개월|세)\s?(?:이내|까지|한도|범위)?"
);
re!(
    HIGHEST_AGE,
    r"(?:최대|최고|상한)\s?(?:연령\s?)?(?:만\s?)?(\d{2})\s?세|만?\s?(\d{2})\s?세\s?까지"
);

/// Years the upper age of a youth programme may be raised for military
/// service. 제대군인지원법 raises 응시연령 by up to 3 years by length of
/// service; youth employment rules count service of up to 6 years. Used when
/// the notice states no figure of its own; it only bounds an open check.
const SERVICE_EXTENSION_YEARS: i32 = 6;

fn service_extension(texts: &[&str]) -> Option<ServiceExtension> {
    for text in texts {
        for m in SERVICE_RAISES.find_iter(text) {
            let lead = before(text, m.start(), 40);
            let tail = after(text, m.end(), 24);
            let next = &text[m.end()..];
            let next = &next[..next.char_indices().nth(160).map_or(next.len(), |(i, _)| i)];
            let clause = format!("{lead}{}{next}", m.as_str());
            if !AGE_WORD.is_match(&clause)
                || OTHER_PERIOD.is_match(m.as_str())
                || tail.trim_start().starts_with("하지 않")
            {
                continue;
            }
            // What follows the service word, the figure included when it
            // comes right after the verb ("가산 (최대 6년)").
            let said = format!("{}{tail}", m.as_str());
            let max_age = HIGHEST_AGE
                .captures(&said)
                .and_then(|c| c.get(1).or_else(|| c.get(2)))
                .and_then(|n| n.as_str().parse::<i32>().ok())
                .filter(|age| (20..=60).contains(age));
            let years = SERVICE_YEARS
                .captures_iter(&said)
                .filter_map(|c| {
                    let n = c[1].parse::<i32>().ok()?;
                    Some(if &c[2] == "개월" { (n + 11) / 12 } else { n })
                })
                .filter(|years| (1..=10).contains(years))
                .max()
                .unwrap_or(SERVICE_EXTENSION_YEARS);
            return Some(ServiceExtension {
                years,
                max_age,
                quote: quote(m.as_str()),
            });
        }
    }
    None
}

// ── relation to the area ────────────────────────────────────────────────────

const SIDO: &str =
    "서울|부산|대구|인천|광주|대전|울산|세종|경기|강원|충북|충남|전북|전남|경북|경남|제주|충청북도|충청남도|전라북도|전라남도|경상북도|경상남도";
const WORK: &str = "재직|근무|직장|사업장|사업체|근로|종사";
const STUDY: &str = "재학|학교|대학|학생|학적|통학";
const ACTIVE: &str = "활동|생활권|생활하";
const OR: &str = "또는|혹은|이거나|하거나|있거나|두거나|거나";
const SEP: &str = "[·‧ㆍ∙・/]";

static HOME_OR_ROUTE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let route = format!("(?:{WORK}|{STUDY}|{ACTIVE})");
    let clause = "[^.\\n;※○□❍]";
    [
        // "거주‧활동", "거주/재직/재학", "거주 또는 직장", "거주, 근무, 활동".
        // Not "거주, 관내 학교 재학": a comma before a phrase of its own
        // lists what is asked for.
        format!(
            r"거주\s?(?:지|자)?\s?(?:,\s?|(?:{SEP}|{OR})\s?(?:(?:관내|도내|시내|(?:{SIDO})(?:특별시|광역시|도|시)?)\s?(?:에서|에|내)?\s?(?:소재\s?)?)?){route}(?:\s?(?:{SEP}|,|{OR}|및)\s?{route})*"
        ),
        // "재직·거주", "활동 또는 거주"
        format!(r"(?:재직|재학|근무|활동)\s?중?\s?(?:{SEP}|{OR})\s?(?:{route}\s?(?:{SEP}|{OR})\s?)*거주"),
        // "주민등록을 두거나, 관내 기업에 재직중인"
        format!(
            r"(?:거주|주소|주민\s?등록|[시도군구]\s?주민){clause}{{0,28}}(?:{OR}){clause}{{0,36}}(?:{route}|소재지){clause}{{0,14}}"
        ),
        // "관내 직장에 근무하거나 거주하는"
        format!(r"{route}{clause}{{0,16}}(?:{OR}){clause}{{0,12}}(?:거주|주소|주민\s?등록)"),
    ]
    .iter()
    .map(|p| Regex::new(p).expect("static pattern compiles"))
    .collect()
});
re!(
    MOVING_IN,
    r"거주\s?\(?\s?예정|전입\s?\(?\s?예정|이주\s?\(?\s?예정|전입\s?(?:을\s?)?(?:희망|계획)"
);
re!(ANY_HOME, r"거주|주소|주민|시민|도민|군민|구민|전입");
static WORKS_HERE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(관내|도내|시내|군내|구내|(?:{SIDO})[가-힣]{{0,5}}|[가-힣]{{1,4}}(?:시|군|구))\s?(?:에\s?)?(?:소재|위치)?(?:한|하는|의)?\s?[^.\n,;○※]{{0,10}}?(?:기업|사업장|업체|직장|회사)[^.\n;○※]{{0,20}}?(?:재직|근무|근로)"
    ))
    .expect("static pattern compiles")
});
static STUDIES_HERE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(관내|도내|시내|군내|구내|(?:{SIDO})[가-힣]{{0,5}}|[가-힣]{{1,4}}(?:시|군|구))\s?(?:에\s?)?(?:관내\s?)?(?:소재|위치)?(?:한|하는|의)?\s?(?:\d+개\s?)?대학교?[^.\n;○※]{{0,14}}?(?:재학|재\(휴\)학|학생|휴학)"
    ))
    .expect("static pattern compiles")
});
// Not an alternative for the applicant: both are required, someone else's
// address or job, a facility, or words that only look alike.
re!(
    NOT_A_ROUTE,
    r"제외|불가|아닌|않|모두|동시|있고|두고|하고|하며|이며|으로서|면서|확정일자|거리|가정의|부모|부\s?또는\s?모|모\s?또는\s?부|직계|자녀|보호자|양육|배우자|임산부|출생|사망|신생아|학부모|주소득|부소득|수급|생활보장|시설|농지|차량|축산|농업|어업|아동|유아|경력|기간|졸업|출신|최소\s?생활"
);
// "근무하고 있는", "활동하고자" join nothing.
re!(
    ONGOING,
    r"(?:근무|재직|종사|재학|활동|생활)하고\s?(?:있|자)"
);
// Someone else's work or school, or one that is over.
re!(
    NOT_THE_APPLICANT_NOW,
    r"부모|직계|자녀|보호자|양육|배우자|출생|사망|졸업|출신|경력|퇴사|퇴직|않|아닌"
);
re!(AFTER_ONLY_ROUTE, r"제외|불가|아닌|않|현장|환경|여건");
re!(NOT_A_MOVE, r"제외|불가|않|아동|임산부|농업|어업");

fn relations(words: &str) -> Vec<Relation> {
    let any = |list: &str| list.split('|').any(|w| words.contains(w));
    let mut out = Vec::new();
    if any(WORK) {
        out.push(Relation::Worker);
    }
    if any(STUDY) {
        out.push(Relation::Student);
    }
    if any(ACTIVE) {
        out.push(Relation::Active);
    }
    if out.is_empty() {
        out.push(Relation::Worker);
    }
    out
}

// "당진소재 재학생", "대전시 소재 대학교에 다니는 대학생", "관내 기업 재직자"
static BELONGS_HERE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?:(관내|도내|시내|군내|구내)|([가-힣]{{2,7}}?)\s?(?:관내\s?)?(?:에\s?)?(?:소재|위치)|([가-힣]{{1,4}}(?:시|군|구|도)|{SIDO})(?:\s?관내|에\s?있는)?\s)[^\n]{{0,24}}?(?:{WORK}|{STUDY})"
    ))
    .expect("static pattern compiles")
});
re!(
    FROM_ELSEWHERE,
    r"(?:타\s?지역|타\s?시[·,]?\s?(?:도|군)|관외)\s?(?:에\s?)?거주[가-힣]{0,2}"
);
re!(PREFERRED, r"우대|우선|가점");
// A heading that binds what it lists together.
re!(
    ALL_OF,
    r"(?:모두|다|전부)\s?(?:충족|갖춘|갖추|해당|만족)|동시에"
);
// The words come from the name of an ordinance, not from who applies.
re!(CITATION, r"조례|시행규칙|시행령|가이드라인|지침");
// Schools no adult applicant attends, unless a university stands beside them.
re!(
    BELOW_UNIVERSITY,
    r"초등|중학|고등|고교|고3|특성화고|학교\s?밖|중고생|초중고|[초중]\s?[·ㆍ‧․・,/~]\s?[중고]|특수학교|유치원"
);
// A school named among organisations ("시·군, 대학, 전통시장",
// "기관/단체/학교/대학/도서관") is one of them, not where someone studies.
re!(AMONG_ORGANISATIONS, r"(?:[,/]\s?(?:학교|대학교?)\s?)+[,/]");
// "도내 미혼청년인 중소기업 근로자": the area says where the person lives.
re!(THEIR_OWN, r"청년|주민");
re!(PARENTS, r"(?:^|[^한])부모|직계|보호자");
re!(CASE_OF, r"의?\s?경우[^\n]*$");

// "서울시민(서울시 소재 직장인 포함)": who else may apply.
re!(
    INCLUDED,
    r"\(((?:[^()]|\([^()]*\))*?(?:포함|가능))\s?[^()]{0,4}\)"
);
re!(
    MAY_APPLY,
    r"도?\s?(?:신청|이용|참여)?\s?(?:포함|가능)[\s.]*$"
);

/// Relations of the people a list names who belong to the area by work or
/// study beside others who live there: "당진시 거주자 및 당진소재 재학생,
/// 재직자", or one bullet for each. An address that is asked without naming
/// people ("주민등록 요건"), or of the parents too, or above, below or outside
/// the list, binds everyone in it.
fn listed_beside_residents<'a>(
    text: &'a str,
    own: &[&str],
    regions: &[String],
) -> Vec<(Relation, &'a str)> {
    let items = items(text);
    let lives = |text: &str| ANY_HOME.is_match(&FROM_ELSEWHERE.replace_all(text, ""));
    let mut found: Vec<(usize, Relation, &str)> = Vec::new();
    for (at, item) in items.iter().enumerate() {
        let heading = item.parent.map_or("", |p| items[p].text);
        if [item.text, heading]
            .iter()
            .any(|t| PREFERRED.is_match(t) || EXCLUDES.is_match(t) || ALL_OF.is_match(t))
        {
            continue;
        }
        let included = INCLUDED
            .captures_iter(item.text)
            .filter_map(|c| c.get(1).map(|m| m.as_str()));
        for list in std::iter::once(item.text).chain(included) {
            // The area an entry names holds for the entries that name none.
            let mut here = false;
            for entry in entries(list) {
                let phrase = CASE_OF.replace(entry.text, "");
                let phrase = MAY_APPLY.replace(&phrase, "").replace("대학병원", "병원");
                let phrase = AMONG_ORGANISATIONS.replace_all(&phrase, ",");
                if !names_people(&phrase)
                    || lives(entry.text)
                    || NOT_THE_APPLICANT_NOW.is_match(&phrase)
                    || CITATION.is_match(&phrase)
                {
                    here = false;
                    continue;
                }
                let area = BELONGS_HERE
                    .captures(&phrase)
                    .filter(|c| !THEIR_OWN.is_match(&c[0]))
                    .and_then(|c| c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3)))
                    .map(|m| m.as_str().trim());
                here = area.map_or(here && belongs(&phrase), |area| {
                    !area.ends_with('외') && names_own_area(area, own, regions)
                });
                let school_only = BELOW_UNIVERSITY.is_match(&phrase) && !phrase.contains("대학");
                if here && !school_only {
                    found.extend(
                        relations(&phrase)
                            .into_iter()
                            .filter(|r| *r != Relation::Active)
                            .map(|r| (at, r, entry.text)),
                    );
                }
            }
        }
    }
    let names_residents = |entry: &Entry| names_people(&CASE_OF.replace(entry.text, ""));
    let homes = |text: &'a str| entries(text).into_iter().filter(|e| lives(e.text));
    // "거주지 : …" is a condition whatever people it names.
    let asks_address = |text: &str| {
        text.split_once([':', '：'])
            .is_some_and(|(label, _)| label.chars().count() < 10 && ANY_HOME.is_match(label))
    };
    let bound = items.iter().enumerate().any(|(at, item)| {
        lives(item.text)
            && (asks_address(item.text)
                || PARENTS.is_match(item.text) && !CASE_OF.is_match(item.text)
                || !found.iter().any(|(i, ..)| items[*i].parent == item.parent)
                || homes(item.text).any(|e| !names_residents(&e))
                    && (found.iter().any(|(i, ..)| *i == at)
                        || !items.iter().any(|i| {
                            i.parent == item.parent && homes(i.text).any(|e| names_residents(&e))
                        })))
    });
    if bound {
        return Vec::new();
    }
    found.into_iter().map(|(_, r, words)| (r, words)).collect()
}

fn belongs(phrase: &str) -> bool {
    WORK.split('|')
        .chain(STUDY.split('|'))
        .any(|w| phrase.contains(w))
}

/// Whether the area a route names is the programme's own: a generic word
/// (관내), one of its sidos, or a 시·군·구 its provider or title names.
fn names_own_area(area: &str, own: &[&str], regions: &[String]) -> bool {
    if matches!(area, "관내" | "도내" | "시내" | "군내" | "구내") {
        return true;
    }
    if let Some(sido) = mazimi_core::canonical_region_code(area).or_else(|| {
        let two: String = area.chars().take(2).collect();
        mazimi_core::canonical_region_code(&two)
    }) {
        return regions.iter().any(|r| r == sido);
    }
    // 택시 (a taxi) ends like a city.
    !area.ends_with("택시") && own.iter().any(|text| text.contains(area))
}

fn area_routes(texts: &[&str], own: &[&str], regions: &[String]) -> Vec<AreaRoute> {
    // Nationwide or unresolved: there is no address to be outside of.
    if regions.is_empty()
        || regions.len() >= mazimi_core::structural::SIDO_COUNT
        || regions.iter().any(|r| r == crate::regions::UNKNOWN)
    {
        return Vec::new();
    }
    let mut out: Vec<AreaRoute> = Vec::new();
    let mut add = |relation: Relation, words: &str| {
        if !out.iter().any(|r| r.relation == relation) {
            out.push(AreaRoute {
                relation,
                quote: quote(words),
            });
        }
    };
    for text in texts {
        for pattern in HOME_OR_ROUTE.iter() {
            for m in pattern.find_iter(text) {
                let not_a_route =
                    |words: &str| NOT_A_ROUTE.is_match(&ONGOING.replace_all(words, "하는"));
                if not_a_route(m.as_str()) || not_a_route(after(text, m.end(), 18)) {
                    continue;
                }
                for relation in relations(m.as_str()) {
                    add(relation, m.as_str());
                }
            }
        }
        for m in MOVING_IN.find_iter(text) {
            let around = format!(
                "{}{}",
                before(text, m.start(), 30),
                after(text, m.start(), 30)
            );
            if !NOT_A_MOVE.is_match(&around) {
                add(Relation::FutureResident, after(text, m.start(), 24));
            }
        }
    }
    // Another field that asks for an address may bind the same people.
    for (at, text) in texts.iter().enumerate() {
        let elsewhere = own
            .iter()
            .chain(
                texts
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != at)
                    .map(|(_, t)| t),
            )
            .any(|t| *t != *text && ANY_HOME.is_match(t));
        if !elsewhere {
            for (relation, words) in listed_beside_residents(text, own, regions) {
                add(relation, words);
            }
        }
    }
    // A notice that states no address at all and asks for work or study in
    // the area: the address code stands for where the programme is.
    if !texts.iter().chain(own).any(|t| ANY_HOME.is_match(t)) {
        for text in texts {
            for (pattern, relation) in [
                (&*WORKS_HERE, Relation::Worker),
                (&*STUDIES_HERE, Relation::Student),
            ] {
                for c in pattern.captures_iter(text) {
                    let whole = c.get(0).expect("group 0");
                    if names_own_area(&c[1], own, regions)
                        && !NOT_A_ROUTE.is_match(whole.as_str())
                        && !AFTER_ONLY_ROUTE.is_match(after(text, whole.end(), 10))
                    {
                        add(relation, whole.as_str());
                    }
                }
            }
        }
    }
    out.sort_by_key(|r| r.relation);
    out
}

/// Everything `texts` state for a row coded `coded` in `regions`, and the
/// age band to serve. `own` is the row's title and provider. `coded` is
/// `None` when the source's band is no statement about age.
pub fn read(
    texts: &[&str],
    own: &[&str],
    coded: Option<AgeBand>,
    regions: &[String],
) -> (Option<EligibilityText>, AgeBand) {
    let age = match coded {
        Some(coded) => age_text(texts, coded),
        None => age_text_alone(texts),
    };
    let coded = coded.unwrap_or_default();
    let band = age.as_ref().map_or(coded, |age| served_band(age, texts));
    // An extension of no limit says nothing.
    let capped = age.as_ref().map_or(coded.max, AgeText::upper).is_some();
    let facts = EligibilityText {
        service_extension: capped.then(|| service_extension(texts)).flatten(),
        area_routes: area_routes(texts, own, regions),
        age,
    };
    ((!facts.is_empty()).then_some(facts), band)
}

/// Whether the notice raises an age limit for military service.
pub fn extends_for_service(texts: &[&str]) -> bool {
    service_extension(texts).is_some()
}

// ── codes the text repeats ──────────────────────────────────────────────────

re!(
    STARTING,
    r"(?:창농|창업|영농)(?:을|를)?\s?희망|예비\s?(?:농|창농|창업)"
);

/// Words after a group that make it one example of several, or a preference.
const NOT_LIMITED_TO: [&str; 6] = ["등", "우대", "우선", "가점", "누구나", "뿐"];

/// Whether a text names one of `words` as who may apply: not only as an
/// example ("대학생 등 시민") and not in a sentence of preferences ("…우대").
fn names_as_condition(texts: &[&str], words: &[&str]) -> bool {
    texts.iter().any(|text| {
        text.split(['\n', '.', '※']).any(|line| {
            !["우대", "가점", "우선"].iter().any(|w| line.contains(w))
                && words.iter().any(|word| {
                    line.match_indices(word).any(|(at, _)| {
                        let tail = after(line, at + word.len(), 4);
                        !line[..at].trim_end().ends_with("예비")
                            && !NOT_LIMITED_TO
                                .iter()
                                .any(|w| tail.trim_start().starts_with(w))
                    })
                })
        })
    })
}

/// Whether the text limits the applicant's work as the `jobCd` statuses do.
pub fn states_employment(texts: &[&str], statuses: &[String]) -> bool {
    let has = |s: &str| statuses.iter().any(|v| v == s);
    let mut words: Vec<&str> = Vec::new();
    if has("employed") {
        words.extend([
            "재직",
            "근로자",
            "직장인",
            "근무",
            "종사",
            "취업자",
            "신규입사",
            "일하는",
            "근로활동",
            "육아휴직",
            "정규직",
        ]);
    }
    if has("unemployed") {
        words.extend([
            "미취업",
            "구직",
            "실업",
            "실직",
            "무직",
            "취업준비",
            "취업 준비",
            "취준",
        ]);
    }
    if has("self_employed") {
        words.extend([
            "자영업",
            "소상공인",
            "사업자",
            "프리랜서",
            "대표자",
            "창업자",
            "창업가",
            "창업기업",
            "예술인",
            "농업인",
            "어업인",
            "영농",
        ]);
    }
    // Open to people who are only about to start ("창농을 희망하는 청년").
    if has("self_employed") && !has("unemployed") && texts.iter().any(|t| STARTING.is_match(t)) {
        return false;
    }
    // 미취업 contains 취업자's stem only with 자 after it; "미취업자" must
    // not read as employed.
    if !has("unemployed") && names_as_condition(texts, &["미취업"]) {
        return false;
    }
    names_as_condition(texts, &words)
}

re!(RESIDENTS, r"(?:도민|시민|군민|구민|주민)(?:\s?등)?[\s.]*$");

/// Whether the text limits the applicant's schooling as the `schoolCd`
/// stages do.
pub fn states_education(texts: &[&str]) -> bool {
    names_as_condition(
        texts,
        &[
            "대학생",
            "대학(원)생",
            "통학", "재학", "휴학", "졸업", "학사", "석사", "박사", "대학원", "학위", "대졸",
            "학력",
        ],
    )
        // A second group beside the students ("사회초년생, 대학생").
        && !texts.iter().any(|t| t.contains("사회초년생") || t.contains("일반인"))
        && !texts.iter().any(|t| t.lines().any(lists_residents_at_large))
}

/// A list with residents as an entry of their own ("SW중심대학 재학생 및
/// 도민"): the students are one of the groups.
fn lists_residents_at_large(line: &str) -> bool {
    let list = entries(line);
    list.len() > 1
        && list
            .iter()
            .any(|e| RESIDENTS.is_match(e.text) && !STUDY.split('|').any(|w| e.text.contains(w)))
}

pub fn states_unmarried(texts: &[&str]) -> bool {
    names_as_condition(texts, &["미혼", "결혼을 희망"])
}

/// Whether the text limits the row to a target group of `sbizCd`.
pub fn states_group(texts: &[&str], group: &str) -> bool {
    match group {
        "disabled" => names_as_condition(texts, &["장애"]),
        "basic_livelihood_recipient" => {
            names_as_condition(texts, &["수급", "차상위", "저소득", "기초생활"])
        }
        _ => false,
    }
}

// ── alternative routes ──────────────────────────────────────────────────────

re!(
    EACH_OF,
    r"다음\s?(?:각\s?호|중|의\s?어느)[^\n]{0,24}(?:하나|해당)"
);
re!(NUMBERED, r"(?m)^\s*(?:\d{1,2}[.)]|[①-⑳]|[가-하][.)])");

/// Whether `text` lists several numbered routes, one of which holds the
/// words at byte `at`: what one route asks is no condition of the others.
fn one_of_several(text: &str, at: usize) -> bool {
    EACH_OF
        .find(text)
        .is_some_and(|m| m.end() < at && !text[..at].contains("모두"))
        && NUMBERED.find_iter(text).count() > 1
}

/// Whether a birth range the texts state belongs to one route of several.
pub fn birth_range_is_one_route(texts: &[&str]) -> bool {
    texts.iter().any(|text| {
        ["년생", "출생"]
            .iter()
            .filter_map(|w| text.find(w))
            .any(|at| one_of_several(text, at))
    })
}

#[cfg(test)]
#[path = "eligibility_text_tests.rs"]
mod tests;
