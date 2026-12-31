//! The consistency gate: a field of a record held against the rest of the
//! same record when the record is normalised.
//!
//! A contradiction refuses nobody. The field becomes unknown, which the app
//! shows as something to check in the notice, and the source's value is kept
//! beside what contradicts it ([`Finding`], `normalized_payload.gate`). A
//! check whose precision was not confirmed on every row it would change only
//! records its finding ([`Finding::review_only`]).
//!
//! One check narrows instead: an age the text leaves out by name is not the
//! highest one admitted ([`AGE_LEFT_OUT`]).
//!
//! Nothing here is a list that must grow with new notices: the checks compare
//! official codes with each other, or a code with the shape of the text.
use crate::eligibility_codes::{ChildrenLift, GovConditions};
use crate::regions::{Scope, NOTE_NATIONAL_AREA_CONDITION, UNKNOWN};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("static pattern compiles"));
    };
}

/// One contradiction inside a record.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Finding {
    /// Which check found it; stable, [`crate::gate_report`] groups by it.
    pub check: std::borrow::Cow<'static, str>,
    /// The source's own value.
    pub source: String,
    /// What the record says against it.
    pub against: String,
    /// The stored value is still the source's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub review_only: bool,
}

impl Finding {
    fn applied(check: &'static str, source: impl Into<String>, against: impl Into<String>) -> Self {
        Self {
            check: check.into(),
            source: source.into(),
            against: against.into(),
            review_only: false,
        }
    }

    fn review(check: &'static str, source: impl Into<String>, against: impl Into<String>) -> Self {
        Self {
            review_only: true,
            ..Self::applied(check, source, against)
        }
    }
}

pub const DISTRICT_AGAINST_OPERATOR: &str = "district_against_operator";
pub const DISTRICT_AGAINST_TITLE: &str = "district_against_title";
pub const REGION_AGAINST_OPERATOR: &str = "region_against_operator";
pub const LOCAL_WITH_NATIONWIDE_LIST: &str = "local_with_nationwide_list";
pub const NATIONWIDE_WITH_GAPS: &str = "nationwide_with_gaps";
pub const DISTRICTS_LEFT_OUT: &str = "districts_left_out";
pub const DISTRICT_FROM_DEPARTMENT: &str = "district_from_department";
pub const CHILDS_AGE: &str = "childs_age";
pub const AGE_OF_ONE_GROUP: &str = "age_of_one_group";
pub const AGE_LEFT_OUT: &str = "age_left_out";
pub const AGE_WITHOUT_TEXT: &str = "age_without_text";
pub const GENDER_AGAINST_TEXT: &str = "gender_against_text";

/// The sidos a complete `zipCd` list resolves to.
const ALL_SIDOS: usize = 17;
/// A list missing at most this many sidos is a nationwide one with gaps.
const FEW_MISSING: usize = 3;
/// A sido's own list that names all but one of at least this many districts
/// is one of the whole sido with a slip in it.
const MANY_DISTRICTS: usize = 10;
const CAPITAL_AREA: [&str; 3] = ["seoul", "incheon", "gyeonggi"];

fn government(payload: &Value, field: &str) -> Option<&'static str> {
    crate::agency_codes::government_of(payload[field].as_str()?)
}

/// The sidos of a government label; empty when it does not resolve.
fn sidos(government: &str) -> Vec<String> {
    let mut found = crate::regions::province_label(government, None);
    found.retain(|region| region != UNKNOWN);
    found
}

/// The place of an 온통청년 record (`zipCd`) held against the institution
/// that runs it (`sprvsnInstCd`).
///
/// - Coded for districts that leave out the operator's own: the district is
///   unknown, the sido stays. Neither town's people are refused.
/// - A nationwide list on a programme one sido both runs and registered, or
///   a nationwide list that misses a few sidos with no word about them: the
///   area is left to check for everyone.
/// - A list of a whole sido that misses a district by a slip of the source
///   ([`districts_left_out`]) gets it back.
pub fn youth_place(payload: &Value, scope: &mut Scope) -> Vec<Finding> {
    let mut found = operator_place(payload, scope);
    found.extend(districts_left_out(payload, scope));
    found
}

/// The districts a list of a whole sido leaves out by a slip, added to it:
/// - a district split in two whose parts the source reads as the one part it
///   recoded the old code to (인천 중구 → 제물포구 without 영종구), where that
///   explains everything the list misses;
/// - the one district missing from the list of a sido that registered the
///   programme itself, when it has [`MANY_DISTRICTS`] or more.
///
/// Not where the programme's operator is the town left out, nor where the
/// text names it: that list means what it says.
fn districts_left_out(payload: &Value, scope: &mut Scope) -> Vec<Finding> {
    use mazimi_core::districts::{CITY_CODES, CITY_PARENTS, SUCCESSORS};
    let Some(districts) = scope.districts.as_mut().filter(|d| !d.is_empty()) else {
        return Vec::new();
    };
    let mut added = Vec::new();
    for region in &scope.regions {
        let own: Vec<&str> = CITY_CODES
            .iter()
            .copied()
            .filter(|code| mazimi_core::structural::district_region(code) == Some(region))
            .filter(|code| !CITY_PARENTS.iter().any(|(_, city)| city == code))
            .collect();
        let (listed, missing): (Vec<&str>, Vec<&str>) = own
            .iter()
            .partition(|code| districts.iter().any(|d| d == *code));
        if missing.is_empty() || listed.is_empty() {
            continue;
        }
        let parts = |of: &str| {
            SUCCESSORS
                .iter()
                .filter(move |(retired, _, relation)| *retired == of && *relation == "part")
                .map(|(_, part, _)| *part)
                .collect::<Vec<_>>()
        };
        let lost_in_a_split = |code: &&str| {
            SUCCESSORS
                .iter()
                .filter(|(_, part, relation)| part == code && *relation == "part")
                .any(|(retired, ..)| parts(retired).iter().any(|part| listed.contains(part)))
        };
        let registered_by_the_sido = || {
            government(payload, "rgtrInstCd")
                .is_some_and(|g| !g.contains(' ') && sidos(g) == [region.as_str()])
        };
        let slip = missing.iter().all(lost_in_a_split)
            || missing.len() == 1 && own.len() >= MANY_DISTRICTS && registered_by_the_sido();
        if !slip || missing.iter().any(|code| concerns_town(payload, code)) {
            continue;
        }
        added.extend(missing);
    }
    if added.is_empty() {
        return Vec::new();
    }
    for code in &added {
        let code = crate::regions::canonical_district(code).unwrap_or(code);
        districts.extend(crate::regions::with_aliases(vec![code]));
    }
    districts.sort();
    vec![Finding::applied(
        DISTRICTS_LEFT_OUT,
        payload["zipCd"].as_str().unwrap_or("").trim(),
        format!("missing {}", added.join(",")),
    )]
}

/// Whether the town of `code` runs the programme or stands in its text.
fn concerns_town(payload: &Value, code: &str) -> bool {
    let runs = ["sprvsnInstCd", "operInstCd"].iter().any(|field| {
        government(payload, field)
            .and_then(crate::regions::provider_districts)
            .is_some_and(|own| own.iter().any(|c| c == code))
    });
    let current = crate::regions::canonical_district(code);
    let name = crate::district_codes::DISTRICTS
        .iter()
        .find(|(c, ..)| Some(*c) == current)
        .and_then(|(.., name)| name.split(' ').next_back())
        .unwrap_or("");
    // "서산" also stands for 서산시; "동" of 동구 stands for nothing.
    let stem = name.trim_end_matches(['시', '군', '구']);
    let name = if stem.chars().count() > 1 { stem } else { name };
    runs || YOUTH_TEXTS
        .iter()
        .filter_map(|field| payload[*field].as_str())
        .any(|text| text.contains(name))
}

const YOUTH_TEXTS: [&str; 5] = [
    "plcyNm",
    "addAplyQlfcCndCn",
    "ptcpPrpTrgtCn",
    "plcyExplnCn",
    "plcySprtCn",
];

