//! Alternate official sources: what happens to a corporate offer once every
//! page it rests on is closed to our reader (robots disallows it, a wall
//! answers our agent, the page shows its text only in a browser).
//!
//! Such an offer is hidden by an `access_revoked` hold on each of its
//! sources, and nothing lifted that hold unless the same page opened again.
//! This job gives the hold two exits, both without a person:
//!
//! 1. **Another official page confirms the offer.** A programme may rest on
//!    more than one source (`program_source_monitors`). For a programme
//!    with stored quotes, the job looks on its official hosts for a page our
//!    reader may read on which every stored quote reads verbatim with its
//!    stored values ([`evidence::evaluate_fact`] against the fact's own
//!    baseline: the reading the evidence job already uses). Two such reads
//!    of one page at least [`STABLE_AFTER`] apart make the page the
//!    programme's source ([`switch_source`]): a new `evidence_auto` monitor,
//!    the closed one retired, the hold replaced by `evidence_failed`. The
//!    offer is shown again only when the evidence job confirms it there, by
//!    its own rules.
//! 2. **No official page our reader may read states it.** A programme
//!    closed for [`RETIRE_AFTER`] whose sources were proven still closed in
//!    [`MIN_ROUNDS`] searches is retired as `source_unreadable`
//!    ([`retire`]). It was already hidden; retired, it no longer blocks
//!    intake's dedup gate, so the brand's offer is derived afresh from
//!    whichever page opens first.
//!
//! **Official hosts** are data, never code: the verified source domains
//! that pass [`policy::DOMAIN_POLICY_SQL`] and belong to the programme's
//! own sources or to one of its brands (`benefit_source_domains.brand_id`,
//! `benefit_source_domain_brands`). The job registers no host.
//!
//! **Where pages come from**: each host's sitemaps
//! ([`evidence::sitemap_urls`]) and the same-host links of its front page,
//! two links deep ([`intake::same_host_links`]); closest path to the closed
//! page first. Every request goes through the polite [`DomainSession`]:
//! robots for our agent per path, the opt-out before every request, the
//! shared per-domain slot, at most [`FETCHES_PER_HOST`] pages a host a run.
//! A page counts only when the census's own rule rates it direct HTML
//! ([`policy::rate_lane`]).
//!
//! A programme with no stored quote (a person's review was all it rested
//! on) has nothing a page could confirm. If it is a points membership
//! (`programs.benefit_category = 'membership'`), a page stands in when it
//! states the membership of one of the programme's brands so that the whole
//! intake check passes ([`reads_membership`]: the membership reader, the
//! quote and ending gates, every condition of the section carried, the
//! template against the page), the same offer on both reads. The page then
//! becomes its source as a person's (`human`) monitor marked
//! `read_scope = 'membership'`; intake reads it, stores the page's own
//! sentences as the facts, rewrites the shown text from them and shows the
//! offer through the publish gate. Any other programme without a quote
//! names nothing a page could be matched to: no page is read for it and
//! only exit 2 applies.
//!
//! **Held programmes with no way back** ([`select_unrestorable`]). A hold
//! other than a closed source is lifted by the evidence job or by intake
//! rereading the page. Three kinds of held programme have no such way, and
//! one rule retires them, with the reason on the hold, so the brand's offer
//! can be derived afresh: intake refused every source of the programme on
//! [`MIN_ROUNDS`] days, the first at least [`REFUSED_FOR`] ago
//! ([`intake::REFUSED_DECISION_SQL`], the one list of what a refusal is);
//! every source is one rereading cannot republish
//! ([`evidence::MULTI_OFFER_SOURCE`], [`evidence::VOLATILE_PAGE`]) and the
//! hold is [`RETIRE_AFTER`] old; or a source this job moved it to has not
//! shown it again [`RETIRE_AFTER`] later.
//!
//! `CORPORATE_ALT_SOURCES_MODE` (`off` | `shadow` | `live`, default off).
//! Shadow reads and records (`corporate_alternate_searches`,
//! `corporate_alternate_pages`) and changes no programme. Live also needs
//! the evidence job in live, and moves a membership only while intake
//! publishes ([`intake::live_enabled`]): intake is what reads its new page.

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Duration, Utc};
use reqwest::Url;
use sqlx::{FromRow, PgPool, Postgres, Transaction};
use std::collections::{BTreeMap, HashMap, HashSet};
use tracing::{info, warn};
use uuid::Uuid;

use super::bootstrap::{self, CandidateRow, Scope};
use super::evidence::{self, Ages, FactOutcome, PageEvidence};
use super::http::PageHttp;
use super::intake::{self, same_host_links, url_key};
use super::policy::{self, DomainSession, Fetched, LiveOptOuts, OptOutCheck, PageState, TosSignal};
use super::reverify;
use crate::operations;
use crate::sources::source_access;

/// The kill switch: `off`, `shadow` or `live`.
pub const MODE_FLAG: &str = "CORPORATE_ALT_SOURCES_MODE";
/// Two matching reads of a page at least this far apart before it becomes
/// a programme's source (the stability every automatic publish waits for).
pub const STABLE_AFTER: Duration = Duration::hours(24);
/// A closed programme is searched again this often: the pace at which the
/// evidence job looks at a hidden blocked source.
pub const SEARCH_EVERY: Duration = Duration::days(7);
/// How long every source must have been closed before the programme is
/// retired (a lost door's term, `doors::lifecycle::RETIRE_AFTER_DAYS`).
pub const RETIRE_AFTER: Duration = Duration::days(30);
/// Searches that proved every source still closed before a retirement.
pub const MIN_ROUNDS: i32 = 3;
/// A page that did not match is not read again for this long.
pub const REST_AFTER_NO_MATCH: Duration = Duration::days(30);
/// Programmes examined per run.
pub const PROGRAMMES_PER_RUN: i64 = 20;
/// Page requests per host per run (robots and sitemaps not counted).
pub const FETCHES_PER_HOST: u32 = 6;
/// Links followed from a host's front page.
pub const MAX_LINK_DEPTH: usize = 2;
/// How long ago intake first refused a held programme's source before the
/// programme is retired for it.
pub const REFUSED_FOR: Duration = Duration::days(14);
/// `programs.retirement_reason` of exit 2.
pub const RETIREMENT_REASON: &str = "source_unreadable";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Shadow,
    Live,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Shadow => "shadow",
            Self::Live => "live",
        }
    }
}

pub fn parse_mode(raw: &str) -> Result<Mode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "off" => Ok(Mode::Off),
        "shadow" => Ok(Mode::Shadow),
        "live" => Ok(Mode::Live),
        other => bail!("{MODE_FLAG} must be off, shadow or live, got {other:?}"),
    }
}

/// Live changes programmes only while the evidence job is live too: the
/// job that confirms a switched source and shows the offer again.
pub fn effective_mode(mode: Mode, evidence_live: bool) -> Mode {
    match mode {
        Mode::Live if !evidence_live => Mode::Shadow,
        other => other,
    }
}

/// What one round decided for a programme (`last_outcome`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    /// A source the census has not looked at in its window, or rates direct
    /// HTML: the evidence job or intake owns it. Not a round.
    NotProvenClosed,
    /// Every source is closed and no page matched.
    NoAlternate,
    /// A page matched; its second read is due after [`STABLE_AFTER`].
    Sighted,
    /// A page matched twice; shadow, so nothing moved.
    WouldSwitch,
    Switched,
    /// Closed long enough with no page; shadow, so nothing was retired.
    WouldRetire,
    Retired,
    /// The programme changed under the round (another flow lifted a hold,
    /// retired a source or showed it): nothing was written for it.
    Changed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotProvenClosed => "not_proven_closed",
            Self::NoAlternate => "no_alternate",
            Self::Sighted => "alternate_sighted",
            Self::WouldSwitch => "would_switch",
            Self::Switched => "switched",
            Self::WouldRetire => "would_retire",
            Self::Retired => "retired",
            Self::Changed => "programme_changed",
        }
    }
}

/// Since when an open `access_revoked` hold aliased `h` says its source is
/// closed: the day an older hold was renamed, else the day it was placed.
const BLOCKED_SINCE_SQL: &str = "COALESCE(h.blocked_at, h.created_at)";

/// Whether a programme closed since `blocked_since`, searched `rounds`
/// times with every source proven closed, is retired at `now`. Pure.
pub fn retire_due(blocked_since: DateTime<Utc>, rounds: i32, now: DateTime<Utc>) -> bool {
    rounds >= MIN_ROUNDS && now - blocked_since >= RETIRE_AFTER
}

/// One stored fact as a page must state it.
#[derive(Debug, Clone, FromRow)]
struct Fact {
    program_id: Uuid,
    quote: String,
    window_signature: Option<String>,
    min_age: Option<i32>,
    max_age: Option<i32>,
}

/// Whether `page` states every fact as stored: each quote verbatim, the age
/// it reads equal to the programme's, and the values around it equal to the
/// fact's own baseline. A fact without a baseline of this reader was never
/// confirmed by it, so no other page can stand in for its source. Pure.
fn states_every_fact(page: &PageEvidence, facts: &[Fact]) -> bool {
    !facts.is_empty()
        && facts.iter().all(|fact| {
            let Ok(Some(baseline)) = evidence::window_baseline(fact.window_signature.as_deref())
            else {
                return false;
            };
            matches!(
                evidence::evaluate_fact(
                    page,
                    &fact.quote,
                    Some(baseline),
                    Ages {
                        min: fact.min_age,
                        max: fact.max_age,
                    },
                    false,
                ),
                FactOutcome::Confirmed { adopted: false, .. }
            )
        })
}

#[derive(Debug, FromRow)]
struct Blocked {
    program_id: Uuid,
    blocked_since: DateTime<Utc>,
    /// No live source was readable to the census in its window: its latest
    /// verdict is other than direct HTML, every census of the window ended
    /// without one (a domain paused after a wall each week, a page that
    /// never answered), or its domain no longer passes our own policy
    /// ([`policy::ELIGIBLE_DOMAIN_SQL`]: the census never rates it again).
    sources_closed: bool,
    /// Every live monitor is the evidence job's.
    evidence_owned: bool,
    /// A points membership no reader has read: every live monitor is a
    /// person's and it has no stored quote.
    unread_membership: bool,
    rounds: i32,
    /// The URLs of its live sources.
    source_urls: Vec<String>,
}

