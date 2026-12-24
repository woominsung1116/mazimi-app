//! The words of one condition row of the 자격 조건 card: what the notice
//! asks, the person's own answer, and what is left to do. Never a stored
//! code, a field name or how the comparison works.
use mazimi_core::{
    audience::Group,
    education,
    models::UserProfile,
    rule_engine::{self, AgeBasis, RuleNode, RuleOp},
};
use serde_json::Value;

/// Values one condition lists before the rest is counted.
const LISTED: usize = 10;

/// Opens the text of an OR group.
const ANY_OF: &str = "다음 중 하나: ";

/// The text of a row, kept in parts so that rows about the same thing merge.
#[derive(Default, Clone)]
pub struct Words {
    /// What the notice asks, one entry per condition.
    pub condition: Vec<String>,
    /// The person's own answers. For the person's screen only: never part of
    /// [`Words::detail`], which the assistant model and its answers read.
    pub mine: Vec<String>,
    /// Fixed notes on what to check.
    pub notes: Vec<String>,
    /// Answers the app asks that would settle the row.
    pub enter: Vec<&'static str>,
    /// Something only the notice settles.
    pub notice: bool,
}

impl Words {
    pub fn asks(condition: impl Into<String>) -> Self {
        Self {
            condition: vec![condition.into()],
            ..Self::default()
        }
    }

    pub fn note(note: impl Into<String>) -> Self {
        Self {
            notes: vec![note.into()],
            ..Self::default()
        }
    }

    pub fn mine(mut self, mine: Option<String>) -> Self {
        self.mine.extend(mine.filter(|m| !self.mine.contains(m)));
        self
    }

    pub fn merge(&mut self, other: Self) {
        fn union<T: PartialEq>(into: &mut Vec<T>, from: Vec<T>) {
            for item in from {
                if !into.contains(&item) {
                    into.push(item);
                }
            }
        }
        for condition in other.condition {
            // Both hold, so of two lists the narrower one says it all.
            if self.condition.iter().any(|c| within(c, &condition)) {
                continue;
            }
            self.condition.retain(|c| !within(&condition, c));
            self.condition.push(condition);
        }
        union(&mut self.mine, other.mine);
        union(&mut self.notes, other.notes);
        union(&mut self.enter, other.enter);
        self.notice |= other.notice;
    }

    /// The row without the person's own answers.
    pub fn detail(&self, status: rule_engine::RuleVerdict) -> String {
        self.lines(status, None)
    }

    /// The row as the person's own screen shows it.
    pub fn shown(&self, status: rule_engine::RuleVerdict) -> String {
        let mine = (!self.mine.is_empty()).then(|| format!("내 정보: {}", self.mine.join(", ")));
        self.lines(status, mine)
    }

    fn lines(&self, status: rule_engine::RuleVerdict, mine: Option<String>) -> String {
        self.condition
            .iter()
            .cloned()
            .chain(mine)
            .chain(self.left(status))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// What the person can do about a row that is not met.
    fn left(&self, status: rule_engine::RuleVerdict) -> Vec<String> {
        use rule_engine::RuleVerdict::{Fail, Pass, Unknown};
        let mut left = match status {
            Pass => return Vec::new(),
            Fail | Unknown => self.notes.clone(),
        };
        if status == Fail {
            if !self.mine.is_empty() {
                left.push("내 정보가 다르면 수정해 주세요".into());
            }
            return left;
        }
        let enter = self.enter.join("·");
        if !enter.is_empty() {
            let particle = object_particle(&enter);
            left.push(if self.notice {
                format!("{enter}{particle} 입력하고 공고도 확인해 주세요")
            } else {
                format!("{enter}{particle} 입력해 주세요")
            });
        } else if left.is_empty() || self.notice {
            left.push("공고에서 확인해 주세요".into());
        }
        left
    }
}

/// Whether every value `narrow` lists is one `wide` lists.
fn within(narrow: &str, wide: &str) -> bool {
    let values = |text: &str| -> Vec<String> {
        text.split(", ")
            .flat_map(|v| v.split('·'))
            .map(str::to_owned)
            .collect()
    };
    let wide_values = values(wide);
    narrow == wide
        || (![narrow, wide].iter().any(|t| t.starts_with(ANY_OF))
            && values(narrow).iter().all(|v| wide_values.contains(v)))
}

/// `을` after a final consonant, `를` after a vowel.
fn object_particle(word: &str) -> &'static str {
    let closed = word
        .chars()
        .last()
        .filter(|c| ('가'..='힣').contains(c))
        .is_some_and(|c| !(c as u32 - '가' as u32).is_multiple_of(28));
    if closed {
        "을"
    } else {
        "를"
    }
}

