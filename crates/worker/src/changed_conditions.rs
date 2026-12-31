//! Read-only list for a periodic review: notices that are new, or that their
//! source changed, since a date, and whose stored conditions (age, district,
//! student, income) and text disagree or cannot be read.
//!
//! What changed is the source's own date of the last edit, or the day we first
//! stored the row. A source without such a date is listed for new rows only,
//! and an edit that leaves the date alone is not seen.
//!
//! A condition an operator corrected is not listed again.

use anyhow::Result;
use chrono::NaiveDate;
use mazimi_core::models::Program;
use regex::Regex;
use serde_json::Value;
use sqlx::PgPool;
use std::collections::BTreeSet;
use std::sync::LazyLock;
use uuid::Uuid;

static AN_AGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]\s?세").unwrap());
static MEDIAN_SHARE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"중위\s?소득[^\n%]{0,15}[0-9]\s?%").unwrap());

/// One thing to look at: the condition, and what is odd about it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Doubt {
    pub condition: &'static str,
    pub why: String,
}

pub struct Listed {
    pub program: Program,
    pub changed: NaiveDate,
    pub doubts: BTreeSet<Doubt>,
}

fn texts(program: &Program) -> Vec<&str> {
    let Some(raw) = program.raw_payload.as_ref() else {
        return Vec::new();
    };
    let fields: &[&str] = match program.source_type.as_str() {
        "youth_center" => crate::pipeline::YOUTH_TEXT_FIELDS,
        "gov_benefits" => &["지원대상", "선정기준"],
        "national_welfare" => {
            return crate::pipeline::texts_of(&raw["detail"], &["tgtrDtlCn", "slctCritCn"])
        }
        _ => &["servDgst"],
    };
    crate::pipeline::texts_of(raw, fields)
}

fn band((min, max): (Option<i32>, Option<i32>)) -> String {
    let end = |n: Option<i32>| n.map(|n| n.to_string()).unwrap_or_default();
    format!("{}~{}", end(min), end(max))
}

/// What is odd about the stored conditions of `program`, without the columns
/// an operator corrected.
pub fn doubts(program: &Program, corrected: &[String]) -> BTreeSet<Doubt> {
    let mut found = BTreeSet::new();
    let mut add = |condition, why: String| {
        found.insert(Doubt { condition, why });
    };
    let none = Value::Null;
    let stored = program.normalized_payload.as_ref().unwrap_or(&none);
    let texts = texts(program);
    let by_operator = |columns: &[&str]| corrected.iter().any(|c| columns.contains(&c.as_str()));

    let mut age_found = false;
    for finding in stored["gate"].as_array().into_iter().flatten() {
        let check = finding["check"].as_str().unwrap_or_default();
        let condition = match check {
            c if c.contains("age") => "age",
            c if c.contains("gender") => continue,
            _ => "district",
        };
        age_found |= condition == "age";
        let against = finding["against"].as_str().unwrap_or_default();
        let source = finding["source"].as_str().unwrap_or_default();
        add(condition, format!("{check}: {source} / {against}"));
    }

    let age = (program.min_age, program.max_age);
    let read = &stored["eligibility_text"]["age"];
    let stated: Vec<_> = texts
        .iter()
        .flat_map(|text| crate::eligibility_text::stated_ages(text))
        .collect();
    let said = |end: Option<i32>, ends: Vec<i32>| {
        end.is_none_or(|end| ends.is_empty() || ends.contains(&end))
    };
    if age_found {
        // Said above.
    } else if !read.is_null() {
        add("age", format!("code and text differ: {}", read["quote"]));
    } else if age != (None, None) {
        if !said(age.0, stated.iter().filter_map(|b| b.min).collect())
            || !said(age.1, stated.iter().filter_map(|b| b.max).collect())
        {
            let stated: Vec<String> = stated.iter().map(|b| band((b.min, b.max))).collect();
            add("age", format!("{} / {}", band(age), stated.join(", ")));
        } else if stated.is_empty() && texts.iter().any(|text| AN_AGE.is_match(text)) {
            add("age", format!("{} / not read", band(age)));
        }
    } else if texts.iter().any(|text| AN_AGE.is_match(text)) {
        add("age", "in the text, not stored".into());
    }

    if program
        .regions
        .iter()
        .flatten()
        .any(|region| region == crate::regions::UNKNOWN)
    {
        add("district", "not read".into());
    }
    let stale: Vec<&str> = program
        .region_districts
        .iter()
        .flatten()
        .map(String::as_str)
        .filter(|entry| !crate::rule_health::resolves(entry))
        .collect();
    if !stale.is_empty() {
        add(
            "district",
            format!("not a current code: {}", stale.join(", ")),
        );
    }

    let for_students = !stored["enrollment_statuses"].is_null()
        || !stored["youth_conditions"]["education_requirements"].is_null()
        || stored["target_groups"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|group| group.as_str().is_some_and(|g| g.ends_with("_student")));
    if !for_students && crate::eligibility_text::states_education(&texts) {
        add("student", "in the text, not stored".into());
    }

    if stored["income_median_bands"].is_null()
        && stored["youth_conditions"]["income_condition_text"].is_null()
        && texts.iter().any(|text| MEDIAN_SHARE.is_match(text))
    {
        add("income", "in the text, not stored".into());
    }

    found.retain(|doubt| match doubt.condition {
        "age" => !by_operator(&["min_age", "max_age"]),
        "district" => !by_operator(&["regions"]),
        _ => true,
    });
    found
}

