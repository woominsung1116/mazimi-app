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
    AgeBand, AgeText, AreaRoute, EligibilityText, OtherWay, Relation, ServiceExtension,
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
    stated_beside(text, AgeBand::default())
}

/// The ages `text` states about the applicant.
pub fn stated_ages(text: &str) -> Vec<AgeBand> {
    stated_bands(text).iter().map(|age| age.band).collect()
}

/// [`stated_bands`] of a row coded `coded`: both ends of the code in the text
/// are the applicant's, though the size of a home follows them ("만19~39세
/// 청년 중 60㎡ 이하의 주택").
fn stated_beside(text: &str, coded: AgeBand) -> Vec<StatedBand<'_>> {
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
        let next = after(text, end, 8).split(',').next().unwrap_or("");
        let someone_else = OTHER_PERSON.is_match(lead) || OTHER_PERSON.is_match(next);
        if ordered
            && !digits
            && !left_out.iter().any(|words| words.contains(&start))
            && !someone_else
            && !SERVICE.is_match(before(text, start, 24))
            && (!NOT_A_CONDITION.is_match(tail)
                || band == coded && band.min.is_some() && band.max.is_some())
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
        ways: Vec::new(),
        stated,
        quote,
    })
}

/// The age fact of a row coded `coded`, `None` when the text states no age
/// or says the same. `applicants` are the texts that say who may apply.
fn age_text(texts: &[&str], applicants: &[&str], coded: AgeBand) -> Option<AgeText> {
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
    // Unless it is a way in of its own ("어르신 예방접종: 65세 이상 어르신").
    let way_in = |b: &StatedBand| {
        b.band.min.is_some() && applicants.iter().any(|text| starts_an_entry(text, b.quote))
    };
    let bands: Vec<StatedBand> = bands
        .into_iter()
        .filter(|b| !complement(&b.band) || way_in(b))
        .collect();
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
                ways: Vec::new(),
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
                ways: Vec::new(),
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
        ways: Vec::new(),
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
    listed(line, |group| is_group(group) || ends_in_seniors(group))
}

/// The parts of `line`, cut at a separator outside brackets that follows an
/// `entry`.
fn listed(line: &str, entry: impl Fn(&str) -> bool) -> Vec<&str> {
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
            .filter(|_| entry(&line[from..at]));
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
                || groups.len() >= 3
                    && groups
                        .iter()
                        .enumerate()
                        // "수급자, 장애인 중 65세 이상인 사람" is of them all.
                        .any(|(i, g)| ends_in_seniors(g) && (i == 0 || !OF_ALL_BEFORE.is_match(g)));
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
re!(EXCEPT, r"이상\s?\(\s?(?:단|다만),?\s?[^()]{0,20}$");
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
                // "만 65세 이상(단, 세대원이 65세미만 장애인인 경우 가능)".
                let exception = EXCEPT.is_match(line) && LET_IN.is_match(next);
                let let_in = exception
                    || JOINED_TO_SENIORS.is_match(line)
                    || LET_IN.is_match(next)
                    || (item && !TOPIC.is_match(next))
                    || (m.as_str().ends_with("이하") && !seniors.is_match(text));
                let_in
                    && !NOT_ADMITTED.is_match(next)
                    && !NOT_ADMITTED.is_match(lead)
                    && !under_exclusion
                    && (exception
                        || !OTHER_PERSON.is_match(before(text, m.start(), 8))
                            && !OTHER_PERSON.is_match(after(text, m.end(), 6)))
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
        ways: Vec::new(),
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

// ── an age of one way in ────────────────────────────────────────────────────

// Names for people by their age.
re!(
    NAMED_BY_AGE,
    r"노인|어르신|고령|경로|시니어|실버|독거|청년|청소년|아동|어린이|유아"
);
re!(ENDS_IN_AGE, r"\d\s?세(?:\s?(?:이상|이하|미만|까지))?$");
// The young themselves: "한부모가족의 만 18세 미만 아동".
re!(
    YOUNGER,
    r"(\d{1,2})\s?세\s?(?:미만|이하)(?:의|인)?\s?(?:영유아|유아|아동|어린이|청소년)$"
);
// Somebody described, not named: "거주하는 자", "이하인 사람". A list of such
// is as often one of conditions that all hold.
re!(
    DESCRIBED,
    r"(?:[은는한된린운둔진친을할]|[상하만내과중자구대원]인)\s?(?:자|사람|분|가구|세대|가정)$"
);
// But "장애인이 있는 세대" names a household by who is in it.
re!(WITH_A_MEMBER, r"[이가]\s?있는\s?(?:가구|세대|가정)$");
re!(
    MADE_UP_OF,
    r"^(?:인\s?(?:자|사람))?(?:으)?로\s?(?:만\s?)?구성된"
);
re!(SENIOR_NAME, r"노인|어르신|고령|경로|시니어|실버|독거");
re!(RESIDES, r"거주|주소|[주시군구도국]민|전입");
re!(
    LINE_LABEL,
    r"^(?:\(([^()]{1,20})\)|([^:：]{1,40}?)\s?[:：])\s*"
);
// "지원대상자" heads a list and is none of its groups.
re!(HEADS_A_LIST, r"^[가-힣\s]{0,5}대상자?$");
// A list of who comes first: the others get the benefit too.
re!(COMES_FIRST, r"우선|순위|가점|우대");
// "65세 이상의 다음에 해당하는 사람" heads the lines after it.
re!(OF_ALL_AFTER, r"다음|아래");
// "(신청자격) …", "소득기준 : …": what all of a list must meet.
re!(A_CONDITION, r"(?:자격|요건|조건|기준)$");
re!(
    ALL_HOLD,
    r"모든\s?(?:조건|요건|자격|기준|사항)|(?:모두|전부|동시에)\s?(?:충족|해당|만족|갖)"
);
re!(AND_ALSO, r"(?:이면서|이며|이고|(?:으)?로서)\s?$|이면서");
re!(OF_ALL_BEFORE, r"중(?:에서)?\s|로서|이면서|이며|이고|모두");
// "18세 미만의 손자녀", and "65세 이상 참전유공자의 유족".
re!(
    A_CHILDS,
    r"^(?:의|인)?\s?(?:미혼\s?)?(?:자녀|손자녀|손자|손녀)"
);
re!(CHILD_APPLIES, r"자녀(?:$|로\s|로서|[.,])");
const ADULT: i32 = 19;
re!(
    THE_SURVIVEDS,
    r"^(?:의|인)?\s?[가-힣·]+의\s?(?:유족|유가족|미망인)"
);

/// "20~75세의 청년, 은퇴자, 주부" is no age of the young.
const OLDER_FROM: i32 = 50;
/// The least age a benefit for the old begins at.
const SENIOR: i32 = 60;

/// One way into a benefit: an entry of a list of people, with all the notice
/// says under it.
struct Way<'a> {
    /// The words that name the people.
    name: &'a str,
    /// Where these and all under them stand in the text.
    at: Vec<std::ops::Range<usize>>,
    /// The lines under it.
    below: Vec<&'a str>,
    /// The entry's place on a line that lists several.
    inline: Option<usize>,
    /// The line begins with the name of the group: "(청년) …", "청년 : …".
    labelled: bool,
    /// The target of one section of several, each with its own.
    section: bool,
}