#[derive(Debug, Clone, FromRow)]
struct HostRow {
    program_id: Uuid,
    domain_id: Uuid,
    domain: String,
    organization_name: Option<String>,
    compliance_status: Option<String>,
    policy_notes: Option<String>,
    allow_subdomains: Option<bool>,
    verification_status: Option<String>,
    gray_generic_tos: bool,
    gray_robots_missing: bool,
    gray_crawl_delay_min: bool,
    min_request_interval_ms: i32,
    feed_active: bool,
    census_tos: Option<String>,
    seeds: Vec<String>,
    /// URLs no search reads: a door's page (the door job alone reads it),
    /// a page another programme rests on or is kept for, and a page a
    /// person rejected.
    never: Vec<String>,
    /// The programme's brands this domain belongs to: a membership is
    /// read from its brand's own domain only.
    owned_brands: Vec<Uuid>,
}

impl HostRow {
    fn row(&self, url: &str) -> CandidateRow {
        CandidateRow {
            id: String::new(),
            url: url.to_string(),
            domain_id: Some(self.domain_id.to_string()),
            domain: self.domain.clone(),
            organization_name: self.organization_name.clone(),
            brand_id: None,
            // The precheck asks only that a brand stands behind the read;
            // the programme's own brands do.
            brand_name: Some("brand".into()),
            compliance_status: self.compliance_status.clone(),
            policy_notes: self.policy_notes.clone(),
            allow_subdomains: self.allow_subdomains,
            verification_status: self.verification_status.clone(),
            domain_active: Some(true),
            page_title: None,
            campus_programme: Some(false),
            university_domain: Some(false),
            scope: Default::default(),
        }
    }
}

/// What a page must do to stand in for a programme's closed source.
enum StandIn<'a> {
    /// State every stored quote as stored ([`states_every_fact`]).
    Quotes(&'a [Fact]),
    /// State the membership of one of the programme's brands so that the
    /// whole intake check passes ([`reads_membership`]): the programme has
    /// no quote yet, so its facts will be this page's own sentences.
    Membership(Scope),
}

/// One programme a host is searched for.
struct Wanted<'a> {
    program_id: Uuid,
    stand_in: StandIn<'a>,
    /// Paths of its closed sources, for ranking.
    closed_paths: Vec<String>,
    /// URL keys read for it lately that did not match.
    rested: HashSet<String>,
    /// URL keys that matched and wait for their second read.
    sighted: HashSet<String>,
    /// URL keys never read for it ([`HostRow::never`]).
    never: HashSet<String>,
}

/// What one page read found for one programme.
#[derive(Debug, Clone, PartialEq)]
struct PageRead {
    program_id: Uuid,
    domain_id: Uuid,
    url: String,
    via: &'static str,
    outcome: &'static str,
    /// What matched (a membership's offer key: both reads must agree) or
    /// why nothing did.
    detail: String,
    /// The new source is read by intake under membership scope.
    membership: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Summary {
    pub programmes: usize,
    pub outcomes: BTreeMap<&'static str, usize>,
    pub pages: usize,
    pub requests: u32,
}

/// How a run may act.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switches {
    pub mode: Mode,
    /// Intake publishes ([`intake::live_enabled`]), so a membership may be
    /// moved to a page for intake to read.
    pub intake_live: bool,
}

/// Production entry point.
pub async fn run(
    pool: &PgPool,
    switches: Switches,
    gray_generic_tos: bool,
    http: &dyn PageHttp,
) -> Result<Summary> {
    run_with(
        pool,
        switches,
        gray_generic_tos,
        http,
        None,
        None,
        bootstrap::precheck,
    )
    .await
}

/// `only` limits the run to these programmes; `test_spacing` replaces the
/// 10 s floor and the shared slot; `check` is [`bootstrap::precheck`]
/// outside tests (every URL read must pass it).
pub(crate) async fn run_with(
    pool: &PgPool,
    switches: Switches,
    gray_generic_tos: bool,
    http: &dyn PageHttp,
    only: Option<Vec<Uuid>>,
    test_spacing: Option<std::time::Duration>,
    check: fn(&CandidateRow) -> Result<Url, &'static str>,
) -> Result<Summary> {
    anyhow::ensure!(
        http.user_agent().starts_with("MazimiBenefitBot/"),
        "the alternate-source search only sends the MazimiBenefitBot user agent"
    );
    let mut summary = Summary::default();
    if switches.mode == Mode::Off {
        return Ok(summary);
    }
    for outcome in settle_unrestorable(pool, switches, only.as_deref()).await? {
        *summary.outcomes.entry(outcome.as_str()).or_default() += 1;
    }
    let blocked = select_blocked(pool, only).await?;
    summary.programmes = blocked.len();
    if blocked.is_empty() {
        return Ok(summary);
    }
    let ids: Vec<Uuid> = blocked.iter().map(|b| b.program_id).collect();
    let mut facts: HashMap<Uuid, Vec<Fact>> = HashMap::new();
    for fact in sqlx::query_as::<_, Fact>(
        "SELECT f.program_id, f.quote, f.window_signature, p.min_age, p.max_age
         FROM corporate_offer_facts f JOIN programs p ON p.id = f.program_id
         WHERE f.program_id = ANY($1) AND f.status <> 'retired'
         ORDER BY f.program_id, f.id",
    )
    .bind(&ids)
    .fetch_all(pool)
    .await
    .context("failed to load the closed programmes' facts")?
    {
        facts.entry(fact.program_id).or_default().push(fact);
    }
    // A page can stand in only for a programme whose sources are proven
    // closed and that either the evidence job owns with a baseline for
    // every fact, or is a points membership no reader has read yet.
    let memberships: Vec<Uuid> = blocked
        .iter()
        .filter(|b| b.sources_closed && b.unread_membership)
        .map(|b| b.program_id)
        .collect();
    let scopes = super::doors::job::membership_scopes_of_programs(pool, &memberships).await?;
    let searchable: Vec<&Blocked> = blocked
        .iter()
        .filter(|b| {
            b.sources_closed
                && (scopes.contains_key(&b.program_id)
                    || b.evidence_owned
                        && facts.get(&b.program_id).is_some_and(|facts| {
                            facts.iter().all(|f| {
                                matches!(
                                    evidence::window_baseline(f.window_signature.as_deref()),
                                    Ok(Some(_))
                                )
                            })
                        }))
        })
        .collect();
    let mut reads: Vec<PageRead> = Vec::new();
    // Programmes a host's daily limit kept from being searched to the end.
    let mut cut_short: HashSet<Uuid> = HashSet::new();
    if !searchable.is_empty() {
        let search_ids: Vec<Uuid> = searchable.iter().map(|b| b.program_id).collect();
        let hosts = select_hosts(pool, &search_ids).await?;
        let memory = page_memory(pool, &search_ids).await?;
        let mut by_domain: BTreeMap<Uuid, Vec<&HostRow>> = BTreeMap::new();
        for host in &hosts {
            by_domain.entry(host.domain_id).or_default().push(host);
        }
        for rows in by_domain.values() {
            let host = rows[0];
            let wanted: Vec<Wanted<'_>> = rows
                .iter()
                .filter_map(|row| {
                    let programme = searchable.iter().find(|b| b.program_id == row.program_id)?;
                    let (rested, sighted) =
                        memory.get(&row.program_id).cloned().unwrap_or_default();
                    Some(Wanted {
                        program_id: row.program_id,
                        stand_in: match scopes.get(&row.program_id) {
                            Some(Scope::Membership(scope)) => StandIn::Membership(
                                Scope::Membership(scope.owned_by(&row.owned_brands)?),
                            ),
                            Some(_) => return None,
                            None => StandIn::Quotes(facts.get(&row.program_id)?),
                        },
                        closed_paths: programme
                            .source_urls
                            .iter()
                            .filter_map(|u| Url::parse(u).ok())
                            .map(|u| u.path().to_string())
                            .collect(),
                        rested,
                        sighted,
                        never: row.never.iter().map(|u| url_key(u)).collect(),
                    })
                })
                .collect();
            if wanted.is_empty() {
                continue;
            }
            let (found, requests, cut) = search_host(
                pool,
                http,
                host,
                &wanted,
                gray_generic_tos,
                test_spacing,
                check,
            )
            .await;
            summary.requests += requests;
            reads.extend(found);
            if cut {
                cut_short.extend(wanted.iter().map(|w| w.program_id));
            }
        }
    }
    summary.pages = reads.len();
    for programme in &blocked {
        let mine: Vec<&PageRead> = reads
            .iter()
            .filter(|r| r.program_id == programme.program_id)
            .collect();
        let outcome = settle(
            pool,
            switches,
            programme,
            &mine,
            cut_short.contains(&programme.program_id),
        )
        .await?;
        *summary.outcomes.entry(outcome.as_str()).or_default() += 1;
    }
    Ok(summary)
}

/// A hidden corporate programme that no automatic path brings back.
#[derive(Debug, FromRow)]
struct Unrestorable {
    program_id: Uuid,
    /// `refused`, `no_exit` or `unpublished`.
    why: String,
    /// Its primary source.
    url: String,
    held_since: DateTime<Utc>,
    refused_days: i64,
    last_outcome: Option<String>,
    reextract_reason: Option<String>,
}

impl Unrestorable {
    /// The reason written on the retired programme's holds.
    fn note(&self) -> String {
        let since = self.held_since.format("%Y-%m-%d");
        match self.why.as_str() {
            "refused" => format!(
                "intake refused its source {} on {} days, last as {}",
                self.url,
                self.refused_days,
                self.last_outcome.as_deref().unwrap_or("unknown")
            ),
            "no_exit" => format!(
                "held since {since} on a source rereading cannot republish ({}): {}",
                self.reextract_reason.as_deref().unwrap_or("unknown"),
                self.url
            ),
            _ => format!("moved to {} and not shown again since {since}", self.url),
        }
    }
}

