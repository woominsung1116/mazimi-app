//! National benefits a young person would expect to find here
//! (`must_have_benefits.json`), checked against the catalogue on every data
//! maintenance run.
//!
//! A benefit is `visible` while one of the programmes the list names for it
//! is in `current_programs` as a nationwide row. Neither a like title nor a
//! row for one province is it: a 경상남도 copy of 청년문화예술패스 says nothing
//! to anyone else. Without one it is
//! - `ended`: the scheme itself is over (`ended` in the list says why);
//! - `closed_for_now`: its published row says the intake is over
//!   ([`mazimi_core::intake`]), or the last nationwide round we stored ended
//!   within [`ROUND_WITHIN_DAYS`]: the next one is still to be announced;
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
    /// The programmes that are this benefit nationwide: `source:source id`,
    /// or the id of a manual row. Another programme with a like title is not
    /// it (이공계 우수학생 국가장학금 is no 국가장학금 Ⅰ유형).
    pub rows: Vec<String>,
    /// Parts of a title, as [`squash`] writes them: finds what may be the
    /// benefit under a new id, for the operator to add to `rows`.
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
    /// `identity status` of its rows users cannot see.
    pub hidden: Vec<String>,
    /// Visible nationwide rows of a like title that are not in its `rows`:
    /// a new round under a new id is one of these.
    pub candidates: Vec<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    identity: String,
    title: String,
    program_status: String,
    ends_at: Option<DateTime<Utc>>,
    /// The shared intake phase; `None` when the row is not published.
    phase: Option<String>,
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

/// Whether the benefit's rows, none of them visible, say its last round is
/// over: a published one by its intake phase, any other by its stored end,
/// the last within [`ROUND_WITHIN_DAYS`]. A row held back while it has not
/// ended is a loss, whatever the others say.
fn closed_for_now(rows: &[&Row], now: DateTime<Utc>) -> bool {
    let published = |r: &&Row| r.phase.as_deref() == Some("closed");
    let last_end = rows.iter().filter_map(|r| r.ends_at).max();
    rows.iter()
        .all(|r| published(r) || r.ends_at.is_some_and(|end| end <= now))
        && (rows.iter().any(published)
            || last_end.is_some_and(|end| now - end <= chrono::Duration::days(ROUND_WITHIN_DAYS)))
}

fn judge(benefit: &Benefit, rows: &[Row], now: DateTime<Utc>) -> Finding {
    let (own, others): (Vec<&Row>, Vec<&Row>) = rows
        .iter()
        .filter(|r| {
            benefit.rows.contains(&r.identity)
                || (r.visible && benefit.titles.iter().any(|t| r.title.contains(t.as_str())))
        })
        .partition(|r| benefit.rows.contains(&r.identity));
    let state = if own.iter().any(|r| r.visible) {
        State::Visible
    } else if benefit.ended.is_some() {
        State::Ended
    } else if closed_for_now(&own, now) {
        State::ClosedForNow
    } else {
        State::Missing
    };
    Finding {
        name: benefit.name.clone(),
        state,
        last_round_end: own.iter().filter_map(|r| r.ends_at).max(),
        hidden: own
            .iter()
            .filter(|r| !r.visible)
            .map(|r| format!("{} {}", r.identity, r.program_status))
            .collect(),
        candidates: others.iter().map(|r| r.identity.clone()).collect(),
    }
}

