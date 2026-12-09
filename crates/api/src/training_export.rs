//! Export of assistant runs for retraining the assistant's model only
//! (`agent-usage-export`,
//! run on the production host by scripts/agent-usage-export.sh over ssh).
//!
//! Only runs in `assistant_training_runs` leave: users who granted AI 비서 학습
//! 동의 on the current text version, runs created at or after that grant
//! (migration 20261209900001), and never a run before the policy discloses
//! the training ([`privacy_policy::ASSISTANT_TRAINING_FROM`]; the connection
//! setting `mazimi.assistant_training_from` moves it for that connection
//! only, for tests). What each line holds is what the app's
//! 개인정보 활용 상세 안내 (apps/mobile/app/ai-training-consent.tsx) says:
//! - every text (the goal, free-text plan arguments, the reply) passes
//!   [`redact_question`], the same masking the goal gets when stored;
//! - a profile change keeps its tool and field, never its value, and a run
//!   the assistant handled as one (its plan has the step) exports neither
//!   its goal nor its reply, which say the value ("나 휴학했어", "학적
//!   상태를 휴학으로 바꿀까요?"); any other run, refused or failed, exports
//!   both masked like every request;
//! - the account is a number salted per export.
//!
//! Stored exports live only in `~/.mazimi/training-data` on the operator's
//! laptop (outside every checkout; the host keeps none), one file per export
//! with its salt
//! beside it. [`keep`] and [`expired`] are the deletion rule the privacy
//! policy (제9조) states: a line leaves when its run is no longer one the
//! export would print (consent withdrawn, account or conversation deleted,
//! retention passed), and a whole file leaves 12 months after the export.
use std::collections::HashSet;

use chrono::{DateTime, Months, Utc};
use mazimi_core::privacy_policy::{self, TRAINING_FILE_RETENTION_MONTHS};
use serde_json::{json, Value};
use sqlx::PgPool;

use crate::assistant_provider::redact_question;

/// The reply's first characters, after masking.
pub const REPLY_CHARS: usize = 300;

/// The keys of one exported line. A new key is a new item: say it on the
/// detail screen first.
pub const FIELDS: [&str; 15] = [
    "at",
    "user",
    "has_program",
    "selected",
    "goal",
    "route",
    "goal_kind",
    "model",
    "prompt",
    "status",
    "error",
    "latency_ms",
    "plan",
    "cards",
    "reply",
];

const PROFILE_PATCH: &str = "profile_patch";

#[derive(Debug, sqlx::FromRow)]
pub struct Row {
    pub at: DateTime<Utc>,
    pub user: String,
    pub has_program: bool,
    pub selected: i32,
    pub goal: Option<String>,
    pub route: Option<String>,
    pub goal_kind: Option<String>,
    pub model: Option<String>,
    pub prompt: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub latency_ms: Option<i32>,
    pub plan: Option<Value>,
    pub cards: Value,
    pub reply: Option<String>,
}

/// Every string inside `value`, masked.
fn redact_strings(value: &mut Value) {
    match value {
        Value::String(text) => *text = redact_question(text),
        Value::Array(items) => items.iter_mut().for_each(redact_strings),
        Value::Object(map) => map.values_mut().for_each(redact_strings),
        _ => {}
    }
}

/// The plan as exported, and whether it proposes a profile change.
pub fn export_plan(plan: Option<Value>) -> (Option<Value>, bool) {
    let Some(mut plan) = plan else {
        return (None, false);
    };
    let mut profile_patch = false;
    for step in plan["steps"].as_array_mut().into_iter().flatten() {
        if step["tool"] == PROFILE_PATCH {
            profile_patch = true;
            if let Some(args) = step["args"].as_object_mut() {
                args.remove("value");
            }
        }
    }
    redact_strings(&mut plan);
    (Some(plan), profile_patch)
}

