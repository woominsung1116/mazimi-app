//! What a catalogue search asks for: its words, the place it names, the
//! other names of a programme and, when nothing is found, the nearest
//! wording the catalogue does have.
//!
//! Everything is decided from stored data: the district table, the
//! catalogue's own titles and `program_search_aliases`. A reading that is not
//! certain is no reading: the words are then matched as plain text.

use mazimi_core::{canonical_region_code, structural};
use mazimi_worker::district_codes::DISTRICTS;
use sqlx::PgPool;
use std::time::Duration;
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::routes::programs::{plain, search_patterns, search_text, searched_sql};

/// A 시·도 or 시·군·구 the search names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub region: &'static str,
    pub district: Option<String>,
    /// The words that name it, as typed.
    pub words: String,
}

/// A search as the catalogue list reads it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Search {
    /// The words to match ([`search_text`]) without those of `place`; the
    /// place's own words when it names nothing else.
    pub text: String,
    /// The whole query, place included.
    pub whole: String,
    pub place: Option<Place>,
    /// The query is only a place.
    pub place_only: bool,
    /// The query names a place outside the viewer's region that is not one
    /// certain place ("고성군"): the viewer's region does not limit it.
    pub elsewhere: bool,
    /// Programmes the query calls by a stored alias.
    pub named: Vec<Uuid>,
    /// Match the row's support text too: the search found nothing without.
    pub wide: bool,
}

impl Search {
    /// The words of `text` as a prefix query over `program_search_tsv`.
    /// Letters and digits only, so nothing in it is query syntax.
    pub(crate) fn prefixes(&self) -> String {
        self.text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(|word| format!("{word}:*"))
            .collect::<Vec<_>>()
            .join(" & ")
    }
}

/// Read the search of a list request. `None` when it is blank.
pub(crate) async fn read(
    pool: &PgPool,
    q: Option<&str>,
    region: Option<&str>,
    district: Option<&str>,
) -> sqlx::Result<Option<Search>> {
    let Some(whole) = search_text(q) else {
        return Ok(None);
    };
    let words: Vec<&str> = whole.split(' ').collect();
    let viewer = region.and_then(canonical_region_code);
    // The viewer's own 시·군·구, as the district table holds it.
    let home = match district.map(structural::current_district) {
        Some(structural::Current::Current(code))
            if structural::district_region(&code) == viewer =>
        {
            Some(code)
        }
        _ => None,
    };
    let mut search = Search {
        text: whole.clone(),
        whole: whole.clone(),
        ..Search::default()
    };
    match place(&words, viewer, home.as_deref()) {
        Reading::Place(place, certain) => {
            if certain || is_a_place_in_titles(pool, &place.words, &[place.region]).await? {
                let named: Vec<&str> = place.words.split(' ').collect();
                let rest: Vec<&str> = words
                    .iter()
                    .filter(|word| !named.contains(word))
                    .copied()
                    .collect();
                search.place_only = rest.is_empty();
                if !rest.is_empty() {
                    search.text = rest.join(" ");
                }
                search.place = Some(place);
            }
        }
        Reading::Elsewhere(word, regions, certain) => {
            search.elsewhere = certain || is_a_place_in_titles(pool, &word, &regions).await?
        }
        Reading::Text => {}
    }
    search.named = named(pool, &search).await?;
    Ok(Some(search))
}