/// [`youth_place`] without what the list alone says about itself.
fn operator_place(payload: &Value, scope: &mut Scope) -> Vec<Finding> {
    if scope.note.is_some() || scope.regions.is_empty() || scope.regions == [UNKNOWN] {
        return Vec::new();
    }
    let operator = government(payload, "sprvsnInstCd");
    let coded = payload["zipCd"].as_str().unwrap_or("").trim();
    let missing: Vec<&str> = crate::regions::SIDO_PREFIXES
        .iter()
        .map(|(_, region)| *region)
        .filter(|region| !scope.regions.iter().any(|r| r == region))
        .collect();
    let area_unknown = |scope: &mut Scope| {
        *scope = Scope {
            note: Some(NOTE_NATIONAL_AREA_CONDITION),
            ..Scope::default()
        }
    };

    if scope.regions.len() == ALL_SIDOS {
        let registrar = government(payload, "rgtrInstCd").map(sidos);
        return match (operator, registrar) {
            (Some(operator), Some(registrar))
                if !registrar.is_empty() && sidos(operator) == registrar =>
            {
                area_unknown(scope);
                vec![Finding::applied(
                    LOCAL_WITH_NATIONWIDE_LIST,
                    "전국",
                    operator,
                )]
            }
            _ => Vec::new(),
        };
    }

    if missing.len() <= FEW_MISSING {
        // A sido that leaves itself out (고향올래: for people elsewhere) and a
        // programme for everywhere but the capital area mean what they code.
        let own = operator.map(sidos).unwrap_or_default();
        let meant = own.iter().any(|region| missing.contains(&region.as_str()))
            || CAPITAL_AREA.iter().all(|region| missing.contains(region))
            || names_missing_area(payload, &missing);
        if meant {
            return Vec::new();
        }
        let against = format!("missing {}", missing.join(","));
        area_unknown(scope);
        return vec![Finding::applied(NATIONWIDE_WITH_GAPS, "전국", against)];
    }

    let Some(operator) = operator else {
        return Vec::new();
    };
    if !sidos(operator).iter().any(|r| scope.regions.contains(r)) {
        return vec![Finding::review(REGION_AGAINST_OPERATOR, coded, operator)];
    }
    let Some(own) = crate::regions::provider_districts(operator) else {
        return Vec::new();
    };
    match &scope.districts {
        Some(districts) if !districts.is_empty() && !own.iter().any(|c| districts.contains(c)) => {
            scope.districts = crate::regions::town_and_open_rest(operator);
            vec![Finding::applied(DISTRICT_AGAINST_OPERATOR, coded, operator)]
        }
        Some(districts) if !districts.is_empty() => {
            another_town_in_title(payload, &scope.regions, districts)
                .map(|town| Finding::review(DISTRICT_AGAINST_TITLE, coded, town))
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

/// A town of `regions` whose full name starts a word of the title and which
/// `districts` leave out. Only reviewed: a title may name a venue.
fn another_town_in_title(
    payload: &Value,
    regions: &[String],
    districts: &[String],
) -> Option<&'static str> {
    let title = payload["plcyNm"].as_str()?;
    let words: Vec<&str> = title.split(|c: char| !c.is_alphanumeric()).collect();
    crate::district_codes::DISTRICTS
        .iter()
        .find(|(code, _, town)| {
            !town.contains(' ')
                && words.iter().any(|word| word.starts_with(town))
                && !districts.iter().any(|d| d == code)
                && crate::regions::youth(&serde_json::json!({"zipCd": code}))
                    .iter()
                    .all(|region| regions.contains(region))
        })
        .map(|(_, _, town)| *town)
}

/// Whether the notice speaks of the area its list leaves out.
fn names_missing_area(payload: &Value, missing: &[&str]) -> bool {
    let short = |region: &str| {
        crate::regions::SIDO_PREFIXES
            .iter()
            .find(|(_, r)| *r == region)
            .map(|(name, _)| *name)
    };
    let names: Vec<&str> = missing.iter().filter_map(|r| short(r)).collect();
    YOUTH_TEXTS
        .iter()
        .filter_map(|field| payload[*field].as_str())
        .any(|text| text.contains("수도권") || names.iter().any(|name| text.contains(name)))
}

/// The place of a 복지로 지자체 record without a 시·군·구 field (`sggNm`).
/// Its department names the town that runs it ("인천광역시 동구 보건소
/// 건강증진과"), which says nothing about who may use it: a museum, a night
/// clinic and a programme for families moving in serve people from elsewhere.
/// So the record is no programme of the whole sido: the town's residents meet
/// the place, and for everybody else it is left to check
/// ([`crate::regions::town_and_open_rest`]). Residents named in the free text do not store the town either: a
/// second route beside them has no closed form, and a miss refuses somebody.
pub fn welfare_place(payload: &Value, scope: &mut Scope) -> Vec<Finding> {
    // `Some([])`: read as a programme of the whole sido.
    if scope.districts.as_ref().is_none_or(|d| !d.is_empty()) {
        return Vec::new();
    }
    let sido = payload["ctpvNm"].as_str().unwrap_or("").trim();
    let department = payload["bizChrDeptNm"].as_str().unwrap_or("");
    let mut words = department.split_whitespace();
    let (Some(first), Some(town)) = (words.next(), words.next()) else {
        return Vec::new();
    };
    if first != sido || !town.ends_with(['시', '군', '구']) {
        return Vec::new();
    }
    scope.districts = crate::regions::town_and_open_rest(department);
    vec![Finding::applied(DISTRICT_FROM_DEPARTMENT, "", department)]
}

/// The institution shown for an 온통청년 record whose label is only an office
/// ("건강증진과"): the government the operator's code belongs to goes before
/// it ("충청남도 서산시 건강증진과"). A label that names the sido or the town
/// already is kept.
pub fn office_with_government(payload: &Value) -> Option<String> {
    let office = payload["sprvsnInstCdNm"].as_str()?.trim();
    let government = government(payload, "sprvsnInstCd")?;
    let sidos = sidos(government);
    let named = government.split(' ').any(|part| office.contains(part))
        || crate::regions::SIDO_PREFIXES
            .iter()
            .any(|(short, region)| sidos.iter().any(|r| r == region) && office.contains(short));
    (!office.is_empty() && !named).then(|| format!("{government} {office}"))
}

// A benefit that says it is a test ("신청 테스트 입니다").
re!(TEST_ENTRY, r"테스트\s?입니다");

/// Whether a 보조금24 record is the provider's own trial entry: its title and
/// its benefit both say so. A 테스트베드 programme says it in neither form.
pub fn is_test_entry(payload: &Value) -> bool {
    let text = |field: &str| payload[field].as_str().unwrap_or("");
    text("서비스명").contains("테스트") && TEST_ENTRY.is_match(text("지원내용"))
}

// ── who a 보조금24 record is for ────────────────────────────────────────────

// Either parent, or a man, named as someone the notice is for. 부모 is not a
// part of 조부모, 친부모, 시부모, 한부모 or 부모급여.
re!(
    NAMES_A_FATHER,
    r"(?m)(?:^|[^가-힣])부\s*(?:또는|혹은|나|/|·|,|ㆍ)\s*모(?:[^가-힣]|[가는의와나]|$)|(?:^|[^조친시강비한])부모(?:[^급e가-힣-]|[가는의와나로에를]|$)|보호자|아버지|아빠|남성|남자|남편|미혼부"
);

// "(남성 제외)", "배우자(남편)는 신청할 수 없음": named only to be left out.
re!(LEFT_OUT, r"^[^.\n○※,(]{0,14}(?:제외|불가|수\s?없|아님|않)");

// "2자녀 이상", "두 자녀", "3명 이상의 자녀", "둘 이상 가정", "자녀가 두 명",
// "셋째아 이상", "다자녀(3명)".
re!(
    CHILDREN,
    r"(?m)(?:^|[^0-9,.])([1-9]|한|두|세|네|다섯|둘|셋|넷)\s*(?:명|인)?\s*(?:이상의?\s*다?)?\s*(?:의\s*)?(?:미성년\s*|미취학\s*)?자녀|(둘|셋|넷|다섯)\s*이상의?\s*가[정구]|자녀[가를\s]*(?:수가?\s*)?([1-9]|두|세|네|다섯)\s*(?:명|인)|(둘|셋|넷|다섯)\s*(?:째|번째)|([1-9])\s*(?:째\s*(?:아|자녀)|번째|다자녀|아\s*이상)|다자녀[^가-힣0-9]{0,3}\(?\s*([1-9])\s*(?:명|인|자녀)"
);
// "첫째, 둘째 및 영유아의 주민등록": the older children, not who is served.
re!(
    OLDER_CHILDREN,
    r"첫\s*째(?:아이|아)?\s*(?:,|·|ㆍ|및|와|과)\s*$"
);
// "2자녀까지", "2자녀 이하", "2자녀 가정은 지원하지 아니함": a limit or an
// exclusion, up to the end of the clause the number stands in.
re!(
    NO_WAY_IN,
    r"^\s*(?:명|인)?\s*(?:까지|이하|미만)|^[^.,()※\n]*(?:제외|불가|않|아니|아님|없)"
);
// "첫째아 이상 출산가정": one child is enough.
re!(
    FROM_THE_FIRST,
    r"첫\s*(?:째|번째)\s*(?:아이|아|자녀)?\s*이상([^\n]{0,12})"
);
re!(LEFT_OUT_NEXT, r"제외|불가|않|아니|아님|없");
// "첫째아 20만원", "둘째·셋째아동 200만원": an amount by order of birth.
re!(
    PAID_FIRST,
    r"첫\s*(?:째|번째)[^0-9\n둘셋넷다]{0,14}[0-9][0-9,]*\s*[만천백]*\s*원"
);
re!(
    PAID_LATER,
    r"(?:둘|셋|넷|다섯)\s*(?:째|번째)[^0-9\n]{0,14}[0-9][0-9,]*\s*[만천백]*\s*원"
);
// The text itself is about families with several children. 다둥이 is also said
// of twins.
re!(MANY_CHILDREN, r"다\s?자녀|多子女");
re!(MANY_OR_TWINS, r"다둥이");
re!(TWINS, r"다태아|쌍둥이|쌍생아|삼둥이");
// "둘째아 10만원", "2자녀 가정: 요금의 10%", "넷째 자녀 이상 고등학교 공납금
// 전액": what families of this number get. A share of an income is a limit.
re!(
    ITS_AMOUNT,
    r"^[^0-9\n]{0,24}?(?:[0-9][0-9,]*\s*[만천백]*\s*원|[0-9]{1,3}\s*%(?P<limit>\s*(?:이하|이상|미만|초과|이내))?|전액)"
);
// "- 50% 감면" over the families who get it.
re!(
    AN_AMOUNT,
    r"^(?:[가-힣]+\s)?[0-9]{1,3}\s*%\s*(?:감면|할인|지원)?$"
);
// Paid later, elsewhere or not at all.
re!(
    NOT_HERE_AND_NOW,
    r"제외|불가|않|아니|예정|부터|내년|별도|타\s?사업|소득"
);
// "신혼부부 및 다자녀가정", "저소득층·다자녀가정".
re!(JOINED, r"[,·ㆍ/&]|및|또는|[과와]\s");
/// The number of children that makes a family 다자녀 everywhere.
const MANY_FROM: i32 = 3;

/// The numbers of children (two or more) a text states.
#[derive(Default)]
struct Children {
    standing: Vec<i32>,
    /// Left out or only a cap by the words behind them ([`NO_WAY_IN`]).
    left_out: Vec<i32>,
    /// One is the size of a family ("3자녀"), not an order of birth.
    size: bool,
}

impl Children {
    fn of(text: &str) -> Self {
        let mut out = Self::default();
        for line in text.lines() {
            for c in CHILDREN.captures_iter(line) {
                let whole = c.get(0).expect("group 0");
                let Some(number) = c.iter().skip(1).flatten().next() else {
                    continue;
                };
                let n = match number.as_str() {
                    "두" | "둘" => 2,
                    "세" | "셋" => 3,
                    "네" | "넷" => 4,
                    "다섯" => 5,
                    digit => digit.parse().unwrap_or(0),
                };
                if n < 2 || OLDER_CHILDREN.is_match(&line[..number.start()]) {
                    continue;
                }
                if NO_WAY_IN.is_match(&line[whole.end()..]) {
                    out.left_out.push(n);
                } else {
                    out.standing.push(n);
                }
                out.size |= !whole.as_str().contains("째");
            }
        }
        out
    }

    /// The highest number. One left out counts where a lower one stands in
    /// the notice (`lowest`): words such as "3자녀 이상이 아니면 신청할 수
    /// 없음" must not let the lower one in.
    fn highest(&self, lowest: Option<i32>) -> Option<i32> {
        let above = |n: &&i32| lowest.is_some_and(|lowest| **n > lowest);
        let left_out = self.left_out.iter().filter(above);
        self.standing.iter().chain(left_out).max().copied()
    }
}

/// The numbers of children whose families each get an amount of their own.
fn paid_each(text: &str) -> std::collections::BTreeSet<i32> {
    let items = crate::eligibility_text::items(text);
    let mut paid = std::collections::BTreeSet::new();
    for item in &items {
        let line = item.text;
        let heading = item.parent.map_or("", |at| items[at].text);
        let under_an_amount = AN_AMOUNT.is_match(heading);
        let found: Vec<_> = CHILDREN.find_iter(line).collect();
        for (i, number) in found.iter().enumerate() {
            let from = i.checked_sub(1).map_or(0, |before| found[before].end());
            let to = found.get(i + 1).map_or(line.len(), |next| next.start());
            let own = ITS_AMOUNT.captures(&line[number.end()..to]);
            let own = own.is_some_and(|c| c.name("limit").is_none());
            if (own || under_an_amount)
                && !NOT_HERE_AND_NOW.is_match(&line[from..number.start()])
                && !NOT_HERE_AND_NOW.is_match(&line[number.end()..to])
            {
                paid.extend(Children::of(number.as_str()).standing);
            }
        }
    }
    paid
}

/// The fewest children the texts pay for, where they give each of several
/// numbers an amount of its own: all of these families are served. Not below
/// what the target asks outside its remarks, and nothing where it leaves a
/// number out.
fn fewest_paid(target: &str, benefit: &str) -> Option<i32> {
    let lowest = [target, benefit]
        .iter()
        .map(|text| paid_each(text))
        .filter(|paid| paid.len() > 1)
        .filter_map(|paid| paid.first().copied())
        .min()?;
    let is_remark = |line: &&str| line.trim_start().starts_with('※');
    let said: Vec<&str> = target.lines().filter(|line| !is_remark(line)).collect();
    let asked = Children::of(&said.join("\n"));
    let floor = asked.standing.iter().min().copied().unwrap_or(lowest);
    asked.left_out.is_empty().then_some(lowest.max(floor))
}

/// How many children a 다자녀 record asks for. The target text decides, by
/// its highest number where it states several, as which of them opens the
/// benefit is a matter of reading; a smaller family is left to check. The
/// support text raises it to [`MANY_FROM`] at most: a higher number there is
/// mostly a step of the amount. It decides alone where the target has none.
///
/// One child is enough where the first is served, or paid on a scale by order
/// of birth and no size of the family is stated. `None` where the text is not
/// about the number of children (twins, no word of it): the group stays an
/// open check.
fn children_from(target: &str, benefit: &str) -> Option<i32> {
    let scale = |text: &str| PAID_FIRST.is_match(text) && PAID_LATER.is_match(text);
    let (asked, served) = (Children::of(target), Children::of(benefit));
    let lowest = asked.standing.iter().chain(&served.standing).min().copied();
    let size = asked.size || served.size;
    let (asked, served) = (asked.highest(lowest), served.highest(lowest));
    if !size && (scale(target) || asked.is_none() && scale(benefit)) {
        return Some(1);
    }
    if let Some(asked) = asked {
        return Some(served.map_or(asked, |served| asked.max(served.min(MANY_FROM))));
    }
    served.or_else(|| {
        let from_the_first = [target, benefit].iter().any(|text| {
            FROM_THE_FIRST
                .captures_iter(text)
                .any(|c| !LEFT_OUT_NEXT.is_match(&c[1]))
        });
        if from_the_first {
            return Some(1);
        }
        let says = |word: &Regex| word.is_match(target) || word.is_match(benefit);
        (says(&MANY_CHILDREN) || says(&MANY_OR_TWINS) && !says(&TWINS)).then_some(MANY_FROM)
    })
}

/// How many children a 다자녀 record asks for ([`children_from`]). Several
/// numbers that each have an amount are all served ([`fewest_paid`]); in a
/// list the row is lifted from the number read without them.
fn children_asked(target: &str, benefit: &str) -> (Option<i32>, ChildrenLift) {
    let from = children_from(target, benefit);
    let fewest = fewest_paid(target, benefit).filter(|_| from != Some(1));
    let lift = match (from, fewest) {
        (Some(from), Some(fewest)) if fewest < from => ChildrenLift::From(from),
        _ => ChildrenLift::AsAsked,
    };
    (fewest.or(from), lift)
}

fn texts<'a>(payload: &'a Value, fields: &[&str]) -> Vec<&'a str> {
    fields
        .iter()
        .filter_map(|field| payload[*field].as_str())
        .collect()
}

