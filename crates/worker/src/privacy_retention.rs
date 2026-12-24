//! Retention of records the privacy policy gives a fixed period.
//!
//! - `expo_push_tickets`: push send results, 30 days after the send. The
//!   receipt check waits on a pending ticket for 48 hours, then marks it
//!   unconfirmed, so a row this old is never read again. A deleted account's
//!   tickets go with the account (foreign key ON DELETE CASCADE).
//! - `admin_access_logs`: admin API access log, one year
//!   (개인정보의 안전성 확보조치 기준 제8조). Only rows past the year go.
//! - `behavior_events`: a member's raw app events, 36 months after the event
//!   (rolling). A deleted account's events go with its pseudonym (ON DELETE
//!   CASCADE). Daily counts (`behavior_daily_counts`) stay.
//! - `benefit_survey_participation`: 36 months from first display, including
//!   completions. Removing the pseudonym cascades to participation.
//! - `behavior_anonymous_receipts`: ids of counted non-member events, 8 days
//!   (the app retries an event for at most 7).
//! - `account_deletions`: account numbers of deleted accounts, 10 days. A
//!   backup lives at most 8, so no backup of the account is left by then.
//! - `users` that never agreed to the required terms: an account a social
//!   login made, whose consent sheet was left without agreeing, 7 days after
//!   sign-up (방침 제4조). The app deletes a new account at once when it
//!   leaves the sheet; this catches an app closed on the sheet or a failed
//!   deletion. See [`delete_unconsented_accounts`].

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

pub const PUSH_TICKET_RETENTION_DAYS: i32 = 30;
pub const BEHAVIOR_EVENT_RETENTION_MONTHS: i32 = 36;
pub const ANONYMOUS_RECEIPT_RETENTION_DAYS: i32 = 8;
pub const UNCONSENTED_ACCOUNT_DAYS: i32 = 7;
pub const ACCOUNT_DELETION_NOTE_DAYS: i32 = 10;

/// The migration that added `terms_consents`. Members who joined before it
/// was applied have no row either and are never deleted for that.
const TERMS_CONSENTS_MIGRATION: i64 = 20261211000001;

/// An account that never agreed: no `terms_consents` row for any version, no
/// birth year (onboarding never finished, `profile_complete` of `/auth/me`),
/// made after the cutoff ($1) and more than $2 days ago.
const NEVER_AGREED: &str = "NOT EXISTS (SELECT 1 FROM terms_consents c WHERE c.user_id = u.id) \
     AND NOT EXISTS (SELECT 1 FROM user_profiles p WHERE p.user_id = u.id AND p.birth_year IS NOT NULL) \
     AND u.created_at > $1 AND u.created_at < now() - make_interval(days => $2)";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct RetentionSummary {
    pub push_tickets_deleted: u64,
    pub admin_access_logs_deleted: u64,
    pub behavior_events_deleted: u64,
    pub anonymous_receipts_deleted: u64,
    pub unconsented_accounts_deleted: u64,
}

pub async fn run(pool: &PgPool) -> Result<RetentionSummary> {
    let push_tickets_deleted = sqlx::query(
        "DELETE FROM expo_push_tickets WHERE created_at < now() - make_interval(days => $1)",
    )
    .bind(PUSH_TICKET_RETENTION_DAYS)
    .execute(pool)
    .await
    .context("push ticket retention failed")?
    .rows_affected();
    let admin_access_logs_deleted =
        sqlx::query("DELETE FROM admin_access_logs WHERE accessed_at < now() - interval '1 year'")
            .execute(pool)
            .await
            .context("admin access log retention failed")?
            .rows_affected();
    let behavior_events_deleted = sqlx::query(
        "DELETE FROM behavior_events WHERE occurred_at < now() - make_interval(months => $1)",
    )
    .bind(BEHAVIOR_EVENT_RETENTION_MONTHS)
    .execute(pool)
    .await
    .context("behavior event retention failed")?
    .rows_affected();
    sqlx::query(
        "DELETE FROM benefit_survey_participation WHERE first_seen < now() - make_interval(months => $1)",
    )
    .bind(BEHAVIOR_EVENT_RETENTION_MONTHS)
    .execute(pool)
    .await
    .context("survey retention failed")?;
    let anonymous_receipts_deleted = sqlx::query(
        "DELETE FROM behavior_anonymous_receipts \
         WHERE received_at < now() - make_interval(days => $1)",
    )
    .bind(ANONYMOUS_RECEIPT_RETENTION_DAYS)
    .execute(pool)
    .await
    .context("anonymous event receipt retention failed")?
    .rows_affected();
    sqlx::query(
        "DELETE FROM account_deletions WHERE deleted_at < now() - make_interval(days => $1)",
    )
    .bind(ACCOUNT_DELETION_NOTE_DAYS)
    .execute(pool)
    .await
    .context("account deletion note retention failed")?;
    let unconsented_accounts_deleted = match terms_consent_cutoff(pool).await? {
        Some(cutoff) => delete_unconsented_accounts(pool, cutoff).await?,
        None => {
            tracing::warn!(
                migration = TERMS_CONSENTS_MIGRATION,
                "terms_consents migration not in the ledger; no unconsented account deleted"
            );
            0
        }
    };
    Ok(RetentionSummary {
        push_tickets_deleted,
        admin_access_logs_deleted,
        behavior_events_deleted,
        anonymous_receipts_deleted,
        unconsented_accounts_deleted,
    })
}