/// One exported line.
pub fn line(row: Row) -> Value {
    let (plan, profile_patch) = export_plan(row.plan);
    let goal = row
        .goal
        .filter(|_| !profile_patch)
        .map(|goal| redact_question(&goal));
    let reply = row.reply.filter(|_| !profile_patch).map(|text| {
        redact_question(&text)
            .chars()
            .take(REPLY_CHARS)
            .collect::<String>()
    });
    json!({
        "at": row.at,
        "user": row.user,
        "has_program": row.has_program,
        "selected": row.selected,
        "goal": goal,
        "route": row.route,
        "goal_kind": row.goal_kind,
        "model": row.model,
        "prompt": row.prompt,
        "status": row.status,
        "error": row.error,
        "latency_ms": row.latency_ms,
        "plan": plan,
        "cards": row.cards,
        "reply": reply,
    })
}

/// The training start as SQL, the instant bound at `$param`.
fn training_from(param: u8) -> String {
    format!(
        "COALESCE(NULLIF(current_setting('mazimi.assistant_training_from', true), '')::timestamptz, ${param})"
    )
}

/// The training start this connection applies.
pub async fn training_start(pool: &PgPool) -> Result<DateTime<Utc>, sqlx::Error> {
    sqlx::query_scalar(&format!("SELECT {}", training_from(1)))
        .bind(privacy_policy::assistant_training_from())
        .fetch_one(pool)
        .await
}

/// Consented runs created at or after `since`, oldest first. `salt` makes
/// the account number differ from every other export.
pub async fn rows(
    pool: &PgPool,
    since: DateTime<Utc>,
    salt: &str,
) -> Result<Vec<Value>, sqlx::Error> {
    let rows = sqlx::query_as::<_, Row>(&format!(
        "SELECT r.created_at AS at, left(md5($2 || r.user_id::text), 8) AS \"user\",
                r.context_program_id IS NOT NULL AS has_program,
                cardinality(r.selected_program_ids) AS selected,
                (SELECT content FROM assistant_messages m
                  WHERE m.run_id = r.id AND m.role = 'user' ORDER BY m.created_at LIMIT 1) AS goal,
                r.planner AS route, r.goal_kind, r.model, r.prompt_version AS prompt,
                r.status, r.error_code AS error, r.latency_ms, r.plan,
                (SELECT coalesce(jsonb_agg(jsonb_build_object('tool', c.tool_name, 'status', c.status)
                                           ORDER BY c.created_at), '[]'::jsonb)
                   FROM assistant_confirmations c WHERE c.run_id = r.id) AS cards,
                -- The run's own answer, not a later approval line.
                (SELECT content FROM assistant_messages m
                  WHERE m.run_id = r.id AND m.role = 'assistant' ORDER BY m.created_at LIMIT 1) AS reply
         FROM assistant_training_runs r
         WHERE r.created_at >= $1 AND r.created_at >= {TRAINING_FROM}
         ORDER BY r.created_at",
        TRAINING_FROM = training_from(3),
    ))
    .bind(since)
    .bind(salt)
    .bind(privacy_policy::assistant_training_from())
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(line).collect())
}

/// Whether a file exported at `exported_at` is past its retention at `now`.
pub fn expired(exported_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now.checked_sub_months(Months::new(TRAINING_FILE_RETENTION_MONTHS as u32))
        .is_none_or(|cutoff| exported_at < cutoff)
}

/// The lines of a stored export (made with `salt`) whose run is still one
/// the export would print. Anything else, unreadable lines included, goes.
pub async fn keep(pool: &PgPool, salt: &str, lines: &[String]) -> Result<Vec<String>, sqlx::Error> {
    let parsed: Vec<(&String, String, DateTime<Utc>)> = lines
        .iter()
        .filter_map(|line| {
            let value: Value = serde_json::from_str(line).ok()?;
            let user = value["user"].as_str()?.to_owned();
            let at = serde_json::from_value::<DateTime<Utc>>(value["at"].clone()).ok()?;
            Some((line, user, at))
        })
        .collect();
    let (Some(first), Some(last)) = (
        parsed.iter().map(|(_, _, at)| *at).min(),
        parsed.iter().map(|(_, _, at)| *at).max(),
    ) else {
        return Ok(Vec::new());
    };
    let current: HashSet<(String, DateTime<Utc>)> =
        sqlx::query_as::<_, (String, DateTime<Utc>)>(&format!(
            "SELECT left(md5($1 || user_id::text), 8), created_at FROM assistant_training_runs
             WHERE created_at BETWEEN $2 AND $3 AND created_at >= {}",
            training_from(4)
        ))
        .bind(salt)
        .bind(first)
        .bind(last)
        .bind(privacy_policy::assistant_training_from())
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect();
    Ok(parsed
        .into_iter()
        .filter(|(_, user, at)| current.contains(&(user.clone(), *at)))
        .map(|(line, _, _)| line.clone())
        .collect())
}