/// Values side by side; a value that itself holds "·" ("석·박사") takes
/// commas.
fn listed(values: Vec<String>, separator: &str) -> String {
    let mut unique: Vec<String> = Vec::new();
    for value in values {
        if !unique.contains(&value) {
            unique.push(value);
        }
    }
    let more = unique.len().saturating_sub(LISTED);
    unique.truncate(LISTED);
    let separator = if unique.iter().any(|v| v.contains('·')) {
        ", "
    } else {
        separator
    };
    let text = unique.join(separator);
    if more == 0 {
        text
    } else {
        format!("{text} 외 {more}개")
    }
}

/// The row a rule field belongs to. Fields that state the same thing share
/// one, so their conditions read as one row.
fn field_label(field: &str) -> &'static str {
    match field {
        "age" | "birth_year" | "age_band" => "연령",
        "region_code" | "region" => "지역",
        "city_code" => "시·군·구",
        "enrollment_status" => "학적",
        "income_bracket" | "income_median_pct" => "소득",
        "target_group"
        | "has_disability"
        | "is_multicultural_family"
        | "is_low_income_household"
        | "veteran_family" => "지원 대상",
        other => rule_engine::field_label(other),
    }
}

/// The label of a rule part: its field's, or "지원 대상" for alternatives of
/// different kinds.
pub fn label(node: &RuleNode) -> &'static str {
    let mut labels = leaves(node)
        .into_iter()
        .map(|(field, ..)| field_label(field));
    match labels.next() {
        Some(first) if labels.all(|l| l == first) => first,
        _ => "지원 대상",
    }
}

/// Every condition under `node`.
pub fn leaves(node: &RuleNode) -> Vec<(&str, &RuleNode)> {
    match node {
        RuleNode::Condition { field, .. } => vec![(field.as_str(), node)],
        RuleNode::All { all: nodes } | RuleNode::Any { any: nodes } => {
            nodes.iter().flat_map(leaves).collect()
        }
    }
}

/// What a rule part asks. Alternatives are one list ("다음 중 하나: …"): a
/// listed value is a way in wherever its field sits.
pub fn condition(node: &RuleNode) -> String {
    match node {
        RuleNode::Condition {
            field, op, value, ..
        } => listed(values(field, op, value), "·"),
        RuleNode::All { all } => all
            .iter()
            .map(condition)
            .collect::<Vec<_>>()
            .join(", 그리고 "),
        RuleNode::Any { any } => {
            let ways: Vec<String> = any
                .iter()
                .flat_map(|way| match way {
                    RuleNode::Condition {
                        field, op, value, ..
                    } => values(field, op, value),
                    group => vec![condition(group)],
                })
                .collect();
            let several = ways.iter().any(|way| *way != ways[0]);
            let ways = listed(ways, ", ");
            if several {
                format!("다음 중 하나: {ways}")
            } else {
                ways
            }
        }
    }
}