fn place_in(text: &str, part: &str) -> std::ops::Range<usize> {
    let from = part.as_ptr() as usize - text.as_ptr() as usize;
    from..from + part.len()
}

/// The lists of people in `text`, each as its ways in. The entries of a list
/// stand under one line, or under lines that differ in a figure only ("이용료
/// 감면(50%)", "이용료 감면(30%)"), or are the target each section names.
fn ways(text: &str) -> Vec<Vec<Way<'_>>> {
    let items = items(text);
    let label = |line: &str| {
        let found = LINE_LABEL.captures(line)?;
        let name = place_in(line, found.get(1).or(found.get(2))?.as_str());
        Some((name, found.get(0)?.end()))
    };
    let mut lists: std::collections::BTreeMap<(Option<usize>, String), Vec<usize>> =
        Default::default();
    for (at, item) in items.iter().enumerate() {
        if item.note || is_left_out(&items, at) {
            continue;
        }
        let above = item.parent.map(|p| &items[p]);
        let key = match above {
            None => (None, String::new()),
            Some(above) => (
                above.parent,
                above.text.chars().filter(|c| !c.is_ascii_digit()).collect(),
            ),
        };
        lists.entry(key).or_default().push(at);
        if let (Some(above), Some((name, _))) = (above, label(item.text)) {
            let name = &item.text[name];
            if HEADS_A_LIST.is_match(name) {
                lists
                    .entry((above.parent, format!("\n{name}")))
                    .or_default()
                    .push(at);
            }
        }
    }
    let below = |top: usize| -> Vec<&str> {
        (0..items.len())
            .filter(|i| {
                std::iter::successors(items[*i].parent, |i| items[*i].parent).any(|i| i == top)
            })
            .map(|i| items[i].text)
            .collect()
    };
    let a_condition = |at: &usize| {
        let line = items[*at].text;
        let lead = label(line).map_or("", |(name, _)| &line[name]);
        AGE_LABEL.is_match(lead) || A_CONDITION.is_match(lead.trim_end())
    };
    let above = |at: &usize| items[*at].parent.map(|p| items[p].text);
    let heads = |at: &usize| {
        above(at).is_some_and(|above| {
            AGE_LABEL.is_match(above) || EXCLUDES.is_match(above) || COMES_FIRST.is_match(above)
        })
    };
    lists
        .into_iter()
        .filter(|(_, list)| !list.iter().any(|at| a_condition(at) || heads(at)))
        .map(|((_, key), list)| {
            let section = key.starts_with('\n');
            let above: Vec<&str> = list.iter().filter_map(above).collect();
            let mut out = Vec::new();
            for at in list {
                let line = items[at].text;
                let (name, rest) = match label(line) {
                    Some((name, end)) => (Some(&line[name]), &line[end..]),
                    None => (None, line),
                };
                let groups = |line| {
                    listed(line, |part| {
                        is_group(part) || ends_in_seniors(part) || ENDS_IN_AGE.is_match(part.trim())
                    })
                };
                let parts = groups(rest);
                let labelled = !section && parts.len() == 1 && name.is_some_and(is_group);
                let parts = match name {
                    Some(name) if labelled => groups(name),
                    _ if section => vec![rest],
                    _ => parts,
                };
                let several = parts.len() > 1;
                let below = below(at);
                out.extend(parts.into_iter().enumerate().map(|(i, name)| {
                    Way {
                        name,
                        at: match several {
                            true => vec![place_in(text, name)],
                            // A remark under it may speak of the whole list.
                            false => {
                                std::iter::once(place_in(text, line))
                                    .chain(below.iter().map(|line| place_in(text, line)).filter(
                                        |place| !text[..place.start].trim_end().ends_with('*'),
                                    ))
                                    .collect()
                            }
                        },
                        below: match several {
                            true => Vec::new(),
                            false => below.clone(),
                        },
                        inline: several.then_some(i),
                        labelled,
                        section,
                    }
                }));
            }
            (above, out)
        })
        .filter(|(above, list)| list.len() > 1 && !of_all(above, list))
        .map(|(_, list)| list)
        .collect()
}