#[derive(Debug, PartialEq, Eq)]
enum Reading {
    /// The place, and whether the words can mean nothing else.
    Place(Place, bool),
    /// A name several places have, none of them in the viewer's region: the
    /// word, their regions, and whether it can mean nothing else.
    Elsewhere(String, Vec<&'static str>, bool),
    Text,
}

/// The current code and sido of each district `word` names, and whether
/// `word` is its official name ("수원시"), not only its stem ("수원").
fn districts(word: &str) -> Vec<(String, &'static str, bool)> {
    DISTRICTS
        .iter()
        .filter_map(|(code, _, name)| {
            // "수원시 영통구" is called 영통구.
            let own = name.split(' ').next_back()?;
            let stem = own.strip_suffix(['시', '군', '구'])?;
            let full = word == own;
            if !full && (word != stem || stem.chars().count() < 2) {
                return None;
            }
            let structural::Current::Current(code) = structural::current_district(code) else {
                return None;
            };
            let region = structural::district_region(&code)?;
            Some((code, region, full))
        })
        .collect()
}

/// [`read_place`], where a name that is a 시·도 and also a 시 is the viewer's
/// own 시 ("광주" for a member in 경기 광주), if it names nothing further.
fn place(words: &[&str], viewer: Option<&str>, home: Option<&str>) -> Reading {
    let reading = read_place(words, viewer, home);
    let Reading::Place(place, _) = &reading else {
        return reading;
    };
    if place.district.is_some() || Some(place.region) == viewer {
        return reading;
    }
    match districts(&place.words)
        .into_iter()
        .find(|d| Some(d.0.as_str()) == home)
    {
        Some((code, region, _)) => Reading::Place(
            Place {
                region,
                district: Some(code),
                words: place.words.clone(),
            },
            true,
        ),
        None => reading,
    }
}

fn read_place(words: &[&str], viewer: Option<&str>, home: Option<&str>) -> Reading {
    let mut sido: Option<&'static str> = None;
    let mut district: Option<(String, &'static str, bool)> = None;
    let mut elsewhere = None;
    let mut named: Vec<&str> = Vec::new();
    for word in words {
        let code = canonical_region_code(word);
        let mut found = districts(word);
        // "경기 광주": a second 시·도 name is a district of the first.
        if let (Some(code), None) = (code, sido) {
            if district.as_ref().is_some_and(|d| d.1 != code) {
                return Reading::Text;
            }
            sido = Some(code);
            named.push(word);
            continue;
        }
        if found.is_empty() {
            match code {
                Some(code) if sido != Some(code) => return Reading::Text,
                _ => continue,
            }
        }
        let known = sido.or(district.as_ref().map(|d| d.1));
        let official = found.iter().any(|d| d.2);
        if let Some(region) = known {
            found.retain(|d| d.1 == region);
        } else if found.len() > 1 {
            // One of several namesakes is the viewer's own.
            let own = |d: &(String, &str, bool)| Some(d.1) == viewer;
            if found.iter().filter(|d| own(d)).count() == 1 {
                found.retain(own);
            } else if viewer.is_some() && !found.iter().any(own) {
                let regions = found.iter().map(|d| d.1).collect();
                elsewhere = Some(Reading::Elsewhere(word.to_string(), regions, official));
            }
        } else if found[0].2
            && Some(found[0].0.as_str()) != home
            && canonical_region_code(word.trim_end_matches('시')).is_some()
        {
            // "광주시" is a city of 경기 and what people call the 광역시.
            continue;
        }
        if found.len() != 1 {
            continue;
        }
        let (code, region, full) = found.remove(0);
        match &district {
            Some((outer, ..)) if structural::district_covers(outer, &code) != Some(true) => {
                return Reading::Text
            }
            _ => district = Some((code, region, full)),
        }
        named.push(word);
    }
    let words = named.join(" ");
    match (sido, district) {
        (_, Some((code, region, full))) => Reading::Place(
            Place {
                region,
                district: Some(code),
                words,
            },
            full || sido.is_some(),
        ),
        (Some(region), None) => Reading::Place(
            Place {
                region,
                district: None,
                words,
            },
            true,
        ),
        (None, None) => elsewhere.unwrap_or(Reading::Text),
    }
}

/// Whether the catalogue's titles use the bare stem of a district as a place
/// of `regions`: at least four in five of the titles with a word starting
/// with it are of those 시·도. "고령" (고령운전자), "장수" (장수축하금) and "수영" are not.
async fn is_a_place_in_titles(pool: &PgPool, word: &str, regions: &[&str]) -> sqlx::Result<bool> {
    // One word of the district table: letters only.
    let (all, there): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE regions && $2) FROM current_programs
         WHERE title ~ ('(^|[^[:alnum:]])' || $1)",
    )
    .bind(word)
    .bind(regions)
    .fetch_one(pool)
    .await?;
    Ok(there * 5 >= all * 4)
}

