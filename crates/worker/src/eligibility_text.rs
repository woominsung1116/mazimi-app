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

// ── ages ────────────────────────────────────────────────────────────────────

re!(
    AGE_RANGE,
    r"(?:만\s?)?(\d{1,2})\s?세?\s?(?:이상|부터)?\s?[~∼〜～–-]\s?(?:만\s?)?(\d{1,2})\s?세\s?(이하|미만|까지)?|(?:만\s?)?(\d{1,2})\s?세\s?이상\s?[~∼,]?\s?(?:이고\s?|부터\s?)?(?:만\s?)?(\d{1,2})\s?세\s?(이하|미만|까지)"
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

/// The bands `text` states about the applicant's age.
fn stated_bands(text: &str) -> Vec<StatedBand<'_>> {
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
        return None;
    }
    let mut stated: Vec<AgeBand> = Vec::new();
    for b in &bands {
        if !stated.contains(&b.band) {
            stated.push(b.band);
        }
    }
    let quoted = || {
        let mut quotes: Vec<String> = Vec::new();
        for b in &bands {
            let q = quote(b.quote);
            if !quotes.contains(&q) {
                quotes.push(q);
            }
        }
        quotes.join(", ")
    };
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
                quote: quoted(),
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
    let stated = stated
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
        stated,
        quote: quoted(),
    })
}

/// The band to serve in `min_age`/`max_age`, which every client shows and
/// other lists filter by: it holds the coded and the stated ages, so a
/// contradicted code is never shown as the limit. Several bands with a gap
/// between them have no such pair.
fn served_band(age: &AgeText) -> AgeBand {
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
const SEP: &str = "[·‧ㆍ∙・/,]";

static HOME_OR_ROUTE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let route = format!("(?:{WORK}|{STUDY}|{ACTIVE})");
    let clause = "[^.\\n;※○□❍]";
    [
        // "거주‧활동", "거주/재직/재학", "거주 또는 직장"
        format!(
            r"거주\s?(?:지|자)?\s?(?:{SEP}|{OR})\s?(?:(?:관내|도내|시내|(?:{SIDO})(?:특별시|광역시|도|시)?)\s?(?:에서|에|내)?\s?(?:소재\s?)?)?{route}(?:\s?(?:{SEP}|{OR}|및)\s?{route})*"
        ),
        // "재직·거주", "활동 또는 거주"
        format!(r"(?:재직|재학|근무|활동)\s?중?\s?(?:{SEP}|{OR})\s?(?:{route}\s?(?:{SEP}|{OR})\s?)*거주"),
        // "주민등록을 두거나, 관내 기업에 재직중인"
        format!(
            r"(?:거주|주소|주민\s?등록){clause}{{0,28}}(?:{OR}){clause}{{0,36}}(?:{route}|소재지){clause}{{0,14}}"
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
    own.iter().any(|text| text.contains(area))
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
                if NOT_A_ROUTE.is_match(m.as_str())
                    || NOT_A_ROUTE.is_match(after(text, m.end(), 18))
                {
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
/// age band to serve. `own` is the row's title and provider.
pub fn read(
    texts: &[&str],
    own: &[&str],
    coded: AgeBand,
    regions: &[String],
) -> (Option<EligibilityText>, AgeBand) {
    let age = age_text(texts, coded);
    let band = age.as_ref().map_or(coded, served_band);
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