/// Whether every entry of `list` holds of the same people: a line `above` it
/// says so, or is headed as conditions ("학생 지원자격"). Not where it names one
/// of the entries too ("신혼부부 및 청년으로 아래의 모든 조건을 충족하는 자"):
/// it lists them.
fn of_all(above: &[&str], list: &[Way<'_>]) -> bool {
    above.iter().any(|above| {
        (ALL_HOLD.is_match(above) || A_CONDITION.is_match(bare(above).trim_end()))
            && !list
                .iter()
                .any(|way| way.is_other() && way.is_named_in(above))
    })
}

impl Way<'_> {
    fn holds(&self, at: usize) -> bool {
        self.at.iter().any(|range| range.contains(&at))
    }

    /// Whether the way, or one of those it leads to ("다음에 해당하는 사람"),
    /// has a name, and one that says nothing of an age.
    fn is_other(&self) -> bool {
        let named = |name: &str| {
            let name = bare(name);
            is_group(&name)
                && !HEADS_A_LIST.is_match(&name)
                && (self.section
                    || (!DESCRIBED.is_match(&name) || WITH_A_MEMBER.is_match(&name))
                        && !RESIDES.is_match(&name)
                        && !NAMED_BY_AGE.is_match(&name)
                        && !ANY_AGE.is_match(&name))
        };
        named(self.name)
            || DESCRIBED.is_match(self.name) && self.below.iter().any(|name| named(name))
    }

    /// Whether the title names these people beside those of an age.
    fn is_in(&self, title: &str) -> bool {
        NAMED_BY_AGE.is_match(title) && self.is_named_in(title)
    }

    fn is_named_in(&self, title: &str) -> bool {
        let name = bare(self.name);
        let name = name.split_whitespace().last().unwrap_or("");
        name.chars().count() > 2
            && title
                .match_indices(name)
                .any(|(at, _)| !title[..at].ends_with(|c: char| c.is_alphabetic()))
    }

    /// Whether the age at `at` is this way's and not said of the whole list:
    /// in a line of several, "65세 이상 수급자, 장애인" and "수급자, 장애인 중
    /// 65세 이상" are of all; a line by itself must name its people.
    fn has_its_own_age(&self, text: &str, at: usize, band: &AgeBand) -> bool {
        if self.labelled || self.section {
            return true;
        }
        let bare = bare(self.name);
        let Some(place) = self.inline else {
            return is_group(&bare) && !DESCRIBED.is_match(&bare) && !RESIDES.is_match(&bare)
                || NAMED_BY_AGE.is_match(&bare) && !DESCRIBED.is_match(&bare);
        };
        let own = place_in(text, self.name);
        let lead = &text[own.start..at.max(own.start)];
        let next = text.get(at..own.end).unwrap_or("");
        // "청년(19~39세)이면서, 근로자, 농업인".
        if AND_ALSO.is_match(next) {
            return false;
        }
        let in_brackets = lead.matches('(').count() > lead.matches(')').count();
        in_brackets
            || place > 0 && !OF_ALL_BEFORE.is_match(lead)
            || place == 0
                && (ENDS_IN_AGE.is_match(&bare)
                    || MADE_UP_OF.is_match(&AGE_BOUND.replace(next, ""))
                    || band.max.is_none_or(|max| max < OLDER_FROM)
                        && NAMED_BY_AGE.is_match(bare.split_whitespace().last().unwrap_or("")))
    }
}