/// The programmes the query calls by a stored alias: the alias is in the
/// query (or starts with it, three letters or more) and every other word is
/// in the row.
async fn named(pool: &PgPool, search: &Search) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar(
        "SELECT DISTINCT p.id FROM program_search_aliases a
         JOIN programs p ON p.source_type = a.source_type AND p.source_id = a.source_id
         WHERE p.is_active
           AND (strpos(replace(lower($1), ' ', ''), lower(a.alias)) > 0
                OR (char_length($1) >= 3 AND starts_with(lower(a.alias), replace(lower($1), ' ', ''))))
           AND NOT EXISTS (
               SELECT 1 FROM regexp_split_to_table(lower($1), ' ') AS word
               WHERE strpos(lower(concat_ws(' ', a.alias, p.title, p.provider_name, p.summary)), word) = 0)",
    )
    .bind(&search.text)
    .fetch_all(pool)
    .await
}

/// Corrections that scan at one time. Anyone may send unknown words: many
/// wait for each other here, not in the pool every other request uses.
static SCANS: Semaphore = Semaphore::const_new(2);

/// How long a search waits for its turn; then it has no correction.
const SCAN_WAIT: Duration = Duration::from_secs(2);

/// The search with the one word the catalogue does not have replaced by the
/// nearest one its titles do. `None` when it has all of them, lacks more than
/// one (that is another subject, not a slip), nothing is near or
/// [`SCAN_WAIT`] is over. Two scans of the catalogue at most, whatever the number of words.
pub(crate) async fn corrected(pool: &PgPool, search: &Search) -> sqlx::Result<Option<Search>> {
    let Ok(Ok(_scan)) = tokio::time::timeout(SCAN_WAIT, SCANS.acquire()).await else {
        return Ok(None);
    };
    let words: Vec<&str> = search.text.split(' ').collect();
    let columns: Vec<String> = (1..=words.len())
        .map(|n| {
            format!(
                "COALESCE(bool_or(row.text LIKE ALL(${n}::text[])), false)",
                n = n
            )
        })
        .collect();
    // OFFSET 0 keeps the text of a row computed once for all the words.
    let known = format!(
        "SELECT ARRAY[{}] FROM (SELECT {} AS text FROM catalogue_programs programs OFFSET 0) row",
        columns.join(", "),
        searched_sql("programs.")
    );
    let mut query = sqlx::query_scalar::<_, Vec<bool>>(&known);
    for word in &words {
        query = query.bind(search_patterns(word));
    }
    let known = query.fetch_one(pool).await?;
    let mut unknown = (0..words.len()).filter(|at| !known[*at]);
    let (Some(at), None) = (unknown.next(), unknown.next()) else {
        return Ok(None);
    };
    let slip: Vec<char> = plain(words[at]).chars().collect();
    if slip.len() < 2 || slip.iter().any(|c| !c.is_alphanumeric()) {
        return Ok(None);
    }
    // One slip leaves one half of the word as it is.
    let (head, tail) = slip.split_at(slip.len() / 2);
    let half = |part: &[char]| format!("%{}%", part.iter().collect::<String>());
    let titles: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT title FROM catalogue_programs
         WHERE replace(title, ' ', '') ILIKE $1 OR replace(title, ' ', '') ILIKE $2",
    )
    .bind(half(head))
    .bind(half(tail))
    .fetch_all(pool)
    .await?;
    let Some(meant) = nearest(&slip, &titles) else {
        return Ok(None);
    };
    let mut words: Vec<String> = words.into_iter().map(str::to_owned).collect();
    words[at] = meant;
    let text = words.join(" ");
    let mut search = Search {
        whole: text.clone(),
        text,
        wide: false,
        ..search.clone()
    };
    search.named = named(pool, &search).await?;
    Ok(Some(search))
}