/// The accepted values of one condition; a range or a negation is one value.
fn values(field: &str, op: &RuleOp, value: &Value) -> Vec<String> {
    let items: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        Value::Null => Vec::new(),
        one => vec![one],
    };
    let named = || items.iter().map(|v| value_label(field, v));
    let first = || items.first().map_or(String::new(), |v| amount(field, v));
    match op {
        RuleOp::Eq | RuleOp::In | RuleOp::Contains => match value {
            Value::Bool(false) => vec![format!("{} 제외", yes_label(field))],
            Value::Bool(true) => vec![yes_label(field).to_owned()],
            _ => named().collect(),
        },
        RuleOp::Ne | RuleOp::NotIn => vec![format!("{} 제외", listed(named().collect(), "·"))],
        RuleOp::Between => match items.as_slice() {
            [low, high] => vec![range(field, low, high)],
            _ => vec![rule_engine::field_label(field).to_owned()],
        },
        RuleOp::Gte if field == "birth_year" => vec![format!("{} 이후", first())],
        RuleOp::Lte if field == "birth_year" => vec![format!("{} 이전", first())],
        RuleOp::Gte => vec![format!("{} 이상", first())],
        RuleOp::Lte => vec![format!("{} 이하", first())],
        RuleOp::Gt => vec![format!("{} 초과", first())],
        RuleOp::Lt => vec![format!("{} 미만", first())],
        RuleOp::IsTrue => vec![yes_label(field).to_owned()],
        RuleOp::IsFalse => vec![format!("{} 제외", yes_label(field))],
        RuleOp::IsNull | RuleOp::IsNotNull => vec![rule_engine::field_label(field).to_owned()],
    }
}

fn number(value: &Value) -> String {
    match value.as_f64() {
        Some(n) if n.fract() == 0.0 => format!("{n:.0}"),
        _ => value.to_string(),
    }
}

/// A number with what stands before and after it in this field.
fn unit(field: &str) -> (&'static str, &'static str) {
    match field {
        "age" => ("만 ", "세"),
        "birth_year" => ("", "년생"),
        "school_year" => ("", "학년"),
        "income_bracket" => ("소득 ", "구간"),
        "kosaf_support_bracket" => ("", "구간"),
        "income_median_pct" => ("기준 중위소득 ", "%"),
        "children_count" => ("자녀 ", "명"),
        "household_size" => ("가구원 ", "명"),
        _ => ("", ""),
    }
}

fn amount(field: &str, value: &Value) -> String {
    let (before, after) = unit(field);
    format!("{before}{}{after}", number(value))
}

fn range(field: &str, low: &Value, high: &Value) -> String {
    let (before, after) = unit(field);
    format!("{before}{}~{}{after}", number(low), number(high))
}

/// "만 19~34세", "만 19세 이상".
pub fn ages(min: Option<i32>, max: Option<i32>) -> Option<String> {
    match (min, max) {
        (Some(min), Some(max)) => Some(format!("만 {min}~{max}세")),
        (Some(min), None) => Some(format!("만 {min}세 이상")),
        (None, Some(max)) => Some(format!("만 {max}세 이하")),
        (None, None) => None,
    }
}

/// "연소득 3,000만원 이하" from bounds in 만원.
pub fn annual_income(min: Option<i64>, max: Option<i64>) -> String {
    let won = |n: i64| {
        let digits = n.to_string();
        let split = digits.len() % 3;
        let (head, tail) = digits.split_at(split);
        let groups = tail.as_bytes().chunks(3).map(String::from_utf8_lossy);
        let parts: Vec<_> = std::iter::once(head.into())
            .chain(groups)
            .filter(|g: &std::borrow::Cow<str>| !g.is_empty())
            .collect();
        format!("{}만원", parts.join(","))
    };
    match (min.filter(|n| *n > 0), max.filter(|n| *n > 0)) {
        (Some(min), Some(max)) => format!("연소득 {}~{}", won(min), won(max)),
        (Some(min), None) => format!("연소득 {} 이상", won(min)),
        (None, Some(max)) => format!("연소득 {} 이하", won(max)),
        (None, None) => "소득 기준 있음".into(),
    }
}