re!(
    HEADS_WHAT_FOLLOWS,
    r"(?:으)?로(?:서)?,?\s(?:.*\s)?(?:아래|다음).*$"
);

// "(청년 외) 연소득 6천만원 이하", "청년* 외 임차인": everybody else.
re!(
    ALL_THE_OTHERS,
    r"(?:청년|노인|어르신|고령자)[\s*]*외(?:[\s).,:：]|$)"
);

// Words that let somebody in or leave it to be decided.
re!(
    LETS_IN,
    r"포함|가능|인정|허용|예외|기타|누구나|그\s?(?:외|밖)|이외|외에|라도(?:\s|$)|면\s?(?:됨|된다|됩니다)|[가-힣]할\s?수\s?있(?:는|습|다)|[가-힣]도\s+(?:신청|지원|이용|참여|해당|대상)|(?:지원|신청|모집|선정|접수|참여|연장)(?:함|한다|합니다|됨|된다|됩니다|받음)?$"
);
re!(TOP_MARK, r"^[□■◇◆○◯●ㅇ❍▶►]$");
re!(LOW_MARK, r"^[*·‧ㆍ–-]$");
re!(NUMBER_MARK, r"^\(?\d{1,2}[.)]$");
re!(AN_AGE, r"(\d+)\s?세(\s?미만)?");
re!(CASE, r"경우");
re!(ENDS_IN_A_LIMIT, r"(?:이하|이상|이내|미만|초과)$");
// Another way in: "3개월 이내 혼인 예정 또는 …".
re!(OR_ELSE, r"또는|혹은|거나");
// "세대주를 포함한 세대원 전원이", "거주 중이거나 거주할": said of everybody,
// and of where they live.
re!(
    OF_EVERYBODY,
    r"[가-힣]+\s?포함(?:한|하여)\s[^,]*?(?:전원|모두)|거주[가-힣\s]{0,4}거나\s거주"
);
// A bracket or line that adds those about to be of the same group.
re!(
    ABOUT_TO_BE,
    r"^(?:예정자|예비(?:\s?신혼부부)?|(?:혼인|결혼)\s?예정(?:자|인\s?신혼부부|\s?부부)?)(?:도|을|를)?\s?(?:포함|(?:신청|지원)?\s?가능)?$"
);
re!(OF_A_MARRIAGE, r"혼인|결혼");
re!(
    PARTICLE,
    r"(?:에게|으로서|으로|로서|로|이며|이고|이면서|도|은|는|이|가|을|를|의|만|과|와|인)$"
);
// "무주택자이며", "무소득자의 경우", "받은 자로": what holds of somebody, not
// who comes in.
re!(SAID_OF, r"(?:이며|이고|이면서|으로서|으로|로서|로|의)$");
re!(
    NO_PERSON,
    r"^(?:혼인|결혼|본인|출생|개인|(?:중|예정|이하|이상|이내|미만)인)$"
);
re!(SOMEBODY, r"^(?:자|사람|분|가구|세대|가정)$");
re!(
    DESCRIBES,
    r"(?:[은는한된린운둔진친닌을할]|이하|이상|이내|미만|인|의)$"
);
// More words for people, in a sentence rather than as an entry.
re!(ALSO_PEOPLE, r"(?:층|산모|임부)$");
// "혼인신고일 7년 이내 등": there are more.
re!(GOES_ON, r"(?:^|\s|이하|이상|이내|미만|초과)등$");
// "신생아를 출산한 가구": who that is does not follow from the entry it stands
// at, unless that is about children too.
re!(
    OF_A_CHILD,
    r"자녀|아동|영유아|신생아|태아|임신|출산|출생|양육|육아|입양|돌보|돌봄"
);
re!(A_RELATIVE, r"^(?:부모|배우자|보호자)$");
re!(OWNS, r"^(?:연?소득|소유|재산)");

