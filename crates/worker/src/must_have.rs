//! National benefits a young person would expect to find here
//! (`must_have_benefits.json`), checked against the catalogue on every data
//! maintenance run.
//!
//! A benefit is `visible` while a nationwide row of it is in
//! `current_programs`. A row for one province is not it: a 경상남도 copy of
//! 청년문화예술패스 says nothing to anyone else. Without one it is
//! - `ended`: the scheme itself is over (`ended` in the list says why);
//! - `closed_for_now`: the last nationwide round we stored ended within
//!   [`ROUND_WITHIN_DAYS`], so the next one is still to be announced;
//! - `missing`: anything else, with whether a row exists but is held back.
//!
//! Only `missing` opens the operational event [`FINGERPRINT`], which names
//! the closed ones too; it resolves when nothing is missing. The check reads
//! only: a missing benefit enters through a source or an administrator's
//! review, never from here.

use crate::operations::{self, EventCommand, Severity};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;

pub const FINGERPRINT: &str = "catalogue:must_have_missing";

/// A yearly round plus a month for a late announcement.
const ROUND_WITHIN_DAYS: i64 = 400;

#[derive(Debug, Clone, Deserialize)]
pub struct Benefit {
    pub name: String,
    /// Parts of a title, as [`squash`] writes them; one is enough.
    pub titles: Vec<String>,
    /// Why no row is expected any more.
    #[serde(default)]
    pub ended: Option<String>,
}

pub fn benefits() -> Result<Vec<Benefit>> {
    serde_json::from_str(include_str!("must_have_benefits.json"))
        .context("must_have_benefits.json is malformed")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Visible,
    Ended,
    ClosedForNow,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub name: String,
    pub state: State,
    /// End of the last nationwide round stored.
    pub last_round_end: Option<DateTime<Utc>>,
    /// `source:status` of nationwide rows users cannot see.
    pub hidden: Vec<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    title: String,
    source_type: String,
    program_status: String,
    ends_at: Option<DateTime<Utc>>,
    visible: bool,
}