/// Hidden corporate programmes under a hold that nothing will lift, the
/// one exit rule of every hold other than a closed source (those are the
/// search's, [`select_blocked`]). A programme is unrestorable when:
/// - `refused`: intake refused every live source of it on [`MIN_ROUNDS`]
///   different days since the hold, the first at least [`REFUSED_FOR`] ago,
///   and its latest decision that is not a wait is a refusal still
///   ([`intake::REFUSED_DECISION_SQL`], [`intake::WAITING_DECISION_SQL`]);
/// - `no_exit`: held for [`RETIRE_AFTER`] with every live source one that
///   rereading cannot republish ([`evidence::MULTI_OFFER_SOURCE`],
///   [`evidence::VOLATILE_PAGE`]);
/// - `unpublished`: this job moved it to another page [`RETIRE_AFTER`] ago
///   and no reader passed that page since. A membership's page is intake's
///   to read, so this counts only while intake publishes.
///
/// A source of the programme that is itself closed (an open
/// `access_revoked` hold) decides nothing: the other sources do, so a
/// programme with one closed source and one refused source still has an
/// exit. Left alone: a programme a door owns, one under a hold only its own
/// flow lifts, and a curated row (it waits for a person). `executor` is the pool, or the transaction that retires one
/// programme and asks again under its lock.
async fn select_unrestorable<'e, E>(
    executor: E,
    intake_live: bool,
    only: Option<&[Uuid]>,
) -> Result<Vec<Unrestorable>>
where
    E: sqlx::Executor<'e, Database = Postgres>,
{
    sqlx::query_as::<_, Unrestorable>(&format!(
        "SELECT program_id, why, url, held_since, refused_days, last_outcome, reextract_reason
         FROM (
           SELECT held.program_id, src.url, held.held_since,
                  COALESCE(refusal.days, 0) AS refused_days, refusal.last_outcome,
                  src.reextract_reason,
                  CASE
                    WHEN NOT EXISTS (
                        SELECT 1 FROM program_source_monitors m
                        WHERE m.program_id = held.program_id AND m.verification_state <> 'retired'
                          AND NOT {closed}
                          AND NOT (
                              COALESCE((SELECT count(DISTINCT d.decided_at::date) >= $1
                                               AND min(d.decided_at) <= now() - make_interval(secs => $2)
                                        FROM corporate_intake_decisions d
                                        WHERE d.candidate_id = m.candidate_id
                                          AND d.decided_at > held.held_since AND {refused}), false)
                              AND COALESCE((SELECT {refused} FROM corporate_intake_decisions d
                                            WHERE d.candidate_id = m.candidate_id
                                              AND d.decided_at > held.held_since AND NOT {waiting}
                                            ORDER BY d.decided_at DESC, d.id DESC LIMIT 1), false)))
                    THEN 'refused'
                    WHEN held.held_since <= now() - make_interval(secs => $3)
                     AND NOT EXISTS (
                        SELECT 1 FROM program_source_monitors m
                        WHERE m.program_id = held.program_id AND m.verification_state <> 'retired'
                          AND NOT {closed}
                          AND NOT EXISTS (SELECT 1 FROM corporate_evidence_targets t
                                          WHERE t.candidate_id = m.candidate_id
                                            AND t.reextract_reason = ANY($4)))
                    THEN 'no_exit'
                    WHEN held.search_state = 'adopted'
                     AND held.settled_at <= now() - make_interval(secs => $3)
                     AND ($5 OR src.verification_mode = 'evidence_auto')
                     AND NOT EXISTS (
                        SELECT 1 FROM program_source_monitors m
                        JOIN corporate_intake_decisions d ON d.candidate_id = m.candidate_id
                        WHERE m.program_id = held.program_id AND m.verification_state <> 'retired'
                          AND d.decided_at > held.settled_at AND {passed})
                    THEN 'unpublished'
                  END AS why
           FROM (
               SELECT p.id AS program_id, s.state AS search_state, s.settled_at,
                      (SELECT min(h.created_at) FROM program_source_holds h
                       WHERE h.program_id = p.id AND h.resolved_at IS NULL) AS held_since
               FROM programs p
               LEFT JOIN corporate_alternate_searches s ON s.program_id = p.id
               WHERE p.program_type = 'corporate_benefit' AND p.retirement_reason IS NULL
                 AND NOT p.is_active
                 -- A curated row waits for a person, whatever its decisions say.
                 AND p.normalized_payload->>'display' IS DISTINCT FROM 'curated'
                 AND EXISTS (SELECT 1 FROM program_source_holds h
                             WHERE h.program_id = p.id AND h.resolved_at IS NULL)
                 AND NOT EXISTS (SELECT 1 FROM program_source_holds o
                                 WHERE o.program_id = p.id AND o.resolved_at IS NULL
                                   AND o.hold_reason = ANY($6))
                 AND NOT EXISTS (SELECT 1 FROM program_source_monitors m
                                 WHERE m.program_id = p.id AND m.verification_state <> 'retired'
                                   AND m.verification_mode = 'door')
                 -- A programme whose every source is closed is the search's.
                 AND EXISTS (SELECT 1 FROM program_source_monitors m
                             WHERE m.program_id = p.id AND m.verification_state <> 'retired'
                               AND NOT EXISTS (SELECT 1 FROM program_source_holds h
                                               WHERE h.program_id = p.id
                                                 AND h.candidate_id = m.candidate_id
                                                 AND h.resolved_at IS NULL
                                                 AND h.hold_reason = 'access_revoked'))
                 AND ($7::uuid[] IS NULL OR p.id = ANY($7))
           ) held
           JOIN LATERAL (
               SELECT c.id, c.url, m.verification_mode,
                      (SELECT t.reextract_reason FROM corporate_evidence_targets t
                       WHERE t.candidate_id = c.id) AS reextract_reason
               FROM program_source_monitors m
               JOIN benefit_source_candidates c ON c.id = m.candidate_id
               WHERE m.program_id = held.program_id AND m.verification_state <> 'retired'
               ORDER BY {closed}, m.is_primary DESC, c.id LIMIT 1
           ) src ON true
           LEFT JOIN LATERAL (
               SELECT count(DISTINCT d.decided_at::date) AS days,
                      (array_agg(d.outcome ORDER BY d.decided_at DESC, d.id DESC))[1] AS last_outcome
               FROM corporate_intake_decisions d
               WHERE d.candidate_id = src.id AND d.decided_at > held.held_since AND {refused}
           ) refusal ON true
         ) exits
         WHERE why IS NOT NULL
         ORDER BY program_id",
        refused = intake::REFUSED_DECISION_SQL,
        waiting = intake::WAITING_DECISION_SQL,
        passed = intake::PASSED_DECISION_SQL,
        // A source of the programme (monitor `m`) under an open
        // `access_revoked` hold: closed, so it decides nothing here.
        closed = "EXISTS (SELECT 1 FROM program_source_holds closed_hold
                          WHERE closed_hold.program_id = held.program_id
                            AND closed_hold.candidate_id = m.candidate_id
                            AND closed_hold.resolved_at IS NULL
                            AND closed_hold.hold_reason = 'access_revoked')",
    ))
    .bind(MIN_ROUNDS as i64)
    .bind(REFUSED_FOR.num_seconds() as f64)
    .bind(RETIRE_AFTER.num_seconds() as f64)
    .bind([evidence::MULTI_OFFER_SOURCE, evidence::VOLATILE_PAGE].as_slice())
    .bind(intake_live)
    .bind(reverify::ONLY_OWN_FLOW_LIFTS)
    .bind(only)
    .fetch_all(executor)
    .await
    .context("failed to select held programmes with no way back")
}

/// Retires every programme [`select_unrestorable`] finds (shadow: counts
/// them). Each is asked again under its own lock inside the transaction
/// that retires it, so one another flow settled meanwhile is skipped.
async fn settle_unrestorable(
    pool: &PgPool,
    switches: Switches,
    only: Option<&[Uuid]>,
) -> Result<Vec<Outcome>> {
    let Switches { mode, intake_live } = switches;
    let mut outcomes = Vec::new();
    for found in select_unrestorable(pool, intake_live, only).await? {
        let program_id = found.program_id;
        let mut tx = pool.begin().await?;
        sqlx::query("SELECT 1 FROM programs WHERE id = $1 FOR UPDATE")
            .bind(program_id)
            .execute(&mut *tx)
            .await?;
        let again = select_unrestorable(&mut *tx, intake_live, Some(&[program_id])).await?;
        let Some(found) = again.into_iter().find(|row| row.why == found.why) else {
            outcomes.push(Outcome::Changed);
            continue;
        };
        let detail = found.note();
        let outcome = match mode {
            Mode::Live if retire(&mut tx, program_id, &detail).await? => Outcome::Retired,
            Mode::Live => {
                outcomes.push(Outcome::Changed);
                continue;
            }
            _ => Outcome::WouldRetire,
        };
        sqlx::query(
            "INSERT INTO corporate_alternate_searches
                 (program_id, state, blocked_since, last_round_at, last_outcome, last_detail, settled_at)
             VALUES ($1, $2, $3, now(), $4, $5, CASE WHEN $2 = 'retired' THEN now() END)
             ON CONFLICT (program_id) DO UPDATE SET
                 state = CASE WHEN EXCLUDED.state = 'retired' THEN 'retired'
                              ELSE corporate_alternate_searches.state END,
                 last_round_at = now(), last_outcome = EXCLUDED.last_outcome,
                 last_detail = EXCLUDED.last_detail,
                 settled_at = COALESCE(EXCLUDED.settled_at, corporate_alternate_searches.settled_at),
                 updated_at = now()",
        )
        .bind(program_id)
        .bind(if outcome == Outcome::Retired { "retired" } else { "searching" })
        .bind(found.held_since)
        .bind(outcome.as_str())
        .bind(format!("{}: {detail}", found.why).chars().take(300).collect::<String>())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        info!(event = "corporate_alt_sources.settled", %program_id, mode = mode.as_str(),
              outcome = outcome.as_str(), why = %found.why, "held programme with no way back");
        outcomes.push(outcome);
    }
    Ok(outcomes)
}

