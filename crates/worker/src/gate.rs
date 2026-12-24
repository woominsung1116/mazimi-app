//! The consistency gate: a field of a record held against the rest of the
//! same record when the record is normalised.
//!
//! A contradiction refuses nobody. The field becomes unknown, which the app
//! shows as something to check in the notice, and the source's value is kept
//! beside what contradicts it ([`Finding`], `normalized_payload.gate`). A
//! check whose precision was not confirmed on every row it would change only
//! records its finding ([`Finding::review_only`]).
//!
//! Nothing here is a list that must grow with new notices: the checks compare
//! official codes with each other, or a code with the shape of the text.
use crate::eligibility_codes::GovConditions;
use crate::regions::{Scope, NOTE_NATIONAL_AREA_CONDITION, UNKNOWN};
use regex::Regex;
use serde_json::Value;
use std::{collections::BTreeSet, sync::LazyLock};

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
pub const DISTRICT_FROM_DEPARTMENT: &str = "district_from_department";
pub const DISTRICT_FROM_AGENCY: &str = "district_from_agency";
pub const CHILDS_AGE: &str = "childs_age";
pub const AGE_OF_ONE_GROUP: &str = "age_of_one_group";
pub const AGE_WITHOUT_TEXT: &str = "age_without_text";
pub const GENDER_AGAINST_TEXT: &str = "gender_against_text";

/// The sidos a complete `zipCd` list resolves to.
const ALL_SIDOS: usize = 17;
/// A list missing at most this many sidos is a nationwide one with gaps.
const FEW_MISSING: usize = 3;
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
pub fn youth_place(payload: &Value, scope: &mut Scope) -> Vec<Finding> {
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
            scope.districts = None;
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
    [
        "plcyNm",
        "addAplyQlfcCndCn",
        "ptcpPrpTrgtCn",
        "plcyExplnCn",
        "plcySprtCn",
    ]
    .iter()
    .filter_map(|field| payload[*field].as_str())
    .any(|text| text.contains("수도권") || names.iter().any(|name| text.contains(name)))
}

/// Words of residence in `town`: "강진군에 주소를 둔", "용산구 거주하는",
/// "주소지가 고양시인".
fn residence_in(town: &str) -> Regex {
    Regex::new(&format!(
        r"{town}(?:에서?)?\s?(?:[0-9]+\s?(?:년|개월)\s?이상\s?)?(?:계속\s?)?(?:거주|주민등록|주소지?를\s?둔)|(?:주소지?|거주지)가\s?{town}(?:인|민)"
    ))
    .expect("a town's name is plain text")
}

// Something beside the residence: a second route, a place of work or study,
// another place, a preference, a residence that is still to come. It decides
// nothing by itself: the district is then left to check.
re!(
    BESIDE_RESIDENCE,
    r"및|또는|혹은|거나|우선|누구나|타\s?(?:구|시|군|지역|지자체)|다른|\s외|이외|전국|사업장|사업체|기업|업체|직장|재직|근무|근로|종사|소재|관내|추가|할인|예정|전입|이주|않|아닌|[자민인람생]\s*[,·/]|[(※]"
);

/// The place of a 복지로 지자체 record without a 시·군·구 field (`sggNm`).
/// Its department names the town that runs it ("인천광역시 동구 보건소
/// 건강증진과"), which says nothing about who may use it: a museum, a night
/// clinic and a programme for families moving in serve people from elsewhere.
/// So the record is no programme of the whole sido, and its district is left
/// to check. The town is stored only where the title or the digest says that
/// its residents are meant.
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
    scope.districts = None;
    let text = texts(payload, &["servNm", "servDgst"]).join("\n");
    if residence_in(town).is_match(&text) && !BESIDE_RESIDENCE.is_match(&text) {
        let mut named = payload.clone();
        named["sggNm"] = town.into();
        // A town the current table does not know (인천 동구, split in 2026)
        // stays to check.
        let place = crate::regions::local_welfare_scope(&named);
        if place.districts.is_some() {
            *scope = place;
        }
    }
    vec![Finding::applied(DISTRICT_FROM_DEPARTMENT, "", department)]
}

