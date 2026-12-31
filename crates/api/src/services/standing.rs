//! Where the catalogue's rows stand for one viewer: the one gate and the one
//! order of every surface that lists programmes (explore and its tabs, their
//! counts, the campus tab, a brand's offers). The recommendation list decides
//! the same rows by the same code ([`super::recommendations::places`]).
//!
//! - A list to browse, and every count beside it, leaves out the rows the
//!   viewer is known to be outside of by their own answer or age, and the
//!   rows a stored verdict demotes ([`Place::hidden`]). A search finds them.
//! - A row the viewer fails by age, region or another condition stays, last,
//!   with its status.
//! - A saved programme, an application, an alert and a detail page never
//!   read this: what a person keeps is not taken from them.

use axum::http::HeaderMap;
use mazimi_core::audience::{self, AudienceProfile};
use mazimi_core::models::{Place, UserProfile};
use mazimi_core::rule_engine::{self, RuleVerdict};
use mazimi_core::youth_fit;
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

use super::recommendation_cache::{self, Snapshot, FIRST_SNAPSHOT_WAIT};
use super::recommendations::{self, Placed};

/// What the request asks for in place of the saved answer: a picked filter
/// wins, for that attribute only.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Asked<'a> {
    /// A canonical region code.
    pub region: Option<&'a str>,
    pub district: Option<&'a str>,
    pub income_band: Option<&'a str>,
    pub enrollment: Option<&'a str>,
}

/// The viewer of a list and where each row stands for them.
#[derive(Default)]
pub(crate) struct Standing {
    /// The user of the bearer token; `None` for a guest.
    pub viewer: Option<Uuid>,
    /// The exemptions from the stored verdicts, for rows newer than the
    /// snapshot.
    pub gate: youth_fit::GateProfile,
    /// The saved region and district.
    pub home: Option<(String, String)>,
    /// `None`: not known (no snapshot yet), the stored verdicts alone
    /// decide.
    placed: Option<Arc<Placed>>,
    /// Without a snapshot: the rows the viewer's answers rule out.
    ruled_out: Vec<Uuid>,
}

impl Standing {
    /// The standing of the rows for whoever sends `headers`. A failed read
    /// serves the list of a guest rather than an error.
    pub(crate) async fn of(
        pool: &PgPool,
        secret: &crate::JwtSecret,
        headers: &HeaderMap,
        asked: Asked<'_>,
    ) -> Self {
        let viewer = crate::auth::bearer_user(headers, &secret.0);
        let profile = match viewer {
            Some(user) => {
                sqlx::query_as::<_, UserProfile>("SELECT * FROM user_profiles WHERE user_id = $1")
                    .bind(user)
                    .fetch_optional(pool)
                    .await
                    .unwrap_or_else(|_| {
                        tracing::warn!("viewer profile read failed; serving the guest list");
                        None
                    })
            }
            None => None,
        };
        let gate = profile.as_ref().map(gate_profile).unwrap_or_default();
        let home = profile
            .as_ref()
            .and_then(|p| p.region_code.clone().zip(p.city_code.clone()));
        // Without a snapshot a guest's list is right but for its order; a
        // viewer's would show what their answers rule out: it waits a little.
        let wait = viewer.map_or(Duration::ZERO, |_| FIRST_SNAPSHOT_WAIT);
        let placed = match recommendation_cache::at_hand(pool, wait).await {
            Some(snapshot) => Some(placed(pool, &snapshot, profile, gate, asked).await),
            None => {
                return Self {
                    viewer,
                    gate,
                    home,
                    placed: None,
                    ruled_out: match profile {
                        Some(profile) => ruled_out(pool, &answers(&profile)).await,
                        None => Vec::new(),
                    },
                }
            }
        };
        Self {
            viewer,
            gate,
            home,
            placed,
            ruled_out: Vec::new(),
        }
    }