const GOV_TARGET_FIELDS: &[&str] = &["서비스명", "지원대상", "선정기준"];

/// A band that starts below the age anyone applies at and ends before 19: a
/// child's, whoever applies. The text need not say so.
pub fn is_childs_band(min: Option<i32>, max: Option<i32>) -> bool {
    max.is_some_and(|max| max < 19)
        && min.is_none_or(|min| min < crate::eligibility_codes::CHILD_APPLIES_FROM)
}

// The words for someone old enough to apply.
re!(YOUNG, r"청소년|학생");
// Who raises the child applies: "입양한 가정", "양육하고 있는 부 또는 모",
// "양육비 채권자", "학생의 학부모".
re!(
    RAISED,
    r"입양|양육|위탁|키우|부모|(?:^|[^가-힣])부\s*(?:또는|나|·|,|/)\s*모|채권자|자녀[를가]"
);

/// Whether a text with a child's age band lets the young person apply. Where
/// it names who raises them, or nobody of that age, that is not clear.
pub fn the_young_apply(text: &str) -> bool {
    YOUNG.is_match(text) && !RAISED.is_match(text)
}

fn band(min: Option<i32>, max: Option<i32>) -> String {
    let bound = |age: Option<i32>| age.map_or(String::new(), |age| age.to_string());
    format!("{}~{}", bound(min), bound(max))
}

/// The finding of a child's band read as nobody's age limit.
pub fn childs_age(min: Option<i32>, max: Option<i32>, against: &str) -> Finding {
    Finding::applied(CHILDS_AGE, band(min, max), against)
}

// The service is for seniors by its own name, so its other groups are
// seniors too. 노인장기요양보험 is the name of an insurance.
re!(
    FOR_SENIORS,
    r"(?:노인|어르신|경로|고령|시니어|실버|독거|치매|효도)"
);
const SENIOR_FROM: i32 = 60;

// Any word of an age: "만 65세", "노인", "연령 무관".
re!(
    AGE_WORD,
    r"[0-9]\s?세|노인|어르신|고령|경로|연령|나이|시니어|실버|독거|치매|노후|장년|중년|장수|은퇴|출생"
);
/// From here on a coded lower bound without a word of it in the text is
/// reviewed. A younger one (18, 19) is the usual bound of an adult.
const UNSAID_FROM: i32 = 40;

/// The coded band `coded` held against texts that name people outside it: an
/// age of one way in of several, or of a relative of the applicant, people
/// below a senior's bound, or a group with no age limit. The band is one
/// group's, so it refuses nobody and is not served as the limit; the group's
/// own ages are kept as stated, so that whoever is of them loses no place. Runs after the text's own ages are read.
///
/// An older people's code the text has no word of is only reviewed: on
/// 참전명예수당 and the like it is true and the text leaves it out.
pub fn ages(
    texts: &[&str],
    coded: mazimi_core::eligibility_text::AgeBand,
    norm: &mut crate::pipeline::NormalizedProgram,
) {
    if coded.min.is_none() && coded.max.is_none() {
        return;
    }
    let title = norm.title.replace("노인장기요양", "");
    let one_ways = crate::eligibility_text::one_ways_age(&title, texts, coded)
        .or_else(|| crate::eligibility_text::relatives_age(texts, coded));
    let read_anew = one_ways.is_some();
    let seniors = (coded.min.is_some_and(|min| min >= SENIOR_FROM)
        && !FOR_SENIORS.is_match(&title))
    .then(|| crate::eligibility_text::seniors_are_one_of_several(texts))
    .flatten();
    let younger = || {
        let min = coded.min.filter(|min| *min >= SENIOR_FROM)?;
        crate::eligibility_text::younger_admitted(texts, min)
    };
    let Some(one) = one_ways.or_else(|| {
        let quote = seniors
            .or_else(|| crate::eligibility_text::group_without_age_limit(texts))
            .or_else(younger)?;
        Some(crate::eligibility_text::OneWaysAge {
            stated: vec![coded],
            quote,
        })
    }) else {
        if coded.min.is_some_and(|min| min >= UNSAID_FROM)
            && !AGE_WORD.is_match(&norm.title)
            && !texts.iter().any(|text| AGE_WORD.is_match(text))
        {
            norm.gate.push(Finding::review(
                AGE_WITHOUT_TEXT,
                band(coded.min, coded.max),
                "no age in the text",
            ));
        }
        return;
    };
    let mut facts = norm.eligibility_text.take().unwrap_or_default();
    facts.age = facts
        .age
        // Held against a code that is no limit, it says nothing. Bands the
        // code agrees with ("24세 이하 및 65세 이상") stay as read.
        .filter(|age| age.coded.is_none() || !read_anew)
        .or_else(|| {
            (!one.stated.is_empty()).then(|| mazimi_core::eligibility_text::AgeText {
                coded: None,
                stated: one.stated,
                other_routes: true,
                ways: Vec::new(),
                quote: one.quote.clone(),
            })
        })
        .map(|age| mazimi_core::eligibility_text::AgeText {
            other_routes: true,
            ..age
        });
    norm.eligibility_text = (!facts.is_empty()).then_some(facts);
    (norm.min_age, norm.max_age) = (None, None);
    norm.gate.push(Finding::applied(
        AGE_OF_ONE_GROUP,
        band(coded.min, coded.max),
        one.quote,
    ));
}

/// Whether the title names families with several children and nobody beside
/// them, and the text says how many.
fn for_many_children_alone(payload: &Value) -> bool {
    let title = payload["서비스명"].as_str().unwrap_or("");
    let names = MANY_CHILDREN.is_match(title) || !Children::of(title).standing.is_empty();
    let said = texts(payload, &GOV_TARGET_FIELDS[1..]);
    names
        && !JOINED.is_match(title)
        && said
            .iter()
            .any(|text| !Children::of(text).standing.is_empty())
}