/// The day a row is as new as: the source's last edit or our first sight.
fn changed_on(program: &Program) -> NaiveDate {
    let edited = program.raw_payload.as_ref().and_then(|raw| {
        ["수정일시", "lastMdfcnDt", "lastModYmd"]
            .iter()
            .find_map(|field| raw[*field].as_str())
            .map(|text| text.chars().filter(char::is_ascii_digit).take(8).collect())
            .and_then(|day: String| NaiveDate::parse_from_str(&day, "%Y%m%d").ok())
    });
    let stored = crate::assistant_agent::kst_date(program.created_at);
    edited.map_or(stored, |edited| edited.max(stored))
}

/// The rows changed since `since` with something to look at, and how many
/// rows changed at all.
pub async fn list(pool: &PgPool, since: NaiveDate) -> Result<(Vec<Listed>, usize)> {
    let programs: Vec<Program> = sqlx::query_as(
        "SELECT * FROM current_programs
          WHERE source_type IN ('gov_benefits', 'youth_center', 'local_welfare', 'national_welfare')",
    )
    .fetch_all(pool)
    .await?;
    let corrected: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT program_id, field FROM program_ai_field_overrides WHERE origin = 'operator'",
    )
    .fetch_all(pool)
    .await?;
    let changed: Vec<(Program, NaiveDate)> = programs
        .into_iter()
        .map(|program| {
            let day = changed_on(&program);
            (program, day)
        })
        .filter(|(_, day)| *day >= since)
        .collect();
    let all = changed.len();
    let mut listed: Vec<Listed> = changed
        .into_iter()
        .filter_map(|(program, changed)| {
            let fields: Vec<String> = corrected
                .iter()
                .filter(|(id, _)| *id == program.id)
                .map(|(_, field)| field.clone())
                .collect();
            let doubts = doubts(&program, &fields);
            (!doubts.is_empty()).then_some(Listed {
                program,
                changed,
                doubts,
            })
        })
        .collect();
    listed.sort_by(|a, b| (b.changed, b.program.id).cmp(&(a.changed, a.program.id)));
    Ok((listed, all))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn program(extra: Value) -> Program {
        let mut base = json!({
            "id": Uuid::new_v4(), "program_type": "policy", "source_type": "gov_benefits",
            "title": "t", "program_status": "active", "is_active": true,
            "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-30T00:00:00Z"
        });
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(base).unwrap()
    }

    #[test]
    fn a_stored_condition_is_held_against_the_text() {
        let conditions = |target: &str, extra: Value, corrected: &[&str]| -> Vec<&'static str> {
            let mut row = json!({"raw_payload": {"지원대상": target}});
            row.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let corrected: Vec<String> = corrected.iter().map(|c| c.to_string()).collect();
            doubts(&program(row), &corrected)
                .into_iter()
                .map(|doubt| doubt.condition)
                .collect()
        };
        let aged = |min: i32| json!({"min_age": min});
        assert!(conditions("65세 이상 어르신", aged(65), &[]).is_empty());
        assert_eq!(conditions("65세 이상 어르신", aged(60), &[]), ["age"]);
        assert!(conditions("65세 이상 어르신", aged(60), &["min_age"]).is_empty());
        assert_eq!(conditions("65세 이상 어르신", json!({}), &[]), ["age"]);
        // An age the reading takes for nobody's stands beside a stored one.
        assert_eq!(conditions("돌봄이 필요한 8세 자녀", aged(19), &[]), ["age"]);
        assert_eq!(
            conditions("도내 거주자", json!({"regions": ["unknown"]}), &[]),
            ["district"]
        );
        assert_eq!(
            conditions("대학 재학 중인 사람", json!({}), &[]),
            ["student"]
        );
        assert_eq!(
            conditions("기준 중위소득 100% 이하 가구", json!({}), &[]),
            ["income"]
        );
        let found = json!({"normalized_payload": {
            "gate": [{"check": "age_of_one_group", "source": "65~", "against": "경로우대자"}],
            "eligibility_text": {"age": {"quote": "경로우대자"}},
        }});
        assert_eq!(conditions("장애인, 경로우대자", found, &[]), ["age"]);
    }

    #[test]
    fn a_row_is_as_new_as_its_last_edit_or_our_first_sight() {
        let day = |raw: Value| changed_on(&program(json!({"raw_payload": raw}))).to_string();
        assert_eq!(day(json!({"수정일시": "20261228173822"})), "2026-12-28");
        assert_eq!(
            day(json!({"lastMdfcnDt": "2026-12-29 18:00:27"})),
            "2026-12-29"
        );
        assert_eq!(day(json!({"lastModYmd": "20260723"})), "2026-12-01");
        assert_eq!(day(json!({})), "2026-12-01");
    }
}
