//! `/api/v1/my/ai-training-consent`: the account's AI 비서 대화 학습 동의
//! (migration 20261209900001). Opt-in, default not consented. user_id comes
//! from the token only. The server decides whether the app asks (`ask`), so
//! the three-month deferral and version re-ask use the server clock. Nothing
//! is asked, recorded or used before the policy that discloses the training
//! takes effect ([`crate::PolicyDates::assistant_training_from`]).
use axum::{extract::State, http::StatusCode, Json};
use chrono::{DateTime, Months, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth::AuthUser;
use crate::errors::internal_error;
use crate::AppState;

type Error = (StatusCode, Json<Value>);

/// A deferral (나중에 결정하기, closing the popup) is asked again on the
/// first assistant entry this long after it.
const DEFER_MONTHS: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Status {
    Granted,
    Denied,
    Deferred,
    Withdrawn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Source {
    Popup,
    Settings,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Consent {
    pub status: Status,
    pub text_version: i32,
    pub decided_at: DateTime<Utc>,
    pub deferred_at: Option<DateTime<Utc>>,
}

/// Whether the app asks on this assistant entry. Before `from`: never.
/// Undecided: yes. Deferred: once three months have passed. Granted on an
/// older text version: yes (the purpose or scope changed). Granted now,
/// denied, withdrawn: never.
pub fn should_ask(
    consent: Option<&Consent>,
    now: DateTime<Utc>,
    from: DateTime<Utc>,
    current_version: i32,
) -> bool {
    if now < from {
        return false;
    }
    let Some(consent) = consent else { return true };
    match consent.status {
        Status::Granted => consent.text_version < current_version,
        Status::Denied | Status::Withdrawn => false,
        Status::Deferred => consent
            .deferred_at
            .and_then(|at| at.checked_add_months(Months::new(DEFER_MONTHS)))
            .is_none_or(|due| now >= due),
    }
}

/// Whether new conversations are used for training (the settings toggle):
/// a current grant, from `from` on.
fn training(
    consent: Option<&Consent>,
    now: DateTime<Utc>,
    from: DateTime<Utc>,
    current_version: i32,
) -> bool {
    now >= from
        && consent.is_some_and(|c| c.status == Status::Granted && c.text_version >= current_version)
}

fn view(consent: Option<&Consent>, from: DateTime<Utc>, current_version: i32) -> Value {
    let now = Utc::now();
    json!({
        "status": consent.map(|c| c.status),
        "version": consent.map(|c| c.text_version),
        "decided_at": consent.map(|c| c.decided_at),
        "current_version": current_version,
        // The settings toggle can be used.
        "available": now >= from,
        "training": training(consent, now, from, current_version),
        "ask": should_ask(consent, now, from, current_version),
    })
}

const SELECT: &str = "SELECT status, text_version, decided_at, deferred_at
     FROM assistant_training_consents WHERE user_id = $1";

async fn current_version(executor: impl sqlx::PgExecutor<'_>) -> Result<i32, Error> {
    sqlx::query_scalar("SELECT assistant_training_consent_version()")
        .fetch_one(executor)
        .await
        .map_err(internal_error)
}

/// GET: the account's state and whether to ask on this entry.
pub async fn get(user: AuthUser, State(app): State<AppState>) -> Result<Json<Value>, Error> {
    let version = current_version(&app.pool).await?;
    let consent = sqlx::query_as::<_, Consent>(SELECT)
        .bind(user.id)
        .fetch_optional(&app.pool)
        .await
        .map_err(internal_error)?;
    Ok(Json(view(
        consent.as_ref(),
        app.policy_dates.assistant_training_from,
        version,
    )))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub status: Status,
    /// The consent text version the app showed.
    pub version: i32,
    pub source: Source,
}

/// PUT: record a choice. `withdrawn` needs a current grant. Granting again on
/// the same version keeps the original grant time and writes no history. A
/// deferral over a denial, a withdrawal or a current grant changes nothing.
/// The answer is always the stored state.
pub async fn put(
    user: AuthUser,
    State(app): State<AppState>,
    Json(input): Json<Decision>,
) -> Result<Json<Value>, Error> {
    let from = app.policy_dates.assistant_training_from;
    if Utc::now() < from {
        return Err((StatusCode::CONFLICT, Json(json!({"error": "not_started"}))));
    }
    let mut tx = app.pool.begin().await.map_err(internal_error)?;
    let version = current_version(&mut *tx).await?;
    if !(1..=version).contains(&input.version) {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"error": "invalid_version"})),
        ));
    }
    let existing = sqlx::query_as::<_, Consent>(&format!("{SELECT} FOR UPDATE"))
        .bind(user.id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(internal_error)?;
    if input.status == Status::Withdrawn
        && existing.as_ref().map(|c| c.status) != Some(Status::Granted)
    {
        return Err((StatusCode::CONFLICT, Json(json!({"error": "not_granted"}))));
    }
    let consent = sqlx::query_as::<_, Consent>(
        "INSERT INTO assistant_training_consents
             (user_id, status, text_version, source, decided_at, granted_at, deferred_at)
         VALUES ($1, $2, $3, $4, now(),
                 CASE WHEN $2 = 'granted' THEN now() END,
                 CASE WHEN $2 = 'deferred' THEN now() END)
         ON CONFLICT (user_id) DO UPDATE SET
             status = EXCLUDED.status, text_version = EXCLUDED.text_version,
             source = EXCLUDED.source, decided_at = EXCLUDED.decided_at,
             granted_at = EXCLUDED.granted_at, deferred_at = EXCLUDED.deferred_at
         -- Granting again on the same version changes nothing. 나중에 결정하기
         -- (or closing) only counts while nothing firmer was chosen: undecided
         -- (the INSERT), already deferred, or granted on an older text. A
         -- withdrawal needs a grant. Checked here, against the row the upsert
         -- locks, so a concurrent first choice cannot be overwritten.
         WHERE CASE EXCLUDED.status
             WHEN 'granted' THEN NOT (assistant_training_consents.status = 'granted'
                                      AND assistant_training_consents.text_version = EXCLUDED.text_version)
             WHEN 'deferred' THEN assistant_training_consents.status = 'deferred'
                                  OR (assistant_training_consents.status = 'granted'
                                      AND assistant_training_consents.text_version < $5)
             WHEN 'withdrawn' THEN assistant_training_consents.status = 'granted'
             ELSE true
         END
         RETURNING status, text_version, decided_at, deferred_at",
    )
    .bind(user.id)
    .bind(input.status)
    .bind(input.version)
    .bind(input.source)
    .bind(version)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal_error)?;
    // Nothing changed: the row as it stands now, which a concurrent first
    // choice may have written after the read above.
    let consent = match consent {
        Some(consent) => Some(consent),
        None => sqlx::query_as::<_, Consent>(SELECT)
            .bind(user.id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(internal_error)?,
    };
    tx.commit().await.map_err(internal_error)?;
    Ok(Json(view(consent.as_ref(), from, version)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(y, m, d, h, min, s).unwrap()
    }

    const START: DateTime<Utc> = DateTime::<Utc>::MIN_UTC;

    fn consent(status: Status, text_version: i32, deferred_at: Option<DateTime<Utc>>) -> Consent {
        Consent {
            status,
            text_version,
            decided_at: at(2026, 12, 9, 0, 0, 0),
            deferred_at,
        }
    }

    #[test]
    fn undecided_is_asked() {
        assert!(should_ask(None, at(2026, 12, 9, 0, 0, 0), START, 1));
    }

    #[test]
    fn granted_denied_and_withdrawn_are_never_asked_on_the_current_version() {
        let now = at(2030, 1, 1, 0, 0, 0);
        for status in [Status::Granted, Status::Denied, Status::Withdrawn] {
            assert!(
                !should_ask(Some(&consent(status, 1, None)), now, START, 1),
                "{status:?}"
            );
        }
    }

    #[test]
    fn a_deferral_is_asked_again_from_three_calendar_months_later() {
        let deferred = consent(Status::Deferred, 1, Some(at(2026, 12, 9, 10, 0, 0)));
        assert!(!should_ask(
            Some(&deferred),
            at(2026, 12, 9, 10, 0, 1),
            START,
            1
        ));
        assert!(!should_ask(
            Some(&deferred),
            at(2027, 3, 9, 9, 59, 59),
            START,
            1
        ));
        assert!(should_ask(
            Some(&deferred),
            at(2027, 3, 9, 10, 0, 0),
            START,
            1
        ));
        assert!(should_ask(
            Some(&deferred),
            at(2027, 6, 1, 0, 0, 0),
            START,
            1
        ));
        // Month ends clamp: 11-30 + 3 months is 02-28.
        let month_end = consent(Status::Deferred, 1, Some(at(2026, 11, 30, 0, 0, 0)));
        assert!(!should_ask(
            Some(&month_end),
            at(2027, 2, 27, 23, 59, 59),
            START,
            1
        ));
        assert!(should_ask(
            Some(&month_end),
            at(2027, 2, 28, 0, 0, 0),
            START,
            1
        ));
    }

    #[test]
    fn a_new_text_version_asks_again_only_who_had_granted() {
        let now = at(2027, 1, 1, 0, 0, 0);
        assert!(should_ask(
            Some(&consent(Status::Granted, 1, None)),
            now,
            START,
            2
        ));
        assert!(!should_ask(
            Some(&consent(Status::Granted, 2, None)),
            now,
            START,
            2
        ));
        assert!(!should_ask(
            Some(&consent(Status::Denied, 1, None)),
            now,
            START,
            2
        ));
        assert!(!should_ask(
            Some(&consent(Status::Withdrawn, 1, None)),
            now,
            START,
            2
        ));
        assert!(!training(
            Some(&consent(Status::Granted, 1, None)),
            START,
            START,
            2
        ));
        assert!(training(
            Some(&consent(Status::Granted, 2, None)),
            START,
            START,
            2
        ));
    }

    #[test]
    fn only_a_current_grant_trains() {
        assert!(!training(None, START, START, 1));
        for status in [Status::Denied, Status::Deferred, Status::Withdrawn] {
            assert!(
                !training(Some(&consent(status, 1, None)), START, START, 1),
                "{status:?}"
            );
        }
    }

    #[test]
    fn nothing_is_asked_or_used_before_the_policy_takes_effect() {
        let from = at(2026, 12, 16, 15, 0, 0);
        let before = from - chrono::Duration::seconds(1);
        let granted = consent(Status::Granted, 1, None);
        assert!(!should_ask(None, before, from, 1));
        assert!(should_ask(None, from, from, 1));
        assert!(!training(Some(&granted), before, from, 1));
        assert!(training(Some(&granted), from, from, 1));
    }
}
