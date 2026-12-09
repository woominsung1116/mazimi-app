//! Dates and periods the privacy policy states that more than one service
//! applies. The app's policy text (apps/mobile/app/privacy-policy.tsx, version
//! and dates in apps/mobile/constants/legal.ts) is checked against these by
//! apps/mobile/scripts/check-event-queue.cjs.
use chrono::{DateTime, FixedOffset, Months, NaiveDate, Utc};

/// 시행일 of the current policy version, 00:00 KST. Moves with each new
/// version: it drives only the app's change notice, never a retention period
/// or the start of a collection. This version: deploy day + 7 (owner decision
/// 2026-12-09), set with the next two by scripts/set-policy-dates.sh.
pub const EFFECTIVE_DATE: &str = "2026-12-16";

/// The day behaviour event collection starts, 00:00 KST (the 2026-12-09
/// policy's 시행일, which first discloses it). Fixed once deployed: a later
/// policy version does not move it. Migration 20261209950001 holds the same
/// instant for the triggers; the API tests check they match.
pub const BEHAVIOR_EVENTS_FROM: &str = "2026-12-16";

/// The day AI 비서 대화 학습 starts, 00:00 KST (the 2026-12-09 policy's 시행일,
/// which first discloses it): the app is not asked for the consent, and no
/// run is exported for training, before it. Fixed once deployed.
pub const ASSISTANT_TRAINING_FROM: &str = "2026-12-16";

/// The day the 12-month conversation period starts, 00:00 KST: deploy day +
/// 30, an important change noticed 30 days ahead (owner decision 2026-12-09).
/// Fixed once deployed: a later policy version does not move it (review H1).
/// A conversation started before it keeps the previous 30 days (legal review
/// 2026-12-09).
pub const ASSISTANT_12_MONTH_RETENTION_FROM: &str = "2027-01-08";

/// AI 비서 대화 기록: deleted this many months after the conversation's last
/// activity, for conversations started on or after the cutover.
pub const ASSISTANT_CONVERSATION_RETENTION_MONTHS: i32 = 12;

/// The previous period, for conversations started before the cutover.
pub const PREVIOUS_ASSISTANT_CONVERSATION_RETENTION_DAYS: i32 = 30;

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
/// events, migration 20261209950001 apply it.
pub fn behavior_events_from() -> DateTime<Utc> {
    kst_midnight(BEHAVIOR_EVENTS_FROM)
}

/// [`ASSISTANT_TRAINING_FROM`] as an instant. The consent routes and the
/// training export apply it.
pub fn assistant_training_from() -> DateTime<Utc> {
    kst_midnight(ASSISTANT_TRAINING_FROM)
}

/// [`ASSISTANT_12_MONTH_RETENTION_FROM`] as an instant.
pub fn twelve_month_retention_from() -> DateTime<Utc> {
    kst_midnight(ASSISTANT_12_MONTH_RETENTION_FROM)
}

/// The period a conversation keeps after its last activity, as the policy
/// states it to the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationRetention {
    Days(i32),
    Months(i32),
}

impl ConversationRetention {
    /// The rule for a conversation started at `created_at`, the 12-month
    /// period starting at `twelve_month_from` (in the services always
    /// [`twelve_month_retention_from`]; tests give another). The worker's
    /// purge applies the same rule in SQL.
    pub fn of(created_at: DateTime<Utc>, twelve_month_from: DateTime<Utc>) -> Self {
        if created_at < twelve_month_from {
            Self::Days(PREVIOUS_ASSISTANT_CONVERSATION_RETENTION_DAYS)
        } else {
            Self::Months(ASSISTANT_CONVERSATION_RETENTION_MONTHS)
        }
    }

    /// When a conversation last active at `updated_at` is deleted.
    pub fn expires_at(self, updated_at: DateTime<Utc>) -> DateTime<Utc> {
        match self {
            Self::Days(days) => updated_at + chrono::Duration::days(i64::from(days)),
            Self::Months(months) => updated_at
                .checked_add_months(Months::new(months as u32))
                .unwrap_or(DateTime::<Utc>::MAX_UTC),
        }
    }

    /// Days, for app builds that read only `retention_days`: never fewer
    /// than the period holds (a year can have 366 days, a month 31).
    pub fn approx_days(self) -> i32 {
        match self {
            Self::Days(days) => days,
            Self::Months(months) => months / 12 * 366 + months % 12 * 31,
        }
    }

    /// The shortest period among conversations started at `started`, and a
    /// new one started at `now`: what one line on the history screen can
    /// truthfully say.
    pub fn shortest(
        now: DateTime<Utc>,
        started: impl IntoIterator<Item = DateTime<Utc>>,
        twelve_month_from: DateTime<Utc>,
    ) -> Self {
        let earliest = started.into_iter().fold(now, DateTime::min);
        Self::of(earliest, twelve_month_from)
    }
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
        assert_eq!(
            kst(twelve_month_retention_from()),
            format!("{ASSISTANT_12_MONTH_RETENTION_FROM} 00:00")
        );
        // Owner decision 2026-12-09: the policy and the events at deploy + 7,
        // the 12-month period (an important change) 23 days later.
        assert_eq!(EFFECTIVE_DATE, BEHAVIOR_EVENTS_FROM);
        assert_eq!(EFFECTIVE_DATE, ASSISTANT_TRAINING_FROM);
        assert_eq!(
            twelve_month_retention_from() - behavior_events_from(),
            chrono::Duration::days(23)
        );
    }

    /// Migration 20261209950001's triggers start at the same instant, checked
    /// without a database (scripts/set-policy-dates.sh writes both).
    #[test]
    fn the_migration_starts_events_at_the_same_instant() {
        let migration = include_str!(
            "../../../infra/migrations/20261209950001_behavior_events_from_policy_date.sql"
        );
        let instant = behavior_events_from().format("'%Y-%m-%d %H:%M:%S+00'::timestamptz");
        assert_eq!(migration.matches("::timestamptz").count(), 2, "{migration}");
        assert!(migration.contains(&instant.to_string()), "{instant}");
    }

    #[test]
    fn the_12_month_period_starts_at_the_cutover() {
        let at = twelve_month_retention_from();
        let before = at - chrono::Duration::seconds(1);
        assert_eq!(
            ConversationRetention::of(before, at),
            ConversationRetention::Days(30)
        );
        assert_eq!(
            ConversationRetention::of(at, at),
            ConversationRetention::Months(12)
        );
        assert_eq!(
            ConversationRetention::shortest(at + chrono::Duration::days(3), [before], at),
            ConversationRetention::Days(30)
        );
        assert_eq!(
            ConversationRetention::shortest(at + chrono::Duration::days(3), [at], at),
            ConversationRetention::Months(12)
        );
    }

    #[test]
    fn expiry_follows_the_rule_of_the_start() {
        let at = twelve_month_retention_from();
        let old = ConversationRetention::of(at - chrono::Duration::days(1), at);
        assert_eq!(old.expires_at(at), at + chrono::Duration::days(30));
        let new = ConversationRetention::of(at, at);
        // The same calendar day a year on, at 00:00 KST.
        let day = NaiveDate::parse_from_str(ASSISTANT_12_MONTH_RETENTION_FROM, "%Y-%m-%d").unwrap();
        let next_year = day.checked_add_months(Months::new(12)).unwrap();
        assert_eq!(kst(new.expires_at(at)), format!("{next_year} 00:00"));
        assert_eq!(new.approx_days(), 366);
        assert_eq!(ConversationRetention::Months(1).approx_days(), 31);
    }
}