/// Whether `piece`, a line without its brackets or what one of them holds,
/// may let in anybody but the `found` people and those of the `aged` names.
/// `inside`: it stands at an entry already told, where "주택이 없는 자" is
/// that entry's; `of_families`: at one of people with children. It is asked
/// for the form of the sentence, and what is not understood counts as letting
/// somebody in.
fn may_let_in(
    piece: &str,
    inside: bool,
    of_families: bool,
    found: &[OtherWay],
    aged: &[String],
    stated: &[AgeBand],
) -> bool {
    let piece = piece.trim().trim_end_matches(['.', ',', ';']);
    let newlywed = found.contains(&OtherWay::Newlywed);
    if inside && newlywed && ABOUT_TO_BE.is_match(piece) {
        return false;
    }
    let piece = OF_EVERYBODY.replace_all(piece, " ");
    let of_the_stated = |piece: &str| {
        AN_AGE.captures_iter(piece).all(|age| {
            let number = age[1].parse::<i32>().ok();
            let highest = number.map(|n| n - i32::from(age.get(2).is_some()));
            stated
                .iter()
                .any(|band| number == band.min || highest == band.max)
        })
    };
    if LETS_IN.is_match(&piece)
        || WITH_A_MEMBER.is_match(&piece)
        || CASE.is_match(&piece) && !(inside && ENDS_IN_A_LIMIT.is_match(&piece))
        || ANY_AGE.is_match(&piece) && !(inside && of_the_stated(&piece))
    {
        return true;
    }
    let ors = OR_ELSE.split(&piece).collect::<Vec<_>>();
    if ors.len() > 1 && !(inside && newlywed && ors.iter().all(|side| OF_A_MARRIAGE.is_match(side)))
    {
        return true;
    }
    piece
        .split([',', '/', '·', 'ㆍ', ':', '：', ';'])
        .any(|clause| {
            let words: Vec<&str> = clause.split_whitespace().collect();
            let other_family = !of_families && OF_A_CHILD.is_match(clause);
            GOES_ON.is_match(clause.trim())
                || (0..words.len()).any(|i| {
                    let word = words[i].trim_matches(|c: char| !c.is_alphanumeric());
                    let known = |name: &str| {
                        let phrase = [&words[..i], &[name]].concat().join(" ");
                        OtherWay::named(&phrase).or_else(|| OtherWay::named(name))
                    };
                    let people = |name: &str| {
                        !NO_PERSON.is_match(name)
                            && (is_group(name)
                                || ALSO_PEOPLE.is_match(name)
                                || known(name).is_some())
                    };
                    let next = words.get(i + 1).copied().unwrap_or("");
                    let stem = PARTICLE.replace(word, "");
                    let Some(name) = [word, &stem].into_iter().find(|name| people(name)) else {
                        return false;
                    };
                    // "장애인 등", "국가유공자등".
                    if name.ends_with('등') || next.starts_with('등') {
                        return true;
                    }
                    let told = known(name).is_some_and(|way| found.contains(&way))
                        || aged.iter().any(|age| age == name)
                        || newlywed
                            && name == "부부"
                            && (next == "모두" || OF_A_MARRIAGE.is_match(clause));
                    let described = inside
                        && !other_family
                        && SOMEBODY.is_match(name)
                        && i > 0
                        && DESCRIBES.is_match(words[i - 1]);
                    let among = inside && next == "중";
                    let said_of = inside && known(name).is_none() && SAID_OF.is_match(word);
                    let owner = inside && A_RELATIVE.is_match(name) && OWNS.is_match(next);
                    !(told || described || among || said_of || owner)
                })
        })
}

/// `line` without its brackets, and what each of them holds.
fn pieces(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line.to_owned();
    while let Some(found) = BRACKETS.find(&rest) {
        out.push(found.as_str()[1..found.len() - 1].to_owned());
        rest.replace_range(found.range(), " ");
    }
    out.push(rest);
    out
}