/// Lowercase letters, digits and Korean only.
fn squash(title: &str) -> String {
    title
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Whether the benefit's nationwide rows, none of them visible, say its last
/// round is over. The one place that reads intake state from stored dates.
fn closed_for_now(rows: &[&Row], now: DateTime<Utc>) -> bool {
    let last_end = rows.iter().filter_map(|r| r.ends_at).max();
    last_end.is_some_and(|end| end <= now && now - end <= chrono::Duration::days(ROUND_WITHIN_DAYS))
}

fn judge(benefit: &Benefit, rows: &[Row], now: DateTime<Utc>) -> Finding {
    let rows: Vec<&Row> = rows
        .iter()
        .filter(|r| benefit.titles.iter().any(|t| r.title.contains(t.as_str())))
        .collect();
    let last_round_end = rows.iter().filter_map(|r| r.ends_at).max();
    let state = if rows.iter().any(|r| r.visible) {
        State::Visible
    } else if benefit.ended.is_some() {
        State::Ended
    } else if closed_for_now(&rows, now) {
        State::ClosedForNow
    } else {
        State::Missing
    };
    let mut hidden: Vec<String> = rows
        .iter()
        .filter(|r| !r.visible)
        .map(|r| format!("{}:{}", r.source_type, r.program_status))
        .collect();
    hidden.sort();
    hidden.dedup();
    Finding {
        name: benefit.name.clone(),
        state,
        last_round_end,
        hidden,
    }
}

pub async fn measure(pool: &PgPool) -> Result<Vec<Finding>> {
    let mut rows: Vec<Row> = sqlx::query_as(
        "SELECT p.title, p.source_type, p.program_status, \
                LEAST(p.deadline_at, p.application_end_at, p.benefit_valid_until) AS ends_at, \
                p.id IN (SELECT id FROM current_programs) AS visible \
         FROM programs p \
         WHERE p.program_type NOT IN ('corporate_benefit', 'campus_benefit') \
           AND (cardinality(p.regions) = 0 OR cardinality(p.regions) >= $1)",
    )
    .bind(mazimi_core::structural::SIDO_COUNT as i32)
    .fetch_all(pool)
    .await?;
    for row in &mut rows {
        row.title = squash(&row.title);
    }
    let now = Utc::now();
    Ok(benefits()?.iter().map(|b| judge(b, &rows, now)).collect())
}

/// [`measure`], and the event while something is missing.
pub async fn monitor(pool: &PgPool) -> Result<Vec<Finding>> {
    let findings = measure(pool).await?;
    let of = |state| -> Vec<&Finding> { findings.iter().filter(|f| f.state == state).collect() };
    let (missing, closed) = (of(State::Missing), of(State::ClosedForNow));
    tracing::info!(
        visible = of(State::Visible).len(),
        ended = of(State::Ended).len(),
        closed_for_now = closed.len(),
        missing = missing.len(),
        "must-have benefits measured"
    );
    if missing.is_empty() {
        operations::resolve_event(
            pool,
            FINGERPRINT,
            None,
            Some("no must-have benefit missing"),
        )
        .await?;
    } else {
        operations::record_event(
            pool,
            &EventCommand {
                fingerprint: FINGERPRINT,
                severity: Severity::Warning,
                component: "catalogue",
                event_type: "must_have_missing",
                subject_type: None,
                subject_id: None,
                message: "주요 전국 혜택 중 목록에 보이지 않는 것이 있습니다. details의 missing을 확인하세요. closed_for_now는 접수가 끝나 다음 회차를 기다리는 혜택입니다.",
                details: serde_json::json!({ "missing": missing, "closed_for_now": closed }),
            },
        )
        .await?;
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn row(title: &str, status: &str, ended_days_ago: Option<i64>, visible: bool) -> Row {
        Row {
            title: squash(title),
            source_type: "youth_center".into(),
            program_status: status.into(),
            ends_at: ended_days_ago.map(|days| Utc::now() - Duration::days(days)),
            visible,
        }
    }

    fn state(name: &str, rows: &[Row]) -> State {
        let list = benefits().unwrap();
        let benefit = list.iter().find(|b| b.name.contains(name)).unwrap();
        judge(benefit, rows, Utc::now()).state
    }

    #[test]
    fn the_list_covers_the_audits_35_and_its_titles_can_match() {
        let raw: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("must_have_benefits.json")).unwrap();
        let mut covered: Vec<i64> = raw
            .iter()
            .flat_map(|b| b["audit"].as_array().unwrap())
            .map(|n| n.as_i64().unwrap())
            .collect();
        covered.sort_unstable();
        assert_eq!(covered, (1..=35).collect::<Vec<i64>>());
        for benefit in benefits().unwrap() {
            assert!(!benefit.titles.is_empty());
            for title in &benefit.titles {
                assert_eq!(*title, squash(title), "{}", benefit.name);
            }
        }
    }

    /// Titles and states as in production on 2026-12-24.
    #[test]
    fn closed_for_now_is_not_missing() {
        let round = [
            row("청년문화예술패스", "closed", Some(177), false),
            row("2025년 청년문화예술패스", "closed", Some(549), false),
        ];
        assert_eq!(state("청년문화예술패스", &round), State::ClosedForNow);
        assert_eq!(state("청년문화예술패스", &round[1..]), State::Missing);
        assert_eq!(state("청년문화예술패스", &[]), State::Missing);
        let merged = [row("주거안정장학금 지원", "closed", Some(106), false)];
        assert_eq!(state("주거안정장학금", &merged), State::Ended);
        let held = [row(
            "중소기업 취업 청년 소득세 감면",
            "review_required",
            None,
            false,
        )];
        assert_eq!(state("소득세 감면", &held), State::Missing);
        assert_eq!(state("청년도약계좌", &[]), State::Ended);
        let open = [row("청년 주택드림 디딤돌 대출", "always_open", None, true)];
        assert_eq!(state("주택드림 대출", &open), State::Visible);
    }

    #[tokio::test]
    async fn a_missing_benefit_opens_one_event_that_names_it() {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        let pool = PgPool::connect(&url)
            .await
            .expect("isolated test database is required");
        // Only a province's copy of it: still missing.
        let id: uuid::Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,title,program_status,is_active,regions) \
             VALUES('benefit','gov_benefits','청년성장프로젝트','active',true,ARRAY['gyeongnam']) RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        let of = |findings: Vec<Finding>| {
            let found = findings.into_iter().find(|f| f.name == "청년성장프로젝트");
            found.unwrap().state
        };
        let regional = of(monitor(&pool).await.unwrap());
        let named: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM operational_events WHERE fingerprint=$1 \
               AND details->'missing' @> '[{\"name\":\"청년성장프로젝트\"}]')",
        )
        .bind(FINGERPRINT)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("UPDATE programs SET regions='{}' WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        let national = of(measure(&pool).await.unwrap());
        sqlx::query("DELETE FROM programs WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!((regional, named), (State::Missing, true));
        assert_eq!(national, State::Visible);
        pool.close().await;
    }
}
