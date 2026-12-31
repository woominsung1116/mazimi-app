use axum::{http::StatusCode, Json};
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::PgPool;
use std::collections::{BTreeSet, HashMap, HashSet};
use uuid::Uuid;

use super::recommendation_cache::{ResultCache, ResultKey};
use mazimi_core::applicant_review::{ReviewEffect, INDIRECT_NOTE};
use mazimi_core::audience::{self, AudienceExclusion, AudienceProfile, AudienceText, Persona};
use mazimi_core::benefit_signal::Kind;
use mazimi_core::condition_review::overrides::{self, CodeColumns, CodeOverride};
use mazimi_core::condition_review::{self, Assessment, ServeFacts};
use mazimi_core::eligibility_text;
use mazimi_core::models::{
    ConditionCounts, ConditionStatus, EligibilityRule, ExclusionReason, FilterSummary, Place,
    ProfileInput, Program, RecommendScope, RecommendationItem, RecommendationResult, UserProfile,
    UNVERIFIED_CONDITIONS_LABEL,
};
use mazimi_core::rule_engine::{self, RankSignals, RuleEvalResult, RuleVerdict};
use mazimi_core::structural::{self, CheckKind, DistrictMatch, StructuralProfile};
use mazimi_core::youth_fit;

use super::condition_reviews::ReviewFacts;
use super::profile_validation::School;
use super::standing::Mix;

/// POST /api/v1/recommend/preview
/// Returns recommendations based on profile input without requiring login.
/// `limit`: serve the first N items ([`preview_page`]). `member`: the
/// signed-in user whose saved profile `input` is.
pub async fn preview(
    pool: &PgPool,
    input: ProfileInput,
    scope: RecommendScope,
    limit: Option<usize>,
    member: Option<Uuid>,
) -> Result<RecommendationResult, (StatusCode, Json<Value>)> {
    super::recommendation_cache::await_first(pool).await;
    let mut connection = pool
        .acquire()
        .await
        .map_err(crate::errors::internal_error)?;
    preview_page(&mut connection, input, scope, &[], &[], limit, member).await
}

pub(super) async fn preview_on(
    connection: &mut sqlx::PgConnection,
    member: Uuid,
    input: ProfileInput,
    scope: RecommendScope,
) -> Result<RecommendationResult, (StatusCode, Json<Value>)> {
    preview_with(connection, member, input, scope, &[], &[]).await
}

/// [`preview_on`] that also lists demoted rows of the `requested` youth_fit
/// targets (an assistant question that clearly asks for them), with the
/// profile fields the question `assumed` ([`evaluate_assumed`]).
pub(super) async fn preview_with(
    connection: &mut sqlx::PgConnection,
    member: Uuid,
    input: ProfileInput,
    scope: RecommendScope,
    requested: &[youth_fit::Target],
    assumed: &[&str],
) -> Result<RecommendationResult, (StatusCode, Json<Value>)> {
    preview_page(
        connection,
        input,
        scope,
        requested,
        assumed,
        None,
        Some(member),
    )
    .await
}

/// [`preview_with`] serving the first `limit` items of the list (all when
/// `None`). The totals, sums, counts and filter summary always describe
/// the whole list, so a page of four still says how many there are. A
/// `member`'s list is kept in the result cache (anonymous inputs are
/// anyone's, and must not be able to evict the members' lists) and shows, of
/// one programme's copies, the one they saved or applied to.
pub(crate) async fn preview_page(
    connection: &mut sqlx::PgConnection,
    input: ProfileInput,
    scope: RecommendScope,
    requested: &[youth_fit::Target],
    assumed: &[&str],
    limit: Option<usize>,
    member: Option<Uuid>,
) -> Result<RecommendationResult, (StatusCode, Json<Value>)> {
    let now = Utc::now();
    let (input, school) = prepare_input(&mut *connection, input).await?;
    let snapshot = super::recommendation_cache::snapshot(&mut *connection).await?;
    let evaluated = evaluated(
        &snapshot,
        &input,
        school.as_ref(),
        scope,
        requested,
        assumed,
        now,
        member.is_some(),
    );
    let section_enabled = evaluated.section_enabled;
    let used = match member {
        Some(user) => used_copies(&mut *connection, &snapshot, user)
            .await
            .map_err(crate::errors::internal_error)?,
        None => HashSet::new(),
    };
    // Rows closed or withdrawn since the snapshot was read are never served.
    let mut closed: HashSet<Uuid> = HashSet::new();
    let all = loop {
        let all = listed(&evaluated, &snapshot, &used, &closed);
        // One round over the page is the rule. Once a row is gone the whole
        // list is read, so a mass withdrawal does not take a round per page.
        let served = if closed.is_empty() { limit } else { None };
        let ids: Vec<Uuid> = all
            .iter()
            .take(served.unwrap_or(usize::MAX))
            .copied()
            .chain(largest_amount(&all))
            .map(|item| item.program_id)
            .collect();
        let gone = not_current(&mut *connection, &ids)
            .await
            .map_err(crate::errors::internal_error)?;
        if gone.is_empty() {
            break all;
        }
        closed.extend(gone);
        super::recommendation_cache::corrected();
    };

    let estimated_monthly: i64 = all
        .iter()
        .filter(|i| paid(i))
        .filter_map(|i| i.benefit_amount_monthly)
        .map(|v| v as i64)
        .sum();
    let estimated_semester: i64 = all
        .iter()
        .filter(|i| paid(i))
        .filter_map(|i| i.benefit_amount_semester)
        .map(|v| v as i64)
        .sum();
    let largest_amount_item = largest_amount(&all).cloned();
    let total = all.len();
    let verified_count = all.iter().filter(|item| item.verified).count();

    let mut items: Vec<RecommendationItem> = all
        .iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|item| (*item).clone())
        .collect();
    hydrate(&mut *connection, &snapshot, &mut items)
        .await
        .map_err(crate::errors::internal_error)?;

    Ok(RecommendationResult {
        total_available: total,
        estimated_monthly,
        estimated_semester,
        items,
        filter_summary: evaluated.filter_summary.clone(),
        scope,
        verified_count,
        verified_section_enabled: section_enabled,
        largest_amount_item,
    })
}

/// The served order: the items without `closed` rows and without the copies
/// another one stands for. The member's own copy (`used`) takes the place of
/// the best ranked one.
fn listed<'a>(
    evaluated: &'a Evaluated,
    snapshot: &super::recommendation_cache::Snapshot,
    used: &HashSet<Uuid>,
    closed: &HashSet<Uuid>,
) -> Vec<&'a RecommendationItem> {
    let open = |item: &&RecommendationItem| !closed.contains(&item.program_id);
    let mut own: HashMap<usize, &RecommendationItem> = HashMap::new();
    for item in evaluated.items.iter().filter(open) {
        if let Some(programme) = snapshot
            .copies
            .get(&item.program_id)
            .filter(|_| used.contains(&item.program_id))
        {
            own.entry(*programme).or_insert(item);
        }
    }
    evaluated
        .items
        .iter()
        .filter(open)
        .filter(|item| !evaluated.copies.contains(&item.program_id))
        .map(|item| {
            snapshot
                .copies
                .get(&item.program_id)
                .and_then(|programme| own.get(programme).copied())
                .unwrap_or(item)
        })
        .collect()
}

/// A corporate offer's amounts are no support money (pays_support). The
/// sums add only "조건 확인됨" rows: a total over rows left 확인 필요 would
/// claim money the user may not get (audit L8, FACT-20261007-002).
fn paid(item: &RecommendationItem) -> bool {
    mazimi_core::pays_support(&item.program_type) && evidence_level(item) == EvidenceLevel::Verified
}

/// The largest stated amount the sums count, served whatever the limit
/// (the home hero shows it next to a page of four).
fn largest_amount<'a>(all: &[&'a RecommendationItem]) -> Option<&'a RecommendationItem> {
    let yearly = |i: &RecommendationItem| {
        (i.benefit_amount_monthly.unwrap_or(0) as i64 * 12)
            .max(i.benefit_amount_semester.unwrap_or(0) as i64 * 2)
    };
    all.iter()
        .copied()
        .filter(|i| paid(i) && yearly(i) > 0)
        .max_by_key(|i| yearly(i))
}

/// Which of `ids` are not in `current_programs` now.
async fn not_current(connection: &mut sqlx::PgConnection, ids: &[Uuid]) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar(
        "SELECT listed.id FROM unnest($1::uuid[]) AS listed(id) \
          WHERE NOT EXISTS (SELECT 1 FROM current_programs WHERE current_programs.id = listed.id)",
    )
    .bind(ids)
    .fetch_all(connection)
    .await
}

/// The rows of `snapshot` another source also publishes that `user` saved,
/// tracks, prepares or has an alert on.
async fn used_copies(
    connection: &mut sqlx::PgConnection,
    snapshot: &super::recommendation_cache::Snapshot,
    user: Uuid,
) -> sqlx::Result<HashSet<Uuid>> {
    let copies: Vec<Uuid> = snapshot.copies.keys().copied().collect();
    if copies.is_empty() {
        return Ok(HashSet::new());
    }
    let used: Vec<Uuid> = sqlx::query_scalar(
        "SELECT program_id FROM user_bookmarks WHERE user_id = $1 AND program_id = ANY($2)
         UNION SELECT program_id FROM user_program_states
           WHERE user_id = $1 AND program_id = ANY($2)
         UNION SELECT program_id FROM application_preparations
           WHERE user_id = $1 AND program_id = ANY($2)
         UNION SELECT program_id FROM application_journeys
           WHERE user_id = $1 AND program_id = ANY($2)
         UNION SELECT program_id FROM alert_subscriptions
           WHERE user_id = $1 AND program_id = ANY($2) AND enabled",
    )
    .bind(user)
    .bind(&copies)
    .fetch_all(connection)
    .await?;
    Ok(used.into_iter().collect())
}

/// The card status of each of `ids` for `input`, as the full ("전체 혜택")
/// list decides them: a listed row's [`ConditionCounts::status`], a row
/// hidden by a condition the profile contradicts `failed`, any other row
/// (closed, not yet open, unreadable, hidden for a reason that is no
/// condition) `none` (audit 2026-12-09 #1: explore shows every row's own
/// status, never a default).
/// Also returns, per id, whether the row is listed 조건 확인됨 (`verified`),
/// and whether the server sorts those first (`verified_section_enabled`).
pub(crate) async fn condition_statuses(
    connection: &mut sqlx::PgConnection,
    input: ProfileInput,
    ids: &[Uuid],
) -> Result<(Vec<(Uuid, ConditionStatus, bool)>, bool), (StatusCode, Json<Value>)> {
    let now = Utc::now();
    let (input, school) = prepare_input(&mut *connection, input).await?;
    let snapshot = super::recommendation_cache::snapshot(&mut *connection).await?;
    let evaluated = evaluated(
        &snapshot,
        &input,
        school.as_ref(),
        RecommendScope::All,
        &[],
        &[],
        now,
        true,
    );
    let listed: HashMap<Uuid, &RecommendationItem> = evaluated
        .items
        .iter()
        .map(|item| (item.program_id, item))
        .collect();
    let rows = ids
        .iter()
        .map(|id| {
            let byte = snapshot
                .index
                .get(id)
                .and_then(|&i| evaluated.statuses.get(i).copied());
            match (byte, listed.get(id)) {
                (Some(LISTED), Some(item)) => (*id, item.conditions.status(), item.verified),
                (Some(HIDDEN_FAILED), _) => (*id, ConditionStatus::Failed, false),
                _ => (*id, ConditionStatus::None, false),
            }
        })
        .collect();
    Ok((rows, evaluated.section_enabled))
}

/// The rows of `snapshot` by their [`Place`] for `input`: the full list's
/// own decisions. Kept apart from the list, which is a thousand times
/// larger, so that paging decides nothing again.
pub(super) async fn places(
    pool: &PgPool,
    snapshot: &super::recommendation_cache::Snapshot,
    input: ProfileInput,
) -> Result<std::sync::Arc<Placed>, (StatusCode, Json<Value>)> {
    let now = Utc::now();
    let mut connection = pool
        .acquire()
        .await
        .map_err(crate::errors::internal_error)?;
    let (input, school) = prepare_input(&mut connection, input).await?;
    // Not held while the rows are decided.
    drop(connection);
    let request = format!("{input:?}|{school:?}");
    let key = ResultKey::new(&request, snapshot.generation, mazimi_core::seoul_date(now));
    if let Some(hit) = PLACES.get(&key, &request, now) {
        return Ok(hit);
    }
    let list = evaluated(
        snapshot,
        &input,
        school.as_ref(),
        RecommendScope::All,
        &[],
        &[],
        now,
        true,
    );
    let mut placed = Placed::of(snapshot, list.places.iter().copied());
    placed.answers = answers(&input);
    let places = std::sync::Arc::new(placed);
    PLACES.put(key, request, snapshot.valid_until(now), places.clone());
    Ok(places)
}

/// The places of one profile are read by every list that person opens.
static PLACES: std::sync::LazyLock<ResultCache<Placed>> =
    std::sync::LazyLock::new(ResultCache::new);

/// The places for a viewer whose answers are too few for the full decision,
/// a guest above all: decided once per snapshot and set of answers.
pub(super) fn places_by_answers(
    snapshot: &super::recommendation_cache::Snapshot,
    answers: &AudienceProfile,
    gate: youth_fit::GateProfile,
    place: impl Fn(&super::recommendation_cache::SnapshotRow) -> Place,
) -> std::sync::Arc<Placed> {
    let now = Utc::now();
    let request = format!("{answers:?}|{gate:?}");
    let key = ResultKey::new(&request, snapshot.generation, mazimi_core::seoul_date(now));
    if let Some(hit) = PLACES.get(&key, &request, now) {
        return hit;
    }
    let places = snapshot.rows.iter().map(|cached| place(cached));
    let placed = std::sync::Arc::new(Placed::of(snapshot, places));
    PLACES.put(key, request, snapshot.valid_until(now), placed.clone());
    placed
}

/// The rows of a snapshot by their [`Place`] for one profile. A list asks for
/// several of the groups on every request, so they are made once.
pub(crate) struct Placed {
    /// Without [`Place::General`], the place of every row not named here.
    groups: HashMap<Place, Vec<Uuid>>,
    /// The rows with a stored verdict against them that the list keeps for
    /// this viewer: by what the row itself states, which the SQL predicate
    /// over the verdicts ([`youth_fit::demoted_sql`]) does not read.
    pub kept: Vec<Uuid>,
    /// The rows at [`Place::ForMost`], the most worth to anyone first.
    pub for_most: Vec<Uuid>,
    /// How many questions about themselves the viewer answered.
    pub answers: usize,
}

/// How many of the questions beyond age and residence the profile answers.
fn answers(input: &ProfileInput) -> usize {
    [
        input.school_name.is_some(),
        input.enrollment_status.is_some(),
        input.employment_status.is_some(),
        input.housing_type.is_some(),
        input.household_size.is_some(),
        input.homeless_household.is_some(),
        input.marital_status.is_some(),
        input.children_count.is_some(),
        input
            .income_median_band
            .as_deref()
            .is_some_and(|band| band != rule_engine::INCOME_MEDIAN_UNKNOWN),
        input.gender.is_some(),
        input.military_status.is_some(),
        input.has_disability.is_some(),
        input.is_multicultural_family.is_some(),
        input.is_low_income_household.is_some(),
        input.veteran_family.is_some(),
    ]
    .into_iter()
    .filter(|answered| *answered)
    .count()
}

impl Placed {
    /// `places`: one for each row of `snapshot`, in its order.
    pub(super) fn of(
        snapshot: &super::recommendation_cache::Snapshot,
        places: impl Iterator<Item = Place>,
    ) -> Self {
        let mut placed = Self {
            groups: HashMap::new(),
            kept: Vec::new(),
            for_most: Vec::new(),
            answers: 0,
        };
        let mut for_most: Vec<(f64, Uuid)> = Vec::new();
        for (cached, place) in snapshot.rows.iter().zip(places) {
            let id = cached.row.program.id;
            if place != Place::General {
                placed.groups.entry(place).or_default().push(id);
            }
            if !place.hidden() && cached.row.has_demoting_verdict() {
                placed.kept.push(id);
            }
            if place == Place::ForMost {
                // Not by field: which fields count more is set for the young.
                let value = RowValue {
                    field: None,
                    ..RowValue::of(&cached.row)
                };
                for_most.push((ranking_score(0.0, &value), id));
            }
        }
        for_most.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        placed.for_most = for_most.into_iter().map(|(_, id)| id).collect();
        placed
    }

    /// The rows with a place other than [`Place::General`].
    pub(super) fn places(&self) -> impl Iterator<Item = (Uuid, Place)> + '_ {
        self.groups
            .iter()
            .flat_map(|(place, ids)| ids.iter().map(|id| (*id, *place)))
    }

    /// The rows whose place is `wanted`, which [`Place::General`] is not.
    pub(super) fn rows<'a>(
        &'a self,
        wanted: impl Fn(Place) -> bool + 'a,
    ) -> impl Iterator<Item = Uuid> + 'a {
        debug_assert!(!wanted(Place::General));
        self.groups
            .iter()
            .filter(move |(place, _)| wanted(**place))
            .flat_map(|(_, ids)| ids.iter().copied())
    }
}

impl super::recommendation_cache::Weight for Placed {
    fn weight(&self) -> usize {
        let ids = self.groups.values().map(Vec::len).sum::<usize>()
            + self.kept.len()
            + self.for_most.len();
        ids * std::mem::size_of::<Uuid>()
    }
}

/// The status a row hidden for `reason` shows where it is still listed
/// (explore): `failed` only when a condition of the row was evaluated and
/// the profile contradicts it. A reason read from a classifier or a
/// demotion (who the row is reserved for, an applicant class) or from the
/// row's own state is no evaluated condition: `none`.
pub(crate) fn hidden_status(reason: ExclusionReason) -> ConditionStatus {
    match reason {
        ExclusionReason::Age
        | ExclusionReason::Region
        | ExclusionReason::School
        | ExclusionReason::Enrollment
        | ExclusionReason::Income
        | ExclusionReason::HardRule => ConditionStatus::Failed,
        ExclusionReason::NotOpen
        | ExclusionReason::ScopeUnconfirmed
        | ExclusionReason::RuleUnavailable
        | ExclusionReason::NotIndividual
        | ExclusionReason::TargetGroup
        | ExclusionReason::OutsideYouthScope => ConditionStatus::None,
    }
}

/// The input normalized and its school resolved.
async fn prepare_input(
    connection: &mut sqlx::PgConnection,
    mut input: ProfileInput,
) -> Result<(ProfileInput, Option<School>), (StatusCode, Json<Value>)> {
    super::profile_validation::normalize_profile(&mut input)?;
    // A university-only offer is not a nationwide offer simply because it
    // carries no geographic restriction. Resolve the selected school against
    // the same catalogue used by the campus tab; arbitrary text unlocks none.
    let selected_school = match input.school_name.as_deref() {
        Some(school) => {
            super::profile_validation::resolve_university(&mut *connection, school).await?
        }
        None => None,
    };
    if let Some(school) = &selected_school {
        input.school_name = Some(school.name.clone());
    }
    Ok((input, selected_school))
}

/// One list, decided over a snapshot: ranked items (display text not yet
/// read), the filter summary and the status of every catalogue row.
pub(crate) struct Evaluated {
    /// Every row that passed, copies included: explore shows a copy's own
    /// status.
    pub items: Vec<RecommendationItem>,
    /// Rows left out of the served list because another source's copy of the
    /// same programme ([`mazimi_core::copies`]) ranks higher.
    pub copies: HashSet<Uuid>,
    pub filter_summary: FilterSummary,
    /// Each catalogue row's status, aligned with the snapshot's rows:
    /// [`HIDDEN_NONE`], [`HIDDEN_FAILED`] or [`LISTED`] (the item's own
    /// counts decide it). One byte a row instead of a map.
    pub statuses: Vec<u8>,
    /// Each catalogue row's place in a list for this person, aligned with
    /// the snapshot's rows. Of the full scope only: another leaves the rows
    /// it does not decide [`Place::Open`].
    pub places: Vec<Place>,
    pub section_enabled: bool,
}

const HIDDEN_NONE: u8 = 0;
const HIDDEN_FAILED: u8 = 1;
const LISTED: u8 = 2;

impl super::recommendation_cache::Weight for Evaluated {
    /// An estimate: the items with their text, the status bytes.
    fn weight(&self) -> usize {
        let opt = |s: &Option<String>| s.as_ref().map_or(0, String::len);
        let text = |item: &RecommendationItem| {
            item.title.len()
                + item.title_display.len()
                + opt(&item.provider_name)
                + opt(&item.official_url)
                + item.reasons.iter().map(String::len).sum::<usize>()
                + item.missing_checks.iter().map(String::len).sum::<usize>()
                + item
                    .remaining_checks
                    .iter()
                    .map(|c| {
                        std::mem::size_of_val(c)
                            + c.kind.len()
                            + c.label.len()
                            + c.question_id.as_ref().map_or(0, String::len)
                    })
                    .sum::<usize>()
        };
        std::mem::size_of::<Self>()
            + self.statuses.len()
            + self.places.len()
            + self.copies.len() * std::mem::size_of::<Uuid>()
            + self
                .items
                .iter()
                .map(|item| std::mem::size_of::<RecommendationItem>() + text(item) + 256)
                .sum::<usize>()
    }
}

/// [`evaluate_snapshot`] through the result cache: the same profile,
/// request and generation on the same Seoul day reuse one list until the
/// snapshot's next opening or closing moment.
#[allow(clippy::too_many_arguments)]
fn evaluated(
    snapshot: &super::recommendation_cache::Snapshot,
    input: &ProfileInput,
    school: Option<&School>,
    scope: RecommendScope,
    requested: &[youth_fit::Target],
    assumed: &[&str],
    now: DateTime<Utc>,
    cached: bool,
) -> std::sync::Arc<Evaluated> {
    static RESULTS: std::sync::LazyLock<ResultCache<Evaluated>> =
        std::sync::LazyLock::new(ResultCache::new);
    let section_enabled = verified_section_enabled();
    let request =
        format!("{input:?}|{school:?}|{scope:?}|{requested:?}|{assumed:?}|{section_enabled}");
    let key = ResultKey::new(&request, snapshot.generation, mazimi_core::seoul_date(now));
    if let Some(hit) = RESULTS.get(&key, &request, now) {
        return hit;
    }
    let value = std::sync::Arc::new(evaluate_snapshot(
        snapshot,
        input,
        school,
        scope,
        requested,
        assumed,
        now,
        section_enabled,
    ));
    if cached {
        RESULTS.put(key, request, snapshot.valid_until(now), value.clone());
    }
    value
}

/// Decide every catalogue row of `snapshot` for `input` at `now`. Every
/// row is decided once by the same steps (availability, the structural
/// gate with its `S-` overrides, the audience and youth_fit gates, then
/// [`evaluate_assumed`]), so the filter summary counts exactly what the
/// list hides.
#[allow(clippy::too_many_arguments)]
fn evaluate_snapshot(
    snapshot: &super::recommendation_cache::Snapshot,
    input: &ProfileInput,
    school: Option<&School>,
    scope: RecommendScope,
    requested: &[youth_fit::Target],
    assumed: &[&str],
    now: DateTime<Utc>,
    section_enabled: bool,
) -> Evaluated {
    let profile = structural_profile(input, school);
    let audience_profile = audience_profile(input, mazimi_core::seoul_date(now));
    let persona = persona(input);
    let at_university = persona.student && !maybe_pupil(input, school, audience_profile.age);
    let said = mazimi_core::special_group::Said {
        input,
        profile: &audience_profile,
        student: at_university,
    };
    let mut decisions: Vec<Result<bool, ExclusionReason>> = Vec::with_capacity(snapshot.rows.len());
    let mut statuses: Vec<u8> = Vec::with_capacity(snapshot.rows.len());
    let mut places: Vec<Place> = Vec::with_capacity(snapshot.rows.len());
    let gate = youth_fit_gate_profile(input, &audience_profile);
    let mut items: Vec<(f64, RecommendationItem)> = Vec::new();
    // Reviewed `indirect`: an institution applies, the user takes part
    // through it.
    let mut indirect: HashSet<Uuid> = HashSet::new();
    let young = audience::in_youth(&audience_profile);
    // The points of each item with its field, and the items whose lift an
    // answer takes away ([`hold`]).
    let mut with_field: Vec<f64> = Vec::new();
    let mut unlifted: HashMap<Uuid, Unlifted> = HashMap::new();
    for cached in &snapshot.rows {
        let row = &cached.row;
        let id = row.program.id;
        let applicant = snapshot.applicant.get(&id).copied();
        let one_of_them = cached.marks.met_by(&cached.audience, &said);
        let never_asked = !one_of_them && cached.marks.never_asked(&cached.audience);
        let intake = cached.schedule.at(now);
        let open = super::program_content::can_recommend_in(&row.program, &intake, now);
        let decide = || {
            // Same structural gate `evaluate_assumed` starts with; checked
            // here first so the audience gates read only rows it keeps. Only
            // `S-` overrides matter here; they read the programme's columns.
            let applied = snapshot
                .overrides
                .get(&id)
                .map(|list| overrides::applicable(list, &CodeColumns::of(&row.program, None)))
                .unwrap_or_default();
            overrides::structural_gate(
                &row.program,
                row.university_id.as_deref(),
                &profile,
                input,
                &applied,
                mazimi_core::seoul_date(now),
            )?;
            let facts = row
                .gate
                .facts_classified(&row.program, applicant, &cached.audience);
            let (_, membership) = row_gates(&facts, input, &audience_profile, scope, requested)?;
            let (own_group, own_group_title) =
                audience::own_age_group(&cached.audience, &row.program.title, &audience_profile);
            let relevance = Relevance {
                own_group,
                own_group_title,
                persona: audience::persona_match(
                    &persona,
                    &row.program.program_type,
                    &row.program.title,
                ),
                outside_ages: cached.audience.outside_stated_ages(&audience_profile),
                listed: cached
                    .audience
                    .lists(&audience_profile, input.children_count),
                child_outgrown: cached.marks.child_outgrown(&said),
                income_alone: !one_of_them && !never_asked,
                age_aside: cached.audience.names_age_aside(),
                named: [
                    cached
                        .audience
                        .states
                        .confirmed(at_university, input.employment_status.as_deref())
                        .map(|field| (field, RuleVerdict::Pass))
                        .or((persona.student
                            && !at_university
                            && cached.audience.states.for_students())
                        .then_some(("enrollment_status", RuleVerdict::Unknown))),
                    cached
                        .audience
                        .family_named
                        .map(|family| (family.field(), family_verdict(family, input))),
                ],
            };
            evaluate_assumed(
                &row.program,
                row.university_id.as_deref(),
                input,
                school,
                snapshot.rules.get(&id).map(|r| &**r),
                &membership,
                relevance,
                ReviewContext {
                    facts: snapshot.reviews.get(&id).map(|r| &**r),
                    now,
                    section_enabled,
                },
                assumed,
            )
        };
        // The catalogue also lists rows that are not open yet, so the full
        // list decides them before the intake takes them out.
        let mut decision = if open || scope == RecommendScope::All {
            decide()
        } else {
            Err(ExclusionReason::NotOpen)
        };
        let family = cached
            .audience
            .family_named
            .map(|family| family_verdict(family, input));
        // The answers settle a group its code cannot ask about.
        let own_family = family == Some(RuleVerdict::Pass);
        let misses_every_way = misses_every_way(cached, input, &audience_profile);
        if let Ok((_, item)) = &mut decision {
            if misses_every_way {
                for check in &mut item.remaining_checks {
                    if check.label == overrides::exception_label("S-age") {
                        check.kind = overrides::EXCEPTION_KIND.to_owned();
                    }
                }
            }
            if exception(item)
                || undeclared(item) && !own_family
                || applicant == Some(ReviewEffect::Demote)
                || cached.audience.outside_stated_ages(&audience_profile)
                || cached.audience.leaves_unasked(&audience_profile)
                // The administration's own work: nothing to apply for.
                || RowValue::of(row).kind == Kind::Administration
                || row.participation && RowValue::of(row).kind == Kind::Information
            {
                item.place = item.place.max(Place::Open);
            }
        }
        let state = cached.audience.states.verdict(
            input.enrollment_status.as_deref(),
            input.employment_status.as_deref(),
        );
        let place = place_of(
            &decision,
            &row.program,
            closed_by_answer(cached, &audience_profile),
            demoted_place(cached, gate),
            row.facts(None)
                .holder
                .map(|holder| audience_profile.holdings.verdict(&holder))
                == Some(RuleVerdict::Fail)
                || outside_group(cached, &audience_profile)
                || matches!(decision, Err(ExclusionReason::NotIndividual))
                    && closed_to_applicant(&cached.audience, applicant, input),
            state == Some(RuleVerdict::Fail),
        );
        // An intake proven over is nobody's, as the card says; one that is
        // announced only waits ([`crate::routes::programs`] lists it later).
        let over = matches!(decision, Err(ExclusionReason::NotOpen))
            || !open && intake.phase != mazimi_core::intake::Phase::Upcoming;
        // Only for whom the row is for ([`mazimi_core::special_group`]) is it
        // lifted for being used by most, for a child or for an income.
        let theirs = open && one_of_them && !row.income_fails(input);
        let widely = theirs && row.is_most_used();
        let listed = cached
            .audience
            .lists(&audience_profile, input.children_count);
        // A row for children only leaves nothing to ask of a user who
        // answered that they have one.
        let for_their_child = (place == Place::Open
            || place == Place::General && cached.audience.small_child)
            && applicant != Some(ReviewEffect::Demote)
            && input.children_count.is_some_and(|children| children > 0)
            && for_children_only(cached, &decision);
        // The answer they gave is the one the row is for.
        let for_their_income = place < Place::Open
            && (widely || theirs && listed)
            && mazimi_core::income::inside_a_low_one(
                &row.program,
                input.income_median_band.as_deref(),
            );
        // The source says an organisation applies, its text names a small business,
        // and the user runs one.
        let for_their_business = place == Place::Open
            && matches!(decision, Err(ExclusionReason::NotIndividual))
            && applicant.is_none()
            && audience_profile.self_employed
            && cached.audience.names_owner
            && !cached.audience.outside_stated_ages(&audience_profile)
            && !cached.audience.leaves_unasked(&audience_profile);
        // An answer speaks against the row: nothing below may lift it then.
        let work = input.employment_status.as_deref();
        let against = family == Some(RuleVerdict::Fail)
            || if for_their_child {
                // The ages, the school and the "or their family" of a row for
                // children are the child's; the work is the parent's.
                cached.audience.states.verdict(None, work).is_some()
            } else {
                // Who runs the business a row names is in one of its states,
                // whatever other it names.
                !for_their_business
                    && (state.is_some()
                        || misses_every_way
                        || cached
                            .audience
                            .through_family(row.facts(None).tier(), &audience_profile))
            };
        // A state it asks for that nobody told of leaves the row where its
        // other conditions put it.
        let states = &cached.audience.states;
        let for_the_young = cached.audience.for_the_young(&audience_profile);
        let work_unsaid = for_the_young.is_some() && states.work_unanswered(work);
        let for_the_young =
            for_the_young.filter(|_| !states.unanswered(input.enrollment_status.as_deref(), work));
        // An answer may speak against the row and refuse nobody: an income far
        // above, a marriage of long ago, no job or no child where only a code
        // or a title asks for one, a title for people older than they are. It is not lifted then; the first screen
        // holds it by its score ([`hold`]).
        let far = mazimi_core::income::far_above(
            &row.program,
            input.income_median_band.as_deref(),
            cached.marks.names_others(&cached.audience),
        ) || cached.audience.newlyweds
            && input.marital_status.as_deref() == Some("married")
            && input.newlywed == Some(false);
        let no_lift = far
            || cached.audience.names_older_than(&audience_profile)
            || cached.marks.asks_for_a_job(&said)
            || cached.audience.parental_leave && input.children_count == Some(0);
        let unlifted_place = if for_their_child || for_their_business {
            Place::General
        } else if place == Place::General && listed && !far {
            // Another answer puts them in a group the source lists.
            Place::MeetsBroadly
        } else {
            place
        };
        let place = match place {
            place if over && !place.hidden() => Place::Fails,
            place if against && place < Place::AnotherWay => Place::AnotherWay,
            _ if for_their_business => Place::General,
            // The most used of them stand with the rows met, whatever the age of
            // the child leaves to check, unless the child is likely grown up.
            _ if for_their_child
                && place == Place::Open
                && open
                && audience_profile.age.is_none_or(|age| age < GROWN_CHILD_AGE)
                && row.facts(None).youth_fit_verdict() == Some(youth_fit::Verdict::ChildOnly)
                && row.is_widely_used(input) =>
            {
                Place::Meets
            }
            // One whose tag alone says that it is for a small child, where the
            // parent's age says no more, stands with those for most.
            _ if for_their_child
                && widely
                && !cached.marks.child_age_open(&said)
                && (row.codes_no_income() || row.is_widely_used(input)) =>
            {
                Place::Meets
            }
            _ if for_their_child && widely => Place::MeetsBroadly,
            _ if for_their_child => Place::General,
            // The source gives no age, its title and tag do.
            Place::General | Place::MeetsBroadly
                if for_the_young == Some(audience::YouthOnly::Stated) =>
            {
                Place::Meets
            }
            Place::General | Place::MeetsBroadly if for_their_income => Place::Meets,
            Place::ForMost
                if !(open && row.is_for_most(&cached.audience, input, &audience_profile)) =>
            {
                Place::MeetsBroadly
            }
            // As much as an age most adults are of says.
            Place::General
                if audience_profile.age.is_some()
                    && (widely || listed || for_the_young.is_some()) =>
            {
                Place::MeetsBroadly
            }
            place => place,
        };
        places.push(if no_lift {
            place.max(unlifted_place)
        } else {
            place
        });
        if let Ok((_, item)) = &mut decision {
            // Beside the best of every category a row for a group nobody is
            // asked about is no more than one for most.
            item.place = if never_asked {
                place.max(Place::MeetsBroadly)
            } else {
                place
            };
        }
        if !open {
            decision = Err(ExclusionReason::NotOpen);
        }
        // Confirmed in the summary = what a client may rest on (audit M1).
        decisions.push(
            decision
                .as_ref()
                .map(|(_, item)| evidence_level(item) == EvidenceLevel::Verified)
                .map_err(|reason| *reason),
        );
        statuses.push(match &decision {
            Ok(_) => LISTED,
            Err(reason) if hidden_status(*reason) == ConditionStatus::Failed => HIDDEN_FAILED,
            Err(_) => HIDDEN_NONE,
        });
        if let Ok(mut item) = decision {
            let value = RowValue::of(row);
            let fit = item.0 + intake_points(&row.program, &intake, now);
            with_field.push(ranking_score(fit, &value));
            // What refuses nobody and is no reason to stand behind may cost the
            // row its lift and no more; so may a work state nobody told of.
            // Silence on what a row asks for keeps the place of one that most
            // use or that its score puts on the first screen.
            // A child who may be too old gives a row no lift there either.
            // Beyond youth nobody is taken to study for want of an answer.
            let enrollment = input.enrollment_status.as_deref();
            let unsaid = states.work_unanswered(work)
                || young && states.unanswered(enrollment, work)
                || row.income_unsaid(input);
            // No job now is nothing against a row for who lost one.
            let former = states.only_lacks_a_former_job(enrollment, work)
                && family != Some(RuleVerdict::Fail)
                && !misses_every_way;
            let rises_within = match () {
                () if far || against && !former => 0,
                () if no_lift || work_unsaid || former => usize::MAX,
                () if unsaid && row.is_most_used() && value.gives_money() => usize::MAX,
                () if unsaid => FIRST_SCREEN,
                () => 0,
            };
            let sinks =
                no_lift || states.business_unanswered(work) || cached.marks.child_age_open(&said);
            if sinks || rises_within > 0 {
                unlifted.insert(
                    id,
                    Unlifted {
                        sinks,
                        rises_within,
                    },
                );
            }
            item.0 = ranking_score(
                fit,
                // Which fields count more is set for the young.
                &RowValue {
                    field: value.field.filter(|_| young),
                    ..value
                },
            );
            item.1.categories = row.categories.clone().into();
            if applicant == Some(ReviewEffect::Demote) {
                // A reviewed row may already carry the note from its
                // remaining checks; it is listed once, first.
                item.1.missing_checks.retain(|check| check != INDIRECT_NOTE);
                item.1.missing_checks.insert(0, INDIRECT_NOTE.to_owned());
                indirect.insert(id);
            }
            items.push(item);
        }
    }
    let by_score: Vec<Uuid> = if unlifted.is_empty() {
        Vec::new()
    } else {
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by(|&a, &b| {
            standing(&items[a].1, &items[b].1, &indirect, section_enabled, false)
                .then(with_field[b].total_cmp(&with_field[a]))
        });
        order.into_iter().map(|i| items[i].1.program_id).collect()
    };
    rank_items(&mut items, &indirect, section_enabled);
    let mut items: Vec<RecommendationItem> = items.into_iter().map(|(_, item)| item).collect();
    if !section_enabled {
        let for_most = Placed::of(snapshot, places.iter().copied()).for_most;
        mix_in(&mut items, &Mix::of(for_most, answers(input)));
    }
    // Of one programme's copies the best ranked is the row, one that states
    // its area before one that leaves it to check; the others are no
    // programme of their own, so the summary counts the list's rows.
    let area_unsaid: HashSet<Uuid> = snapshot
        .rows
        .iter()
        .map(|cached| &cached.row.program)
        .filter(|program| structural::area_left_to_check(program))
        .map(|program| program.id)
        .collect();
    let (unsaid, said): (Vec<Uuid>, Vec<Uuid>) = items
        .iter()
        .map(|item| item.program_id)
        .partition(|id| area_unsaid.contains(id));
    let mut listed: HashSet<usize> = HashSet::new();
    let copies: HashSet<Uuid> = said
        .into_iter()
        .chain(unsaid)
        .filter(|id| {
            snapshot
                .copies
                .get(id)
                .is_some_and(|programme| !listed.insert(*programme))
        })
        .collect();
    if !unlifted.is_empty() {
        // Places are counted as the list is read, without the copies.
        let (mut shown, rest): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| !copies.contains(&item.program_id));
        let ids = by_score.into_iter().filter(|id| !copies.contains(id));
        let places = ids
            .zip(0..)
            .filter_map(|(id, at)| Some((id, (at, *unlifted.get(&id)?))));
        hold(&mut shown, &places.collect());
        shown.extend(rest);
        items = shown;
    }
    let decisions = snapshot
        .rows
        .iter()
        .zip(decisions)
        .filter(|(cached, _)| !copies.contains(&cached.row.program.id))
        .map(|(_, decision)| decision);
    Evaluated {
        filter_summary: FilterSummary::tally(decisions),
        items,
        copies,
        statuses,
        places,
        section_enabled,
    }
}