    /// The rows whose place is `wanted`, which [`Place::General`] is not.
    pub(crate) fn rows(&self, wanted: impl Fn(Place) -> bool) -> Vec<Uuid> {
        let ruled_out = if wanted(Place::Outside) {
            &self.ruled_out[..]
        } else {
            &[]
        };
        self.placed
            .iter()
            .flat_map(|placed| placed.rows(&wanted))
            .chain(ruled_out.iter().copied())
            .collect()
    }

    /// [`Placed::kept`].
    pub(crate) fn kept(&self) -> Vec<Uuid> {
        self.placed
            .as_ref()
            .map_or_else(Vec::new, |placed| placed.kept.clone())
    }

    /// The rows for nearly everybody and how closely they are mixed in, for a
    /// member who has any ([`Mix`]).
    pub(crate) fn mix(&self) -> Option<Mix> {
        let placed = self.placed.as_ref()?;
        (!placed.for_most.is_empty()).then(|| Mix::of(placed.for_most.clone(), placed.answers))
    }

    /// The place of every row that has one other than [`Place::General`].
    pub(crate) fn places(&self) -> std::collections::HashMap<Uuid, Place> {
        self.placed
            .iter()
            .flat_map(|placed| placed.places())
            .chain(self.ruled_out.iter().map(|id| (*id, Place::Outside)))
            .collect()
    }

    /// The rows a list to browse leaves out.
    pub(crate) fn hidden(&self) -> Vec<Uuid> {
        self.rows(Place::hidden)
    }
}

/// The rows for nearly everybody come closer together for a member who told
/// little: every other row, one in three, then one in five. `false`: one in
/// five for every member.
const MIX_BY_ANSWERS: bool = true;

/// How a list to browse mixes the rows for nearly everybody
/// ([`Place::ForMost`]) with the others: one comes after `first` others, then
/// one after every `every` of them.
pub(crate) struct Mix {
    pub rows: Vec<Uuid>,
    pub first: i64,
    pub every: i64,
}

impl Mix {
    pub(crate) fn of(rows: Vec<Uuid>, answers: usize) -> Self {
        let every = match answers {
            0..=2 if MIX_BY_ANSWERS => 1,
            3..=4 if MIX_BY_ANSWERS => 2,
            _ => 4,
        };
        Self {
            rows,
            first: every.min(2),
            every,
        }
    }

    /// How many other rows stand before the lifted row number `n` (from 0).
    pub(crate) fn after(&self, n: i64) -> i64 {
        self.first + n * self.every
    }
}

/// The places of the viewer: the full list's decisions for a profile that
/// has what the list needs, else what the single answers say.
async fn placed(
    pool: &PgPool,
    snapshot: &Snapshot,
    profile: Option<UserProfile>,
    gate: youth_fit::GateProfile,
    asked: Asked<'_>,
) -> Arc<Placed> {
    let answers = profile.as_ref().map(answers).unwrap_or_default();
    if let Some(mut input) = profile.and_then(super::benefit_assistant::bundles::profile_input) {
        if let Some(region) = asked.region {
            if input.region_code != region {
                input.city_code = None;
                input.region_code = region.to_owned();
            }
        }
        for (picked, answer) in [
            (asked.district, &mut input.city_code),
            (asked.income_band, &mut input.income_median_band),
            (asked.enrollment, &mut input.enrollment_status),
        ] {
            if let Some(picked) = picked {
                *answer = Some(picked.to_owned());
            }
        }
        match recommendations::places(pool, snapshot, input).await {
            Ok(placed) => return placed,
            Err(_) => tracing::warn!("a saved profile gives no list; its answers alone gate it"),
        }
    }
    recommendations::places_by_answers(snapshot, &answers, gate, |cached| {
        if recommendations::closed_by_answer(cached, &answers) {
            Place::Outside
        } else if let Some(place) = recommendations::demoted_place(cached, gate) {
            place
        } else if recommendations::outside_group(cached, &answers) {
            Place::Fails
        } else if cached
            .audience
            .through_family(cached.row.facts(None).tier(), &answers)
        {
            Place::AnotherWay
        } else if reserved(cached, &answers) {
            Place::Open
        } else {
            Place::General
        }
    })
}