/// When this database got `terms_consents`: the `installed_on` of its
/// migration in SQLx's ledger, written once by `api-migrate` at the deploy
/// that started recording agreements. No ledger row: nothing is deleted.
/// A database rebuilt from a backup gets no ledger rows from it
/// (scripts/backup.sh), so its migrations are installed again at the
/// restore: the cutoff can only move later, never before a member who
/// joined without the table.
pub async fn terms_consent_cutoff(pool: &PgPool) -> Result<Option<DateTime<Utc>>> {
    sqlx::query_scalar("SELECT installed_on FROM _sqlx_migrations WHERE version = $1 AND success")
        .bind(TERMS_CONSENTS_MIGRATION)
        .fetch_optional(pool)
        .await
        .context("terms consent cutoff read failed")
}

/// Deletes the accounts made after `cutoff` that never agreed
/// ([`NEVER_AGREED`]) with 회원 탈퇴's deletion. Each account is locked and
/// looked at again first, so an agreement saved meanwhile keeps it.
pub async fn delete_unconsented_accounts(pool: &PgPool, cutoff: DateTime<Utc>) -> Result<u64> {
    let candidates: Vec<Uuid> =
        sqlx::query_scalar(&format!("SELECT u.id FROM users u WHERE {NEVER_AGREED}"))
            .bind(cutoff)
            .bind(UNCONSENTED_ACCOUNT_DAYS)
            .fetch_all(pool)
            .await
            .context("unconsented account lookup failed")?;
    let keep_numbers = mazimi_core::accounts::withdrawal_numbers_enabled();
    let mut deleted = 0;
    for id in candidates {
        let mut tx = pool.begin().await?;
        sqlx::query("SELECT 1 FROM users WHERE id = $1 FOR UPDATE")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let never_agreed: bool = sqlx::query_scalar(&format!(
            "SELECT EXISTS (SELECT 1 FROM users u WHERE u.id = $3 AND {NEVER_AGREED})"
        ))
        .bind(cutoff)
        .bind(UNCONSENTED_ACCOUNT_DAYS)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if never_agreed && mazimi_core::accounts::delete_account(&mut *tx, id, keep_numbers).await?
        {
            deleted += 1;
        }
        tx.commit()
            .await
            .context("unconsented account deletion failed")?;
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    async fn pool() -> PgPool {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .expect("isolated test database is required")
    }

    #[tokio::test]
    async fn deletes_only_rows_past_their_period() {
        let pool = pool().await;
        let tag = Uuid::new_v4().to_string();
        for (suffix, age, status) in [
            ("old-ok", "31 days", "ok"),
            ("old-pending", "31 days", "pending"),
            ("recent-ok", "29 days", "ok"),
            ("recent-pending", "1 hour", "pending"),
        ] {
            sqlx::query(
                "INSERT INTO expo_push_tickets (ticket_id, expo_token, status, created_at)
                 VALUES ($1, 'ExponentPushToken[test]', $2, now() - $3::interval)",
            )
            .bind(format!("{tag}-{suffix}"))
            .bind(status)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }
        let admin = Uuid::new_v4();
        for age in ["366 days", "364 days"] {
            sqlx::query(
                "INSERT INTO admin_access_logs (admin_id, method, path, status, accessed_at)
                 VALUES ($1, 'GET', '/api/v1/admin/stats', 200, now() - $2::interval)",
            )
            .bind(admin)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }

        let (old_note, kept_note) = (Uuid::new_v4(), Uuid::new_v4());
        for (id, age) in [(old_note, "10 days 1 hour"), (kept_note, "9 days")] {
            sqlx::query("INSERT INTO account_deletions VALUES ($1, now() - $2::interval)")
                .bind(id)
                .bind(age)
                .execute(&pool)
                .await
                .unwrap();
        }

        let summary = run(&pool).await.unwrap();
        let notes: Vec<Uuid> = sqlx::query_scalar(
            "DELETE FROM account_deletions WHERE user_id = ANY($1) RETURNING user_id",
        )
        .bind(vec![old_note, kept_note])
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(notes, [kept_note]);
        assert!(summary.push_tickets_deleted >= 2, "{summary:?}");
        assert!(summary.admin_access_logs_deleted >= 1, "{summary:?}");

        let tickets: Vec<String> = sqlx::query_scalar(
            "SELECT ticket_id FROM expo_push_tickets WHERE ticket_id LIKE $1 ORDER BY ticket_id",
        )
        .bind(format!("{tag}-%"))
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            tickets,
            [format!("{tag}-recent-ok"), format!("{tag}-recent-pending")]
        );

        let kept: i64 =
            sqlx::query_scalar("SELECT count(*) FROM admin_access_logs WHERE admin_id=$1")
                .bind(admin)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(kept, 1, "a log younger than a year stays");

        sqlx::query("DELETE FROM expo_push_tickets WHERE ticket_id LIKE $1")
            .bind(format!("{tag}-%"))
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM admin_access_logs WHERE admin_id=$1")
            .bind(admin)
            .execute(&pool)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn behavior_events_go_after_36_months_and_receipts_after_8_days() {
        let pool = pool().await;
        let user: Uuid = sqlx::query_scalar(
            "INSERT INTO users (auth_provider, auth_provider_id) VALUES ('test', $1) RETURNING id",
        )
        .bind(Uuid::new_v4().to_string())
        .fetch_one(&pool)
        .await
        .unwrap();
        // Made directly: before the policy's 시행일 the signup trigger records
        // nothing (migration 20261209950001).
        let pseudo: Uuid = sqlx::query_scalar("SELECT behavior_pseudo_id($1)")
            .bind(user)
            .fetch_one(&pool)
            .await
            .unwrap();
        let old = Uuid::new_v4();
        let kept = Uuid::new_v4();
        for (id, age) in [(old, "36 months 1 day"), (kept, "35 months 28 days")] {
            sqlx::query(
                "INSERT INTO behavior_events (event_id, pseudo_id, event_type, occurred_at)
                 VALUES ($1, $2, 'app_open', now() - $3::interval)",
            )
            .bind(id)
            .bind(pseudo)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }
        // Reuse the event ids as survey ids to check the same rolling boundary.
        for (id, age) in [(old, "36 months 1 day"), (kept, "36 months -1 day")] {
            sqlx::query(
                "WITH created AS (
                   INSERT INTO benefit_surveys (id,family_id,version,surface,starts,ends,payload)
                   VALUES ($1,$1,1,'home',current_date,current_date,'{}') RETURNING id
                 )
                 INSERT INTO benefit_survey_participation (survey_id,pseudo_id,first_seen)
                 SELECT id, $2, now() - $3::interval FROM created",
            )
            .bind(id)
            .bind(pseudo)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }
        let (old_receipt, kept_receipt) = (Uuid::new_v4(), Uuid::new_v4());
        for (id, age) in [(old_receipt, "8 days 1 hour"), (kept_receipt, "7 days")] {
            sqlx::query(
                "INSERT INTO behavior_anonymous_receipts (event_id, received_at)
                 VALUES ($1, now() - $2::interval)",
            )
            .bind(id)
            .bind(age)
            .execute(&pool)
            .await
            .unwrap();
        }

        let summary = run(&pool).await.unwrap();
        assert!(summary.behavior_events_deleted >= 1, "{summary:?}");
        assert!(summary.anonymous_receipts_deleted >= 1, "{summary:?}");

        let left: Vec<Uuid> = sqlx::query_scalar(
            "SELECT event_id FROM behavior_events WHERE event_id = ANY($1) ORDER BY event_id",
        )
        .bind(vec![old, kept])
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(left, vec![kept], "only the event past 36 months goes");
        let receipts: Vec<Uuid> = sqlx::query_scalar(
            "SELECT event_id FROM behavior_anonymous_receipts WHERE event_id = ANY($1)",
        )
        .bind(vec![old_receipt, kept_receipt])
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(receipts, vec![kept_receipt]);

        let surveys = "SELECT survey_id FROM benefit_survey_participation WHERE pseudo_id=$1";
        assert_eq!(
            sqlx::query_scalar::<_, Uuid>(surveys)
                .bind(pseudo)
                .fetch_all(&pool)
                .await
                .unwrap(),
            vec![kept]
        );

        // Account deletion takes the pseudonym and every raw event with it.
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        let rows: i64 =
            sqlx::query_scalar("SELECT count(*) FROM behavior_events WHERE pseudo_id=$1")
                .bind(pseudo)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(rows, 0);
        assert!(sqlx::query_scalar::<_, Uuid>(surveys)
            .bind(pseudo)
            .fetch_all(&pool)
            .await
            .unwrap()
            .is_empty());
        let campaigns = sqlx::query("DELETE FROM benefit_surveys WHERE id = ANY($1)")
            .bind(vec![old, kept])
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(campaigns.rows_affected(), 2);
        sqlx::query("DELETE FROM behavior_anonymous_receipts WHERE event_id=$1")
            .bind(kept_receipt)
            .execute(&pool)
            .await
            .unwrap();
    }

    async fn account_made(pool: &PgPool, ago: &str) -> Uuid {
        sqlx::query_scalar(
            "INSERT INTO users (auth_provider, auth_provider_id, created_at) \
             VALUES ('test', $1, now() - $2::interval) RETURNING id",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(ago)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn new_accounts_that_never_agreed_go_after_7_days_and_no_one_else() {
        let pool = pool().await;
        assert!(
            terms_consent_cutoff(&pool).await.unwrap().is_some(),
            "the terms_consents migration is in the ledger"
        );
        // A deploy 30 days ago, so accounts on both sides of it can be made.
        let cutoff: DateTime<Utc> = sqlx::query_scalar("SELECT now() - interval '30 days'")
            .fetch_one(&pool)
            .await
            .unwrap();

        // Social login keeps the nickname; the consent sheet was left.
        let never_agreed = account_made(&pool, "8 days").await;
        sqlx::query("INSERT INTO user_profiles (user_id, nickname) VALUES ($1, '익명')")
            .bind(never_agreed)
            .execute(&pool)
            .await
            .unwrap();
        let before_deploy = account_made(&pool, "31 days").await;
        let agreed = account_made(&pool, "8 days").await;
        sqlx::query(
            "INSERT INTO terms_consents (user_id, terms_version, privacy_version, over_14) \
             VALUES ($1, '2026-12-08', '2026-12-08', true)",
        )
        .bind(agreed)
        .execute(&pool)
        .await
        .unwrap();
        let onboarded = account_made(&pool, "8 days").await;
        sqlx::query(
            "INSERT INTO user_profiles (user_id, nickname, birth_year) VALUES ($1, '마지미', 2001)",
        )
        .bind(onboarded)
        .execute(&pool)
        .await
        .unwrap();
        let recent = account_made(&pool, "6 days").await;
        let all = vec![never_agreed, before_deploy, agreed, onboarded, recent];

        delete_unconsented_accounts(&pool, cutoff).await.unwrap();

        let mut left: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE id = ANY($1)")
            .bind(&all)
            .fetch_all(&pool)
            .await
            .unwrap();
        left.sort();
        let mut kept = vec![before_deploy, agreed, onboarded, recent];
        kept.sort();
        assert_eq!(left, kept, "only the new account that never agreed goes");
        let profiles: i64 =
            sqlx::query_scalar("SELECT count(*) FROM user_profiles WHERE user_id=$1")
                .bind(never_agreed)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(profiles, 0, "the profile goes with the account");

        sqlx::query("DELETE FROM users WHERE id = ANY($1)")
            .bind(&all)
            .execute(&pool)
            .await
            .unwrap();
    }
}