/// What a listed row is worth to anyone who may have it.
#[derive(Debug, Clone, Copy)]
struct RowValue<'a> {
    reach: Option<i16>,
    field: Option<&'a str>,
    kind: Kind,
    /// Won a month read from the notice.
    monthly: Option<i32>,
    /// The programme's own amount columns are set: the amount is already in
    /// the score.
    published: bool,
}

impl<'a> RowValue<'a> {
    /// Money, a voucher, goods or a waiver, or an amount read from the notice
    /// of a service (a training allowance); never a loan, advice or a course.
    fn gives_money(&self) -> bool {
        self.kind == Kind::Direct || self.kind != Kind::Loan && self.monthly.is_some()
    }

    fn of(row: &'a CatalogueRow) -> Self {
        let program = &row.program;
        let published = program.benefit_amount_monthly.is_some()
            || program.benefit_amount_semester.is_some()
            || program.benefit_amount_once.is_some();
        Self {
            reach: row.reach,
            field: row.categories.field_category.as_deref(),
            // Not read yet (a new row): ranks as "not stated".
            kind: row
                .provision_kind
                .as_deref()
                .and_then(Kind::parse)
                .unwrap_or(Kind::Unknown),
            monthly: row.provision_monthly,
            published,
        }
    }
}

/// The score a listed row is ranked by: how it fits this user (`fit`, from
/// [`evaluate_assumed`], and [`intake_points`]), what it gives and how
/// useful it is to anyone ([`mazimi_core::usefulness::score`]). One sum, so
/// a small benefit whose conditions were read does not lead a large one
/// whose conditions were not. Ranking only: the shown score and the status
/// are unchanged.
fn ranking_score(fit: f64, row: &RowValue) -> f64 {
    let weights = rule_engine::RankWeights::current();
    let amount = match row.monthly {
        _ if row.published => 0.0,
        Some(won) => weights.amount_points(f64::from(won)),
        None if row.kind == Kind::Direct => weights.benefit_unstated,
        None => 0.0,
    };
    // Money for the applicant is money whatever the source's code says.
    let kind = match row.monthly {
        Some(_) => Kind::Direct,
        None => row.kind,
    };
    fit + weights.kind_points(kind)
        + amount
        + weights.usefulness_points(mazimi_core::usefulness::score(row.reach, row.field))
}

/// Whether a row without a deadline takes applications now, in points: an
/// end its intake gives counts as the deadline, an unknown intake or a
/// recurring one out of season ranks lower. A deadline is already in the
/// score.
fn intake_points(
    program: &Program,
    intake: &mazimi_core::intake::Intake,
    now: DateTime<Utc>,
) -> f64 {
    use mazimi_core::intake::Phase;
    if program.effective_deadline().is_some() || program.program_type == "corporate_benefit" {
        return 0.0;
    }
    let weights = rule_engine::RankWeights::current();
    if intake.closes_at.is_some() {
        return weights.deadline_points(intake.closes_at, now) - weights.rolling;
    }
    match intake.phase {
        Phase::Unknown => -weights.window_unknown,
        Phase::OffSeason => -weights.off_season,
        Phase::Open | Phase::Upcoming | Phase::Closed => 0.0,
    }
}

/// Put each item's display text and citations on it, read once per row of
/// the snapshot (the decision read carries none).
async fn hydrate(
    connection: &mut sqlx::PgConnection,
    snapshot: &super::recommendation_cache::Snapshot,
    items: &mut [RecommendationItem],
) -> Result<(), sqlx::Error> {
    use super::recommendation_cache::{CacheConfig, Hydration};
    let max_age = CacheConfig::current().max_age;
    let missing: Vec<Uuid> = {
        let cached = snapshot.hydration.lock().expect("hydration lock");
        items
            .iter()
            .map(|item| item.program_id)
            .filter(|id| cached.get(id).is_none_or(|h| h.read.elapsed() >= max_age))
            .collect()
    };
    if !missing.is_empty() {
        let guides: Vec<GuideText> = sqlx::query_as(
            "SELECT id, application_method, submission_documents, screening_method, summary,
                    last_synced_at
             FROM programs WHERE id = ANY($1)",
        )
        .bind(&missing)
        .fetch_all(&mut *connection)
        .await?;
        let mut guides: HashMap<Uuid, GuideText> =
            guides.into_iter().map(|guide| (guide.0, guide)).collect();
        // Evidence names the last sync, which is no reason to read a row
        // of the snapshot again.
        let programs: Vec<Program> = missing
            .iter()
            .filter_map(|id| {
                let mut program = snapshot.row(*id)?.row.program.clone();
                program.last_synced_at = guides.get(id).and_then(|guide| guide.5);
                Some(program)
            })
            .collect();
        let listed: Vec<(&Program, Option<&Value>)> = programs
            .iter()
            .map(|program| {
                let rule = snapshot.rules.get(&program.id);
                (program, rule.and_then(|r| r.hard_filter_json.as_ref()))
            })
            .collect();
        let mut evidence = super::evidence::load(&mut *connection, &listed).await?;
        let read = std::time::Instant::now();
        let mut cached = snapshot.hydration.lock().expect("hydration lock");
        for id in missing {
            let (_, application_method, submission_documents, screening_method, summary, _) =
                guides
                    .remove(&id)
                    .unwrap_or((id, None, None, None, None, None));
            let row = snapshot.row(id).map(|r| &r.row.program);
            let application_method = row
                .and_then(mazimi_core::scholarship::for_program)
                .map(|r| r.method.clone())
                .or(application_method);
            let summary = summary
                .filter(|s| !row.is_some_and(|p| mazimi_core::scholarship::suspect_amount(p, s)));
            cached.insert(
                id,
                std::sync::Arc::new(Hydration {
                    read,
                    application_method,
                    submission_documents,
                    screening_method,
                    summary,
                    evidence: evidence
                        .remove(&id)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|e| e.check.is_eligibility())
                        .collect(),
                }),
            );
        }
    }
    let cached = snapshot.hydration.lock().expect("hydration lock");
    for item in items {
        let Some(h) = cached.get(&item.program_id) else {
            continue;
        };
        item.application_method = h.application_method.clone();
        item.submission_documents = h.submission_documents.clone();
        item.screening_method = h.screening_method.clone();
        // The card body (audit M6).
        item.summary_display = card_summary(h.summary.as_deref());
        item.evidence = h.evidence.clone();
    }
    Ok(())
}

/// `VERIFIED_SECTION_ENABLED` (default off): whether clients may render the
/// "조건 확인됨 / 확인 필요" sections. Read once per request. While off,
/// `verified` is served `false` and `verified_count` 0 (review 2026-10-21
/// M2): `verified` is the only eligibility claim a client may rest on.
/// `remaining_checks` and `window` are computed either way.
pub(crate) fn verified_section_enabled() -> bool {
    std::env::var("VERIFIED_SECTION_ENABLED").is_ok_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "true" | "1" | "yes" | "on"
        )
    })
}

/// Rows listed only because a code override admitted the user (an
/// [`overrides::EXCEPTION_KIND`] check) after every other row. Then
/// "조건 확인됨" rows first (only while the section is enabled), then
/// rows a person applies for directly before reviewed
/// `indirect` rows, then by the part of the lists to
/// browse their [`Place`] puts them in, then
/// rows open to the user as they are before rows for
/// a group the profile has not declared
/// ([`condition_review::reserved_for_undeclared_group`]: a row for single
/// parents, patients or veterans never leads a general profile's list, and
/// leads the list of a user who declared that group), then by score
/// ([`ranking_score`]; how far the conditions were checked is part of its
/// fit). The sort is stable, so ties keep the
/// catalogue's deadline order.
pub(crate) fn rank_items(
    items: &mut [(f64, RecommendationItem)],
    indirect: &HashSet<Uuid>,
    section_enabled: bool,
) {
    items.sort_by(|a, b| {
        standing(&a.1, &b.1, indirect, section_enabled, true)
            .then(b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal))
    });
}

/// How two items stand to each other before their score, with or without the
/// parts of the lists.
fn standing(
    a: &RecommendationItem,
    b: &RecommendationItem,
    indirect: &HashSet<Uuid>,
    section_enabled: bool,
    parts: bool,
) -> std::cmp::Ordering {
    let first = |item: &RecommendationItem| section_enabled && item.verified;
    // The parts of [`super::candidates::arrange`]. Inside one the score decides:
    // it knows the deadline too, and leaves a row without one its chance.
    let part = |item: &RecommendationItem| {
        let (late, meets) = item.place.order();
        parts.then_some((late, meets.max(1)))
    };
    let applies_through = |item: &RecommendationItem| indirect.contains(&item.program_id);
    exception(a)
        .cmp(&exception(b))
        .then_with(|| first(b).cmp(&first(a)))
        .then_with(|| applies_through(a).cmp(&applies_through(b)))
        .then_with(|| part(a).cmp(&part(b)))
        .then_with(|| undeclared(a).cmp(&undeclared(b)))
}

/// The places on the first screen of the recommendations.
const FIRST_SCREEN: usize = 10;

/// How an item may move to the place its score alone gives it.
#[derive(Debug, Clone, Copy)]
struct Unlifted {
    /// Back to it.
    sinks: bool,
    /// Forward to it when that is one of the first so many.
    rises_within: usize,
}

/// Put the items of `by_score` where their score alone puts them, whatever part
/// of the lists they are in, as far as each may move ([`Unlifted`]).
fn hold(items: &mut Vec<RecommendationItem>, by_score: &HashMap<Uuid, (usize, Unlifted)>) {
    let mut held = Vec::new();
    let mut at = 0..;
    items.retain(|item| {
        let now = at.next().unwrap_or(usize::MAX);
        match by_score.get(&item.program_id) {
            Some(&(place, may))
                if may.sinks && place > now || place < now.min(may.rises_within) =>
            {
                held.push((place, item.clone()));
                false
            }
            _ => true,
        }
    });
    held.sort_by_key(|(place, _)| *place);
    for (place, item) in held {
        items.insert(place.min(items.len()), item);
    }
}

/// Put the rows for nearly everybody of `mix` between the ranked `items`, as
/// the lists to browse do ([`super::candidates::arrange`]).
fn mix_in(items: &mut Vec<RecommendationItem>, mix: &Mix) {
    let number: HashMap<Uuid, usize> = mix.rows.iter().copied().zip(0..).collect();
    let (mut lifted, others): (Vec<_>, Vec<_>) = std::mem::take(items)
        .into_iter()
        .partition(|item| number.contains_key(&item.program_id));
    lifted.sort_by_key(|item| number[&item.program_id]);
    let mut lifted = lifted.into_iter().zip(0..).peekable();
    for (before, item) in (0_i64..).zip(others) {
        let late = item.place.order().0 > 0;
        while let Some((row, _)) = lifted.next_if(|(_, n)| late || mix.after(*n) <= before) {
            items.push(row);
        }
        items.push(item);
    }
    items.extend(lifted.map(|(row, _)| row));
}

/// Listed only through another way in (an [`overrides::EXCEPTION_KIND`]
/// check).
fn exception(item: &RecommendationItem) -> bool {
    item.remaining_checks
        .iter()
        .any(|check| check.kind == overrides::EXCEPTION_KIND)
}

/// Reserved for a group the profile has not declared.
fn undeclared(item: &RecommendationItem) -> bool {
    condition_review::reserved_for_undeclared_group(&item.remaining_checks)
}

/// A corporate offer the worker published from its official page
/// (`normalized_payload.display = 'verbatim'`) or a person wrote in our own
/// words (`'curated'`): always 확인 필요. Neither is a verified rule; a
/// curated text is a reading of the page, not a checked condition.
fn auto_published_offer(prog: &Program) -> bool {
    prog.program_type == "corporate_benefit"
        && matches!(
            prog.normalized_payload
                .as_ref()
                .and_then(|p| p.get("display"))
                .and_then(|d| d.as_str()),
            Some("verbatim" | "curated")
        )
}

/// What a listed row's eligibility rests on, best first (audit M1). Read
/// from the item once it is final.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EvidenceLevel {
    /// "조건 확인됨": the reviewed conjunction passed (section enabled).
    Verified,
    /// A rule read from the notice was evaluated and passed.
    NoticeRulePassed,
    /// `pass` on the source's own codes only: nothing a reviewer read in
    /// the notice was checked.
    CodesOnly,
    /// Shown on trust or left unknown.
    Unknown,
}

pub(crate) fn evidence_level(item: &RecommendationItem) -> EvidenceLevel {
    if item.verified {
        EvidenceLevel::Verified
    } else if item.conditions_verified {
        EvidenceLevel::NoticeRulePassed
    } else if item.eligibility_status == "pass" {
        EvidenceLevel::CodesOnly
    } else {
        EvidenceLevel::Unknown
    }
}

/// Target text the audience classifier reads, cut to a bounded size so a
/// request never pulls whole notices. See [`mazimi_core::audience`].
const AUDIENCE_COLUMNS: &str = "\
    CASE source_type \
      WHEN 'gov_benefits' THEN left(concat_ws(E'\\n', raw_payload->>'지원대상', raw_payload->>'선정기준'), 2000) \
      WHEN 'youth_center' THEN left(concat_ws(E'\\n', raw_payload->>'addAplyQlfcCndCn', raw_payload->>'plcyAplyMthdCn'), 2000) \
      WHEN 'national_welfare' THEN left(raw_payload->'detail'->>'tgtrDtlCn', 2000) \
    END AS audience_target, \
    CASE WHEN source_type = 'gov_benefits' THEN raw_payload->>'사용자구분' END AS applicant_kinds, \
    CASE WHEN source_type IN ('local_welfare', 'national_welfare') \
      THEN COALESCE(raw_payload->>'trgterIndvdlNmArray', raw_payload->>'trgterIndvdlArray') END AS target_tags, \
    CASE WHEN source_type IN ('local_welfare', 'national_welfare') \
      THEN COALESCE(raw_payload->>'lifeNmArray', raw_payload->>'lifeArray') END AS life_stages, \
    left(summary, 600) AS audience_summary, \
    COALESCE(normalized_payload->'youth_relevant' = 'true'::jsonb, false) AS curated_youth";

/// The stored kind and amount of what a row gives.
const PROVISION_COLUMNS: &str = "\
    (SELECT s.kind FROM program_benefit_signals s \
      WHERE s.program_id = current_programs.id) AS provision_kind, \
    (SELECT s.monthly_amount FROM program_benefit_signals s \
      WHERE s.program_id = current_programs.id) AS provision_monthly";

/// The stored youth_fit verdict and target (a reviewed verdict wins).
const YOUTH_FIT_COLUMNS: &str = "\
    (SELECT COALESCE(yf.reviewed_verdict, yf.verdict) FROM program_youth_fit yf \
      WHERE yf.program_id = current_programs.id) AS youth_fit, \
    (SELECT CASE WHEN yf.reviewed_verdict IS NULL THEN yf.target ELSE yf.reviewed_target END \
      FROM program_youth_fit yf WHERE yf.program_id = current_programs.id) AS youth_fit_target";

/// Hard audience exclusions (any scope), the membership of who the row is
/// reserved for (`tier` = its stored youth_fit verdict), then the youth
/// scope. `Ok((youth, membership))`: listed; [`evaluate_ranked`] takes the
/// membership's checks with the structural ones, so a reserved row's status
/// never exceeds them.
fn audience_gate(
    mut audience: audience::Audience,
    holder: Option<mazimi_core::holder::Holder>,
    holder_unreadable: bool,
    tier: Option<youth_fit::Tier>,
    profile: &AudienceProfile,
    scope: RecommendScope,
) -> Result<(bool, audience::Membership), ExclusionReason> {
    audience.holder = holder;
    audience.holder_unreadable = holder_unreadable;
    match audience::hard_exclusion(&audience, profile) {
        Some(AudienceExclusion::NotIndividual) => return Err(ExclusionReason::NotIndividual),
        Some(AudienceExclusion::TargetGroup(_)) => return Err(ExclusionReason::TargetGroup),
        None => {}
    }
    let membership = audience::membership(&audience, tier, profile);
    if membership.hides() {
        return Err(ExclusionReason::TargetGroup);
    }
    // "youth" is what every installed app asks for: the list that fits the
    // person, which is the youth list only for the young.
    if scope == RecommendScope::Youth && !audience.youth && audience::in_youth(profile) {
        return Err(ExclusionReason::OutsideYouthScope);
    }
    Ok((audience.youth, membership))
}

/// What the list reads about one row besides its programme columns, rule
/// and condition reviews.
pub(crate) struct RowFacts<'a> {
    pub audience: AudienceText<'a>,
    /// [`audience::classify`] of `audience`, when already read (the
    /// catalogue snapshot classifies each row once, not per request).
    pub classified: Option<&'a audience::Audience>,
    /// The stored youth_fit verdict and target ([`YOUTH_FIT_COLUMNS`]).
    pub youth_fit: Option<&'a str>,
    pub youth_fit_target: Option<&'a str>,
    /// The reviewed applicant class.
    pub applicant: Option<ReviewEffect>,
    /// What the user must hold (the row's `holder_requirement`).
    pub holder: Option<mazimi_core::holder::Holder>,
    /// The row's `holder_requirement` is set but unreadable (code review M-11).
    pub holder_unreadable: bool,
}

impl RowFacts<'_> {
    /// The stored youth_fit verdict (a reviewed one wins).
    fn youth_fit_verdict(&self) -> Option<youth_fit::Verdict> {
        self.tier().map(|t| t.verdict)
    }

    /// The stored youth_fit verdict with its target.
    pub(super) fn tier(&self) -> Option<youth_fit::Tier> {
        self.youth_fit
            .and_then(|verdict| youth_fit::Tier::parse(verdict, self.youth_fit_target))
    }

    fn ages(&self) -> youth_fit::RowAges {
        youth_fit::RowAges::new(
            self.audience.min_age,
            self.audience.max_age,
            self.audience.title,
        )
    }
}

/// The gates between the structural gate and the rule, in the list's
/// order: hard audience exclusions, the audience membership and the scope
/// ([`audience_gate`]), a reviewed applicant class that hides the row, the
/// youth_fit verdict. `Ok((youth, membership))`: the membership is passed
/// on to [`evaluate_ranked`], which reads its checks; it is never read a
/// second time.
fn row_gates(
    facts: &RowFacts,
    input: &ProfileInput,
    profile: &AudienceProfile,
    scope: RecommendScope,
    requested: &[youth_fit::Target],
) -> Result<(bool, audience::Membership), ExclusionReason> {
    let classified = facts
        .classified
        .cloned()
        .unwrap_or_else(|| audience::classify(&facts.audience));
    let demotion = youth_fit_gate(facts, &classified, input, profile, requested);
    let (youth, membership) = audience_gate(
        classified,
        facts.holder,
        facts.holder_unreadable,
        facts.tier(),
        profile,
        scope,
    )?;
    if facts.applicant == Some(ReviewEffect::Hide) {
        return Err(ExclusionReason::NotIndividual);
    }
    demotion?;
    Ok((youth, membership))
}

/// Demoted rows (see [`youth_fit::recommendation_exclusion`]) leave the
/// list in every scope; a row without a stored verdict stays.
fn youth_fit_gate(
    facts: &RowFacts,
    audience: &audience::Audience,
    input: &ProfileInput,
    profile: &AudienceProfile,
    requested: &[youth_fit::Target],
) -> Result<(), ExclusionReason> {
    let Some(verdict) = facts.youth_fit_verdict() else {
        return Ok(());
    };
    let target = facts.youth_fit_target.and_then(youth_fit::Target::parse);
    let gate = youth_fit_gate_profile(input, profile);
    let verdict = verdict_for(verdict, target, audience, gate);
    let ages = facts.ages().with(audience.childless);
    match youth_fit::recommendation_exclusion(verdict, target, gate, ages, requested) {
        None => Ok(()),
        Some(youth_fit::Exclusion::NotIndividual) => Err(ExclusionReason::NotIndividual),
        Some(youth_fit::Exclusion::TargetGroup) => Err(ExclusionReason::TargetGroup),
    }
}

/// One programme decided as the list decides it, for the assistant's
/// verdict on that programme: [`row_gates`] (every scope: being outside
/// the youth list is no ineligibility) and then [`evaluate_ranked`], after
/// the availability the list reads first. `Err`
/// = the list hides the row. The list itself runs the same two steps with
/// the rules loaded in between; when a row fails several gates the reason
/// can differ from the one the filter summary counts, never the outcome.
pub(crate) fn decide(
    prog: &Program,
    university_id: Option<&str>,
    input: &ProfileInput,
    school: Option<&School>,
    rule_row: Option<&EligibilityRule>,
    facts: &RowFacts,
    review: ReviewContext<'_>,
) -> Result<Decided, ExclusionReason> {
    // The list's first gate: a row it cannot act on now is not open.
    if !super::program_content::can_recommend(prog, review.now) {
        return Err(ExclusionReason::NotOpen);
    }
    let profile = audience_profile(input, mazimi_core::seoul_date(review.now));
    let (youth, membership) = row_gates(facts, input, &profile, RecommendScope::All, &[])?;
    let (_, item) = evaluate_ranked(
        prog,
        university_id,
        input,
        school,
        rule_row,
        &membership,
        Relevance {
            own_group: youth && audience::in_youth(&profile),
            ..Relevance::default()
        },
        review,
    )?;
    let audience_open = membership
        .checks()
        .iter()
        .any(|c| c.status == RuleVerdict::Unknown);
    Ok(Decided {
        item,
        audience_open,
    })
}

/// A row [`decide`] lists, with whether its audience membership left a
/// check open (listed, never `pass`, "지원 대상" to confirm).
#[derive(Debug)]
pub(crate) struct Decided {
    pub item: RecommendationItem,
    pub audience_open: bool,
}

/// How the list decides one programme for one profile: the three outcomes
/// the card reads ([`decide_on`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Listing {
    /// Hidden, for this reason.
    Hidden(ExclusionReason),
    /// Listed as `pass`; `verified` when a review read every condition of
    /// the notice and each one passed.
    Pass { verified: bool },
    /// Listed, not `pass`; `audience_open` when an audience check is the
    /// open one (an unanswered flag, an open list).
    Open { audience_open: bool },
}

impl Listing {
    pub(crate) fn of(decision: &Result<Decided, ExclusionReason>) -> Self {
        match decision {
            Err(reason) => Self::Hidden(*reason),
            Ok(d) if d.item.eligibility_status == "pass" => Self::Pass {
                verified: d.item.verified,
            },
            Ok(d) => Self::Open {
                audience_open: d.audience_open,
            },
        }
    }
}

/// [`decide`] for one programme of the caller's snapshot, reading what the
/// list reads for it: audience text, youth_fit verdict, condition reviews.
/// `Ok(None)` when the profile lacks what the list needs (birth year,
/// region) or does not validate; else the [`Listing`].
pub(crate) async fn decide_on(
    connection: &mut sqlx::PgConnection,
    prog: &Program,
    university_id: Option<&str>,
    profile: Option<&mazimi_core::models::UserProfile>,
    school: Option<&School>,
    rule_row: Option<&EligibilityRule>,
    applicant: Option<ReviewEffect>,
) -> Result<Option<Listing>, sqlx::Error> {
    let Some(mut input) = profile
        .cloned()
        .and_then(super::benefit_assistant::bundles::profile_input)
    else {
        return Ok(None);
    };
    if super::profile_validation::normalize_profile(&mut input).is_err() {
        // Every card of this user reads `unknown` until the row is fixed:
        // say so once per card, without the profile (arch review M2).
        tracing::warn!(
            user = %user_tag(profile.map(|p| p.user_id)),
            "Stored profile fails validation; the card cannot read the list's decision"
        );
        return Ok(None);
    }
    let Some(gate) = sqlx::query_as::<_, GateColumns>(&format!(
        "SELECT {AUDIENCE_COLUMNS}, {YOUTH_FIT_COLUMNS} FROM catalogue_programs current_programs WHERE id = $1"
    ))
    .bind(prog.id)
    .fetch_optional(&mut *connection)
    .await?
    else {
        return Ok(None);
    };
    let reviews = super::condition_reviews::load(&mut *connection, &[prog.id]).await?;
    let mut facts = gate.facts(prog, applicant);
    let classified = audience::classify(&facts.audience);
    facts.classified = Some(&classified);
    let decision = decide(
        prog,
        university_id,
        &input,
        school,
        rule_row,
        &facts,
        ReviewContext {
            facts: reviews.get(&prog.id),
            now: Utc::now(),
            section_enabled: verified_section_enabled(),
        },
    );
    // The source says a business or an organisation applies, its text names
    // somebody the user may be, and no stored verdict says otherwise: the lists
    // show the row to check, and so does the card.
    if matches!(decision, Err(ExclusionReason::NotIndividual))
        && !closed_to_applicant(&classified, applicant, &input)
        && youth_fit_gate(
            &facts,
            &classified,
            &input,
            &audience_profile(&input, mazimi_core::seoul_date(Utc::now())),
            &[],
        )
        .is_ok()
    {
        return Ok(Some(Listing::Open {
            audience_open: true,
        }));
    }
    Ok(Some(Listing::of(&decision)))
}