/// The jamo of a syllable, any other character as itself (lower case).
fn jamo(text: &[char]) -> Vec<char> {
    let mut out = Vec::new();
    for c in text {
        match (*c as u32).checked_sub(0xAC00).filter(|s| *s < 11_172) {
            Some(s) => {
                let part = |base: u32, n: u32| char::from_u32(base + n).unwrap_or(*c);
                out.push(part(0x1100, s / 588));
                out.push(part(0x1161, s % 588 / 28));
                if s % 28 > 0 {
                    out.push(part(0x11A7, s % 28));
                }
            }
            None => out.extend(c.to_lowercase()),
        }
    }
    out
}

fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let cost = diagonal + usize::from(x != y);
            diagonal = row[j + 1];
            row[j + 1] = cost.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// Two jamo a slip swaps: vowels that sound the same, or keys that touch on
/// the 두벌식 keyboard (a tense consonant is the shifted plain one).
fn alike(a: char, b: char) -> bool {
    ["ㅐㅒㅔㅖ", "ㅙㅚㅞ"]
        .iter()
        .any(|same| same.contains(letter(a)) && same.contains(letter(b)))
}

fn neighbours(a: char, b: char) -> bool {
    const ROWS: [&str; 3] = [
        "ㅂㅈㄷㄱㅅㅛㅕㅑㅐㅔ",
        "ㅁㄴㅇㄹㅎㅗㅓㅏㅣ",
        "ㅋㅌㅊㅍㅠㅜㅡ",
    ];
    const SHIFTED: [(char, char); 7] = [
        ('ㅃ', 'ㅂ'),
        ('ㅉ', 'ㅈ'),
        ('ㄸ', 'ㄷ'),
        ('ㄲ', 'ㄱ'),
        ('ㅆ', 'ㅅ'),
        ('ㅒ', 'ㅐ'),
        ('ㅖ', 'ㅔ'),
    ];
    let key = |c: char| {
        let c = letter(c);
        let c = SHIFTED.iter().find(|(s, _)| *s == c).map_or(c, |k| k.1);
        ROWS.iter().enumerate().find_map(|(row, keys)| {
            let column = keys.chars().position(|k| k == c)?;
            Some((row as i32, column as i32))
        })
    };
    let (Some(mut a), Some(mut b)) = (key(a), key(b)) else {
        return false;
    };
    if a.0 > b.0 {
        std::mem::swap(&mut a, &mut b);
    }
    match b.0 - a.0 {
        0 => (a.1 - b.1).abs() <= 1,
        // A lower row sits half a key to the right.
        1 => matches!(a.1 - b.1, 0 | 1),
        _ => false,
    }
}

/// The letter of a jamo of [`jamo`], the same for an initial and a final.
fn letter(c: char) -> char {
    const INITIALS: &str = "ㄱㄲㄴㄷㄸㄹㅁㅂㅃㅅㅆㅇㅈㅉㅊㅋㅌㅍㅎ";
    const VOWELS: &str = "ㅏㅐㅑㅒㅓㅔㅕㅖㅗㅘㅙㅚㅛㅜㅝㅞㅟㅠㅡㅢㅣ";
    const FINALS: &str = "ㄱㄲㄳㄴㄵㄶㄷㄹㄺㄻㄼㄽㄾㄿㅀㅁㅂㅄㅅㅆㅇㅈㅊㅋㅌㅍㅎ";
    [(0x1100, INITIALS), (0x1161, VOWELS), (0x11A8, FINALS)]
        .iter()
        .find_map(|(base, letters)| letters.chars().nth((c as u32).checked_sub(*base)? as usize))
        .unwrap_or(c)
}