/// Corporate programmes hidden with every live source under an open
/// `access_revoked` hold, due for a round. Left alone: a programme a door
/// owns (the door job is its evidence), one under a publisher opt-out (its
/// own flow), one whose source domain serves an authorised partner feed
/// (the feed is its source), and one already retired.
///
/// A source is closed by the one rule of [`policy::source_closed_sql`], and
/// closed since [`BLOCKED_SINCE_SQL`].
async fn select_blocked(pool: &PgPool, only: Option<Vec<Uuid>>) -> Result<Vec<Blocked>> {
    sqlx::query_as::<_, Blocked>(&format!(
        "SELECT p.id AS program_id,
                (SELECT min({since}) FROM program_source_holds h
                 WHERE h.program_id = p.id AND h.resolved_at IS NULL
                   AND h.hold_reason = 'access_revoked') AS blocked_since,
                NOT EXISTS (
                    SELECT 1 FROM program_source_monitors m
                    WHERE m.program_id = p.id AND m.verification_state <> 'retired'
                      AND NOT {closed}
                ) AS sources_closed,
                NOT EXISTS (
                    SELECT 1 FROM program_source_monitors m
                    WHERE m.program_id = p.id AND m.verification_state <> 'retired'
                      AND m.verification_mode <> 'evidence_auto'
                ) AS evidence_owned,
                (p.benefit_category = 'membership'
                 AND NOT EXISTS (SELECT 1 FROM program_source_monitors m
                                 WHERE m.program_id = p.id AND m.verification_state <> 'retired'
                                   AND m.verification_mode <> 'human')
                 AND NOT EXISTS (SELECT 1 FROM corporate_offer_facts f
                                 WHERE f.program_id = p.id AND f.status <> 'retired')
                ) AS unread_membership,
                CASE WHEN s.blocked_since = (SELECT min({since}) FROM program_source_holds h
                                             WHERE h.program_id = p.id AND h.resolved_at IS NULL
                                               AND h.hold_reason = 'access_revoked')
                     THEN s.rounds ELSE 0 END AS rounds,
                ARRAY(SELECT c.url FROM program_source_monitors m
                      JOIN benefit_source_candidates c ON c.id = m.candidate_id
                      WHERE m.program_id = p.id AND m.verification_state <> 'retired'
                      ORDER BY c.id) AS source_urls
         FROM programs p
         LEFT JOIN corporate_alternate_searches s ON s.program_id = p.id
         WHERE p.program_type = 'corporate_benefit' AND p.retirement_reason IS NULL AND NOT p.is_active
           AND EXISTS (SELECT 1 FROM program_source_monitors m
                       WHERE m.program_id = p.id AND m.verification_state <> 'retired')
           AND NOT EXISTS (
               SELECT 1 FROM program_source_monitors m
               JOIN benefit_source_candidates c ON c.id = m.candidate_id
               WHERE m.program_id = p.id AND m.verification_state <> 'retired'
                 AND (m.verification_mode = 'door'
                      OR NOT EXISTS (SELECT 1 FROM program_source_holds h
                                     WHERE h.program_id = p.id AND h.candidate_id = m.candidate_id
                                       AND h.resolved_at IS NULL AND h.hold_reason = 'access_revoked')
                      OR EXISTS (SELECT 1 FROM benefit_feeds feed
                                 WHERE feed.domain_id = c.domain_id AND feed.is_active
                                   AND feed.authorized_until > now())))
           AND NOT EXISTS (SELECT 1 FROM program_source_holds o
                           WHERE o.program_id = p.id AND o.resolved_at IS NULL
                             AND o.hold_reason = ANY($3))
           AND (s.program_id IS NULL OR (s.state <> 'retired' AND s.next_round_at <= now()))
           AND ($4::uuid[] IS NULL OR p.id = ANY($4))
         ORDER BY s.next_round_at NULLS FIRST, p.id
         LIMIT $1",
        closed = policy::source_closed_sql("m.candidate_id", "$2"),
        since = BLOCKED_SINCE_SQL,
    ))
    .bind(PROGRAMMES_PER_RUN)
    .bind(evidence::CENSUS_MAX_AGE_DAYS as i32)
    .bind(reverify::ONLY_OWN_FLOW_LIFTS)
    .bind(only)
    .fetch_all(pool)
    .await
    .context("failed to select programmes whose sources are closed")
}

/// The official hosts of each programme: one row per (programme, domain).
async fn select_hosts(pool: &PgPool, programmes: &[Uuid]) -> Result<Vec<HostRow>> {
    sqlx::query_as::<_, HostRow>(&format!(
        "SELECT p.id AS program_id, d.id AS domain_id, d.domain, d.organization_name,
                d.compliance_status, d.policy_notes, d.allow_subdomains, d.verification_status,
                d.gray_generic_tos, d.gray_robots_missing, d.gray_crawl_delay_min,
                d.min_request_interval_ms,
                EXISTS (SELECT 1 FROM benefit_feeds feed WHERE feed.domain_id = d.id AND feed.is_active
                        AND feed.authorized_until > now()) AS feed_active,
                (SELECT domain_entry.tos_signal FROM corporate_census_entries domain_entry
                 JOIN corporate_census_runs run ON run.id = domain_entry.run_id
                 WHERE domain_entry.domain_id = d.id AND domain_entry.subject_kind = 'domain'
                   AND run.status = 'completed' AND run.finished_at > now() - make_interval(days => $2)
                   AND domain_entry.tos_signal NOT IN ('unknown', 'unfetchable')
                 ORDER BY run.finished_at DESC LIMIT 1) AS census_tos,
                ARRAY(SELECT c.url FROM benefit_source_candidates c
                      WHERE c.domain_id = d.id AND c.status <> 'rejected' AND NOT {hub}
                      ORDER BY c.discovered_at, c.id LIMIT 3) AS seeds,
                ARRAY(SELECT hd.entry_url FROM corporate_doors hd WHERE hd.domain_id = d.id
                      UNION
                      SELECT c.url FROM corporate_doors hd
                      JOIN benefit_source_candidates c ON c.id = hd.candidate_id
                      WHERE c.domain_id = d.id
                      UNION
                      SELECT c.url FROM benefit_source_candidates c
                      JOIN program_source_monitors m ON m.candidate_id = c.id
                      WHERE c.domain_id = d.id AND m.verification_state <> 'retired'
                        AND m.program_id <> p.id
                      UNION
                      -- A page a person rejected, or one kept for another
                      -- programme, is never read as this programme's source.
                      SELECT unnest(ARRAY[c.url, c.canonical_url]) FROM benefit_source_candidates c
                      WHERE c.domain_id = d.id
                        AND (c.status = 'rejected'
                             OR (c.program_id IS NOT NULL AND c.program_id <> p.id))) AS never,
                ARRAY(SELECT pb.brand_id FROM program_brands pb
                      WHERE pb.program_id = p.id
                        AND (pb.brand_id = d.brand_id
                             OR EXISTS (SELECT 1 FROM benefit_source_domain_brands db
                                        WHERE db.domain_id = d.id AND db.brand_id = pb.brand_id))
                      ORDER BY pb.brand_id) AS owned_brands
         FROM programs p
         JOIN benefit_source_domains d ON {policy}
          AND (EXISTS (SELECT 1 FROM program_source_monitors m
                       JOIN benefit_source_candidates c ON c.id = m.candidate_id
                       WHERE m.program_id = p.id AND c.domain_id = d.id)
               OR EXISTS (SELECT 1 FROM program_brands pb
                          WHERE pb.program_id = p.id
                            AND (pb.brand_id = d.brand_id
                                 OR EXISTS (SELECT 1 FROM benefit_source_domain_brands db
                                            WHERE db.domain_id = d.id AND db.brand_id = pb.brand_id))))
         WHERE p.id = ANY($1)
         ORDER BY d.id, p.id",
        hub = policy::hub_owned("c"),
        policy = policy::DOMAIN_POLICY_SQL,
    ))
    .bind(programmes)
    .bind(evidence::CENSUS_MAX_AGE_DAYS as i32)
    .fetch_all(pool)
    .await
    .context("failed to select the closed programmes' official hosts")
}

/// Per programme: the URL keys that did not match lately (rested) and the
/// ones that matched and wait for a second read (sighted).
async fn page_memory(
    pool: &PgPool,
    programmes: &[Uuid],
) -> Result<HashMap<Uuid, (HashSet<String>, HashSet<String>)>> {
    let rows: Vec<(Uuid, String, bool)> = sqlx::query_as(
        "SELECT program_id, url_key, outcome = 'match' FROM corporate_alternate_pages
         WHERE program_id = ANY($1)
           AND (outcome = 'match' OR last_seen_at > now() - make_interval(secs => $2))",
    )
    .bind(programmes)
    .bind(REST_AFTER_NO_MATCH.num_seconds() as f64)
    .fetch_all(pool)
    .await
    .context("failed to load the pages read before")?;
    let mut memory: HashMap<Uuid, (HashSet<String>, HashSet<String>)> = HashMap::new();
    for (program_id, key, matched) in rows {
        let entry = memory.entry(program_id).or_default();
        if matched {
            entry.1.insert(key);
        } else {
            entry.0.insert(key);
        }
    }
    Ok(memory)
}

/// A URL waiting to be read.
struct Queued {
    url: Url,
    via: &'static str,
    depth: usize,
    rank: f64,
}