/// A user id as logs carry it: the first 12 hex letters of its SHA-256,
/// never the id itself.
fn user_tag(user: Option<Uuid>) -> String {
    use sha2::{Digest, Sha256};
    user.map_or_else(
        || "-".to_owned(),
        |u| {
            let digest = Sha256::digest(u.as_bytes());
            digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
        },
    )
}

/// The youth_fit gate facts of a profile (see [`youth_fit::GateProfile`]).
pub(crate) fn youth_fit_gate_profile(
    input: &ProfileInput,
    profile: &AudienceProfile,
) -> youth_fit::GateProfile {
    youth_fit::GateProfile {
        self_employed: profile.self_employed,
        has_disability: input.has_disability,
        veteran_family: input.veteran_family,
        age: profile.age,
        household_size: input.household_size,
        children_count: input.children_count,
    }
}

/// [`youth_fit_gate_profile`] of a preview input at the Seoul clock.
pub(crate) fn youth_fit_gate_for(input: &ProfileInput) -> youth_fit::GateProfile {
    let profile = audience_profile(input, mazimi_core::seoul_date(Utc::now()));
    youth_fit_gate_profile(input, &profile)
}

/// The stored youth_fit verdict and target of each programme in `ids` (a
/// reviewed pair wins), as the list reads them in `YOUTH_FIT_COLUMNS`.
pub(crate) async fn stored_tiers(
    connection: &mut sqlx::PgConnection,
    ids: &[Uuid],
) -> sqlx::Result<HashMap<Uuid, youth_fit::Tier>> {
    // Every programme, current or not (a saved row's card): `programs` under
    // the alias the shared columns correlate on.
    let rows: Vec<(Uuid, Option<String>, Option<String>)> = sqlx::query_as(&format!(
        "SELECT current_programs.id, {YOUTH_FIT_COLUMNS} FROM programs current_programs \
         WHERE current_programs.id = ANY($1)"
    ))
    .bind(ids)
    .fetch_all(&mut *connection)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, verdict, target)| {
            youth_fit::Tier::parse(verdict.as_deref()?, target.as_deref()).map(|t| (id, t))
        })
        .collect())
}

/// The membership of a row reserved for nobody (tests of rows whose
/// audience is not under test).
#[cfg(test)]
pub(crate) fn unreserved() -> audience::Membership {
    audience::membership(
        &audience::classify(&AudienceText::default()),
        None,
        &AudienceProfile::default(),
    )
}

/// The membership check of a loaded programme (`audience::membership` over
/// [`youth_fit::program_audience`]): the assistant card's reading of the
/// same text the list reads through `AUDIENCE_COLUMNS`.
pub(crate) fn program_membership(
    program: &Program,
    tier: Option<youth_fit::Tier>,
    profile: &AudienceProfile,
) -> audience::Membership {
    audience::membership(&youth_fit::program_audience(program), tier, profile)
}

/// The audience facts of a saved profile (none answered without one).
pub(crate) fn saved_audience_profile(
    profile: Option<&UserProfile>,
    today: chrono::NaiveDate,
) -> AudienceProfile {
    profile
        .cloned()
        .and_then(super::benefit_assistant::bundles::profile_input)
        .map(|input| audience_profile(&input, today))
        .unwrap_or_default()
}

/// The audience facts of a profile on `today` (Seoul). The age is both
/// readings of the 만 나이 ([`rule_engine::ages`]): an age group whose floor
/// lies between them is unknown (audit 2026-12-09 #10).
pub(crate) fn audience_profile(input: &ProfileInput, today: chrono::NaiveDate) -> AudienceProfile {
    let (youngest, oldest) = rule_engine::ages(
        input.birth_year,
        input.birth_date,
        &rule_engine::AgeBasis::on(today),
    );
    AudienceProfile {
        age: Some(oldest),
        youngest_age: Some(youngest),
        has_disability: input.has_disability,
        veteran_family: input.veteran_family,
        multicultural_family: input.is_multicultural_family,
        self_employed: input.employment_status.as_deref() == Some("self_employed"),
        military_status: mazimi_core::models::MILITARY_STATUSES
            .iter()
            .copied()
            .find(|status| input.military_status.as_deref() == Some(*status)),
        holdings: input.holdings(),
    }
}

fn family_verdict(
    family: mazimi_core::applicant_state::Family,
    input: &ProfileInput,
) -> RuleVerdict {
    family.verdict(
        input.marital_status.as_deref(),
        input.newlywed,
        input.children_count,
    )
}

fn persona(input: &ProfileInput) -> Persona {
    let enrollment = input.enrollment_status.as_deref();
    let employment = input.employment_status.as_deref();
    Persona {
        student: matches!(
            enrollment,
            Some("enrolled" | "on_leave" | "research_student")
        ) || employment == Some("student"),
        job_seeker: matches!(employment, Some("unemployed" | "preparing")),
        renter: matches!(
            input.housing_type.as_deref().map(str::trim),
            Some("monthly_rent" | "jeonse" | "월세" | "전세")
        ),
    }
}

/// Ranking inputs the list knows about a row beyond the programme itself.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Relevance {
    /// The row is for the user's own age group
    /// ([`audience::own_age_group`]).
    pub own_group: bool,
    /// The title itself names that group.
    pub own_group_title: bool,
    /// The row serves the persona's category (student → scholarships, …).
    pub persona: bool,
    /// The user is outside the age band the row's summary opens with
    /// ([`audience::Audience::outside_stated_ages`]).
    pub outside_ages: bool,
    /// The target lists a group the user is in ([`audience::Audience::lists`]).
    pub listed: bool,
    /// Met conditions that say nothing for the row: an income while the group
    /// it is for is not theirs, a child likely too old for it, an age its text
    /// names aside.
    pub income_alone: bool,
    pub child_outgrown: bool,
    pub age_aside: bool,
    /// What the row's text names and the answers say something about, by
    /// profile field: a state it asks for alone, the family of its title.
    pub named: [Option<(&'static str, RuleVerdict)>; 2],
}

impl Relevance {
    /// 0–10 relevance points: the user's age group (2, or 4 when the title
    /// names it), persona category (4), district match (2).
    fn points(self, district: Option<DistrictMatch>) -> f64 {
        let own_group = match (self.own_group, self.own_group_title) {
            (_, true) => 4.0,
            (true, false) => 2.0,
            (false, false) => 0.0,
        };
        let persona = if self.persona { 4.0 } else { 0.0 };
        let district = if district == Some(DistrictMatch::Matched) {
            2.0
        } else {
            0.0
        };
        own_group + persona + district
    }
}

/// Whether `regions` limits the programme to part of the country.
fn regional(prog: &Program) -> bool {
    prog.regions
        .as_ref()
        .is_some_and(|regions| !regions.is_empty() && regions.len() < structural::SIDO_COUNT)
}

/// The `Program` columns a list decision and its ranking read. Display-only
/// text (summary, application guide, scopes, tags) is `NULL` here so a
/// request does not pull the text of the whole catalogue, and
/// `normalized_payload` (which repeats that text) is reduced to the keys
/// a decision reads: `enrollment_statuses` and `audience_scope` (the
/// structural check, [`structural::enrollment_statuses`]) with whom the text
/// names beside the students (`beside_students_text`), `eligibility_text`
/// (what the notice text adds to the codes, [`mazimi_core::eligibility_text`]),
/// `display` (an auto-published corporate offer, [`auto_published_offer`])
/// and the income codes ([`mazimi_core::income::PAYLOAD_KEYS_SQL`]) with the
/// three text reductions the income check reads (`income_status_text`,
/// `income_bound_text`, `income_recipient_text`, `income_whole_target`).
pub(crate) fn decision_columns() -> &'static str {
    static COLUMNS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    COLUMNS.get_or_init(|| {
        format!(
            "id, program_type, source_type, source_id, title, \
             NULL::text AS summary, provider_name, official_url, program_status, \
             application_start_at, application_end_at, benefit_amount_monthly, \
             benefit_amount_semester, benefit_amount_once, NULL::jsonb AS region_scope, \
             NULL::jsonb AS school_scope, NULL::jsonb AS tags, \
             jsonb_build_object('enrollment_statuses', normalized_payload->'enrollment_statuses', \
                                'audience_scope', normalized_payload->'audience_scope', \
                                'beside_students_text', {beside_students}, \
                                'eligibility_text', normalized_payload->'eligibility_text', \
                                'display', normalized_payload->'display', \
                                'scope_note', normalized_payload->'scope_note', \
                                {income_keys}, \
                                'income_status_text', {status_text}, \
                                'income_bound_text', {bound_text}, \
                                'income_recipient_text', {recipient_text}, \
                                'income_whole_target', {whole_target}) \
             AS normalized_payload, min_age, \
             max_age, regions, deadline_at, benefit_valid_until, is_active, last_synced_at, \
             created_at, updated_at, company_name, company_logo_url, benefit_category, \
             provider_kind, NULL::jsonb AS application_steps, NULL::text AS application_method, \
             NULL::text AS submission_documents, NULL::text AS screening_method, region_districts, \
             eligibility_condition, holder_requirement, age_basis, intake",
            beside_students = structural::beside_students_sql(),
            income_keys = mazimi_core::income::PAYLOAD_KEYS_SQL,
            status_text = mazimi_core::income::status_text_sql(),
            bound_text = mazimi_core::income::bound_text_sql(),
            recipient_text = mazimi_core::income::recipient_text_sql(),
            whole_target = mazimi_core::income::whole_target_sql(),
        )
    })
}

/// `(id, application_method, submission_documents, screening_method,
/// summary, last_synced_at)` of a listed row.
type GuideText = (
    Uuid,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<DateTime<Utc>>,
);

/// One catalogue row as the list reads it ([`catalogue_columns`]).
#[derive(sqlx::FromRow)]
pub(crate) struct CatalogueRow {
    #[sqlx(flatten)]
    pub program: Program,
    pub university_id: Option<String>,
    #[sqlx(flatten)]
    pub gate: GateColumns,
    #[sqlx(flatten)]
    pub categories: mazimi_core::categories::CategoryRow,
    /// The stored view-count percentile ([`mazimi_core::usefulness`]).
    pub reach: Option<i16>,
    /// What the row gives ([`mazimi_core::benefit_signal`]). Ordering only,
    /// never served.
    pub provision_kind: Option<String>,
    pub provision_monthly: Option<i32>,
    /// The source's own flags name everybody ([`NAMES_EVERYBODY_SQL`]).
    pub names_everybody: bool,
    /// They name high school pupils, and university students.
    pub names_pupils: bool,
    pub names_students: bool,
    /// The special people and households the source's flags name, and the age
    /// its children are at most ([`mazimi_core::special_group::Marks`]).
    pub marked_people: Vec<String>,
    pub marked_households: Vec<String>,
    pub child_until: Option<i32>,
    /// The source files the row under taking part in policy (청년참여).
    pub participation: bool,
}

/// Whether the source marks a row for people at work, for people looking for
/// it, and for people and households without any listed circumstance
/// ("해당사항없음"). A row with "해당사항없음" alone says nothing about who
/// applies: "건설노동자 단체보험" has it.
const NAMES_EVERYBODY_SQL: &str = "COALESCE(source_type = 'gov_benefits' \
    AND raw_payload->'supportConditions' @> \
        '{\"JA0322\":\"Y\",\"JA0410\":\"Y\",\"JA0326\":\"Y\",\"JA0327\":\"Y\"}', false)";

/// The groups [`CatalogueRow::marked_people`] holds; `key` is the payload's.
fn marked_sql(key: &str) -> String {
    format!(
        "ARRAY(SELECT jsonb_array_elements_text(CASE WHEN source_type = 'gov_benefits' \
           AND jsonb_typeof(normalized_payload->'{key}') = 'array' \
           THEN normalized_payload->'{key}' ELSE '[]'::jsonb END))"
    )
}

/// The upper age 보조금24 codes, where it ends in childhood.
/// A copy that 복지로 files under 영유아 alone says that the older ones are a
/// margin: a hearing test at birth is coded to 12 for its hearing aid.
const CHILD_UNTIL_SQL: &str = "CASE WHEN source_type = 'gov_benefits' \
    AND raw_payload->'supportConditions'->>'JA0111' ~ '^(\\d|1[0-8])$' \
    THEN LEAST((raw_payload->'supportConditions'->>'JA0111')::int, \
    CASE WHEN id::text IN (SELECT copy.normalized_payload->>'duplicate_of' FROM programs copy \
    WHERE copy.retirement_reason = 'duplicate' AND copy.source_type = 'national_welfare' \
    AND copy.raw_payload->>'lifeArray' = '영유아') THEN 6 END) END";

/// The columns of a [`CatalogueRow`], read from `current_programs`: the
/// decision columns, the youth_center age and window fields the evidence
/// reads, the campus scope, the audience text, the youth_fit tier, the
/// category columns, the reach percentile and what the row gives. Whether a row is open is decided at request time
/// ([`Program::is_currently_available`]).
pub(crate) fn catalogue_columns() -> &'static str {
    static COLUMNS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    COLUMNS.get_or_init(|| {
        format!(
            "{decision}, {raw} AS raw_payload, university_id, {AUDIENCE_COLUMNS},              {YOUTH_FIT_COLUMNS}, {categories}, {reach} AS reach, {PROVISION_COLUMNS}, \
             {NAMES_EVERYBODY_SQL} AS names_everybody, \
             {people} AS marked_people, {households} AS marked_households, \
             {CHILD_UNTIL_SQL} AS child_until, \
             COALESCE(raw_payload->'supportConditions'->>'JA0319' = 'Y', false) AS names_pupils, \
             COALESCE(raw_payload->'supportConditions'->>'JA0320' = 'Y', false) AS names_students, \
             COALESCE(source_type = 'youth_center' AND raw_payload->>'mclsfNm' LIKE '%청년참여%', false) \
             AS participation",
            reach = mazimi_core::usefulness::reach_sql("current_programs.id"),
            people = marked_sql("target_groups"),
            households = marked_sql("target_household_types"),
            decision = decision_columns(),
            raw = super::evidence::LIST_RAW_PAYLOAD_SQL,
            categories = mazimi_core::categories::columns_sql("current_programs"),
        )
    })
}

/// The columns [`AUDIENCE_COLUMNS`] and [`YOUTH_FIT_COLUMNS`] read: the one
/// shape the list and [`decide_on`] decode, so a column added to either
/// constant is a compile-time field here, not a positional runtime error.
#[derive(sqlx::FromRow, Default)]
pub(crate) struct GateColumns {
    pub audience_target: Option<String>,
    pub applicant_kinds: Option<String>,
    pub target_tags: Option<String>,
    pub life_stages: Option<String>,
    pub audience_summary: Option<String>,
    pub curated_youth: bool,
    pub youth_fit: Option<String>,
    pub youth_fit_target: Option<String>,
}

impl GateColumns {
    /// [`Self::facts`] with the audience already classified.
    pub(crate) fn facts_classified<'a>(
        &'a self,
        prog: &'a Program,
        applicant: Option<ReviewEffect>,
        classified: &'a audience::Audience,
    ) -> RowFacts<'a> {
        RowFacts {
            classified: Some(classified),
            ..self.facts(prog, applicant)
        }
    }

    /// Drop the audience text once it is classified (a snapshot keeps the
    /// class, not the text).
    pub(crate) fn drop_text(&mut self) {
        self.audience_target = None;
        self.applicant_kinds = None;
        self.target_tags = None;
        self.life_stages = None;
        self.audience_summary = None;
    }

    /// The row facts of `prog` with these columns.
    pub(crate) fn facts<'a>(
        &'a self,
        prog: &'a Program,
        applicant: Option<ReviewEffect>,
    ) -> RowFacts<'a> {
        let (min_age, max_age) = eligibility_text::coded_ages(prog);
        RowFacts {
            classified: None,
            audience: AudienceText {
                source_type: &prog.source_type,
                title: &prog.title,
                summary: self.audience_summary.as_deref(),
                target: self.audience_target.as_deref(),
                applicant_kinds: self.applicant_kinds.as_deref(),
                target_tags: self.target_tags.as_deref(),
                life_stages: self.life_stages.as_deref(),
                min_age,
                max_age,
                age_ways: audience::age_ways(prog),
                curated_youth: self.curated_youth,
            },
            youth_fit: self.youth_fit.as_deref(),
            youth_fit_target: self.youth_fit_target.as_deref(),
            applicant,
            holder: prog
                .holder_requirement
                .as_deref()
                .and_then(mazimi_core::holder::Holder::parse),
            holder_unreadable: mazimi_core::holder::Holder::unreadable(
                prog.holder_requirement.as_deref(),
            ),
        }
    }
}

impl CatalogueRow {
    pub(crate) fn facts(&self, applicant: Option<ReviewEffect>) -> RowFacts<'_> {
        self.gate.facts(&self.program, applicant)
    }

    /// Whether the row gives money or its like to the whole country, is among
    /// the most used, and codes no income the answer is not known to be inside.
    fn is_widely_used(&self, input: &ProfileInput) -> bool {
        use mazimi_core::income::{condition, verdict};
        RowValue::of(self).gives_money()
            && condition(&self.program).is_none_or(|income| {
                verdict(&income, input.income_median_band.as_deref()) == RuleVerdict::Pass
            })
            && self.is_most_used()
    }

    /// Whether the row codes an income the stated one is known to be outside.
    fn income_fails(&self, input: &ProfileInput) -> bool {
        use mazimi_core::income::{condition, verdict};
        condition(&self.program).is_some_and(|income| {
            verdict(&income, input.income_median_band.as_deref()) == RuleVerdict::Fail
        })
    }

    /// Whether the row codes an income and the profile states none.
    fn income_unsaid(&self, input: &ProfileInput) -> bool {
        !self.codes_no_income()
            && matches!(input.income_median_band.as_deref(), None | Some("unknown"))
    }

    fn codes_no_income(&self) -> bool {
        mazimi_core::income::condition(&self.program).is_none()
    }

    /// Whether the row is nationwide and nine in ten rows of its source are
    /// read less.
    fn is_most_used(&self) -> bool {
        self.program.regions.as_ref().is_none_or(Vec::is_empty)
            && self.reach.is_some_and(|percentile| percentile >= 90)
    }

    /// Whether the row is a nationwide programme for nearly everybody that
    /// gives money, a voucher or a lower price ([`RowValue::gives_money`]),
    /// to someone who may have the earnings it asks for: its
    /// source marks people in and out of work, and people of no listed
    /// circumstance, as its applicants, for a pupil or a student them too; it
    /// leaves out at most the highest incomes and the user's is not known to
    /// be one; and nine in ten rows of that source are read less.
    fn is_for_most(
        &self,
        audience: &audience::Audience,
        input: &ProfileInput,
        profile: &AudienceProfile,
    ) -> bool {
        use mazimi_core::income::{condition, IncomeCondition};
        let income = match condition(&self.program) {
            None => true,
            Some(IncomeCondition::MedianBands(bands)) => {
                // All of "0-50" to "101-200", and no answer above them.
                let [.., (highest, _, _)] = rule_engine::INCOME_MEDIAN_BANDS;
                bands.len() >= 4 && input.income_median_band.as_deref() != Some(highest)
            }
            Some(_) => false,
        };
        let named = if profile.age.is_some_and(|age| age < ADULT_AGE) {
            self.names_pupils
        } else {
            self.names_students
                || !matches!(
                    input.enrollment_status.as_deref(),
                    Some("enrolled" | "on_leave" | "research_student")
                )
        };
        income
            && named
            && RowValue::of(self).gives_money()
            && !audience.states.lacks_earnings(
                input.enrollment_status.as_deref(),
                input.employment_status.as_deref(),
            )
            && self.names_everybody
            && self.program.regions.as_ref().is_none_or(Vec::is_empty)
            && self.reach.is_some_and(|percentile| percentile >= 90)
    }

    /// Whether the stored verdict is against the row.
    fn has_demoting_verdict(&self) -> bool {
        self.gate.youth_fit.as_deref().is_some_and(|verdict| {
            youth_fit::Tier::parse(verdict, self.gate.youth_fit_target.as_deref())
                .is_some_and(|tier| tier.verdict.demoted())
        })
    }
}

/// A programme row with the campus scope column the shared model omits.
#[derive(sqlx::FromRow)]
pub(crate) struct ProgramRow {
    #[sqlx(flatten)]
    pub program: Program,
    pub university_id: Option<String>,
}

/// Structural facts of a preview input. `school` is the catalogue school the
/// entered name resolved to.
pub(crate) fn structural_profile<'a>(
    input: &'a ProfileInput,
    school: Option<&'a School>,
) -> StructuralProfile<'a> {
    StructuralProfile {
        birth_year: Some(input.birth_year),
        birth_date: input.birth_date,
        region_code: Some(&input.region_code),
        enrollment_status: input
            .enrollment_status
            .as_deref()
            .filter(|status| !status.is_empty()),
        university_id: school.map(|s| s.id.as_str()),
        city_code: input.city_code.as_deref(),
        employment_status: input.employment_status.as_deref(),
        military_status: input.military_status.as_deref(),
        school_region: school.and_then(|s| s.region.as_deref()),
    }
}

/// Decide one programme for a recommendation list: `Err` = hidden, with the
/// reason the filter summary counts. Pure, so the "listed pass never
/// explained as fail" property is unit-testable.
#[cfg(test)]
pub(crate) fn evaluate(
    prog: &Program,
    university_id: Option<&str>,
    input: &ProfileInput,
    school: Option<&School>,
    rule_row: Option<&EligibilityRule>,
) -> Result<(f64, RecommendationItem), ExclusionReason> {
    let membership = program_membership(
        prog,
        None,
        &audience_profile(input, mazimi_core::seoul_date(Utc::now())),
    );
    if membership.hides() {
        return Err(ExclusionReason::TargetGroup);
    }
    evaluate_ranked(
        prog,
        university_id,
        input,
        school,
        rule_row,
        &membership,
        Relevance::default(),
        ReviewContext::none(Utc::now()),
    )
}

/// The reviews of one row and the clock the predicate reads.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ReviewContext<'a> {
    pub facts: Option<&'a ReviewFacts>,
    pub now: DateTime<Utc>,
    /// [`verified_section_enabled`]: a verified row is shown as one (`pass`,
    /// nothing missing, listed first) only when on.
    pub section_enabled: bool,
}

impl ReviewContext<'_> {
    #[cfg(test)]
    pub(crate) fn none(now: DateTime<Utc>) -> Self {
        Self {
            facts: None,
            now,
            section_enabled: false,
        }
    }
}

/// [`evaluate`] with what the list knows about the row's relevance and
/// reviews.
// `membership` is a required argument on purpose: no caller can reach a
// status without the audience check (review R-H3).
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_ranked(
    prog: &Program,
    university_id: Option<&str>,
    input: &ProfileInput,
    school: Option<&School>,
    rule_row: Option<&EligibilityRule>,
    membership: &audience::Membership,
    relevance: Relevance,
    review: ReviewContext<'_>,
) -> Result<(f64, RecommendationItem), ExclusionReason> {
    evaluate_assumed(
        prog,
        university_id,
        input,
        school,
        rule_row,
        membership,
        relevance,
        review,
        &[],
    )
}

/// [`evaluate_ranked`] with `assumed` profile fields (`region_code`,
/// `enrollment_status`) the search read from the question, not from the
/// saved profile (arch review M3). A check they pass counts as unknown, at
/// check level, so the status, `verified`, the condition counts and the
/// reasons all follow from here; a check they fail still hides the row, as
/// the search runs under that reading.
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate_assumed(
    prog: &Program,
    university_id: Option<&str>,
    input: &ProfileInput,
    school: Option<&School>,
    rule_row: Option<&EligibilityRule>,
    membership: &audience::Membership,
    relevance: Relevance,
    review: ReviewContext<'_>,
    assumed: &[&str],
) -> Result<(f64, RecommendationItem), ExclusionReason> {
    let profile = structural_profile(input, school);
    // Rule leaves on `age` count it on the programme's reference days, as
    // the structural age check does ([`rule_engine::AgeBasis`]).
    let basis = rule_engine::AgeBasis::for_program(prog, mazimi_core::seoul_date(review.now));
    // Code overrides of a current review ([`overrides`]): an overridden
    // structural check is replaced by its replacement (or dropped), an
    // overridden compiled source condition is taken out of the rule row.
    let review_overrides: &[CodeOverride] = review
        .facts
        .and_then(|f| f.review.as_ref())
        .filter(|r| r.current)
        .map_or(&[], |r| r.code_overrides.as_slice());
    let (applied, admitting): (Vec<&CodeOverride>, Vec<&CodeOverride>) =
        if review_overrides.is_empty() {
            (Vec::new(), Vec::new())
        } else {
            let columns = CodeColumns::of(prog, rule_row.and_then(|r| r.hard_filter_json.as_ref()));
            let applied = overrides::applicable(review_overrides, &columns);
            // Read before the gate and the stripping below: the code rules
            // as they stand, for this profile.
            let admitting = overrides::admitting(
                prog,
                university_id,
                &profile,
                input,
                &applied,
                &columns,
                mazimi_core::seoul_date(review.now),
            );
            (applied, admitting)
        };
    let (checks, override_evals) = overrides::structural_gate(
        prog,
        university_id,
        &profile,
        input,
        &applied,
        mazimi_core::seoul_date(review.now),
    )?;
    let open_overrides: Vec<&CodeOverride> = applied
        .iter()
        .copied()
        .filter(|o| o.leaves_check(&checks))
        .collect();
    let mut checks = assume_checks(checks, assumed);
    // Who the row is reserved for is one more check (audience::membership):
    // the status never exceeds it, and a known outsider is hidden.
    checks.extend(membership.checks().iter().cloned());
    if let Some(reason) = structural::exclusion(&checks) {
        return Err(reason);
    }
    let mut override_evals: Vec<RuleEvalResult> = override_evals
        .into_iter()
        .map(|e| assume_eval(e, assumed))
        .collect();
    let code_targets: Vec<&CodeOverride> = applied
        .iter()
        .copied()
        .filter(|o| o.structural_kind().is_none())
        .collect();
    let stripped;
    let rule_row = if code_targets.is_empty() {
        rule_row
    } else {
        for o in &code_targets {
            if let Some(replacement) = &o.replacement {
                let evaluation = assume_eval(
                    overrides::evaluate_replacement(input, replacement, &basis),
                    assumed,
                );
                if evaluation.verdict == RuleVerdict::Fail {
                    return Err(o.exclusion());
                }
                override_evals.push(evaluation);
            }
        }
        stripped = rule_row.and_then(|row| strip_rule(row, &code_targets));
        stripped.as_ref()
    };
    let override_checks: Vec<&str> = open_overrides
        .iter()
        .map(|o| o.check_kind.as_str())
        .collect();
    // Listed through an exception: a reviewed override, or one the notice's
    // own text states (military service, work or study in the area).
    let override_exceptions: Vec<&str> = admitting
        .iter()
        .map(|o| o.target.as_str())
        .chain(
            checks
                .iter()
                .filter_map(|c| -> Option<&str> { c.exception_target() }),
        )
        .collect();
    let structural_pass = structural::combined(&checks) == RuleVerdict::Pass;
    // `None` = the programme states no such condition: nothing to claim.
    // A bare birth year leaves the 만나이 ambiguous by one year; the boundary
    // cohort stays visible as unknown and is asked to confirm the birth date.
    let status_of = |kind| {
        checks
            .iter()
            .find(|c| c.kind == kind && !c.exposure_only)
            .map(|c| c.status)
    };
    let shown = Shown {
        age: status_of(CheckKind::Age),
        region: status_of(CheckKind::Region),
    };
    let district = structural::district_check(prog, &profile).1;
    let signals = RankSignals {
        region_confirmed: district.is_some(),
        relevance: relevance.points(district),
    };
    // A coded income condition against the user's 기준 중위소득 band
    // ([`mazimi_core::income`]): a band wholly above the bound hides the row.
    // A band within the bound on a notice that names a status (수급자,
    // 차상위, …) stays Unknown with its own named check.
    let income_check = mazimi_core::income::check(
        prog,
        input.income_median_band.as_deref(),
        input.is_low_income_household,
    );
    let income = income_check.map(|c| c.verdict);
    if income == Some(RuleVerdict::Fail) {
        return Err(ExclusionReason::Income);
    }
    let income_answered = input
        .income_median_band
        .as_deref()
        .is_some_and(|band| band != rule_engine::INCOME_MEDIAN_UNKNOWN);
    // (label, the profile field that would answer it).
    let income_open: Option<(String, Option<&str>)> = income_check
        .filter(|c| c.verdict == RuleVerdict::Unknown)
        .map(|c| {
            if c.status_unconfirmed {
                (mazimi_core::income::STATUS_CHECK_LABEL.to_owned(), None)
            } else if income_answered {
                (explain_missing(mazimi_core::income::PROFILE_FIELD), None)
            } else {
                (
                    explain_missing(mazimi_core::income::ANSWER_FIELD),
                    Some(mazimi_core::income::ANSWER_FIELD),
                )
            }
        });
    let income_missing: Option<String> = income_open.as_ref().map(|(label, _)| label.clone());
    // An age no answer settles: the text gives another way in, or another age.
    let age_open = checks.iter().any(|c| {
        c.kind == CheckKind::Age
            && c.status == RuleVerdict::Unknown
            && c.missing_field.is_none()
            && !c.exception
    });
    // The predicate reads the same income check (audit M2): an open one
    // withholds "조건 확인됨" and is a remaining check.
    let list_checks: Vec<condition_review::ListCheck> = income_open
        .as_ref()
        .map(|(label, question)| condition_review::ListCheck {
            verdict: RuleVerdict::Unknown,
            kind: "income",
            label,
            question_id: *question,
        })
        .into_iter()
        .chain(age_open.then_some(condition_review::ListCheck {
            verdict: RuleVerdict::Unknown,
            kind: "age",
            label: overrides::exception_label("S-age"),
            question_id: None,
        }))
        .collect();
    let structural_missing: Vec<String> = checks
        .iter()
        .filter(|c| c.status != RuleVerdict::Pass)
        .filter_map(|c| match (c.missing_field, c.kind) {
            (Some(field), _) => Some(explain_missing(if field == "birth_year" {
                "age"
            } else {
                field
            })),
            // Reserved for a group the profile cannot confirm.
            (None, CheckKind::Audience) => Some(condition_review::labels::TARGET.to_owned()),
            // A national row for one kind of area: nothing to ask, a check left.
            (None, CheckKind::Region) => Some(explain_missing("region_code")),
            // The notice's district is not known: the user's answer cannot
            // settle it, reading the notice does.
            (None, CheckKind::District) => Some(explain_missing("city_code")),
            (None, _) => None,
        })
        .chain(income_missing)
        .collect();

    // The hard filter is a publication contract: malformed rules must fail
    // closed and an explicit contradiction must never be ranked back into the
    // result by a high soft score.
    let hard_eval = match rule_row.and_then(|row| row.hard_filter_json.as_ref().map(|h| (row, h))) {
        Some((rule_row, hard_filter_json)) => {
            let hard_node = match rule_engine::parse_rule_json(hard_filter_json) {
                Ok(node) => node,
                Err(error) => {
                    tracing::error!(
                        program_id = %prog.id,
                        eligibility_rule_id = %rule_row.id,
                        error = %error,
                        "Invalid hard eligibility filter; excluding program"
                    );
                    return Err(ExclusionReason::RuleUnavailable);
                }
            };
            let evaluation = assume_eval(rule_engine::evaluate(input, &hard_node, &basis), assumed);
            if evaluation.verdict == RuleVerdict::Fail {
                return Err(ExclusionReason::HardRule);
            }
            Some(evaluation)
        }
        None => None,
    };

    // `Some(None)` = the row's rule_json cannot be parsed: ranking falls back
    // inline and the row cannot be verified.
    let eval_result =
        rule_row.map(
            |rule_row| match rule_engine::parse_rule_json(&rule_row.rule_json) {
                Ok(node) => Some(assume_eval(
                    rule_engine::evaluate(input, &node, &basis),
                    assumed,
                )),
                Err(e) => {
                    tracing::warn!(
                        program_id = %prog.id,
                        error = %e,
                        "Failed to parse rule_json; falling back to inline scoring"
                    );
                    None
                }
            },
        );

    // A condition of the notice the profile contradicts is a failed
    // condition wherever the rule keeps it (audit 2026-12-09 #2): the row is
    // not for this user and leaves every personal list. Explore shows it
    // with its status ([`CardEligibility`]). A condition that only ranks is
    // written `"severity": "label"`: a contradiction reads as unknown.
    if let Some(Some(eval_result)) = &eval_result {
        if eval_result.verdict == RuleVerdict::Fail {
            return Err(ExclusionReason::HardRule);
        }
    }

    // Plan "verified conditions" §1.1: the reviewed rule and window join the
    // source rule and structural checks. Only reviewed facts of a current,
    // complete review hide a row.
    let source_rules: Vec<&RuleEvalResult> = hard_eval
        .iter()
        .chain(eval_result.iter().flatten())
        .chain(override_evals.iter())
        .collect();
    let stated = stated_conditions(
        input,
        &basis,
        &checks,
        income,
        rule_row,
        &override_evals,
        assumed,
    );
    let mut counts = ConditionCounts::default();
    for (_, verdict) in &stated {
        counts.add(*verdict);
    }
    let (youngest, oldest) = rule_engine::ages(input.birth_year, input.birth_date, &basis);
    let mut stated = with_named(stated, relevance.named);
    let unsaid = unsaid_exclusions(input, rule_row);
    stated.retain(|(key, verdict)| !(*verdict == RuleVerdict::Unknown && unsaid.contains(key)));
    stated.retain(|(key, verdict)| {
        *verdict != RuleVerdict::Pass
            || !(relevance.income_alone && *key == ConditionKey::Field("income")
                || relevance.child_outgrown && *key == ConditionKey::Field("children_count")
                || relevance.age_aside && *key == ConditionKey::Audience)
    });
    let mut place = place_among(&stated, eligibility_text::band_for(prog, youngest, oldest));
    if mazimi_core::income::leaves_recipients(prog, input.income_median_band.as_deref())
        && (income_answered || !relevance.listed)
    {
        place = place.max(Place::Open);
    }
    let facts = review.facts;
    let mut assessment = condition_review::assess(
        input,
        &ServeFacts {
            review: facts.and_then(|f| f.review.as_ref()),
            applicant: facts.and_then(|f| f.applicant),
            program_type: &prog.program_type,
            structural: &checks,
            source_rules: &source_rules,
            source_rule_error: matches!(eval_result, Some(None)),
            override_checks: &override_checks,
            override_exceptions: &override_exceptions,
            age_basis: &basis,
            list_checks: &list_checks,
            now: review.now,
        },
    );
    if let Some(reason) = assessment.hide {
        return Err(reason);
    }
    // A widened or dropped code rule leaves a check open. One that says
    // nothing of this profile does not, when the review leaves none either.
    let override_open = !open_overrides.is_empty()
        || (!applied.is_empty() && !assessment.remaining_checks.is_empty());
    // A reviewed rule read under an assumed field verified nothing.
    assessment.verified &= assumed.is_empty();
    let reviewed = facts.is_some_and(|f| f.review.is_some());

    let Some(rule_row) = rule_row else {
        // ── Fallback: inline scoring (no rules in DB) ──
        let (score, reasons, mut missing) = inline_score(prog, input, shown, signals, review.now);
        merge_labels(&mut missing, structural_missing);
        let mut item = build_item(
            prog,
            score.round() as i32,
            reasons,
            missing,
            "unknown",
            false,
        );
        apply_assessment(&mut item, assessment, reviewed, review.section_enabled);
        item.conditions = complete_counts(counts, &item, false);
        item.place = place;
        return Ok((score + ruleless_fit(prog, input, relevance), item));
    };

    let Some(Some(eval_result)) = eval_result else {
        // The hard-filter decision (when present) still stands; only the
        // non-blocking ranking falls back inline.
        let (score, reasons, mut missing) = inline_score(prog, input, shown, signals, review.now);
        if let Some(hard_eval) = &hard_eval {
            merge_missing_checks(&mut missing, hard_eval);
        }
        merge_labels(&mut missing, structural_missing);
        let mut item = build_item(
            prog,
            score.round() as i32,
            reasons,
            missing,
            "unknown",
            false,
        );
        apply_assessment(&mut item, assessment, reviewed, review.section_enabled);
        item.conditions = complete_counts(counts, &item, false);
        item.place = place;
        return Ok((score + ruleless_fit(prog, input, relevance), item));
    };

    let final_score =
        rule_engine::compute_final_score_with(&eval_result, prog, signals, review.now);
    let mut missing_checks = structural_missing;
    merge_missing_checks(&mut missing_checks, &eval_result);
    if let Some(hard_eval) = &hard_eval {
        merge_missing_checks(&mut missing_checks, hard_eval);
    }
    // A rule of the source's own codes alone checked nothing a reviewer read
    // in the notice (review M2). A rule the profile cannot answer (any
    // unknown leaf, hard or soft, a structural check or an override's
    // replacement) verified nothing either: the row ranks by score with the
    // unchecked ones.
    // The notice's own conditions were read into this rule.
    let notice_read = !rule_engine::source_codes_only(
        &rule_row.rule_json,
        rule_row.hard_filter_json.as_ref(),
        rule_row.created_by.as_deref(),
    ) && !auto_published_offer(prog);
    // The codes of a student award leave a graduate's answer open when they
    // add 석·박사; the answer still counts against it, as in `ruleless_fit`.
    let open_fit = if !notice_read
        && eval_result.verdict == RuleVerdict::Unknown
        && answered_against(prog, input, relevance)
    {
        0.0
    } else {
        open_fit(&eval_result, notice_read)
    };
    let verified = notice_read
        && eval_result.verdict == RuleVerdict::Pass
        && hard_eval
            .as_ref()
            .is_none_or(|e| e.verdict == RuleVerdict::Pass)
        && override_evals
            .iter()
            .all(|e| e.verdict == RuleVerdict::Pass)
        && structural_pass
        && income.is_none_or(|v| v == RuleVerdict::Pass)
        // A row listed through an override verified nothing, whatever rule
        // is left.
        // An auto-published corporate offer (shown as the official page's
        // own text) is never "조건 확인됨": its terms stay on that page
        // (`notice_read`).
        && !override_open;
    if !verified {
        // A failed condition hid the row above: what is left is open.
        missing_checks.insert(0, UNVERIFIED_CONDITIONS_LABEL.to_owned());
    }
    let status = if hard_eval
        .as_ref()
        .is_some_and(|e| e.verdict == RuleVerdict::Pass && !e.met_nothing())
        && eval_result.verdict == RuleVerdict::Pass
        && structural_pass
        && income.is_none_or(|v| v == RuleVerdict::Pass)
        && prog.program_type != "corporate_benefit"
        && !override_open
    {
        "pass"
    } else {
        "unknown"
    };
    let mut item = build_item(
        prog,
        final_score.round() as i32,
        eval_result.explain_reasons,
        missing_checks,
        status,
        verified,
    );
    apply_assessment(&mut item, assessment, reviewed, review.section_enabled);
    item.conditions = complete_counts(counts, &item, notice_read);
    item.place = place;
    Ok((final_score + open_fit, item))
}