/// The people `texts` let in whatever their age, beside those of the `stated`
/// ages. Empty unless every entry of every list of people is an age or
/// somebody the profile asks about, and the rest of the texts lets in nobody
/// else: one entry of anybody else ("청년 외", "그 밖에 필요한 사람"), a
/// remark, a line or a bracket that adds somebody, or a word that no age is
/// asked, and nobody is known to have no way in.
pub fn other_ways(texts: &[&str], stated: &[AgeBand]) -> Vec<OtherWay> {
    let mut found = Vec::new();
    let mut all_aged: Vec<String> = Vec::new();
    // Every line: without the names already told, whether it is about them, and
    // whether about those with children alone.
    let mut lines: Vec<(String, bool, bool)> = Vec::new();
    for text in texts {
        if NO_AGE_LIMIT.is_match(text) || ALL_THE_OTHERS.is_match(text) {
            return Vec::new();
        }
        let ages: Vec<usize> = stated
            .iter()
            .flat_map(|band| {
                let same = |age: &StatedBand| {
                    band.min.is_some() && band.min == age.band.min
                        || band.max.is_some() && band.max == age.band.max
                };
                stated_beside(text, *band).into_iter().filter(same)
            })
            .map(|age| place_in(text, age.quote).start)
            .collect();
        let lists = ways(text);
        // "청년", also in "청년으로 아래 조건에 부합하는 자".
        let by_age = |way: &Way| {
            let name = bare(way.name);
            let name = HEADS_WHAT_FOLLOWS.replace(&name, "");
            let last = name.split_whitespace().last().unwrap_or("");
            NAMED_BY_AGE.is_match(last).then(|| last.to_owned())
        };
        let states_an_age = |way: &Way| {
            ages.iter().any(|at| match by_age(way) {
                Some(_) => way.holds(*at),
                None => way.at[0].contains(at),
            })
        };
        // Those of an age, whose age may stand at another mention of them.
        let aged: Vec<String> = lists
            .iter()
            .flatten()
            .filter(|way| states_an_age(way))
            .filter_map(by_age)
            .collect();
        let of_an_age = |way: &Way| {
            states_an_age(way)
                || by_age(way).is_some_and(|name| aged.contains(&name))
                || is_seniors(way.name) && stated.iter().any(|band| band.min >= Some(SENIOR))
        };
        // What stands under an entry already told is more about it.
        let told: Vec<std::ops::Range<usize>> = lists
            .iter()
            .flatten()
            .filter(|way| OtherWay::named(way.name).is_some() || of_an_age(way))
            .flat_map(|way| way.at[1..].iter().cloned())
            .collect();
        for list in &lists {
            // "지원대상 : …" beside "대상주택 : …": headings, not people.
            let headings = list.iter().any(|way| {
                let line = &text[..way.at[0].start];
                let label = line[line.rfind('\n').map_or(0, |at| at + 1)..].trim_end();
                HEADS_A_LIST.is_match(way.name)
                    || label.ends_with([':', '：'])
                        && HEADS_A_LIST.is_match(label.trim_matches(|c: char| !c.is_alphabetic()))
            });
            let people = |way: &Way| {
                is_group(way.name) || OtherWay::named(way.name).is_some() || of_an_age(way)
            };
            if !list.iter().any(people) {
                continue;
            }
            for way in list {
                if told.iter().any(|range| range.contains(&way.at[0].start)) {
                    continue;
                }
                match OtherWay::named(way.name) {
                    Some(named) if !found.contains(&named) => found.push(named),
                    Some(_) => {}
                    None if of_an_age(way) || headings && !is_group(way.name) => {}
                    None => return Vec::new(),
                }
            }
        }
        let items = items(text);
        let of_told: Vec<&Way> = lists
            .iter()
            .flatten()
            .filter(|way| OtherWay::named(way.name).is_some() || of_an_age(way))
            .collect();
        let mut about_them = vec![false; items.len()];
        for (at, item) in items.iter().enumerate() {
            let line = place_in(text, item.text);
            let mut ranges = of_told.iter().flat_map(|way| &way.at);
            if ranges.any(|range| range.start < line.end && line.start < range.end) {
                for up in std::iter::successors(Some(at), |at| items[*at].parent) {
                    about_them[up] = true;
                }
            }
        }
        // A "○", a number or a line without a mark after a list of "-" begins
        // something else, not a part of its last entry.
        let mark = |at: usize| {
            let line = &text[..place_in(text, items[at].text).start];
            line[line.rfind('\n').map_or(0, |at| at + 1)..].trim()
        };
        let outranks = |at: usize| {
            let above = items[at].parent.map_or("", mark);
            mark(at).is_empty() && !above.is_empty()
                || (TOP_MARK.is_match(mark(at)) || NUMBER_MARK.is_match(mark(at)))
                    && LOW_MARK.is_match(above)
        };
        for (at, item) in items.iter().enumerate() {
            let mut up = std::iter::successors(Some(at), |at| items[*at].parent);
            let apart = up.any(outranks);
            let inside = about_them[at] && !apart && !item.note;
            // A line of its own beside the list is one more entry, unless it
            // is a limit.
            let beside = !inside
                && !item.note
                && items.iter().all(|other| other.parent != Some(at))
                && (outranks(at) || item.parent.is_none_or(|up| about_them[up]))
                && !ENDS_IN_A_LIMIT.is_match(item.text);
            if beside {
                return Vec::new();
            }
            let line = place_in(text, item.text);
            let mut rest = item.text.to_owned();
            for way in &of_told {
                let name = place_in(text, way.name);
                let outer = way.name.find(['(', '[']).unwrap_or(way.name.len());
                if OtherWay::named(way.name).is_some()
                    && line.start <= name.start
                    && name.end <= line.end
                {
                    let from = name.start - line.start;
                    rest.replace_range(from..from + outer, &" ".repeat(outer));
                }
            }
            let mut at_it = of_told
                .iter()
                .filter(|way| {
                    let meets =
                        |r: &std::ops::Range<usize>| r.start < line.end && line.start < r.end;
                    way.at.iter().any(meets)
                })
                .map(|way| OtherWay::named(way.name))
                .peekable();
            let of_families = at_it.peek().is_some()
                && at_it.all(|way| {
                    matches!(way, Some(OtherWay::ManyChildren | OtherWay::SingleParent))
                });
            lines.push((rest, inside, of_families));
        }
        let of_ages = of_told.iter().filter(|way| of_an_age(way));
        all_aged.extend(of_ages.filter_map(|way| by_age(way)));
    }
    let adds = |(line, inside, of_families): &(String, bool, bool)| {
        pieces(line)
            .iter()
            .any(|piece| may_let_in(piece, *inside, *of_families, &found, &all_aged, stated))
    };
    if lines.iter().any(adds) {
        return Vec::new();
    }
    found
}