/// Who a yes/no condition is for.
fn yes_label(field: &str) -> &'static str {
    match field {
        "has_disability" => "장애인",
        "is_multicultural_family" => "다문화가족",
        "is_low_income_household" => "저소득 가구",
        "veteran_family" => "보훈 대상자·가족",
        "homeless_household" => "무주택 세대",
        "newlywed" => "신혼부부(혼인 7년 이내)",
        other => rule_engine::field_label(other),
    }
}

/// One value of a field in plain words, never the stored code.
fn value_label(field: &str, value: &Value) -> String {
    let Some(code) = value.as_str() else {
        return match field {
            "household_size" => format!("{}인 가구", number(value)),
            _ => amount(field, value),
        };
    };
    match field {
        "education_stage" => education::education_stage_label(code).into(),
        "major_category" | "major_group" => major(code),
        "enrollment_status" => mazimi_core::enrollment_status_label(code).into(),
        "employment_status" => mazimi_core::employment_status_label(code).into(),
        "region_code" | "region" => {
            mazimi_core::region_display(code).unwrap_or_else(|| "기타 지역".into())
        }
        "city_code" => district(code).map_or("기타 시·군·구".into(), |(sido, name)| {
            [sido, name].join(" ").trim().to_owned()
        }),
        "age_band" => age_band(code),
        "marital_status" => match code.trim() {
            "married" => "기혼",
            "unmarried" => "미혼",
            _ => "기타",
        }
        .into(),
        "housing_type" => mazimi_core::housing_type_label(code).into(),
        "school_type" => education::school_type_label(code).into(),
        "gender" => match code {
            "female" => "여성",
            "male" => "남성",
            _ => "기타",
        }
        .into(),
        "target_group" => target_group(code).into(),
        "school_name" => code.to_owned(),
        other => rule_engine::field_label(other).to_owned(),
    }
}

/// Labels of [`mazimi_core::models::TARGET_GROUPS`].
fn target_group(code: &str) -> &'static str {
    match code {
        "prospective_parent" => "예비 부모",
        "pregnant" => "임신부",
        "childbirth_adoption" => "출산·입양 가정",
        "farmer" => "농업인",
        "fisher" => "어업인",
        "livestock_farmer" => "축산업인",
        "forester" => "임업인",
        "elementary_student" => "초등학생",
        "middle_school_student" => "중학생",
        "high_school_student" => "고등학생",
        "university_student" => "대학(원)생",
        "worker" => "근로자",
        "job_seeker" => "구직자",
        "disabled" => "장애인",
        "veteran" => "보훈 대상자",
        "patient" => "질병이 있는 분",
        "multicultural" => "다문화가족",
        "north_korean_defector" => "북한이탈주민",
        "single_parent_or_grandparent" => "한부모·조손 가정",
        "single_person" => "1인 가구",
        "multi_child" => "다자녀 가구",
        "homeless_household" => "무주택 세대",
        "new_resident" => "새로 전입한 분",
        "extended_family" => "확대가족",
        "sme_worker" => "중소기업 근로자",
        "women" => "여성",
        "basic_livelihood_recipient" => "기초생활수급자",
        "soldier" => "군인",
        "local_talent" => "지역 인재",
        _ => "공고가 정한 대상",
    }
}

/// The `target_group` codes a rule names, and the yes/no fields that name
/// the same groups.
pub fn target_codes(node: &RuleNode) -> Vec<String> {
    leaves(node)
        .into_iter()
        .flat_map(|(field, leaf)| match (field, leaf) {
            ("target_group", RuleNode::Condition { value, .. }) => value
                .as_array()
                .map(|codes| codes.iter().collect())
                .unwrap_or_else(|| vec![value])
                .into_iter()
                .filter_map(|code| code.as_str().map(str::to_owned))
                .collect(),
            ("has_disability", _) => vec!["disabled".to_owned()],
            ("veteran_family", _) => vec!["veteran".to_owned()],
            ("is_multicultural_family", _) => vec!["multicultural".to_owned()],
            _ => Vec::new(),
        })
        .collect()
}