/// Reads first: a page that matched before (its second read), the front
/// page (its links), then the path closest to a closed source.
fn rank(url: &Url, depth: usize, wanted: &[Wanted<'_>]) -> f64 {
    let key = url_key(url.as_str());
    if wanted.iter().any(|w| w.sighted.contains(&key)) {
        return 3.0;
    }
    if depth == 0 {
        return 2.0;
    }
    wanted
        .iter()
        .flat_map(|w| w.closed_paths.iter())
        .map(|path| super::resilience::similarity(path, url.path()))
        .fold(0.0, f64::max)
}

/// Searches one host for every programme in `wanted`: the page reads, the
/// requests sent, and whether the host's daily limit cut the search short.
async fn search_host(
    pool: &PgPool,
    http: &dyn PageHttp,
    host: &HostRow,
    wanted: &[Wanted<'_>],
    gray_generic_tos: bool,
    test_spacing: Option<std::time::Duration>,
    check: fn(&CandidateRow) -> Result<Url, &'static str>,
) -> (Vec<PageRead>, u32, bool) {
    let shared_slot = test_spacing.is_none();
    let mut session = DomainSession::new(
        http,
        shared_slot.then_some(pool),
        shared_slot.then_some(host.domain_id),
        host.gray_crawl_delay_min,
        host.min_request_interval_ms as i64,
        // Pages, their terms page once, robots and sitemaps per origin.
        FETCHES_PER_HOST + 12,
    );
    if let Some(spacing) = test_spacing {
        session = session.with_test_spacing(spacing);
    }
    let optouts = LiveOptOuts(pool);
    let gray = host.gray_robots_missing;
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: Vec<Queued> = Vec::new();
    let mut origins: Vec<Url> = Vec::new();
    for raw in
        std::iter::once(format!("https://{}/", host.domain)).chain(host.seeds.iter().cloned())
    {
        let Ok(mut origin) = check(&host.row(&raw)) else {
            continue;
        };
        origin.set_path("/");
        origin.set_query(None);
        origin.set_fragment(None);
        // The opt-out comes before every request, robots and sitemaps included.
        if !origins.contains(&origin) && origins.len() < 2 && !optouts.covers(&origin).await {
            origins.push(origin);
        }
    }
    for origin in &origins {
        if seen.insert(url_key(origin.as_str())) {
            queue.push(Queued {
                url: origin.clone(),
                via: "link",
                depth: 0,
                rank: rank(origin, 0, wanted),
            });
        }
        for url in evidence::sitemap_urls(&mut session, origin, gray, &optouts).await {
            if seen.insert(url_key(url.as_str())) {
                queue.push(Queued {
                    rank: rank(&url, 1, wanted),
                    url,
                    via: "sitemap",
                    depth: 1,
                });
            }
        }
    }
    let mut reads = Vec::new();
    let today = super::health::kst_today();
    let mut fetches = 0u32;
    let mut tos = host.census_tos.as_deref().and_then(tos_from_str);
    while fetches < FETCHES_PER_HOST && session.stopped().is_none() {
        let Some(best) = queue
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.rank.total_cmp(&b.1.rank).then(b.0.cmp(&a.0)))
            .map(|(index, _)| index)
        else {
            break;
        };
        let Queued {
            url, via, depth, ..
        } = queue.swap_remove(best);
        let key = url_key(url.as_str());
        // Who still wants this page read: everyone for a front page (its
        // links), otherwise whoever has not seen it fail to match lately.
        let readers: Vec<&Wanted<'_>> = wanted
            .iter()
            .filter(|w| !w.never.contains(&key) && (depth == 0 || !w.rested.contains(&key)))
            .collect();
        if readers.is_empty() || check(&host.row(url.as_str())).is_err() {
            continue;
        }
        if optouts.covers(&url).await {
            continue;
        }
        // robots for this path first: a disallowed link costs no page request.
        let robots = session.robots(&url).await;
        let path_allowed = robots.allows(&policy::robots_target(&url), gray);
        if path_allowed != Some(true) {
            continue;
        }
        fetches += 1;
        let resolved =
            policy::fetch_resolving_same_host(&mut session, &url, gray, Some(&optouts)).await;
        let (Fetched::Reply(reply), PageState::Html { .. }) = (&resolved.fetched, &resolved.state)
        else {
            continue;
        };
        let Ok(html) = crate::sources::benefit_pages::decode_page(&reply.body, &reply.content_type)
        else {
            continue;
        };
        let text = evidence::visible_text(&html);
        let read_url = resolved.url.clone();
        // A redirect may land on a page some of them never read.
        let read_key = url_key(read_url.as_str());
        let readers: Vec<&Wanted<'_>> = readers
            .into_iter()
            .filter(|w| !w.never.contains(&read_key))
            .collect();
        if readers.is_empty() {
            continue;
        }
        let signal = match tos {
            Some(signal) => signal,
            None => {
                let signal =
                    policy::terms_signal(&mut session, &html, &read_url, gray, &optouts).await;
                tos = Some(signal);
                signal
            }
        };
        let robots = session.robots(&read_url).await;
        let lane = policy::rate_lane(&policy::LaneInput {
            opted_out: optouts.covers(&read_url).await,
            feed_active: host.feed_active,
            robots: &robots,
            path_allowed: robots.allows(&policy::robots_target(&read_url), gray),
            page: &PageState::Html {
                text_chars: text.chars().count(),
            },
            tos: signal,
            gray_generic_tos: gray_generic_tos && host.gray_generic_tos,
            gray_robots_missing: gray,
        });
        let direct = lane == (policy::Lane::Direct, policy::LaneReason::DirectHtml);
        let page = PageEvidence::from_visible_text(&text);
        for reader in readers {
            // A front page that stated nothing is read again next round for
            // its links, so it is not written down as a page that failed.
            let (matched, detail) = match (&reader.stand_in, direct) {
                (_, false) => (false, format!("{}:{}", lane.0.as_str(), lane.1.as_str())),
                (StandIn::Quotes(facts), true) => (states_every_fact(&page, facts), String::new()),
                (StandIn::Membership(scope), true) => {
                    match reads_membership(&html, &text, &read_url, scope, today) {
                        Ok(key) => (true, format!("offer:{key}")),
                        Err(why) => (false, why),
                    }
                }
            };
            if depth == 0 && !matched && !reader.sighted.contains(&key) {
                continue;
            }
            reads.push(PageRead {
                program_id: reader.program_id,
                domain_id: host.domain_id,
                url: read_url.to_string(),
                via,
                outcome: match (direct, matched) {
                    (false, _) => "not_direct",
                    (true, true) => "match",
                    (true, false) => "no_match",
                },
                detail,
                membership: matches!(reader.stand_in, StandIn::Membership(_)),
            });
        }
        if direct && depth < MAX_LINK_DEPTH {
            for link in same_host_links(&html, &read_url) {
                if seen.insert(url_key(link.as_str())) {
                    queue.push(Queued {
                        rank: rank(&link, depth + 1, wanted),
                        url: link,
                        via: "link",
                        depth: depth + 1,
                    });
                }
            }
        }
    }
    let cut = shared_slot
        && session.stopped() == Some("deferred")
        && source_access::day_used_up(pool, host.domain_id)
            .await
            .unwrap_or(false);
    (reads, session.requests(), cut)
}

/// The offer key of the membership `html` states for one brand of `scope`,
/// or the first gate that refuses it: the whole pure chain of intake
/// (reader A under the scope, the quote gate and the whole-page ending
/// scan, then [`intake::check_offer`]: quote read-back, every condition of
/// the offer's section carried, the template against the page). A page
/// that passes here is one intake will read the same way once it is the
/// programme's source.
fn reads_membership(
    html: &str,
    text: &str,
    url: &Url,
    scope: &Scope,
    today: chrono::NaiveDate,
) -> std::result::Result<String, String> {
    let offer = bootstrap::extract_offer_scoped(html, today, scope)
        .map_err(|reason| format!("reader_a:{reason}"))?;
    let page = PageEvidence::from_visible_text(text);
    if !offer.facts.iter().all(|fact| page.contains(&fact.quote)) {
        return Err("reader_a:quote_not_verbatim".into());
    }
    let brand = offer.scope_brand.clone().unwrap_or_default();
    let decision = bootstrap::Decision {
        candidate_ids: Vec::new(),
        url: url.to_string(),
        final_url: None,
        domain: url.host_str().unwrap_or_default().to_string(),
        brand: Some(brand.clone()),
        brand_id: None,
        domain_id: None,
        outcome: "proposal".into(),
        http_status: Some(200),
        page_title: None,
        offer: Some(offer),
        visible_chars: Some(text.chars().count()),
        page_hash: Some(page.hash()),
        page_text: Some(text.to_string()),
        page_html: Some(html.to_string()),
        scope: scope.clone(),
    };
    let attempt = super::reextract::gate_offer(
        decision,
        serde_json::json!({}),
        super::publish::PAGE_ENDING_SCAN,
    );
    let Some(decision) = attempt.decision.filter(|_| attempt.outcome == "proposal") else {
        return Err(format!(
            "{}:{}",
            super::intake::gate_of(&attempt.outcome),
            attempt.outcome
        ));
    };
    super::intake::check_offer(&decision, &brand, &brand)
        .map(|checked| checked.offer_key)
        .map_err(|(gate, detail)| format!("{gate}:{detail}"))
}

/// A stored terms signal ([`TosSignal::as_str`]).
fn tos_from_str(raw: &str) -> Option<TosSignal> {
    use TosSignal as T;
    [
        T::None,
        T::LoginOnly,
        T::GenericAutomated,
        T::SpecificCollection,
        T::Unfetchable,
        T::NotFound,
        T::Unknown,
    ]
    .into_iter()
    .find(|signal| signal.as_str() == raw)
}

/// Writes one programme's round: its page reads, then the exit it takes. A
/// search the daily limit cut short is no round: the page may be among those
/// not read. It goes on when the next day's count starts.
async fn settle(
    pool: &PgPool,
    switches: Switches,
    programme: &Blocked,
    reads: &[&PageRead],
    cut_short: bool,
) -> Result<Outcome> {
    let Switches { mode, intake_live } = switches;
    let mut tx = pool.begin().await?;
    // Under the programme's lock: still hidden with every source closed.
    if !still_closed(&mut tx, programme.program_id).await? {
        return Ok(Outcome::Changed);
    }
    // The page that matched twice, at least [`STABLE_AFTER`] apart.
    let mut stable: Option<&PageRead> = None;
    for read in reads {
        let ripe: bool = sqlx::query_scalar(
            "INSERT INTO corporate_alternate_pages (program_id, url_key, url, domain_id, via, outcome, detail, matched_since)
             VALUES ($1, $2, $3, $4, $5, $6, NULLIF($7, ''), CASE WHEN $6 = 'match' THEN now() END)
             ON CONFLICT (program_id, url_key) DO UPDATE SET
                 url = EXCLUDED.url, via = EXCLUDED.via, outcome = EXCLUDED.outcome, detail = EXCLUDED.detail,
                 sightings = corporate_alternate_pages.sightings + 1, last_seen_at = now(),
                 matched_since = CASE
                     WHEN EXCLUDED.outcome <> 'match' THEN NULL
                     -- The same thing must match both times, and the two
                     -- reads belong together: a sighting older than two
                     -- rounds starts over.
                     WHEN corporate_alternate_pages.detail IS NOT DISTINCT FROM EXCLUDED.detail
                      AND now() - corporate_alternate_pages.last_seen_at <= make_interval(secs => $9)
                     THEN COALESCE(corporate_alternate_pages.matched_since, now())
                     ELSE now() END
             RETURNING matched_since IS NOT NULL AND now() - matched_since >= make_interval(secs => $8)",
        )
        .bind(read.program_id)
        .bind(url_key(&read.url))
        .bind(&read.url)
        .bind(read.domain_id)
        .bind(read.via)
        .bind(read.outcome)
        .bind(read.detail.chars().take(300).collect::<String>())
        .bind(STABLE_AFTER.num_seconds() as f64)
        .bind((SEARCH_EVERY * 2).num_seconds() as f64)
        .fetch_one(&mut *tx)
        .await?;
        if read.outcome == "match" && ripe && stable.is_none() {
            stable = Some(read);
        }
    }
    let now: DateTime<Utc> = sqlx::query_scalar("SELECT now()")
        .fetch_one(&mut *tx)
        .await?;
    let rounds = programme.rounds + i32::from(programme.sources_closed && !cut_short);
    let mut detail = String::new();
    let mut adopted: Option<Uuid> = None;
    // A page the switch refused (a person rejected it, another programme
    // owns it) is no source: it is written down as one that did not match
    // and the round goes on to the exits left.
    let mut refused: Option<&str> = None;
    let mut decided = None;
    if !programme.sources_closed {
        decided = Some(Outcome::NotProvenClosed);
    } else if let Some(page) = stable {
        detail = page.url.clone();
        // A membership's new page is intake's to read: moved only while
        // intake publishes.
        if mode != Mode::Live || (page.membership && !intake_live) {
            decided = Some(Outcome::WouldSwitch);
        } else {
            match switch_source(&mut tx, programme.program_id, page).await? {
                Ok(candidate_id) => {
                    adopted = Some(candidate_id);
                    decided = Some(Outcome::Switched);
                }
                Err("programme_changed" | "publisher_optout") => return Ok(Outcome::Changed),
                Err(reason) => {
                    sqlx::query(
                        "UPDATE corporate_alternate_pages
                         SET outcome = 'no_match', detail = $3, matched_since = NULL
                         WHERE program_id = $1 AND url_key = $2",
                    )
                    .bind(programme.program_id)
                    .bind(url_key(&page.url))
                    .bind(reason)
                    .execute(&mut *tx)
                    .await?;
                    detail = format!("{reason}: {}", page.url);
                    refused = Some(page.url.as_str());
                }
            }
        }
    }
    let sighted = reads
        .iter()
        .any(|read| read.outcome == "match" && Some(read.url.as_str()) != refused);
    let outcome = match decided {
        Some(outcome) => outcome,
        None if sighted => Outcome::Sighted,
        None if !cut_short && retire_due(programme.blocked_since, rounds, now) => {
            let refusal = std::mem::take(&mut detail);
            detail = format!(
                "every source closed to our reader since {}; {rounds} searches found no official page that states it",
                programme.blocked_since.format("%Y-%m-%d")
            );
            if !refusal.is_empty() {
                detail = format!("{detail} ({refusal})");
            }
            if mode != Mode::Live {
                Outcome::WouldRetire
            } else if retire(&mut tx, programme.program_id, &detail).await? {
                Outcome::Retired
            } else {
                return Ok(Outcome::Changed);
            }
        }
        None => Outcome::NoAlternate,
    };
    let next = match outcome {
        // The second read of a sighted page comes as soon as it can count.
        Outcome::Sighted => STABLE_AFTER,
        _ => SEARCH_EVERY,
    };
    sqlx::query(
        &format!("INSERT INTO corporate_alternate_searches
             (program_id, state, blocked_since, rounds, pages_read, next_round_at, last_round_at,
              last_outcome, last_detail, adopted_candidate_id, settled_at)
         VALUES ($1, $2, $3, $4, $5, CASE WHEN $10 THEN {} ELSE now() + make_interval(secs => $6) END, now(), $7, NULLIF($8, ''), $9,
                 CASE WHEN $2 <> 'searching' THEN now() END)
         ON CONFLICT (program_id) DO UPDATE SET
             state = EXCLUDED.state, blocked_since = EXCLUDED.blocked_since, rounds = EXCLUDED.rounds,
             pages_read = corporate_alternate_searches.pages_read + EXCLUDED.pages_read,
             next_round_at = EXCLUDED.next_round_at, last_round_at = now(),
             last_outcome = EXCLUDED.last_outcome, last_detail = EXCLUDED.last_detail,
             adopted_candidate_id = EXCLUDED.adopted_candidate_id, settled_at = EXCLUDED.settled_at,
             updated_at = now()", source_access::NEXT_DAY_SQL),
    )
    .bind(programme.program_id)
    .bind(match outcome {
        Outcome::Switched => "adopted",
        Outcome::Retired => "retired",
        _ => "searching",
    })
    .bind(programme.blocked_since)
    .bind(rounds)
    .bind(reads.len() as i32)
    .bind(next.num_seconds() as f64)
    .bind(outcome.as_str())
    .bind(detail.chars().take(300).collect::<String>())
    .bind(adopted)
    .bind(cut_short && matches!(outcome, Outcome::NoAlternate))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    info!(event = "corporate_alt_sources.settled", program_id = %programme.program_id,
          mode = mode.as_str(), outcome = outcome.as_str(), rounds, pages = reads.len(),
          "closed programme searched for another official source");
    Ok(outcome)
}

/// Exit 1: `page` becomes the programme's source. The inner `Err` is a
/// switch that must not happen (the programme changed meanwhile, a person
/// rejected the page, or it belongs to another programme); nothing was
/// written then.
///
/// The closed source is kept, retired, with its hold resolved as
/// `program_updated`; the programme stays hidden under a new
/// `evidence_failed` hold on the new source, which the evidence job's first
/// confirmation there lifts. Its facts lose their place on the old page
/// (window, locators) and are adopted under the page the evidence job reads,
/// as after a fresh-extraction publish.
async fn switch_source(
    tx: &mut Transaction<'_, Postgres>,
    program_id: Uuid,
    page: &PageRead,
) -> Result<std::result::Result<Uuid, &'static str>> {
    let live: Option<(bool, Option<String>)> = sqlx::query_as(
        "SELECT is_active, official_url FROM programs
         WHERE id = $1 AND retirement_reason IS NULL AND program_type = 'corporate_benefit' FOR UPDATE",
    )
    .bind(program_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((false, official_url)) = live else {
        return Ok(Err("programme_changed"));
    };
    let optout: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM program_source_holds WHERE program_id = $1
                        AND resolved_at IS NULL AND hold_reason = ANY($2))",
    )
    .bind(program_id)
    .bind(reverify::ONLY_OWN_FLOW_LIFTS)
    .fetch_one(&mut **tx)
    .await?;
    if optout {
        return Ok(Err("publisher_optout"));
    }
    if !still_closed(tx, program_id).await? {
        return Ok(Err("programme_changed"));
    }
    let mut canonical = Url::parse(&page.url)?;
    canonical.set_fragment(None);
    let canonical = canonical.to_string();
    let closed: Vec<(Uuid, String, bool, String)> = sqlx::query_as(
        "SELECT m.candidate_id, c.url,
                COALESCE((SELECT bool_or(h.previous_is_active) FROM program_source_holds h
                          WHERE h.program_id = m.program_id AND h.resolved_at IS NULL), false),
                COALESCE((SELECT min(h.previous_program_status) FILTER (WHERE h.previous_is_active)
                          FROM program_source_holds h
                          WHERE h.program_id = m.program_id AND h.resolved_at IS NULL), 'always_open')
         FROM program_source_monitors m JOIN benefit_source_candidates c ON c.id = m.candidate_id
         WHERE m.program_id = $1 AND m.verification_state <> 'retired'
         ORDER BY m.is_primary DESC, m.candidate_id",
    )
    .bind(program_id)
    .fetch_all(&mut **tx)
    .await?;
    let Some((parent, _, was_active, was_status)) = closed.first().cloned() else {
        return Ok(Err("programme_changed"));
    };
    // The page's candidate by the key every reader compares URLs by
    // ([`url_key`]: host case, `www.`, a trailing slash), so a rejected or
    // owned candidate stored under another spelling is found too.
    let key = url_key(&canonical);
    let mut known: Vec<(Uuid, String, Option<Uuid>, String, String)> = sqlx::query_as(
        "SELECT id, status, program_id, url, canonical_url FROM benefit_source_candidates
         WHERE domain_id = $1 OR canonical_url = $2
         ORDER BY (canonical_url = $2) DESC, id
         FOR UPDATE",
    )
    .bind(page.domain_id)
    .bind(&canonical)
    .fetch_all(&mut **tx)
    .await?;
    known.retain(|(_, _, _, url, stored)| {
        *stored == canonical || url_key(url) == key || url_key(stored) == key
    });
    // A rejection or another programme's claim on any spelling stands.
    let existing = known
        .iter()
        .find(|(_, status, ..)| status == "rejected")
        .or_else(|| {
            known
                .iter()
                .find(|(_, _, owner, ..)| owner.is_some_and(|owner| owner != program_id))
        })
        .or(known.first())
        .map(|(id, status, owner, ..)| (*id, status.clone(), *owner));
    let candidate_id = match existing {
        // A person's rejection stands: this job never approves the page again.
        Some((_, status, _)) if status == "rejected" => return Ok(Err("page_rejected")),
        Some((_, _, Some(owner))) if owner != program_id => {
            return Ok(Err("page_owned_by_another_programme"));
        }
        Some((id, ..)) => {
            let owned: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM program_source_monitors
                                WHERE candidate_id = $1 AND verification_state <> 'retired')
                     OR EXISTS (SELECT 1 FROM corporate_doors WHERE candidate_id = $1)",
            )
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
            if owned {
                return Ok(Err("page_owned_by_another_programme"));
            }
            sqlx::query(
                "UPDATE benefit_source_candidates
                 SET status = 'approved', program_id = $2, next_check_at = now(), updated_at = now()
                 WHERE id = $1",
            )
            .bind(id)
            .bind(program_id)
            .execute(&mut **tx)
            .await?;
            id
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO benefit_source_candidates
                     (domain_id, url, canonical_url, discovered_via, status, candidate_kind,
                      parent_candidate_id, program_id, next_check_at)
                 VALUES ($1, $2, $3, $4, 'approved', 'detail', $5, $6, now())
                 RETURNING id",
            )
            .bind(page.domain_id)
            .bind(&page.url)
            .bind(&canonical)
            .bind(if page.via == "sitemap" {
                "sitemap"
            } else {
                "official_page"
            })
            .bind(parent)
            .bind(program_id)
            .fetch_one(&mut **tx)
            .await?
        }
    };
    sqlx::query(
        "INSERT INTO benefit_candidate_brands (candidate_id, brand_id)
         SELECT $1, pb.brand_id FROM program_brands pb WHERE pb.program_id = $2
         ON CONFLICT DO NOTHING",
    )
    .bind(candidate_id)
    .bind(program_id)
    .execute(&mut **tx)
    .await?;
    let note = format!("source switched to an allowed official page: {}", page.url);
    sqlx::query(
        "UPDATE program_source_monitors
         SET verification_state = 'retired', is_primary = false, last_error = $2, updated_at = now()
         WHERE program_id = $1 AND verification_state <> 'retired'",
    )
    .bind(program_id)
    .bind(note.chars().take(300).collect::<String>())
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO program_source_monitors
             (program_id, candidate_id, is_primary, verification_state, verified_at, review_due_at, verification_mode)
         VALUES ($1, $2, true, 'review_due', now(), now(), $3)
         ON CONFLICT (program_id, candidate_id) DO UPDATE SET
             is_primary = true, verification_state = 'review_due', verification_mode = $3,
             review_due_at = now(), last_error = NULL, updated_at = now()",
    )
    .bind(program_id)
    .bind(candidate_id)
    // A membership has no quote yet: its new source stays a person's
    // until intake reads the page under membership scope, stores its
    // sentences as the facts and hands it to the evidence job.
    .bind(if page.membership { "human" } else { "evidence_auto" })
    .execute(&mut **tx)
    .await?;
    if page.membership {
        sqlx::query(
            "UPDATE benefit_source_candidates SET read_scope = 'membership', updated_at = now() WHERE id = $1",
        )
        .bind(candidate_id)
        .execute(&mut **tx)
        .await?;
        // Intake reads it at its next run, and the held programme is on
        // intake's schedule from now (never without a way back).
        sqlx::query(
            "INSERT INTO corporate_intake_state (candidate_id, next_attempt_at) VALUES ($1, now())
             ON CONFLICT (candidate_id) DO UPDATE SET next_attempt_at = now(), updated_at = now()",
        )
        .bind(candidate_id)
        .execute(&mut **tx)
        .await?;
    }
    sqlx::query(
        "UPDATE program_source_holds
         SET resolved_at = now(), resolution = 'program_updated', resolution_note = $2
         WHERE program_id = $1 AND resolved_at IS NULL",
    )
    .bind(program_id)
    .bind(format!("Automatically moved: {note}"))
    .execute(&mut **tx)
    .await?;
    // Hidden until the evidence job confirms on the new source; its restore
    // lifts this hold and returns the publication state held before.
    sqlx::query(
        "INSERT INTO program_source_holds (program_id, candidate_id, hold_reason, previous_is_active, previous_program_status)
         VALUES ($1, $2, 'evidence_failed', $3, $4)",
    )
    .bind(program_id)
    .bind(candidate_id)
    .bind(was_active)
    .bind(was_status)
    .execute(&mut **tx)
    .await?;
    // The programme's own link follows when it pointed at a closed source.
    let closed_urls: Vec<String> = closed.iter().map(|(_, url, ..)| url.clone()).collect();
    if official_url.is_some_and(|url| {
        closed_urls
            .iter()
            .any(|c| c.trim_end_matches('/') == url.trim_end_matches('/'))
    }) {
        sqlx::query("UPDATE programs SET official_url = $2, updated_at = now() WHERE id = $1")
            .bind(program_id)
            .bind(&page.url)
            .execute(&mut **tx)
            .await?;
    }
    if !page.membership {
        sqlx::query(
            "UPDATE corporate_offer_facts
             SET window_signature = NULL, shadow_window_signature = NULL, anchors = '{}'::jsonb,
                 adopt_before = now() + make_interval(days => $2), last_outcome = NULL, updated_at = now()
             WHERE program_id = $1 AND status <> 'retired'",
        )
        .bind(program_id)
        .bind(super::intake::ADOPT_WITHIN_DAYS as i32)
        .execute(&mut **tx)
        .await?;
        sqlx::query(
            "INSERT INTO corporate_evidence_targets (candidate_id) VALUES ($1)
             ON CONFLICT (candidate_id) DO UPDATE SET
                 next_check_at = now(), consecutive_failures = 0, first_gone_at = NULL,
                 last_outcome = NULL, schedule_class = NULL, reextract_requested_at = NULL,
                 reextract_reason = NULL, updated_at = now()",
        )
        .bind(candidate_id)
        .execute(&mut **tx)
        .await?;
    }
    crate::source_monitoring::refresh_program_health(tx, candidate_id).await?;
    for (old, ..) in &closed {
        close_source_events(tx, *old, &note).await?;
    }
    info!(event = "corporate_alt_sources.switched", %program_id, %candidate_id,
          "closed source replaced by an allowed official page");
    Ok(Ok(candidate_id))
}