/// The group codes of a 보조금24 record held against its text.
///
/// - A child's band is no age of the applicant, who is an adult applying for
///   the child ([`GovConditions::for_parents_of_children`]).
/// - 다자녀 has no number of its own: it is the one the text lets in
///   ([`children_from`]), three where the text only says 다자녀. A row whose
///   title names only such families asks for them whatever else is coded.
/// - "women only" on a notice that names a father or either parent claims
///   nothing, unless they are named to be left out.
/// - "만 75세 이상자" among those left out of the benefit, beside a code of up to 75, or of
///   more: the highest age admitted is 74.
pub fn gov_groups(payload: &Value, conditions: &mut GovConditions) -> Vec<Finding> {
    let targets = texts(payload, GOV_TARGET_FIELDS);
    let target = targets.join("\n");
    let benefit = payload["지원내용"].as_str().unwrap_or("");
    let multi_child = conditions
        .target_household_types
        .as_ref()
        .is_some_and(|kinds| kinds.iter().any(|k| k == "multi_child"));
    if multi_child {
        (conditions.children_from, conditions.children_lift) = children_asked(&target, benefit);
    } else if for_many_children_alone(payload) {
        // The source marks every household beside 다자녀 and the text does not.
        // Beside its codes the number only leaves people out.
        conditions.children_from = children_asked(&target, benefit).0.filter(|n| *n > 1);
        conditions.children_lift = ChildrenLift::Never;
    }

    let mut found = Vec::new();
    let (min, max) = (conditions.min_age, conditions.max_age);
    if is_childs_band(min, max) {
        found.push(childs_age(min, max, "the age of a child"));
        (conditions.min_age, conditions.max_age) = (None, None);
        conditions.for_parents_of_children = true;
        conditions.childs_band = max
            .filter(|_| the_young_apply(&target))
            .map(|max| (min, max));
    } else if let Some((from, quote)) = crate::eligibility_text::left_out_from(&targets) {
        if max.is_none_or(|max| max >= from) && min.is_none_or(|min| min < from) {
            conditions.max_age = Some(from - 1);
            found.push(Finding::applied(AGE_LEFT_OUT, band(min, max), quote));
        }
    }
    if conditions.target_gender.as_deref() == Some("female") {
        let summary = payload["서비스목적요약"].as_str().unwrap_or("");
        let named = [target.as_str(), benefit, summary]
            .into_iter()
            .find_map(|text| {
                NAMES_A_FATHER
                    .find_iter(text)
                    .find(|man| !LEFT_OUT.is_match(&text[man.end()..]))
            });
        if let Some(named) = named {
            conditions.target_gender = None;
            found.push(Finding::applied(
                GENDER_AGAINST_TEXT,
                "female",
                named.as_str().trim(),
            ));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::youth_scope;
    use serde_json::json;

    /// 국민내일배움카드: "만 75세 이상자" under "지원 제외 대상", stored up to 75.
    #[test]
    fn the_age_the_text_leaves_out_is_not_the_highest_admitted() {
        let max = |text: &str, code: i32| {
            let payload = json!({
                "지원대상": text, "supportConditions": {"JA0110": 15, "JA0111": code},
            });
            let mut conditions = crate::eligibility_codes::gov_conditions(&payload);
            let found = gov_groups(&payload, &mut conditions);
            assert_eq!(conditions.min_age, Some(15), "{text}");
            assert_eq!(
                found.len(),
                usize::from(conditions.max_age != Some(code)),
                "{text}"
            );
            conditions.max_age
        };
        for text in [
            "○ 국민 누구나\r\n\r\n○ 지원 제외 대상\r\n ① 공무원\r\n ⑥ 만 75세 이상자 등",
            "○ 구직자\n○ 제외대상\n- 75세 이상인 사람",
            "○ 구직자\n○ 신청 제외자\n- 75세 이상인 사람\n- 공무원",
            "○ 구직자\n○ 참여 제한 대상\n- 75세 이상인 사람",
            "구직자\n제외 대상 : 공무원, 75세 이상(1951.1.1. 이전 출생)은 국가예방접종지원 대상",
        ] {
            assert_eq!(max(text, 75), Some(74), "{text}");
            assert_eq!(max(text, 120), Some(74), "{text}");
            // The code already leaves them out.
            assert_eq!(max(text, 74), Some(74), "{text}");
            assert_eq!(max(text, 60), Some(60), "{text}");
        }
        for text in [
            "○ 지원대상\n ① 구직자\n ② 만 75세 이상자",
            // Spared a payment or a duty, not left out of the benefit.
            "○ 구직자\n○ 본인부담 제외 대상\n - 만 75세 이상자",
            "○ 구직자\n○ 구직활동 의무 제외 대상\n - 만 75세 이상자",
            "○ 구직자\n○ 소득심사 제외 대상 : 만 75세 이상자",
            "○ 구직자\n※ 면접 제외자\n - 만 75세 이상자",
            "○ 연령 제한 : 75세 이상",
            // One section of several, or what it is part of is open.
            "○ 1유형 : 청년\n※ 제외대상\n - 만 75세 이상자\n○ 2유형 : 국민 누구나",
            "○ 1유형 : 청년\n○ 제외대상\n - 만 75세 이상자\n○ 2유형 : 국민 누구나",
            "○ 구직자\n제외 대상 : 만 75세 이상자",
            "○ 소득심사\n※ 제외대상\n - 만 75세 이상자",
            "○ 소득심사\n - 만 75세 이상인 자는 대상에서 제외",
            "○ 제외 대상\n ① 만 75세 이상자\n ② 공무원\n ※ 단, 1호는 재직자이면 신청 가능",
            // Not everybody of that age.
            "○ 지원 제외 대상\n - 만 75세 이상 공무원",
            "○ 지원 제외 대상\n - 만 75세 이상자(재직자는 가능)",
            "○ 지원 제외 대상\n - 만 75세 이상자\n  * 단, 재직자는 가능",
            // The text admits the age elsewhere.
            "○ 만 15세 ~ 75세\n○ 지원 제외 대상\n - 만 75세 이상자",
            "○ 지원 제외 대상 아님\n - 만 75세 이상자",
            "제외 대상 : 75세 이상 공무원, 휴직자",
            "제외 대상 : 75세 이상은 소득 1억 원 이상 대상",
            "제외 대상 : 75세 이상(재직자는 가능)",
            "제외 대상 : 기업(공무원, 75세 이상, 군인)",
        ] {
            assert_eq!(max(text, 75), Some(75), "{text}");
        }
    }

    fn place(payload: Value) -> (Scope, Vec<Finding>) {
        let mut scope = youth_scope(&payload);
        let found = youth_place(&payload, &mut scope);
        (scope, found)
    }

    /// One district code of each sido, except those in `without`.
    fn list(without: &[&str]) -> String {
        crate::district_codes::DISTRICTS
            .iter()
            .filter(|(code, ..)| {
                let scope = youth_scope(&json!({"zipCd": code}));
                !scope.regions.iter().any(|r| without.contains(&r.as_str()))
            })
            .map(|(code, ..)| *code)
            .collect::<Vec<_>>()
            .join(",")
    }

    #[test]
    fn a_district_that_is_not_the_operators_is_unknown() {
        // 서산시 건강증진과, coded 태안군.
        let row =
            json!({"zipCd": "44825", "sprvsnInstCd": "4530135", "sprvsnInstCdNm": "건강증진과"});
        let (scope, found) = place(row);
        assert_eq!(scope.regions, ["chungnam"]);
        let listed = scope.districts.unwrap();
        assert_eq!(listed, ["44210", "44000"], "neither town is refused");
        assert_eq!(found[0].check, DISTRICT_AGAINST_OPERATOR);
        assert_eq!(
            (found[0].source.as_str(), found[0].against.as_str()),
            ("44825", "충청남도 서산시")
        );
        assert!(!found[0].review_only);
    }

    #[test]
    fn a_district_the_operator_confirms_or_covers_is_kept() {
        for (zip, operator) in [
            ("44825", "4620000"),       // 태안군 itself
            ("44210", "4530135"),       // 서산시
            ("44210", "6440000"),       // 충청남도, for one of its towns
            ("44210,44825", "4530135"), // a list that holds the operator's
            ("44210", "1613000"),       // a ministry
            ("44210", ""),
        ] {
            let coded = youth_scope(&json!({"zipCd": zip}));
            let row = json!({"zipCd": zip, "sprvsnInstCd": operator});
            assert_eq!(place(row), (coded, vec![]), "{zip} {operator}");
        }
    }

    /// 71 인천 and 48 충남 rows of 2026-12-30: every resident of the sido is
    /// meant, and the list misses what the source lost.
    #[test]
    fn a_district_the_source_lost_from_a_whole_sido_is_back() {
        // Codes of the sido as the source lists them, without `lost`.
        let sido = |prefix: &str, lost: &[&str]| {
            mazimi_core::districts::CITY_CODES
                .iter()
                .filter(|c| c.starts_with(prefix) && !lost.contains(c))
                .copied()
                .collect::<Vec<_>>()
                .join(",")
        };
        let missing = |row: &Value, code: &str| {
            let (scope, found) = place(row.clone());
            let listed = scope.districts.unwrap().iter().any(|c| c == code);
            assert_eq!(listed, found.iter().any(|f| f.check == DISTRICTS_LEFT_OUT));
            !listed
        };
        // Both 인천 splits, by the city itself and by a ministry for several
        // sidos: no word of the registrar is needed.
        let incheon = sido("28", &["28155", "28275"]);
        let ours = json!({"zipCd": incheon, "sprvsnInstCd": "6280000", "rgtrInstCd": "6280000"});
        assert!(!missing(&ours, "28155") && !missing(&ours, "28275"));
        let several = json!({"zipCd": format!("{incheon},11110"), "sprvsnInstCd": "1613000"});
        assert!(!missing(&several, "28155"));
        // 충남 without 서산시, registered by the province.
        let chungnam = sido("44", &["44210"]);
        let row = |registrar: &str, operator: &str, text: &str| {
            json!({"zipCd": chungnam, "rgtrInstCd": registrar, "sprvsnInstCd": operator,
                   "plcySprtCn": text})
        };
        assert!(!missing(&row("6441367", "6441550", "심리상담"), "44210"));

        // Meant: the town runs it, the text names it, somebody else listed
        // the districts, or more is missing than the slip explains.
        let mut run = row("6441367", "6441550", "");
        run["operInstCd"] = json!("4530135");
        assert!(missing(&run, "44210"));
        assert!(missing(&row("6441367", "6441550", "서산 제외"), "44210"));
        assert!(missing(&row("1613000", "1613000", ""), "44210"));
        let two = json!({"zipCd": sido("44", &["44210", "44250"]), "rgtrInstCd": "6441367"});
        assert!(missing(&two, "44210"));
        let some = json!({"zipCd": "28125,28177,28290", "rgtrInstCd": "6280000"});
        assert!(missing(&some, "28155"));
        // One town's own programme stays its own.
        let town = json!({"zipCd": "28125", "sprvsnInstCd": "3500178", "rgtrInstCd": "6280000"});
        assert!(missing(&town, "28155"));
    }

    #[test]
    fn a_sidos_own_programme_with_a_nationwide_list_leaves_the_area_to_check() {
        let all = list(&[]);
        let (scope, found) =
            place(json!({"zipCd": all, "sprvsnInstCd": "6470000", "rgtrInstCd": "6471689"}));
        assert!(scope.regions.is_empty());
        assert_eq!(scope.note, Some(NOTE_NATIONAL_AREA_CONDITION));
        assert_eq!(found[0].check, LOCAL_WITH_NATIONWIDE_LIST);
        // A ministry's programme a sido registered is nationwide.
        let ministry = json!({"zipCd": all, "sprvsnInstCd": "1352000", "rgtrInstCd": "6471689"});
        assert_eq!(place(ministry.clone()), (youth_scope(&ministry), vec![]));
    }

    #[test]
    fn a_nationwide_list_with_an_unexplained_gap_refuses_nobody() {
        let gap = list(&["daejeon"]);
        let (scope, found) = place(json!({"zipCd": gap, "sprvsnInstCd": "1613000"}));
        assert!(scope.regions.is_empty() && scope.note == Some(NOTE_NATIONAL_AREA_CONDITION));
        assert_eq!(found[0].check, NATIONWIDE_WITH_GAPS);
        // A part of the capital area is no "outside the capital area".
        let part = json!({"zipCd": list(&["incheon"]), "sprvsnInstCd": "1613000"});
        assert_eq!(place(part).1[0].check, NATIONWIDE_WITH_GAPS);
        // Meant: said in the text, the sido that runs it, outside the capital.
        for row in [
            json!({"zipCd": gap, "sprvsnInstCd": "1613000", "plcySprtCn": "대전 제외 전국"}),
            json!({"zipCd": gap, "sprvsnInstCd": "6300000"}),
            json!({"zipCd": list(&CAPITAL_AREA), "sprvsnInstCd": "1613000"}),
        ] {
            assert!(place(row).1.is_empty());
        }
    }

    fn groups(payload: Value) -> (GovConditions, Vec<Finding>) {
        let mut conditions = crate::eligibility_codes::gov_conditions(&payload);
        let found = gov_groups(&payload, &mut conditions);
        (conditions, found)
    }

    #[test]
    fn the_number_of_children_is_the_texts() {
        let from = |target: &str, benefit: &str| {
            groups(json!({
                "서비스명": "다자녀가정 지원", "지원대상": target, "지원내용": benefit,
                "supportConditions": {"JA0411": "Y"},
            }))
            .0
            .children_from
        };
        for (target, expected) in [
            ("○ 두 자녀 이상의 다자녀 가정", Some(2)),
            ("다자녀가정(두자녀이상)의 대학생\n- 첫째부터 모두 신청 가능", Some(2)),
            ("출산 또는 입양으로 둘 이상 자녀를 양육하는 가정", Some(2)),
            ("둘 이상 가정의 첫째 이후 신입생", Some(2)),
            ("미성년 자녀가 두 명 이상 있는 다자녀 가구", Some(2)),
            ("부모의 가족관계증명서상 2인 이상의 다자녀 가구", Some(2)),
            ("만18세 이하 자녀가 2명 이상인 가구", Some(2)),
            ("둘째 이상 자녀(다자녀 가정이라도 첫째 자녀는 지원대상 아님)", Some(2)),
            ("관내 주소를 둔 셋째아 이상 출산가정", Some(3)),
            ("3명 이상의 자녀를 둔 가구 중 자녀 1명 이상이 미성년", Some(3)),
            ("관내 5자녀 이상 가구", Some(5)),
            ("다둥이 행복카드 소지자", Some(3)),
            // Several numbers: the highest, whatever is said of the others.
            ("○ 두 자녀 이상의 다자녀 가정(세 자녀 이상 가정 우선)", Some(3)),
            (
                "○ 만18세 미만의 자녀 2명 이상을 양육하는 자\n○ 3자녀 취득세 100% / 2자녀 취득세 50%",
                Some(2),
            ),
            ("세자녀가정은 월 10만원, 네자녀 이상 가정은 월 20만원 지원", Some(3)),
            ("넷째아 이상 고등학생 및 다섯째아 이상 대학생", Some(5)),
            ("둘째 이상 자녀 (※ 2021년까지는 셋째 이상 자녀)", Some(3)),
            ("셋째아 이상 출산가정 ※ 둘째, 셋째가 쌍둥이일 경우 둘째도 지원", Some(3)),
            ("2026년 3자녀 이상, 2027년부터 2자녀 이상", Some(3)),
            ("3자녀 이상 가정 또는 2자녀 이상 한부모가정", Some(3)),
            ("세 자녀 이상 가정으로 두 자녀 이상이 관내 학교에 재학 중", Some(3)),
            ("셋째아 이상 출산가정\n- 둘째아가 장애인인 때에는 지원 가능", Some(3)),
            ("3자녀 이상 가정\n- 2자녀 가정은 지원하지 아니함", Some(3)),
            ("2자녀 이상 가정은 제외하고 3자녀 이상 가정만 지원", Some(3)),
            ("3자녀 이상 가정\n가구당 자녀 2명까지 지원", Some(3)),
            ("3자녀 이상 가구\n- 1가구당 2자녀까지 지원", Some(3)),
            ("3자녀 이상 가정\n- 2자녀 이상 가정은 내년부터 지원", Some(3)),
            ("3자녀 이상 가정\n- 2자녀 이상 가정: 2027년 시행", Some(3)),
            ("3자녀 이상 가정\n- 2자녀 이상 가정은 타 사업 이용", Some(3)),
            ("3자녀 이상 가정\n※ 2자녀 이상 가정은 시청 별도 문의", Some(3)),
            ("3자녀 이상 가정\n- 2자녀 가구 (소득 80% 이하)", Some(3)),
            ("3자녀 이상 가정\n- 2자녀 이상 가정 중 중위소득 80% 이하", Some(3)),
            ("3자녀 이상 가정\n- 변경 전 : 2자녀 이상 가정", Some(3)),
            // Words of exclusion behind the higher number let no lower one in.
            ("3자녀 이상 가정은 불가피한 경우를 제외하고 지원, 2자녀 가정은 내년부터", Some(3)),
            ("3자녀 이상 가정이 아니면 신청할 수 없음\n2자녀 가정은 타 사업", Some(3)),
            ("3자녀 이상 가정 외에는 제외, 2자녀 가정은 별도", Some(3)),
            // A number left out or capping the amount is none.
            ("다자녀가정 (2자녀 이하 제외)", Some(3)),
            ("다자녀가정\n- 2자녀 가정은 지원하지 아니함", Some(3)),
            ("다자녀가정\n- 첫째, 둘째 및 영유아의 주민등록이 관내", Some(3)),
            ("다자녀가구(자녀 3명 이상)의 셋째 이상 대학생\n- 첫째, 둘째는 지원 제외", Some(3)),
            // Every child is served, or not the first.
            ("관내 첫째아 이상 출산가정", Some(1)),
            ("출생아(첫째 20만원, 둘째 50만원)", Some(1)),
            ("첫째아 이상 제외, 다자녀 가정", Some(3)),
            ("둘째아 이상 출산가정 (첫째아 100만원은 별도 사업)", Some(2)),
            ("다자녀 가정 (첫째아 100만원은 별도 사업)", Some(3)),
        ] {
            assert_eq!(from(target, ""), expected, "{target}");
        }
        for (target, benefit, expected) in [
            ("다자녀가정", "자녀 2명 이상인 가구 50% 감면", 2),
            ("다자녀가정", "첫째 100만원, 둘째 200만원", 1),
            ("3자녀 이상 가정", "첫째 100만원, 둘째 200만원", 3),
            ("셋째아 이상 출산가정", "첫째 100만원, 둘째 200만원", 3),
            (
                "다자녀 가정",
                "첫째 10만원, 둘째 20만원 (3자녀 이상 가구에 한함)",
                3,
            ),
            ("다자녀 가구", "첫만남이용권 200만원과 중복 가능", 3),
            ("다자녀 가구", "가구당 2자녀까지 수강료 감면", 3),
            (
                "자녀 3명 이상인 가구",
                "2자녀 이상 가구와 동일한 50% 감면",
                3,
            ),
            ("2자녀 이상 가구", "3자녀 이상 가구에 지급", 3),
            // e8646dc4: each gets its own amount. A higher number alone, or in
            // the target, counts.
            (
                "둘째아 이상 출산가정",
                "둘째 50만원, 셋째 100만원, 다섯째 300만원",
                2,
            ),
            ("4자녀 이상 가구", "5자녀 이상 가구 20만원", 4),
            ("다자녀 가구", "4자녀 이상 가구에 지급", 4),
            (
                "3자녀 이상 가정이 아니면 신청할 수 없음",
                "2자녀 가정은 타 사업",
                3,
            ),
        ] {
            assert_eq!(
                from(target, benefit),
                Some(expected),
                "{target} / {benefit}"
            );
        }
    }

    /// Every family that has an amount of its own is served; a number that is
    /// paid later, elsewhere or not at all is none of them.
    #[test]
    fn the_fewest_children_with_an_amount_of_their_own_are_enough() {
        for (target, benefit, expected) in [
            // 4e58f948
            (
                "○ 남구에 주민등록을 둔 세대\n※ 넷째아 이상부터는 6개월 이상 둔 세대",
                "○ 둘째아 10만원, 셋째아 20만원, 넷째아 50만원, 다섯째 이상 100만원",
                2,
            ),
            // 21bfe3bf
            (
                "○ 둘째 출산지원금 지원 : 둘째 출생아\n○ 셋째이상 출생자녀 출산지원금 지원 : 셋째이상 출생아",
                "○ 둘째 출산지원금 지원 : 50만원 지급\n○ 셋째이상 출생자녀 출산지원금 지원: 월 30만원 x 12회",
                2,
            ),
            // c72898e0
            (
                "○ 수강료 감면\n- 100% 감면\nㆍ 세 자녀 이상의 가정\n- 50% 감면\nㆍ 65세 이상 어르신\nㆍ 두 자녀 가정",
                "",
                2,
            ),
            // 4a39b822
            (
                "다자녀 가정의 넷째아 이상 고등학생 및 다섯째아 이상 대학생",
                "○ 넷째 자녀 이상 고등학교 공납금 전액(특목고 등)\n○ 다섯째 자녀 이상 대학교 학자금 전액",
                4,
            ),
            // 61183b72, da88f9d5
            ("자녀 2명 이상", "3자녀 이상 20%, 2자녀 10% 할인", 2),
            ("자녀가 2명 이상", "2자녀 가정: 요금의 10%, 3자녀 이상 가정: 요금의 30%", 2),
            // The target asks for more than the scale begins with.
            ("○ 셋째아 이상 출산가정", "둘째아 20만원, 셋째아 60만원", 3),
            ("3자녀 이상이 아니면 신청할 수 없음", "2자녀 10만원, 3자녀 20만원", 3),
            // dc486d7a and the like.
            ("다자녀 가정", "셋째아 25만원 (27년부터 둘째아 20만원)", 3),
            ("다자녀 가정", "셋째아 25만원, 둘째아 20만원은 타 사업에서 지급", 3),
            ("다자녀 가정", "3자녀 (소득 80% 이하), 2자녀 (소득 60% 이하)", 3),
            ("3자녀 이상 100%\n- 2자녀 중위소득 80% 이하", "", 3),
        ] {
            let (conditions, _) = groups(json!({
                "서비스명": "다자녀가정 지원", "지원대상": target, "지원내용": benefit,
                "supportConditions": {"JA0411": "Y"},
            }));
            assert_eq!(conditions.children_from, Some(expected), "{target} / {benefit}");
            // Its place follows the number read without the scale.
            let rule = &crate::eligibility_codes::gov_rule_conditions(&conditions)[0];
            let without = children_from(target, benefit);
            let lifts_from = rule["lifts_from"].as_i64().unwrap_or(expected.into());
            assert_eq!(Some(lifts_from), without.map(i64::from), "{target} / {benefit}");
        }
    }

    /// 다자녀가정 아이돌봄 (ea6f4bca): every household is coded, and the title
    /// and the text are about families with two children or more.
    #[test]
    fn a_row_for_many_children_by_its_title_asks_for_them() {
        let asked = |title: &str, target: &str, more: &[&str]| {
            let mut codes = json!({"JA0411": "Y", "JA0410": "Y"});
            for code in more {
                codes[*code] = json!("Y");
            }
            let (conditions, _) = groups(json!({
                "서비스명": title, "지원대상": target, "supportConditions": codes,
            }));
            let rules = crate::eligibility_codes::gov_rule_conditions(&conditions);
            let found = rules.iter().find(|r| r["field"] == "children_count");
            assert!(found.is_none_or(|rule| rule["severity"] == "label"));
            // Beside the source's codes enough children lift no row.
            assert!(found.is_none_or(|rule| rule["exclusion"] == true));
            found.map(|rule| rule["value"].as_i64().unwrap())
        };
        let two = "○ 아이돌봄 서비스를 이용하는 다자녀(두자녀 이상) 가정";
        assert_eq!(
            asked("다자녀가정 아이돌봄 본인부담금 지원", two, &[]),
            Some(2)
        );
        assert_eq!(
            asked("세자녀 이상 가정 가족사진 지원", "셋째아 이상 가정", &[]),
            Some(3)
        );
        for (title, target) in [
            (
                "신혼부부 및 다자녀가구 주택 리모델링 지원",
                "자녀가 2명 이상인 가구",
            ),
            (
                "저소득층·다자녀가정 졸업앨범비 지원",
                "셋 이상 자녀를 양육하는 가정",
            ),
            ("아이돌봄 본인부담금 지원", two),
            ("다자녀 출산맘 행복쿠폰", "관내 산모"),
            ("6·25자녀수당", "전몰군경의 자녀"),
        ] {
            assert_eq!(asked(title, target, &[]), None, "{title}");
        }
        // Another household the source codes stays a condition of its own.
        let payload = json!({
            "서비스명": "무주택 다자녀가구 전세자금 대출이자 지원", "지원대상": "둘 이상의 자녀",
            "supportConditions": {"JA0412": "Y"},
        });
        let (conditions, _) = groups(payload);
        let rules = crate::eligibility_codes::gov_rule_conditions(&conditions);
        let fields: Vec<_> = rules.iter().map(|rule| &rule["field"]).collect();
        assert_eq!(fields, ["homeless_household", "children_count"]);
    }

    #[test]
    fn many_children_without_a_number_are_three_and_twins_are_not() {
        let rule = |target: &str| {
            let (conditions, _) = groups(json!({
                "지원대상": target, "supportConditions": {"JA0411": "Y"},
            }));
            crate::eligibility_codes::gov_rule_conditions(&conditions).remove(0)
        };
        let named = rule("다둥이 행복카드 소지자");
        assert_eq!(
            (&named["field"], &named["value"]),
            (&json!("children_count"), &json!(3))
        );
        assert_eq!(named["severity"], "label");
        // 9bc1535c is for twins, 88c33a9f for couples without a child.
        for target in [
            "출생신고를 한 다태아 가구",
            "다둥이(쌍둥이) 축하금",
            "난임부부",
        ] {
            let open = rule(target);
            assert_eq!(
                (&open["field"], &open["value"]),
                (&json!("target_group"), &json!(["multi_child"])),
                "{target}"
            );
        }
        let counted = rule("두 자녀 이상 가정");
        assert_eq!(
            (&counted["field"], &counted["value"]),
            (&json!("children_count"), &json!(2))
        );
    }

    #[test]
    fn a_womens_flag_claims_nothing_when_the_text_names_a_father() {
        let gender = |target: &str| {
            let (conditions, found) = groups(json!({
                "지원대상": target, "supportConditions": {"JA0102": "Y"},
            }));
            assert_eq!(conditions.target_gender.is_none(), !found.is_empty());
            conditions.target_gender
        };
        for text in [
            "출생아의 부 또는 모",
            "출생아의 부·모",
            "신청일 현재 관내 거주하는 부모",
            "영아의 보호자",
            "예비 엄마와 아빠",
            "임신부 (남성 제외, 출생아의 부 또는 모는 가능)",
            "미혼모, 미혼부 (외국인 제외)",
            "임산부와 남편(소득기준 초과 시 불가)",
        ] {
            assert_eq!(gender(text), None, "{text}");
        }
        for text in [
            "관내 거주 산모",
            "한부모가족 여성",
            "조부모와 사는 임신부",
            "부모급여를 받는 산모",
            "난임 여성 (남성 제외)",
            "관내 임신부. 배우자(남편)는 신청할 수 없음",
        ] {
            assert_eq!(gender(text).as_deref(), Some("female"), "{text}");
        }
    }

    #[test]
    fn a_childs_age_refuses_no_parent() {
        assert!(is_childs_band(Some(1), Some(18)) && is_childs_band(None, Some(2)));
        assert!(!is_childs_band(Some(13), Some(18)) && !is_childs_band(Some(9), Some(24)));
        let ages = |min: i32, target: &str| {
            let (conditions, _) = groups(json!({
                "지원대상": target,
                "supportConditions": {"JA0110": min, "JA0111": 18},
            }));
            (conditions.max_age, conditions.for_parents_of_children)
        };
        for (min, target) in [
            (0, "만 18세 미만의 학대 피해 아동"),
            (0, "만18세 미만의 청각장애인"),
            (0, "만 18세 이하 아토피피부염 환아"),
            (6, "학교에 재학 중인 난치병 학생"),
        ] {
            assert_eq!(ages(min, target), (None, true), "{target}");
        }
        assert_eq!(ages(13, "학교 밖 청소년"), (Some(18), false));
    }

    /// 고립·은둔 청소년 (9~18): the young person may apply, and so may a
    /// parent.
    #[test]
    fn a_child_inside_the_band_is_not_asked_for_children() {
        use mazimi_core::rule_engine::{
            evaluate, fields_to_ask, parse_rule_json, AgeBasis, RuleVerdict,
        };
        let seen = |band: (i32, i32), birth_year: i32, children: Option<i32>| {
            let (conditions, _) = groups(json!({
                "지원대상": "고립·은둔 청소년 및 그 가족(보호자)",
                "supportConditions": {"JA0110": band.0, "JA0111": band.1},
            }));
            let rules = crate::eligibility_codes::gov_rule_conditions(&conditions);
            let tree = parse_rule_json(&json!({ "all": rules })).unwrap();
            let profile: mazimi_core::models::ProfileInput = serde_json::from_value(json!({
                "birth_year": birth_year, "region_code": "seoul", "children_count": children,
            }))
            .unwrap();
            let result = evaluate(&profile, &tree, &AgeBasis::today());
            let asked: Vec<String> = fields_to_ask(&result.unknown_rules)
                .map(str::to_owned)
                .collect();
            (result.verdict, asked)
        };
        use chrono::Datelike;
        let this_year = chrono::Utc::now().year();
        let (teen, adult) = (this_year - 16, this_year - 40);
        assert_eq!(seen((9, 18), teen, None), (RuleVerdict::Pass, vec![]));
        let children = vec!["children_count".to_string()];
        assert_eq!(
            seen((9, 18), adult, None),
            (RuleVerdict::Unknown, children.clone())
        );
        assert_eq!(seen((9, 18), adult, Some(1)), (RuleVerdict::Pass, vec![]));
        assert_eq!(
            seen((9, 18), adult, Some(0)),
            (RuleVerdict::Unknown, vec![])
        );
        // Nobody applies for themselves at two.
        assert_eq!(seen((0, 2), teen, None), (RuleVerdict::Unknown, children));
    }

    /// 3dc8dde8, 4becbc41, 0c61d81c: the band is the child's, and the parent
    /// applies or the text does not say who does.
    #[test]
    fn the_band_is_the_applicants_only_where_the_young_may_apply() {
        for (target, own) in [
            ("고립·은둔 청소년 및 그 가족(보호자)", true),
            ("학교밖청소년", true),
            ("학교에 재학 중인 난치병 학생", true),
            ("장애아동을 입양한 가정", false),
            ("미성년 자녀를 양육하고 있는 부 또는 모", false),
            ("청소년을 양육하는 부모", false),
            ("만 18세 이하 아토피피부염 환아", false),
        ] {
            let rule = |max: i32| {
                let (conditions, _) = groups(json!({
                    "지원대상": target, "supportConditions": {"JA0110": 0, "JA0111": max},
                }));
                crate::eligibility_codes::gov_rule_conditions(&conditions).remove(0)
            };
            assert_eq!(rule(18)["any"].is_array(), own, "{target}");
            assert_eq!(rule(2)["field"], "children_count", "{target}");
        }
    }

    fn aged(title: &str, target: &str, min: i32) -> crate::pipeline::NormalizedProgram {
        let coded = mazimi_core::eligibility_text::AgeBand {
            min: Some(min),
            max: None,
        };
        let mut norm = crate::pipeline::NormalizedProgram {
            title: title.into(),
            min_age: coded.min,
            ..Default::default()
        };
        ages(&[target], coded, &mut norm);
        norm
    }

    #[test]
    fn a_senior_code_on_several_groups_is_one_groups_age() {
        for target in [
            "기초생활수급자, 국가유공자, 장애인, 다자녀가정, 만65세 이상 노인",
            "○ 장애인 : 장애인복지카드 소지자\n○ 경로우대자 : 경로우대를 받는 65세 이상 노인\n○ 수급자 : 기초생활수급자",
            "보험료가 최저보험료 이하인 노인·장애인·한부모세대",
            "○ 경로우대, 국민기초생활보장수급자, 한부모가정(30%)",
        ] {
            let norm = aged("체육시설 이용요금 감면", target, 65);
            assert_eq!(norm.min_age, None, "{target}");
            let age = norm.eligibility_text.unwrap().age.unwrap();
            assert!(age.other_routes && age.stated[0].min == Some(65), "{target}");
            assert_eq!(norm.gate[0].check, AGE_OF_ONE_GROUP);
        }
    }

    /// 재가급여, 케어센터, 치매검진; the last ones let nobody younger in.
    #[test]
    fn a_senior_bound_the_text_opens_below_refuses_nobody() {
        for (target, min) in [
            ("○ 65세 이상 노인 및 노인성 질병을 가진 65세 미만의 국민으로서 장기 요양 등급을 받은 수급자", 65),
            ("만 60세 이상의 자\n※ 운영위원회의 결정이 있는 경우 만 60세 미만인 자도 입소가능", 60),
        ] {
            let norm = aged("재가급여", target, min);
            assert_eq!(norm.min_age, None, "{target}");
            assert!(norm.eligibility_text.unwrap().age.unwrap().other_routes);
        }
        for target in [
            "만65세 이상 또는 만65세 미만으로 노인성 질병을 가진 자",
            "만 65세 이상 어르신(만 65세 미만으로 조기 검진이 필요하다고 판단되는 경우 포함)",
            "○ 65세 이상 등록장애인\n○ 65세 이하 법정 저소득 홀몸 세대로 생활이 어려운 자",
            "○ 65세 이하로서 영주시를 제외한 지역에서 1년 이상 거주한 자로 전입한 세대주\n* 65세 이하 : 1960. 1. 1. 이후 출생자",
            "등급을 받은 만65세 이상 또는 만65세 미만으로 질병을 가진 자(다만, 일반인은 감면혜택 없음)",
            "만 65세 이상, 국비지원에 해당되지 않는 자(만 65세미만 중 감별검사가 필요한 경우 지원 가능)",
            "최저보험료 이하인 만65세 이상(단, 세대원이 65세미만 장애인, 18세미만 아동인 경우 지원가능)",
        ] {
            assert_eq!(aged("재가급여", target, 65).min_age, None, "{target}");
        }
        for target in [
            "65세 이상 노인 (65세 미만은 제외)",
            "65세 이상 노인. 65세 미만은 신청할 수 없습니다",
            "65세 이상 (65세 미만은 대상 아님)",
            "65세 이상 (65세 미만은 신청 불가능)",
            "65세 이상 어르신 ※ 65세 미만자는 타 사업 이용",
            "65세 이상 노인 또는 장애인 (65세 미만 장애인은 활동지원 이용)",
            "65세 이상 노인\n지원제외: 65세 미만인 자",
            "65세 이상 노인\n○ 제외 대상\n- 65세 미만인 자",
            "65세 이상 노인\n- 65세 미만은 보건소 문의",
            "65세 이상 유공자\n60세 미만의 직계존속",
            "65세 이상\n※ 65세 미만 연령에서 접종했다면 의사와 상의",
        ] {
            assert_eq!(aged("재가급여", target, 65).min_age, Some(65), "{target}");
        }
    }

    #[test]
    fn an_age_every_applicant_needs_is_kept() {
        for (title, target) in [
            (
                "임플란트 지원",
                "65세 이상 기초생활수급자 및 차상위계층, 한부모가족",
            ),
            (
                "대상포진 예방접종",
                "○ 65세 이상\n○ 1년 이상 고성군 거주자\n○ 대상포진 미접종자\n○ 기초수급자",
            ),
            (
                "수술비 지원",
                "○ (연령) 만 60세 이상인 사람\n○ (질환) 인정기준에 준하는 질환자\n○ (소득) 수급자",
            ),
            (
                "저소득 어르신 안전물품",
                "기초수급자, 차상위계층, 저소득 어르신가구",
            ),
        ] {
            assert_eq!(aged(title, target, 65).min_age, Some(65), "{title}");
        }
    }

    fn coded(title: &str, target: &str, band: (i32, i32)) -> crate::pipeline::NormalizedProgram {
        let row = json!({
            "서비스ID": "1", "서비스명": title, "지원대상": target,
            "supportConditions": {"JA0110": band.0, "JA0111": band.1},
        });
        crate::pipeline::normalize_for_test("gov_benefits", &row)
    }

    fn stated(norm: &crate::pipeline::NormalizedProgram) -> Vec<(Option<i32>, Option<i32>)> {
        let age = norm.eligibility_text.as_ref().and_then(|t| t.age.as_ref());
        age.map_or(Vec::new(), |age| {
            assert!(age.other_routes && age.coded.is_none());
            age.stated.iter().map(|b| (b.min, b.max)).collect()
        })
    }

    /// The people let in whatever their age are named only where each entry of
    /// each list is told: texts of the rows of 2026-12-30.
    #[test]
    fn the_other_ways_in_are_named_where_all_are_told() {
        use mazimi_core::eligibility_text::OtherWay::*;
        let ways = |target: &str, band| {
            let title = match band {
                (65, _) => "체육시설 이용요금 감면",
                _ => "신혼부부 및 청년 지원",
            };
            let norm = coded(title, target, band);
            let age = norm.eligibility_text.and_then(|text| text.age);
            let age = age.unwrap_or_else(|| panic!("no age: {target}"));
            assert!(age.other_routes, "{target}");
            age.ways
        };
        let young = (19, 39);
        for (target, band, told) in [
            // e9d8ecb8, 86654a27: each with a label.
            (
                "(신혼부부) 혼인일 기준 7년 이내 85㎡이하의 주택에서 임차하여 살고 있는 중위소득 180% 이내 가구\n(청년) 만19~만39세 이하 청년 중 60㎡이하의 주택에서 임차하여 살고 있는 중위소득 150% 이내 가구",
                young,
                vec![Newlywed],
            ),
            (
                "○ 청년 : 남해군에 주민등록을 두고 있는 19세 이상 ~ 49세 청년\n\n○ 신혼부부 : 부부 모두 남해군에 주소를 두고 있는 혼인신고일 기준 5년 이내의 신혼부부",
                (19, 49),
                vec![Newlywed],
            ),
            // 6fef8ae2: beside headings about the homes and the loan.
            (
                "○ 지원대상 : 익산시에 거주 중이거나 거주할 예정인 신혼부부 및 청년으로서, 세대주를 포함한 세대원 전원이 무주택자이며 아래의 모든 조건을 충족하는 자\n - 청년\n  ㆍ만19세 ~ 39세 이하\n  ㆍ본인 연소득 5천만원 이하\n - 신혼부부\n  ㆍ신청일 기준 3개월 이내 혼인 예정 또는 혼인신고일 기준 7년 이내의 부부\n  ㆍ부부합산 연소득 8천만원 이하\n\n○ 대상주택\n - 전·월세보증금 3억원 이하 및 주거 전용면적 85㎡ 이하의 주택\n\n○ 융자지원조건 : 신규 임대차 계약 체결 시 익산시 협약 전세대출 상품 이용(대환 대출 불가)\n - 대출한도 : 최대 신혼부부 2억원, 청년 1억원(전세보증금의 90% 범위 이내)",
                young,
                vec![Newlywed],
            ),
            // 56a7cd95: the line above names both too.
            (
                "○ 관내 거주하는 무주택 신혼부부 및 청년으로 아래 조건에 부합하는 자 \n - 신혼부부\n  · 혼인신고일 기준 7년 이내\n  · 부부합산 연소득 9,500만원 이하\n - 청년\n  · 만19세 이상 만39세 이하의 혼인중이 아닌 자\n  · 연소득 5,000만원 이하",
                young,
                vec![Newlywed],
            ),
            // 407777f3
            (
                "기초생활수급자, 국가유공자, 장애인, 다자녀가정, 만65세 이상 노인",
                (65, 120),
                vec![LowIncome, Veteran, Disabled, ManyChildren],
            ),
            // 61f29370: no age is asked.
            (
                "ㅇ (사업 대상) 청년, 신혼부부 등\n - 청년 : 18세이상 39세 이하, 무주택자\n - 신혼부부 : 연령 제한 없음, 혼인기간 7년 이내",
                (18, 39),
                vec![],
            ),
            // Somebody nobody asks about.
            (
                "- 청년 : 만 19세~39세\n- 신혼부부 : 혼인 7년 이내\n- 산업단지 근로자",
                young,
                vec![],
            ),
        ] {
            assert_eq!(ways(target, band), told, "{target}");
        }
    }

    /// The code gives one way in's age to all. It refuses nobody, and stays
    /// as the ages of that way.
    #[test]
    fn an_age_of_one_way_in_is_not_the_others() {
        let old = (Some(65), None);
        for (title, target, band, ages) in [
            // Each group with a label of its own.
            (
                "신혼부부· 청년 전·월세 보증금 대출이자 지원",
                "(신혼부부) 혼인일 기준 7년 이내 85㎡이하의 주택에서 임차하여 살고 있는 가구\n(청년) 만19~만39세 이하 청년 중 60㎡이하의 주택에서 임차하여 살고 있는 가구",
                (19, 39),
                vec![(Some(19), Some(39))],
            ),
            (
                "완주군 청년·신혼부부·다자녀가구 대출이자 지원",
                "ㅇ (대상) 청년(18~39세), 신혼부부(5년이내), 다자녀가구(2명이상 자녀 양육하면서 자녀 중 1명이상이 18세 이하)",
                (18, 39),
                vec![(Some(18), Some(39))],
            ),
            // The age under the group's own line.
            (
                "신혼부부 청년 주택 대출이자 지원",
                "○ 지원대상\n - 청년\n  ㆍ만19세 ~ 39세 이하\n  ㆍ본인 연소득 5천만원 이하\n - 신혼부부\n  ㆍ혼인신고일 기준 7년 이내의 부부",
                (19, 39),
                vec![(Some(19), Some(39))],
            ),
            // A line that lists the groups, for each of which all must hold.
            (
                "신혼부부 및 청년 전세자금 대출이자 지원",
                "○ 지원대상 : 신혼부부 및 청년으로서, 신청일 현재 아래의 모든 조건을 충족하는 자\n - 청년\n  ㆍ만19세 ~ 39세 이하 무주택 세대주\n - 신혼부부\n  ㆍ혼인신고일 기준 7년 이내의 부부",
                (19, 39),
                vec![(Some(19), Some(39))],
            ),
            // Lists under headings that differ in a figure.
            (
                "체육시설 이용요금 감면",
                "○ 이용료 감면(50%)\n - 장애인(본인)\n - 국가유공자(본인과 배우자)\n○ 이용료 감면(30%)\n - 경로우대자(본인, 만 65세 이상)",
                (65, 120),
                vec![old],
            ),
            (
                "독거노인·장애인 응급안전안심서비스",
                "○ 독거 노인\n - 실제로 혼자 살고있는 65세이상의 노인\n○ 조손가구 : 노인(65세이상)과 손자녀(24세이하)로만 구성된 가구\n○ 장애인\n - 상시 보호가 필요하다고 인정하는 장애인",
                (65, 120),
                vec![old],
            ),
            (
                "국민건강보험료 지원",
                "최저보험료 이하인 세대 중 만65세이상, 장애인, 한부모, 소년소녀가장세대",
                (65, 120),
                vec![old],
            ),
            // Every vaccine has its own; a code no other text repeats.
            (
                "지자체 예방접종 지원",
                "○ 무료 예방접종\n -인플루엔자 : 60~64세, 수급자, 장애인, 국가유공자 본인\n -대상포진(생백신) : 65세 이상 기초생활수급자",
                (18, 64),
                vec![(Some(60), Some(64))],
            ),
            // An adult's code beside a list that lets the young in.
            (
                "문화시설 이용요금 감면",
                "○ 국가유공자 본인\n○ 등록장애인, 장애인동반자\n○ 유아할인(만6세이상), 경로우대(65세이상)",
                (19, 120),
                vec![old],
            ),
            (
                "상하수도 요금 감면",
                "- 생계·의료 급여수급자\n- 국가유공자\n- 한부모가족 및 조손가족의 만 18세 미만 아동",
                (19, 120),
                vec![],
            ),
        ] {
            let norm = coded(title, target, band);
            assert_eq!((norm.min_age, norm.max_age), (None, None), "{target}");
            assert_eq!(stated(&norm), ages, "{target}");
            assert!(norm.gate.iter().any(|f| f.check == AGE_OF_ONE_GROUP));
        }
    }

    /// The age of a grandchild or of the veteran survived is no age of the
    /// one who applies; a child who may apply keeps it.
    #[test]
    fn a_relatives_age_is_not_the_applicants() {
        for (target, band, ages) in [
            (
                "○ 조부모와 만18세 미만의 손자녀로 구성된 세대(단, 고등학교에 재학중인 아동은 18세 이상이라도 포함)",
                (0, 20),
                vec![],
            ),
            (
                "○ 사망위로금\n - 대상 : 65세 이상 참전유공자(1년 이상 거주, 주민등록)의 유족",
                (65, 120),
                vec![],
            ),
            (
                "○ 자녀가 3명 이상인 가정 중\n - 34세 이하의 자녀로 국내대학에 재학 중인 자",
                (0, 34),
                vec![(None, Some(34))],
            ),
        ] {
            let norm = coded("위로금 지급", target, band);
            assert_eq!((norm.min_age, norm.max_age), (None, None), "{target}");
            assert_eq!(stated(&norm), ages, "{target}");
        }
    }

    /// 35a4e0a0: the source's field of who may not take part lists no way in.
    #[test]
    fn an_age_of_those_left_out_is_no_way_in() {
        let norm = crate::pipeline::normalize_for_test(
            "youth_center",
            &json!({
                "plcyNo": "1", "plcyNm": "스마트팜 확산사업",
                "sprtTrgtMinAge": "18", "sprtTrgtMaxAge": "65",
                "ptcpPrpTrgtCn": "○ 66세 이상 농업인\n○ 시설을 갖추지 않으려는 농업인",
            }),
        );
        assert_eq!((norm.min_age, norm.max_age), (Some(18), Some(65)));
        assert_eq!(norm.eligibility_text, None);
    }

    #[test]
    fn an_age_said_of_the_whole_list_is_kept() {
        for (title, target, band) in [
            ("지원금", "65세 이상이면서 장애인인 사람", (65, 120)),
            ("지원금", "수급자, 국가유공자, 장애인 중 65세 이상인 사람", (65, 120)),
            (
                "지원금",
                "65세 이상 기초생활수급자, 국가유공자, 장애인",
                (65, 120),
            ),
            (
                "보훈명예수당 지원",
                "만 65세 이상의 다음에 해당하는 국가보훈대상자\n▹ 전몰군경 유족\n▹ 특수임무유공자 본인\n▹ 고엽제 환자",
                (65, 120),
            ),
            (
                "인플루엔자 예방접종 지원",
                "○ 의료급여 수급권자\n○ 장애 정도가 심한 장애인\n○ 국가유공자(본인)\n*15~64세(1962.1.1.~2011.12.31.) 구민",
                (15, 64),
            ),
            (
                "K-패스",
                "○ 지원조건\n - 만 19세 이상의 국민\n - 청년층 : 만19~34세 국민\n - 저소득층 : 기초생활수급자 및 차상위계층",
                (19, 120),
            ),
            (
                "특별상환유예대출",
                "○ 자격요건\n 1. 신청일 기준 만 35세 이하\n 2. 대학원 졸업생\n 3. 학자금대출 잔액 보유자\n 4. 부실채무 미보유자",
                (18, 35),
            ),
            (
                "주거안정장학금",
                "□ 학생 지원자격\n○ 대한민국 국적을 소지하고 재학 중인 대학생(대학원생 제외)\n○ 당해연도 1월 1일 기준 만 39세 이하(‘85.1.1.이후 출생)로 미혼인 자\n○ 당해 학기 학자금 지원구간 산정 시, 기초생활수급자 또는 차상위계층으로 확인된 자 (자격 기준은 학자금 지원구간 산정지침에 따름)\n○ 부모의 주민등록정보 확인을 위한 가구원 동의를 완료한 자\n○ 신청 대학생 부모 모두의 주민등록상 주소지가 신청 대학생 소속 대학을 기준으로 통학이 어려운 원거리 지역에 해당하는 자",
                (0, 39),
            ),
            (
                "체육인 기회소득",
                "○ 1), 2), 3), 4) 요건을 모두 충족\n1) 도 공고일 현재 주민 등록을 두고 있는 체육인\n2) 소득 인정액이 기준 중위소득의 120% 수준 이하인 체육인\n3) 19세 이상 체육인 (주민등록 상 2007.12.31. 이전 출생 자)\n4) 도 공고문의 세부기준(현역선수, 지도자, 심판, 선수관리자, 행정종사자)을 충족하는 체육인",
                (19, 120),
            ),
            (
                "행복결혼공제",
                "○ 도내 거주 중인 미혼 청년(19세~39세)이면서, 도내 중소기업의 근로자·농업인·소상공인",
                (19, 39),
            ),
            (
                "통합돌봄서비스 지원",
                "(신청자격) 18세 이상의 등록된 장애인\n(지원대상) 돌봄이 필요한 개인, 통합돌봄이 필요한 발달장애인",
                (18, 120),
            ),
            (
                "청년농업인 맞춤 지원",
                "청년농업인(18~39세)\n1년 이상 영농을 하고 있는 농업인(농업경영체등록자)",
                (18, 39),
            ),
            (
                "한우 사료자동급이기 지원",
                "○ 지원대상 : 한우농가\n  ∙ 우선 선정 대상자\n - 고령(만65세 이상)농가\n - 장애인 농가\n - 깨끗한 축산농장 지정 농가",
                (19, 120),
            ),
            (
                "인플루엔자 예방접종 지원",
                "- 만60~64세 시민(주민등록자), 수급자(만14~59세), 장애인, 국가유공자",
                (14, 64),
            ),
        ] {
            let norm = coded(title, target, band);
            let served = (norm.min_age, norm.max_age);
            let kept = (
                (band.0 > 0).then_some(band.0),
                (band.1 < 100).then_some(band.1),
            );
            assert_eq!(served, kept, "{target}");
        }
    }

    #[test]
    fn an_age_the_text_leaves_out_is_only_reviewed() {
        let norm = aged("참전명예수당", "국가보훈부에 등록된 참전유공자", 65);
        assert_eq!(norm.min_age, Some(65));
        assert_eq!(norm.gate[0].check, AGE_WITHOUT_TEXT);
        assert!(norm.gate[0].review_only);
        for (title, target, min) in [
            ("참전명예수당", "65세 이상 참전유공자", 65),
            ("창업 지원", "예비 창업자", 19),
        ] {
            assert!(aged(title, target, min).gate.is_empty(), "{target}");
        }
    }

    #[test]
    fn a_group_without_an_age_limit_is_not_refused() {
        let norm = aged(
            "행복주택",
            "- 청년 : 18세 이상\n- 신혼부부 : 연령 제한 없음",
            18,
        );
        assert_eq!(norm.min_age, None);
        assert!(norm.eligibility_text.unwrap().age.unwrap().other_routes);
        assert_eq!(aged("수당", "연령 기준: 18세 이상", 18).min_age, Some(18));
    }

    /// The town that runs a benefit is no residence duty (농촌유학, a museum,
    /// a night clinic); residents named in the record are.
    #[test]
    fn a_towns_department_leaves_the_district_to_check() {
        use crate::regions::town_and_open_rest;
        let place = |title: &str, digest: &str, department: &str| {
            let row = json!({
                "ctpvNm": "경기도", "servNm": title, "servDgst": digest,
                "bizChrDeptNm": department,
            });
            let mut scope = crate::regions::local_welfare_scope(&row);
            let found = welfare_place(&row, &mut scope);
            assert_eq!(scope.regions, ["gyeonggi"], "{title}");
            (scope.districts, found.len())
        };
        let guri = "경기도 구리시 보건소 건강증진과";
        for (title, digest) in [
            (
                "구리시 공공심야어린이병원",
                "야간·휴일 소아 진료 공백 최소화",
            ),
            ("농촌유학 지원", "유학 가구의 정착과 인구 유입"),
            ("박물관 체험 프로그램", "구리시 거주자는 10% 할인"),
            ("주차요금 감면", "구리시 거주자 및 재직자"),
            ("구리시 거주 예정자 지원", ""),
            ("돌봄 지원", "구리시에 주소를 둔 가정에 지원"),
            ("돌봄 지원", "구리시 거주 여부와 상관없이 지원"),
        ] {
            let town = Some(vec!["41310".into(), "41000".into()]);
            assert_eq!(place(title, digest, guri), (town, 1), "{title}");
        }
        // A retired name is what it became: 동구 is 제물포구.
        let old = town_and_open_rest("인천광역시 동구 보건소 건강증진과").unwrap();
        assert_eq!(old, ["28125", "28000"]);
        // No town of the table, or two of them: everybody checks.
        for department in [
            "경기도 없는시 보건소",
            "경기도 구리시 남양주시 공동사업단",
            "경기도 구리시·남양주시",
        ] {
            assert_eq!(place("지원", "", department), (None, 1), "{department}");
        }
        for department in ["경기도 여성가족국", "경기도", "구리시 보건소"] {
            assert_eq!(
                place("지원", "", department),
                (Some(vec![]), 0),
                "{department}"
            );
        }
    }

    #[test]
    fn an_office_is_shown_with_its_government() {
        let shown = |office: &str, code: &str| {
            office_with_government(&json!({"sprvsnInstCdNm": office, "sprvsnInstCd": code}))
        };
        assert_eq!(
            shown("건강증진과", "4530135").as_deref(),
            Some("충청남도 서산시 건강증진과")
        );
        assert_eq!(
            shown("인재양성과", "6440200").as_deref(),
            Some("충청남도 인재양성과")
        );
        for (office, code) in [
            ("충청남도 서산시 건강증진과", "4530135"),
            ("제주도청 청년정책담당관", "6500010"),
            ("재단법인경기도일자리재단", "B553687"),
            ("보건복지부", "1352000"),
            ("", "4530135"),
        ] {
            assert_eq!(shown(office, code), None, "{office}");
        }
    }

    #[test]
    fn a_trial_entry_is_known_by_its_title_and_its_benefit() {
        let entry = |title: &str, benefit: &str| {
            is_test_entry(&json!({"서비스명": title, "지원내용": benefit}))
        };
        assert!(entry(
            "온라인 신청 시연 테스트(운영)1",
            "신청 테스트 입니다.test"
        ));
        assert!(!entry("스마트 테스트베드 지원", "실증 비용 지원"));
        assert!(!entry("코딩 테스트 응시료 지원", "응시료 5만원"));
    }
}