/// Whether one of `codes` is a kind of `group`.
pub fn names(codes: &[String], group: Group) -> bool {
    let kinds: &[&str] = match group {
        Group::Disability => &["disabled"],
        Group::Veteran => &["veteran"],
        Group::Multicultural => &["multicultural"],
        Group::Pregnancy => &["prospective_parent", "pregnant", "childbirth_adoption"],
        Group::FarmFishery => &["farmer", "fisher", "livestock_farmer", "forester"],
        Group::Child => &[
            "elementary_student",
            "middle_school_student",
            "high_school_student",
        ],
        _ => &[],
    };
    codes.iter().any(|code| kinds.contains(&code.as_str()))
}

/// Who a row is reserved for, and the person's own answer about it.
pub fn group(group: Group) -> &'static str {
    match group {
        Group::Senior => "어르신",
        Group::MiddleAged => "중장년",
        Group::Disability => "장애인",
        Group::Veteran => "보훈 대상자·가족",
        Group::Multicultural => "다문화가족",
        Group::Pregnancy => "임신·출산 가정",
        Group::FarmFishery => "농어업인",
        Group::Child => "아동·청소년",
        Group::SelfEmployed => "소상공인·사업자",
        _ => "공고가 정한 대상",
    }
}

pub fn group_answer(group: Group, p: &UserProfile) -> Option<String> {
    match group {
        Group::Senior | Group::MiddleAged | Group::Child => mine("age", p, &AgeBasis::today()),
        Group::Disability => mine("has_disability", p, &AgeBasis::today()),
        Group::Veteran => mine("veteran_family", p, &AgeBasis::today()),
        Group::Multicultural => mine("is_multicultural_family", p, &AgeBasis::today()),
        Group::SelfEmployed => mine("employment_status", p, &AgeBasis::today()),
        _ => None,
    }
}

fn major(code: &str) -> String {
    education::canonical_major_category(code)
        .map_or("기타 전공", education::major_category_label)
        .into()
}

/// Sido label and name of a 시·군·구 code (current or retired), from the
/// official district table; `None` for any other value.
fn district(code: &str) -> Option<(&'static str, &'static str)> {
    use mazimi_worker::district_codes::DISTRICTS;
    let (_, sido, name) = mazimi_worker::regions::canonical_district(code.trim())
        .and_then(|current| DISTRICTS.iter().find(|(c, ..)| *c == current))?;
    let sido = match mazimi_worker::regions::province_label(sido, Some(name)).as_slice() {
        [region] => mazimi_core::region_label(region),
        _ => "",
    };
    Some((sido, name.trim()))
}

/// "충남 공주시·천안시": the sido once, before its first 시·군·구; a sido or a
/// 시 with 구 listed whole is named alone. `None` when no code is a 시·군·구.
pub fn districts(codes: &[String]) -> Option<String> {
    static TABLE: std::sync::LazyLock<Vec<(&str, &str)>> = std::sync::LazyLock::new(|| {
        let codes = mazimi_worker::district_codes::DISTRICTS.iter();
        codes.filter_map(|(code, ..)| district(code)).collect()
    });
    let table = &*TABLE;
    let places: Vec<_> = codes.iter().filter_map(|code| district(code)).collect();
    let city = |name: &'static str| name.split_once(' ').map(|(city, _)| city);
    let whole_city = |sido: &str, of: &str| {
        let mut parts = table
            .iter()
            .filter(|(s, name)| *s == sido && city(name) == Some(of))
            .peekable();
        parts.peek().is_some() && parts.all(|part| places.contains(part))
    };
    let whole_sido = |sido: &str| {
        table.iter().filter(|(s, _)| *s == sido).all(|place| {
            places.contains(place)
                || whole_city(sido, place.1)
                || city(place.1).is_some_and(|city| places.contains(&(place.0, city)))
        })
    };
    let mut before = "";
    let mut names: Vec<String> = Vec::new();
    let mut seen: Vec<(&str, &str)> = Vec::new();
    for (sido, name) in &places {
        let name = match city(name) {
            _ if !sido.is_empty() && whole_sido(sido) => "",
            Some(city) if whole_city(sido, city) => city,
            _ => name,
        };
        if seen.contains(&(*sido, name)) {
            continue;
        }
        seen.push((sido, name));
        names.push(if name.is_empty() {
            sido.to_string()
        } else if *sido == before || sido.is_empty() {
            name.to_owned()
        } else {
            format!("{sido} {name}")
        });
        before = sido;
    }
    (!names.is_empty()).then(|| listed(names, "·"))
}