pub async fn measure(pool: &PgPool) -> Result<Vec<Finding>> {
    let mut rows: Vec<Row> = sqlx::query_as(
        "SELECT CASE WHEN p.source_type = 'manual' OR p.source_id IS NULL THEN p.id::text \
                     ELSE p.source_type || ':' || p.source_id END AS identity, \
                p.title, p.program_status, \
                CASE WHEN c.id IS NULL \
                     THEN LEAST(p.deadline_at, p.application_end_at, p.benefit_valid_until) \
                     ELSE LEAST(c.deadline_at, c.application_end_at, c.benefit_valid_until) \
                END AS ends_at, \
                c.intake_phase AS phase, COALESCE(c.intake_phase <> 'closed', false) AS visible \
         FROM programs p LEFT JOIN catalogue_programs c ON c.id = p.id \
         WHERE p.program_type NOT IN ('corporate_benefit', 'campus_benefit') \
           AND p.retirement_reason IS DISTINCT FROM 'duplicate' \
           AND (cardinality(p.regions) = 0 OR cardinality(p.regions) >= $1) \
         ORDER BY identity",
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

    fn row(identity: &str, title: &str, ended_days_ago: Option<i64>, visible: bool) -> Row {
        Row {
            identity: identity.into(),
            title: squash(title),
            program_status: "active".into(),
            ends_at: ended_days_ago.map(|days| Utc::now() - Duration::days(days)),
            phase: visible.then(|| "open".into()),
            visible,
        }
    }

    fn found(name: &str, rows: &[Row]) -> Finding {
        let list = benefits().unwrap();
        let benefit = list.iter().find(|b| b.name.contains(name)).unwrap();
        judge(benefit, rows, Utc::now())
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
            assert!(!benefit.rows.is_empty() || benefit.ended.is_some());
            for title in &benefit.titles {
                assert_eq!(*title, squash(title), "{}", benefit.name);
            }
        }
    }

    /// Identities and titles as in production on 2026-12-24.
    #[test]
    fn closed_for_now_is_not_missing() {
        const PASS: &str = "youth_center:20260305005400112100";
        let pass = |rows: &[Row]| found("청년문화예술패스", rows).state;
        let ended = |days| row(PASS, "청년문화예술패스", Some(days), false);
        assert_eq!(pass(&[ended(177)]), State::ClosedForNow);
        assert_eq!(pass(&[ended(549)]), State::Missing);
        assert_eq!(pass(&[]), State::Missing);
        // Still published, and its text says the intake is over: no end.
        let mut told = row(PASS, "청년문화예술패스", None, false);
        assert_eq!(pass(&[told.clone()]), State::Missing);
        told.phase = Some("closed".into());
        assert_eq!(pass(&[told]), State::ClosedForNow);
        // One copy ended, the other is held back without an end.
        let held = row(
            "gov_benefits:137100000239",
            "청년 문화예술패스",
            None,
            false,
        );
        assert_eq!(pass(&[ended(177), held]), State::Missing);
        let merged = row(
            "youth_center:20260922005400113521",
            "주거안정장학금 지원",
            Some(106),
            false,
        );
        assert_eq!(found("주거안정장학금", &[merged]).state, State::Ended);
        let tax = row(
            "5100d25d-843a-4fc6-83ba-342eac86a28d",
            "중소기업 취업 청년 소득세 감면",
            None,
            false,
        );
        assert_eq!(found("소득세 감면", &[tax]).state, State::Missing);
        assert_eq!(found("청년도약계좌", &[]).state, State::Ended);
    }

    /// 국가장학금 Ⅰ, Ⅱ유형 (f5829f75) is lost while three programmes with
    /// 국가장학금 in their titles stay visible.
    #[test]
    fn a_like_title_does_not_stand_in_for_the_benefit() {
        let mut rows = vec![
            row(
                "national_welfare:national_welfare_WLF00003197",
                "국가장학금(Ⅰ, Ⅱ유형)",
                None,
                true,
            ),
            row(
                "gov_benefits:B55252900005",
                "이공계 우수학생 국가장학금 지원",
                None,
                true,
            ),
        ];
        assert_eq!(found("국가장학금", &rows).state, State::Visible);
        rows[0].visible = false;
        let lost = found("국가장학금", &rows);
        assert_eq!(lost.state, State::Missing);
        assert_eq!(
            lost.hidden,
            ["national_welfare:national_welfare_WLF00003197 active"]
        );
        assert_eq!(lost.candidates, ["gov_benefits:B55252900005"]);
        assert_eq!(found("국가장학금", &rows[1..]).state, State::Missing);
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
            "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,regions) \
             VALUES('benefit','gov_benefits','174100000087','청년성장프로젝트','active',true,ARRAY['gyeongnam']) RETURNING id",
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