/// How many runs since `since`: all of them (a number only) and the
/// consented ones the export would print.
pub async fn count(pool: &PgPool, since: DateTime<Utc>) -> Result<Value, sqlx::Error> {
    let (all, consented, users): (i64, i64, i64) = sqlx::query_as(&format!(
        "SELECT (SELECT count(*) FROM assistant_runs WHERE created_at >= $1),
                count(*), count(DISTINCT user_id)
         FROM assistant_training_runs WHERE created_at >= $1 AND created_at >= {}",
        training_from(2)
    ))
    .bind(since)
    .bind(privacy_policy::assistant_training_from())
    .fetch_one(pool)
    .await?;
    Ok(json!({"all_runs": all, "consented_runs": consented, "consented_users": users}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(plan: Option<Value>, reply: Option<&str>) -> Row {
        Row {
            at: Utc::now(),
            user: "abcd1234".into(),
            has_program: false,
            selected: 0,
            goal: Some("내 메일 me@example.com 번호 010-1234-5678".into()),
            route: Some("model".into()),
            goal_kind: None,
            model: None,
            prompt: None,
            status: "completed".into(),
            error: None,
            latency_ms: Some(10),
            plan,
            cards: json!([]),
            reply: reply.map(str::to_owned),
        }
    }

    #[test]
    fn every_key_is_a_listed_field() {
        let exported = line(row(None, Some("답")));
        let keys: Vec<&str> = exported
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut fields = FIELDS.to_vec();
        fields.sort_unstable();
        assert_eq!(keys, fields);
    }

    #[test]
    fn texts_are_masked_and_a_profile_value_never_leaves() {
        let plan = json!({"steps": [
            {"tool": "profile_patch", "args": {"field": "enrollment_status", "value": "휴학"}},
            {"tool": "answer_from_notice", "args": {"program": "context", "question": "연락처 010-9876-5432 로 받나요"}},
        ]});
        let exported = line(row(Some(plan), Some("학적 상태를 휴학으로 바꿨어요.")));
        let text = exported.to_string();
        assert!(!text.contains("휴학"), "{text}");
        assert!(!text.contains('@'), "{text}");
        assert!(!text.contains("5678") && !text.contains("5432"), "{text}");
        assert_eq!(exported["reply"], Value::Null);
        assert_eq!(exported["goal"], Value::Null);
        assert_eq!(
            exported["plan"]["steps"][0]["args"],
            json!({"field": "enrollment_status"})
        );
    }

    /// The copy names requests the assistant handled as a profile change: a
    /// run with no profile step (refused, failed, answered otherwise) is an
    /// ordinary request, exported masked like any other.
    #[test]
    fn a_run_without_a_profile_step_exports_its_masked_goal_and_reply() {
        for plan in [
            None,
            Some(json!({"steps": [{"tool": "search_benefits", "args": {}}]})),
        ] {
            let mut failed = row(plan, Some("변경하지 못했어요. 문의 me@example.com"));
            failed.status = "failed".into();
            let exported = line(failed);
            assert_eq!(
                exported["goal"],
                redact_question("내 메일 me@example.com 번호 010-1234-5678")
            );
            assert_eq!(exported["reply"], "변경하지 못했어요. 문의 [개인정보 생략]");
            assert!(!exported.to_string().contains('@'));
        }
    }

    #[test]
    fn a_file_expires_twelve_months_after_its_export() {
        let now = "2027-12-17T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let year_ago = "2026-12-17T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert!(!expired(year_ago, now));
        assert!(expired(year_ago - chrono::Duration::seconds(1), now));
    }

    #[test]
    fn a_reply_is_masked_then_cut() {
        let long = format!("문의 help@example.org {}", "가".repeat(400));
        let exported = line(row(None, Some(&long)));
        let reply = exported["reply"].as_str().unwrap();
        assert!(!reply.contains('@'));
        assert_eq!(reply.chars().count(), REPLY_CHARS);
    }
}