/// "만 19~24세" for an `age_band` such as "19-24", "만 35세 이상" for "35+";
/// "기타 연령대" otherwise.
fn age_band(band: &str) -> String {
    let band = band.trim();
    let number = |s: &str| s.parse::<u8>().ok();
    if let Some((low, high)) = band.split_once('-') {
        if let (Some(low), Some(high)) = (number(low), number(high)) {
            return format!("만 {low}~{high}세");
        }
    }
    match band.strip_suffix('+').and_then(number) {
        Some(low) => format!("만 {low}세 이상"),
        None => "기타 연령대".into(),
    }
}

/// The person's saved answer to `field` in the words the condition uses;
/// `None` when not answered.
pub fn mine(field: &str, p: &UserProfile, basis: &AgeBasis) -> Option<String> {
    let flag = |answer: Option<bool>, no: &str| {
        answer.map(|yes| if yes { yes_label(field) } else { no }.to_owned())
    };
    let coded = |answer: &Option<String>| {
        answer
            .as_deref()
            .filter(|code| !code.is_empty())
            .map(|code| value_label(field, &Value::from(code)))
    };
    match field {
        "age" => age(p, basis),
        "birth_year" => p.birth_year.map(|year| format!("{year}년생")),
        "age_band" => coded(&p.age_band),
        "region_code" | "region" => coded(&p.region_code),
        "city_code" => coded(&p.city_code),
        "school_name" => coded(&p.school_name),
        "school_year" => p.school_year.map(|year| format!("{year}학년")),
        "school_type" => coded(&p.school_type),
        "enrollment_status" => coded(&p.enrollment_status),
        "employment_status" => coded(&p.employment_status),
        "major_group" | "major_category" => coded(&p.major_group),
        "education_stage" => {
            let parts: Vec<String> = [
                p.school_type
                    .as_deref()
                    .map(|v| education::school_type_label(v).to_owned()),
                p.enrollment_status
                    .as_deref()
                    .map(|v| mazimi_core::enrollment_status_label(v).to_owned()),
                p.school_year.map(|year| format!("{year}학년")),
            ]
            .into_iter()
            .flatten()
            .collect();
            (!parts.is_empty()).then(|| parts.join(" "))
        }
        "income_bracket" => p.income_bracket.map(|n| format!("소득 {n}구간")),
        "kosaf_support_bracket" => p.kosaf_support_bracket.map(|n| format!("{n}구간")),
        "income_median_pct" => median_band(p),
        "housing_type" => coded(&p.housing_type),
        "household_size" => p.household_size.map(|n| format!("{n}인 가구")),
        "children_count" => p.children_count.map(|n| match n {
            0 => "자녀 없음".to_owned(),
            n => format!("자녀 {n}명"),
        }),
        "has_disability" => flag(p.has_disability, "장애 없음"),
        "is_multicultural_family" => flag(p.is_multicultural_family, "다문화가족 아님"),
        "is_low_income_household" => flag(p.is_low_income_household, "저소득 가구 아님"),
        "veteran_family" => flag(p.veteran_family, "보훈 대상 아님"),
        "homeless_household" => flag(p.homeless_household, "주택 있음"),
        "newlywed" => flag(p.newlywed, "신혼부부 아님"),
        "marital_status" => coded(&p.marital_status),
        "gender" => coded(&p.gender),
        _ => None,
    }
}