/// The rows the viewer's own answers rule out, read without a snapshot.
async fn ruled_out(pool: &PgPool, answers: &AudienceProfile) -> Vec<Uuid> {
    match recommendation_cache::rows_for_groups(pool).await {
        Ok(rows) => rows
            .iter()
            .filter(|row| recommendations::closed_by_answer(row, answers))
            .map(|row| row.row.program.id)
            .collect(),
        Err(error) => {
            tracing::warn!(%error, "no snapshot and no rows; the stored verdicts alone gate the list");
            Vec::new()
        }
    }
}

/// Whether a row is for a group the viewer has not said they are in.
fn reserved(cached: &recommendation_cache::SnapshotRow, answers: &AudienceProfile) -> bool {
    audience::membership(&cached.audience, cached.row.facts(None).tier(), answers)
        .checks()
        .iter()
        .any(|check| check.status == RuleVerdict::Unknown)
}

/// The profile facts that exempt a stored verdict, as the recommendation
/// gate reads them.
fn gate_profile(profile: &UserProfile) -> youth_fit::GateProfile {
    youth_fit::GateProfile {
        self_employed: self_employed(profile),
        has_disability: profile.has_disability,
        veteran_family: profile.veteran_family,
        age: profile
            .birth_year
            .map(|year| mazimi_core::seoul_year(chrono::Utc::now()) - year),
        household_size: profile.household_size,
        children_count: profile.children_count,
    }
}

fn self_employed(profile: &UserProfile) -> bool {
    profile
        .employment_status
        .as_deref()
        .and_then(mazimi_core::canonical_employment_status)
        == Some("self_employed")
}

/// The answers about groups of a profile that may lack the birth year or
/// the region a list needs.
fn answers(profile: &UserProfile) -> AudienceProfile {
    let ages = profile.birth_year.map(|year| {
        let today = mazimi_core::seoul_date(chrono::Utc::now());
        rule_engine::ages(year, profile.birth_date, &rule_engine::AgeBasis::on(today))
    });
    AudienceProfile {
        age: ages.map(|(_, oldest)| oldest),
        youngest_age: ages.map(|(youngest, _)| youngest),
        has_disability: profile.has_disability,
        veteran_family: profile.veteran_family,
        multicultural_family: profile.is_multicultural_family,
        self_employed: self_employed(profile),
        military_status: mazimi_core::models::MILITARY_STATUSES
            .iter()
            .copied()
            .find(|status| profile.military_status.as_deref() == Some(*status)),
        holdings: Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2d9213dc: before the first snapshot its title alone rules the row out
    /// for who answered "none"; no answer, or a title about no group, rules
    /// nothing out.
    #[tokio::test]
    async fn answers_rule_rows_out_without_a_snapshot() {
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let pool = PgPool::connect(&url).await.unwrap();
        let mut ids = Vec::new();
        for title in ["제대군인 주택우선공급", "주거비 지원"] {
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,raw_payload)
                 VALUES('policy','gov_benefits',gen_random_uuid()::text,$1,'active',true,$2) RETURNING id",
            )
            .bind(title)
            .bind(serde_json::json!({"지원대상": title, "사용자구분": "개인"}))
            .fetch_one(&pool)
            .await
            .unwrap();
            ids.push(id);
        }
        let none = AudienceProfile {
            military_status: Some("none"),
            ..Default::default()
        };
        let answered = ruled_out(&pool, &none).await;
        let silent = ruled_out(&pool, &AudienceProfile::default()).await;
        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(&ids)
            .execute(&pool)
            .await
            .unwrap();
        assert!(answered.contains(&ids[0]) && !answered.contains(&ids[1]));
        assert!(!silent.contains(&ids[0]));
    }
}