/// The wording in `titles` one jamo away from `word`, the one most titles
/// have first. A word of up to three syllables is one jamo from many others
/// ("강아지" from a piece of "온라인강의지원", "비행기" from "보행기"), so there
/// only a whole word of a title counts, and only one a slip explains: the
/// jamo swapped is [`alike`] or, of three syllables, a key beside
/// ([`neighbours`]; "장학굼" → "장학금").
fn nearest(word: &[char], titles: &[String]) -> Option<String> {
    let (n, wanted) = (word.len(), jamo(word));
    let mut seen: std::collections::HashMap<Vec<char>, (usize, usize)> = Default::default();
    for title in titles {
        for run in title.split(|c: char| !c.is_alphanumeric()) {
            let run: Vec<char> = run.chars().collect();
            if n <= 3 && run.len() != n {
                continue;
            }
            for window in run.windows(n) {
                if let Some(entry) = seen.get_mut(window) {
                    entry.1 += 1;
                    continue;
                }
                let other = jamo(window);
                let far = distance(&wanted, &other);
                let slip = n > 3
                    || (other.len() == wanted.len()
                        && wanted.iter().zip(&other).all(|(a, b)| {
                            a == b || alike(*a, *b) || (n == 3 && neighbours(*a, *b))
                        }));
                let far = if slip { far } else { usize::MAX };
                seen.insert(window.to_vec(), (far, 1));
            }
        }
    }
    seen.into_iter()
        .filter(|(_, (far, _))| *far <= 1)
        .min_by_key(|(text, (far, count))| (*far, std::cmp::Reverse(*count), text.clone()))
        .map(|(text, _)| text.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(q: &str, viewer: Option<&str>) -> Reading {
        place(&q.split(' ').collect::<Vec<_>>(), viewer, None)
    }

    fn at(region: &'static str, district: Option<&str>, words: &str, certain: bool) -> Reading {
        Reading::Place(
            Place {
                region,
                district: district.map(str::to_owned),
                words: words.into(),
            },
            certain,
        )
    }

    #[test]
    fn a_place_is_read_from_the_district_table() {
        for viewer in [None, Some("seoul")] {
            assert_eq!(read("부산 월세", viewer), at("busan", None, "부산", true));
            assert_eq!(
                read("경기도 면접수당", viewer),
                at("gyeonggi", None, "경기도", true)
            );
            assert_eq!(
                read("경기 광주 청년", viewer),
                at("gyeonggi", Some("41610"), "경기 광주", true)
            );
            assert_eq!(
                read("수원시 영통구 월세", viewer),
                at("gyeonggi", Some("41117"), "수원시 영통구", true)
            );
            // A stem alone may be an ordinary word: the titles decide.
            assert_eq!(
                read("수원 월세", viewer),
                at("gyeonggi", Some("41110"), "수원", false)
            );
            assert_eq!(
                read("고령 운전", viewer),
                at("gyeongbuk", Some("47830"), "고령", false)
            );
            assert_eq!(
                read("광주 북구 청년", viewer),
                at("gwangju", Some("29170"), "광주 북구", true)
            );
            // Part of a name, or two places: plain text.
            for text in [
                "부산은행",
                "부산대",
                "서울장학재단",
                "서울 부산 월세",
                "수원 용인 월세",
                "광주시 청년수당",
                "월세",
                "동 주민센터",
            ] {
                assert_eq!(read(text, viewer), Reading::Text, "{text}");
            }
        }
    }

    #[test]
    fn a_namesake_is_the_viewers_own_or_no_certain_place() {
        assert_eq!(read("중구 월세", None), Reading::Text);
        assert_eq!(
            read("중구 월세", Some("busan")),
            at("busan", Some("26110"), "중구", true)
        );
        assert!(matches!(
            read("중구 월세", Some("jeju")),
            Reading::Elsewhere(_, _, true)
        ));
        assert_eq!(
            read("고성 청년", Some("seoul")),
            Reading::Elsewhere("고성".into(), vec!["gyeongnam", "gangwon"], false)
        );
        assert_eq!(
            read("강원 고성 청년", None),
            at("gangwon", Some("51820"), "강원 고성", true)
        );
    }

    #[test]
    fn a_shared_name_is_the_viewers_own_city() {
        let read = |q: &str, viewer, home| place(&q.split(' ').collect::<Vec<_>>(), viewer, home);
        let own = |words| at("gyeonggi", Some("41610"), words, true);
        let metropolis = at("gwangju", None, "광주", true);
        let member = |q| read(q, Some("gyeonggi"), Some("41610"));
        assert_eq!(member("광주 월세"), own("광주"));
        assert_eq!(member("광주시 월세"), own("광주시"));
        // More words say which 광주 is meant.
        assert_eq!(
            member("광주 북구 월세"),
            at("gwangju", Some("29170"), "광주 북구", true)
        );
        assert_eq!(member("부산 월세"), at("busan", None, "부산", true));
        // Another city of 경기, no city, no region.
        for (viewer, home) in [
            (Some("gyeonggi"), Some("41110")),
            (Some("gyeonggi"), None),
            (None, None),
        ] {
            assert_eq!(read("광주 월세", viewer, home), metropolis);
        }
    }

    #[test]
    fn a_slip_is_read_as_the_nearest_wording_of_the_titles() {
        let titles: Vec<String> = [
            "국가장학금(Ⅰ, Ⅱ유형)",
            "국가근로장학금",
            "청년도전지원사업",
            "인천 청년도약기지(취업아카데미)",
            "청년문화예술패스",
            "국민취업지원제도",
            "청년내일채움공제",
            "청년월세 특별지원",
            "월사금 지원",
            "저소득층 장학금 지원",
            "청년 월세 지원",
            "음성군 중고등학생 온라인강의지원",
            "장애인도우미 지원",
            "배상책임보험 가입",
            "노인 보행기 지원",
        ]
        .map(str::to_owned)
        .to_vec();
        let near = |word: &str| nearest(&word.chars().collect::<Vec<_>>(), &titles);
        for (slip, meant) in [
            ("국가장항금", "국가장학금"),
            ("장학굼", "장학금"),
            ("문화예술패쓰", "문화예술패스"),
            ("국민취업지원재도", "국민취업지원제도"),
            ("내일채움공재", "내일채움공제"),
            ("월새", "월세"),
        ] {
            assert_eq!(near(slip).as_deref(), Some(meant), "{slip}");
        }
        for word in [
            "청년도약게좌",
            "청년도약계좌",
            "넷플릭스",
            "월급",
            "주식",
            "강아지",
            "윈도우",
            "암보험",
        ] {
            assert_eq!(near(word), None, "{word}");
        }
    }

    /// The pool points nowhere: a search that gave up waiting asks nothing.
    #[tokio::test]
    async fn a_search_does_not_wait_long_for_a_correction() {
        let pool = PgPool::connect_lazy("postgres://nobody@127.0.0.1:1/none").unwrap();
        let search = Search {
            text: "국가장항금".into(),
            ..Search::default()
        };
        let busy = SCANS.acquire_many(2).await.unwrap();
        let start = std::time::Instant::now();
        assert!(corrected(&pool, &search).await.unwrap().is_none());
        let waited = start.elapsed();
        assert!(waited >= SCAN_WAIT && waited < SCAN_WAIT * 2, "{waited:?}");
        drop(busy);
        assert_eq!(SCANS.available_permits(), 2);
    }

    #[test]
    fn a_prefix_query_holds_no_syntax() {
        let search = Search {
            text: "토익 & !응시료:* (a|b)'".into(),
            ..Search::default()
        };
        assert_eq!(search.prefixes(), "토익:* & 응시료:* & a:* & b:*");
    }
}