/// "만 22세" today; with the age on the notice's own day when that differs,
/// and the birth year when that is all that is saved.
fn age(p: &UserProfile, basis: &AgeBasis) -> Option<String> {
    let year = p.birth_year?;
    if p.birth_date.is_none() {
        return Some(format!("{year}년생"));
    }
    let (today, _) = rule_engine::ages(year, p.birth_date, &AgeBasis::today());
    let (first, last) = rule_engine::ages(year, p.birth_date, basis);
    Some(if first != last {
        format!("만 {first}세, 생일이 지나면 만 {last}세")
    } else if first != today {
        format!("만 {today}세, 공고 기준일에는 만 {first}세")
    } else {
        format!("만 {today}세")
    })
}

/// The person's 기준 중위소득 band ("기준 중위소득 100~120%").
pub fn median_band(p: &UserProfile) -> Option<String> {
    let band = p.income_median_band.as_deref()?;
    let (_, low, high) = rule_engine::INCOME_MEDIAN_BANDS
        .iter()
        .find(|(code, ..)| *code == band)?;
    Some(if *low == 0.0 {
        format!("기준 중위소득 {high}% 이하")
    } else if *high >= 1000.0 {
        format!("기준 중위소득 {low}% 초과")
    } else {
        format!("기준 중위소득 {low}~{high}%")
    })
}

/// What to enter for an unanswered `field`, in the words of the app's own
/// form; `None` when the app does not ask it, or holds the answers already.
pub fn enter(field: &str, p: Option<&UserProfile>) -> Option<&'static str> {
    Some(match field {
        "age" | "birth_year" | "birth_date" => "생년월일",
        "region_code" | "region" => "거주지역",
        "city_code" => "시·군·구",
        "school_name" => "학교",
        "enrollment_status" => "학적",
        "school_type" | "education_stage"
            if p.is_none_or(|p| p.school_type.is_none() || p.enrollment_status.is_none()) =>
        {
            "학적"
        }
        "employment_status" => "취업 상태",
        "income_bracket" | "income_median_pct" => "소득 구간",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn districts_name_the_sido_once_and_a_whole_city_by_its_name() {
        let named =
            |codes: &[&str]| districts(&codes.iter().map(|c| c.to_string()).collect::<Vec<_>>());
        assert_eq!(
            named(&["41111", "41113", "41115", "41117", "44150", "44131"]).as_deref(),
            Some("경기 수원시·충남 공주시·천안시 동남구")
        );
        // The same name in two sidos is two places.
        assert_eq!(
            named(&["11140", "26110"]).as_deref(),
            Some("서울 중구·부산 중구")
        );
        // 울산 whole, by its five 구·군.
        assert_eq!(
            named(&["31110", "31140", "31170", "31200", "31710"]).as_deref(),
            Some("울산")
        );
        assert_eq!(named(&["99999"]), None);
    }

    #[test]
    fn of_two_required_lists_the_narrower_one_stays() {
        let both = |a: &str, b: &str| {
            let mut words = Words::asks(a);
            words.merge(Words::asks(b));
            words.condition
        };
        assert_eq!(both("재학·휴학", "재학"), ["재학"]);
        assert_eq!(both("재학", "재학·휴학"), ["재학"]);
        assert_eq!(both("재학·휴학", "휴학·졸업"), ["재학·휴학", "휴학·졸업"]);
        assert_eq!(
            both("다음 중 하나: 학생, 장애인", "장애인"),
            ["다음 중 하나: 학생, 장애인", "장애인"]
        );
    }

    #[test]
    fn amounts_and_particles_read_as_korean() {
        assert_eq!(annual_income(None, Some(5000)), "연소득 5,000만원 이하");
        assert_eq!(annual_income(Some(0), Some(800)), "연소득 800만원 이하");
        assert_eq!(object_particle("소득 구간"), "을");
        assert_eq!(object_particle("취업 상태"), "를");
    }
}