/// `counts` with the notice's own conditions as one more unknown when they
/// were not all read: a row that is not "조건 확인됨" and has no rule read
/// from the notice (none, one of the source's codes alone, an auto-published
/// offer) or whose met checks fall short of a `pass` (no hard filter, an
/// override, a corporate offer).
/// So `all_met` is served only where the row is `pass` or "조건 확인됨", and
/// a row with no structured condition stays `none`.
fn complete_counts(
    mut counts: ConditionCounts,
    item: &RecommendationItem,
    notice_read: bool,
) -> ConditionCounts {
    // "조건 확인됨": a current, complete review read the notice.
    if item.verified {
        return counts;
    }
    let all_met = counts.conditions_met == counts.conditions_total;
    let pass = item.eligibility_status == "pass";
    if counts.conditions_total > 0 && (!notice_read || (all_met && !pass)) {
        counts.add(RuleVerdict::Unknown);
    }
    counts
}

/// `stated` and what the row's text names ([`Relevance::named`]), for the
/// row's place alone: the card counts only what the source codes. A field the
/// source codes too stays one condition, and an answer that confirms the text
/// settles a code nobody is asked about, and the check for whom the text
/// names when it is the only one. A "no" to the text is [`Place::AnotherWay`], decided with the place.
fn with_named(
    mut stated: Vec<(ConditionKey, RuleVerdict)>,
    named: [Option<(&'static str, RuleVerdict)>; 2],
) -> Vec<(ConditionKey, RuleVerdict)> {
    for (field, verdict) in named.into_iter().flatten() {
        let key = ConditionKey::Field(field);
        let audience = |(k, _): &(ConditionKey, RuleVerdict)| *k == ConditionKey::Audience;
        if field == "target_group"
            && verdict == RuleVerdict::Pass
            && stated.iter().filter(|c| audience(c)).count() == 1
        {
            stated.retain(|c| !audience(c));
        }
        match stated.iter_mut().find(|(k, _)| *k == key) {
            Some((_, coded)) if verdict == RuleVerdict::Pass => *coded = verdict,
            Some(_) => {}
            None if verdict != RuleVerdict::Fail => stated.push((key, verdict)),
            None => {}
        }
    }
    stated
}

/// The [`Place`] of a row whose `stated` conditions the profile does not
/// fail. An open means test (income, no home of one's own) is no open group:
/// whoever left it blank, or is within the bound and may hold the status the
/// notice names, may well get the benefit, so the row keeps the place its
/// other conditions give it.
fn place_among(stated: &[(ConditionKey, RuleVerdict)], ages: eligibility_text::AgeBand) -> Place {
    const MEANS: [&str; 4] = [
        "income",
        "income_bracket",
        "kosaf_support_bracket",
        "homeless_household",
    ];
    let field = |key: &ConditionKey| match key {
        ConditionKey::Field(name) => *name,
        _ => "",
    };
    if stated
        .iter()
        .any(|(key, verdict)| *verdict == RuleVerdict::Unknown && !MEANS.contains(&field(key)))
    {
        return Place::Open;
    }
    let met = |wanted: fn(&str) -> bool| {
        stated
            .iter()
            .filter(|(key, verdict)| *verdict == RuleVerdict::Pass && wanted(field(key)))
            .count()
    };
    let age = met(|field| field == "age") > 0;
    let widest = if ages.min.is_some() && ages.max.is_some() {
        AGE_GROUP_YEARS
    } else {
        ONE_SIDED_YEARS
    };
    let age_group = ages.max.unwrap_or(OLDEST).min(OLDEST) - ages.min.unwrap_or(0) <= widest;
    let others = met(|field| !matches!(field, "age" | "region"));
    match others + usize::from(age && age_group) {
        // An income code is read by the caller, which knows its bounds.
        0 if age
            && stated
                .iter()
                .all(|(key, verdict)| *verdict == RuleVerdict::Pass || field(key) == "income") =>
        {
            Place::ForMost
        }
        0 if age => Place::MeetsBroadly,
        0 => Place::General,
        1 => Place::Meets,
        _ => Place::MeetsSeveral,
    }
}

/// The age of majority.
const ADULT_AGE: i32 = 19;
/// From this age on, a parent's child is more likely grown up than small.
const GROWN_CHILD_AGE: i32 = 50;

/// Whether a student may still be at school: under age, unless at 18 a
/// university is stored. Nobody is asked which kind of school theirs is.
fn maybe_pupil(input: &ProfileInput, school: Option<&School>, age: Option<i32>) -> bool {
    match input.school_type.as_deref() {
        Some("high_school") => true,
        Some("college" | "university" | "graduate") => false,
        _ => {
            // The catalogue of schools holds part of the country.
            let university = school.is_some()
                || input
                    .school_name
                    .as_deref()
                    .is_some_and(|name| name.contains("대학") && !name.contains("고등학교"));
            age.is_some_and(|age| age < ADULT_AGE - 1 || age < ADULT_AGE && !university)
        }
    }
}

/// Where an age band without an upper limit is taken to end, and the widest
/// bands that still name an age group: with both ends stated 19 to 39 or 15
/// to 49, but not 18 to 55, which is whoever may work or have a child; with
/// one end, up to 39 or 50 and over.
const OLDEST: i32 = 90;
const AGE_GROUP_YEARS: i32 = 35;
const ONE_SIDED_YEARS: i32 = 40;

/// The [`Place`] of one catalogue row: `outside` and `demoted` as the lists
/// to browse read them, then its decision. `fails`: the user answered against
/// what they must hold, is outside the ages of the group a row is for, or is no
/// organisation.
/// `contradicted`: their answer contradicts the only state (a student, in a
/// job, without one) that the text names.
fn place_of(
    decision: &Result<(f64, RecommendationItem), ExclusionReason>,
    prog: &Program,
    outside: bool,
    demoted: Option<Place>,
    fails: bool,
    contradicted: bool,
) -> Place {
    let failed =
        matches!(decision, Err(reason) if hidden_status(*reason) == ConditionStatus::Failed);
    match (decision, demoted) {
        _ if outside => Place::Outside,
        (_, Some(_)) if failed => Place::DemotedFails,
        (_, Some(place)) => place,
        _ if contradicted => Place::Fails,
        (Ok((_, item)), None) => item.place,
        // A band that ends in childhood is the child's, not the applicant's.
        (Err(ExclusionReason::Age), None) if prog.max_age.is_some_and(|max| max < ADULT_AGE) => {
            Place::Open
        }
        (Err(_), None) if failed || fails => Place::Fails,
        (Err(_), None) => Place::Open,
    }
}

/// Whether children are the only group a row is for: by its stored verdict,
/// by the groups or the life stages its source names, or by an age band (the
/// one the user failed) that ends in childhood.
fn for_children_only(
    cached: &super::recommendation_cache::SnapshotRow,
    decision: &Result<(f64, RecommendationItem), ExclusionReason>,
) -> bool {
    let audience = &cached.audience;
    let of_children = match decision {
        Ok(_) => {
            cached.row.facts(None).youth_fit_verdict() == Some(youth_fit::Verdict::ChildOnly)
                || audience.small_child
                || !audience.groups.is_empty() && !audience.names_others
        }
        Err(reason) => *reason == ExclusionReason::Age,
    };
    of_children
        && audience
            .groups
            .iter()
            .chain(&audience.open_groups)
            .all(|group| *group == audience::Group::Child)
}

/// Whether a row for businesses or organisations is closed to this user, which
/// the lists and the card both ask: by a reviewer's word, or by a text that
/// names nobody they could be. The source's word for the applicant alone
/// leaves a row to check; so does a business without an answer about work.
fn closed_to_applicant(
    audience: &audience::Audience,
    applicant: Option<ReviewEffect>,
    input: &ProfileInput,
) -> bool {
    applicant == Some(ReviewEffect::Hide)
        || audience.named.excludes(input.employment_status.as_deref())
}

/// Whether the user's own answers close every way in the text names, and each
/// was read: what is not answered or could not be told leaves the row alone.
fn misses_every_way(
    cached: &super::recommendation_cache::SnapshotRow,
    input: &ProfileInput,
    profile: &AudienceProfile,
) -> bool {
    cached.audience.age_ways.others
        && profile.age.is_some_and(|oldest| {
            let youngest = profile.youngest_age.unwrap_or(oldest);
            eligibility_text::every_way_is_closed(&cached.row.program, input, youngest, oldest)
        })
}

/// Whether the user is known to be outside the group a row is reserved for
/// ([`audience::outside_group`], which the card and the recommendations read
/// too).
pub(super) fn outside_group(
    cached: &super::recommendation_cache::SnapshotRow,
    profile: &AudienceProfile,
) -> bool {
    audience::outside_group(&cached.audience, cached.row.facts(None).tier(), profile)
}

/// Whether an answer puts them there, which hides the row from the lists to
/// browse ([`audience::closed_by_answer`]); an age puts it last.
pub(super) fn closed_by_answer(
    cached: &super::recommendation_cache::SnapshotRow,
    profile: &AudienceProfile,
) -> bool {
    audience::closed_by_answer(&cached.audience, cached.row.facts(None).tier(), profile)
}

/// The stored verdict as it reads for this user. A row for disabled children
/// is one for children to somebody who is not disabled: a parent's "no" is
/// about themselves. An age rules nobody out of a row for old people that
/// others apply for ([`audience::Audience::others_apply`]).
fn verdict_for(
    verdict: youth_fit::Verdict,
    target: Option<youth_fit::Target>,
    audience: &audience::Audience,
    gate: youth_fit::GateProfile,
) -> youth_fit::Verdict {
    let of_children = !audience.groups.is_empty()
        && !audience.names_others
        && audience
            .groups
            .iter()
            .all(|group| *group == audience::Group::Child);
    if verdict == youth_fit::Verdict::DisabilityOnly
        && gate.has_disability == Some(false)
        && of_children
    {
        youth_fit::Verdict::ChildOnly
    } else if target == Some(youth_fit::Target::Elder)
        && gate.age.is_some()
        && (audience.others_apply || audience.family || audience.age_ways.others)
    {
        youth_fit::Verdict::Fit
    } else {
        verdict
    }
}

/// The place of a row that its stored verdict keeps out of the lists to
/// browse ([`youth_fit::recommendation_exclusion`]). A stated age settles a
/// row for the old, "no children" one for children; the other verdicts leave
/// something nobody asked.
pub(super) fn demoted_place(
    cached: &super::recommendation_cache::SnapshotRow,
    gate: youth_fit::GateProfile,
) -> Option<Place> {
    let facts = cached.row.facts(None);
    let mut tier = facts.tier()?;
    tier.verdict = verdict_for(tier.verdict, tier.target, &cached.audience, gate);
    let ages = facts.ages().with(cached.audience.childless);
    youth_fit::recommendation_exclusion(tier.verdict, tier.target, gate, ages, &[])?;
    let settled = match tier.verdict {
        youth_fit::Verdict::ChildOnly => gate.children_count == Some(0) && ages.needs_a_child(),
        _ => tier.target == Some(youth_fit::Target::Elder) && gate.age.is_some(),
    };
    Some(if settled {
        Place::DemotedFails
    } else {
        Place::Demoted
    })
}

/// The conditions of one row, one entry per condition: each structural
/// check, the income check, each top-level condition of the hard filter and
/// of the ranking rule (an `any` group is one condition with the group's
/// verdict), and each override replacement. Conditions on the same profile
/// field are one condition with the worse result (audit 2026-12-09 #5): a
/// rule leaf on `region_code` or `age` is the structural region or age check
/// read again, and the same condition in both rules counts once. A condition
/// that only leaves people out (`"exclusion": true`) counts for those alone.
fn stated_conditions(
    input: &impl rule_engine::EligibilityProfile,
    basis: &rule_engine::AgeBasis,
    checks: &[structural::StructuralCheck],
    income: Option<RuleVerdict>,
    rule_row: Option<&EligibilityRule>,
    replacements: &[RuleEvalResult],
    assumed: &[&str],
) -> Vec<(ConditionKey, RuleVerdict)> {
    fn rank(verdict: RuleVerdict) -> u8 {
        match verdict {
            RuleVerdict::Pass => 0,
            RuleVerdict::Unknown => 1,
            RuleVerdict::Fail => 2,
        }
    }
    let mut conditions: Vec<(ConditionKey, RuleVerdict)> = Vec::new();
    let mut add = |key: ConditionKey, verdict: RuleVerdict| match conditions
        .iter_mut()
        .find(|(k, _)| *k == key && !matches!(key, ConditionKey::Audience | ConditionKey::Distinct))
    {
        Some((_, seen)) if rank(verdict) > rank(*seen) => *seen = verdict,
        Some(_) => {}
        None => conditions.push((key, verdict)),
    };
    // A check that only decides who sees the row is no condition of it.
    for check in checks.iter().filter(|check| !check.exposure_only) {
        add(ConditionKey::of_check(check.kind), check.status);
    }
    if let Some(verdict) = income {
        add(ConditionKey::Field("income"), verdict);
    }
    let trees = rule_row.into_iter().flat_map(|row| {
        row.hard_filter_json
            .iter()
            .chain(std::iter::once(&row.rule_json))
    });
    for condition in trees.flat_map(|tree| rule_engine::top_level_conditions(Some(tree))) {
        let Ok(node) = rule_engine::parse_rule_json(condition) else {
            continue;
        };
        let evaluation = assume_eval(rule_engine::evaluate(input, &node, basis), assumed);
        if evaluation.met_nothing() {
            continue;
        }
        add(ConditionKey::of_rule(condition), evaluation.verdict);
    }
    for replacement in replacements {
        add(ConditionKey::Distinct, replacement.verdict);
    }
    conditions
}

/// The conditions that only leave people out (`"exclusion": true`) and that no
/// answer speaks of. The card asks for the answer; silence puts no row behind.
fn unsaid_exclusions(
    input: &impl rule_engine::EligibilityProfile,
    rule_row: Option<&EligibilityRule>,
) -> Vec<ConditionKey> {
    let conditions: Vec<&Value> = rule_row
        .into_iter()
        .flat_map(|row| row.hard_filter_json.iter().chain([&row.rule_json]))
        .flat_map(|tree| rule_engine::top_level_conditions(Some(tree)))
        .collect();
    let excludes = |condition: &Value| condition["exclusion"] == Value::Bool(true);
    let asked: Vec<ConditionKey> = conditions
        .iter()
        .filter(|condition| !excludes(condition))
        .map(|condition| ConditionKey::of_rule(condition))
        .collect();
    conditions
        .into_iter()
        .filter(|condition| {
            excludes(condition)
                && condition["field"]
                    .as_str()
                    .is_some_and(|field| input.eligibility_candidates(field).is_none())
        })
        .map(ConditionKey::of_rule)
        .filter(|key| !asked.contains(key))
        .collect()
}

/// What makes two conditions of one row the same condition.
#[derive(Debug, Clone, PartialEq)]
enum ConditionKey {
    /// The profile field the condition reads ([`counted_field`]).
    Field(&'static str),
    /// A rule condition over several fields, by its content (weight aside).
    Rule(Value),
    /// A group the text names ([`CheckKind::Audience`]), never merged.
    Audience,
    /// Never merged (an override replacement).
    Distinct,
}

impl ConditionKey {
    fn of_check(kind: CheckKind) -> Self {
        match kind {
            CheckKind::Age => Self::Field("age"),
            CheckKind::Region | CheckKind::District => Self::Field("region"),
            CheckKind::School => Self::Field("school"),
            CheckKind::Enrollment => Self::Field("enrollment_status"),
            CheckKind::Audience => Self::Audience,
        }
    }

    /// A leaf, or a group whose leaves all read one field, is that field's
    /// condition; any other group is itself.
    fn of_rule(condition: &Value) -> Self {
        fn fields(node: &Value, out: &mut BTreeSet<&'static str>) -> bool {
            if let Some(field) = node.get("field").and_then(Value::as_str) {
                out.insert(counted_field(field));
                return true;
            }
            let children = node
                .get("all")
                .or_else(|| node.get("any"))
                .and_then(Value::as_array);
            children.is_some_and(|c| !c.is_empty() && c.iter().all(|child| fields(child, out)))
        }
        let mut seen = BTreeSet::new();
        match (fields(condition, &mut seen), seen.len()) {
            (true, 1) => Self::Field(seen.pop_first().expect("one field")),
            _ => {
                let mut key = condition.clone();
                if let Some(object) = key.as_object_mut() {
                    object.remove("weight");
                }
                Self::Rule(key)
            }
        }
    }
}

/// The condition a rule field states, as the structural checks name it:
/// residence (`region_code`, `region`, `city_code`), age (`age`,
/// `birth_year`), the 기준 중위소득 band; any other field is its own.
fn counted_field(field: &str) -> &'static str {
    match field {
        "region_code" | "region" | "city_code" => "region",
        "age" | "birth_year" => "age",
        "income_median_pct" => "income",
        "school_name" => "school",
        other => rule_engine::field_spec(other).map_or("other", |spec| spec.name),
    }
}

/// Whether a rule or check field is one of the `assumed` profile fields.
fn assumed_field(assumed: &[&str], field: &str) -> bool {
    assumed
        .iter()
        .any(|a| *a == field || (*a == "region_code" && matches!(field, "region" | "city_code")))
}

/// Structural checks with a pass on an assumed field read as unknown.
fn assume_checks(
    mut checks: Vec<structural::StructuralCheck>,
    assumed: &[&str],
) -> Vec<structural::StructuralCheck> {
    for check in &mut checks {
        let field = match check.kind {
            CheckKind::Region | CheckKind::District => "region_code",
            CheckKind::Enrollment => "enrollment_status",
            CheckKind::Age | CheckKind::School | CheckKind::Audience => continue,
        };
        if check.status == RuleVerdict::Pass && assumed_field(assumed, field) {
            check.status = RuleVerdict::Unknown;
        }
    }
    checks
}

/// A rule evaluation with its passes on assumed fields taken out: a tree
/// that passed through one is unknown, and their reasons are not stated.
fn assume_eval(mut e: RuleEvalResult, assumed: &[&str]) -> RuleEvalResult {
    if assumed.is_empty() {
        return e;
    }
    let before = e.matched_rules.len();
    e.matched_rules
        .retain(|d| !assumed_field(assumed, &d.field));
    if e.matched_rules.len() < before && e.verdict == RuleVerdict::Pass {
        e.verdict = RuleVerdict::Unknown;
    }
    e.explain_reasons
        .retain(|r| !assumed.iter().any(|f| mazimi_core::is_reason_for(f, r)));
    e
}

/// `row` without the source conditions the `C-` overrides target, in both
/// the hard filter and the ranking rule; `None` when nothing is left.
fn strip_rule(row: &EligibilityRule, targets: &[&CodeOverride]) -> Option<EligibilityRule> {
    let hard = overrides::strip_targets(row.hard_filter_json.as_ref(), targets);
    let soft = overrides::strip_targets(Some(&row.rule_json), targets);
    let rule_json = soft.or_else(|| hard.clone())?;
    let mut out = row.clone();
    out.rule_json = rule_json;
    out.hard_filter_json = hard;
    Some(out)
}

/// Put the predicate's result on a listed item. `window` is always set,
/// `verified` only while the section is enabled. While the section is enabled a verified row is also `pass`
/// with nothing missing: the conjunction it rests on passed every leaf (with
/// no hard filter, today's status rule alone would say `unknown`). With the
/// section off it keeps today's status and checks. A reviewed row that is not
/// verified lists its remaining checks first in `missing_checks`, for old
/// clients; an unreviewed row keeps its `missing_checks` as before. A row
/// with an [`overrides::EXCEPTION_KIND`] check has its `match_score` capped
/// at [`EXCEPTION_SCORE_CAP`].
fn apply_assessment(
    item: &mut RecommendationItem,
    assessment: Assessment,
    reviewed: bool,
    section_enabled: bool,
) {
    item.district_scope_pending = assessment.district_scope_pending;
    // The right sido alone is not the residence condition met.
    if assessment.district_scope_pending {
        item.reasons
            .retain(|reason| !mazimi_core::is_residence_reason(reason));
    }
    item.window = assessment.window;
    // The only eligibility claim a client may rest on: none while the
    // section is off (review 2026-10-21 M2).
    item.verified = section_enabled && assessment.verified;
    if assessment.verified {
        if section_enabled {
            item.eligibility_status = "pass".to_owned();
            item.conditions_verified = true;
            item.missing_checks.clear();
        }
    } else if reviewed {
        let mut merged: Vec<String> = Vec::new();
        for label in assessment
            .remaining_checks
            .iter()
            .map(|check| check.label.clone())
            .chain(item.missing_checks.drain(..))
        {
            if !merged.contains(&label) {
                merged.push(label);
            }
        }
        item.missing_checks = merged;
    }
    item.remaining_checks = assessment.remaining_checks;
    // Listed only on the notice's exception to a code rule: never a "보통"
    // or better match badge, whatever the ranking rule scored.
    if item
        .remaining_checks
        .iter()
        .any(|check| check.kind == overrides::EXCEPTION_KIND)
    {
        item.match_score = item.match_score.min(EXCEPTION_SCORE_CAP);
    }
}

/// Highest `match_score` of a row listed only through a code override: below
/// the clients' "보통" badge cutoff (50), so it shows as "낮음". Only the shown
/// score is capped; the ranking score is not (such rows already rank last).
const EXCEPTION_SCORE_CAP: i32 = 49;

/// Structural verdicts an explanation may cite. `None` = the programme has
/// no such condition, so no sentence may claim it was met.
#[derive(Debug, Clone, Copy)]
struct Shown {
    age: Option<RuleVerdict>,
    region: Option<RuleVerdict>,
}

fn merge_labels(target: &mut Vec<String>, labels: Vec<String>) {
    for label in labels {
        if !target.contains(&label) {
            target.push(label);
        }
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Build a `RecommendationItem` from a program and pre-computed fields.
fn build_item(
    prog: &Program,
    score: i32,
    reasons: Vec<String>,
    missing_checks: Vec<String>,
    eligibility_status: &str,
    conditions_verified: bool,
) -> RecommendationItem {
    let paid = mazimi_core::pays_support(&prog.program_type);
    RecommendationItem {
        conditions_verified,
        verified: false,
        remaining_checks: Vec::new(),
        district_scope_pending: false,
        window: None,
        eligibility_status: eligibility_status.to_owned(),
        program_id: prog.id,
        title: prog.title.clone(),
        title_display: mazimi_core::title_display::title_display(&prog.title),
        program_type: prog.program_type.clone(),
        summary_display: card_summary(prog.summary.as_deref()),
        provider_name: prog.provider_name.clone(),
        company_name: prog.company_name.clone(),
        match_score: score.min(100),
        // A corporate offer's amounts are no support money (review
        // 2026-10-21 H2): a client summing items must not add them.
        benefit_amount_monthly: prog.benefit_amount_monthly.filter(|_| paid),
        benefit_amount_semester: prog.benefit_amount_semester.filter(|_| paid),
        // Calendar date in Korea of the last second still open: an end at
        // 24:00 KST (00:00 of the next day) is that day's deadline, not the
        // next day's, and a KST date is never read as UTC.
        deadline: prog
            .deadline_date()
            .map(|d| d.format("%Y-%m-%d").to_string()),
        reasons,
        missing_checks,
        official_url: super::program_content::display_notice(prog),
        application_method: prog.application_method.clone(),
        submission_documents: prog.submission_documents.clone(),
        screening_method: prog.screening_method.clone(),
        evidence: Vec::new(),
        categories: Default::default(),
        conditions: Default::default(),
        place: Default::default(),
    }
}

/// Longest card body sent per item: the card shows two lines, and the
/// recommendation list is not paged.
const CARD_SUMMARY_CHARS: usize = 160;

/// The programme summary cleaned for display and capped for the card.
fn card_summary(summary: Option<&str>) -> Option<String> {
    let text = mazimi_core::display_text::normalize(summary).display?;
    if text.chars().count() <= CARD_SUMMARY_CHARS {
        return Some(text);
    }
    let cut: String = text.chars().take(CARD_SUMMARY_CHARS - 1).collect();
    Some(format!("{}…", cut.trim_end()))
}

/// Merge missing fields from one evaluation without duplicating labels when a
/// condition appears in both the hard filter and the ranking rule.
fn merge_missing_checks(target: &mut Vec<String>, evaluation: &RuleEvalResult) {
    let mut labels: BTreeSet<String> = target.iter().cloned().collect();
    labels.extend(
        evaluation
            .unknown_rules
            .iter()
            .map(|detail| explain_missing(&detail.field)),
    );
    *target = labels.into_iter().collect();
}

/// Ranking for programs without an evaluable `eligibility_rules` row. Uses
/// the rule formula with no eligibility evidence; the list ranks these
/// between confirmed and contradicted rows ([`open_fit`]).
///
/// Returns `(score, reasons, missing_checks)`. Reasons only state what a
/// structural check actually passed: no sentence for a condition the
/// programme does not have, and never a target group. `missing_checks`
/// opens with [`UNVERIFIED_CONDITIONS_LABEL`]; `preview_on` later puts
/// [`INDIRECT_NOTE`] before it on a reviewed `indirect` row.
fn inline_score(
    prog: &Program,
    input: &ProfileInput,
    shown: Shown,
    signals: RankSignals,
    now: DateTime<Utc>,
) -> (f64, Vec<String>, Vec<String>) {
    let mut reasons: Vec<String> = Vec::new();
    let mut missing: Vec<String> = vec![UNVERIFIED_CONDITIONS_LABEL.to_owned()];

    // Only a regional programme is "for residents of" the user's sido; one
    // listing every sido is nationwide.
    if shown.region == Some(RuleVerdict::Pass) && regional(prog) {
        let region =
            mazimi_core::canonical_region_code(&input.region_code).unwrap_or(&input.region_code);
        reasons.push(format!(
            "{}{}에 맞아요.",
            mazimi_core::region_label(region),
            mazimi_core::RESIDENCE_REASON_STEM
        ));
    }

    match shown.age {
        Some(RuleVerdict::Pass) => reasons.push("현재 연령 조건에 맞아요.".to_string()),
        // Asked only while the date of birth is missing (review R-L1).
        Some(RuleVerdict::Unknown) if input.birth_date.is_none() => {
            missing.push(explain_missing("age"))
        }
        Some(RuleVerdict::Unknown) => {}
        Some(RuleVerdict::Fail) | None => {}
    }

    if let Some(deadline) = prog.effective_deadline() {
        let days_left = mazimi_core::days_until(deadline, now);
        if days_left <= 0 {
            reasons.push("오늘 마감이에요! 서두르세요.".to_string());
        } else if days_left <= 30 {
            reasons.push(format!("마감이 {days_left}일 남았어요! 서두르세요."));
        }
    }

    // No question here a row does not ask: a scholarship's income or
    // enrollment condition is the field its rule or structural check reads
    // (client audit R-H1), never a hard-coded 소득분위.

    (
        rule_engine::compute_final_score_with(&no_evidence(), prog, signals, now),
        reasons,
        missing,
    )
}

/// The evaluation of a row with no evaluable rule: nothing met, nothing
/// contradicted.
fn no_evidence() -> RuleEvalResult {
    RuleEvalResult {
        verdict: RuleVerdict::Unknown,
        matched_rules: Vec::new(),
        failed_rules: Vec::new(),
        unknown_rules: Vec::new(),
        match_percentage: 0.0,
        contradicted_percentage: 0.0,
        explain_reasons: Vec::new(),
    }
}

/// [`rule_engine::RankWeights::open_fit_points`] under the process's weights.
fn open_fit(evaluation: &RuleEvalResult, notice_read: bool) -> f64 {
    rule_engine::RankWeights::current().open_fit_points(evaluation, notice_read)
}

/// The ranking's fit of a row with no evaluable rule: open, or, for an award
/// for students ([`audience::student_award`]), what the user's own answer
/// says: a student earns what the source's own codes naming students would,
/// a graduate nothing, as for a contradicted condition. The other interests
/// of [`persona`] are no condition of their programmes: a housing row does
/// not ask for a tenant, nor an employment row (which may pay an employer)
/// for a job seeker.
fn ruleless_fit(prog: &Program, input: &ProfileInput, relevance: Relevance) -> f64 {
    if answered_against(prog, input, relevance) {
        return 0.0;
    }
    if audience::student_award(&prog.program_type, &prog.title) && persona(input).student {
        let weights = rule_engine::RankWeights::current();
        return weights.fit * weights.fit_codes;
    }
    open_fit(&no_evidence(), false)
}

/// Whether the user's own answer contradicts what the row's name or first
/// sentence says of who it is for: an award for students and a graduate, or
/// an age band the user is outside of. Prose settles nothing, so this only
/// ranks.
fn answered_against(prog: &Program, input: &ProfileInput, relevance: Relevance) -> bool {
    relevance.outside_ages
        || (input.enrollment_status.as_deref() == Some("graduated")
            && !persona(input).student
            && audience::student_award(&prog.program_type, &prog.title))
}

/// Human-readable Korean label for a missing profile field (used in the
/// rule-engine path where `unknown_rules` contains field names). Shares the
/// label table with the predicate's remaining checks.
fn explain_missing(field: &str) -> String {
    condition_review::profile_label(field)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`audience_gate`] with no stored tier, membership reduced to its
    /// number of checks.
    fn gate(
        text: &AudienceText,
        profile: &AudienceProfile,
        scope: RecommendScope,
    ) -> Result<(bool, usize), ExclusionReason> {
        audience_gate(audience::classify(text), None, false, None, profile, scope)
            .map(|(youth, m)| (youth, m.checks().len()))
    }
    use serde_json::json;

    const ALL_SIDOS: [&str; 17] = [
        "busan",
        "chungbuk",
        "chungnam",
        "daegu",
        "daejeon",
        "gangwon",
        "gwangju",
        "gyeongbuk",
        "gyeonggi",
        "gyeongnam",
        "incheon",
        "jeju",
        "jeonbuk",
        "jeonnam",
        "sejong",
        "seoul",
        "ulsan",
    ];

    fn program(
        title: &str,
        regions: Option<Vec<&str>>,
        ages: (Option<i32>, Option<i32>),
    ) -> Program {
        let now = Utc::now();
        // A regional fixture is collected as the whole sido unless a test
        // sets its districts (or `None`, not collected).
        let districts = regions.as_ref().map(|_| Vec::<String>::new());
        serde_json::from_value(json!({
            "region_districts": districts,
            "id": Uuid::new_v4(), "program_type": "benefit", "source_type": "gov_benefits",
            "source_id": null, "title": title, "summary": null, "provider_name": null,
            "official_url": null, "program_status": "active", "application_start_at": null,
            "application_end_at": null, "benefit_amount_monthly": null,
            "benefit_amount_semester": null, "benefit_amount_once": null, "region_scope": null,
            "school_scope": null, "tags": null, "raw_payload": null, "normalized_payload": null,
            "min_age": ages.0, "max_age": ages.1, "regions": regions, "deadline_at": null,
            "is_active": true, "last_synced_at": null, "created_at": now, "updated_at": now,
            "company_name": null, "company_logo_url": null, "benefit_category": null,
            "provider_kind": null, "application_steps": null, "application_method": null,
            "submission_documents": null, "screening_method": null
        }))
        .unwrap()
    }

    /// A row that says nothing.
    fn marked_row() -> CatalogueRow {
        CatalogueRow {
            program: program("생활 지원", None, (None, None)),
            university_id: None,
            gate: Default::default(),
            categories: Default::default(),
            reach: None,
            provision_kind: None,
            provision_monthly: None,
            names_everybody: false,
            names_pupils: false,
            names_students: false,
            marked_people: Vec::new(),
            marked_households: Vec::new(),
            child_until: None,
            participation: false,
        }
    }

    /// Rows of every mix of what the sources mark, as the list holds them.
    fn marked_snapshot() -> super::super::recommendation_cache::Snapshot {
        use super::super::recommendation_cache::{Snapshot, SnapshotRow};
        let text = |s: &str| (!s.is_empty()).then(|| s.to_owned());
        let list = |s: &str| -> Vec<String> {
            s.split(',')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect()
        };
        let mut rows = Vec::new();
        let mut rules = HashMap::new();
        let mut add =
            |program: Program, gate: GateColumns, marks: [&str; 2], child, reach, kind: &str| {
                if child == Some(12) {
                    let rule = json!({"id": Uuid::new_v4(), "program_id": program.id, "version": 1,
                    "rule_json": {"all": [{"op": "gte", "field": "children_count", "value": 1,
                        "origin": "source_codes", "weight": 20, "severity": "label"}]},
                    "hard_filter_json": null, "explain_json": null, "created_by": null,
                    "reviewed_by": null, "compiled_at": null,
                    "created_at": Utc::now(), "updated_at": Utc::now()});
                    let rule: EligibilityRule = serde_json::from_value(rule).unwrap();
                    rules.insert(program.id, std::sync::Arc::new(rule));
                }
                let row = CatalogueRow {
                    program,
                    gate,
                    reach: Some(reach),
                    provision_kind: Some(kind.to_owned()),
                    marked_people: list(marks[0]),
                    marked_households: list(marks[1]),
                    child_until: child,
                    ..marked_row()
                };
                rows.push(std::sync::Arc::new(SnapshotRow::of(row, String::new())));
            };
        for (reach, kind) in [(100, "direct"), (100, "service"), (50, "direct")] {
            for tags in [
                "",
                "저소득",
                "장애인",
                "다자녀,한부모·조손",
                "장애인,저소득",
            ] {
                for stages in [
                    "",
                    "영유아",
                    "영유아,임신 · 출산",
                    "영유아,아동,청소년",
                    "아동,청소년,청년",
                    "청년,중장년,노년",
                    "노년",
                ] {
                    let mut row = program("생활 지원", None, (None, None));
                    row.source_type = "national_welfare".into();
                    let gate = GateColumns {
                        target_tags: text(tags),
                        life_stages: text(stages),
                        ..Default::default()
                    };
                    add(row, gate, ["", ""], None, reach, kind);
                }
            }
            for people in [
                "",
                "worker",
                "job_seeker",
                "patient",
                "disabled,patient",
                "elementary_student",
            ] {
                for (households, min_age) in [("", None), ("multi_child", None), ("", Some(19))] {
                    for bands in [&[][..], &["0-50"], &["0-50", "51-75"]] {
                        for child in [None, Some(1), Some(12), Some(18)] {
                            for target in
                                ["", "수급자 중 다음 세대\n- 노인\n- 영유아\n- 중증질환자"]
                            {
                                let mut row = program("생활 지원", None, (min_age, None));
                                row.normalized_payload = Some(json!({"income_median_bands": bands,
                                    "income_recipient_text": target.contains("수급자"),
                                    "income_bound_text": (bands.len() > 1).then_some([" 75% 이하 가구"])}));
                                let gate = GateColumns {
                                    audience_target: text(target),
                                    applicant_kinds: text("개인"),
                                    ..Default::default()
                                };
                                add(row, gate, [people, households], child, reach, kind);
                            }
                        }
                    }
                }
            }
        }
        Snapshot {
            generation: 1,
            index: rows
                .iter()
                .enumerate()
                .map(|(i, row)| (row.row.program.id, i))
                .collect(),
            rows,
            copies: HashMap::new(),
            rules,
            reviews: HashMap::new(),
            overrides: HashMap::new(),
            applicant: HashMap::new(),
            hydration: Default::default(),
        }
    }

    /// Nobody is asked which school they go to: a row for university students
    /// is met from 19 on, at 18 only with a university named, and else left to
    /// check, never refused.
    #[test]
    fn a_pupil_is_no_university_student() {
        let mut snapshot = marked_snapshot();
        let mut program = program("대학생 근로장학금 지원", None, (None, None));
        program.source_type = "national_welfare".into();
        let row = CatalogueRow {
            program,
            gate: GateColumns {
                audience_target: Some(
                    "국내 대학의 재학생을 대상으로 합니다. (입학예정자 포함)".into(),
                ),
                ..Default::default()
            },
            ..marked_row()
        };
        let row = super::super::recommendation_cache::SnapshotRow::of(row, String::new());
        snapshot.rows = vec![std::sync::Arc::new(row)];
        let year = mazimi_core::seoul_year(Utc::now());
        for (age, school, place) in [
            (17, None, Place::Open),
            (17, Some("부산대학교"), Place::Open),
            (18, None, Place::Open),
            (18, Some("부산고등학교"), Place::Open),
            (18, Some("부산대학교"), Place::Meets),
            (19, None, Place::Meets),
            (24, None, Place::Meets),
        ] {
            let input: ProfileInput = serde_json::from_value(json!({
                "birth_year": year - age, "birth_date": format!("{}-01-01", year - age),
                "region_code": "seoul", "enrollment_status": "enrolled", "school_name": school,
            }))
            .unwrap();
            let scope = RecommendScope::All;
            let list =
                evaluate_snapshot(&snapshot, &input, None, scope, &[], &[], Utc::now(), false);
            assert_eq!(list.places, [place], "{age}, {school:?}");
            assert_eq!(list.items.len(), 1);
        }
    }

    /// Over rows of every mix of marks and people of every age: an answer that
    /// contradicts nothing lowers no row, and an income lifts none whose group
    /// is not theirs.
    #[test]
    fn a_fitting_answer_lowers_no_row_and_lifts_only_for_whom_the_row_is() {
        let snapshot = marked_snapshot();
        let places = |age: i32, answers: &[(&str, serde_json::Value)]| {
            let mut person = json!({"birth_year": mazimi_core::seoul_year(Utc::now()) - age,
                "region_code": "seoul"});
            for (field, answer) in answers {
                person[field] = answer.clone();
            }
            let input: ProfileInput = serde_json::from_value(person).unwrap();
            let scope = RecommendScope::All;
            evaluate_snapshot(&snapshot, &input, None, scope, &[], &[], Utc::now(), false).places
        };
        let row = |i: usize| (&snapshot.rows[i].marks, &snapshot.rows[i].audience.stages);
        let poor = ("income_median_band", json!("le50"));
        let mut lifted = 0;
        for age in [17, 22, 30, 38, 44, 47, 55, 63, 72, 80] {
            for known in [
                vec![],
                vec![("children_count", json!(1))],
                vec![poor.clone()],
            ] {
                let before = places(age, &known);
                for answer in [
                    poor.clone(),
                    ("children_count", json!(1)),
                    ("children_count", json!(3)),
                    ("employment_status", json!("employed")),
                    ("employment_status", json!("unemployed")),
                    ("has_disability", json!(true)),
                ] {
                    if known.iter().any(|(field, _)| *field == answer.0) {
                        continue;
                    }
                    let after = places(age, &[known.clone(), vec![answer.clone()]].concat());
                    for (i, (before, after)) in before.iter().zip(&after).enumerate() {
                        assert!(
                            after.order() <= before.order(),
                            "{age}, {known:?}, {answer:?}: {before:?} -> {after:?}, {:?}",
                            row(i)
                        );
                        lifted += i32::from(after.order() < before.order());
                        // Nobody is asked about an illness: the income
                        // counts only where the source codes one.
                        if answer == poor && known.is_empty() && row(i).0.people() == ["patient"] {
                            let coded =
                                mazimi_core::income::condition(&snapshot.rows[i].row.program);
                            assert!(
                                after == before || coded.is_some(),
                                "{age}: {before:?} -> {after:?}, {:?}",
                                row(i)
                            );
                        }
                    }
                }
            }
        }
        assert!(lifted > 1000, "{lifted}");
    }

    fn input(region: &str, city: Option<&str>) -> ProfileInput {
        serde_json::from_value(json!({
            "birth_year": mazimi_core::seoul_year(Utc::now()) - 24,
            "region_code": region, "city_code": city
        }))
        .unwrap()
    }

    fn passing_rule() -> EligibilityRule {
        let node = json!({"field": "region_code", "op": "eq", "value": "busan"});
        serde_json::from_value(json!({
            "id": Uuid::new_v4(), "program_id": Uuid::nil(), "rule_json": node,
            "hard_filter_json": node, "version": 1,
            "created_at": Utc::now(), "updated_at": Utc::now()
        }))
        .unwrap()
    }

    fn listed(p: &Program, i: &ProfileInput, rule: Option<&EligibilityRule>) -> RecommendationItem {
        evaluate(p, None, i, None, rule).expect("listed").1
    }

    /// The card body and subtitle (Figma 34065:2930) come with the item, so a
    /// list never builds a sentence from the match reasons in their place.
    #[test]
    fn item_carries_the_card_summary_and_provider() {
        let mut p = program("청년 월세", None, (None, None));
        p.summary = Some("  월세를\n지원합니다.  ".into());
        p.provider_name = Some("부산광역시".into());
        let item = build_item(&p, 10, vec![], vec![], "unknown", false);
        assert_eq!(item.provider_name.as_deref(), Some("부산광역시"));
        assert_eq!(item.company_name, None);
        let summary = item.summary_display.expect("summary");
        assert!(
            summary.starts_with("월세를") && !summary.ends_with(' '),
            "{summary}"
        );
        let mut long = program("긴 요약", None, (None, None));
        long.summary = Some("가".repeat(500));
        let capped = build_item(&long, 10, vec![], vec![], "unknown", false)
            .summary_display
            .expect("capped");
        assert_eq!(capped.chars().count(), CARD_SUMMARY_CHARS);
        assert!(capped.ends_with('…'));
        let empty = build_item(
            &program("빈 요약", None, (None, None)),
            10,
            vec![],
            vec![],
            "unknown",
            false,
        );
        assert_eq!(empty.summary_display, None);
        let wire = serde_json::to_value(&empty).unwrap();
        assert!(
            wire.get("summary_display").is_none() && wire.get("provider_name").is_none(),
            "absent fields are omitted"
        );
    }

    /// F6.5 and audit 2026-12-09 #5: one entry per condition; total = met +
    /// unknown + failed. A rule leaf on a field a structural check reads
    /// (`region_code` here) is that check, not a second condition.
    #[test]
    fn condition_counts_cover_every_evaluated_check_once() {
        let year = mazimi_core::seoul_year(Utc::now());
        let tuple = |c: ConditionCounts| {
            (
                c.conditions_total,
                c.conditions_met,
                c.conditions_unknown,
                c.conditions_failed,
            )
        };
        // Age band (birth year in the boundary → unknown), region (pass, and
        // the rule leaf on region_code in both rules is the same check),
        // income (unknown). The old count (4, 2, 2, 0) read the region twice.
        let mut p = program("청년 월세", Some(vec!["busan"]), (Some(19), Some(34)));
        p.normalized_payload = Some(json!({"income_median_bands": ["0-50"]}));
        let mut i = input("busan", None);
        i.birth_year = year - 35;
        let item = listed(&p, &i, Some(&passing_rule()));
        assert_eq!(tuple(item.conditions), (3, 1, 2, 0));
        // Two leaves on one field (an age band written as two leaves) are
        // one condition, and an `any` over one field is that field.
        let band = json!({"all": [
            {"field": "age", "op": "gte", "value": 19},
            {"field": "age", "op": "lte", "value": 39},
            {"any": [{"field": "region_code", "op": "eq", "value": "seoul"},
                     {"field": "region_code", "op": "eq", "value": "busan"}]}]});
        let rule: EligibilityRule = serde_json::from_value(json!({
            "id": Uuid::new_v4(), "program_id": Uuid::nil(), "rule_json": band,
            "hard_filter_json": band, "version": 1,
            "created_at": Utc::now(), "updated_at": Utc::now()
        }))
        .unwrap();
        let plain = program("부산 지원", Some(vec!["busan"]), (None, None));
        let mut adult = input("busan", None);
        adult.birth_date = chrono::NaiveDate::from_ymd_opt(year - 25, 1, 1);
        let item = listed(&plain, &adult, Some(&rule));
        assert_eq!(item.eligibility_status, "pass", "{item:?}");
        assert_eq!(tuple(item.conditions), (2, 2, 0, 0));
        assert_eq!(
            item.conditions.status(),
            mazimi_core::models::ConditionStatus::AllMet { met: 2, total: 2 }
        );
        // A soft (ranking) leaf the profile contradicts hides the row
        // (audit 2026-12-09 #2); it is never a listed "failed" count.
        let hard = json!({"field": "region_code", "op": "eq", "value": "busan"});
        let soft = json!({"all": [hard.clone(),
                                  {"field": "enrollment_status", "op": "eq", "value": "enrolled"}]});
        let rule: EligibilityRule = serde_json::from_value(json!({
            "id": Uuid::new_v4(), "program_id": Uuid::nil(), "rule_json": soft,
            "hard_filter_json": hard, "version": 1,
            "created_at": Utc::now(), "updated_at": Utc::now()
        }))
        .unwrap();
        let mut graduate = input("busan", None);
        graduate.enrollment_status = Some("graduated".into());
        assert_eq!(
            evaluate(&plain, None, &graduate, None, Some(&rule)).err(),
            Some(ExclusionReason::HardRule)
        );
        // No rule, no band: the region check, and the notice's own
        // conditions as one unknown (nothing read them): partial, never
        // all_met.
        let c = listed(&plain, &input("busan", None), None).conditions;
        assert_eq!(tuple(c), (2, 1, 1, 0));
        assert_eq!(
            c.status(),
            mazimi_core::models::ConditionStatus::Partial { met: 1, total: 2 }
        );
        // Nothing structured at all: `none`.
        let open = program("전국 지원", None, (None, None));
        let c = listed(&open, &input("busan", None), None).conditions;
        assert_eq!(tuple(c), (0, 0, 0, 0));
        assert_eq!(c.status(), mazimi_core::models::ConditionStatus::None);
        // Served flat next to the other item fields, with the categories.
        let mut served = listed(&plain, &input("busan", None), None);
        served.categories = mazimi_core::categories::Categories::new(
            Some("policy".into()),
            vec!["policy".into()],
            Some("living".into()),
        );
        let v = serde_json::to_value(&served).unwrap();
        assert_eq!(v["conditions_total"], 2);
        assert_eq!(v["conditions_unknown"], 1);
        assert_eq!(
            v["condition_status"],
            json!({"status": "partial", "met": 1, "total": 2})
        );
        assert_eq!(v["field_label"], "생활");
        assert_eq!(v["provider_categories"], json!(["policy"]));
        assert_eq!(v["corporate_category"], Value::Null, "off the 기업혜택 tab");
        served.categories = mazimi_core::categories::Categories {
            corporate_category: Some("food".into()),
            ..mazimi_core::categories::Categories::new(
                Some("corporate".into()),
                vec!["corporate".into()],
                Some("living".into()),
            )
        };
        let v = serde_json::to_value(&served).unwrap();
        assert_eq!(
            v["corporate_category"], "food",
            "the chip, flat with the categories"
        );
    }

    /// Review R-M2 (arch M2): the income check reads the same thing through
    /// the decision query's reduced payload as through the loaded row. Each
    /// text of the unit corpus is stored, loaded both ways, and checked.
    #[tokio::test]
    async fn the_income_check_agrees_through_both_row_shapes() {
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        let texts = [
            "기준 중위소득 50% 이하 청년",
            "관내 거주 청년 누구나",
            "중위소득 50% 초과 100% 이하 청년",
            "중위소득 50% 이하 가구는 전액, 중위소득 120% 이하는 일부 지원",
            "기준중위소득의 50 % 이내 가구",
            "중위소득(가구원수별) 50% 이하",
            "중위소득 50% 또는 중위소득 75% 이하",
            "수급자 및 차상위계층(기준 중위소득 50% 이하)",
            // Review R-L3 shapes the reader reads (and the code run 0-50
            // contains): 퍼센트, 100분의, a space, a parenthetical,
            // full-width digits, a range, an after-word.
            "기준중위소득 50퍼센트 이하인 가구",
            "중위소득의 100분의 50이하인 자",
            "기준 중위 소득 50% 이하",
            "기준중위소득(4인가구 기준 6,097,773원)의 50% 이하",
            "중위소득 ５０％ 이하",
            "기준중위소득 30%~50%이하인 아동",
            "중위소득 50% 이하는 우선 선발",
            "기준 중위소득 40% 이하 가구",
            // 지원대상 of one entry, and near misses.
            "○ 기준 중위소득 50%이하 차상위계층 중 고령자, 장애인 등",
            "기준 중위소득\u{a0}50% 이하 가구(기초생활수급자 등)",
            "○ 기준 중위소득 50% 이하 가구\r\n○ 장애인",
            "○ 기초생활보장수급자 및 차상위계층",
            "기초생활수급자 또는 한부모가족",
            // Recognised income: a whole entry, and beside another condition.
            "○ 소득 인정액이 기준 중위소득의 50% 이하인 가구(의료급여를 받고 있는 자 제외)",
            "소득\u{a0}인정액이 기준중위소득 50%이하 및 월 보험료 2만원 이하",
        ];
        let tag = format!("incomeagree{}", Uuid::new_v4().simple());
        for (n, text) in texts.iter().enumerate() {
            for (summary, raw) in [
                (None, json!({"지원대상": text})),
                (Some(*text), json!({})),
                (Some("중위소득"), json!({"지원대상": text})),
                // Verify gap 1: the phrase split by a field boundary is not
                // a stated bound (both readers read field by field).
                (
                    Some("소득 기준: 기준 중위소득"),
                    json!({"지원대상": "50% 이하 가구의 청년", "선정기준": text}),
                ),
            ] {
                sqlx::query(
                    "INSERT INTO programs (program_type, source_type, title, program_status, \
                     is_active, summary, raw_payload, normalized_payload) \
                     VALUES ($1, 'gov_benefits', $2, 'active', true, $3, $4, $5)",
                )
                .bind(&tag)
                .bind(format!("{n}"))
                .bind(summary)
                .bind(&raw)
                .bind(json!({"income_median_bands": ["0-50"]}))
                .execute(&pool)
                .await
                .unwrap();
            }
        }
        // Rows without coded bands (the query reads no text there): a
        // described 온통청년 condition, annual bounds, an empty band list.
        for (n, payload) in [
            json!({"youth_conditions": {"income_condition_text": "중위소득 50% 이하"}}),
            json!({"youth_conditions": {"income_annual_max_manwon": 3000}}),
            json!({"income_median_bands": []}),
            json!({}),
        ]
        .into_iter()
        .enumerate()
        {
            sqlx::query(
                "INSERT INTO programs (program_type, source_type, title, program_status, \
                 is_active, summary, raw_payload, normalized_payload) \
                 VALUES ($1, 'gov_benefits', $2, 'active', true, $3, $4, $5)",
            )
            .bind(&tag)
            .bind(format!("uncoded{n}"))
            .bind("기초생활수급자 중위소득 50% 이하 가구")
            .bind(json!({"지원대상": "차상위계층 기준 중위소득 50% 이하"}))
            .bind(payload)
            .execute(&pool)
            .await
            .unwrap();
        }
        let reduced: Vec<Program> = sqlx::query_as(&format!(
            // The list reads the decision columns from the view (they
            // include its derived `holder_requirement`).
            "SELECT {}, NULL::jsonb AS raw_payload FROM current_programs WHERE program_type = $1 ORDER BY id",
            decision_columns()
        ))
        .bind(&tag)
        .fetch_all(&pool)
        .await
        .unwrap();
        let full: Vec<Program> =
            sqlx::query_as("SELECT * FROM programs WHERE program_type = $1 ORDER BY id")
                .bind(&tag)
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(reduced.len(), texts.len() * 4 + 4);
        for (r, f) in reduced.iter().zip(&full) {
            for band in ["le50", "le60", "le100", "gt180", "unknown"] {
                assert_eq!(
                    mazimi_core::income::leaves_recipients(r, Some(band)),
                    mazimi_core::income::leaves_recipients(f, Some(band)),
                    "{:?} / {:?} / {band}",
                    f.summary,
                    f.raw_payload
                );
                assert_eq!(
                    mazimi_core::income::check(r, Some(band), None),
                    mazimi_core::income::check(f, Some(band), None),
                    "{:?} / {:?} / {band}",
                    f.summary,
                    f.raw_payload
                );
            }
        }
        sqlx::query("DELETE FROM programs WHERE program_type = $1")
            .bind(&tag)
            .execute(&pool)
            .await
            .unwrap();
    }

    /// F6.1: a coded 중위소득 bound against the user's band: within passes,
    /// wholly above hides, across it or unanswered stays a named check.
    #[test]
    fn a_coded_income_bound_narrows_the_list_by_the_users_band() {
        let mut p = program("청년 월세", Some(vec!["busan"]), (None, None));
        p.normalized_payload = Some(json!({"income_median_bands": ["0-50", "51-75"]}));
        // Audit M1: the coded bound decides only when the notice states it.
        p.raw_payload = Some(json!({"지원대상": "기준 중위소득 75% 이하 청년"}));
        let rule = passing_rule();
        let with_band = |band: Option<&str>| {
            let mut i = input("busan", None);
            i.income_median_band = band.map(str::to_owned);
            evaluate(&p, None, &i, None, Some(&rule))
        };
        for band in [None, Some("unknown")] {
            let item = with_band(band).expect("listed").1;
            assert_eq!(item.eligibility_status, "unknown", "{band:?}");
            assert!(!item.conditions_verified);
            assert!(
                item.missing_checks
                    .contains(&"기준 중위소득 구간을 입력하면 확인할 수 있어요".to_owned()),
                "{band:?}: {:?}",
                item.missing_checks
            );
        }
        // (60, 100] straddles the 75 % bound.
        let item = with_band(Some("le100")).expect("listed").1;
        assert_eq!(item.eligibility_status, "unknown");
        assert!(item
            .missing_checks
            .contains(&"소득 기준 확인 필요".to_owned()));
        let item = with_band(Some("le60")).expect("listed").1;
        assert_eq!(item.eligibility_status, "pass");
        assert!(item.conditions_verified);
        // HIGH-A: the same band on a notice that names 수급자·차상위 stays
        // unknown with a named check. A band above the bound does not hide
        // it either: the status may be another route (review B4).
        let mut status_row = p.clone();
        status_row.summary = Some("기초생활수급자 및 차상위계층 생활 지원".into());
        let mut le50 = input("busan", None);
        le50.income_median_band = Some("le50".into());
        let item = evaluate(&status_row, None, &le50, None, Some(&rule))
            .expect("listed")
            .1;
        assert_eq!(item.eligibility_status, "unknown");
        assert!(!item.conditions_verified);
        assert!(
            item.missing_checks
                .contains(&"수급자·차상위 등 자격 확인 필요".to_owned()),
            "{:?}",
            item.missing_checks
        );
        assert_eq!(item.conditions.conditions_unknown, 1);
        let mut le120 = le50.clone();
        le120.income_median_band = Some("le120".into());
        let item = evaluate(&status_row, None, &le120, None, Some(&rule))
            .expect("listed")
            .1;
        assert_eq!(item.eligibility_status, "unknown");
        assert!(item
            .missing_checks
            .contains(&"수급자·차상위 등 자격 확인 필요".to_owned()));
        assert_eq!(
            with_band(Some("le120")).err(),
            Some(ExclusionReason::Income)
        );
        assert_eq!(
            with_band(Some("gt180")).err(),
            Some(ExclusionReason::Income)
        );
        p.normalized_payload = None;
        let item = listed(&p, &input("busan", None), Some(&rule));
        assert_eq!(item.eligibility_status, "pass");
    }

    /// Review LOW-1: an `any` group is one condition with the group's
    /// verdict; a failing alternative inside it is not a failed condition.
    #[test]
    fn an_any_group_counts_once_with_its_verdict() {
        let node = json!({"any": [{"field": "region_code", "op": "eq", "value": "seoul"},
                                  {"field": "region_code", "op": "eq", "value": "busan"}]});
        let rule: EligibilityRule = serde_json::from_value(json!({
            "id": Uuid::new_v4(), "program_id": Uuid::nil(), "rule_json": node,
            "hard_filter_json": node, "version": 1,
            "created_at": Utc::now(), "updated_at": Utc::now()
        }))
        .unwrap();
        let plain = program("부산 지원", None, (None, None));
        let c = listed(&plain, &input("busan", None), Some(&rule)).conditions;
        assert_eq!(
            (
                c.conditions_total,
                c.conditions_met,
                c.conditions_unknown,
                c.conditions_failed
            ),
            (1, 1, 0, 0)
        );
    }

    /// Audit F5: 02f62504 was shown to P2 with "서울 거주 청년 대상이에요." and
    /// "현재 연령 조건에 맞아요." although it has no age band and targets 100세.
    #[test]
    fn no_age_band_claims_no_age_and_region_names_residents_only() {
        let p = program(
            "100세 어르신 장수축하물품",
            Some(vec!["seoul"]),
            (None, None),
        );
        // Its audience (어르신) is the membership check's business, which the
        // list gate hides for this 24-year-old; here only the reasons matter.
        let item = evaluate_ranked(
            &p,
            None,
            &input("seoul", None),
            None,
            None,
            &unreserved(),
            Relevance::default(),
            ReviewContext::none(Utc::now()),
        )
        .expect("listed")
        .1;
        assert_eq!(item.reasons, ["서울 거주 조건에 맞아요."]);
        assert!(item
            .reasons
            .iter()
            .all(|r| !r.contains("청년") && !r.contains("연령")));
        assert_eq!(item.missing_checks[0], UNVERIFIED_CONDITIONS_LABEL);
        assert!(!item.conditions_verified);
        assert_eq!(item.eligibility_status, "unknown");
    }

    #[test]
    fn age_sentence_only_for_a_passed_band_and_boundary_asks() {
        let banded = program("청년 지원", None, (Some(19), Some(34)));
        let item = listed(&banded, &input("busan", None), None);
        assert!(item
            .reasons
            .contains(&"현재 연령 조건에 맞아요.".to_owned()));

        let year = mazimi_core::seoul_year(Utc::now());
        let mut boundary = input("busan", None);
        boundary.birth_year = year - 35; // 만 34 or 35
        let item = listed(&banded, &boundary, None);
        assert!(!item.reasons.iter().any(|r| r.contains("연령")));
        assert!(item.missing_checks.iter().any(|m| m.contains("생년")));
    }

    #[test]
    fn nationwide_rows_listing_every_sido_claim_no_residence() {
        let p = program(
            "청년미래적금",
            Some(ALL_SIDOS.to_vec()),
            (Some(19), Some(34)),
        );
        let item = listed(&p, &input("busan", None), None);
        assert!(
            !item.reasons.iter().any(|r| r.contains("거주")),
            "{:?}",
            item.reasons
        );
    }

    #[test]
    fn rule_rows_are_verified_and_rank_above_unverified_rows() {
        let p = program("부산 청년 지원", Some(vec!["busan"]), (None, None));
        let i = input("busan", None);
        let rule = passing_rule();
        let verified = listed(&p, &i, Some(&rule));
        assert!(verified.conditions_verified);
        assert!(!verified
            .missing_checks
            .contains(&UNVERIFIED_CONDITIONS_LABEL.to_owned()));
        assert_eq!(verified.eligibility_status, "pass");
        let unverified = listed(&p, &i, None);
        assert_eq!(
            [&verified, &unverified].map(evidence_level),
            [EvidenceLevel::NoticeRulePassed, EvidenceLevel::Unknown]
        );
        // For the same benefit the confirmed row ranks first, though the
        // difference is points and not a tier.
        let rank = |rule| evaluate(&p, None, &i, None, rule).unwrap().0;
        assert!(rank(Some(&rule)) > rank(None));
    }

    /// An auto-published (or `display = 'curated'`) corporate offer stays in
    /// the 확인 필요 tier even when a reviewed rule passes (a seeded corporate
    /// row without a display mark and with a reviewed
    /// rule keeps its tier: `unknown_rule_evaluation_is_not_conditions_verified`).
    #[test]
    fn an_auto_published_corporate_offer_is_never_conditions_verified() {
        let mut p = program("예시샵 학생 혜택", Some(vec!["busan"]), (None, None));
        p.program_type = "corporate_benefit".into();
        let curated = listed(&p, &input("busan", None), Some(&passing_rule()));
        assert!(curated.conditions_verified, "{curated:?}");
        p.normalized_payload = Some(json!({"display": "verbatim"}));
        let item = listed(&p, &input("busan", None), Some(&passing_rule()));
        assert!(!item.conditions_verified, "{item:?}");
        assert_ne!(item.eligibility_status, "pass");
        assert_eq!(evidence_level(&item), EvidenceLevel::Unknown);
        assert_eq!(item.missing_checks[0], UNVERIFIED_CONDITIONS_LABEL);
        // A row a person rewrote in our own words is no verified rule either.
        p.normalized_payload = Some(json!({"display": "curated"}));
        let item = listed(&p, &input("busan", None), Some(&passing_rule()));
        assert!(!item.conditions_verified, "{item:?}");
        assert_eq!(evidence_level(&item), EvidenceLevel::Unknown);
    }

    /// Review M2: a rule made only of the source's own codes
    /// (`ingestion:source_codes`) checked nothing the notice states, so the
    /// row is not "conditions verified". A reviewed condition next to them is.
    #[test]
    fn source_code_rules_alone_are_not_verified_conditions() {
        let p = program("부산 청년 지원", Some(vec!["busan"]), (None, None));
        let i = input("busan", None);
        let own = json!({"field": "region_code", "op": "eq", "value": "busan",
            "weight": 20, "origin": "source_codes"});
        let mut rule = passing_rule();
        rule.rule_json = json!({"all": [own]});
        rule.hard_filter_json = Some(json!({"all": [own]}));
        rule.created_by = Some("ingestion:source_codes".into());
        let item = listed(&p, &i, Some(&rule));
        assert!(!item.conditions_verified, "{item:?}");
        assert_eq!(item.missing_checks[0], UNVERIFIED_CONDITIONS_LABEL);

        let reviewed = json!({"field": "region_code", "op": "eq", "value": "busan"});
        rule.rule_json = json!({"all": [own, reviewed]});
        let item = listed(&p, &i, Some(&rule));
        assert!(item.conditions_verified, "{item:?}");
        assert!(!item
            .missing_checks
            .contains(&UNVERIFIED_CONDITIONS_LABEL.to_owned()));

        // Audit M1: a pass on the source's codes alone is not evidence the
        // notice rule passed; it ranks below a notice rule that passed
        // without a hard filter, and it is not counted as confirmed.
        rule.rule_json = json!({"all": [own]});
        let codes_only = listed(&p, &i, Some(&rule));
        assert_eq!(codes_only.eligibility_status, "pass");
        rule.rule_json = json!({"all": [reviewed]});
        rule.hard_filter_json = None;
        let notice = listed(&p, &i, Some(&rule));
        assert_eq!(notice.eligibility_status, "unknown");
        assert!(notice.conditions_verified, "{notice:?}");
        assert_eq!(evidence_level(&notice), EvidenceLevel::NoticeRulePassed);
        assert_eq!(evidence_level(&codes_only), EvidenceLevel::CodesOnly);
        let rank = |rule: Option<&EligibilityRule>| evaluate(&p, None, &i, None, rule).unwrap().0;
        let read = rank(Some(&rule));
        rule.rule_json = json!({"all": [own]});
        let codes = rank(Some(&rule));
        assert!(read > codes && codes > rank(None));
    }

    /// Prod 5fa3af29 (Nike 대학생 할인, migration 20261018000015): a 재학
    /// profile without `school_type` left the education rule `unknown` yet
    /// the row was "conditions verified" and ranked above higher-scoring
    /// rows. Only a fully eligible rule evaluation earns the rule tier.
    #[test]
    fn unknown_rule_evaluation_is_not_conditions_verified() {
        let mut p = program("나이키 대학생 10% 할인", None, (None, None));
        p.program_type = "corporate_benefit".into();
        let stage = json!({"field": "education_stage", "op": "in",
            "value": ["univ_enrolled", "univ_expected", "postgrad"]});
        let mut rule = passing_rule();
        rule.rule_json = json!({"all": [{"field": "education_stage", "op": "in",
            "value": ["univ_enrolled", "univ_expected", "postgrad"], "weight": 100}]});
        rule.hard_filter_json = Some(json!({"all": [stage]}));
        rule.created_by = Some("migration:20261018000015".into());

        let mut no_school = input("busan", None);
        no_school.enrollment_status = Some("재학".into());
        let unknown = listed(&p, &no_school, Some(&rule));
        assert_eq!(unknown.eligibility_status, "unknown", "{unknown:?}");
        assert!(!unknown.conditions_verified, "{unknown:?}");
        assert_eq!(evidence_level(&unknown), EvidenceLevel::Unknown);
        assert!(unknown
            .remaining_checks
            .iter()
            .any(|c| c.kind == "conditions_unreviewed"));

        // Unknown rows keep plain score order against rows with no rule.
        let other = listed(
            &program("부산 청년 지원", None, (None, None)),
            &no_school,
            None,
        );
        let mut ranked = vec![(23.0, unknown), (26.0, other.clone())];
        rank_items(&mut ranked, &HashSet::new(), false);
        assert_eq!(ranked[0].1.program_id, other.program_id);

        let mut student = no_school.clone();
        student.school_type = Some("university".into());
        student.school_year = Some(2);
        let eligible = listed(&p, &student, Some(&rule));
        assert!(eligible.conditions_verified, "{eligible:?}");
        assert!(eligible.reasons.iter().any(|r| r.contains("학력")));
        assert_eq!(evidence_level(&eligible), EvidenceLevel::NoticeRulePassed);
    }

    /// Audit 2026-12-09 #2: a soft rule condition the profile contradicts is
    /// a failed condition, so the row leaves the personal list. This test
    /// used to expect the row listed with a "일부 조건이 달라" label; a
    /// `"severity": "label"` condition is the one that only ranks.
    #[test]
    fn a_failed_soft_condition_hides_the_row() {
        let p = program("부산 청년 지원", Some(vec!["busan"]), (None, None));
        let mut i = input("busan", None);
        i.income_bracket = Some(9);
        let mut rule = passing_rule();
        rule.rule_json = json!({"all": [
            {"field": "region_code", "op": "eq", "value": "busan"},
            {"field": "income_bracket", "op": "lte", "value": 5}]});
        rule.hard_filter_json = None;
        assert_eq!(
            evaluate(&p, None, &i, None, Some(&rule)).err(),
            Some(ExclusionReason::HardRule)
        );
        // The same condition marked as a label only ranks: listed, open.
        rule.rule_json = json!({"all": [
            {"field": "region_code", "op": "eq", "value": "busan"},
            {"field": "income_bracket", "op": "lte", "value": 5, "severity": "label"}]});
        let item = listed(&p, &i, Some(&rule));
        assert!(!item.conditions_verified, "{item:?}");
        assert_eq!(item.conditions.conditions_failed, 0);
        // A contradicted condition ranks below an unread one, which ranks
        // below a met one.
        let rank = |input: &ProfileInput, rule: Option<&EligibilityRule>| {
            evaluate(&p, None, input, None, rule).unwrap().0
        };
        let contradicted = rank(&i, Some(&rule));
        i.income_bracket = None;
        let open = rank(&i, Some(&rule));
        i.income_bracket = Some(3);
        let met = rank(&i, Some(&rule));
        assert!(contradicted < open && open < met);
        assert!(contradicted < rank(&i, None) && rank(&i, None) < met);
        assert_eq!(item.missing_checks[0], UNVERIFIED_CONDITIONS_LABEL);
    }

    /// A passing rule next to a structural check the profile cannot answer
    /// (a district rule without `city_code`) is not "conditions verified".
    #[test]
    fn an_unknown_structural_check_is_not_conditions_verified() {
        let mut p = program("청년 자격증 응시료", Some(vec!["busan"]), (None, None));
        p.region_districts = Some(vec!["26500".into()]);
        let rule = passing_rule();
        let item = listed(&p, &input("busan", None), Some(&rule));
        assert!(item
            .missing_checks
            .contains(&"시·군·구 확인 필요".to_owned()));
        assert!(!item.conditions_verified, "{item:?}");
        let home = listed(&p, &input("busan", Some("26500")), Some(&rule));
        assert!(home.conditions_verified, "{home:?}");
    }

    #[test]
    fn district_is_plumbed_from_city_code() {
        // 부산 수영구 only (audit 00638ac6); P1 lives in 금정구.
        let mut p = program("청년 자격증 응시료", Some(vec!["busan"]), (None, None));
        p.region_districts = Some(vec!["26500".into()]);
        assert_eq!(
            evaluate(&p, None, &input("busan", Some("26410")), None, None).err(),
            Some(ExclusionReason::Region)
        );
        let unknown = listed(&p, &input("busan", None), None);
        assert!(unknown
            .missing_checks
            .contains(&"시·군·구 확인 필요".to_owned()));
        let home = listed(&p, &input("busan", Some("26500")), None);
        assert!(!home
            .missing_checks
            .contains(&"시·군·구 확인 필요".to_owned()));
    }

    /// A district-limited programme stays listed for a user in its sido who
    /// has not given a 시·군·구; the district is asked for, never assumed.
    #[test]
    fn district_programme_without_a_city_code_is_listed_as_unknown() {
        // 복지로 지자체 창원시 row (local_welfare v5): the 시 and all its 구.
        let mut p = program("창원 청년 지원", Some(vec!["gyeongnam"]), (None, None));
        p.source_type = "local_welfare".into();
        p.region_districts = Some(
            ["48120", "48121", "48123", "48125", "48127", "48129"]
                .map(String::from)
                .to_vec(),
        );
        let item = listed(&p, &input("gyeongnam", None), None);
        assert_eq!(item.eligibility_status, "unknown");
        assert!(item
            .missing_checks
            .contains(&"시·군·구 확인 필요".to_owned()));

        // A passing hard rule alone no longer confirms eligibility.
        let mut ruled = program("청년 자격증 응시료", Some(vec!["busan"]), (None, None));
        let rule = passing_rule();
        assert_eq!(
            listed(&ruled, &input("busan", None), Some(&rule)).eligibility_status,
            "pass"
        );
        ruled.region_districts = Some(vec!["26500".into()]);
        let item = listed(&ruled, &input("busan", None), Some(&rule));
        assert_eq!(item.eligibility_status, "unknown");
        assert!(item
            .missing_checks
            .contains(&"시·군·구 확인 필요".to_owned()));
    }

    /// 2026 청년 월세 지원 lists all 25 districts of 서울: whoever gave no
    /// district has nothing left to say about where they live, and stands
    /// where a row for the whole of 서울 puts them.
    #[test]
    fn a_row_for_every_district_asks_for_none() {
        let mut p = program(
            "2026 청년 월세 지원",
            Some(vec!["seoul"]),
            (Some(19), Some(39)),
        );
        p.region_districts = Some(
            mazimi_core::districts::CITY_CODES
                .iter()
                .filter(|code| structural::district_region(code) == Some("seoul"))
                .map(|code| (*code).to_owned())
                .collect(),
        );
        for city in [None, Some("11620")] {
            let item = listed(&p, &input("seoul", city), None);
            assert!(!item
                .missing_checks
                .contains(&"시·군·구 확인 필요".to_owned()));
            assert_eq!(item.place, Place::Meets, "{city:?}");
        }
        p.region_districts.as_mut().expect("districts").pop();
        let item = listed(&p, &input("seoul", None), None);
        assert_eq!(item.place, Place::Open);
    }

    #[test]
    fn district_match_ranks_above_an_unconfirmed_sido_match() {
        let mut district = program("청년 지원", Some(vec!["busan"]), (None, None));
        district.region_districts = Some(vec!["26410".into()]);
        // Districts not collected: an unconfirmed sido-level match.
        let mut sido = program("청년 지원", Some(vec!["busan"]), (None, None));
        sido.region_districts = None;
        let nationwide = program("청년 지원", None, (None, None));
        let i = input("busan", Some("26410"));
        let score = |p: &Program| evaluate(p, None, &i, None, None).unwrap().0;
        assert!(score(&district) > score(&sido));
        assert_eq!(
            score(&sido),
            score(&nationwide),
            "no +10 for a sido-level match"
        );

        // Audit 00638ac6: a 수영구 programme collapsed to `busan` gets no bonus;
        // the city government's own programme does.
        let mut leaked = program("청년 자격증 응시료", Some(vec!["busan"]), (None, None));
        leaked.provider_name = Some("부산광역시 수영구".into());
        leaked.region_districts = None;
        let mut city = program("청년 자격증 응시료", Some(vec!["busan"]), (None, None));
        city.provider_name = Some("부산광역시".into());
        city.region_districts = None;
        assert_eq!(score(&leaked), score(&nationwide));
        assert_eq!(score(&city), score(&nationwide) + 5.0);
        for (p, pending) in [
            (&leaked, true),
            (&sido, true),
            (&district, false),
            (&nationwide, false),
            (&city, false),
        ] {
            let item = listed(p, &i, None);
            assert_eq!(item.district_scope_pending, pending);
            assert!(!item
                .remaining_checks
                .iter()
                .any(|check| check.question_id.as_deref() == Some("city_code")));
        }
    }

    /// A 금정구 resident and a benefit of 수영구's foundation (sweep U2): the
    /// same sido is not the residence met.
    #[test]
    fn an_open_district_never_reads_as_the_residence_met() {
        let mut p = program("장학금", Some(vec!["busan"]), (None, None));
        p.provider_name = Some("수영구장학재단".into());
        p.region_districts = None;
        let rule = passing_rule();
        for rule in [None, Some(&rule)] {
            for city in [None, Some("26410")] {
                let item = listed(&p, &input("busan", city), rule);
                assert!(!item
                    .reasons
                    .iter()
                    .any(|r| mazimi_core::is_residence_reason(r)));
                assert!(item
                    .missing_checks
                    .contains(&"시·군·구 확인 필요".to_owned()));
                assert_eq!(item.eligibility_status, "unknown");
            }
        }
        // The whole sido's own programme: met.
        p.region_districts = Some(vec![]);
        let item = listed(&p, &input("busan", Some("26410")), None);
        assert!(item
            .reasons
            .contains(&"부산 거주 조건에 맞아요.".to_owned()));
    }

    /// 부산 금정구 (26410): nationwide rows, rows for all of 부산 and rows
    /// for 금정구 are listed; a 해운대구-only row is hidden; a 부산 row whose
    /// districts were never collected is listed as 확인 필요, never `pass`.
    #[test]
    fn a_geumjeong_user_sees_no_other_districts_row_and_no_unconfirmed_pass() {
        let i = input("busan", Some("26410"));
        let rule = passing_rule();
        let busan = |districts: Option<Vec<&str>>| {
            let mut p = program("청년 지원", Some(vec!["busan"]), (None, None));
            p.region_districts = districts.map(|d| d.into_iter().map(String::from).collect());
            p
        };
        let status = |p: &Program| {
            evaluate(p, None, &i, None, Some(&rule)).map(|(_, item)| item.eligibility_status)
        };
        let nationwide = program("청년 지원", None, (None, None));
        assert_eq!(status(&nationwide).as_deref(), Ok("pass"));
        assert_eq!(status(&busan(Some(vec![]))).as_deref(), Ok("pass"));
        assert_eq!(status(&busan(Some(vec!["26410"]))).as_deref(), Ok("pass"));
        assert_eq!(
            status(&busan(Some(vec!["26350"]))),
            Err(ExclusionReason::Region),
            "해운대구 only"
        );
        assert_eq!(
            status(&busan(Some(vec!["26350", "26500"]))),
            Err(ExclusionReason::Region)
        );
        // Not collected: listed, the district scope left open.
        let mut uncollected = busan(None);
        uncollected.provider_name = Some("기장군도시관리공단".into());
        let (_, item) = evaluate(&uncollected, None, &i, None, Some(&rule)).expect("listed");
        assert_eq!(item.eligibility_status, "unknown");
        assert!(!item.conditions_verified && !item.verified);
        assert!(
            matches!(item.conditions.status(), ConditionStatus::Partial { .. }),
            "{:?}",
            item.conditions
        );
        // The sido government's own row is for the whole sido.
        uncollected.provider_name = Some("부산광역시 청년산학국 청년정책과".into());
        assert_eq!(status(&uncollected).as_deref(), Ok("pass"));
    }

    /// Audit E1: 울산 미혼 직장남녀 만남 (b7eadcb0) also takes people who only
    /// work in 울산. An employed 부산 user sees it as open, after the rows of
    /// their own area, never as met; a 서울 user and one without a job do not.
    #[test]
    fn a_work_route_lists_a_neighbours_row_below_the_own_area() {
        let mut ulsan = program("미혼 직장남녀 만남", Some(vec!["ulsan"]), (None, None));
        ulsan.normalized_payload = Some(json!({"eligibility_text": {"area_routes": [
            {"relation": "worker", "quote": "관내 기업에 재직중인 청년"}]}}));
        let own = program("부산 청년 지원", Some(vec!["busan"]), (None, None));
        let mut worker = input("busan", None);
        worker.employment_status = Some("employed".into());
        let (above, _) = evaluate(&own, None, &worker, None, None).expect("own area");
        let (below, item) = evaluate(&ulsan, None, &worker, None, None).expect("listed");
        assert!(below < above, "{below} {above}");
        assert_eq!(item.eligibility_status, "unknown");
        assert_eq!(item.conditions.conditions_met, 0);
        assert!(item
            .remaining_checks
            .iter()
            .any(|c| c.label == overrides::exception_label("S-region")));
        for (region, job) in [("seoul", "employed"), ("busan", "student")] {
            let mut other = input(region, None);
            other.employment_status = Some(job.into());
            assert_eq!(
                evaluate(&ulsan, None, &other, None, None).map(|_| ()),
                Err(ExclusionReason::Region),
                "{region} {job}"
            );
        }
        assert!(decision_columns().contains("'eligibility_text'"));
    }

    /// Audit E2: 화성시 무상교통 (7982d3c2), coded 65세 이상 with the text
    /// "6~23세 및 65세 이상 화성시민".
    #[test]
    fn a_young_band_the_code_leaves_out_is_not_hidden() {
        use chrono::Datelike;
        let mut p = program("화성시 무상교통", Some(vec!["gyeonggi"]), (None, None));
        p.normalized_payload = Some(json!({"eligibility_text": {"age": {
            "coded": {"min": 65, "max": null},
            "stated": [{"min": 6, "max": 23}, {"min": 65, "max": null}],
            "quote": "6~23세, 65세 이상"}}}));
        let gate = GateColumns {
            audience_target: Some("○ 6~23세 및 65세 이상 화성시민".into()),
            applicant_kinds: Some("개인".into()),
            ..Default::default()
        };
        let year = mazimi_core::seoul_date(Utc::now()).year();
        let listed = |age: i32| {
            let mut i = input("gyeonggi", None);
            i.birth_year = year - age - 1;
            i.birth_date = chrono::NaiveDate::from_ymd_opt(year - age - 1, 12, 31);
            let context = ReviewContext {
                facts: None,
                now: Utc::now(),
                section_enabled: true,
            };
            decide(&p, None, &i, None, None, &gate.facts(&p, None), context)
                .map(|decided| decided.item.eligibility_status)
        };
        assert_eq!(listed(22).as_deref(), Ok("unknown"));
        assert_eq!(listed(40), Err(ExclusionReason::Age));
    }

    #[test]
    fn a_held_item_moves_only_as_far_as_it_may() {
        let item = |n: u128| {
            let mut row = program("지원", None, (None, None));
            row.id = Uuid::from_u128(n);
            build_item(&row, 0, vec![], vec![], "unknown", false)
        };
        let may = |sinks, rises_within| Unlifted {
            sinks,
            rises_within,
        };
        // The item, its place by score, how it may move, where it ends.
        for (moved, place, may, want) in [
            (15, 2, may(false, FIRST_SCREEN), 2),
            (15, 10, may(false, FIRST_SCREEN), 15),
            (15, 11, may(false, usize::MAX), 11),
            (15, 2, may(true, 0), 15),
            (2, 15, may(true, 0), 15),
            (2, 15, may(false, usize::MAX), 2),
        ] {
            let mut items: Vec<_> = (0..20).map(item).collect();
            hold(
                &mut items,
                &HashMap::from([(Uuid::from_u128(moved), (place, may))]),
            );
            let at = items
                .iter()
                .position(|i| i.program_id == Uuid::from_u128(moved));
            assert_eq!(at, Some(want), "{moved} to {place}, {may:?}");
        }
    }

    /// 361dec6a: a row that names two groups shows two conditions, and a
    /// confirmed family settles neither for its place.
    #[test]
    fn groups_the_text_names_are_counted_one_by_one() {
        use RuleVerdict::{Pass, Unknown};
        let audience = || structural::StructuralCheck {
            kind: CheckKind::Audience,
            status: Unknown,
            missing_field: None,
            unresolved_scope: false,
            exposure_only: false,
            exception: false,
        };
        let basis = rule_engine::AgeBasis::today();
        let single = [None, Some(("target_group", Pass))];
        for (checks, left) in [(vec![audience()], 0), (vec![audience(), audience()], 2)] {
            let i = input("seoul", None);
            let stated = stated_conditions(&i, &basis, &checks, None, None, &[], &[]);
            assert_eq!(stated.len(), checks.len());
            let named = with_named(stated, single);
            let open = named.iter().filter(|(_, v)| *v == Unknown).count();
            assert_eq!(open, left);
        }
    }

    /// 9f24ddb3 leaves out students and has no other job condition: it is one
    /// for students, and no fitting condition of anybody else.
    #[test]
    fn being_none_of_those_left_out_is_no_condition_met() {
        let mut rule = passing_rule();
        rule.hard_filter_json = None;
        rule.rule_json = json!({"all": [{"field": "employment_status", "op": "ne",
            "value": "student", "severity": "label", "exclusion": true}]});
        let basis = rule_engine::AgeBasis::today();
        for (job, counted) in [
            (Some("employed"), vec![]),
            (Some("student"), vec![RuleVerdict::Unknown]),
            (None, vec![RuleVerdict::Unknown]),
        ] {
            let mut i = input("seoul", None);
            i.employment_status = job.map(str::to_owned);
            let stated = stated_conditions(&i, &basis, &[], None, Some(&rule), &[], &[]);
            // 62723982: the card asks whoever is silent, the place does not.
            let silent = unsaid_exclusions(&i, Some(&rule));
            assert_eq!(!silent.is_empty(), job.is_none(), "{job:?}");
            assert!(stated
                .iter()
                .all(|(key, _)| job.is_some() || silent.contains(key)));
            let verdicts: Vec<RuleVerdict> = stated.into_iter().map(|(_, v)| v).collect();
            assert_eq!(verdicts, counted, "{job:?}");
        }
    }

    /// a8af14df states 18 to 55, which is no age group; one that ends in an
    /// age or starts from one still is, up to 40 years.
    #[test]
    fn a_band_of_nearly_every_working_age_is_no_age_group() {
        let met = [(ConditionKey::Field("age"), RuleVerdict::Pass)];
        for (min, max, group) in [
            (Some(18), Some(55), false),
            (Some(18), Some(54), false),
            (Some(18), Some(49), true),
            (Some(19), Some(39), true),
            (None, Some(39), true),
            (Some(50), None, true),
            (Some(15), Some(69), false),
        ] {
            let place = place_among(&met, eligibility_text::AgeBand { min, max });
            assert_eq!(place == Place::Meets, group, "{min:?} to {max:?}");
        }
    }

    /// 4d3c2048, 716e967a, 8f937a68, f58dc896: the ages of one group beside
    /// other ways in. Who is inside meets the age, and the row is for their
    /// age group; whoever is outside, or under a child's limit, still has to
    /// check, and nobody is refused.
    #[test]
    fn an_age_beside_other_ways_in_is_met_inside_and_open_outside() {
        use chrono::Datelike;
        let year = mazimi_core::seoul_date(Utc::now()).year();
        let old = [(Some(65), None)];
        let young = [(Some(18), Some(39))];
        let care = "만 65세 이상 노인 또는 만 65세 미만자 중 노인성 질병이 있는 자";
        let rent = "(청년) 18세~39세 (신혼부부) 혼인신고일 7년 이내";
        let homes = "만 65세 이상 노인세대, 22세 미만의 아동이 있는 세대";
        for (title, target, elder, bands, age, want) in [
            (
                "노인장기요양보험",
                care,
                true,
                &old[..],
                75,
                Place::MeetsSeveral,
            ),
            (
                "노인장기요양보험",
                care,
                true,
                &old,
                65,
                Place::MeetsSeveral,
            ),
            ("노인장기요양보험", care, true, &old, 62, Place::Open),
            ("노인장기요양보험", care, true, &old, 45, Place::Open),
            ("노인장기요양보험", care, true, &old, 25, Place::Open),
            ("전세보증료 지원", rent, false, &young, 25, Place::Meets),
            ("전세보증료 지원", rent, false, &young, 45, Place::Open),
            // Wide enough for nearly everybody, it names no age group.
            (
                "강습료 감면",
                "여성(수영) 등",
                false,
                &[(Some(12), Some(55))],
                30,
                Place::ForMost,
            ),
            (
                "건강보험료 지원",
                homes,
                false,
                &[(Some(65), None), (None, Some(21))],
                20,
                Place::Open,
            ),
            (
                "건강보험료 지원",
                homes,
                false,
                &[(Some(65), None), (None, Some(21))],
                70,
                Place::MeetsSeveral,
            ),
        ] {
            let mut p = program(title, None, (None, None));
            p.normalized_payload = Some(json!({"eligibility_text": {"age": {
                "coded": null, "other_routes": true, "quote": target,
                "stated": bands.iter().map(|(min, max)| json!({"min": min, "max": max}))
                    .collect::<Vec<_>>()}}}));
            let gate = GateColumns {
                audience_target: Some(target.into()),
                applicant_kinds: Some("개인".into()),
                youth_fit: elder.then(|| "off_target".into()),
                youth_fit_target: elder.then(|| "elder".into()),
                ..Default::default()
            };
            let mut i = input("seoul", None);
            i.birth_year = year - age - 1;
            i.birth_date = chrono::NaiveDate::from_ymd_opt(year - age - 1, 12, 31);
            let context = ReviewContext {
                facts: None,
                now: Utc::now(),
                section_enabled: true,
            };
            let item = decide(&p, None, &i, None, None, &gate.facts(&p, None), context)
                .map(|decided| decided.item)
                .expect("listed");
            assert_eq!(item.place, want, "{title}, {age}");
            // An age outside them all is named among what is left to check.
            let within = |(min, max): &(Option<i32>, Option<i32>)| {
                min.is_none_or(|min| age >= min) && max.is_none_or(|max| age <= max)
            };
            let named = item
                .remaining_checks
                .iter()
                .any(|check| check.label == overrides::exception_label("S-age"));
            assert_eq!(named, !bands.iter().any(within), "{title}, {age}");
            // Inside, the row stands where one with that age as its limit does.
            if let Some((min, max)) = bands.iter().find(|(min, max)| {
                min.is_some_and(|min| age >= min) && max.is_none_or(|max| age <= max)
            }) {
                let mut coded = p.clone();
                coded.normalized_payload = None;
                (coded.min_age, coded.max_age) = (*min, *max);
                let facts = gate.facts(&coded, None);
                let place = decide(&coded, None, &i, None, None, &facts, context)
                    .map(|decided| decided.item.place);
                assert_eq!(place, Ok(want), "{title}, {age}, coded");
            }
            // The assistant card reads the row whole.
            p.raw_payload = Some(json!({"지원대상": target, "사용자구분": "개인"}));
            let tier = gate.facts(&p, None).tier();
            let profile = audience_profile(&i, mazimi_core::seoul_date(Utc::now()));
            let open = program_membership(&p, tier, &profile)
                .checks()
                .iter()
                .any(|check| check.status == RuleVerdict::Unknown);
            if elder {
                assert_eq!(open, age < 65, "{title}, {age}");
            }
        }
    }

    /// K-패스 and the like stand between the rows that fit, as in the lists to
    /// browse, and none of them after a row that is left to check.
    #[test]
    fn rows_for_nearly_everybody_are_mixed_in_before_what_is_left_to_check() {
        let i = input("seoul", None);
        let mut items: Vec<_> = [
            Place::Meets,
            Place::ForMost,
            Place::Meets,
            Place::ForMost,
            Place::Open,
        ]
        .into_iter()
        .enumerate()
        .map(|(n, place)| {
            let mut p = program("지원", None, (None, None));
            p.id = Uuid::from_u128(n as u128);
            let (_, mut item) = evaluate(&p, None, &i, None, None).expect("listed");
            item.place = place;
            item
        })
        .collect();
        // 9 is not recommended: the next takes its place.
        let mix = |rows: &[u128], answers| {
            Mix::of(rows.iter().copied().map(Uuid::from_u128).collect(), answers)
        };
        let numbers = |items: &[RecommendationItem]| -> Vec<u128> {
            items.iter().map(|item| item.program_id.as_u128()).collect()
        };
        mix_in(&mut items, &mix(&[9, 3, 1], 0));
        assert_eq!(numbers(&items), [0, 3, 2, 1, 4]);
        // Few rows fit somebody who answered much.
        mix_in(&mut items, &mix(&[1, 3], 9));
        assert_eq!(numbers(&items), [0, 2, 1, 3, 4]);
    }

    /// A 경남 user and a housing notice whose homes are in 경남, or a pass
    /// used in 경남: listed, with no "거주 조건에 맞아요" and no condition
    /// counted as met, since the row states no residence condition. The
    /// same row with a residence region says and counts it.
    #[test]
    fn a_supply_location_is_not_a_residence_condition_met() {
        let i = input("gyeongnam", None);
        let residence_reason = |item: &RecommendationItem| {
            item.reasons
                .iter()
                .any(|reason| reason.contains(mazimi_core::RESIDENCE_REASON_STEM))
        };
        for note in structural::EXPOSURE_SCOPE_NOTES {
            let mut p = program(
                "행복주택 입주자 모집",
                Some(vec!["gyeongnam"]),
                (None, None),
            );
            p.normalized_payload = Some(json!({ "scope_note": note }));
            let (_, item) = evaluate(&p, None, &i, None, None).expect("listed");
            assert!(!residence_reason(&item), "{note}: {:?}", item.reasons);
            assert_eq!(item.conditions.conditions_met, 0, "{note}");
            assert_eq!(item.conditions.conditions_total, 0, "{note}");
            // Still only for its area.
            assert_eq!(
                evaluate(&p, None, &input("seoul", None), None, None).map(|_| ()),
                Err(ExclusionReason::Region)
            );
        }
        let resident = program("경남 청년 지원", Some(vec!["gyeongnam"]), (None, None));
        let (_, item) = evaluate(&resident, None, &i, None, None).expect("listed");
        assert!(residence_reason(&item), "{:?}", item.reasons);
        assert_eq!(item.conditions.conditions_met, 1);
        assert!(decision_columns().contains("'scope_note', normalized_payload->'scope_note'"));
    }

    /// The list reads who a 복지로 central row is for from its target field:
    /// 국가장학금 names 대학생 only there, so without it the row left every
    /// young person's list.
    #[tokio::test]
    async fn a_central_welfare_target_reaches_the_audience_classifier() {
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,raw_payload)
             VALUES ('policy','national_welfare',$1,'국가장학금(Ⅰ, Ⅱ유형)','active',true,
                 jsonb_build_object('detail', jsonb_build_object('tgtrDtlCn', $2::text)))
             RETURNING id",
        )
        .bind(format!("target-{}", Uuid::new_v4().simple()))
        .bind("대한민국 국적을 소지한 국내 대학의 학자금 지원 9구간 이하 대학생 중 최소한의 성적 및 이수학점 기준을 충족하는 경우에 지원합니다.* 단, Ⅱ유형은 대학 자체기준으로 선발")
        .fetch_one(&pool)
        .await
        .unwrap();
        let row = sqlx::query_as::<_, CatalogueRow>(&format!(
            "SELECT {} FROM current_programs WHERE id = $1",
            catalogue_columns()
        ))
        .bind(id)
        .fetch_one(&pool)
        .await;
        sqlx::query("DELETE FROM programs WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        let row = row.unwrap();
        assert!(audience::classify(&row.facts(None).audience).youth);
    }

    /// View counts drift every day. A drift that moves a row inside its
    /// reach step rewrites none of the stored rows the catalogue (and so
    /// the cache generation) reads; a move across steps does. Only this
    /// test's own rows are compared, so it holds beside other tests.
    #[tokio::test]
    async fn a_view_count_drift_inside_a_reach_step_rewrites_no_stored_reach() {
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        let tag = format!("reach{}", Uuid::new_v4().simple());
        // (youth_center, 세종): no other test of this crate stores a counted
        // row there, so the ranks are this test's alone.
        sqlx::query(
            "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,
                 regions,region_districts,deadline_at,raw_payload)
             SELECT 'policy','youth_center',$1 || '-' || n,'청년 ' || $1 || ' ' || n,'active',true,
                 ARRAY['sejong'],'{}',now()+interval '40 days',
                 jsonb_build_object('inqCnt',(n * 100)::text)
             FROM generate_series(1, 30) n",
        )
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
        let set_views = |n: i32, views: i32| {
            let pool = pool.clone();
            let tag = tag.clone();
            async move {
                sqlx::query(
                    "UPDATE programs SET raw_payload = jsonb_set(raw_payload, '{inqCnt}', to_jsonb($2::text))
                     WHERE source_type='youth_center' AND source_id = $1",
                )
                .bind(format!("{tag}-{n}"))
                .bind(views)
                .execute(&pool)
                .await
                .unwrap();
            }
        };
        // The stored rows of this test: (n, percentile, when written).
        let stored = || {
            let pool = pool.clone();
            let tag = tag.clone();
            async move {
                let mut connection = pool.acquire().await.unwrap();
                mazimi_core::usefulness::refresh_reach(&mut connection)
                    .await
                    .unwrap();
                sqlx::query_as::<_, (String, i16, DateTime<Utc>)>(
                    "SELECT p.source_id, r.percentile, r.computed_at
                     FROM programs p JOIN program_reach r ON r.program_id = p.id
                     WHERE p.source_type='youth_center' AND p.source_id LIKE $1 || '-%'
                     ORDER BY p.source_id",
                )
                .bind(&tag)
                .fetch_all(&mut *connection)
                .await
                .unwrap()
            }
        };
        let before = stored().await;
        // The third and fourth least viewed rows trade places: 7 and 10 as
        // exact percentiles, one step as stored.
        set_views(3, 450).await;
        let after_drift = stored().await;
        // The least viewed row becomes the most viewed.
        set_views(1, 1_000_000).await;
        let after_jump = stored().await;
        sqlx::query(
            "DELETE FROM programs WHERE source_type='youth_center' AND source_id LIKE $1 || '-%'",
        )
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
        assert_eq!(before.len(), 30);
        assert!(before
            .iter()
            .all(|(_, percentile, _)| i32::from(*percentile)
                % mazimi_core::usefulness::REACH_STEP
                == 0));
        assert_eq!(after_drift, before);
        assert_ne!(after_jump, before);
    }

    /// The owner's report: a suicide-attempt treatment subsidy led a general
    /// 부산 profile's list. By fit alone it does (its own city, a youth
    /// title); ranked with usefulness, the benefits most people use lead.
    #[test]
    fn a_crisis_specific_row_does_not_lead_a_general_profiles_list() {
        let i = input("busan", Some("26410"));
        // (title, regions with districts, stored reach percentile, field).
        let rows: [(&str, Option<Vec<&str>>, i16, &str); 3] = [
            (
                "부산 청년층 자살시도자 치료비 지원사업",
                Some(vec!["26410", "26350"]),
                45,
                "welfare",
            ),
            ("청년월세 지원", None, 92, "housing"),
            ("국민취업지원제도", None, 100, "employment"),
        ];
        let listed: Vec<(f64, RecommendationItem, i16, &str)> = rows
            .into_iter()
            .map(|(title, districts, reach, field)| {
                let mut p = program(
                    title,
                    districts.as_ref().map(|_| vec!["busan"]),
                    (None, None),
                );
                p.region_districts = districts.map(|d| d.into_iter().map(String::from).collect());
                let (fit, item) = evaluate_ranked(
                    &p,
                    None,
                    &i,
                    None,
                    None,
                    &unreserved(),
                    Relevance {
                        own_group: true,
                        own_group_title: audience::youth_title(title),
                        persona: false,
                        outside_ages: false,
                        listed: false,
                        named: [None; 2],
                        ..Default::default()
                    },
                    ReviewContext::none(Utc::now()),
                )
                .expect("listed");
                (fit, item, reach, field)
            })
            .collect();
        let first = |ranked: Vec<(f64, RecommendationItem)>| {
            let mut ranked = ranked;
            rank_items(&mut ranked, &HashSet::new(), false);
            ranked
                .iter()
                .map(|(_, item)| item.title.clone())
                .collect::<Vec<_>>()
        };
        let by_fit = first(
            listed
                .iter()
                .map(|(fit, item, ..)| (*fit, item.clone()))
                .collect(),
        );
        assert_eq!(
            by_fit[0], "부산 청년층 자살시도자 치료비 지원사업",
            "what the list did before"
        );
        let ranked = first(
            listed
                .iter()
                .map(|(fit, item, reach, field)| {
                    let row = RowValue {
                        reach: Some(*reach),
                        field: Some(field),
                        kind: Kind::Direct,
                        monthly: None,
                        published: false,
                    };
                    (ranking_score(*fit, &row), item.clone())
                })
                .collect(),
        );
        assert_eq!(
            ranked,
            [
                "청년월세 지원",
                "국민취업지원제도",
                "부산 청년층 자살시도자 치료비 지원사업"
            ]
        );
        // The card's score is the fit, whatever the usefulness.
        for (fit, item, ..) in &listed {
            let shown = fit - open_fit(&no_evidence(), false);
            assert_eq!(item.match_score, shown.round() as i32);
        }
    }

    /// The Busan student list of 2026-12-23: a power-plant tour whose codes
    /// all matched led 국가장학금, K-패스 and 국민내일배움카드, whose rules
    /// nobody has read. What a row gives and whether it is open now outweigh
    /// how far its conditions were checked.
    #[test]
    fn a_large_open_benefit_leads_a_confirmed_tour_and_the_offices_own_work() {
        let i = input("busan", None);
        let now = "2026-12-23T03:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let rank = |title: &str,
                    source_id: Option<&str>,
                    rule: Option<&EligibilityRule>,
                    stated: &str,
                    kind: Kind,
                    monthly: Option<i32>,
                    reach: i16| {
            let mut p = program(title, None, (None, None));
            // A reviewed programme by its 복지로 id, else a stated period.
            p.source_type = if source_id.is_some() {
                "national_welfare".into()
            } else {
                "gov_benefits".into()
            };
            p.source_id = source_id.map(str::to_owned);
            p.raw_payload = Some(json!({"신청기한": stated}));
            let (fit, item) = evaluate(&p, None, &i, None, rule).unwrap();
            let row = RowValue {
                reach: Some(reach),
                field: Some("life_welfare"),
                kind,
                monthly,
                published: false,
            };
            (
                ranking_score(fit + intake_points(&p, &p.intake_at(now), now), &row),
                item,
            )
        };
        let confirmed = passing_rule();
        let mut ranked = vec![
            rank(
                "청년센터 운영",
                None,
                Some(&confirmed),
                "상시",
                Kind::Administration,
                None,
                90,
            ),
            rank(
                "발전소 시설 견학",
                None,
                Some(&confirmed),
                "상시",
                Kind::Information,
                None,
                50,
            ),
            rank(
                "매년 7월 접수 수당",
                None,
                None,
                "매년 7월",
                Kind::Direct,
                None,
                60,
            ),
            rank(
                "상시 접수 수당",
                None,
                None,
                "상시신청",
                Kind::Direct,
                None,
                60,
            ),
            rank(
                "국가장학금",
                Some("national_welfare_WLF00003197"),
                None,
                "",
                Kind::Direct,
                None,
                90,
            ),
            rank(
                "월 20만원 지원",
                None,
                None,
                "상시신청",
                Kind::Direct,
                Some(200_000),
                60,
            ),
        ];
        rank_items(&mut ranked, &HashSet::new(), false);
        let order: Vec<&str> = ranked.iter().map(|(_, item)| item.title.as_str()).collect();
        assert_eq!(
            order[..3],
            ["국가장학금", "월 20만원 지원", "상시 접수 수당"],
            "{order:?}"
        );
        assert_eq!(order[5], "청년센터 운영", "{order:?}");
    }

    /// 국민내일배움카드 is coded a job service and pays for the training.
    #[test]
    fn a_service_whose_notice_states_money_ranks_as_money() {
        let score = |kind, monthly| {
            ranking_score(
                0.0,
                &RowValue {
                    reach: Some(100),
                    field: Some("employment"),
                    kind,
                    monthly,
                    published: false,
                },
            )
        };
        let won = Some(50_000);
        assert_eq!(score(Kind::Service, won), score(Kind::Direct, won));
        assert!(score(Kind::Service, None) < score(Kind::Service, won));
        assert!(score(Kind::Information, None) < score(Kind::Service, None));
        assert!(score(Kind::Administration, None) < score(Kind::Information, None));
    }

    /// A row for a group the profile has not declared (a source's
    /// `target_group` code, an unanswered group flag) ranks after the rows
    /// open to the user as they are, however it scores; once the user
    /// declares the group, it ranks by its score.
    #[test]
    fn a_row_for_an_undeclared_group_ranks_after_the_open_rows() {
        let single_parent = json!({"all": [
            {"field": "region_code", "op": "eq", "value": "busan"},
            {"field": "target_group", "op": "in",
             "value": ["single_parent_or_grandparent"], "severity": "label"}
        ]});
        let mut coded = passing_rule();
        coded.rule_json = single_parent.clone();
        coded.hard_filter_json = Some(single_parent);
        let general = input("busan", None);
        let reserved = program("한부모가족 아동양육비 지원", None, (None, None));
        let open = program("생활 지원", None, (None, None));
        let rank = |i: &ProfileInput, rule: &EligibilityRule, reserved_title: &str| {
            let reserved = program(reserved_title, None, (None, None));
            let mut items = vec![
                // The reserved row scores far above the open one.
                (
                    90.0,
                    evaluate(&reserved, None, i, None, Some(rule)).unwrap().1,
                ),
                (10.0, evaluate(&open, None, i, None, None).unwrap().1),
            ];
            rank_items(&mut items, &HashSet::new(), false);
            items
                .into_iter()
                .map(|(_, item)| item.title)
                .collect::<Vec<_>>()
        };
        let (_, item) = evaluate(&reserved, None, &general, None, Some(&coded)).unwrap();
        assert!(condition_review::reserved_for_undeclared_group(
            &item.remaining_checks
        ));
        assert_eq!(
            rank(&general, &coded, &reserved.title),
            ["생활 지원", "한부모가족 아동양육비 지원"]
        );
        // An unanswered group flag is the same; an answered one is not.
        let flag = json!({"field": "has_disability", "op": "eq", "value": true});
        let mut flagged = passing_rule();
        flagged.rule_json = flag.clone();
        flagged.hard_filter_json = Some(flag);
        assert_eq!(
            rank(&general, &flagged, "활동 지원"),
            ["생활 지원", "활동 지원"]
        );
        let mut declared = input("busan", None);
        declared.has_disability = Some(true);
        assert_eq!(
            rank(&declared, &flagged, "활동 지원"),
            ["활동 지원", "생활 지원"]
        );
    }

    #[test]
    fn relevance_orders_youth_and_persona_rows_first() {
        let i: ProfileInput = serde_json::from_value(json!({
            "birth_year": 2004, "region_code": "busan", "enrollment_status": "enrolled"
        }))
        .unwrap();
        let p = program("x", None, (None, None));
        let score = |r: Relevance| {
            evaluate_ranked(
                &p,
                None,
                &i,
                None,
                None,
                &crate::services::recommendations::unreserved(),
                r,
                ReviewContext::none(Utc::now()),
            )
            .unwrap()
            .0
        };
        let plain = Relevance::default();
        let youth = Relevance {
            own_group: true,
            ..plain
        };
        let titled = Relevance {
            own_group: true,
            own_group_title: true,
            ..plain
        };
        let student = Relevance {
            persona: true,
            ..titled
        };
        assert!(score(youth) > score(plain));
        assert!(score(titled) > score(youth));
        assert!(score(student) > score(titled));
        assert!(persona(&i).student);
    }

    /// Saying one is a student confirms an award with no rule as it confirms
    /// one whose codes name students: the answer moves neither below the
    /// other. The card's score and status do not claim it.
    #[test]
    fn a_students_answer_counts_for_an_award_without_a_rule() {
        let student: ProfileInput = serde_json::from_value(json!({
            "birth_year": 2004, "region_code": "busan",
            "enrollment_status": "enrolled", "school_type": "university"
        }))
        .unwrap();
        let mut award = program("등록금 차등 지원", None, (None, None));
        award.program_type = "scholarship".into();
        let stage = json!({"all": [{"field": "education_stage", "op": "in",
            "value": ["univ_enrolled", "univ_expected", "postgrad"],
            "origin": "source_codes", "severity": "label"}]});
        let mut coded = passing_rule();
        coded.rule_json = stage.clone();
        coded.hard_filter_json = Some(stage);
        let score = |i: &ProfileInput, p: &Program, rule: Option<&EligibilityRule>| {
            evaluate(p, None, i, None, rule).unwrap()
        };
        let (with_codes, item) = score(&student, &award, Some(&coded));
        assert!(
            item.match_score > score(&student, &award, None).1.match_score,
            "the codes admit a student"
        );
        let (without, plain) = score(&student, &award, None);
        assert_eq!(without, with_codes);
        assert_eq!(plain.eligibility_status, "unknown");
        let unanswered = input("busan", None);
        let (before, shown) = score(&unanswered, &award, None);
        assert!(without > before);
        assert_eq!(plain.match_score, shown.match_score);
        // Nothing is confirmed for a programme that is no award: neither one
        // of another type, nor living costs typed with a foundation's awards.
        let other = program("등록금 차등 지원", None, (None, None));
        assert_eq!(score(&student, &other, None).0, before);
        award.title = "교통사고 생계지원금".into();
        assert_eq!(score(&student, &award, None).0, before);
    }

    /// An answer that contradicts the award counts against it as it counts
    /// for it: a graduate ranks it below somebody who has not said. It stays
    /// listed with the same status; it may be for their child.
    #[test]
    fn a_graduates_answer_counts_against_an_award_without_a_rule() {
        let mut award = program("등록금 차등 지원", None, (None, None));
        award.program_type = "scholarship".into();
        let score = |enrollment: Option<&str>, employment: Option<&str>, p: &Program| {
            let mut i = input("busan", None);
            i.enrollment_status = enrollment.map(Into::into);
            i.employment_status = employment.map(Into::into);
            evaluate(p, None, &i, None, None).unwrap()
        };
        let (open, unanswered) = score(None, None, &award);
        let (against, graduate) = score(Some("graduated"), Some("unemployed"), &award);
        assert!(against < open, "{against} {open}");
        assert_eq!(graduate.eligibility_status, unanswered.eligibility_status);
        assert_eq!(graduate.match_score, unanswered.match_score);
        // Work alone does not say one is no student, and "student" as the
        // occupation says one is.
        assert_eq!(score(None, Some("employed"), &award).0, open);
        assert!(score(Some("graduated"), Some("student"), &award).0 > open);
        // The source's codes often add 석·박사, which "졸업" alone leaves
        // open: they do not outweigh the answer. A pass does.
        let codes = |stages: Value| {
            let stage = json!({"all": [{"field": "education_stage", "op": "in",
                "value": stages, "origin": "source_codes", "severity": "label"}]});
            let mut coded = passing_rule();
            coded.rule_json = stage.clone();
            coded.hard_filter_json = Some(stage);
            let mut i = input("busan", None);
            i.enrollment_status = Some("graduated".into());
            evaluate(&award, None, &i, None, Some(&coded)).unwrap()
        };
        assert_eq!(codes(json!(["univ_enrolled", "postgrad"])).0, against);
        let every = json!(mazimi_core::education::EDUCATION_STAGES);
        assert!(codes(every).0 > open);
        // Another programme is not touched.
        let other = program("등록금 차등 지원", None, (None, None));
        assert_eq!(
            score(Some("graduated"), None, &other).0,
            score(None, None, &other).0
        );
    }

    /// An age band only the first sentence states lowers the rank of a row
    /// for somebody outside it. It never hides the row or changes its card.
    #[test]
    fn an_age_band_in_the_first_sentence_only_lowers_the_rank() {
        let score = |summary: &str, year: i32| {
            let p = program("청년월세 지원사업", None, (None, None));
            let mut i = input("busan", None);
            i.birth_year = year;
            let row = audience::classify(&AudienceText {
                title: &p.title,
                summary: Some(summary),
                ..Default::default()
            });
            let profile = audience_profile(&i, mazimi_core::seoul_date(Utc::now()));
            let relevance = Relevance {
                outside_ages: row.outside_stated_ages(&profile),
                ..Relevance::default()
            };
            let context = ReviewContext::none(Utc::now());
            evaluate_ranked(&p, None, &i, None, None, &unreserved(), relevance, context).unwrap()
        };
        let year = mazimi_core::seoul_year(Utc::now());
        let stated = "어려움을 겪는 청년(35~39세) 주거비 부담 완화\n * 국가사업(19~34세)과 동일";
        let (open, unread) = score("주거비 부담 완화", year - 33);
        let (outside, item) = score(stated, year - 33);
        assert!(outside < open, "{outside} {open}");
        assert_eq!(item.eligibility_status, unread.eligibility_status);
        assert_eq!(item.match_score, unread.match_score);
        assert_eq!(score("청년 세대주(35~39세)에게 지급", year - 33).0, outside);
        for (summary, age) in [
            (stated, 37),
            // The birth year alone leaves 34 or 35.
            (stated, 35),
            ("청년(19~34세), 중장년(35~39세) 지원", 45),
            ("35세 이상 39세 이하이거나 신혼부부", 33),
            ("10~20만원 지원, 2026~2027년", 33),
        ] {
            assert_eq!(score(summary, year - age).0, open, "{summary} {age}");
        }
    }

    #[test]
    fn audience_gate_applies_hard_exclusions_in_every_scope() {
        let senior = AudienceText {
            source_type: "gov_benefits",
            title: "100세 어르신 장수축하물품",
            target: Some("○ 관내 100세 어르신"),
            applicant_kinds: Some("개인"),
            ..Default::default()
        };
        let general = AudienceText {
            source_type: "gov_benefits",
            title: "전국민 마음투자 지원",
            target: Some("○ 정서적 어려움이 있는 국민"),
            applicant_kinds: Some("개인"),
            ..Default::default()
        };
        let youth = AudienceText {
            source_type: "youth_center",
            title: "청년도전지원사업",
            ..Default::default()
        };
        let profile = audience_profile(&input("seoul", None), mazimi_core::seoul_date(Utc::now()));
        for scope in [RecommendScope::Youth, RecommendScope::All] {
            assert_eq!(
                gate(&senior, &profile, scope),
                Err(ExclusionReason::TargetGroup)
            );
            assert_eq!(gate(&youth, &profile, scope), Ok((true, 0)));
        }
        assert_eq!(
            gate(&general, &profile, RecommendScope::Youth),
            Err(ExclusionReason::OutsideYouthScope)
        );
        assert_eq!(
            gate(&general, &profile, RecommendScope::All),
            Ok((false, 0))
        );
        // The same request from someone who is not young: their own list.
        let older = |birth_year| {
            let mut input = input("seoul", None);
            input.birth_year = birth_year;
            input.birth_date = None;
            audience_profile(&input, mazimi_core::seoul_date(Utc::now()))
        };
        assert_eq!(
            gate(&general, &older(1970), RecommendScope::Youth),
            Ok((false, 0))
        );
        // A title alone is one thing to check; with the source's own tag for
        // the young it says for whom the row is.
        assert_eq!(
            gate(&youth, &older(1955), RecommendScope::Youth),
            Ok((true, 1))
        );
        let tagged = AudienceText {
            life_stages: Some("청년"),
            ..youth
        };
        assert_eq!(
            gate(&tagged, &older(1955), RecommendScope::Youth),
            Err(ExclusionReason::TargetGroup)
        );
    }

    /// Review 2026-10-21 H2: a corporate offer's amounts are no support money
    /// (`pays_support`), so a list item never carries them; clients that sum
    /// item amounts cannot add a discount to a support total.
    #[test]
    fn corporate_items_carry_no_amounts() {
        let mut p = program("예시샵 학생 혜택", None, (None, None));
        p.benefit_amount_monthly = Some(30_000);
        p.benefit_amount_semester = Some(100_000);
        let paid = listed(&p, &input("busan", None), None);
        assert_eq!(paid.benefit_amount_monthly, Some(30_000));
        assert_eq!(paid.benefit_amount_semester, Some(100_000));
        p.program_type = "corporate_benefit".into();
        for rule in [None, Some(passing_rule())] {
            let item = listed(&p, &input("busan", None), rule.as_ref());
            assert_eq!(item.benefit_amount_monthly, None, "{item:?}");
            assert_eq!(item.benefit_amount_semester, None, "{item:?}");
        }
    }

    /// Review 2026-10-21 (Low): the date-only `deadline` is the KST day of
    /// the last instant still inside the window. Ingestion ends a day at
    /// 23:59:59 KST; an end at 24:00 KST (00:00 of the next day) is the same
    /// last day, not the next one.
    #[test]
    fn the_date_only_deadline_is_the_last_open_kst_day() {
        let at = |rfc3339: &str| {
            DateTime::parse_from_rfc3339(rfc3339)
                .unwrap()
                .with_timezone(&Utc)
        };
        for (end, day) in [
            ("2026-10-31T23:59:59+09:00", "2026-10-31"),
            ("2026-11-01T00:00:00+09:00", "2026-10-31"),
            ("2026-11-01T00:00:01+09:00", "2026-11-01"),
            ("2026-10-31T09:00:00+09:00", "2026-10-31"),
        ] {
            let mut p = program("청년 지원", None, (None, None));
            p.deadline_at = Some(at(end));
            let item = build_item(&p, 0, Vec::new(), Vec::new(), "pass", false);
            assert_eq!(item.deadline.as_deref(), Some(day), "{end}");
        }
    }

    /// Review 2026-10-21 (Low): inline scoring reads the request's clock, not
    /// its own `Utc::now()`, so one list never mixes two instants.
    #[test]
    fn inline_scoring_reads_the_request_clock() {
        let now = DateTime::parse_from_rfc3339("2026-01-01T03:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut p = program("청년 지원", None, (None, None));
        p.deadline_at = Some(now + chrono::Duration::days(10) + chrono::Duration::hours(1));
        let item = evaluate_ranked(
            &p,
            None,
            &input("busan", None),
            None,
            None,
            &crate::services::recommendations::unreserved(),
            Relevance::default(),
            ReviewContext::none(now),
        )
        .unwrap()
        .1;
        assert!(
            item.reasons
                .contains(&"마감이 10일 남았어요! 서두르세요.".to_owned()),
            "{:?}",
            item.reasons
        );
        // Audit L4: days are Korean calendar days. Tomorrow 18:00 KST seen
        // today 20:00 KST is one day away, not "today".
        let evening = DateTime::parse_from_rfc3339("2026-01-01T11:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        p.deadline_at = Some(
            DateTime::parse_from_rfc3339("2026-01-02T09:00:00Z")
                .unwrap()
                .with_timezone(&Utc),
        );
        let item = evaluate_ranked(
            &p,
            None,
            &input("busan", None),
            None,
            None,
            &crate::services::recommendations::unreserved(),
            Relevance::default(),
            ReviewContext::none(evening),
        )
        .unwrap()
        .1;
        assert!(
            item.reasons
                .contains(&"마감이 1일 남았어요! 서두르세요.".to_owned()),
            "{:?}",
            item.reasons
        );
    }

    /// Audit M3: an auto-published "대학생" corporate offer
    /// (`audience_scope: higher_education`, no explicit statuses) is for
    /// university students: a graduate is hidden, an unanswered status is
    /// asked for, and the decision query carries the key.
    #[test]
    fn a_higher_education_offer_without_statuses_is_for_students() {
        let mut p = program("대학생 할인", None, (None, None));
        p.program_type = "corporate_benefit".into();
        p.source_type = "corporate_official".into();
        p.normalized_payload =
            Some(json!({"display": "verbatim", "audience_scope": "higher_education"}));
        let mut graduate = input("busan", None);
        graduate.birth_year = mazimi_core::seoul_year(Utc::now()) - 30;
        graduate.enrollment_status = Some("graduated".into());
        graduate.employment_status = Some("employed".into());
        assert_eq!(
            evaluate(&p, None, &graduate, None, None).err(),
            Some(ExclusionReason::Enrollment)
        );
        let unanswered = input("busan", None);
        let item = evaluate(&p, None, &unanswered, None, None)
            .expect("listed")
            .1;
        assert_eq!(item.eligibility_status, "unknown");
        assert!(
            item.missing_checks
                .contains(&condition_review::profile_label("enrollment_status")),
            "{:?}",
            item.missing_checks
        );
        let mut student = unanswered.clone();
        student.enrollment_status = Some("enrolled".into());
        assert!(evaluate(&p, None, &student, None, None).is_ok());
        assert!(
            decision_columns().contains("'audience_scope', normalized_payload->'audience_scope'")
        );
    }

    /// Client audit R-H1: a scholarship's missing check names the field its
    /// rule reads, never a hard-coded 소득분위 the programme may not ask.
    #[test]
    fn a_scholarship_asks_the_income_field_its_rule_reads() {
        let mut p = program("국가장학금", None, (None, None));
        p.program_type = "scholarship".into();
        let i = input("busan", None);
        let income = condition_review::profile_label("income_bracket");
        let kosaf = condition_review::profile_label("kosaf_support_bracket");
        let unruled = listed(&p, &i, None);
        assert!(
            !unruled.missing_checks.contains(&income),
            "{:?}",
            unruled.missing_checks
        );
        let mut rule = passing_rule();
        let node = json!({"field": "kosaf_support_bracket", "op": "lte", "value": 8});
        rule.rule_json = json!({"all": [node]});
        rule.hard_filter_json = Some(json!({"all": [node]}));
        let ruled = listed(&p, &i, Some(&rule));
        assert!(
            ruled.missing_checks.contains(&kosaf),
            "{:?}",
            ruled.missing_checks
        );
        // The question names the field the rule reads.
        let asked: Vec<_> = ruled
            .remaining_checks
            .iter()
            .filter_map(|c| c.question_id.as_deref())
            .collect();
        assert!(asked.contains(&"kosaf_support_bracket"), "{asked:?}");
        assert!(!asked.contains(&"income_bracket"), "{asked:?}");
    }

    #[test]
    fn a_requested_demoted_row_is_listed_but_never_passes() {
        // Review-final M-2: a question that asks for a demoted target keeps
        // its rows listed; the stored tier still caps them, as it caps a row
        // an exempt profile keeps (child_only for a likely parent).
        let rule = passing_rule();
        let mut older = input("busan", None);
        older.birth_year = mazimi_core::seoul_year(Utc::now()) - 30;
        for (verdict, target, requested) in [
            (
                "off_target",
                Some("farm_fishery"),
                &[youth_fit::Target::FarmFishery][..],
            ),
            ("off_target", Some("elder"), &[youth_fit::Target::Elder][..]),
            (
                "off_target",
                Some("other"),
                &[youth_fit::Target::Organisation][..],
            ),
            ("child_only", Some("child"), &[youth_fit::Target::Child][..]),
            ("child_only", Some("child"), &[][..]),
        ] {
            let p = program("생활 지원", Some(vec!["busan"]), (None, None));
            let gate = GateColumns {
                youth_fit: Some(verdict.to_owned()),
                youth_fit_target: target.map(str::to_owned),
                ..GateColumns::default()
            };
            let facts = gate.facts(&p, None);
            let profile = audience_profile(&older, mazimi_core::seoul_date(Utc::now()));
            let requested = if target == Some("other") {
                &[][..]
            } else {
                requested
            };
            let Ok((youth, membership)) =
                row_gates(&facts, &older, &profile, RecommendScope::All, requested)
            else {
                // The organisation row is not requested by its own target
                // word here: hidden, as before.
                assert_eq!(target, Some("other"));
                continue;
            };
            let (_, item) = evaluate_ranked(
                &p,
                None,
                &older,
                None,
                Some(&rule),
                &membership,
                Relevance {
                    own_group: youth,
                    ..Relevance::default()
                },
                ReviewContext::none(Utc::now()),
            )
            .expect("listed");
            assert_eq!(item.eligibility_status, "unknown", "{verdict} {target:?}");
            assert!(
                item.missing_checks
                    .contains(&condition_review::labels::TARGET.to_owned()),
                "{verdict} {target:?}: {:?}",
                item.missing_checks
            );
        }
    }

    /// A coded group no profile answers (`target_group`, ingestion H1) and
    /// a stored tier that caps the row (`audience::membership`, review-final
    /// M-2) are one fact: who the row is for. The card names it once, with
    /// the target wording, and asks no profile question for it; a coded
    /// gender reads as the gender check kind, also without a question.
    /// Verify V-M1: the list never attaches a question to a field the
    /// profile answered ("대학 (전문대 포함)" on a 전문대-only row); the check
    /// keeps its label.
    #[test]
    fn the_list_asks_no_question_for_an_answered_field() {
        let mut rule = passing_rule();
        let node = json!({"all": [
            {"field": "region_code", "op": "eq", "value": "busan"},
            {"field": "school_type", "op": "in", "value": ["college"]}
        ]});
        rule.rule_json = node.clone();
        rule.hard_filter_json = Some(node);
        let mut student = input("busan", None);
        student.school_type = Some("university".into());
        let p = program("전문대 장학금", Some(vec!["busan"]), (None, None));
        let (_, item) = evaluate(&p, None, &student, None, Some(&rule)).expect("listed");
        assert_eq!(item.eligibility_status, "unknown");
        let school: Vec<_> = item
            .remaining_checks
            .iter()
            .filter(|c| c.label.contains("학교 유형"))
            .collect();
        assert!(!school.is_empty(), "{:?}", item.remaining_checks);
        assert!(
            school.iter().all(|c| c.question_id.is_none()),
            "{:?}",
            item.remaining_checks
        );
    }

    #[test]
    fn a_coded_group_and_a_capping_tier_name_the_target_once() {
        let mut rule = passing_rule();
        let node = json!({"all": [
            {"field": "region_code", "op": "eq", "value": "busan"},
            {"field": "target_group", "op": "in", "value": ["farmer"], "severity": "label"},
            {"field": "gender", "op": "eq", "value": "female", "severity": "label"}
        ]});
        rule.rule_json = node.clone();
        rule.hard_filter_json = Some(node);
        let mut older = input("busan", None);
        older.birth_year = mazimi_core::seoul_year(Utc::now()) - 30;
        let p = program("영농 정착 지원", Some(vec!["busan"]), (None, None));
        let gate = GateColumns {
            youth_fit: Some("off_target".to_owned()),
            youth_fit_target: Some("farm_fishery".to_owned()),
            ..GateColumns::default()
        };
        let facts = gate.facts(&p, None);
        let profile = audience_profile(&older, mazimi_core::seoul_date(Utc::now()));
        let (youth, membership) = row_gates(
            &facts,
            &older,
            &profile,
            RecommendScope::All,
            &[youth_fit::Target::FarmFishery],
        )
        .expect("requested");
        let (_, item) = evaluate_ranked(
            &p,
            None,
            &older,
            None,
            Some(&rule),
            &membership,
            Relevance {
                own_group: youth,
                ..Relevance::default()
            },
            ReviewContext::none(Utc::now()),
        )
        .expect("listed");
        assert_eq!(item.eligibility_status, "unknown");
        let target = condition_review::labels::TARGET.to_owned();
        let gender = condition_review::CHECK_KINDS
            .iter()
            .find(|(kind, _)| *kind == "gender")
            .map(|(_, label)| (*label).to_owned())
            .unwrap();
        for (name, list) in [
            ("missing_checks", item.missing_checks.clone()),
            (
                "remaining_checks",
                item.remaining_checks
                    .iter()
                    .map(|c| c.label.clone())
                    .collect(),
            ),
        ] {
            assert_eq!(
                list.iter().filter(|l| l.contains("지원 대상")).count(),
                1,
                "{name}: {list:?}"
            );
            assert!(list.contains(&target), "{name}: {list:?}");
            assert_eq!(
                list.iter().filter(|l| l.contains("성별")).count(),
                1,
                "{name}: {list:?}"
            );
            assert!(list.contains(&gender), "{name}: {list:?}");
        }
        for field in mazimi_core::rule_engine::NO_PROFILE_ANSWER {
            assert!(
                item.remaining_checks
                    .iter()
                    .all(|c| c.question_id.as_deref() != Some(*field)),
                "{field}: {:?}",
                item.remaining_checks
            );
        }
    }

    /// Review R-H2 (twin of audit M5): a row reserved for a group the
    /// user is not known to be in is listed only as unknown: never pass,
    /// never verified, with the question or "지원 대상" as remaining check.
    /// An answered "no" on a closed list hides it; an answered "yes" passes.
    #[test]
    fn an_unanswered_reserved_group_is_listed_but_never_passes() {
        let rule = passing_rule();
        let list = |title: &str, target: &str, input: &ProfileInput| {
            let mut p = program(title, Some(vec!["busan"]), (None, None));
            p.source_type = "gov_benefits".into();
            p.raw_payload = Some(json!({"지원대상": target, "사용자구분": "개인"}));
            evaluate(&p, None, input, None, Some(&rule))
        };
        let unanswered = input("busan", None);
        let item = list("장애인 보조기기 지원", "○ 등록 장애인", &unanswered)
            .expect("listed")
            .1;
        assert_eq!(item.eligibility_status, "unknown");
        assert!(!item.conditions_verified && !item.verified);
        assert!(
            item.missing_checks
                .contains(&condition_review::profile_label("has_disability")),
            "{:?}",
            item.missing_checks
        );
        assert!(
            item.conditions.conditions_unknown >= 1,
            "{:?}",
            item.conditions
        );
        // An open list read for an answered "no": listed, unknown, 지원 대상.
        let mut no = unanswered.clone();
        no.has_disability = Some(false);
        no.veteran_family = Some(false);
        no.is_multicultural_family = Some(false);
        for target in [
            "○ 장애인(지체, 뇌병변)",
            "○ 장애인 및 그 가족",
            "○ 40대 이상 중장년 구직자 및 재직자",
        ] {
            let item = list("생활 지원", target, &no).expect("listed").1;
            assert_eq!(item.eligibility_status, "unknown", "{target}");
            assert!(
                item.missing_checks
                    .contains(&condition_review::labels::TARGET.to_owned()),
                "{target}: {:?}",
                item.missing_checks
            );
        }
        // A closed list answered "no": hidden. Answered "yes": pass.
        assert_eq!(
            list("장애인 보조기기 지원", "○ 등록 장애인", &no).err(),
            Some(ExclusionReason::TargetGroup)
        );
        // The veteran question asks of the family too.
        assert_eq!(
            list("생활 지원", "○ 국가유공자 및 유족", &no).err(),
            Some(ExclusionReason::TargetGroup)
        );
        let mut yes = unanswered.clone();
        yes.has_disability = Some(true);
        let item = list("장애인 보조기기 지원", "○ 등록 장애인", &yes)
            .expect("listed")
            .1;
        assert_eq!(item.eligibility_status, "pass");
        // The youth_fit tier reads the same flag through the same check.
        let p = program("보조기기 지원", Some(vec!["busan"]), (None, None));
        let m = program_membership(
            &p,
            Some(youth_fit::Tier {
                verdict: youth_fit::Verdict::DisabilityOnly,
                target: Some(youth_fit::Target::Disability),
            }),
            &audience_profile(&unanswered, mazimi_core::seoul_date(Utc::now())),
        );
        assert_eq!(m.checks()[0].missing_field, Some("has_disability"));
        let item = evaluate_ranked(
            &p,
            None,
            &unanswered,
            None,
            Some(&rule),
            &m,
            Relevance::default(),
            ReviewContext::none(Utc::now()),
        )
        .unwrap()
        .1;
        assert_eq!(item.eligibility_status, "unknown");
    }

    /// Review H4: the assistant's search and bundles (`RecommendScope::All`)
    /// must reach 산모·신생아 programmes; the youth list leaves them out as
    /// outside its scope, not as a target-group exclusion.
    #[test]
    fn unflagged_groups_are_only_outside_the_youth_scope() {
        let birth = AudienceText {
            source_type: "gov_benefits",
            title: "산모·신생아 건강관리 지원",
            target: Some("○ 출산가정"),
            applicant_kinds: Some("개인"),
            ..Default::default()
        };
        let profile = audience_profile(&input("seoul", None), mazimi_core::seoul_date(Utc::now()));
        // Listed with one Unknown membership check: no profile answer
        // confirms 출산가정, so the row never passes (review R-H2).
        assert_eq!(gate(&birth, &profile, RecommendScope::All), Ok((false, 1)));
        assert_eq!(
            gate(&birth, &profile, RecommendScope::Youth),
            Err(ExclusionReason::OutsideYouthScope)
        );
    }

    /// Pre-merge (mutation g): a stored profile that fails validation (an
    /// out-of-range income bracket) gives the card no list decision, even on
    /// a row whose rule passes for a valid profile.
    #[tokio::test]
    async fn an_invalid_stored_profile_never_passes_the_card() {
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("TEST_DATABASE_URL: this test needs a database");
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .unwrap();
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,is_active,
                 regions,region_districts,deadline_at,application_start_at)
             VALUES($1,'policy','manual',$2,'청년 생활 지원','active',true,ARRAY['busan'],'{}',
                 now()+interval '20 days', now()-interval '1 day')",
        )
        .bind(id)
        .bind(format!("invalid-profile-{id}"))
        .execute(&pool)
        .await
        .unwrap();
        let busan = json!({"field": "region_code", "op": "eq", "value": "busan"});
        sqlx::query("INSERT INTO eligibility_rules(program_id,rule_json,hard_filter_json,version) VALUES($1,$2,$2,1)")
            .bind(id)
            .bind(&busan)
            .execute(&pool)
            .await
            .unwrap();
        let profile: mazimi_core::models::UserProfile = serde_json::from_value(json!({
            "user_id": Uuid::nil(), "birth_year": 2000, "region_code": "busan", "city_code": null,
            "school_name": null, "school_year": null, "enrollment_status": null,
            "employment_status": null, "major_group": null, "income_bracket": 11,
            "kosaf_support_bracket": null, "housing_type": null, "household_size": null,
            "has_disability": null, "is_multicultural_family": null,
            "is_low_income_household": null, "veteran_family": null,
            "preferred_categories": [], "school_type": null, "age_band": null,
            "profile_version": 1, "updated_at": Utc::now(), "nickname": null,
            "profile_image_url": null
        }))
        .unwrap();
        let prog: Program = sqlx::query_as("SELECT * FROM programs WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        let rule: Option<EligibilityRule> =
            sqlx::query_as("SELECT * FROM eligibility_rules WHERE program_id=$1")
                .bind(id)
                .fetch_optional(&pool)
                .await
                .unwrap();
        let mut connection = pool.acquire().await.unwrap();
        let listed = decide_on(
            &mut connection,
            &prog,
            None,
            Some(&profile),
            None,
            rule.as_ref(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(listed, None, "an invalid profile decides nothing");
        let mut valid = profile.clone();
        valid.income_bracket = Some(3);
        let control = decide_on(
            &mut connection,
            &prog,
            None,
            Some(&valid),
            None,
            rule.as_ref(),
            None,
        )
        .await
        .unwrap();
        assert_eq!(
            control,
            Some(Listing::Pass { verified: false }),
            "the same row passes a valid profile"
        );
        // The card reads `unknown` without a decision
        // (`eligibility::tests::an_open_listing_never_passes_the_card`).
        sqlx::query("DELETE FROM programs WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }

    /// Round 2 (arch M2a): the card's decision and the list agree on every
    /// row, hidden or listed: one row per reason the list can hide for, and
    /// listed rows with and without a passing rule. Same membership, same
    /// `pass`.
    #[tokio::test]
    async fn the_card_decision_and_the_list_agree_on_every_row() {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            eprintln!("TEST_DATABASE_URL unset; skipping");
            return;
        };
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect(&url)
            .await
            .unwrap();
        let busan = json!({"field": "region_code", "op": "eq", "value": "busan"});
        // (case, insert columns, hard filter)
        let cases: Vec<(&str, Value, Option<Value>)> = vec![
            ("listed_pass", json!({}), Some(busan.clone())),
            ("listed_unknown", json!({}), None),
            // Published, not yet open (a closed one is not in current_programs).
            ("not_open", json!({"opens_in_days": 5}), None),
            ("age", json!({"max_age": 18}), None),
            ("region", json!({"regions": ["seoul"]}), None),
            (
                "school",
                json!({"program_type": "campus_benefit", "university_id": "pusan"}),
                None,
            ),
            (
                "enrollment",
                json!({"normalized_payload": {"enrollment_statuses": ["on_leave"]}}),
                None,
            ),
            ("scope", json!({"regions": ["unknown"]}), None),
            (
                "hard_rule",
                json!({}),
                Some(json!({"field": "region_code", "op": "eq", "value": "seoul"})),
            ),
            ("rule_unavailable", json!({}), Some(json!({"bogus": true}))),
            (
                "not_individual",
                // A non-youth title: for a youth programme the sibling's
                // `audience` reads 보조금24 kinds as individual.
                json!({"title": "사회복지시설 운영비 지원", "source_type": "gov_benefits",
                "raw_payload": {"사용자구분": "법인/시설/단체", "지원대상": "법인"}}),
                None,
            ),
            // Audience membership outcomes (the sibling's `audience::membership`).
            (
                "closed_outsider",
                json!({"title": "어르신 교통비 지원"}),
                None,
            ),
            (
                "open_list",
                json!({"title": "가족 돌봄 지원", "source_type": "gov_benefits",
                "raw_payload": {"사용자구분": "개인", "지원대상": "○ 장애인 및 그 가족"}}),
                Some(busan.clone()),
            ),
            (
                "unanswered_flag",
                json!({"title": "장애인 보조기기 지원", "source_type": "gov_benefits",
                "raw_payload": {"사용자구분": "개인", "지원대상": "○ 등록 장애인"}}),
                Some(busan.clone()),
            ),
            (
                "income",
                json!({"normalized_payload": {"income_median_bands": ["0-50"]}}),
                None,
            ),
        ];
        // The outcome each row must get from both the list and the card.
        let expected = |case: &str| match case {
            "listed_pass" => "pass",
            "listed_unknown" | "income" => "open",
            "open_list" | "unanswered_flag" => "open_audience",
            _ => "hidden",
        };
        let mut ids = Vec::new();
        for (case, columns, hard) in &cases {
            let id = Uuid::new_v4();
            let get = |k: &str| columns.get(k).cloned().unwrap_or(Value::Null);
            sqlx::query(
                "INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,is_active,
                     regions,region_districts,deadline_at,max_age,university_id,normalized_payload,raw_payload,application_start_at)
                 VALUES($1,COALESCE($2,'policy'),COALESCE($3,'manual'),$4,COALESCE($5,'청년 생활 지원'),'active',true,
                     $6,'{}',
                     COALESCE($7::timestamptz, now()+interval '20 days'),$8,$9,$10,$11,
                     now() + make_interval(days => $12))",
            )
            .bind(id)
            .bind(get("program_type").as_str().map(str::to_owned))
            .bind(get("source_type").as_str().map(str::to_owned))
            .bind(format!("agree-{case}-{id}"))
            .bind(get("title").as_str().map(str::to_owned))
            .bind(
                get("regions")
                    .as_array()
                    .map(|r| r.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
                    .unwrap_or_else(|| vec!["busan".to_owned()]),
            )
            .bind(get("deadline_at").as_str().map(str::to_owned))
            .bind(get("max_age").as_i64().map(|n| n as i32))
            .bind(get("university_id").as_str().map(str::to_owned))
            .bind(columns.get("normalized_payload").cloned())
            .bind(columns.get("raw_payload").cloned())
            .bind(get("opens_in_days").as_i64().map_or(-1, |d| d as i32))
            .execute(&pool)
            .await
            .unwrap();
            if let Some(hard) = hard {
                sqlx::query("INSERT INTO eligibility_rules(program_id,rule_json,hard_filter_json,version) VALUES($1,$2,$2,1)")
                    .bind(id)
                    .bind(hard)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
            ids.push((*case, id));
        }
        let profile: mazimi_core::models::UserProfile = serde_json::from_value(json!({
            "user_id": Uuid::nil(), "birth_year": 2000, "region_code": "busan", "city_code": null,
            "school_name": null, "school_year": null, "enrollment_status": "enrolled",
            "employment_status": null, "major_group": null, "income_bracket": null,
            "kosaf_support_bracket": null, "housing_type": null, "household_size": null,
            "has_disability": null, "is_multicultural_family": null,
            "is_low_income_household": null, "veteran_family": null,
            "preferred_categories": [], "school_type": null, "age_band": null,
            "income_median_band": "le60", "profile_version": 1,
            "updated_at": Utc::now(), "nickname": null, "profile_image_url": null
        }))
        .unwrap();
        let mut member = profile.clone();
        member.has_disability = Some(true);
        let preview_of = |p: &mazimi_core::models::UserProfile| {
            super::super::benefit_assistant::bundles::profile_input(p.clone()).unwrap()
        };
        let list = preview(
            &pool,
            preview_of(&profile),
            RecommendScope::All,
            None,
            Some(Uuid::nil()),
        )
        .await
        .unwrap();
        let member_list = preview(
            &pool,
            preview_of(&member),
            RecommendScope::All,
            None,
            Some(Uuid::nil()),
        )
        .await
        .unwrap();
        let mut connection = pool.acquire().await.unwrap();
        let mut hidden = 0;
        for (case, id) in &ids {
            let prog: Program = sqlx::query_as("SELECT * FROM programs WHERE id=$1")
                .bind(id)
                .fetch_one(&mut *connection)
                .await
                .unwrap();
            let rule: Option<EligibilityRule> =
                sqlx::query_as("SELECT * FROM eligibility_rules WHERE program_id=$1")
                    .bind(id)
                    .fetch_optional(&mut *connection)
                    .await
                    .unwrap();
            let university: Option<String> =
                sqlx::query_scalar("SELECT university_id FROM programs WHERE id=$1")
                    .bind(id)
                    .fetch_one(&mut *connection)
                    .await
                    .unwrap();
            let card = decide_on(
                &mut connection,
                &prog,
                university.as_deref(),
                Some(&profile),
                None,
                rule.as_ref(),
                None,
            )
            .await
            .unwrap()
            .unwrap_or_else(|| panic!("{case}: the profile decides"));
            let listed = list.items.iter().find(|item| item.program_id == *id);
            let list_outcome = match listed {
                None => "hidden",
                Some(item) if item.eligibility_status == "pass" => "pass",
                Some(item)
                    if item.missing_checks.iter().any(|c| {
                        c == condition_review::labels::TARGET
                            || c == &condition_review::profile_label("has_disability")
                    }) =>
                {
                    "open_audience"
                }
                Some(_) => "open",
            };
            let card_outcome = match card {
                Listing::Hidden(_) => "hidden",
                Listing::Pass { .. } => "pass",
                Listing::Open {
                    audience_open: true,
                } => "open_audience",
                Listing::Open {
                    audience_open: false,
                } => "open",
            };
            assert_eq!(card_outcome, expected(case), "{case}: card {card:?}");
            assert_eq!(list_outcome, expected(case), "{case}: list {listed:?}");
            hidden += usize::from(matches!(card, Listing::Hidden(_)));
            // A member of the reserved group passes on both.
            if *case == "unanswered_flag" {
                let card = decide_on(
                    &mut connection,
                    &prog,
                    university.as_deref(),
                    Some(&member),
                    None,
                    rule.as_ref(),
                    None,
                )
                .await
                .unwrap();
                assert!(matches!(card, Some(Listing::Pass { .. })), "member card");
                let item = member_list.items.iter().find(|item| item.program_id == *id);
                assert_eq!(
                    item.map(|i| i.eligibility_status.as_str()),
                    Some("pass"),
                    "member list"
                );
            }
        }
        assert_eq!(hidden, 10, "{hidden} hidden");
        let all: Vec<Uuid> = ids.iter().map(|(_, id)| *id).collect();
        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(&all)
            .execute(&pool)
            .await
            .unwrap();
    }

    /// Round 2 (arch M3): a profile field the search read from the question
    /// is an input of the decision. A check it passes counts as unknown, so
    /// status, verified, counts and reasons all follow; a contradiction
    /// still hides the row.
    #[test]
    fn an_assumed_field_never_passes_a_check() {
        let mut p = program("부산 청년 지원", Some(vec!["busan"]), (None, None));
        p.normalized_payload = Some(json!({"enrollment_statuses": ["enrolled"]}));
        let mut i = input("busan", None);
        i.enrollment_status = Some("enrolled".into());
        let rule = passing_rule();
        let decide = |assumed: &[&str]| {
            evaluate_assumed(
                &p,
                None,
                &i,
                None,
                Some(&rule),
                &unreserved(),
                Relevance::default(),
                ReviewContext::none(Utc::now()),
                assumed,
            )
        };
        let own = decide(&[]).unwrap().1;
        assert_eq!(own.eligibility_status, "pass");
        for assumed in [
            &["region_code"][..],
            &["enrollment_status"],
            &["region_code", "enrollment_status"],
        ] {
            let item = decide(assumed).unwrap().1;
            assert_eq!(item.eligibility_status, "unknown", "{assumed:?}");
            assert!(!item.conditions_verified, "{assumed:?}");
            assert!(
                item.conditions.conditions_met < own.conditions.conditions_met,
                "{assumed:?}"
            );
            for field in assumed {
                assert!(
                    !item
                        .reasons
                        .iter()
                        .any(|r| mazimi_core::is_reason_for(field, r)),
                    "{field}: {:?}",
                    item.reasons
                );
            }
        }
        // Re-review 6 H2, now at the decision (it was the search's rewrite):
        // a rule-checked row and an inline row (no rule) both lose the
        // residence reason under an assumed region and keep it otherwise.
        let daegu = program("대구 청년 지원", Some(vec!["daegu"]), (None, None));
        let mut rule_row = passing_rule();
        rule_row.rule_json = json!({"field": "region_code", "op": "eq", "value": "daegu"});
        rule_row.hard_filter_json = Some(rule_row.rule_json.clone());
        let asker = input("daegu", None);
        for rule in [Some(&rule_row), None] {
            let reasons = |assumed: &[&str]| {
                evaluate_assumed(
                    &daegu,
                    None,
                    &asker,
                    None,
                    rule,
                    &unreserved(),
                    Relevance::default(),
                    ReviewContext::none(Utc::now()),
                    assumed,
                )
                .unwrap()
                .1
                .reasons
            };
            assert!(
                reasons(&[])
                    .iter()
                    .any(|r| mazimi_core::is_residence_reason(r)),
                "{rule:?}"
            );
            assert!(
                !reasons(&["region_code"]).iter().any(|r| r.contains("거주")),
                "{rule:?}"
            );
        }
        // A contradiction under the assumed reading still hides the row.
        let seoul = input("seoul", None);
        assert!(evaluate_assumed(
            &p,
            None,
            &seoul,
            None,
            Some(&rule),
            &unreserved(),
            Relevance::default(),
            ReviewContext::none(Utc::now()),
            &["region_code"]
        )
        .is_err());
    }

    /// Audit 2026-12-09 #1, #4: the list is decided over a cached snapshot
    /// whose generation follows every input of a row. A new row, a new rule
    /// version and a changed notice condition reach the next request; a
    /// sync that only moves the clock or a view counter keeps the
    /// generation. `limit` serves a page while the totals count the whole
    /// list, and the status endpoint reads each row's own status.
    #[tokio::test]
    async fn the_cached_catalogue_follows_every_input_and_serves_statuses() {
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        let tag = format!("snapcache-{}", Uuid::new_v4().simple());
        let insert = |title: &'static str, regions: Vec<&'static str>, opens_in_days: i32| {
            let pool = pool.clone();
            let tag = tag.clone();
            async move {
                sqlx::query_scalar::<_, Uuid>(
                    "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,
                         regions,region_districts,deadline_at,application_start_at,raw_payload)
                     VALUES('policy','gov_benefits',$1,$2,'active',true,$3,'{}',now()+interval '40 days',
                         now()+make_interval(days => $4),'{\"지원대상\": \"청년\", \"사용자구분\": \"개인\"}'::jsonb)
                     RETURNING id",
                )
                .bind(format!("{tag}-{title}"))
                .bind(format!("청년 {title} {tag}"))
                .bind(regions.into_iter().map(str::to_owned).collect::<Vec<_>>())
                .bind(opens_in_days)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        let busan = insert("부산", vec!["busan"], -1).await;
        let seoul = insert("서울", vec!["seoul"], -1).await;
        let later = insert("예정", vec!["busan"], 5).await;
        let mut input = input("busan", None);
        input.birth_year = mazimi_core::seoul_year(Utc::now()) - 25;
        let run = |input: ProfileInput, limit: Option<usize>| {
            let pool = pool.clone();
            async move {
                preview(&pool, input, RecommendScope::All, limit, Some(Uuid::nil()))
                    .await
                    .unwrap()
            }
        };
        let statuses = |input: ProfileInput, ids: Vec<Uuid>| {
            let pool = pool.clone();
            async move {
                let mut connection = pool.acquire().await.unwrap();
                condition_statuses(&mut connection, input, &ids)
                    .await
                    .unwrap()
                    .0
                    .into_iter()
                    .map(|(id, status, _)| (id, status))
                    .collect::<HashMap<_, _>>()
            }
        };
        let generation = || {
            let pool = pool.clone();
            async move {
                let mut connection = pool.acquire().await.unwrap();
                super::super::recommendation_cache::snapshot(&mut connection)
                    .await
                    .unwrap()
                    .generation
            }
        };

        let list = run(input.clone(), None).await;
        let listed = |list: &RecommendationResult, id: Uuid| {
            list.items.iter().find(|i| i.program_id == id).cloned()
        };
        let item = listed(&list, busan).expect("the busan row is listed");
        assert!(
            listed(&list, seoul).is_none(),
            "another sido's row is hidden"
        );
        assert!(
            listed(&list, later).is_none(),
            "a row not open yet is hidden"
        );
        // Region pass; the notice itself was never read into a rule.
        assert_eq!(
            item.conditions.status(),
            ConditionStatus::Partial { met: 1, total: 2 }
        );
        let unknown_id = Uuid::new_v4();
        let read = statuses(input.clone(), vec![busan, seoul, later, unknown_id]).await;
        assert_eq!(read[&busan], item.conditions.status());
        assert_eq!(
            read[&seoul],
            ConditionStatus::Failed,
            "a contradicted region"
        );
        assert_eq!(
            read[&later],
            ConditionStatus::None,
            "not open is no condition"
        );
        assert_eq!(read[&unknown_id], ConditionStatus::None);

        // A page: the first item only, the totals of the whole list. Both
        // are read over one generation: other tests change the shared
        // catalogue, so a pair that straddles a change is read again.
        let (list, page) = {
            let mut tries = 0;
            loop {
                let at = generation().await;
                let list = run(input.clone(), None).await;
                let page = run(input.clone(), Some(1)).await;
                if generation().await == at {
                    break (list, page);
                }
                tries += 1;
                assert!(tries < 50, "the catalogue never held still");
            }
        };
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.total_available, list.total_available);
        assert_eq!(page.filter_summary, list.filter_summary);
        assert_eq!(page.items[0].program_id, list.items[0].program_id);

        // A sync that rewrites the clock and a view counter: same generation.
        // The generation follows the whole shared catalogue, so a write by
        // another test can land in between: each try writes a new counter
        // and one unchanged generation proves it (a write that changed it
        // would change it on every try).
        let mut tries = 0;
        let before = loop {
            let before = generation().await;
            sqlx::query(
                "UPDATE programs SET last_synced_at = now(), updated_at = now(),
                     raw_payload = raw_payload || jsonb_build_object('조회수', 99 + $2) WHERE id = $1",
            )
            .bind(busan)
            .bind(tries)
            .execute(&pool)
            .await
            .unwrap();
            if generation().await == before {
                break before;
            }
            tries += 1;
            assert!(tries < 50, "nothing the list reads changed");
        };

        // A notice rule read from the text: the row is decided on it at once.
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json,hard_filter_json,version)
             VALUES($1,$2,$2,1)",
        )
        .bind(busan)
        .bind(json!({"field": "region_code", "op": "eq", "value": "busan"}))
        .execute(&pool)
        .await
        .unwrap();
        assert_ne!(generation().await, before);
        let item = listed(&run(input.clone(), None).await, busan).expect("listed");
        assert_eq!(item.eligibility_status, "pass");
        assert_eq!(
            item.conditions.status(),
            ConditionStatus::AllMet { met: 1, total: 1 }
        );
        // An official condition change the profile fails: hidden at once,
        // `failed` where explore shows it.
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json,hard_filter_json,version)
             VALUES($1,$2,$2,2)",
        )
        .bind(busan)
        .bind(json!({"field": "enrollment_status", "op": "eq", "value": "enrolled"}))
        .execute(&pool)
        .await
        .unwrap();
        let mut graduate = input.clone();
        graduate.enrollment_status = Some("graduated".into());
        assert!(listed(&run(graduate.clone(), None).await, busan).is_none());
        assert_eq!(
            statuses(graduate.clone(), vec![busan]).await[&busan],
            ConditionStatus::Failed
        );
        // A profile change is a new list: enrolled passes the new rule.
        let mut enrolled = input.clone();
        enrolled.enrollment_status = Some("enrolled".into());
        assert!(listed(&run(enrolled, None).await, busan).is_some());
        // A new row is listed on the next request.
        let fresh = insert("신규", vec!["busan"], -1).await;
        assert!(listed(&run(input.clone(), None).await, fresh).is_some());
        // A row closed by its source leaves the list.
        sqlx::query("UPDATE programs SET is_active = false WHERE id = $1")
            .bind(fresh)
            .execute(&pool)
            .await
            .unwrap();
        assert!(listed(&run(input.clone(), None).await, fresh).is_none());

        sqlx::query("DELETE FROM eligibility_rules WHERE program_id = ANY($1)")
            .bind(vec![busan, seoul, later, fresh])
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(vec![busan, seoul, later, fresh])
            .execute(&pool)
            .await
            .unwrap();
    }
}