/// Locks the programme and says whether it is still what a round selected:
/// a hidden, unretired corporate programme whose every live source is
/// under an open `access_revoked` hold, with no hold of another flow's.
/// Asked inside the transaction that moves or retires it, so a hold lifted
/// or a source changed meanwhile ends the round for this programme only.
async fn still_closed(tx: &mut Transaction<'_, Postgres>, program_id: Uuid) -> Result<bool> {
    let closed: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM program_source_monitors m
                        WHERE m.program_id = p.id AND m.verification_state <> 'retired')
            AND NOT EXISTS (
                SELECT 1 FROM program_source_monitors m
                WHERE m.program_id = p.id AND m.verification_state <> 'retired'
                  AND NOT EXISTS (SELECT 1 FROM program_source_holds h
                                  WHERE h.program_id = p.id AND h.candidate_id = m.candidate_id
                                    AND h.resolved_at IS NULL AND h.hold_reason = 'access_revoked'))
            AND NOT EXISTS (SELECT 1 FROM program_source_holds o
                            WHERE o.program_id = p.id AND o.resolved_at IS NULL
                              AND o.hold_reason = ANY($2))
         FROM programs p
         WHERE p.id = $1 AND p.program_type = 'corporate_benefit'
           AND p.retirement_reason IS NULL AND NOT p.is_active
         FOR UPDATE OF p",
    )
    .bind(program_id)
    .bind(reverify::ONLY_OWN_FLOW_LIFTS)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(closed.unwrap_or(false))
}