/// Whether `texts` beside those for the applicant, the title and what is
/// given, speak of people the profile asks about who are not among `found`.
pub fn names_others(texts: &[&str], found: &[OtherWay]) -> bool {
    texts
        .iter()
        .flat_map(|text| text.split(|c: char| !c.is_alphanumeric()))
        .any(|word| {
            [word, &PARTICLE.replace(word, "")]
                .into_iter()
                .filter_map(OtherWay::named)
                .any(|way| !found.contains(&way))
        })
}

/// The age of one of several ways in that the source codes for all of them.
pub struct OneWaysAge {
    /// The ages that admit by a way of their own; empty when the text gives
    /// the applicant none.
    pub stated: Vec<AgeBand>,
    pub quote: String,
}

/// Whether the line of `text` that holds `age` lets people of it in: it begins
/// with the age, or a label and the age, and ends in their name.
fn starts_an_entry(text: &str, age: &str) -> bool {
    if !text.as_bytes().as_ptr_range().contains(&age.as_ptr()) {
        return false;
    }
    items(text).iter().enumerate().any(|(at, item)| {
        let place = place_in(text, item.text);
        let age = place_in(text, age);
        if item.note || !place.contains(&age.start) || place.end < age.end {
            return false;
        }
        let lead = &text[place.start..age.start];
        (lead.is_empty() || lead.trim_end().ends_with([':', '：']))
            && names_people(item.text)
            && !is_left_out(&items(text), at)
    })
}

