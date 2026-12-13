//! Dates and periods the privacy policy states that more than one service
//! applies. The app's policy text (apps/mobile/app/privacy-policy.tsx, version
//! and dates in apps/mobile/constants/legal.ts) is checked against these by
//! apps/mobile/scripts/check-event-queue.cjs.
use chrono::{DateTime, FixedOffset, Months, NaiveDate, Utc};

/// 시행일 of the current policy version, 00:00 KST. Moves with each new
/// version: it drives only the date the app shows, never a retention period
/// or the start of a collection.
pub const EFFECTIVE_DATE: &str = "2026-12-13";

/// The day behaviour event collection starts, 00:00 KST (the 시행일 of the
/// policy that first discloses it). A later policy version does not move it.
/// The last migration that defines `record_behavior_event` holds the same
/// instant for the triggers; the tests check they match.
pub const BEHAVIOR_EVENTS_FROM: &str = "2026-12-13";

/// The day AI 비서 대화 학습 starts, 00:00 KST (the 시행일 of the policy that
/// first discloses it): the app is not asked for the consent, and no run is
/// exported for training, before it. A later policy version does not move it.
pub const ASSISTANT_TRAINING_FROM: &str = "2026-12-13";

/// AI 비서 대화 기록: deleted this many months after the conversation's last
/// activity.
pub const ASSISTANT_CONVERSATION_RETENTION_MONTHS: i32 = 12;

/// Exported training files (the operator's `~/.mazimi/training-data`): no
/// longer used, and deleted before the next training run, this many months
/// after the export (scripts/agent-usage-export.sh prune, train-prep).
pub const TRAINING_FILE_RETENTION_MONTHS: i32 = 12;

fn kst_midnight(date: &str) -> DateTime<Utc> {
    let kst = FixedOffset::east_opt(9 * 3600).expect("valid offset");
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .expect("a policy date")
        .and_hms_opt(0, 0, 0)
        .expect("midnight")
        .and_local_timezone(kst)
        .single()
        .expect("fixed offset")
        .with_timezone(&Utc)
}

/// [`EFFECTIVE_DATE`] as an instant.
pub fn effective_at() -> DateTime<Utc> {
    kst_midnight(EFFECTIVE_DATE)
}

/// [`BEHAVIOR_EVENTS_FROM`] as an instant: collection never precedes the
/// text that discloses it. The API's event routes and, for server-recorded
/// events, the migration's `record_behavior_event` apply it.
pub fn behavior_events_from() -> DateTime<Utc> {
    kst_midnight(BEHAVIOR_EVENTS_FROM)
}

/// [`ASSISTANT_TRAINING_FROM`] as an instant. The consent routes and the
/// training export apply it.
pub fn assistant_training_from() -> DateTime<Utc> {
    kst_midnight(ASSISTANT_TRAINING_FROM)
}

/// When a conversation last active at `updated_at` is deleted. The worker's
/// purge applies the same rule in SQL.
pub fn conversation_expires_at(updated_at: DateTime<Utc>) -> DateTime<Utc> {
    updated_at
        .checked_add_months(Months::new(ASSISTANT_CONVERSATION_RETENTION_MONTHS as u32))
        .unwrap_or(DateTime::<Utc>::MAX_UTC)
}

/// The conversation period in days, for app builds that read only
/// `retention_days`: never fewer than the period holds (a year can have 366
/// days, a month 31).
pub fn conversation_retention_days() -> i32 {
    let months = ASSISTANT_CONVERSATION_RETENTION_MONTHS;
    months / 12 * 366 + months % 12 * 31
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kst(at: DateTime<Utc>) -> String {
        at.with_timezone(&FixedOffset::east_opt(9 * 3600).unwrap())
            .format("%Y-%m-%d %H:%M")
            .to_string()
    }

    #[test]
    fn each_date_starts_at_midnight_kst() {
        assert_eq!(kst(effective_at()), format!("{EFFECTIVE_DATE} 00:00"));
        assert_eq!(
            kst(behavior_events_from()),
            format!("{BEHAVIOR_EVENTS_FROM} 00:00")
        );
        assert_eq!(
            kst(assistant_training_from()),
            format!("{ASSISTANT_TRAINING_FROM} 00:00")
        );
    }

    /// The last migration that defines `record_behavior_event` starts the
    /// triggers at the same instant, checked without a database.
    #[test]
    fn the_migration_starts_events_at_the_same_instant() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../infra/migrations");
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "sql"))
            .collect();
        files.sort();
        let migration = files
            .iter()
            .rev()
            .map(|path| std::fs::read_to_string(path).unwrap())
            .find(|sql| sql.contains("FUNCTION record_behavior_event("))
            .expect("a migration defines record_behavior_event");
        let instant = behavior_events_from().format("'%Y-%m-%d %H:%M:%S+00'::timestamptz");
        assert_eq!(migration.matches("::timestamptz").count(), 2, "{migration}");
        assert!(migration.contains(&instant.to_string()), "{instant}");
    }

    #[test]
    fn a_conversation_keeps_twelve_months_after_its_last_activity() {
        let at = behavior_events_from();
        // The same calendar day a year on, at 00:00 KST.
        let day = NaiveDate::parse_from_str(BEHAVIOR_EVENTS_FROM, "%Y-%m-%d").unwrap();
        let next_year = day.checked_add_months(Months::new(12)).unwrap();
        assert_eq!(
            kst(conversation_expires_at(at)),
            format!("{next_year} 00:00")
        );
        assert_eq!(conversation_retention_days(), 366);
    }
}