/// The town of a 보조금24 record of a local foundation or corporation, whose
/// `소관기관코드` names the parent government exactly ("재단법인안성시민장학회",
/// 경기도 안성시). Such bodies serve people from elsewhere too (a car park, a
/// museum), so the town is a condition only where 지원대상 is one statement
/// that begins with the residence there ("안성시에 주소지를 둔 … 재학생") and
/// has nothing beside it ([`BESIDE_RESIDENCE`]). Anything else leaves the
/// district to check:
/// - a list ("안산시민", "장애인", …): each entry is a route of its own;
/// - a second route or place ("용산구 거주자 및 재직자", "용산구에 주소를 둔
///   사업장의 근로자", "거주자 우선, 타구 주민도 신청 가능");
/// - the town named twice ("고양시 초,중,고 동아리 … 및 고양시 거주 청소년");
/// - somebody else's residence ("부모의 주민등록이 …").
pub fn foundation_town(payload: &Value, scope: &mut Scope) -> Vec<Finding> {
    static BOUND: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\([^()]*(?:이상|이하|미만)\)").expect("static pattern"));
    static OF_ANOTHER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"부모|보호자|친권자|세대주|가족").expect("static pattern")
    });
    let local_body = matches!(
        payload["소관기관유형"].as_str().map(str::trim),
        Some("지방공기업" | "지방출자_출연기관")
    );
    if !local_body || scope.districts.is_some() {
        return Vec::new();
    }
    let found = || {
        let label = government(payload, "소관기관코드")?;
        let (_, town) = label.split_once(' ')?;
        let districts = crate::regions::provider_districts(label)?;
        let who = payload["지원대상"].as_str()?.trim();
        let statement = who.trim_start_matches(|c: char| !c.is_alphanumeric());
        let listed = statement.lines().count() > 1
            || statement.contains(['○', '●', '□', '■', '※', '•', '①'])
            || statement.contains(" - ");
        if listed || statement.matches(town).count() != 1 || OF_ANOTHER.is_match(statement) {
            return None;
        }
        // "(2자녀 이상)" bounds the person, it names no other one.
        let plain = BOUND.replace_all(statement, "");
        let starts_there = residence_in(town).find(&plain).is_some_and(|m| {
            matches!(plain[..m.start()].trim(), "" | "주민등록 상" | "주민등록상")
        });
        let criteria = payload["선정기준"].as_str().unwrap_or("").trim();
        // "주소를 둔 학교의 학생": the residence is the school's.
        if !starts_there
            || BESIDE_RESIDENCE.is_match(&plain)
            || plain.contains("의 ")
            || !criteria.is_empty()
        {
            return None;
        }
        let stated = crate::regions::stated_place(statement, label)?;
        (stated == (scope.regions.clone(), districts.clone())).then_some((
            districts,
            label,
            statement.to_owned(),
        ))
    };
    let Some((districts, label, statement)) = found() else {
        return Vec::new();
    };
    scope.districts = Some(districts);
    vec![Finding::applied(DISTRICT_FROM_AGENCY, label, statement)]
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
re!(LEFT_OUT, r"^[^.\n○※,]{0,14}(?:제외|불가|수\s?없|아님|않)");

// "2자녀 이상", "두 자녀", "3명 이상의 자녀", "자녀가 3명", "셋째아 이상",
// "다자녀(3명)".
re!(
    CHILDREN,
    r"(?m)(?:^|[^0-9,.])([1-9]|한|두|세|네|다섯)\s*(?:명|인)?\s*(?:이상의?)?\s*(?:의\s*)?(?:미성년\s*|미취학\s*)?자녀|자녀[가를\s]*(?:수가?\s*)?([1-9])\s*(?:명|인)|(둘|셋|넷|다섯)\s*(?:째|번째)|([1-9])\s*(?:째\s*(?:아|자녀)|번째|다자녀|아\s*이상)|다자녀[^가-힣0-9]{0,3}\(?\s*([1-9])\s*(?:명|인|자녀)"
);
re!(FIRST_CHILD, r"첫\s*(?:째|번째|아이|아|자녀|만남)");

/// The numbers of children (two or more) `text` speaks of.
fn numbers_of_children(text: &str) -> BTreeSet<i32> {
    CHILDREN
        .captures_iter(text)
        .filter_map(|c| {
            let word = c.iter().skip(1).flatten().next()?.as_str();
            match word {
                "두" | "둘" => Some(2),
                "세" | "셋" => Some(3),
                "네" | "넷" => Some(4),
                "다섯" => Some(5),
                _ => word.parse().ok(),
            }
        })
        .filter(|n| *n >= 2)
        .collect()
}