/// Exit 2: the programme is retired as [`RETIREMENT_REASON`], its monitors
/// and facts with it, its holds resolved as `retired` with the reason. It
/// was hidden already, so nothing changes on any screen. `false`, with
/// nothing written: it is no longer a hidden, unretired corporate programme
/// (shown again, retired or changed by another flow meanwhile).
async fn retire(tx: &mut Transaction<'_, Postgres>, program_id: Uuid, why: &str) -> Result<bool> {
    let retired = sqlx::query(
        "UPDATE programs
         SET is_active = false, program_status = 'closed', retired_at = COALESCE(retired_at, now()),
             retirement_reason = $2, updated_at = now()
         WHERE id = $1 AND program_type = 'corporate_benefit'
           AND retirement_reason IS NULL AND NOT is_active",
    )
    .bind(program_id)
    .bind(RETIREMENT_REASON)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if retired != 1 {
        warn!(event = "corporate_alt_sources.retire_skipped", %program_id,
              "programme changed while it was being retired; left as it is");
        return Ok(false);
    }
    let note = format!("Automatically retired: {why}");
    let candidates: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE program_source_monitors
         SET verification_state = 'retired', last_error = $2, updated_at = now()
         WHERE program_id = $1 AND verification_state <> 'retired'
         RETURNING candidate_id",
    )
    .bind(program_id)
    .bind(note.chars().take(300).collect::<String>())
    .fetch_all(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE program_source_holds SET resolved_at = now(), resolution = 'retired', resolution_note = $2
         WHERE program_id = $1 AND resolved_at IS NULL",
    )
    .bind(program_id)
    .bind(&note)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE corporate_offer_facts SET status = 'retired', updated_at = now()
         WHERE program_id = $1 AND status <> 'retired'",
    )
    .bind(program_id)
    .execute(&mut **tx)
    .await?;
    for candidate_id in candidates {
        crate::source_monitoring::refresh_program_health(tx, candidate_id).await?;
        close_source_events(tx, candidate_id, &note).await?;
    }
    info!(event = "corporate_alt_sources.retired", %program_id, reason = RETIREMENT_REASON,
          "closed programme retired: no official page our reader may read states it");
    Ok(true)
}

/// Resolves a source's review events once no shown programme rests on it.
async fn close_source_events(
    tx: &mut Transaction<'_, Postgres>,
    candidate_id: Uuid,
    note: &str,
) -> Result<()> {
    let still_watched: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM program_source_monitors
                        WHERE candidate_id = $1 AND verification_state <> 'retired')",
    )
    .bind(candidate_id)
    .fetch_one(&mut **tx)
    .await?;
    if still_watched {
        return Ok(());
    }
    for fingerprint in [
        format!("source_review:{candidate_id}"),
        format!("source_review_upcoming:{candidate_id}"),
    ] {
        crate::operations::resolve_event_tx(tx, &fingerprint, None, Some(note)).await?;
    }
    Ok(())
}