/// Whether the coded band is no condition of everybody the texts let in: they
/// list several ways in, and an age belongs to some of them only. `None` where
/// the texts state a coded bound outside such a list, or `title` names people
/// of an age and none of the others.
pub fn one_ways_age(title: &str, texts: &[&str], coded: AgeBand) -> Option<OneWaysAge> {
    let touches = |band: &AgeBand| {
        band.min.is_some() && band.min == coded.min || band.max.is_some() && band.max == coded.max
    };
    // The ages of `band` the code admits too: only these are sure.
    let agreed = |band: &AgeBand| {
        let both = AgeBand {
            min: band.min.max(coded.min),
            max: match (band.max, coded.max) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
        };
        both.max
            .is_none_or(|max| both.min.is_none_or(|min| min <= max))
            .then_some(both)
    };
    let mut found: Option<OneWaysAge> = None;
    let mut titled = false;
    let mut coded_there = false;
    for text in texts {
        let bands: Vec<(usize, StatedBand)> = stated_beside(text, coded)
            .into_iter()
            .map(|band| (place_in(text, band.quote).start, band))
            .collect();
        let mut own = vec![false; bands.len()];
        for list in ways(text) {
            let others: Vec<&Way> = list
                .iter()
                .filter(|way| way.is_other() && !bands.iter().any(|(at, _)| way.holds(*at)))
                .collect();
            let in_title = others.len() > 2 || others.iter().any(|way| way.is_in(title));
            let labelled = others.iter().any(|way| way.section)
                || others.iter().any(|way| way.labelled)
                    && list
                        .iter()
                        .any(|way| way.labelled && NAMED_BY_AGE.is_match(way.name));
            if others.len() < if in_title || labelled { 1 } else { 2 } {
                continue;
            }
            let younger = list.iter().find(|way| {
                YOUNGER
                    .captures(&bare(way.name))
                    .and_then(|c| c[1].parse::<i32>().ok())
                    .is_some_and(|age| coded.min.is_some_and(|min| age <= min))
            });
            if let Some(way) = younger {
                titled |= in_title;
                found.get_or_insert(OneWaysAge {
                    stated: Vec::new(),
                    quote: quote(way.name),
                });
            }
            let of_the_list: Vec<(usize, &Way)> = bands
                .iter()
                .enumerate()
                .filter_map(|(i, (at, _))| Some((i, list.iter().find(|way| way.holds(*at))?)))
                .filter(|(_, way)| way.inline.is_some() || !OF_ALL_AFTER.is_match(way.name))
                .collect();
            let is_own = |i: usize, way: &Way| {
                way.has_its_own_age(text, bands[i].0, &bands[i].1.band)
                    || others.len() > 2 && way.inline.is_none() && is_group(way.name)
            };
            // "독거노인, 장애인, 한부모가족": the code gives the age.
            if let Some(way) = list.iter().find(|way| {
                coded.min >= Some(SENIOR)
                    && SENIOR_NAME.is_match(&bare(way.name))
                    && is_group(way.name)
                    && !bands.iter().any(|(at, _)| way.holds(*at))
            }) {
                titled |= in_title;
                coded_there = true;
                let found = found.get_or_insert(OneWaysAge {
                    stated: Vec::new(),
                    quote: quote(way.name),
                });
                if !found.stated.contains(&coded) {
                    found.stated.push(coded);
                }
            }
            let Some((_, first)) = of_the_list.iter().find(|(i, way)| is_own(*i, way)) else {
                continue;
            };
            titled |= in_title;
            let found = found.get_or_insert(OneWaysAge {
                stated: Vec::new(),
                quote: quote(first.name),
            });
            for (i, way) in of_the_list {
                let band = &bands[i].1.band;
                own[i] |= is_own(i, way);
                coded_there |= own[i] && touches(band);
                let admitted = agreed(band).or(is_seniors(way.name).then_some(*band));
                if let Some(ages) = admitted.filter(|ages| !found.stated.contains(ages)) {
                    found.stated.push(ages);
                }
            }
        }
        if bands
            .iter()
            .zip(&own)
            .any(|((_, band), own)| !own && touches(&band.band))
        {
            return None;
        }
    }
    // Ways that share the coded ages out among them ("60~64세 시민",
    // "14~59세 수급자") leave nobody outside it.
    if let (Some(lo), Some(hi)) = (coded.min, coded.max) {
        let stated = found.iter().flat_map(|found| &found.stated);
        let held: std::collections::BTreeSet<i32> = stated
            .clone()
            .flat_map(|band| band.min.unwrap_or(0)..=band.max.unwrap_or(OPEN_ENDED))
            .collect();
        if stated.count() > 1 && held.into_iter().eq(lo..=hi) {
            return None;
        }
    }
    // A bound the text has no word of is an adult's, entered for want of any;
    // a band with both ends was known to somebody.
    found.filter(|_| {
        (coded_there || coded.max.is_none()) && (titled || !NAMED_BY_AGE.is_match(title))
    })
}

/// The words that give the coded age to a relative of the applicant and to
/// nobody else: a child's highest age, or that of the person survived.
///
/// The child may be the one who applies ("24세 이하의 자녀"): the ages then
/// still admit.
pub fn relatives_age(texts: &[&str], coded: AgeBand) -> Option<OneWaysAge> {
    let of_a_child = |max: Option<i32>| {
        coded.min.is_none_or(|min| min < APPLIES_FROM)
            && max
                .zip(coded.max)
                .is_some_and(|(max, coded)| (max..=max + 3).contains(&coded))
    };
    let mut found = None;
    for text in texts {
        for c in AGE_BOUND.captures_iter(text) {
            let whole = c.get(0).expect("group 0");
            let Ok(age) = c[1].parse::<i32>() else {
                continue;
            };
            let (min, max) = match &c[2] {
                "이상" => (Some(age), None),
                "초과" => (Some(age + 1), None),
                "미만" => (None, Some(age - 1)),
                _ => (None, Some(age)),
            };
            let touches = min.is_some() && min == coded.min || max.is_some() && max == coded.max;
            let next = bare(after(text, whole.end(), 60));
            let anothers = match max {
                Some(_) => A_CHILDS.is_match(&next),
                None => THE_SURVIVEDS.is_match(&next),
            };
            if anothers && (touches || of_a_child(max)) {
                let applies = max >= Some(ADULT) && CHILD_APPLIES.is_match(&next);
                found.get_or_insert_with(|| OneWaysAge {
                    stated: applies.then_some(coded).into_iter().collect(),
                    quote: quote(&text[whole.start()..whole.end()])
                        + &quote(after(text, whole.end(), 30)),
                });
            } else if touches {
                return None;
            }
        }
    }
    found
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
/// age band to serve. `applicants` are those of them that say who may apply,
/// not who may not. `own` is the row's title and provider. `coded` is
/// `None` when the source's band is no statement about age.
pub fn read(
    texts: &[&str],
    applicants: &[&str],
    own: &[&str],
    coded: Option<AgeBand>,
    regions: &[String],
) -> (Option<EligibilityText>, AgeBand) {
    let age = match coded {
        Some(coded) => age_text(texts, applicants, coded),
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