fn texts<'a>(payload: &'a Value, fields: &[&str]) -> Vec<&'a str> {
    fields
        .iter()
        .filter_map(|field| payload[*field].as_str())
        .collect()
}

const GOV_TARGET_FIELDS: &[&str] = &["서비스명", "지원대상", "선정기준"];

// The notice names the applicant by a child: "미성년 자녀를 키우는", "부모와
// 자녀", "입양한 가정", "유공자의 미성년 자녀".
re!(
    NAMED_BY_A_CHILD,
    r"자녀[를을][^.\n]{0,12}(?:키우|양육|둔|부양)|부모와|자녀가\s?있는\s?(?:가구|가정|세대)|입양한\s?(?:가정|가구)|의\s?미성년"
);

// The notice names the child as the one the benefit is for: "학대 피해 아동",
// "영유아", "가정의 자녀", "보호자가 없는". Not "세 자녀 가구", 아동복지법, an
// 아동센터 or "청소년 및 그 보호자".
re!(
    FOR_A_CHILD,
    r"아동(?:[^복센]|$)|영유아|영아|유아|어린이|신생아|의\s?자녀|보호자(?:가|의)"
);

/// A band that starts below the age anyone applies at and ends before 19: a
/// child's, whoever applies.
pub fn is_childs_band(min: Option<i32>, max: Option<i32>) -> bool {
    max.is_some_and(|max| max < 19)
        && min.is_none_or(|min| min < crate::eligibility_codes::CHILD_APPLIES_FROM)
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

/// The coded band `coded` held against texts that name people outside it:
/// seniors as one group of several on a band that starts at 60 or later,
/// people below such a bound, or a group with no age limit. The band is one group's, so it refuses nobody
/// and is not served as the limit. Runs after the text's own ages are read.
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
    let seniors = (coded.min.is_some_and(|min| min >= SENIOR_FROM)
        && !FOR_SENIORS.is_match(&title))
    .then(|| crate::eligibility_text::seniors_are_one_of_several(texts))
    .flatten();
    let younger = || {
        let min = coded.min.filter(|min| *min >= SENIOR_FROM)?;
        crate::eligibility_text::younger_admitted(texts, min)
    };
    let Some(quote) = seniors
        .or_else(|| crate::eligibility_text::group_without_age_limit(texts))
        .or_else(younger)
    else {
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
    let facts = norm.eligibility_text.get_or_insert_with(Default::default);
    match &mut facts.age {
        Some(age) => age.other_routes = true,
        None => {
            facts.age = Some(mazimi_core::eligibility_text::AgeText {
                coded: None,
                stated: vec![coded],
                other_routes: true,
                quote: quote.clone(),
            })
        }
    }
    (norm.min_age, norm.max_age) = (None, None);
    norm.gate.push(Finding::applied(
        AGE_OF_ONE_GROUP,
        band(coded.min, coded.max),
        quote,
    ));
}

/// The group codes of a 보조금24 record held against its text.
///
/// - A child's band on a notice that names the applicant by the child, or the
///   child as the one it is for: an adult applies for the child ([`GovConditions::for_parents_of_children`]).
/// - 다자녀 has no number of its own: it is the one the target text names, or
///   the benefit text when the target names none. None when a text names
///   several, the benefit starts below the target or a first child is served.
/// - "women only" on a notice that names a father or either parent claims
///   nothing, unless they are named to be left out.
pub fn gov_groups(payload: &Value, conditions: &mut GovConditions) -> Vec<Finding> {
    let target = texts(payload, GOV_TARGET_FIELDS).join("\n");
    let benefit = payload["지원내용"].as_str().unwrap_or("");
    let multi_child = conditions
        .target_household_types
        .as_ref()
        .is_some_and(|kinds| kinds.iter().any(|k| k == "multi_child"));
    if multi_child && !FIRST_CHILD.is_match(&target) {
        // An exception, an exclusion and next year's rule look the same as the
        // rule itself, so two numbers in one text give none.
        let only = |numbers: &BTreeSet<i32>| (numbers.len() == 1).then(|| numbers.first().copied());
        let (asked, served) = (numbers_of_children(&target), numbers_of_children(benefit));
        conditions.children_from = match (asked.first(), served.first()) {
            (Some(asked), Some(served)) if served < asked => None,
            (None, _) if FIRST_CHILD.is_match(benefit) => None,
            (Some(_), _) => only(&asked).flatten(),
            (None, _) => only(&served).flatten(),
        };
    }

    let mut found = Vec::new();
    let (min, max) = (conditions.min_age, conditions.max_age);
    if is_childs_band(min, max) {
        let named = NAMED_BY_A_CHILD
            .find(&target)
            .or_else(|| FOR_A_CHILD.find(&target));
        if let Some(named) = named {
            found.push(childs_age(min, max, named.as_str()));
            (conditions.min_age, conditions.max_age) = (None, None);
            conditions.for_parents_of_children = true;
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
        assert_eq!(scope.districts, None, "neither town is refused");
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
            // Two numbers: a preference, an exception, an exclusion, two years.
            ("○ 두 자녀 이상의 다자녀 가정(세 자녀 이상 가정 우선)", None),
            (
                "셋째아 이상 출산가정 ※ 둘째, 셋째가 쌍둥이일 경우 둘째도 지원",
                None,
            ),
            ("3자녀 이상 가정 (2자녀 이하 제외)", None),
            ("3자녀 이상 가정 ※ 2자녀 가정은 별도 사업 문의", None),
            ("2026년 3자녀 이상, 2027년부터 2자녀 이상", None),
            ("만18세 이하 자녀가 2명 이상인 가구", Some(2)),
            ("관내 주소를 둔 셋째아 이상 출산가정", Some(3)),
            (
                "3명 이상의 자녀를 둔 가구 중 자녀 1명 이상이 미성년",
                Some(3),
            ),
            ("관내 5자녀 이상 가구", Some(5)),
            ("다둥이 행복카드 소지자", None),
            ("출생아(첫째 20만원, 둘째 50만원)", None),
        ] {
            assert_eq!(from(target, ""), expected, "{target}");
        }
        assert_eq!(from("다자녀가정", "자녀 2명 이상인 가구 50% 감면"), Some(2));
        assert_eq!(from("다자녀가정", "첫째 100만원, 둘째 200만원"), None);
        assert_eq!(
            from(
                "※ 넷째아 이상부터는 거주기간 확인",
                "둘째아 10만원, 넷째아 50만원"
            ),
            None,
            "the two texts disagree"
        );
    }

    #[test]
    fn many_children_without_a_number_stay_a_check_on_the_group() {
        let rule = |target: &str| {
            let (conditions, _) = groups(json!({
                "지원대상": target, "supportConditions": {"JA0411": "Y"},
            }));
            crate::eligibility_codes::gov_rule_conditions(&conditions).remove(0)
        };
        let named = rule("다둥이 행복카드 소지자");
        assert_eq!(
            (&named["field"], &named["value"]),
            (&json!("target_group"), &json!(["multi_child"]))
        );
        assert_eq!(named["severity"], "label");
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
        let ages = |target: &str| {
            let (conditions, _) = groups(json!({
                "지원대상": target,
                "supportConditions": {"JA0110": 0, "JA0111": 18, "JA0322": "Y"},
            }));
            (conditions.max_age, conditions.for_parents_of_children)
        };
        assert_eq!(ages("미성년 자녀를 키우는 양육비 채권자"), (None, true));
        for target in [
            "만 18세 미만의 학대 피해 아동",
            "만18세 미만의 아동으로서 보호자가 없는 경우",
            "수원시에 거주하는 만 18세 미만의 영유아 및 청소년",
            "한부모가정의 자녀",
        ] {
            assert_eq!(ages(target), (None, true), "{target}");
        }
        // The patient's own age, and words that name no child.
        for target in [
            "만18세 미만의 청각장애인",
            "세자녀이상 가구자, 한부모 가구자인 만18세 미만 천식 질환자",
            "아동복지법에 따른 시설을 나온 만18세 미만 청소년",
            "9세~18세 연령의 고립･은둔 청소년 및 그 가족(보호자)",
            "18세 미만의 발달장애인 (제외) 지역아동센터 이용자",
        ] {
            assert_eq!(ages(target), (Some(18), false), "{target}");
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
        ] {
            assert_eq!(aged("재가급여", target, 65).min_age, None, "{target}");
        }
        for target in [
            "65세 이상 노인 (65세 미만은 제외)",
            "65세 이상 노인. 65세 미만은 신청할 수 없습니다",
            "65세 이상 (65세 미만은 대상 아님)",
            "65세 이상 어르신 ※ 65세 미만자는 타 사업 이용",
            "65세 이상 노인 또는 장애인 (65세 미만 장애인은 활동지원 이용)",
            "65세 이상 노인\n지원제외: 65세 미만인 자",
            "65세 이상 노인\n○ 제외 대상\n- 65세 미만인 자",
            "65세 이상 노인\n- 65세 미만은 보건소 문의",
            "65세 이상 유공자의 유족\n60세 미만의 직계존속",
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
        ] {
            assert_eq!(place(title, digest, guri), (None, 1), "{title}");
        }
        assert_eq!(
            place(
                "아이돌봄 본인부담금",
                "구리시에 주소를 둔 가정에 지원해 구성원의 삶의 질을 높임",
                guri
            ),
            (Some(vec!["41310".to_owned()]), 1)
        );
        for department in ["경기도 여성가족국", "경기도", "구리시 보건소"] {
            assert_eq!(
                place("지원", "", department),
                (Some(vec![]), 0),
                "{department}"
            );
        }
    }

    /// Texts of current 보조금24 records.
    #[test]
    fn a_foundations_town_counts_where_the_record_asks_for_residence_there() {
        let place = |code: &str, provider: &str, kind: &str, who: &str| {
            let row = json!({
                "소관기관유형": kind, "소관기관명": provider,
                "소관기관코드": code, "지원대상": who,
            });
            let mut scope = crate::regions::government_scope(&row);
            assert_eq!(scope.regions, ["gyeonggi"], "{who}");
            let found = foundation_town(&row, &mut scope);
            assert_eq!(scope.districts.is_some(), found.len() == 1, "{who}");
            scope.districts
        };
        let code = |town: &str| {
            crate::agency_codes::LOCAL_GOVERNMENTS
                .iter()
                .find(|(_, name)| name.ends_with(town))
                .expect("listed")
                .0
        };
        let scholars = "지방출자_출연기관";
        assert_eq!(
            place(
                code("경기도 안성시"),
                "재단법인안성시민장학회",
                scholars,
                "안성시에 주소지를 둔 초,중,고,대학교 재학생"
            ),
            Some(vec!["41550".to_owned()])
        );
        for who in [
            "안성시 거주하는 다둥이 행복카드 소지자(2자녀 이상)",
            "안성시에 주소를 둔 자",
            "주민등록 상 주소지가 안성시민",
        ] {
            let stored = place(code("경기도 안성시"), "안성시장학회", scholars, who);
            assert_eq!(stored, Some(vec!["41550".to_owned()]), "{who}");
        }
        for who in [
            "안성시 거주자 및 재직자",
            "안성시에 주소를 둔 사업장의 근로자",
            "안성시에 거주하는 시민 또는 관내 학교 재학생",
            "안성시 거주자 우선, 타시 주민도 신청 가능",
            "경기도민 (안성시 거주자는 10% 추가 할인)",
            "안성시에 거주하거나 직장이 있는 사람",
            "안성시에 주소를 둔 학교의 학생",
            "안성시 거주자, 인근 시군 주민",
            "안성시 거주 예정자",
            "안성시 거주자 (평택시민은 별도 문의)",
        ] {
            let stored = place(code("경기도 안성시"), "안성시장학회", scholars, who);
            assert_eq!(stored, None, "{who}");
        }
        for (town, provider, kind, who) in [
            (
                "경기도 안양시",
                "재단법인안양시인재육성재단",
                scholars,
                "○ 안양시 관내 초, 중, 고등학교 학생, 관내 거주 대학생",
            ),
            (
                "경기도 고양시",
                "고양문화재단",
                scholars,
                "고양시 초,중,고 동아리 활동 중인 청소년 및 고양시 거주 청소년",
            ),
            (
                "경기도 하남시",
                "하남도시공사",
                "지방공기업",
                "○ 사망일 현재 하남시에 주민등록을 두고 거주하다 사망한 사람\n○ 국민기초생활수급자",
            ),
            (
                "경기도 화성시",
                "화성시인재육성재단",
                scholars,
                "○ 본인 또는 부모, 친권자가 1년이상 화성시 거주 중인 고등학생 및 대학생",
            ),
            (
                "경기도 구리시",
                "재단법인구리시청소년재단",
                scholars,
                "경차, 저공해 차량",
            ),
        ] {
            assert_eq!(place(code(town), provider, kind, who), None, "{who}");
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