/// A round due for longer than this was not run: the job runs daily.
pub const ROUND_LAG_ALERT_HOURS: f64 = 72.0;
/// Past its exit by this much, a closed or moved programme is stalled.
pub const EXIT_OVERDUE: Duration = Duration::days(14);

/// The job's own numbers for the daily health row, so that a closed offer
/// can never wait unseen (no person watches the search tables):
/// - `configured_mode` / `effective_mode`: the switch as set and as it runs
///   (live is lowered to shadow while the evidence job is not live);
///   `intake_live`: whether a membership may be moved;
/// - `states`: searches by state; `outcomes_7d`: the last outcome of every
///   search that ran in seven days;
/// - `blocked`: hidden corporate programmes under an open `access_revoked`
///   hold; `oldest_blocked_days`: the age of the oldest such hold;
/// - `max_round_lag_hours`: how long the most overdue round has been due;
/// - `not_proven_closed_overdue`: blocked for twice [`RETIRE_AFTER`] and
///   never counted closed (no search, or its last outcome says so);
/// - `adopted_hidden`: moved to another page and still hidden;
///   `adopted_overdue`: of those, moved more than [`RETIRE_AFTER`] +
///   [`EXIT_OVERDUE`] ago.
pub async fn health_block(pool: &PgPool) -> Result<serde_json::Value> {
    let configured = parse_mode(&std::env::var(MODE_FLAG).unwrap_or_default()).ok();
    let effective = configured.map(|mode| effective_mode(mode, evidence::live_enabled()));
    let states: Vec<(String, i64)> = sqlx::query_as(
        "SELECT state, count(*) FROM corporate_alternate_searches GROUP BY state ORDER BY state",
    )
    .fetch_all(pool)
    .await?;
    let outcomes: Vec<(String, i64)> = sqlx::query_as(
        "SELECT last_outcome, count(*) FROM corporate_alternate_searches
         WHERE last_round_at > now() - interval '7 days' AND last_outcome IS NOT NULL
         GROUP BY last_outcome ORDER BY last_outcome",
    )
    .fetch_all(pool)
    .await?;
    let (blocked, oldest_days, lag_hours, unproven, adopted_hidden, adopted_overdue): (
        i64,
        Option<f64>,
        Option<f64>,
        i64,
        i64,
        i64,
    ) = sqlx::query_as(&format!(
        "WITH blocked AS (
             SELECT p.id, min({since}) AS since
             FROM programs p
             JOIN program_source_holds h ON h.program_id = p.id AND h.resolved_at IS NULL
                                        AND h.hold_reason = 'access_revoked'
             WHERE p.program_type = 'corporate_benefit' AND p.retirement_reason IS NULL
               AND NOT p.is_active
               AND NOT EXISTS (SELECT 1 FROM program_source_holds o
                               WHERE o.program_id = p.id AND o.resolved_at IS NULL
                                 AND o.hold_reason = ANY($1))
               AND NOT EXISTS (SELECT 1 FROM program_source_monitors m
                               WHERE m.program_id = p.id AND m.verification_state <> 'retired'
                                 AND m.verification_mode = 'door')
             GROUP BY p.id
         ), adopted AS (
             SELECT s.settled_at FROM corporate_alternate_searches s
             JOIN programs p ON p.id = s.program_id
             WHERE s.state = 'adopted' AND NOT p.is_active AND p.retirement_reason IS NULL
         )
         SELECT (SELECT count(*) FROM blocked),
                (SELECT (extract(epoch FROM now() - min(since)) / 86400)::float8 FROM blocked),
                (SELECT GREATEST(extract(epoch FROM now() - min(s.next_round_at)) / 3600, 0)::float8
                 FROM corporate_alternate_searches s JOIN blocked b ON b.id = s.program_id
                 WHERE s.state = 'searching'),
                (SELECT count(*) FROM blocked b
                 LEFT JOIN corporate_alternate_searches s ON s.program_id = b.id
                 WHERE b.since <= now() - make_interval(secs => $2)
                   AND COALESCE(s.last_outcome, 'not_proven_closed') = 'not_proven_closed'),
                (SELECT count(*) FROM adopted),
                (SELECT count(*) FROM adopted
                 WHERE settled_at <= now() - make_interval(secs => $3))",
        since = BLOCKED_SINCE_SQL,
    ))
    .bind(reverify::ONLY_OWN_FLOW_LIFTS)
    .bind((RETIRE_AFTER * 2).num_seconds() as f64)
    .bind((RETIRE_AFTER + EXIT_OVERDUE).num_seconds() as f64)
    .fetch_one(pool)
    .await?;
    Ok(serde_json::json!({
        "configured_mode": configured.map_or("invalid", Mode::as_str),
        "effective_mode": effective.map_or("invalid", Mode::as_str),
        "intake_live": intake::live_enabled(),
        // No census, no verdict: nothing is proven closed, searched or
        // named closed ([`policy::source_closed_sql`]).
        "census_enabled": super::flag("CORPORATE_CENSUS_ENABLED"),
        "states": states.into_iter().collect::<BTreeMap<_, _>>(),
        "outcomes_7d": outcomes.into_iter().collect::<BTreeMap<_, _>>(),
        "blocked": blocked,
        "oldest_blocked_days": oldest_days,
        "max_round_lag_hours": lag_hours,
        "not_proven_closed_overdue": unproven,
        "adopted_hidden": adopted_hidden,
        "adopted_overdue": adopted_overdue,
    }))
}

/// How many ways [`health_block`] shows the job stalled, `None` for none.
/// Pure. While the switch is off the job is not expected to act and the
/// numbers are only recorded. Otherwise each of these counts:
/// - the oldest closed offer is older than [`RETIRE_AFTER`] +
///   [`EXIT_OVERDUE`]: it should have been moved or retired;
/// - live was lowered to shadow while a search would move or retire;
/// - a round has been due for more than [`ROUND_LAG_ALERT_HOURS`];
/// - `not_proven_closed_overdue` and `adopted_overdue` programmes;
/// - the census is off: no source is ever proven closed.
pub fn stalled(block: &serde_json::Value) -> Option<i64> {
    let configured = block["configured_mode"].as_str().unwrap_or("off");
    if configured == "off" {
        return None;
    }
    let count = |key: &str| block[key].as_i64().unwrap_or(0);
    let would: i64 = ["would_switch", "would_retire"]
        .iter()
        .map(|key| block["outcomes_7d"][*key].as_i64().unwrap_or(0))
        .sum();
    let lowered = configured == "live" && block["effective_mode"].as_str() != Some("live");
    let overdue_days = (RETIRE_AFTER + EXIT_OVERDUE).num_days() as f64;
    let total = i64::from(
        block["oldest_blocked_days"]
            .as_f64()
            .is_some_and(|days| days > overdue_days),
    ) + if lowered { would } else { 0 }
        + i64::from(
            block["max_round_lag_hours"]
                .as_f64()
                .is_some_and(|hours| hours > ROUND_LAG_ALERT_HOURS),
        )
        + count("not_proven_closed_overdue")
        + count("adopted_overdue")
        + i64::from(block["census_enabled"].as_bool() == Some(false));
    (total > 0).then_some(total)
}

/// Scheduler entry point: returns at once while the switch is off.
pub async fn run_scheduled(pool: &PgPool) {
    static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let mode = match parse_mode(&std::env::var(MODE_FLAG).unwrap_or_default()) {
        Ok(Mode::Off) => return,
        Ok(mode) => mode,
        Err(error) => {
            warn!(event = "corporate_alt_sources.config_invalid", error = %error, "alternate-source search misconfigured");
            return;
        }
    };
    let flags = match super::Flags::from_env() {
        Ok(flags) => flags,
        Err(error) => {
            warn!(event = "corporate_alt_sources.config_invalid", error = %error, "corporate flags misconfigured");
            return;
        }
    };
    let Some(user_agent) = flags.user_agent() else {
        warn!(
            event = "corporate_alt_sources.config_invalid",
            "CORPORATE_BOT_CONTACT_URL is required for the alternate-source search"
        );
        return;
    };
    if RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let _release = Release;
    let http = match super::http::PinnedHttp::new(user_agent, std::time::Duration::from_secs(20)) {
        Ok(http) => http,
        Err(error) => {
            warn!(event = "corporate_alt_sources.config_invalid", error = %error, "alternate-source transport rejected");
            return;
        }
    };
    let mode = effective_mode(mode, evidence::live_enabled());
    const RUN_FAILED: &str = "corporate_alt_sources:run_failed";
    let switches = Switches {
        mode,
        intake_live: intake::live_enabled(),
    };
    match run(pool, switches, flags.gray_generic_tos, &http).await {
        Ok(summary) => {
            if let Err(error) = operations::resolve_event(
                pool,
                RUN_FAILED,
                None,
                Some("Automatically resolved: the alternate-source search ran"),
            )
            .await
            {
                warn!(event = "corporate_alt_sources.event_failed", error = %crate::error_safety::persisted_error(&error),
                      "could not resolve the run-failed event");
            }
            info!(event = "corporate_alt_sources.run", mode = mode.as_str(), programmes = summary.programmes,
                  pages = summary.pages, requests = summary.requests, outcomes = ?summary.outcomes,
                  "alternate-source search complete");
        }
        Err(error) => {
            let safe = crate::error_safety::persisted_error(&error);
            warn!(event = "corporate_alt_sources.run_failed", error = %safe,
                  "alternate-source search failed");
            // No person reads the log: a failed run is an open event until
            // a run succeeds.
            if let Err(error) = operations::record_event(
                pool,
                &operations::EventCommand {
                    fingerprint: RUN_FAILED,
                    severity: operations::Severity::Warning,
                    component: "corporate_auto",
                    event_type: "alt_sources_run_failed",
                    subject_type: None,
                    subject_id: None,
                    message: "The alternate-source search failed; closed offers are neither moved nor retired",
                    details: serde_json::json!({ "error": safe.to_string() }),
                },
            )
            .await
            {
                warn!(event = "corporate_alt_sources.event_failed", error = %crate::error_safety::persisted_error(&error),
                      "could not record the run-failed event");
            }
        }
    }
}

#[cfg(test)]
#[path = "alt_sources_tests.rs"]
mod tests;
