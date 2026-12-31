//! Normalize pipeline: fetch → save raw → hash compare → normalize → upsert programs → log

use anyhow::Result;
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, Utc};
use sqlx::PgPool;
use std::collections::{BTreeSet, HashMap, HashSet};
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::sources::{DataSource, RawRecord};
use crate::{
    error_safety::persisted_error,
    operations::{self, EventCommand, Severity},
};

mod age_basis;
mod region_replay;
mod type_replay;
mod unchanged_government;
pub use region_replay::renormalize_stored_regions;
pub use type_replay::renormalize_changed_types;
#[cfg(test)]
mod operator_correction_tests;
#[cfg(test)]
mod side_documents_tests;
#[cfg(test)]
mod volatile_hash_tests;

/// Source-specific versions are deliberately explicit. Bump only the source
/// whose mapping changed; its retained snapshots will then be replayed while
/// unrelated catalogues remain untouched.
pub fn normalizer_version(source_name: &str) -> i32 {
    match source_name {
        // v2 treats upstream sentinel ages (0/999) as unknown rather than
        // turning them into false eligibility boundaries.
        // v3/v2 align official financial, welfare and policy categories with
        // the public catalogue tabs; existing snapshots are replayable.
        // v4 restores residence scopes and quarantines unrecognized regions.
        // v5 (youth_center), v3 (scholarship, fss_financial), v2 (local_scraper)
        // anchor application windows to Korean calendar days: start 00:00 KST,
        // end 23:59:59 KST, instead of 00:00 UTC.
        // v6 (youth_center) applies the source's intake code aplyPrdSeCd:
        // 0057003 마감 → closed, 0057002 상시 → always_open.
        // v7 (youth_center) keeps 시·군·구 districts, maps the coded
        // conditions (jobCd, schoolCd, sbizCd, mrgSttsCd, earn*) and flags a
        // district registrar listing the whole country.
        // v8 (youth_center) compiles schoolCd sets without 기타 and not
        // topped by a 졸업 code into an education_stage rule, and plcyMajorCd
        // into a major_category label.
        // v9 recompiles those education_stage rules after
        // education::admitted_education_stages began admitting 졸업 예정
        // for a 대학/고교 졸업 code (audit M7): stored source rules keep the
        // old set until replayed.
        // v10 compiles every coded restriction into the source rule (audit
        // H1): sbizCd groups no profile answers become a label on
        // target_group (여성: gender), mrgSttsCd becomes marital_status;
        // aplyYmd is read by the 보조금24 window parser, every round kept
        // (audit M5); a stated military age extension widens max_age by up
        // to 6 and makes the stated upper age a label (audit M6); a zipCd
        // with an unknown 시·군·구 code is an unknown scope, not its whole
        // sido (audit M8). A stated age reference day is stored as
        // age_basis and a birth-date range becomes a birth_year rule (R-M1).
        // v11: a district registrar listing the whole country is shown in
        // its own district instead of an unknown scope.
        // It also checks the codes against the notice's own text: a job, school,
        // 미혼, 장애인 or 수급자 code hides only when the text says the same
        // (else a label); eligibility_text stores the stated age bands that
        // differ from the code, a military extension (the served band is the
        // stated one again, no longer widened by 6) and the routes for people
        // who work, study, are active in or will move to the area. A birth
        // range carries its cohort_year.
        // v12: an open band from 34 or later is an entry error, not an age.
        // v13: the consistency gate (crate::gate): a coded district, area or
        // child's age the record itself contradicts becomes unknown, and a
        // bare office is shown with its government.
        // v14: a list of a whole sido that misses a district by a slip of the
        // source (a split one, or one of many) gets it back; students the
        // notice leaves out are asked about beside a code that admits them.
        // v15: a coded age the text gives to one way in of several is no
        // limit of the others (crate::gate::ages).
        // v16: a notice that leaves students out asks about the studies too,
        // whatever the job; the other ways in are told only where the title and
        // what is given name nobody else.
        "youth_center" => 16,
        // v3 preserves application guidance already present in official APIs.
        // v5 reads explicit dated windows out of the 신청기한 text.
        // v6 maps supportConditions (ages, target groups, applicant types),
        // keeps 시·군·구 districts, narrows the scope-unknown heuristic and
        // closes "신규신청불가".
        // v7 compiles supportConditions groups the profile answers (대학생,
        // 구직자, 장애인; 다문화, 1인 가구) into label conditions (named
        // checks that never hide).
        // v8 resolves residence scopes that v7 left unknown: 공공기관 are
        // nationwide unless the text names a place or vicinity, the merged
        // 전남광주통합특별시교육청 is read as its sido, and local bodies use
        // their parent government's 소관기관코드 (crate::agency_codes).
        // 구비서류 (from the detail row) needs no bump: it is side data that
        // every run writes to unchanged rows (`sync_side_documents`).
        // v9 compiles every coded restriction into the source rule (audit
        // H1): groups and household kinds no profile answers become a label
        // on target_group, JA0101/JA0102 a label on gender. 신청기한 words
        // that only say intake may continue (추가, 미정, 상시, 연장) no longer
        // void the dated window (audit M3); several rounds are kept and the
        // current one stored (audit M4). A child-only age band is dropped
        // only when it is a child's (pupil flag, parent-facing flag or under
        // 13) and then asks about children; a 13–18 band an individual
        // applies for is kept (audit M7). A 중앙행정기관 text naming an area
        // by its kind (농어촌, 인구감소지역, 주변) is unknown scope, and
        // "외국인근로자" is no longer read as 인근 (audit M9). A stated age
        // reference day is stored as age_basis and a birth-date range
        // becomes a birth_year rule (R-M1).
        // v10: a local body named with its sido (지방공기업, 지방출자·
        // 출연기관) takes its districts from its parent government's
        // 소관기관코드: collected and sido-wide under the sido's own code,
        // the 시·군·구 under that district's code, undetermined otherwise.
        // v11 changes only program_type and benefit_category. An incidental
        // mention of scholarships in the audience is not a scholarship.
        // v12 recognizes an explicit scholarship or tuition award even if
        // the audience field says only who can apply.
        // v13: a national body's row for a kind of area that names no place
        // is nationwide with the area left to check, not unknown scope.
        // It also stores eligibility_text as youth_center v11 does, serves an age
        // band that holds both the coded and the stated ages, and makes a
        // birth range that is one of several routes a label.
        // It no longer closes "신청불필요", nor "OOOO년 신규모집 계획 없음"
        // beyond its year (mazimi_core::intake).
        // v14: the consistency gate: a senior code on several groups, a
        // child's age and a women's flag refuse nobody the text names, and
        // 다자녀 asks for the number of children the text states, else for
        // three. A national body's area word asks for the area only where it
        // may limit who applies (regions::area_limit).
        // v15: a coded age the text gives to one way in of several, or to a
        // relative of the applicant, is no limit of the others.
        // v16: the fewest children that have an amount of their own are enough,
        // a title for families with several children alone asks for them, and
        // the other ways in are read as in youth_center v16.
        "gov_benefits" => 16,
        // v4 (scholarship) keeps 제출서류 상세내용 as submission_documents.
        // v5 compiles 대학구분 (school_type) and 학년구분 (education_stage)
        // into the source rule and types a 상품구분 학자금대출 row as a
        // financial product (audit H2); a residence text naming exactly one
        // place is that place, with its districts (audit M2).
        // v6: a residence that is a bare sido is collected and sido-wide.
        // v7 keeps scholarship screening text and bounds the intake by
        // a reviewed applicant deadline when the foundation has a later one.
        // v8 consumes the whole school and year list, including lists
        // whose source stripped the separators.
        // v9 distinguishes direct loans under the broader 학자금 code
        // from grants and assistance with an existing loan.
        // v10: a residence text that puts the household in exactly one place
        // is shown there.
        // It also stores eligibility_text (youth_center v11).
        // v11: the other ways in are read as in youth_center v16.
        "scholarship" => 11,
        "local_scraper" => 2,
        // v4 (fss_financial) reads "만19세~만34세" (만 repeated after the
        // separator) as 19–34 instead of no age bound.
        // v5 (fss_financial) reads every kind and sector: the summary adds
        // the kind's own lines (대출한도, 대출종류) and the rates from the
        // option rows, and 주택담보대출 is named as such instead of 대출.
        // v6 (fss_financial): a disclosure period is no application window
        // (no start/end; a passed `dcls_end_day` closes the row), rate lines
        // name the term of the top rate, names are whitespace-squashed, and
        // loans never carry an age band.
        // v7 (fss_financial): a 가입대상 clause that holds a rate or sets an
        // age as a topic ("만 34세 이하는 …") sets no age band.
        // v8 (fss_financial): alternative bounds in one clause are their
        // union, not the one written last (audit L4).
        "fss_financial" => 8,
        // v3 (national_welfare): output unchanged; the bump replayed every
        // retained snapshot once through the welfare ↔ 보조금24 duplicate
        // check. That check now runs on every record of every run.
        // v4 (local_welfare) was the reviewed regions-only upgrade.
        // v5 (local_welfare) keeps the 시·군·구 named by sggNm as districts;
        // applied through the full replay (renormalize-snapshots), which also
        // runs the welfare ↔ 보조금24 duplicate check on every stored row.
        // v4 (national_welfare) changes only program_type and
        // benefit_category: a scholarship or tuition award is a scholarship,
        // read as for 보조금24 ([`offers_award`]).
        "national_welfare" => 4,
        // v6 (local_welfare): a record with no sggNm is registered for the
        // whole sido: collected and sido-wide (an empty district list), not
        // "districts not collected".
        // v7 (local_welfare): the same award reading as national_welfare v4.
        // v8: a record without sggNm takes the town its department names.
        "local_welfare" => 8,
        _ => 1,
    }
}

/// Consecutive complete runs a program may be absent from its source before
/// it is closed. Three daily runs tolerate a one-off upstream listing glitch.
const SOURCE_MISSING_RUNS_TO_CLOSE: i32 = 3;

/// A fetch smaller than this share of the previous successful run is treated
/// as incomplete: no program is counted missing or closed from it.
const MIN_FETCH_RATIO_FOR_RECONCILIATION: f64 = 0.8;

#[derive(Debug, Default)]
struct ProcessingStats {
    total: usize,
    changed: usize,
    renormalized: usize,
    /// Transient failures (database, I/O). The run fails and is retried.
    failed: usize,
    /// Deterministic upstream defects. The same payload is rejected on every
    /// run, so these never fail the run or trigger a re-fetch.
    rejected: usize,
    /// Deterministic rejections of records that never produced a programme
    /// row (see [`quarantines_rejection`]). Counted, never alerted on.
    quarantined: usize,
    /// Records dropped because a later record of the same fetch had the
    /// same source id (`ingestion_runs.total_duplicate_ids`). A source must
    /// give every upstream row its own id; a non-zero count is logged.
    duplicate_ids: usize,
    /// Records the provider returned before client-side filtering
    /// (`SourceFetch::upstream_seen`).
    upstream_seen: usize,
    /// Every upstream identity present in this fetch, processed or not.
    seen_source_ids: Vec<String>,
    /// Whether the fetch covered the provider's whole catalogue
    /// (`SourceFetch::whole_settled`). An incomplete fetch is ingested but
    /// never counts a program as missing.
    fetch_complete: bool,
    /// The fetch's parts named by id prefix, each with the programmes
    /// shown under it when the run started (`SourceFetch::parts`).
    parts: Vec<PartReport>,
}

/// One part of a fetch as the run saw it.
#[derive(Debug, Clone)]
struct PartReport {
    id_prefix: String,
    outcome: crate::sources::PartOutcome,
    /// Active programmes whose id starts with the prefix.
    shown: i64,
}

impl PartReport {
    fn unsettled(&self) -> Option<&crate::sources::Unsettled> {
        match &self.outcome.state {
            crate::sources::PartState::Unsettled(unsettled) => Some(unsettled),
            _ => None,
        }
    }

    /// "{prefix}* {code}: {detail}".
    fn line(&self) -> Option<String> {
        self.unsettled()
            .map(|u| format!("{}* {}: {}", self.id_prefix, u.code, u.detail))
    }
}

/// Reason codes of a part that waiting cannot fix: the source's code must
/// change. Always error severity.
const NEEDS_CODE: &[&str] = &["schema_changed", "page_limit", "request_rejected"];

/// Code of an empty answer for a part whose programmes are still shown.
const ANSWERED_EMPTY: &str = "answered_empty";

/// Days a programme of a list-driven source stays shown without the
/// provider listing it again. Past that it is closed as `source_removed`
/// (reopened by the next run that lists it), whatever kept it: a part that
/// stays unsettled, an empty answer, a run that fails.
pub const LISTED_WITHIN_DAYS: &[(&str, i32)] = &[("fss_financial", 7)];

/// A record whose normalized form violates the storage contract. Retrying the
/// identical payload cannot succeed, so the pipeline records it as rejected
/// instead of failing the run.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct RecordRejection(String);

fn is_rejection(error: &anyhow::Error) -> bool {
    error.downcast_ref::<RecordRejection>().is_some()
}

/// `SOURCE_ALLOW_EMPTY_<SOURCE>` (for example
/// `SOURCE_ALLOW_EMPTY_LOCAL_SCRAPER=true`): the source may legitimately
/// return nothing (a seasonal catalogue between rounds). Default strict: a
/// provider returning zero records fails the run and is retried, and a fetch
/// whose records were all filtered out is recorded as `empty` with an open
/// `ingestion_empty:<source>` warning. An unreadable value stays strict.
pub fn allows_empty_fetch(source_name: &str) -> bool {
    let name = format!("SOURCE_ALLOW_EMPTY_{}", source_name.to_ascii_uppercase());
    match std::env::var(&name) {
        Ok(value) => match value.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" => true,
            "" | "0" | "false" | "no" => false,
            _ => {
                warn!(variable = %name, "unreadable allow-empty flag; the source stays strict");
                false
            }
        },
        Err(_) => false,
    }
}

/// Run status and stored message of a completed fetch. A run with records
/// that all failed or were rejected keeps those statuses; a run without a
/// single record is `empty`, never `success`.
fn completed_run_status(stats: &ProcessingStats) -> (&'static str, Option<String>) {
    let (status, message) = record_run_status(stats);
    // The parts a fetch could not read are named in the run itself, beside
    // whatever the records did.
    let parts: Vec<String> = stats.parts.iter().filter_map(PartReport::line).collect();
    if parts.is_empty() {
        return (status, message);
    }
    let unsettled = format!(
        "{} part(s) of the catalogue were not settled; their programmes were left as they were: {}",
        parts.len(),
        parts.join("; ")
    );
    let message = match message {
        Some(message) => format!("{message}. {unsettled}"),
        None => unsettled,
    };
    (status, Some(message))
}

fn record_run_status(stats: &ProcessingStats) -> (&'static str, Option<String>) {
    if stats.failed > 0 {
        (
            "failed",
            Some("One or more records failed; retry scheduled".into()),
        )
    } else if stats.rejected > 0 {
        (
            "success_with_rejections",
            Some("One or more records were rejected as invalid upstream data".into()),
        )
    } else if stats.total == 0 {
        (
            "empty",
            Some(format!(
                "The provider returned {} record(s); none passed the source filter",
                stats.upstream_seen
            )),
        )
    } else {
        ("success", None)
    }
}

/// What a completed ingestion run did, for the daily job's details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestionOutcome {
    pub status: &'static str,
    /// Records kept after client-side filtering.
    pub fetched: usize,
    pub upstream_seen: usize,
    /// Unduplicated, complete list for purposes of absence reconciliation.
    pub fetch_complete: bool,
    pub duplicate_ids: usize,
    pub rejected: usize,
    pub quarantined: usize,
    /// `empty` on a source that is not allowed to be empty.
    pub unexpectedly_empty: bool,
    /// Unsettled parts that need attention (programmes still shown under
    /// them, or a reason waiting cannot fix), as "{prefix}* {code}: {detail}".
    pub alerting_parts: Vec<String>,
    /// Unsettled parts with nothing shown and a reason that may heal.
    pub blocked_parts: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProcessOutcome {
    Unchanged,
    Changed,
    Renormalized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordOrigin {
    FreshFetch,
    StoredSnapshot,
}

/// Run the full ingestion pipeline for a single source.
pub async fn run_ingestion<S: DataSource>(pool: &PgPool, source: &S) -> Result<IngestionOutcome> {
    let source_name = source.name();
    let allow_empty = allows_empty_fetch(source_name);
    let current_normalizer_version = normalizer_version(source_name);
    let run_id = Uuid::new_v4();
    let started_at = Utc::now();

    info!(source = source_name, run_id = %run_id, "ingestion run started");

    // Insert ingestion_run row (status = running)
    sqlx::query(
        "INSERT INTO ingestion_runs ( \
             id, source_name, status, started_at, normalizer_version, run_kind \
         ) VALUES ($1, $2, 'running', $3, $4, 'ingestion')",
    )
    .bind(run_id)
    .bind(source_name)
    .bind(started_at)
    .bind(current_normalizer_version)
    .execute(pool)
    .await?;
    crate::daily::note_job_run(run_id);

    let result = process_source(pool, source, run_id, allow_empty).await;

    let finished_at = Utc::now();
    let mut run_status = "failed";
    match &result {
        Ok(stats) => {
            let (status, error_message) = completed_run_status(stats);
            run_status = status;
            sqlx::query(
                "UPDATE ingestion_runs \
                 SET status = $2, finished_at = $3, total_fetched = $4, total_changed = $5, \
                     total_renormalized = $6, total_failed = $7, total_rejected = $8, \
                     error_message = $9, total_quarantined = $10, total_duplicate_ids = $11 \
                 WHERE id = $1",
            )
            .bind(run_id)
            .bind(status)
            .bind(finished_at)
            .bind(stats.total as i32)
            .bind(stats.changed as i32)
            .bind(stats.renormalized as i32)
            .bind(stats.failed as i32)
            .bind(stats.rejected as i32)
            .bind(error_message.as_deref())
            .bind(stats.quarantined as i32)
            .bind(stats.duplicate_ids as i32)
            .execute(pool)
            .await?;
            info!(
                source = source_name,
                run_id = %run_id,
                status,
                upstream_seen = stats.upstream_seen,
                total = stats.total,
                changed = stats.changed,
                renormalized = stats.renormalized,
                failed = stats.failed,
                rejected = stats.rejected,
                quarantined = stats.quarantined,
                "ingestion run completed"
            );
            // Only a complete, failure-free fetch may count a program as
            // missing. A transient failure is retried within the hour and
            // must not double-count absences; an incomplete fetch (provider
            // total mismatch) is skipped inside the reconciliation.
            if stats.failed == 0 {
                let lifecycle = reconcile_source_lifecycle(pool, source_name, run_id, stats).await;
                report_lifecycle(pool, source_name, run_id, &lifecycle).await;
            }
            let incomplete_fingerprint = format!("ingestion_incomplete:{source_name}");
            if !stats.fetch_complete {
                let run_id_text = run_id.to_string();
                if let Err(event_error) = operations::record_event(
                    pool,
                    &EventCommand {
                        fingerprint: &incomplete_fingerprint,
                        severity: Severity::Warning,
                        component: "ingestion",
                        event_type: "ingestion_incomplete_fetch",
                        subject_type: Some("ingestion_run"),
                        subject_id: Some(&run_id_text),
                        message: "Complete source coverage could not be verified; received records were ingested without marking others missing",
                        details: serde_json::json!({
                            "source": source_name,
                            "total": stats.total,
                            "upstream_seen": stats.upstream_seen,
                            "duplicate_ids": stats.duplicate_ids,
                            "skipped_reason": INCOMPLETE_FETCH_REASON
                        }),
                    },
                )
                .await
                {
                    warn!(source = source_name, error = %event_error, "failed to record incomplete fetch incident");
                }
            } else if let Err(event_error) = operations::resolve_event(
                pool,
                &incomplete_fingerprint,
                None,
                Some("fetch covered the provider total"),
            )
            .await
            {
                warn!(source = source_name, error = %event_error, "failed to resolve incomplete fetch incident");
            }
            record_or_resolve_empty(pool, source_name, run_id, stats, allow_empty).await;
            report_parts(pool, source_name, run_id, stats).await;
            if stats.failed == 0 {
                match settle_renormalization_partial(pool, source_name).await {
                    Ok(true) => info!(
                        source = source_name,
                        "renormalization incident resolved: the regular run settled every stored record it had failed on"
                    ),
                    Ok(false) => {}
                    Err(event_error) => {
                        warn!(source = source_name, error = %event_error, "failed to settle renormalization incident")
                    }
                }
            }
            let failed_fingerprint = format!("ingestion_failed:{source_name}");
            if let Err(event_error) = operations::resolve_event(
                pool,
                &failed_fingerprint,
                None,
                Some("ingestion recovered"),
            )
            .await
            {
                warn!(source = source_name, error = %event_error, "failed to resolve ingestion incident");
            }
            let partial_fingerprint = format!("ingestion_partial:{source_name}");
            if stats.failed > 0 || stats.rejected > 0 {
                let run_id_text = run_id.to_string();
                if let Err(event_error) = operations::record_event(
                    pool,
                    &EventCommand {
                        fingerprint: &partial_fingerprint,
                        severity: Severity::Warning,
                        component: "ingestion",
                        event_type: "ingestion_partial_failure",
                        subject_type: Some("ingestion_run"),
                        subject_id: Some(&run_id_text),
                        message: "An ingestion run completed with rejected or failed records",
                        details: serde_json::json!({
                            "source": source_name,
                            "total": stats.total,
                            "failed": stats.failed,
                            "rejected": stats.rejected
                        }),
                    },
                )
                .await
                {
                    warn!(source = source_name, error = %event_error, "failed to record partial ingestion incident");
                }
            } else if let Err(event_error) = operations::resolve_event(
                pool,
                &partial_fingerprint,
                None,
                Some(&format!(
                    "ingestion completed without rejected or failed records; \
                     {} deterministic upstream defect(s) without a programme row quarantined",
                    stats.quarantined
                )),
            )
            .await
            {
                warn!(source = source_name, error = %event_error, "failed to resolve partial ingestion incident");
            }
        }
        Err(e) => {
            sqlx::query(
                "UPDATE ingestion_runs \
                 SET status = 'failed', finished_at = $2, error_message = $3 \
                 WHERE id = $1",
            )
            .bind(run_id)
            .bind(finished_at)
            .bind(persisted_error(e))
            .execute(pool)
            .await?;
            error!(source = source_name, run_id = %run_id, error = %e, "ingestion run failed");
            let fingerprint = format!("ingestion_failed:{source_name}");
            let run_id_text = run_id.to_string();
            let (class, cause) = crate::sources::http::failure_class(e);
            if let Err(event_error) = operations::record_event(
                pool,
                &EventCommand {
                    fingerprint: &fingerprint,
                    severity: Severity::Error,
                    component: "ingestion",
                    event_type: "ingestion_run_failed",
                    subject_type: Some("ingestion_run"),
                    subject_id: Some(&run_id_text),
                    message: &format!("{source_name} 수집 실패: {cause}"),
                    details: serde_json::json!({ "source": source_name, "error_class": class }),
                },
            )
            .await
            {
                warn!(source = source_name, error = %event_error, "failed to record ingestion incident");
            }
        }
    }

    result.and_then(|stats| {
        anyhow::ensure!(
            stats.failed == 0,
            "{} records failed; ingestion will retry",
            stats.failed
        );
        Ok(IngestionOutcome {
            status: run_status,
            fetched: stats.total,
            upstream_seen: stats.upstream_seen,
            fetch_complete: stats.fetch_complete,
            duplicate_ids: stats.duplicate_ids,
            rejected: stats.rejected,
            quarantined: stats.quarantined,
            unexpectedly_empty: run_status == "empty" && !allow_empty,
            alerting_parts: stats
                .parts
                .iter()
                .filter(|part| part_alerts(part))
                .filter_map(PartReport::line)
                .collect(),
            blocked_parts: stats
                .parts
                .iter()
                .filter(|part| part.unsettled().is_some() && !part_alerts(part))
                .filter_map(PartReport::line)
                .collect(),
        })
    })
}

/// A failed reconciliation changes no programme, so programmes removed
/// upstream stay active: `lifecycle_reconciliation_failed:<source>` opens at
/// error severity and resolves on the next reconciliation that completes
/// (a skip for an incomplete fetch included: it ran without an error).
async fn report_lifecycle(
    pool: &PgPool,
    source_name: &str,
    run_id: Uuid,
    lifecycle: &Result<LifecycleSummary>,
) {
    let fingerprint = format!("lifecycle_reconciliation_failed:{source_name}");
    let event = match lifecycle {
        Ok(summary) => {
            info!(
                source = source_name,
                run_id = %run_id,
                skipped = summary.skipped_reason,
                marked_missing = summary.marked_missing,
                closed = summary.closed,
                restored = summary.restored,
                "source lifecycle reconciliation complete"
            );
            operations::resolve_event(
                pool,
                &fingerprint,
                None,
                Some("source lifecycle reconciliation completed"),
            )
            .await
            .map(|_| ())
        }
        Err(lifecycle_error) => {
            error!(
                source = source_name,
                run_id = %run_id,
                error = %persisted_error(lifecycle_error),
                "source lifecycle reconciliation failed; no program state changed"
            );
            let run_id_text = run_id.to_string();
            operations::record_event(
                pool,
                &EventCommand {
                    fingerprint: &fingerprint,
                    severity: Severity::Error,
                    component: "ingestion",
                    event_type: "lifecycle_reconciliation_failed",
                    subject_type: Some("ingestion_run"),
                    subject_id: Some(&run_id_text),
                    message: "Source lifecycle reconciliation failed; programmes removed upstream stay active until it completes",
                    details: serde_json::json!({ "source": source_name }),
                },
            )
            .await
            .map(|_| ())
        }
    };
    if let Err(event_error) = event {
        warn!(source = source_name, error = %event_error, "failed to record lifecycle reconciliation incident");
    }
}

/// Resolves an open `renormalization_partial:<source>` once a regular run
/// has settled what the partial replay failed on. The replay runs only from
/// the operator CLI (`renormalize-snapshots`), so without this the incident
/// stays open even after the record it failed on is handled: youth_center
/// `20260422005400212868` (inverted window from upstream) is quarantined on
/// every regular run while its snapshot stays at normalizer version 0.
///
/// The replay can fail only on a stale snapshot that has a programme row:
/// one without a row is quarantined instead (`quarantines_rejection`), and
/// a successfully processed record is marked current. So the incident is
/// settled when none of the snapshots the replay failed on (its
/// `ingestion_items`; every stale snapshot of the source once retention has
/// pruned those) is still stale with a programme row. Nothing but the event
/// is written; the catalogue is never replayed automatically.
async fn settle_renormalization_partial(pool: &PgPool, source_name: &str) -> Result<bool> {
    let fingerprint = format!("renormalization_partial:{source_name}");
    let open: Option<Option<String>> = sqlx::query_scalar(
        "SELECT subject_id FROM operational_events WHERE fingerprint = $1 AND status <> 'resolved'",
    )
    .bind(&fingerprint)
    .fetch_optional(pool)
    .await?;
    let Some(subject_id) = open else {
        return Ok(false);
    };
    let partial_run = subject_id.and_then(|id| Uuid::parse_str(&id).ok());
    // The replay's failed items name what it failed on, unless retention
    // pruned them or an audit row was lost (fewer rows than its
    // total_failed): then every stale snapshot of the source is checked.
    let failed_ids: Vec<String> = match partial_run {
        Some(run_id) => {
            let ids: Vec<String> = sqlx::query_scalar(
                "SELECT source_id FROM ingestion_items WHERE run_id = $1 AND status = 'failed'",
            )
            .bind(run_id)
            .fetch_all(pool)
            .await?;
            let total_failed: Option<i32> =
                sqlx::query_scalar("SELECT total_failed FROM ingestion_runs WHERE id = $1")
                    .bind(run_id)
                    .fetch_optional(pool)
                    .await?
                    .flatten();
            if total_failed.is_some_and(|total| ids.len() >= total.max(0) as usize) {
                ids
            } else {
                Vec::new()
            }
        }
        None => Vec::new(),
    };
    let unsettled: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM source_snapshots s \
         WHERE s.source_name = $1 AND s.normalizer_version < $2 \
           AND (cardinality($3::text[]) = 0 OR s.source_id = ANY($3)) \
           AND EXISTS (SELECT 1 FROM programs p \
                       WHERE p.source_type = s.source_name AND p.source_id = s.source_id)",
    )
    .bind(source_name)
    .bind(normalizer_version(source_name))
    .bind(&failed_ids)
    .fetch_one(pool)
    .await?;
    if unsettled > 0 {
        return Ok(false);
    }
    let note = if failed_ids.is_empty() {
        "a regular run left no stale stored record with a programme row; \
         the replay cannot fail on what remains"
            .to_string()
    } else {
        format!(
            "a regular run settled all {} stored record(s) the replay failed on \
             (processed at the current normalizer version, or quarantined without a programme row)",
            failed_ids.len()
        )
    };
    operations::resolve_event(pool, &fingerprint, None, Some(&note)).await
}

/// `ingestion_empty:<source>`: open while a strict source's fetch keeps no
/// record (every upstream record filtered out), resolved by the next run
/// with records, or when the source is configured as allowed to be empty.
async fn record_or_resolve_empty(
    pool: &PgPool,
    source_name: &str,
    run_id: Uuid,
    stats: &ProcessingStats,
    allow_empty: bool,
) {
    let fingerprint = format!("ingestion_empty:{source_name}");
    let outcome = if stats.total == 0 && !allow_empty {
        let run_id_text = run_id.to_string();
        warn!(
            source = source_name,
            upstream_seen = stats.upstream_seen,
            "ingestion kept no record; every upstream record was filtered out"
        );
        operations::record_event(
            pool,
            &EventCommand {
                fingerprint: &fingerprint,
                severity: Severity::Warning,
                component: "ingestion",
                event_type: "ingestion_empty",
                subject_type: Some("ingestion_run"),
                subject_id: Some(&run_id_text),
                message: "A source run kept no record: the provider returned records but none passed the source filter",
                details: serde_json::json!({
                    "source": source_name,
                    "upstream_seen": stats.upstream_seen,
                    "kept": 0
                }),
            },
        )
        .await
        .map(|_| ())
    } else {
        let note = if stats.total > 0 {
            format!("the source kept {} record(s) again", stats.total)
        } else {
            "the source is configured as allowed to be empty".into()
        };
        operations::resolve_event(pool, &fingerprint, None, Some(&note))
            .await
            .map(|_| ())
    };
    if let Err(event_error) = outcome {
        warn!(source = source_name, error = %event_error, "failed to record or resolve empty ingestion incident");
    }
}

/// Whether an unsettled part needs a person: programmes are still shown
/// under it, or waiting cannot fix its reason ([`NEEDS_CODE`]).
fn part_alerts(part: &PartReport) -> bool {
    part.unsettled()
        .is_some_and(|u| part.shown > 0 || NEEDS_CODE.contains(&u.code))
}

/// Per-part state and alerts, one fingerprint per reason code
/// (`ingestion_part_<code>:<source>`). A code is an error while any part
/// with it still shows programmes or the code needs a code change; a part
/// that shows nothing and may heal is "blocked": its event is resolved with
/// the parts named, and the digest lists it from `ingestion_parts`. A code
/// no part has any more is resolved.
async fn report_parts(pool: &PgPool, source_name: &str, run_id: Uuid, stats: &ProcessingStats) {
    // A run without parts still resolves what an earlier run with parts left
    // open (a source that settled, or stopped reading in parts).
    if stats.parts.is_empty() {
        resolve_settled_part_events::<()>(pool, source_name, &std::collections::BTreeMap::new())
            .await;
        return;
    }
    if let Err(error) = persist_parts(pool, source_name, run_id, &stats.parts).await {
        warn!(source = source_name, error = %persisted_error(&error), "failed to persist part state");
    }
    let since: HashMap<String, (Option<DateTime<Utc>>, i32)> =
        sqlx::query_as::<_, (String, Option<DateTime<Utc>>, i32)>(
            "SELECT id_prefix, unsettled_since, consecutive_unsettled_runs FROM ingestion_parts \
         WHERE source_name = $1 AND state = 'unsettled'",
        )
        .bind(source_name)
        .fetch_all(pool)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|(prefix, since, runs)| (prefix, (since, runs)))
        .collect();
    let mut by_code: std::collections::BTreeMap<&'static str, Vec<&PartReport>> =
        std::collections::BTreeMap::new();
    for part in &stats.parts {
        if let Some(u) = part.unsettled() {
            by_code.entry(u.code).or_default().push(part);
        }
    }
    resolve_settled_part_events(pool, source_name, &by_code).await;
    let prefix = PART_EVENT_PREFIX;
    let suffix = format!(":{source_name}");
    let run_id_text = run_id.to_string();
    for (code, parts) in by_code {
        let fingerprint = format!("{prefix}{code}{suffix}");
        let details: Vec<serde_json::Value> = parts
            .iter()
            .map(|part| {
                let (since, runs) = since.get(&part.id_prefix).cloned().unwrap_or((None, 0));
                serde_json::json!({
                    "id_prefix": part.id_prefix,
                    "detail": part.unsettled().map(|u| u.detail.clone()),
                    "shown": part.shown,
                    "unsettled_since": since,
                    "consecutive_unsettled_runs": runs,
                })
            })
            .collect();
        let alerting = parts.iter().any(|part| part_alerts(part));
        let outcome = if alerting {
            warn!(
                source = source_name,
                event = "ingestion_part_alert",
                reason = code,
                parts = parts.len(),
                "unsettled parts need attention"
            );
            operations::record_event(
                pool,
                &EventCommand {
                    fingerprint: &fingerprint,
                    severity: Severity::Error,
                    component: "ingestion",
                    event_type: "ingestion_unsettled_parts",
                    subject_type: Some("ingestion_run"),
                    subject_id: Some(&run_id_text),
                    message: if NEEDS_CODE.contains(&code) {
                        "Parts of a source's catalogue no longer match what the collector reads; a code change is needed"
                    } else {
                        "Parts of a source's catalogue were not read while their programmes are still shown"
                    },
                    details: serde_json::json!({"source": source_name, "reason": code, "parts": details}),
                },
            )
            .await
            .map(|_| ())
        } else {
            let names: Vec<&str> = parts.iter().map(|part| part.id_prefix.as_str()).collect();
            operations::resolve_event(
                pool,
                &fingerprint,
                None,
                Some(&format!(
                    "blocked, nothing shown under it: {}",
                    names.join(", ")
                )),
            )
            .await
            .map(|_| ())
        };
        if let Err(error) = outcome {
            warn!(source = source_name, error = %error, "failed to record or resolve part incident");
        }
    }
}

const PART_EVENT_PREFIX: &str = "ingestion_part_";

/// Resolves every open `ingestion_part_<code>:<source>` whose code no part
/// of this run has.
async fn resolve_settled_part_events<V>(
    pool: &PgPool,
    source_name: &str,
    by_code: &std::collections::BTreeMap<&'static str, V>,
) {
    let prefix = PART_EVENT_PREFIX;
    let suffix = format!(":{source_name}");
    let open: Vec<String> = sqlx::query_scalar(
        "SELECT fingerprint FROM operational_events \
         WHERE status <> 'resolved' AND starts_with(fingerprint, $1) AND right(fingerprint, $2) = $3",
    )
    .bind(prefix)
    .bind(suffix.chars().count() as i32)
    .bind(&suffix)
    .fetch_all(pool)
    .await
    .unwrap_or_default();
    for fingerprint in open {
        let code = &fingerprint[prefix.len()..fingerprint.len() - suffix.len()];
        if !by_code.contains_key(code) {
            if let Err(error) = operations::resolve_event(
                pool,
                &fingerprint,
                None,
                Some("no part has this reason any more"),
            )
            .await
            {
                warn!(source = source_name, error = %error, "failed to resolve part incident");
            }
        }
    }
}

/// `ingestion_parts`: the last outcome of every part, since when it has been
/// unsettled and for how many runs in a row.
async fn persist_parts(
    pool: &PgPool,
    source_name: &str,
    run_id: Uuid,
    parts: &[PartReport],
) -> Result<()> {
    let mut prefixes = Vec::new();
    let mut states = Vec::new();
    let mut codes: Vec<Option<String>> = Vec::new();
    let mut details: Vec<Option<String>> = Vec::new();
    let (mut seen, mut kept, mut set_aside, mut shown) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for part in parts {
        prefixes.push(part.id_prefix.clone());
        states.push(match &part.outcome.state {
            crate::sources::PartState::Settled => "settled",
            crate::sources::PartState::Empty => "empty",
            crate::sources::PartState::Unsettled(_) => "unsettled",
        });
        codes.push(part.unsettled().map(|u| u.code.to_string()));
        details.push(
            part.unsettled()
                .map(|u| u.detail.chars().take(300).collect()),
        );
        seen.push(part.outcome.seen as i32);
        kept.push(part.outcome.kept as i32);
        set_aside.push(part.outcome.set_aside as i32);
        shown.push(part.shown as i32);
    }
    sqlx::query(
        "INSERT INTO ingestion_parts (source_name, id_prefix, state, reason_code, reason_detail, \
             unsettled_since, consecutive_unsettled_runs, last_settled_at, last_seen, last_kept, \
             last_set_aside, shown, last_run_id, updated_at) \
         SELECT $1, p.prefix, p.state, p.code, p.detail, \
             CASE WHEN p.state = 'unsettled' THEN now() END, \
             CASE WHEN p.state = 'unsettled' THEN 1 ELSE 0 END, \
             CASE WHEN p.state <> 'unsettled' THEN now() END, \
             p.seen, p.kept, p.set_aside, p.shown, $2, now() \
         FROM unnest($3::text[], $4::text[], $5::text[], $6::text[], $7::int[], $8::int[], $9::int[], $10::int[]) \
             AS p(prefix, state, code, detail, seen, kept, set_aside, shown) \
         ON CONFLICT (source_name, id_prefix) DO UPDATE SET \
             state = EXCLUDED.state, reason_code = EXCLUDED.reason_code, reason_detail = EXCLUDED.reason_detail, \
             unsettled_since = CASE WHEN EXCLUDED.state = 'unsettled' \
                 THEN COALESCE(ingestion_parts.unsettled_since, now()) END, \
             consecutive_unsettled_runs = CASE WHEN EXCLUDED.state = 'unsettled' \
                 THEN ingestion_parts.consecutive_unsettled_runs + 1 ELSE 0 END, \
             last_settled_at = COALESCE(EXCLUDED.last_settled_at, ingestion_parts.last_settled_at), \
             last_seen = EXCLUDED.last_seen, last_kept = EXCLUDED.last_kept, \
             last_set_aside = EXCLUDED.last_set_aside, shown = EXCLUDED.shown, \
             last_run_id = EXCLUDED.last_run_id, updated_at = now()",
    )
    .bind(source_name)
    .bind(run_id)
    .bind(&prefixes)
    .bind(&states)
    .bind(&codes)
    .bind(&details)
    .bind(&seen)
    .bind(&kept)
    .bind(&set_aside)
    .bind(&shown)
    .execute(pool)
    .await?;
    Ok(())
}

/// The fetch's parts as the run reports them: an empty prefix is a contract
/// violation (it would cover every programme of the source); an empty answer
/// for a part whose programmes are still shown counts as unsettled, since an
/// outage can answer the same way. How long that protects them is
/// [`LISTED_WITHIN_DAYS`].
async fn part_reports(
    pool: &PgPool,
    source_name: &str,
    parts: &[crate::sources::PartOutcome],
) -> Result<Vec<PartReport>> {
    use crate::sources::{PartScope, PartState, Unsettled};
    let mut reports = Vec::new();
    for part in parts {
        let PartScope::Prefix(prefix) = &part.scope else {
            continue;
        };
        anyhow::ensure!(
            !prefix.is_empty(),
            "{source_name}: a fetch part has an empty id prefix; it would cover every programme"
        );
        reports.push(PartReport {
            id_prefix: prefix.clone(),
            outcome: part.clone(),
            shown: 0,
        });
    }
    if reports.is_empty() {
        return Ok(reports);
    }
    let prefixes: Vec<String> = reports.iter().map(|r| r.id_prefix.clone()).collect();
    let shown: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(
        "SELECT part.prefix, count(p.id) FROM unnest($2::text[]) AS part(prefix) \
         LEFT JOIN programs p ON p.source_type = $1 AND p.is_active \
             AND starts_with(p.source_id, part.prefix) \
         GROUP BY part.prefix",
    )
    .bind(source_name)
    .bind(&prefixes)
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect();
    for report in &mut reports {
        report.shown = shown.get(&report.id_prefix).copied().unwrap_or(0);
        if report.outcome.state == PartState::Empty && report.shown > 0 {
            warn!(
                source = source_name,
                event = "ingestion_empty_part_held",
                id_prefix = %report.id_prefix,
                shown = report.shown,
                "the provider answered a part as empty while its programmes are shown; they are held"
            );
            report.outcome.state = PartState::Unsettled(Unsettled {
                code: ANSWERED_EMPTY,
                detail: "the provider answered this part as empty".into(),
            });
        }
    }
    Ok(reports)
}

/// `ingestion_listed_not_kept:<source>`: open while active programmes are
/// listed by the provider but not kept by the source, because its own
/// filter now leaves them out or their row was set aside as defective. From
/// the catalogue that looks like a product the provider removed, and it is
/// the one retirement cause that is ours, so it is named (up to 50 ids of
/// each kind) instead of only logged. Resolved by a run with none.
async fn report_listed_not_kept(
    pool: &PgPool,
    source_name: &str,
    run_id: Uuid,
    filtered_out: &[String],
    set_aside: &[String],
) {
    let fingerprint = format!("ingestion_listed_not_kept:{source_name}");
    let active = |ids: &[String]| {
        let ids = ids.to_vec();
        async move {
            if ids.is_empty() {
                return Vec::new();
            }
            sqlx::query_scalar::<_, String>(
                "SELECT source_id FROM programs \
                 WHERE source_type = $1 AND is_active AND source_id = ANY($2) \
                 ORDER BY source_id LIMIT 50",
            )
            .bind(source_name)
            .bind(&ids)
            .fetch_all(pool)
            .await
            .unwrap_or_default()
        }
    };
    let (filtered, set_aside) = (active(filtered_out).await, active(set_aside).await);
    for source_id in filtered.iter().chain(&set_aside) {
        warn!(
            source = source_name,
            event = "ingestion_was_kept_now_filtered",
            source_id = %source_id,
            "the provider still lists this programme but the source no longer keeps it"
        );
    }
    let outcome = if filtered.is_empty() && set_aside.is_empty() {
        operations::resolve_event(
            pool,
            &fingerprint,
            None,
            Some("every active programme the provider lists is kept"),
        )
        .await
        .map(|_| ())
    } else {
        let run_id_text = run_id.to_string();
        operations::record_event(
            pool,
            &EventCommand {
                fingerprint: &fingerprint,
                severity: Severity::Warning,
                component: "ingestion",
                event_type: "ingestion_listed_not_kept",
                subject_type: Some("ingestion_run"),
                subject_id: Some(&run_id_text),
                message: "Programmes the provider still lists are no longer kept by the source; they close as removed unless kept again",
                details: serde_json::json!({
                    "source": source_name,
                    "filtered_out": filtered,
                    "set_aside": set_aside,
                }),
            },
        )
        .await
        .map(|_| ())
    };
    if let Err(error) = outcome {
        warn!(source = source_name, error = %error, "failed to record or resolve listed-not-kept incident");
    }
}

/// Closes every programme of a list-driven source ([`LISTED_WITHIN_DAYS`])
/// the provider has not listed within its window: `source_snapshots.
/// fetched_at` is written each time a fetch carries the record. The close is
/// `source_removed`, which the next fetch that lists the programme undoes
/// (reconciliation restore and the upsert). Runs from the daily freshness
/// job, so it fires when ingestion itself fails.
pub async fn close_unlisted_programmes(pool: &PgPool) -> Result<serde_json::Value> {
    let mut closed = serde_json::Map::new();
    for (source_name, days) in LISTED_WITHIN_DAYS {
        let ids: Vec<String> = sqlx::query_scalar(
            "UPDATE programs p SET is_active = false, program_status = 'closed', retired_at = now(), \
                 retirement_reason = 'source_removed', updated_at = now() \
             FROM source_snapshots s \
             WHERE p.source_type = $1 AND p.is_active AND p.source_id IS NOT NULL \
               AND s.source_name = p.source_type AND s.source_id = p.source_id \
               AND s.fetched_at < now() - make_interval(days => $2) \
             RETURNING p.source_id",
        )
        .bind(source_name)
        .bind(days)
        .fetch_all(pool)
        .await?;
        if !ids.is_empty() {
            warn!(
                source = *source_name,
                event = "ingestion_unlisted_closed",
                closed = ids.len(),
                days,
                "programmes not listed by the provider within the window were closed"
            );
        }
        closed.insert((*source_name).to_string(), serde_json::json!(ids.len()));
    }
    Ok(serde_json::Value::Object(closed))
}

/// Core processing: fetch records, compare hashes, normalize, and upsert.
async fn process_source<S: DataSource>(
    pool: &PgPool,
    source: &S,
    run_id: Uuid,
    allow_empty: bool,
) -> Result<ProcessingStats> {
    let source_name = source.name();

    // 1. Fetch all raw records from the API
    let fetch = source.fetch_all().await?;
    // A provider that returns nothing at all (an expired key answered with
    // an empty list, a changed request contract, a first page that is empty
    // although the total is not) fails the run: it is retried and opens
    // `ingestion_failed:<source>` instead of passing as a success.
    anyhow::ensure!(
        fetch.upstream_seen > 0 || allow_empty,
        "{source_name}: the provider returned no records; set SOURCE_ALLOW_EMPTY_{} only if this source may be empty",
        source_name.to_ascii_uppercase()
    );
    let upstream_seen = fetch.upstream_seen;
    let parts = part_reports(pool, source_name, &fetch.parts).await?;
    report_listed_not_kept(
        pool,
        source_name,
        run_id,
        &fetch.filtered_out,
        &fetch.set_aside_ids,
    )
    .await;
    let pages_complete = fetch.whole_settled();
    let superseded = fetch.superseded;
    let records = fetch.records;
    let total = records.len();

    // Cross-source duplicate caches (`DedupCaches`), loaded once per run, not
    // once per record, with this run's records.
    let caches = load_dedup_caches_for_batch(pool, source_name, &records).await;

    // youth_center-only: refUrlAddr1/2 values reused across 2+ distinct
    // records within this batch are untrusted as deep links (see
    // `collect_shared_youth_center_ref_urls` doc comment). Computed once per
    // run, not once per record — it's a single pass over the batch already
    // held in memory.
    let shared_youth_center_ref_urls: HashSet<String> = if source_name == "youth_center" {
        collect_shared_youth_center_ref_urls(&records)
    } else {
        HashSet::new()
    };

    let (unique, duplicate_ids) = last_of_each_id(&records);
    if duplicate_ids > 0 {
        warn!(
            source = source_name,
            duplicate_ids, "records share a source id; the last of each is kept"
        );
    }

    let mut stats = ProcessingStats {
        total,
        duplicate_ids,
        upstream_seen,
        seen_source_ids: unique
            .iter()
            .map(|record| record.source_id.clone())
            .collect(),
        fetch_complete: pages_complete
            && identities_complete(source_name, upstream_seen, unique.len()),
        parts,
        ..ProcessingStats::default()
    };

    // The service-pair matcher can change another programme even on a
    // byte-identical record. Never bypass it when pair merging is enabled.
    let mut pending = unique;
    if source_name == "gov_benefits" && !SERVICE_PAIR_MERGE_ENABLED && caches.recheck {
        let done = unchanged_government::refresh(pool, run_id, &pending).await;
        pending.retain(|record| !done.contains(&record.source_id));
        info!(
            source = source_name,
            refreshed = done.len(),
            pending = pending.len(),
            "unchanged government snapshots refreshed"
        );
    }
    for chunk in pending.chunks(4) {
        let results = futures_util::future::join_all(chunk.iter().map(|record| {
            process_record(
                pool,
                source_name,
                run_id,
                record,
                &caches,
                &shared_youth_center_ref_urls,
                RecordOrigin::FreshFetch,
            )
        }))
        .await;
        for (record, result) in chunk.iter().zip(results) {
            match result {
                Ok(ProcessOutcome::Changed) => stats.changed += 1,
                Ok(ProcessOutcome::Renormalized) => stats.renormalized += 1,
                Ok(ProcessOutcome::Unchanged) => {}
                Err(e) => {
                    let item_status = if is_rejection(&e) {
                        if quarantines_rejection(pool, source_name, &record.source_id).await {
                            stats.quarantined += 1;
                            "quarantined"
                        } else {
                            stats.rejected += 1;
                            "rejected"
                        }
                    } else {
                        stats.failed += 1;
                        "failed"
                    };
                    warn!(
                        source = source_name,
                        source_id = %record.source_id,
                        outcome = item_status,
                        error = %e,
                        "record processing did not complete, continuing"
                    );
                    let _ = sqlx::query(
                        "INSERT INTO ingestion_items \
                         (id, run_id, source_id, status, error_message, created_at) \
                     VALUES ($1, $2, $3, $4, $5, now()) \
                     ON CONFLICT (run_id, source_id) DO UPDATE \
                         SET status = EXCLUDED.status, error_message = EXCLUDED.error_message",
                    )
                    .bind(Uuid::new_v4())
                    .bind(run_id)
                    .bind(&record.source_id)
                    .bind(item_status)
                    .bind(persisted_error(&e))
                    .execute(pool)
                    .await;
                }
            }
        }
    }

    let retired = retire_superseded(pool, source_name, &superseded).await?;
    if retired > 0 {
        info!(
            source = source_name,
            retired, "programmes replaced by a listed correction retired"
        );
    }
    // An original whose correction is not an active programme (rejected,
    // quarantined, failed) is still listed by the provider: it counts as
    // seen, so reconciliation never closes it as source_removed.
    let kept_originals = active_source_ids(
        pool,
        source_name,
        superseded.iter().map(|s| s.source_id.clone()).collect(),
    )
    .await?;
    if !kept_originals.is_empty() {
        warn!(
            source = source_name,
            originals = kept_originals.len(),
            "listed corrections are not active programmes; their originals stay shown"
        );
        stats.seen_source_ids.extend(kept_originals);
    }

    Ok(stats)
}

/// The ids among `ids` that are active programmes of the source.
async fn active_source_ids(
    pool: &PgPool,
    source_name: &str,
    ids: Vec<String>,
) -> Result<Vec<String>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_scalar(
        "SELECT source_id FROM programs WHERE source_type = $1 AND is_active AND source_id = ANY($2)",
    )
    .bind(source_name)
    .bind(&ids)
    .fetch_all(pool)
    .await?)
}

/// Retires each stored programme the provider replaced by another listed one
/// (`SourceFetch::superseded`), once the replacement is an active programme:
/// a replacement this run could not store leaves the original shown. The
/// original is closed as `provider_withdrawn` and names its replacement in
/// `normalized_payload.superseded_by`.
///
/// TODO(user-data move): bookmarks, alerts and application states stay on
/// the retired original. Moving them to the replacement is a user-data
/// change kept out of this release.
async fn retire_superseded(
    pool: &PgPool,
    source_name: &str,
    superseded: &[crate::sources::Superseded],
) -> Result<u64> {
    if superseded.is_empty() {
        return Ok(0);
    }
    let (old_ids, new_ids): (Vec<String>, Vec<String>) = superseded
        .iter()
        .map(|s| (s.source_id.clone(), s.by.clone()))
        .unzip();
    let retired = sqlx::query(
        "UPDATE programs o SET \
             is_active = false, program_status = 'closed', retired_at = now(), \
             retirement_reason = 'provider_withdrawn', \
             normalized_payload = COALESCE(o.normalized_payload, '{}'::jsonb) \
                 || jsonb_build_object('superseded_by', s.new_id), \
             updated_at = now() \
         FROM unnest($2::text[], $3::text[]) AS s(old_id, new_id) \
         WHERE o.source_type = $1 AND o.source_id = s.old_id AND o.is_active \
           AND EXISTS (SELECT 1 FROM programs n \
                       WHERE n.source_type = $1 AND n.source_id = s.new_id AND n.is_active)",
    )
    .bind(source_name)
    .bind(&old_ids)
    .bind(&new_ids)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(retired)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LifecycleSummary {
    /// Why no state changed, when the fetch did not qualify.
    pub(crate) skipped_reason: Option<&'static str>,
    pub(crate) marked_missing: u64,
    pub(crate) closed: u64,
    pub(crate) restored: u64,
}

/// A repeated page can reach the advertised total even though other rows
/// were never seen. Keep the last copy and all valid rows, but never let
/// a duplicate or a new local filter retire unrelated benefits.
fn identities_complete(source: &str, upstream_seen: usize, unique: usize) -> bool {
    !crate::sources::full_catalogue(source) || unique == upstream_seen
}

/// `LifecycleSummary::skipped_reason` when provider coverage is unverified.
const INCOMPLETE_FETCH_REASON: &str = "provider total mismatch";

/// The last record of each source id, in fetch order, and how many earlier
/// ones were dropped. Keeping the last matches sequential upsert semantics;
/// bounded concurrency then never runs two writes for one upstream identity.
fn last_of_each_id(records: &[RawRecord]) -> (Vec<&RawRecord>, usize) {
    let mut seen = HashSet::new();
    let mut unique: Vec<&RawRecord> = records
        .iter()
        .rev()
        .filter(|record| seen.insert(&record.source_id))
        .collect();
    unique.reverse();
    let dropped = records.len() - unique.len();
    (unique, dropped)
}

#[cfg(test)]
mod duplicate_id_tests {
    use super::*;

    #[test]
    fn records_sharing_an_id_are_counted() {
        let record = |id: &str, end: &str| RawRecord {
            source_id: id.into(),
            payload: serde_json::json!({ "모집종료일": end }),
            content_hash: end.into(),
        };
        let records = vec![
            record("A재단_희망장학금", "2026-05-31"),
            record("B_x", "2026-01-01"),
            record("A재단_희망장학금", "2026-11-30"),
        ];
        let (unique, dropped) = last_of_each_id(&records);
        assert_eq!(dropped, 1);
        assert_eq!(unique.len(), 2);
        assert_eq!(unique[1].payload["모집종료일"], "2026-11-30");
        for name in [
            "scholarship",
            "gov_benefits",
            "youth_center",
            "local_welfare",
            "national_welfare",
        ] {
            let complete = identities_complete(name, records.len(), unique.len());
            assert!(!complete);
            assert_eq!(
                fetch_qualifies_for_reconciliation(complete, records.len(), Some(3)),
                Err(INCOMPLETE_FETCH_REASON)
            );
            assert!(identities_complete(name, 3, 3));
            assert!(!identities_complete(name, 4841, 1273));
        }
        assert!(identities_complete("fss_financial", 100, 7));
    }
}

/// A fetch may drive closures only when it is plausibly complete: the
/// provider's total was reached with all identities, at least one record,
/// a previous successful run to compare against, and no more than a 20% drop.
fn fetch_qualifies_for_reconciliation(
    fetch_complete: bool,
    fetched: usize,
    previous_total: Option<i32>,
) -> Result<(), &'static str> {
    if !fetch_complete {
        return Err(INCOMPLETE_FETCH_REASON);
    }
    if fetched == 0 {
        return Err("empty fetch");
    }
    let Some(previous) = previous_total else {
        return Err("no previous successful run");
    };
    if (fetched as f64) < (previous.max(0) as f64) * MIN_FETCH_RATIO_FOR_RECONCILIATION {
        return Err("fetched less than 80% of previous successful run");
    }
    Ok(())
}

/// Reconcile stored programs of one source against the identities present in
/// a complete fetch. Absent programs accumulate a miss counter and are closed
/// (never deleted) after `SOURCE_MISSING_RUNS_TO_CLOSE` consecutive runs;
/// programs closed that way are restored as soon as the source lists them
/// again, even with an unchanged payload. Everything happens in one
/// transaction so a failure leaves no half-applied counters.
async fn reconcile_source_lifecycle(
    pool: &PgPool,
    source_name: &str,
    run_id: Uuid,
    stats: &ProcessingStats,
) -> Result<LifecycleSummary> {
    let mut tx = pool.begin().await?;
    let summary = reconcile_source_lifecycle_tx(
        &mut tx,
        source_name,
        run_id,
        stats.fetch_complete,
        stats.total,
        &stats.seen_source_ids,
        &stats
            .parts
            .iter()
            .filter(|part| part.unsettled().is_some())
            .map(|part| part.id_prefix.clone())
            .collect::<Vec<_>>(),
    )
    .await?;
    tx.commit().await?;
    Ok(summary)
}

async fn reconcile_source_lifecycle_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    source_name: &str,
    run_id: Uuid,
    fetch_complete: bool,
    fetched: usize,
    seen_source_ids: &[String],
    unsettled_prefixes: &[String],
) -> Result<LifecycleSummary> {
    let previous_total: Option<i32> = sqlx::query_scalar(
        "SELECT total_fetched FROM ingestion_runs \
         WHERE source_name = $1 AND run_kind = 'ingestion' AND id <> $2 \
           AND status IN ('success', 'success_with_rejections') \
         ORDER BY started_at DESC LIMIT 1",
    )
    .bind(source_name)
    .bind(run_id)
    .fetch_optional(&mut **tx)
    .await?
    .flatten();
    // Listed again after an automatic source_removed closure (a missing run
    // count or the freshness window): reopen, from any fetch, complete or
    // not, unless its
    // own dates say it has ended, or the source itself declares the intake
    // closed (온통청년 마감 carries no dates). A source-declared status is
    // kept rather than replaced by the date-derived one. Audit each reopening.
    let restored = sqlx::query_scalar::<_, i64>(&format!(
        "WITH restored AS ( \
             UPDATE programs SET is_active = true, retired_at = NULL, retirement_reason = NULL, \
                 program_status = COALESCE(normalized_payload->>'source_status', \
                     CASE WHEN application_start_at > now() THEN 'upcoming' ELSE 'active' END), \
                 source_missing_runs = 0, source_missing_since = NULL, updated_at = now() \
             WHERE source_type = $1 AND NOT is_active AND retirement_reason = 'source_removed' \
               AND source_id IN (SELECT unnest($2::text[])) \
               AND normalized_payload->>'source_status' IS DISTINCT FROM 'closed' \
               AND {unexpired} \
             RETURNING id, source_id \
         ), audit AS ( \
             INSERT INTO ingestion_items (id, run_id, source_id, program_id, status, created_at) \
             SELECT gen_random_uuid(), $3, source_id, id, 'restored', now() FROM restored \
             ON CONFLICT (run_id, source_id) DO UPDATE \
                 SET status = 'restored', program_id = EXCLUDED.program_id \
             RETURNING 1 \
         ) SELECT count(*) FROM audit",
        unexpired = mazimi_core::intake::unexpired_sql("programs", "now()")
    ))
    .bind(source_name)
    .bind(seen_source_ids)
    .bind(run_id)
    .fetch_one(&mut **tx)
    .await?;

    if let Err(reason) = fetch_qualifies_for_reconciliation(fetch_complete, fetched, previous_total)
    {
        return Ok(LifecycleSummary {
            skipped_reason: Some(reason),
            restored: restored.max(0) as u64,
            ..LifecycleSummary::default()
        });
    }

    // Seen again: forget any accumulated misses. Bookkeeping only, so the
    // public updated_at timestamp is left alone.
    sqlx::query(
        "UPDATE programs SET source_missing_runs = 0, source_missing_since = NULL \
         WHERE source_type = $1 AND source_missing_runs > 0 \
           AND source_id IN (SELECT unnest($2::text[]))",
    )
    .bind(source_name)
    .bind(seen_source_ids)
    .execute(&mut **tx)
    .await?;

    let marked_missing = sqlx::query(
        "UPDATE programs SET source_missing_runs = source_missing_runs + 1, \
             source_missing_since = COALESCE(source_missing_since, now()) \
         WHERE source_type = $1 AND is_active AND source_id IS NOT NULL \
           AND source_id NOT IN (SELECT unnest($2::text[])) \
           AND NOT EXISTS (SELECT 1 FROM unnest($3::text[]) AS part(prefix) \
                           WHERE starts_with(source_id, part.prefix))",
    )
    .bind(source_name)
    .bind(seen_source_ids)
    .bind(unsettled_prefixes)
    .execute(&mut **tx)
    .await?
    .rows_affected();

    let closed = sqlx::query_scalar::<_, i64>(
        "WITH closed AS ( \
             UPDATE programs SET is_active = false, program_status = 'closed', \
                 retired_at = now(), retirement_reason = 'source_removed', updated_at = now() \
             WHERE source_type = $1 AND is_active AND source_missing_runs >= $2 \
               AND NOT EXISTS (SELECT 1 FROM unnest($4::text[]) AS part(prefix) \
                               WHERE starts_with(source_id, part.prefix)) \
             RETURNING id, source_id \
         ), audit AS ( \
             INSERT INTO ingestion_items (id, run_id, source_id, program_id, status, created_at) \
             SELECT gen_random_uuid(), $3, source_id, id, 'closed_source_removed', now() FROM closed \
             ON CONFLICT (run_id, source_id) DO UPDATE \
                 SET status = 'closed_source_removed', program_id = EXCLUDED.program_id \
             RETURNING 1 \
         ) SELECT count(*) FROM audit",
    )
    .bind(source_name)
    .bind(SOURCE_MISSING_RUNS_TO_CLOSE)
    .bind(run_id)
    .bind(unsettled_prefixes)
    .fetch_one(&mut **tx)
    .await?;

    Ok(LifecycleSummary {
        skipped_reason: None,
        marked_missing,
        closed: closed.max(0) as u64,
        restored: restored.max(0) as u64,
    })
}

/// A run that never finished (worker restart, aborted job) must not stay
/// `running` forever. Daily jobs time out after 30 minutes, so anything older
/// than an hour is dead. Called at the start of every scheduler pass.
pub async fn fail_stale_ingestion_runs<'e, E: sqlx::PgExecutor<'e>>(executor: E) -> Result<u64> {
    Ok(sqlx::query(
        "UPDATE ingestion_runs \
         SET status = 'failed', finished_at = now(), \
             error_message = 'Run did not finish; marked stale after one hour' \
         WHERE finished_at IS NULL AND status = 'running' \
           AND started_at < now() - interval '1 hour'",
    )
    .execute(executor)
    .await?
    .rows_affected())
}

#[cfg(test)]
mod lifecycle_tests {
    use super::*;
    use serde_json::json;

    async fn test_pool() -> PgPool {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await
            .expect("isolated test database is required")
    }

    fn record(source_id: &str) -> RawRecord {
        let payload = json!({"title": format!("생명주기 {source_id}")});
        RawRecord {
            source_id: source_id.into(),
            content_hash: crate::sources::content_hash(&payload),
            payload,
        }
    }

    fn normalized(source_id: &str, end: Option<DateTime<Utc>>) -> NormalizedProgram {
        let mut program = normalize(
            "lifecycle_test",
            source_id,
            &record(source_id).payload,
            &HashSet::new(),
        );
        program.application_end_at = end;
        program
    }

    async fn insert_run(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        source: &str,
        status: &str,
        total: i32,
    ) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO ingestion_runs(id,source_name,status,started_at,finished_at,total_fetched,run_kind) \
             VALUES($1,$2,$3,now(),now(),$4,'ingestion')",
        )
        .bind(id)
        .bind(source)
        .bind(status)
        .bind(total)
        .execute(&mut **tx)
        .await
        .unwrap();
        id
    }

    /// (is_active, program_status, retirement_reason, retired_at set, source_missing_runs)
    async fn state(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        source: &str,
        source_id: &str,
    ) -> (bool, String, Option<String>, bool, i32) {
        sqlx::query_as(
            "SELECT is_active, program_status, retirement_reason, retired_at IS NOT NULL, source_missing_runs \
             FROM programs WHERE source_type=$1 AND source_id=$2",
        )
        .bind(source)
        .bind(source_id)
        .fetch_one(&mut **tx)
        .await
        .unwrap()
    }

    async fn audit_status(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        run: Uuid,
        source_id: &str,
    ) -> String {
        sqlx::query_scalar("SELECT status FROM ingestion_items WHERE run_id=$1 AND source_id=$2")
            .bind(run)
            .bind(source_id)
            .fetch_one(&mut **tx)
            .await
            .unwrap()
    }

    fn seen(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    /// A failed reconciliation leaves removed programmes active, so it is
    /// an incident (not only a log line) until a reconciliation completes.
    #[tokio::test]
    async fn a_failed_lifecycle_reconciliation_opens_an_incident_until_one_completes() {
        let pool = test_pool().await;
        let source = format!("lifecycle_{}", Uuid::new_v4().simple());
        let fingerprint = format!("lifecycle_reconciliation_failed:{source}");
        let status = |pool: PgPool, fingerprint: String| async move {
            sqlx::query_as::<_, (String, String)>(
                "SELECT status, severity FROM operational_events WHERE fingerprint=$1",
            )
            .bind(fingerprint)
            .fetch_optional(&pool)
            .await
            .unwrap()
        };
        report_lifecycle(
            &pool,
            &source,
            Uuid::new_v4(),
            &Err(anyhow::anyhow!("deadlock detected")),
        )
        .await;
        assert_eq!(
            status(pool.clone(), fingerprint.clone()).await,
            Some(("open".into(), "error".into()))
        );
        report_lifecycle(
            &pool,
            &source,
            Uuid::new_v4(),
            &Ok(LifecycleSummary::default()),
        )
        .await;
        assert_eq!(
            status(pool.clone(), fingerprint.clone())
                .await
                .map(|s| s.0)
                .as_deref(),
            Some("resolved")
        );
        sqlx::query("DELETE FROM operational_events WHERE fingerprint=$1")
            .bind(&fingerprint)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    #[test]
    fn fetch_guard_rejects_incomplete_empty_first_and_shrunken_fetches() {
        assert_eq!(
            fetch_qualifies_for_reconciliation(false, 100, Some(100)),
            Err("provider total mismatch")
        );
        assert_eq!(
            fetch_qualifies_for_reconciliation(true, 0, Some(100)),
            Err("empty fetch")
        );
        assert_eq!(
            fetch_qualifies_for_reconciliation(true, 100, None),
            Err("no previous successful run")
        );
        assert_eq!(
            fetch_qualifies_for_reconciliation(true, 79, Some(100)),
            Err("fetched less than 80% of previous successful run")
        );
        assert!(fetch_qualifies_for_reconciliation(true, 80, Some(100)).is_ok());
        assert!(fetch_qualifies_for_reconciliation(true, 5, Some(0)).is_ok());
    }

    #[test]
    fn a_run_without_records_is_empty_never_success() {
        let stats = |total, failed, rejected| ProcessingStats {
            total,
            failed,
            rejected,
            upstream_seen: 132,
            ..ProcessingStats::default()
        };
        assert_eq!(completed_run_status(&stats(0, 0, 0)).0, "empty");
        assert!(completed_run_status(&stats(0, 0, 0))
            .1
            .unwrap()
            .contains("returned 132 record(s)"));
        assert_eq!(completed_run_status(&stats(3, 0, 0)), ("success", None));
        assert_eq!(completed_run_status(&stats(3, 1, 0)).0, "failed");
        assert_eq!(
            completed_run_status(&stats(3, 0, 1)).0,
            "success_with_rejections"
        );
    }

    #[test]
    fn contract_violations_are_rejections_not_transient_failures() {
        let raw = json!({"plcyNm": "연령 역전", "sprtTrgtMinAge": "40", "sprtTrgtMaxAge": "20"});
        let mut program = normalize("youth_center", "x", &raw, &HashSet::new());
        let error = validate_normalized_program(&mut program)
            .map_err(|e| anyhow::Error::from(RecordRejection(e.to_string())))
            .unwrap_err();
        assert!(is_rejection(&error));
        assert!(error.to_string().contains("age range"));
        assert!(!is_rejection(&anyhow::anyhow!("connection reset by peer")));
    }

    /// A part of the catalogue the fetch could not settle (one finlife cell
    /// answered with the firewall's block page) keeps its programmes: they
    /// are neither counted missing nor closed, while an absent programme of
    /// a settled part is retired as before. Ids are the finlife ones.
    #[tokio::test]
    async fn an_unsettled_part_keeps_its_programmes_while_the_rest_reconciles() {
        let pool = test_pool().await;
        let mut tx = pool.begin().await.unwrap();
        let source = format!("lifecycle_{}", Uuid::new_v4().simple());
        let future = Some(Utc::now() + Duration::days(30));
        let blocked = "fss_030300_deposit_0010345_HK001";
        let gone = "fss_rent_loan_0010019_OLD";
        let kept = "fss_rent_loan_0010019_LN11010001072";
        // A bank deposit whose id the blocked prefix must not reach.
        let bank = "fss_deposit_0010001_WR0001B";
        insert_run(&mut tx, &source, "success", 4).await;
        for id in [blocked, gone, kept, bank] {
            upsert_program(
                &mut *tx,
                &source,
                &record(id),
                &normalized(id, future),
                "active",
                1,
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
        }
        let unsettled = ["fss_030300_deposit_".to_string()];
        for run_number in 1..=SOURCE_MISSING_RUNS_TO_CLOSE + 1 {
            let run = insert_run(&mut tx, &source, "success", 4).await;
            reconcile_source_lifecycle_tx(
                &mut tx,
                &source,
                run,
                true,
                4,
                &seen(&[kept, bank, "x1", "x2"]),
                &unsettled,
            )
            .await
            .unwrap();
            let (active, _, reason, retired, missing) = state(&mut tx, &source, blocked).await;
            assert!(active && reason.is_none() && !retired, "run {run_number}");
            assert_eq!(missing, 0, "run {run_number}");
        }
        let (active, _, reason, _, _) = state(&mut tx, &source, gone).await;
        assert!(!active);
        assert_eq!(reason.as_deref(), Some("source_removed"));
        assert!(state(&mut tx, &source, kept).await.0);
        assert!(state(&mut tx, &source, bank).await.0);
        tx.rollback().await.unwrap();
        pool.close().await;
    }

    #[test]
    fn a_run_names_the_parts_it_could_not_settle() {
        let stats = ProcessingStats {
            total: 3,
            upstream_seen: 90,
            parts: vec![PartReport {
                id_prefix: "fss_030300_deposit_".into(),
                outcome: crate::sources::PartOutcome {
                    scope: crate::sources::PartScope::Prefix("fss_030300_deposit_".into()),
                    state: crate::sources::PartState::Unsettled(crate::sources::Unsettled {
                        code: "non_json_body",
                        detail: "the body is not JSON (deposit × 저축은행)".into(),
                    }),
                    seen: 0,
                    kept: 0,
                    set_aside: 0,
                },
                shown: 0,
            }],
            ..ProcessingStats::default()
        };
        let (status, message) = completed_run_status(&stats);
        assert_eq!(status, "success");
        assert_eq!(
            message.as_deref(),
            Some("1 part(s) of the catalogue were not settled; their programmes were left as they were: fss_030300_deposit_* non_json_body: the body is not JSON (deposit × 저축은행)")
        );
    }

    #[tokio::test]
    async fn disappeared_program_closes_after_three_complete_runs_and_restores_on_return() {
        let pool = test_pool().await;
        let mut tx = pool.begin().await.unwrap();
        let source = format!("lifecycle_{}", Uuid::new_v4().simple());
        let future = Some(Utc::now() + Duration::days(30));
        let past = Some(Utc::now() - Duration::days(1));
        insert_run(&mut tx, &source, "success", 3).await;
        for id in ["a", "b", "c"] {
            upsert_program(
                &mut *tx,
                &source,
                &record(id),
                &normalized(id, future),
                "active",
                1,
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
        }
        // Operator and date-driven closures must survive every reconciliation.
        for (id, reason) in [("manual", "manual"), ("expired", "expired")] {
            upsert_program(
                &mut *tx,
                &source,
                &record(id),
                &normalized(id, past),
                "closed",
                1,
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
            sqlx::query("UPDATE programs SET is_active=false, program_status='closed', retirement_reason=$3, retired_at=now() WHERE source_type=$1 AND source_id=$2")
                .bind(&source).bind(id).bind(reason).execute(&mut *tx).await.unwrap();
        }

        // 2 of 3 is below the 80% completeness floor: nothing is counted.
        let run = insert_run(&mut tx, &source, "success", 2).await;
        let summary =
            reconcile_source_lifecycle_tx(&mut tx, &source, run, true, 2, &seen(&["a", "b"]), &[])
                .await
                .unwrap();
        assert_eq!(
            summary.skipped_reason,
            Some("fetched less than 80% of previous successful run")
        );
        assert_eq!(state(&mut tx, &source, "c").await.4, 0);

        // The source reported a total its pages never reached: the records
        // were upserted, but absences are not counted from such a fetch.
        let run = insert_run(&mut tx, &source, "success", 3).await;
        let summary = reconcile_source_lifecycle_tx(
            &mut tx,
            &source,
            run,
            false,
            3,
            &seen(&["a", "b", "d"]),
            &[],
        )
        .await
        .unwrap();
        assert_eq!(summary.skipped_reason, Some("provider total mismatch"));
        assert_eq!((summary.marked_missing, summary.closed), (0, 0));
        assert_eq!(state(&mut tx, &source, "c").await.4, 0);

        // Three complete runs without "c" (a new "d" keeps the total steady).
        for expected_missing in 1..=SOURCE_MISSING_RUNS_TO_CLOSE {
            let run = insert_run(&mut tx, &source, "success", 3).await;
            let summary = reconcile_source_lifecycle_tx(
                &mut tx,
                &source,
                run,
                true,
                3,
                &seen(&["a", "b", "d"]),
                &[],
            )
            .await
            .unwrap();
            assert_eq!(summary.skipped_reason, None);
            assert_eq!(summary.marked_missing, 1, "run {expected_missing}");
            let (active, status, reason, retired, missing) = state(&mut tx, &source, "c").await;
            assert_eq!(missing, expected_missing);
            if expected_missing < SOURCE_MISSING_RUNS_TO_CLOSE {
                assert_eq!(summary.closed, 0);
                assert!(active && status == "active" && reason.is_none() && !retired);
            } else {
                assert_eq!(summary.closed, 1);
                assert!(!active && retired);
                assert_eq!(status, "closed");
                assert_eq!(reason.as_deref(), Some("source_removed"));
                assert_eq!(
                    audit_status(&mut tx, run, "c").await,
                    "closed_source_removed"
                );
            }
            assert_eq!(state(&mut tx, &source, "a").await.4, 0);
        }

        // The source lists "c" again with an unchanged payload: reopen it, and
        // only it. Manual and expired closures are not the source's to undo.
        let run = insert_run(&mut tx, &source, "success", 5).await;
        let summary = reconcile_source_lifecycle_tx(
            &mut tx,
            &source,
            run,
            true,
            5,
            &seen(&["a", "b", "c", "manual", "expired"]),
            &[],
        )
        .await
        .unwrap();
        assert_eq!(
            (summary.restored, summary.closed, summary.marked_missing),
            (1, 0, 0)
        );
        let (active, status, reason, retired, missing) = state(&mut tx, &source, "c").await;
        assert!(active && !retired);
        assert_eq!((status.as_str(), reason, missing), ("active", None, 0));
        assert_eq!(audit_status(&mut tx, run, "c").await, "restored");
        for (id, reason) in [("manual", "manual"), ("expired", "expired")] {
            let held = state(&mut tx, &source, id).await;
            assert!(!held.0, "{id} must stay closed");
            assert_eq!(held.2.as_deref(), Some(reason));
        }

        // A source_removed closure whose own window has ended stays closed.
        sqlx::query("UPDATE programs SET is_active=false, program_status='closed', retirement_reason='source_removed', retired_at=now(), application_end_at=now()-interval '1 day' WHERE source_type=$1 AND source_id='b'")
            .bind(&source).execute(&mut *tx).await.unwrap();
        let run = insert_run(&mut tx, &source, "success", 5).await;
        let summary = reconcile_source_lifecycle_tx(
            &mut tx,
            &source,
            run,
            true,
            5,
            &seen(&["a", "b", "c", "manual", "expired"]),
            &[],
        )
        .await
        .unwrap();
        assert_eq!(summary.restored, 0);
        assert!(!state(&mut tx, &source, "b").await.0);
        tx.rollback().await.unwrap();
        pool.close().await;
    }

    #[tokio::test]
    async fn fresh_fetch_reopens_only_automatically_closed_programs() {
        let pool = test_pool().await;
        let mut tx = pool.begin().await.unwrap();
        let source = format!("lifecycle_{}", Uuid::new_v4().simple());
        let future = Some(Utc::now() + Duration::days(30));
        // (id, closure reason, new status, origin, expect active, expect reason)
        type RestoreCase<'a> = (
            &'a str,
            Option<&'a str>,
            &'a str,
            RecordOrigin,
            bool,
            Option<&'a str>,
        );
        let cases: [RestoreCase<'_>; 6] = [
            (
                "expired_reopened",
                Some("expired"),
                "active",
                RecordOrigin::FreshFetch,
                true,
                None,
            ),
            (
                "removed_reopened",
                Some("source_removed"),
                "upcoming",
                RecordOrigin::FreshFetch,
                true,
                None,
            ),
            (
                "expired_still_closed",
                Some("expired"),
                "closed",
                RecordOrigin::FreshFetch,
                false,
                Some("expired"),
            ),
            (
                "manual_hold",
                Some("manual"),
                "active",
                RecordOrigin::FreshFetch,
                false,
                Some("manual"),
            ),
            (
                "hidden_without_reason",
                None,
                "active",
                RecordOrigin::FreshFetch,
                false,
                None,
            ),
            (
                "replay_never_restores",
                Some("source_removed"),
                "active",
                RecordOrigin::StoredSnapshot,
                false,
                Some("source_removed"),
            ),
        ];
        for (id, reason, new_status, origin, expect_active, expect_reason) in cases {
            upsert_program(
                &mut *tx,
                &source,
                &record(id),
                &normalized(id, future),
                "active",
                1,
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
            sqlx::query("UPDATE programs SET is_active=false, program_status='closed', retirement_reason=$3, retired_at=CASE WHEN $3::text IS NULL THEN NULL ELSE now() END, source_missing_runs=2, source_missing_since=now() WHERE source_type=$1 AND source_id=$2")
                .bind(&source).bind(id).bind(reason).execute(&mut *tx).await.unwrap();
            upsert_program(
                &mut *tx,
                &source,
                &record(id),
                &normalized(id, future),
                new_status,
                2,
                origin,
            )
            .await
            .unwrap();
            let (active, status, got_reason, retired, missing) = state(&mut tx, &source, id).await;
            assert_eq!(active, expect_active, "{id}");
            assert_eq!(status, new_status, "{id}");
            assert_eq!(got_reason.as_deref(), expect_reason, "{id}");
            assert_eq!(retired, expect_reason.is_some(), "{id}");
            let fresh = origin == RecordOrigin::FreshFetch;
            assert_eq!(missing, if fresh { 0 } else { 2 }, "{id}");
        }
        tx.rollback().await.unwrap();
        pool.close().await;
    }

    /// A retained 온통청년 payload, trimmed to the fields the normalizer reads
    /// (shape copied from production snapshots; staff names removed).
    fn youth_payload(code: &str, aply_ymd: &str) -> serde_json::Value {
        json!({
            "plcyNo": "20231102005400200004", "plcyNm": "강원 고성군 청년 취업수당 지원",
            "plcySprtCn": "청년이 관내 업체 취업 시 매월 30만원씩 12개월간 지원(생애 1회 지원)",
            "sprvsnInstCdNm": "고성군 경제체육과", "lclsfNm": "일자리", "mclsfNm": "취업",
            "aplyPrdSeCd": code, "aplyYmd": aply_ymd, "bizPrdSeCd": "0056002",
            "bizPrdBgngYmd": "        ", "bizPrdEndYmd": "        ", "bizPrdEtcCn": "매년",
            "aplyUrlAddr": "", "refUrlAddr2": "",
            "refUrlAddr1": "https://gwgs.go.kr/prog/saeolGosi/GOSI/kor/sub04_030401/list.do",
            "sprtTrgtMinAge": "19", "sprtTrgtMaxAge": "39", "zipCd": "51820",
            "sprvsnInstPicNm": "-", "operInstPicNm": "-"
        })
    }

    async fn sync_youth(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        source: &str,
        source_id: &str,
        payload: serde_json::Value,
    ) {
        sync_as(tx, "youth_center", source, source_id, payload).await;
    }

    /// A fresh fetch of `payload` through the `normalizer` source's mapping,
    /// stored under the throwaway `source` type.
    async fn sync_as(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        normalizer: &str,
        source: &str,
        source_id: &str,
        payload: serde_json::Value,
    ) {
        let norm = normalize(normalizer, source_id, &payload, &HashSet::new());
        let record = RawRecord {
            source_id: source_id.into(),
            content_hash: crate::sources::content_hash(&payload),
            payload,
        };
        upsert_program(
            &mut **tx,
            source,
            &record,
            &norm,
            program_status_for(&norm),
            normalizer_version(normalizer),
            RecordOrigin::FreshFetch,
        )
        .await
        .unwrap();
    }

    async fn available(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        source: &str,
        source_id: &str,
    ) -> bool {
        sqlx::query_scalar(&format!(
            "SELECT {} FROM programs WHERE source_type=$1 AND source_id=$2",
            mazimi_core::currently_available_sql("", "now()")
        ))
        .bind(source)
        .bind(source_id)
        .fetch_one(&mut **tx)
        .await
        .unwrap()
    }

    /// 0057003 (마감) hides the intake and 0057002 (상시) shows it, on every
    /// sync and in both directions. Operator closures are never undone.
    #[tokio::test]
    async fn youth_center_intake_code_follows_the_source_and_respects_manual_holds() {
        let pool = test_pool().await;
        let mut tx = pool.begin().await.unwrap();
        let source = format!("lifecycle_{}", Uuid::new_v4().simple());
        let closed = || youth_payload("0057003", "");
        let open = || youth_payload("0057002", "");

        sync_youth(&mut tx, &source, "flip", closed()).await;
        let (active, status, reason, ..) = state(&mut tx, &source, "flip").await;
        assert_eq!((active, status.as_str(), reason), (true, "closed", None));
        assert!(!available(&mut tx, &source, "flip").await);
        sync_youth(&mut tx, &source, "flip", open()).await;
        assert_eq!(state(&mut tx, &source, "flip").await.1, "always_open");
        assert!(available(&mut tx, &source, "flip").await);
        sync_youth(&mut tx, &source, "flip", closed()).await;
        assert_eq!(state(&mut tx, &source, "flip").await.1, "closed");
        assert!(!available(&mut tx, &source, "flip").await);

        // 0057001 (특정기간): the period fields decide, as before.
        sync_youth(
            &mut tx,
            &source,
            "dated",
            youth_payload("0057001", "20260312 ~ 20260319"),
        )
        .await;
        assert_eq!(state(&mut tx, &source, "dated").await.1, "closed");

        // An operator closure stays closed even when the source says 상시.
        sync_youth(&mut tx, &source, "manual", closed()).await;
        sqlx::query("UPDATE programs SET is_active=false, retirement_reason='manual', retired_at=now() WHERE source_type=$1 AND source_id='manual'")
            .bind(&source).execute(&mut *tx).await.unwrap();
        sync_youth(&mut tx, &source, "manual", open()).await;
        let (active, _, reason, ..) = state(&mut tx, &source, "manual").await;
        assert!(!active);
        assert_eq!(reason.as_deref(), Some("manual"));
        assert!(!available(&mut tx, &source, "manual").await);

        // An automatic closure is the source's to undo, but 마감 keeps it shut.
        sync_youth(&mut tx, &source, "expired", open()).await;
        sqlx::query("UPDATE programs SET is_active=false, program_status='closed', retirement_reason='expired', retired_at=now() WHERE source_type=$1 AND source_id='expired'")
            .bind(&source).execute(&mut *tx).await.unwrap();
        sync_youth(&mut tx, &source, "expired", closed()).await;
        assert!(!state(&mut tx, &source, "expired").await.0);
        sync_youth(&mut tx, &source, "expired", open()).await;
        let (active, status, reason, ..) = state(&mut tx, &source, "expired").await;
        assert_eq!(
            (active, status.as_str(), reason),
            (true, "always_open", None)
        );

        // Relisted after a source_removed closure: 마감 stays closed (it has no
        // dates for the restore to check), 상시 comes back as always_open.
        for (id, payload) in [("removed_closed", closed()), ("removed_open", open())] {
            sync_youth(&mut tx, &source, id, payload).await;
            sqlx::query("UPDATE programs SET is_active=false, program_status='closed', retirement_reason='source_removed', retired_at=now() WHERE source_type=$1 AND source_id=$2")
                .bind(&source).bind(id).execute(&mut *tx).await.unwrap();
        }
        let all = [
            "flip",
            "dated",
            "manual",
            "expired",
            "removed_closed",
            "removed_open",
        ];
        insert_run(&mut tx, &source, "success", all.len() as i32).await;
        let run = insert_run(&mut tx, &source, "success", all.len() as i32).await;
        let summary =
            reconcile_source_lifecycle_tx(&mut tx, &source, run, true, all.len(), &seen(&all), &[])
                .await
                .unwrap();
        assert_eq!(summary.restored, 1);
        let (active, status, reason, ..) = state(&mut tx, &source, "removed_closed").await;
        assert_eq!(
            (active, status.as_str(), reason.as_deref()),
            (false, "closed", Some("source_removed"))
        );
        assert!(!available(&mut tx, &source, "removed_closed").await);
        let (active, status, reason, ..) = state(&mut tx, &source, "removed_open").await;
        assert_eq!(
            (active, status.as_str(), reason),
            (true, "always_open", None)
        );
        assert!(available(&mut tx, &source, "removed_open").await);
        tx.rollback().await.unwrap();
        pool.close().await;
    }

    /// An admin-approved AI window is what the row stores while the raw
    /// payload is unchanged, so the status follows it, not the parsed text.
    #[tokio::test]
    async fn approved_ai_window_decides_the_status_of_a_parsed_gov_window() {
        let pool = test_pool().await;
        let source_id = format!("ai-window-{}", Uuid::new_v4().simple());
        let payload = json!({"서비스ID": source_id, "서비스명": "청년 월세 지원", "신청기한": "2025.6.11. ~ 2025.6.24."});
        let record = RawRecord {
            source_id: source_id.clone(),
            content_hash: crate::sources::content_hash(&payload),
            payload: payload.clone(),
        };
        sqlx::query("INSERT INTO source_snapshots(id,source_name,source_id,content_hash,raw_payload,normalizer_version) VALUES($1,'gov_benefits',$2,$3,$4,0)")
            .bind(Uuid::new_v4()).bind(&source_id).bind(&record.content_hash).bind(&payload).execute(&pool).await.unwrap();
        let id: Uuid = sqlx::query_scalar("INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,normalizer_version,raw_payload) VALUES('benefit','gov_benefits',$1,'청년 월세 지원','active',true,0,$2) RETURNING id")
            .bind(&source_id).bind(&payload).fetch_one(&pool).await.unwrap();
        let cache: Uuid = sqlx::query_scalar("INSERT INTO program_ai_extraction_cache(program_id,source_type,source_hash,provider,model,prompt_version,schema_version,request_hash,source_text,status,response_json)
            VALUES($1,'test',repeat('a',64),'mock','m','p',1,repeat('b',64),'x','succeeded','{}') RETURNING id")
            .bind(id).fetch_one(&pool).await.unwrap();
        let candidate: Uuid = sqlx::query_scalar("INSERT INTO program_ai_extraction_candidates(cache_id,program_id,source_hash,provider,model,prompt_version,schema_version,fact_key,fact_type,value,evidence,confidence,status,reviewed_at,review_note)
            VALUES($1,$2,repeat('a',64),'mock','m','p',1,'window','application_window','{}','{}','HIGH','approved',now(),'test approval note') RETURNING id")
            .bind(cache).bind(id).fetch_one(&pool).await.unwrap();
        sqlx::query("INSERT INTO program_ai_field_overrides(program_id,field,timestamp_value,raw_payload_md5,candidate_id)
            VALUES($1,'application_end_at',now()+interval '30 days',(SELECT md5(raw_payload::text) FROM programs WHERE id=$1),$2)")
            .bind(id).bind(candidate).execute(&pool).await.unwrap();
        let run = Uuid::new_v4();
        sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,'gov_benefits','running',now(),'renormalization')")
            .bind(run).execute(&pool).await.unwrap();

        process_record(
            &pool,
            "gov_benefits",
            run,
            &record,
            &DedupCaches::default(),
            &HashSet::new(),
            RecordOrigin::StoredSnapshot,
        )
        .await
        .unwrap();
        let (status, end_in_future): (String, bool) = sqlx::query_as(
            "SELECT program_status, application_end_at > now() FROM programs WHERE id=$1",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((status.as_str(), end_in_future), ("active", true));

        sqlx::query("DELETE FROM ingestion_items WHERE run_id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id=$1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "DELETE FROM source_snapshots WHERE source_name='gov_benefits' AND source_id=$1",
        )
        .bind(&source_id)
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }

    /// A dated 신청기한 that has passed is closed by the daily expiry job,
    /// and the next round in the source reopens it. 상시 stays undated.
    #[tokio::test]
    async fn gov_benefits_stated_window_feeds_the_expiry_job() {
        let pool = test_pool().await;
        let mut tx = pool.begin().await.unwrap();
        let source = format!("lifecycle_{}", Uuid::new_v4().simple());
        let gov = |period: &str| {
            json!({
                "서비스ID": "fixture", "서비스명": "청년 월세 지원", "소관기관명": "서울특별시",
                "서비스분야": "주거·자립", "지원대상": "만 19~39세 무주택 청년",
                "신청기한": period, "상세조회URL": "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/fixture"
            })
        };
        sync_as(
            &mut tx,
            "gov_benefits",
            &source,
            "past",
            gov("2025.6.11.(수) 10:00 ~ 6. 24.(화)18:00"),
        )
        .await;
        sync_as(&mut tx, "gov_benefits", &source, "always", gov("상시신청")).await;
        let (active, status, ..) = state(&mut tx, &source, "past").await;
        assert_eq!((active, status.as_str()), (true, "closed"));
        assert!(!available(&mut tx, &source, "past").await);
        assert!(available(&mut tx, &source, "always").await);

        let _: i64 = sqlx::query_scalar("SELECT expire_all_programs()")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        let (active, status, reason, retired, _) = state(&mut tx, &source, "past").await;
        assert_eq!(
            (active, status.as_str(), reason.as_deref(), retired),
            (false, "closed", Some("expired"), true)
        );
        let (active, status, reason, ..) = state(&mut tx, &source, "always").await;
        assert_eq!((active, status.as_str(), reason), (true, "active", None));

        // The source announces the next round: the expiry is undone.
        sync_as(
            &mut tx,
            "gov_benefits",
            &source,
            "past",
            gov("2099. 5. 6. ~ 2099. 5. 19."),
        )
        .await;
        let (active, status, reason, ..) = state(&mut tx, &source, "past").await;
        assert_eq!((active, status.as_str(), reason), (true, "upcoming", None));
        tx.rollback().await.unwrap();
        pool.close().await;
    }

    /// A row whose period ended on 31 December is closed by the expiry job.
    /// The new year's period in the same row, with nothing else changed, opens
    /// it again through ingestion, and the stored intake follows. The old
    /// period is two years back, so that no day of the year finds it held as
    /// a business year.
    #[tokio::test]
    async fn a_new_years_period_reopens_a_row_closed_at_year_end() {
        use chrono::Datelike;
        let pool = test_pool().await;
        let year = mazimi_core::seoul_date(Utc::now()).year();
        let key = Uuid::new_v4().simple().to_string();
        let old = format!("{0}0801 ~ {0}1231", year - 2);
        let rounds = [
            ("open", format!("{year}0101 ~ {year}1231")),
            ("upcoming", format!("{0}0801 ~ {0}1231", year + 1)),
        ];
        let mut runs = vec![];
        for _ in 0..2 {
            runs.push(
                sqlx::query_scalar::<_, Uuid>(
                    "INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) \
                     VALUES(gen_random_uuid(),'youth_center','running',now(),'ingestion') RETURNING id",
                )
                .fetch_one(&pool)
                .await
                .unwrap(),
            );
        }
        let ingest = |run: Uuid, source_id: String, period: String| {
            let pool = pool.clone();
            async move {
                let payload = youth_payload("0057001", &period);
                let record = RawRecord {
                    source_id,
                    content_hash: crate::sources::content_hash(&payload),
                    payload,
                };
                process_record(
                    &pool,
                    "youth_center",
                    run,
                    &record,
                    &DedupCaches::default(),
                    &HashSet::new(),
                    RecordOrigin::FreshFetch,
                )
                .await
                .unwrap();
            }
        };
        // (id, is_active, retirement_reason, in current_programs, stored phase
        // now and on 2 January of the next year, stored opening day)
        type Row = (
            Uuid,
            bool,
            Option<String>,
            bool,
            Option<String>,
            Option<String>,
            Option<DateTime<Utc>>,
        );
        let row = |source_id: String| {
            let pool = pool.clone();
            async move {
                sqlx::query_as::<_, Row>(
                    "SELECT p.id, p.is_active, p.retirement_reason, \
                            EXISTS (SELECT 1 FROM current_programs c WHERE c.id = p.id), \
                            i.phases[width_bucket(now(), i.from_at)], \
                            i.phases[width_bucket(make_timestamptz($2,1,2,0,0,0,'Asia/Seoul'), i.from_at)], \
                            i.opens_at[width_bucket(now(), i.from_at)] \
                     FROM programs p LEFT JOIN program_intakes i ON i.program_id = p.id AND p.is_active \
                     WHERE p.source_type='youth_center' AND p.source_id=$1",
                )
                .bind(source_id)
                .bind(year + 1)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };

        for (phase, _) in &rounds {
            let id = format!("{phase}-{key}");
            ingest(runs[0], id.clone(), old.clone()).await;
            // As it was stored while the period ran.
            sqlx::query("UPDATE programs SET program_status='active' WHERE source_type='youth_center' AND source_id=$1")
                .bind(&id)
                .execute(&pool)
                .await
                .unwrap();
        }
        crate::intake::refresh(&pool, Utc::now()).await.unwrap();
        sqlx::query("SELECT expire_all_programs()")
            .execute(&pool)
            .await
            .unwrap();
        let mut closed = vec![];
        for (phase, _) in &rounds {
            closed.push(row(format!("{phase}-{key}")).await);
        }
        let mut reopened = vec![];
        for (phase, period) in &rounds {
            ingest(runs[1], format!("{phase}-{key}"), period.clone()).await;
        }
        crate::intake::refresh(&pool, Utc::now()).await.unwrap();
        for (phase, _) in &rounds {
            reopened.push(row(format!("{phase}-{key}")).await);
        }
        let ids: Vec<Uuid> = closed.iter().map(|row| row.0).collect();
        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(&ids)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM source_snapshots WHERE source_name='youth_center' AND source_id LIKE '%-' || $1")
            .bind(&key)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;

        for row in &closed {
            assert_eq!(
                (row.1, row.2.as_deref(), row.3),
                (false, Some("expired"), false),
                "{row:?}"
            );
        }
        for (row, before) in reopened.iter().zip(&closed) {
            assert_eq!(row.0, before.0, "the row and its bookmarks stay");
            assert_eq!(
                (row.1, row.2.as_deref(), row.3),
                (true, None, true),
                "{row:?}"
            );
        }
        assert_eq!(reopened[0].4.as_deref(), Some("open"));
        assert_eq!(reopened[1].4.as_deref(), Some("upcoming"));
        assert_eq!(reopened[1].5.as_deref(), Some("upcoming"));
        let first = NaiveDate::from_ymd_opt(year + 1, 8, 1).unwrap();
        assert_eq!(reopened[1].6, Some(kst_start_of_day(first)));
    }

    #[test]
    fn gov_benefits_windows_cover_whole_korean_days() {
        let raw = json!({"서비스명": "청년 지원", "신청기한": "2026. 3. 9.(월) 09:00 ~ 3. 23.(월) 18:00"});
        let norm = normalize("gov_benefits", "x", &raw, &HashSet::new());
        let day = |d| NaiveDate::from_ymd_opt(2026, 3, d).unwrap();
        assert_eq!(norm.application_start_at, Some(kst_start_of_day(day(9))));
        assert_eq!(norm.application_end_at, Some(kst_end_of_day(day(23))));
        let raw = json!({"서비스명": "청년 지원", "신청기한": "2026. 2. 6.까지"});
        let norm = normalize("gov_benefits", "x", &raw, &HashSet::new());
        assert_eq!(norm.application_start_at, None);
        assert_eq!(
            norm.application_end_at,
            Some(kst_end_of_day(NaiveDate::from_ymd_opt(2026, 2, 6).unwrap()))
        );
        for undated in [
            json!({"서비스명": "a", "신청기한": "상시신청"}),
            json!({"서비스명": "a"}),
            json!({"서비스명": "a", "신청기한": 3}),
        ] {
            let norm = normalize("gov_benefits", "x", &undated, &HashSet::new());
            assert_eq!(
                (norm.application_start_at, norm.application_end_at),
                (None, None)
            );
            assert_eq!(program_status_for(&norm), "active");
        }
    }

    #[test]
    fn youth_center_intake_codes_map_to_statuses() {
        let status = |code: &str, aply: &str| {
            let norm = normalize(
                "youth_center",
                "x",
                &youth_payload(code, aply),
                &HashSet::new(),
            );
            (norm.source_status, program_status_for(&norm))
        };
        assert_eq!(status("0057003", ""), (Some("closed"), "closed"));
        assert_eq!(status("0057002", ""), (Some("always_open"), "always_open"));
        // Dates decide for 특정기간, a blank code and an unknown code.
        assert_eq!(status("0057001", "20260312 ~ 20260319"), (None, "closed"));
        assert_eq!(status("", "20260312 ~ 20991231"), (None, "active"));
        assert_eq!(status("0057009", ""), (None, "active"));
        // A missing field behaves like a blank code.
        let mut raw = youth_payload("", "");
        raw.as_object_mut().unwrap().remove("aplyPrdSeCd");
        assert_eq!(
            normalize("youth_center", "x", &raw, &HashSet::new()).source_status,
            None
        );
    }

    #[tokio::test]
    async fn stale_running_runs_are_failed_after_one_hour() {
        let pool = test_pool().await;
        let mut tx = pool.begin().await.unwrap();
        let source = format!("lifecycle_{}", Uuid::new_v4().simple());
        let stale = Uuid::new_v4();
        let recent = Uuid::new_v4();
        for (id, age) in [(stale, "2 hours"), (recent, "10 minutes")] {
            sqlx::query(&format!(
                "INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) \
                 VALUES($1,$2,'running',now()-interval '{age}','ingestion')"
            ))
            .bind(id)
            .bind(&source)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        assert!(fail_stale_ingestion_runs(&mut *tx).await.unwrap() >= 1);
        let rows: Vec<(Uuid, String, bool)> = sqlx::query_as(
            "SELECT id,status,finished_at IS NOT NULL FROM ingestion_runs WHERE source_name=$1",
        )
        .bind(&source)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        assert!(rows.contains(&(stale, "failed".into(), true)));
        assert!(rows.contains(&(recent, "running".into(), false)));
        tx.rollback().await.unwrap();
        pool.close().await;
    }

    /// Review M5: only a 보조금24 row users can see (the `current_programs`
    /// filters) may retire the 복지로 copy of the same service.
    #[tokio::test]
    async fn duplicate_cache_holds_only_visible_gov_rows() {
        let pool = test_pool().await;
        let marker = format!("중복검증{}", &Uuid::new_v4().simple().to_string()[..8]);
        let mut ids = Vec::new();
        for (tag, status, deadline_days) in [
            ("open", "active", 10),
            ("closed", "closed", 10),
            ("review", "review_required", 10),
            ("expired", "active", -1),
        ] {
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO programs(program_type,source_type,source_id,title,provider_name,\
                 program_status,regions,deadline_at,is_active) \
                 VALUES('benefit','gov_benefits',$1,$2,'보건복지부',$3,ARRAY['busan'],\
                 now() + make_interval(days => $4),true) RETURNING id",
            )
            .bind(format!("{marker}-{tag}"))
            .bind(format!("{marker} 지원"))
            .bind(status)
            .bind(deadline_days)
            .fetch_one(&pool)
            .await
            .unwrap();
            ids.push(id);
        }
        let cache = load_gov_benefits_cache(&pool).await.unwrap();
        let cached: Vec<Uuid> = cache
            .iter()
            .filter(|e| ids.contains(&e.id))
            .map(|e| e.id)
            .collect();
        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(&ids)
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(cached, vec![ids[0]], "only the open row");
        let regions = vec!["busan".to_string()];
        assert_eq!(
            find_gov_benefits_duplicate(&format!("{marker} 지원"), "보건복지부", &regions, &cache)
                .map(|e| e.id),
            Some(ids[0])
        );
        pool.close().await;
    }

    async fn rule_versions(
        pool: &PgPool,
        id: Uuid,
    ) -> Vec<(i32, Option<String>, serde_json::Value)> {
        sqlx::query_as(
            "SELECT version, created_by, rule_json FROM eligibility_rules \
             WHERE program_id=$1 ORDER BY version",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .unwrap()
    }

    /// Source-code conditions get their own rule version, are not rewritten
    /// when unchanged, sit beside another author's conditions, and withdraw
    /// cleanly when the source drops them.
    #[tokio::test]
    async fn source_code_rules_version_only_their_own_conditions() {
        let pool = test_pool().await;
        let insert_program = |tag: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, Uuid>(
                    "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active) \
                     VALUES('employment','youth_center',$1,'코드 규칙','active',true) RETURNING id",
                )
                .bind(format!("{tag}-{}", Uuid::new_v4().simple()))
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        let unemployed = crate::eligibility_codes::youth_rule_conditions(
            &crate::eligibility_codes::youth_conditions(&json!({"jobCd": "0013003"})),
            &["미취업 청년"],
        );
        assert_eq!(unemployed.len(), 1);

        // Alone: one version, idempotent, deleted on withdrawal.
        let alone = insert_program("source-rule-alone").await;
        sync_source_rule(&pool, alone, &unemployed).await.unwrap();
        sync_source_rule(&pool, alone, &unemployed).await.unwrap();
        let versions = rule_versions(&pool, alone).await;
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].1.as_deref(), Some(SOURCE_RULE_AUTHOR));
        assert_eq!(versions[0].2, json!({"all": unemployed}));
        sync_source_rule(&pool, alone, &[]).await.unwrap();
        assert!(rule_versions(&pool, alone).await.is_empty());

        // Beside a reviewed condition: appended, then withdrawn, never lost.
        let reviewed = json!({"field": "age", "op": "gte", "value": 19});
        let shared = insert_program("source-rule-shared").await;
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json,hard_filter_json,version,created_by) \
             VALUES($1,$2,$2,1,'admin')",
        )
        .bind(shared)
        .bind(json!({"all": [reviewed.clone()]}))
        .execute(&pool)
        .await
        .unwrap();
        sync_source_rule(&pool, shared, &unemployed).await.unwrap();
        let versions = rule_versions(&pool, shared).await;
        assert_eq!(versions.len(), 2);
        assert_eq!(
            versions[1].2,
            json!({"all": [reviewed.clone(), unemployed[0].clone()]})
        );
        sync_source_rule(&pool, shared, &[]).await.unwrap();
        let versions = rule_versions(&pool, shared).await;
        assert_eq!(versions.len(), 3);
        assert_eq!(versions[2].2, json!({"all": [reviewed]}));

        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(vec![alone, shared])
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    #[tokio::test]
    async fn current_replay_filters_before_the_limit_and_leaves_history_alone() {
        let pool = test_pool().await;
        let mut tx = pool.begin().await.unwrap();
        let source = format!("replay_{}", Uuid::new_v4().simple());
        for id in [
            "closed", "expired", "future", "hidden", "latest", "missing", "open",
        ] {
            sqlx::query("INSERT INTO source_snapshots(source_name,source_id,content_hash,raw_payload,normalizer_version,fetched_at)
                VALUES($1,$2,'sha','{}',CASE WHEN $2='latest' THEN 2 ELSE 1 END,'2000-01-01')")
                .bind(&source).bind(id).execute(&mut *tx).await.unwrap();
            if id != "missing" {
                sqlx::query("INSERT INTO programs(source_type,source_id,program_type,title,program_status,is_active,application_start_at,deadline_at)
                    VALUES ($1,$2,'scholarship','장학금',CASE WHEN $2='closed' THEN 'closed' ELSE 'open' END,$2<>'hidden',
                    CASE WHEN $2='future' THEN now()+interval '1 day' END,
                    CASE WHEN $2='expired' THEN now()-interval '1 day' END)")
                    .bind(&source).bind(id).execute(&mut *tx).await.unwrap();
            }
        }
        for (current_only, limit, expected) in [
            (false, 1_i64, vec!["closed"]),
            (true, 1, vec!["open"]),
            (true, 20, vec!["open"]),
        ] {
            let rows: Vec<String> = sqlx::query_scalar(&stale_snapshots_sql(current_only))
                .bind(&source)
                .bind(2)
                .bind(limit)
                .bind(None::<Vec<Uuid>>)
                .fetch_all(&mut *tx)
                .await
                .unwrap();
            assert_eq!(rows, expected);
        }
        tx.rollback().await.unwrap();
    }

    /// A stored-snapshot replay of a v4 local_welfare row writes its districts.
    #[tokio::test]
    async fn stored_local_welfare_replay_writes_its_districts() {
        let pool = test_pool().await;
        let tag = Uuid::new_v4().simple().to_string();
        let run = Uuid::new_v4();
        sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,'local_welfare','running',now(),'renormalization')")
            .bind(run).execute(&pool).await.unwrap();
        let record = |id: &str, sgg: &str| {
            let payload = json!({
                "servId": id, "servNm": format!("밀양 청년 {tag} 지원"),
                "ctpvNm": "경상남도", "sggNm": sgg, "lifeNmArray": "청년",
            });
            RawRecord {
                source_id: format!("local_welfare_{id}"),
                content_hash: crate::sources::content_hash(&payload),
                payload,
            }
        };
        let district = record(&format!("lw-d-{tag}"), "밀양시");
        let sido = record(&format!("lw-s-{tag}"), "");
        let ids = vec![district.source_id.clone(), sido.source_id.clone()];
        for r in [&district, &sido] {
            process_record(
                &pool,
                "local_welfare",
                run,
                r,
                &DedupCaches::default(),
                &HashSet::new(),
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
        }
        // The rows as v4 stored them: no districts.
        sqlx::query("UPDATE programs SET region_districts=NULL, normalizer_version=4 WHERE source_type='local_welfare' AND source_id=ANY($1)")
            .bind(&ids).execute(&pool).await.unwrap();
        sqlx::query("UPDATE source_snapshots SET normalizer_version=4 WHERE source_name='local_welfare' AND source_id=ANY($1)")
            .bind(&ids).execute(&pool).await.unwrap();

        for r in [&district, &sido] {
            let outcome = process_record(
                &pool,
                "local_welfare",
                run,
                r,
                &DedupCaches::default(),
                &HashSet::new(),
                RecordOrigin::StoredSnapshot,
            )
            .await
            .unwrap();
            assert_eq!(outcome, ProcessOutcome::Renormalized);
        }
        let row = |id: String| {
            let pool = pool.clone();
            async move {
                sqlx::query_as::<_, (Vec<String>, Option<Vec<String>>, i32, i32)>(
                    "SELECT p.regions, p.region_districts, p.normalizer_version, s.normalizer_version \
                     FROM programs p JOIN source_snapshots s \
                       ON s.source_name=p.source_type AND s.source_id=p.source_id \
                     WHERE p.source_type='local_welfare' AND p.source_id=$1",
                )
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        let version = normalizer_version("local_welfare");
        assert_eq!(
            row(district.source_id.clone()).await,
            (
                vec!["gyeongnam".into()],
                Some(vec!["48270".into()]),
                version,
                version
            )
        );
        assert_eq!(
            row(sido.source_id.clone()).await,
            (vec!["gyeongnam".into()], Some(vec![]), version, version)
        );

        sqlx::query("DELETE FROM ingestion_items WHERE run_id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE source_type='local_welfare' AND source_id=ANY($1)")
            .bind(&ids)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "DELETE FROM source_snapshots WHERE source_name='local_welfare' AND source_id=ANY($1)",
        )
        .bind(&ids)
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }

    /// A 복지로 copy of an active 보조금24 service under the same ministry is
    /// retired as a duplicate, and returns once the 보조금24 row is gone.
    #[tokio::test]
    async fn welfare_copy_of_a_gov_benefits_service_is_retired_and_restored() {
        let pool = test_pool().await;
        let tag = Uuid::new_v4().simple().to_string();
        let gov_id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,provider_name,regions,program_status,is_active) \
             VALUES('housing','gov_benefits',$1,$2,'국토교통부','{}','active',true) RETURNING id",
        )
        .bind(format!("dup-gov-{tag}"))
        .bind(format!("청년월세 {tag} 지원"))
        .fetch_one(&pool)
        .await
        .unwrap();
        let run = Uuid::new_v4();
        sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,'national_welfare','running',now(),'ingestion')")
            .bind(run).execute(&pool).await.unwrap();
        let source_id = format!("dup-nw-{tag}");
        let record = |summary: &str| {
            let payload = json!({
                "servId": source_id, "servNm": format!("청년월세 {tag} 지원사업"),
                "jurMnofNm": "국토교통부", "servDgst": summary,
                "servDtlLink": "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000001",
            });
            RawRecord {
                source_id: source_id.clone(),
                content_hash: crate::sources::content_hash(&payload),
                payload,
            }
        };
        let state = || async {
            sqlx::query_as::<_, (bool, Option<String>, Option<String>)>(
                "SELECT is_active, retirement_reason, normalized_payload->>'duplicate_of' \
                 FROM programs WHERE source_type='national_welfare' AND source_id=$1",
            )
            .bind(&source_id)
            .fetch_one(&pool)
            .await
            .unwrap()
        };

        process_record(
            &pool,
            "national_welfare",
            run,
            &record("v1"),
            &DedupCaches::default(),
            &HashSet::new(),
            RecordOrigin::FreshFetch,
        )
        .await
        .unwrap();
        assert_eq!(state().await, (true, None, None));

        let caches = load_dedup_caches(&pool, "national_welfare").await;
        process_record(
            &pool,
            "national_welfare",
            run,
            &record("v2"),
            &caches,
            &HashSet::new(),
            RecordOrigin::FreshFetch,
        )
        .await
        .unwrap();
        assert_eq!(
            state().await,
            (false, Some("duplicate".into()), Some(gov_id.to_string()))
        );

        // For high-school pupils "from 19" (현장실습 지원금, B55252900218): an
        // 18-year-old can see only the copy, so it comes back. An age that
        // admits them, or a group of adults, retires it again.
        for (min_age, group, active) in [
            (19, "high_school_student", true),
            (16, "high_school_student", false),
            (19, "high_school_student", true),
            (19, "university_student", false),
        ] {
            sqlx::query("UPDATE programs SET min_age=$2, target_groups=ARRAY[$3] WHERE id=$1")
                .bind(gov_id)
                .bind(min_age)
                .bind(group)
                .execute(&pool)
                .await
                .unwrap();
            let caches = load_dedup_caches(&pool, "national_welfare").await;
            process_record(
                &pool,
                "national_welfare",
                run,
                &record("v2"),
                &caches,
                &HashSet::new(),
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
            assert_eq!(state().await.0, active, "{group} from {min_age}");
        }

        sqlx::query("UPDATE programs SET is_active=false WHERE id=$1")
            .bind(gov_id)
            .execute(&pool)
            .await
            .unwrap();
        let caches = load_dedup_caches(&pool, "national_welfare").await;
        process_record(
            &pool,
            "national_welfare",
            run,
            &record("v3"),
            &caches,
            &HashSet::new(),
            RecordOrigin::FreshFetch,
        )
        .await
        .unwrap();
        assert_eq!(state().await, (true, None, None));

        sqlx::query("DELETE FROM ingestion_items WHERE run_id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE source_id = ANY($1)")
            .bind(vec![format!("dup-gov-{tag}"), source_id.clone()])
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "DELETE FROM source_snapshots WHERE source_name='national_welfare' AND source_id=$1",
        )
        .bind(&source_id)
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }

    // ── Duplicate lifecycle: the duplicate state is re-derived on every run ──

    /// One 복지로 record plus the 온통청년/보조금24 rows it may duplicate,
    /// tagged so other tests' rows never match.
    struct DupFixture {
        pool: PgPool,
        tag: String,
        run: Uuid,
        source: &'static str,
        source_id: String,
        targets: Vec<Uuid>,
    }

    type DupState = Option<(bool, Option<String>, Option<String>)>;

    const LIVE: DupState = Some((true, None, None));

    fn retired_as(target: Uuid) -> DupState {
        Some((false, Some("duplicate".into()), Some(target.to_string())))
    }

    impl DupFixture {
        async fn new(source: &'static str) -> Self {
            let pool = test_pool().await;
            // Letters only: a title key drops 4-digit years.
            let tag: String = Uuid::new_v4()
                .simple()
                .to_string()
                .chars()
                .filter(|c| c.is_ascii_alphabetic())
                .take(8)
                .collect();
            let run = Uuid::new_v4();
            sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,$2,'running',now(),'renormalization')")
                .bind(run).bind(source).execute(&pool).await.unwrap();
            Self {
                pool,
                tag,
                run,
                source,
                source_id: format!("{source}_dup_{}", Uuid::new_v4().simple()),
                targets: Vec::new(),
            }
        }

        fn title(&self) -> String {
            format!("청년{}자립지원", self.tag)
        }

        /// The same national programme on 온통청년: same title, the
        /// record's ministry as 주관기관, nationwide.
        async fn youth_target(&mut self) -> Uuid {
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO programs(program_type,source_type,source_id,title,provider_name,official_url,regions,program_status,is_active) \
                 VALUES('welfare','youth_center',$1,$2,'보건복지부','https://www.youthcenter.go.kr/','{}','always_open',true) RETURNING id",
            )
            .bind(format!("dup-yc-{}", Uuid::new_v4().simple()))
            .bind(self.title())
            .fetch_one(&self.pool)
            .await
            .unwrap();
            self.targets.push(id);
            id
        }

        /// The same service under the same jurisdiction: the ministry for
        /// national_welfare, 시도 for a 시도-wide local_welfare record.
        async fn gov_target(&mut self) -> Uuid {
            let (provider, regions): (&str, &[&str]) = match self.source {
                "local_welfare" => ("서울특별시", &["seoul"]),
                _ => ("보건복지부", &[]),
            };
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO programs(program_type,source_type,source_id,title,provider_name,regions,program_status,is_active) \
                 VALUES('welfare','gov_benefits',$1,$2,$3,$4,'active',true) RETURNING id",
            )
            .bind(format!("dup-gov-{}", Uuid::new_v4().simple()))
            .bind(format!("{} 사업", self.title()))
            .bind(provider)
            .bind(regions)
            .fetch_one(&self.pool)
            .await
            .unwrap();
            self.targets.push(id);
            id
        }

        fn record(&self, summary: &str) -> RawRecord {
            let payload = match self.source {
                "local_welfare" => json!({
                    "servId": self.source_id, "servNm": self.title(), "ctpvNm": "서울특별시",
                    "sggNm": "", "servDgst": summary, "lifeNmArray": "청년",
                }),
                _ => json!({
                    "servId": self.source_id, "servNm": self.title(),
                    "jurMnofNm": "보건복지부", "servDgst": summary,
                    "servDtlLink": "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000002",
                }),
            };
            RawRecord {
                source_id: self.source_id.clone(),
                content_hash: crate::sources::content_hash(&payload),
                payload,
            }
        }

        /// One record of a scheduled run, with that run's caches.
        async fn sync(&self, summary: &str) {
            let caches = load_dedup_caches(&self.pool, self.source).await;
            self.sync_with(summary, &caches).await;
        }

        async fn sync_with(&self, summary: &str, caches: &DedupCaches) {
            process_record(
                &self.pool,
                self.source,
                self.run,
                &self.record(summary),
                caches,
                &HashSet::new(),
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
        }

        /// (is_active, retirement_reason, duplicate_of); None: no row.
        async fn state(&self) -> DupState {
            sqlx::query_as(
                "SELECT is_active, retirement_reason, normalized_payload->>'duplicate_of' \
                 FROM programs WHERE source_type=$1 AND source_id=$2",
            )
            .bind(self.source)
            .bind(&self.source_id)
            .fetch_optional(&self.pool)
            .await
            .unwrap()
        }

        /// Runs `sql` against this record's row ($1 source, $2 source_id).
        async fn update_row(&self, sql: &str) {
            sqlx::query(sql)
                .bind(self.source)
                .bind(&self.source_id)
                .execute(&self.pool)
                .await
                .unwrap();
        }

        async fn set_target_status(&self, target: Uuid, status: &str) {
            sqlx::query("UPDATE programs SET program_status=$2 WHERE id=$1")
                .bind(target)
                .bind(status)
                .execute(&self.pool)
                .await
                .unwrap();
        }

        async fn row_text(&self, id: Uuid, column: &str) -> Option<String> {
            sqlx::query_scalar(&format!("SELECT {column}::text FROM programs WHERE id=$1"))
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .unwrap()
        }

        async fn own_id(&self) -> Uuid {
            sqlx::query_scalar("SELECT id FROM programs WHERE source_type=$1 AND source_id=$2")
                .bind(self.source)
                .bind(&self.source_id)
                .fetch_one(&self.pool)
                .await
                .unwrap()
        }

        async fn cleanup(self) {
            let pool = &self.pool;
            sqlx::query("DELETE FROM ingestion_items WHERE run_id=$1")
                .bind(self.run)
                .execute(pool)
                .await
                .unwrap();
            sqlx::query("DELETE FROM ingestion_runs WHERE id=$1")
                .bind(self.run)
                .execute(pool)
                .await
                .unwrap();
            sqlx::query(
                "DELETE FROM programs WHERE (source_type=$1 AND source_id=$2) OR id=ANY($3)",
            )
            .bind(self.source)
            .bind(&self.source_id)
            .bind(&self.targets)
            .execute(pool)
            .await
            .unwrap();
            sqlx::query("DELETE FROM source_snapshots WHERE source_name=$1 AND source_id=$2")
                .bind(self.source)
                .bind(&self.source_id)
                .execute(pool)
                .await
                .unwrap();
            pool.close().await;
        }
    }

    /// 온통청년 ↔ 보조금24 by 서비스ID: the copy `canonical::preferred` keeps stays
    /// listed, the other is retired behind it and its users' bookmarks,
    /// alerts and states follow it, merged where a user had both. An
    /// unchanged or changed re-fetch keeps the loser retired; it returns only
    /// when the pair breaks. A record citing the service for another region
    /// scope stays its own row.
    #[tokio::test]
    #[ignore = "service-pair merge off; see TITLE/SERVICE flags"]
    async fn a_youth_center_copy_of_a_gov24_service_is_retired_and_its_users_follow() {
        let pool = test_pool().await;
        let run = Uuid::new_v4();
        sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,'youth_center','running',now(),'renormalization')")
            .bind(run).execute(&pool).await.unwrap();
        let service = format!("SVC{}", &Uuid::new_v4().simple().to_string()[..12]);
        let youth_id = format!("yc_gov24_{}", Uuid::new_v4().simple());
        let other_id = format!("yc_gov24_other_{}", Uuid::new_v4().simple());
        let mut payload = youth_payload("0057002", "");
        payload["plcyNo"] = json!(youth_id);
        payload["plcyNm"] = json!("고성군 청년 취업수당");
        payload["aplyUrlAddr"] = json!(format!(
            "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{service}?Mcode=1"
        ));
        let norm = normalize("youth_center", &youth_id, &payload, &HashSet::new());
        // The 보조금24 row of that service: another title, same regions,
        // closed for now; rule conditions and a verified application link.
        let gov: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,provider_name,regions,program_status,is_active) \
             VALUES('policy','gov_benefits',$1,'고성군 청년 취업 장려금','강원특별자치도 고성군',$2,'closed',true) RETURNING id",
        )
        .bind(&service)
        .bind(&norm.regions)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json) VALUES($1,'{\"all\":[]}')",
        )
        .bind(gov)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO program_apply_link_scans(program_id,outcome,input_hash) VALUES($1,'verified',repeat('a',64))")
            .bind(gov).execute(&pool).await.unwrap();
        let record = |source_id: &str, payload: &serde_json::Value| RawRecord {
            source_id: source_id.to_owned(),
            content_hash: crate::sources::content_hash(payload),
            payload: payload.clone(),
        };
        let sync = |record: RawRecord| {
            let pool = pool.clone();
            async move {
                let caches = load_dedup_caches(&pool, "youth_center").await;
                assert!(
                    caches.recheck,
                    "a loaded service cache re-checks every record"
                );
                process_record(
                    &pool,
                    "youth_center",
                    run,
                    &record,
                    &caches,
                    &HashSet::new(),
                    RecordOrigin::FreshFetch,
                )
                .await
                .unwrap();
            }
        };
        let state = |source_id: String| {
            let pool = pool.clone();
            async move {
                sqlx::query_as::<_, (bool, Option<String>, Option<String>)>(
                    "SELECT is_active, retirement_reason, normalized_payload->>'duplicate_of' \
                     FROM programs WHERE source_type='youth_center' AND source_id=$1",
                )
                .bind(source_id)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        // While the 보조금24 row is closed, the 온통청년 row is listed and saved.
        sync(record(&youth_id, &payload)).await;
        assert_eq!(state(youth_id.clone()).await, (true, None, None));
        let youth: Uuid = sqlx::query_scalar(
            "SELECT id FROM programs WHERE source_type='youth_center' AND source_id=$1",
        )
        .bind(&youth_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        let mut users = Vec::new();
        for _ in 0..2 {
            let id: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
                .fetch_one(&pool)
                .await
                .unwrap();
            users.push(id);
        }
        let (both, only) = (users[0], users[1]);
        // `both` saved both copies: an older bookmark, a disabled alert and an
        // older state on the 보조금24 row, newer ones on the 온통청년 row.
        for (program, age) in [(gov, "2 days"), (youth, "1 hour")] {
            sqlx::query(&format!("INSERT INTO user_bookmarks(user_id,program_id,created_at) VALUES($1,$2,now()-interval '{age}')"))
                .bind(both).bind(program).execute(&pool).await.unwrap();
            sqlx::query("INSERT INTO alert_deliveries(user_id,program_id,alert_type,alert_date) VALUES($1,$2,'d3','2026-12-01')")
                .bind(both).bind(program).execute(&pool).await.unwrap();
        }
        sqlx::query("INSERT INTO alert_subscriptions(user_id,program_id,enabled,updated_at) VALUES($1,$2,false,now()-interval '2 days'),($1,$3,true,now())")
            .bind(both).bind(gov).bind(youth).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO user_program_states(user_id,program_id,state,updated_at) VALUES($1,$2,'interested',now()-interval '2 days'),($1,$3,'applied',now())")
            .bind(both).bind(gov).bind(youth).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(only)
            .bind(youth)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO alert_subscriptions(user_id,program_id) VALUES($1,$2)")
            .bind(only)
            .bind(youth)
            .execute(&pool)
            .await
            .unwrap();

        // The 보조금24 row opens: it has the rule conditions and the link, so
        // it is kept and the 온통청년 copy goes behind it.
        sqlx::query("UPDATE programs SET program_status='active' WHERE id=$1")
            .bind(gov)
            .execute(&pool)
            .await
            .unwrap();
        sync(record(&youth_id, &payload)).await;
        let retired = (false, Some("duplicate".into()), Some(gov.to_string()));
        assert_eq!(state(youth_id.clone()).await, retired);
        let count = |sql: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, i64>(sql)
                    .bind(youth)
                    .bind(gov)
                    .bind(both)
                    .bind(only)
                    .fetch_one(&pool)
                    .await
                    .unwrap()
            }
        };
        let on_loser = "SELECT (SELECT count(*) FROM user_bookmarks WHERE program_id=$1) \
             + (SELECT count(*) FROM alert_subscriptions WHERE program_id=$1) \
             + (SELECT count(*) FROM alert_deliveries WHERE program_id=$1) \
             + (SELECT count(*) FROM user_program_states WHERE program_id=$1) \
             + 0*(SELECT count(*) FROM users WHERE id IN ($2,$3,$4))";
        assert_eq!(
            count(on_loser).await,
            0,
            "nothing stays on the retired copy"
        );
        assert_eq!(
            count("SELECT count(*) FROM user_bookmarks WHERE program_id=$2 AND user_id IN ($3,$4) AND $1 IS NOT NULL").await,
            2,
            "one bookmark per user on the kept row"
        );
        assert_eq!(
            count("SELECT count(*) FROM alert_deliveries WHERE program_id=$2 AND user_id=$3 AND $1 IS NOT NULL AND $4 IS NOT NULL").await,
            1,
            "an alert already made for the day is not made twice"
        );
        let (enabled, state_after): (bool, String) = sqlx::query_as(
            "SELECT a.enabled, s.state FROM alert_subscriptions a \
             JOIN user_program_states s ON s.user_id=a.user_id AND s.program_id=a.program_id \
             WHERE a.user_id=$1 AND a.program_id=$2",
        )
        .bind(both)
        .bind(gov)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(enabled, "an alert either copy had on stays on");
        assert_eq!(state_after, "applied", "the newer state is kept");
        let archived: Vec<(String, serde_json::Value)> = sqlx::query_as(
            "SELECT table_name, row_data FROM program_merge_archive WHERE user_id=$1 AND loser_program_id=$2 ORDER BY table_name",
        )
        .bind(both)
        .bind(youth)
        .fetch_all(&pool)
        .await
        .unwrap();
        let tables: Vec<&str> = archived.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(
            tables,
            [
                "alert_deliveries",
                "alert_subscriptions",
                // Captured by the state trigger for each copy.
                "application_program_snapshots",
                "user_bookmarks",
                "user_program_states"
            ],
            "every collision keeps the other row in the archive"
        );
        assert!(archived
            .iter()
            .any(|(t, row)| t == "user_program_states" && row["state"] == "interested"));
        assert_eq!(
            count("SELECT count(*) FROM alert_subscriptions WHERE program_id=$2 AND user_id=$4 AND $1 IS NOT NULL AND $3 IS NOT NULL").await,
            1,
            "a user with only the retired copy keeps the alert"
        );

        // Re-ingestion, unchanged and changed: the loser stays retired.
        sync(record(&youth_id, &payload)).await;
        assert_eq!(state(youth_id.clone()).await, retired);
        let mut changed = payload.clone();
        changed["plcySprtCn"] = json!("지원 내용이 바뀐 공고");
        sync(record(&youth_id, &changed)).await;
        assert_eq!(
            state(youth_id.clone()).await,
            retired,
            "a re-upsert never reactivates it"
        );

        // The same service cited by a record of another region scope: kept.
        let mut other = payload.clone();
        other["plcyNo"] = json!(other_id);
        other["plcyNm"] = json!("서울 청년 취업수당");
        other["zipCd"] = json!("04524");
        sync(record(&other_id, &other)).await;
        assert_eq!(state(other_id.clone()).await, (true, None, None));

        // The pair breaks (the 보조금24 row closes): the 온통청년 row returns.
        sqlx::query("UPDATE programs SET program_status='closed' WHERE id=$1")
            .bind(gov)
            .execute(&pool)
            .await
            .unwrap();
        sync(record(&youth_id, &changed)).await;
        assert_eq!(state(youth_id.clone()).await, (true, None, None));

        sqlx::query("DELETE FROM users WHERE id = ANY($1)")
            .bind(&users)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_items WHERE run_id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id=$1 OR (source_type='youth_center' AND source_id = ANY($2))")
            .bind(gov)
            .bind(vec![youth_id.clone(), other_id.clone()])
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "DELETE FROM source_snapshots WHERE source_name='youth_center' AND source_id = ANY($1)",
        )
        .bind(vec![youth_id, other_id])
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }

    /// A chain W → Y → G: a 복지로 row retired behind the 온통청년 row follows
    /// it behind the 보조금24 row when Y loses, and a later 복지로 run that
    /// matches Y retires its record behind G, never behind the hidden Y.
    #[tokio::test]
    #[ignore = "service-pair merge off; see TITLE/SERVICE flags"]
    async fn a_welfare_copy_behind_a_retired_youth_row_ends_at_the_final_winner() {
        let pool = test_pool().await;
        let run = Uuid::new_v4();
        sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,'youth_center','running',now(),'renormalization')")
            .bind(run).execute(&pool).await.unwrap();
        let service = format!("SVC{}", &Uuid::new_v4().simple().to_string()[..12]);
        let youth_id = format!("yc_chain_{}", Uuid::new_v4().simple());
        let mut payload = youth_payload("0057002", "");
        payload["plcyNo"] = json!(youth_id);
        payload["plcyNm"] = json!("고성군 청년 취업수당");
        payload["aplyUrlAddr"] = json!(format!(
            "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{service}"
        ));
        let norm = normalize("youth_center", &youth_id, &payload, &HashSet::new());
        let gov: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,provider_name,regions,program_status,is_active) \
             VALUES('policy','gov_benefits',$1,'고성군 청년 취업 장려금','강원특별자치도 고성군',$2,'closed',true) RETURNING id",
        )
        .bind(&service)
        .bind(&norm.regions)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json) VALUES($1,'{\"all\":[]}')",
        )
        .bind(gov)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO program_apply_link_scans(program_id,outcome,input_hash) VALUES($1,'verified',repeat('c',64))")
            .bind(gov).execute(&pool).await.unwrap();
        let record = RawRecord {
            source_id: youth_id.clone(),
            content_hash: crate::sources::content_hash(&payload),
            payload: payload.clone(),
        };
        let sync = || {
            let pool = pool.clone();
            let record = record.clone();
            async move {
                let caches = load_dedup_caches(&pool, "youth_center").await;
                process_record(
                    &pool,
                    "youth_center",
                    run,
                    &record,
                    &caches,
                    &HashSet::new(),
                    RecordOrigin::FreshFetch,
                )
                .await
                .unwrap();
            }
        };
        sync().await;
        let youth: Uuid = sqlx::query_scalar(
            "SELECT id FROM programs WHERE source_type='youth_center' AND source_id=$1 AND is_active",
        )
        .bind(&youth_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        // W: a 복지로 row already retired behind Y.
        let welfare_id = format!("nw_chain_{}", Uuid::new_v4().simple());
        let welfare: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,regions,program_status,is_active,retirement_reason,normalized_payload) \
             VALUES('policy','national_welfare',$1,'고성군 청년 취업수당',$2,'active',false,'duplicate',jsonb_build_object('duplicate_of',$3::text)) RETURNING id",
        )
        .bind(&welfare_id)
        .bind(&norm.regions)
        .bind(youth)
        .fetch_one(&pool)
        .await
        .unwrap();

        // G opens and wins: Y goes behind G, and so does W.
        sqlx::query("UPDATE programs SET program_status='active' WHERE id=$1")
            .bind(gov)
            .execute(&pool)
            .await
            .unwrap();
        sync().await;
        let points_at = |id: Uuid| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, Option<String>>(
                    "SELECT normalized_payload->>'duplicate_of' FROM programs WHERE id=$1",
                )
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        assert_eq!(points_at(youth).await, Some(gov.to_string()));
        assert_eq!(
            points_at(welfare).await,
            Some(gov.to_string()),
            "W ends at G"
        );
        let root: Uuid = sqlx::query_scalar("SELECT program_duplicate_root($1)")
            .bind(youth)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(root, gov);
        // A 복지로 run still sees the hidden Y, and retires behind G.
        let caches = load_dedup_caches(&pool, "national_welfare").await;
        assert!(caches.youth.as_ref().unwrap().iter().any(|e| e.id == youth));
        assert_eq!(caches.root(youth), gov);
        assert_eq!(caches.root(gov), gov);

        sqlx::query("DELETE FROM ingestion_items WHERE run_id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id IN ($1,$2,$3)")
            .bind(gov)
            .bind(youth)
            .bind(welfare)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "DELETE FROM source_snapshots WHERE source_name='youth_center' AND source_id=$1",
        )
        .bind(&youth_id)
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }

    /// The kept copy follows `canonical::preferred` from either side: an
    /// 온통청년 row with rule conditions and a verified link keeps a 보조금24 row
    /// without them out, and the users of the 보조금24 row follow.
    #[tokio::test]
    #[ignore = "service-pair merge off; see TITLE/SERVICE flags"]
    async fn the_youth_center_copy_is_kept_when_it_carries_more() {
        let pool = test_pool().await;
        let run = Uuid::new_v4();
        sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,'youth_center','running',now(),'renormalization')")
            .bind(run).execute(&pool).await.unwrap();
        let service = format!("SVC{}", &Uuid::new_v4().simple().to_string()[..12]);
        let youth_id = format!("yc_keep_{}", Uuid::new_v4().simple());
        let mut payload = youth_payload("0057002", "");
        payload["plcyNo"] = json!(youth_id);
        payload["plcyNm"] = json!("고성군 청년 취업수당");
        payload["aplyUrlAddr"] = json!(format!(
            "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{service}"
        ));
        let norm = normalize("youth_center", &youth_id, &payload, &HashSet::new());
        let gov: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,provider_name,regions,program_status,is_active) \
             VALUES('policy','gov_benefits',$1,'고성군 청년 취업 장려금','강원특별자치도 고성군',$2,'active',true) RETURNING id",
        )
        .bind(&service)
        .bind(&norm.regions)
        .fetch_one(&pool)
        .await
        .unwrap();
        let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(user)
            .bind(gov)
            .execute(&pool)
            .await
            .unwrap();
        // The 온통청년 row exists with a rule and a verified link.
        let record = RawRecord {
            source_id: youth_id.clone(),
            content_hash: crate::sources::content_hash(&payload),
            payload: payload.clone(),
        };
        let caches = DedupCaches::default();
        process_record(
            &pool,
            "youth_center",
            run,
            &record,
            &caches,
            &HashSet::new(),
            RecordOrigin::FreshFetch,
        )
        .await
        .unwrap();
        let youth: Uuid = sqlx::query_scalar(
            "SELECT id FROM programs WHERE source_type='youth_center' AND source_id=$1",
        )
        .bind(&youth_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json) VALUES($1,'{\"all\":[]}')",
        )
        .bind(youth)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO program_apply_link_scans(program_id,outcome,input_hash) VALUES($1,'verified',repeat('b',64))")
            .bind(youth).execute(&pool).await.unwrap();

        let caches = load_dedup_caches(&pool, "youth_center").await;
        process_record(
            &pool,
            "youth_center",
            run,
            &record,
            &caches,
            &HashSet::new(),
            RecordOrigin::FreshFetch,
        )
        .await
        .unwrap();
        let rows: Vec<(Uuid, bool, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT id, is_active, normalized_payload->>'duplicate_of', normalized_payload->>'duplicate_by' \
             FROM programs WHERE id IN ($1,$2) ORDER BY source_type",
        )
        .bind(gov)
        .bind(youth)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            rows,
            vec![
                (
                    gov,
                    false,
                    Some(youth.to_string()),
                    Some("youth_center".into())
                ),
                (youth, true, None, None),
            ]
        );
        let followed: Option<Uuid> =
            sqlx::query_scalar("SELECT program_id FROM user_bookmarks WHERE user_id=$1")
                .bind(user)
                .fetch_optional(&pool)
                .await
                .unwrap();
        assert_eq!(followed, Some(youth), "the bookmark follows the kept row");

        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_items WHERE run_id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id=$1")
            .bind(run)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id IN ($1,$2)")
            .bind(gov)
            .bind(youth)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "DELETE FROM source_snapshots WHERE source_name='youth_center' AND source_id=$1",
        )
        .bind(&youth_id)
        .execute(&pool)
        .await
        .unwrap();
        pool.close().await;
    }

    /// A 보조금24 record that is closed, though it carries rule conditions
    /// and a verified link, takes no live 온통청년 copy down: from either
    /// side, run after run, nothing is retired and no user row moves.
    #[tokio::test]
    async fn a_closed_gov24_row_never_retires_a_live_youth_center_copy() {
        let pool = test_pool().await;
        let service = format!("SVC{}", &Uuid::new_v4().simple().to_string()[..12]);
        let youth_id = format!("yc_live_{}", Uuid::new_v4().simple());
        let mut runs = Vec::new();
        for source in ["youth_center", "gov_benefits"] {
            let run = Uuid::new_v4();
            sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,$2,'running',now(),'renormalization')")
                .bind(run).bind(source).execute(&pool).await.unwrap();
            runs.push(run);
        }
        let mut youth_payload = youth_payload("0057002", "");
        youth_payload["plcyNo"] = json!(youth_id);
        youth_payload["plcyNm"] = json!("고성군 청년 취업수당");
        youth_payload["aplyUrlAddr"] = json!(format!(
            "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{service}"
        ));
        let youth_norm = normalize("youth_center", &youth_id, &youth_payload, &HashSet::new());
        let gov_payload = json!({
            "서비스ID": service, "서비스명": "고성군 청년 취업수당",
            "소관기관명": "강원특별자치도 고성군",
            "지원대상": "만 19~39세 청년",
            "신청기한": "2025.6.11. ~ 2025.6.24.",
        });
        let record = |source_id: &str, payload: &serde_json::Value| RawRecord {
            source_id: source_id.to_owned(),
            content_hash: crate::sources::content_hash(payload),
            payload: payload.clone(),
        };
        let sync = |source: &'static str, run: Uuid, record: RawRecord, load: bool| {
            let pool = pool.clone();
            async move {
                let caches = if load {
                    load_dedup_caches(&pool, source).await
                } else {
                    DedupCaches::default()
                };
                process_record(
                    &pool,
                    source,
                    run,
                    &record,
                    &caches,
                    &HashSet::new(),
                    RecordOrigin::FreshFetch,
                )
                .await
                .unwrap();
            }
        };
        sync(
            "youth_center",
            runs[0],
            record(&youth_id, &youth_payload),
            false,
        )
        .await;
        sync(
            "gov_benefits",
            runs[1],
            record(&service, &gov_payload),
            false,
        )
        .await;
        let id = |source: &'static str, source_id: String| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, Uuid>(
                    "SELECT id FROM programs WHERE source_type=$1 AND source_id=$2",
                )
                .bind(source)
                .bind(source_id)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        let youth = id("youth_center", youth_id.clone()).await;
        let gov = id("gov_benefits", service.clone()).await;
        let gov_regions: Vec<String> =
            sqlx::query_scalar("SELECT regions FROM programs WHERE id=$1")
                .bind(gov)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            gov_regions, youth_norm.regions,
            "one scope: the pair matches"
        );
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json) VALUES($1,'{\"all\":[]}')",
        )
        .bind(gov)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO program_apply_link_scans(program_id,outcome,input_hash) VALUES($1,'verified',repeat('c',64))")
            .bind(gov).execute(&pool).await.unwrap();
        let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(user)
            .bind(youth)
            .execute(&pool)
            .await
            .unwrap();
        let rows = || {
            let pool = pool.clone();
            async move {
                sqlx::query_as::<_, (bool, Option<String>, Option<String>)>(
                    "SELECT is_active, retirement_reason, normalized_payload->>'duplicate_of' \
                     FROM programs WHERE id IN ($1,$2) ORDER BY source_type",
                )
                .bind(gov)
                .bind(youth)
                .fetch_all(&pool)
                .await
                .unwrap()
            }
        };
        let gov_state = rows().await[0].clone();
        assert_ne!(gov_state.1.as_deref(), Some("duplicate"));
        for round in 0..2 {
            sync(
                "gov_benefits",
                runs[1],
                record(&service, &gov_payload),
                true,
            )
            .await;
            let after = rows().await;
            assert_eq!(
                after[0], gov_state,
                "round {round}: the 보조금24 row is as it was"
            );
            assert_eq!(
                after[1],
                (true, None, None),
                "round {round}: the 온통청년 row stays live"
            );
            sync(
                "youth_center",
                runs[0],
                record(&youth_id, &youth_payload),
                true,
            )
            .await;
            assert_eq!(rows().await[1], (true, None, None), "round {round}");
        }
        let (bookmarked, archived): (Option<Uuid>, i64) = sqlx::query_as(
            "SELECT (SELECT program_id FROM user_bookmarks WHERE user_id=$1), \
                    (SELECT count(*) FROM program_merge_archive WHERE user_id=$1)",
        )
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            (bookmarked, archived),
            (Some(youth), 0),
            "no user row moves"
        );

        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_items WHERE run_id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id IN ($1,$2)")
            .bind(gov)
            .bind(youth)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM source_snapshots WHERE (source_name,source_id) IN (('youth_center',$1),('gov_benefits',$2))")
            .bind(&youth_id)
            .bind(&service)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    /// Round 4 M2: user data follows the row that stays listed. The 온통청년
    /// row wins and takes the 보조금24 row's bookmark; when it closes, the
    /// 보조금24 row returns and the bookmark moves to it, whichever source's
    /// run sees it first.
    #[tokio::test]
    #[ignore = "service-pair merge off; see TITLE/SERVICE flags"]
    async fn a_closed_winner_hands_its_users_to_the_row_that_returns() {
        for first in ["youth_center", "gov_benefits"] {
            closed_winner_hands_over(first, Diverged::No).await;
        }
    }

    /// Round 5 L2: the 보조금24 run finds no match (the closed 온통청년 row is
    /// out of its cache); when the stored kept row is no longer the same
    /// service as the returning record, its users' data stays where it is.
    #[tokio::test]
    #[ignore = "service-pair merge off; see TITLE/SERVICE flags"]
    async fn a_closed_winner_that_is_another_service_now_keeps_its_users() {
        closed_winner_hands_over("gov_benefits", Diverged::Renamed).await;
    }

    /// Review L1: the kept row as stored now matches the returning record
    /// only by a reference link (its application link moved to refUrlAddr1)
    /// or only by title (the link removed). Neither is an identity: with
    /// title merging off its users' data stays where it is.
    #[tokio::test]
    #[ignore = "service-pair merge off; see TITLE/SERVICE flags"]
    async fn a_closed_winner_matched_by_citation_or_title_keeps_its_users() {
        closed_winner_hands_over("gov_benefits", Diverged::Cited).await;
        closed_winner_hands_over("gov_benefits", Diverged::Title).await;
    }

    /// How the closed 온통청년 row differs, as stored, from the record of the
    /// next run ([`closed_winner_hands_over`]).
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Diverged {
        No,
        /// Another title and no link: another service.
        Renamed,
        /// The application link moved to refUrlAddr1, the title kept.
        Cited,
        /// The link removed, the title kept.
        Title,
    }

    /// Title merging off: an 온통청년 row and a 보조금24 row of one name,
    /// jurisdiction and scope but no 서비스ID link stay two rows, whichever
    /// run sees them, and no user row moves.
    #[tokio::test]
    async fn a_title_only_service_pair_merges_nothing() {
        unidentified_service_pair_merges_nothing(false, true).await;
    }

    /// Review F1: a reference link (refUrlAddr1) citing the 보조금24 page is
    /// no identity. One county, another programme ("고성군 청년 X 수당" vs
    /// "고성군 X 전입 장려금"), or the same title key: with title merging
    /// off the pair stays two rows and the bookmark stays.
    #[tokio::test]
    async fn a_cited_service_pair_merges_nothing() {
        unidentified_service_pair_merges_nothing(true, false).await;
        unidentified_service_pair_merges_nothing(true, true).await;
    }

    /// An 온통청년 row and a 보조금24 row of one county with no application
    /// link between them: `cited` puts the 보조금24 page in refUrlAddr1,
    /// `same_title` gives both one title (else two programmes' names).
    async fn unidentified_service_pair_merges_nothing(cited: bool, same_title: bool) {
        let pool = test_pool().await;
        let tag: String = Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .take(8)
            .collect();
        let service = format!("SVC{}", &Uuid::new_v4().simple().to_string()[..12]);
        let youth_id = format!("yc_title_{tag}");
        let title = format!("고성군 청년 {tag} 수당");
        let mut runs = Vec::new();
        for source in ["youth_center", "gov_benefits"] {
            let run = Uuid::new_v4();
            sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,$2,'running',now(),'renormalization')")
                .bind(run).bind(source).execute(&pool).await.unwrap();
            runs.push(run);
        }
        let mut youth_payload = youth_payload("0057002", "");
        youth_payload["plcyNo"] = json!(youth_id);
        youth_payload["plcyNm"] = json!(title);
        youth_payload["rgtrHghrkInstCdNm"] = json!("강원특별자치도 고성군");
        if cited {
            youth_payload["refUrlAddr1"] = json!(format!(
                "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{service}"
            ));
        }
        let gov_title = if same_title {
            title.clone()
        } else {
            format!("고성군 {tag} 전입 장려금")
        };
        let gov_payload = json!({
            "서비스ID": service, "서비스명": gov_title,
            "소관기관명": "강원특별자치도 고성군", "소관기관유형": "시군구",
            "지원대상": "만 19~39세 청년",
        });
        let sync = |source: &'static str| {
            let pool = pool.clone();
            let (source_id, payload, run) = if source == "youth_center" {
                (youth_id.clone(), youth_payload.clone(), runs[0])
            } else {
                (service.clone(), gov_payload.clone(), runs[1])
            };
            async move {
                let caches = load_dedup_caches(&pool, source).await;
                let record = RawRecord {
                    source_id,
                    content_hash: crate::sources::content_hash(&payload),
                    payload,
                };
                process_record(
                    &pool,
                    source,
                    run,
                    &record,
                    &caches,
                    &HashSet::new(),
                    RecordOrigin::FreshFetch,
                )
                .await
                .unwrap();
            }
        };
        // The 온통청년 row and its bookmark exist before the pair can match.
        sync("youth_center").await;
        let youth: Uuid = sqlx::query_scalar(
            "SELECT id FROM programs WHERE source_type='youth_center' AND source_id=$1",
        )
        .bind(&youth_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(user)
            .bind(youth)
            .execute(&pool)
            .await
            .unwrap();
        sync("gov_benefits").await;
        let gov: Uuid = sqlx::query_scalar(
            "SELECT id FROM programs WHERE source_type='gov_benefits' AND source_id=$1",
        )
        .bind(&service)
        .fetch_one(&pool)
        .await
        .unwrap();
        let (youth_regions, gov_regions): (Vec<String>, Vec<String>) = sqlx::query_as(
            "SELECT (SELECT regions FROM programs WHERE id=$1), (SELECT regions FROM programs WHERE id=$2)",
        )
        .bind(youth)
        .bind(gov)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            youth_regions, gov_regions,
            "one scope: only the link decides"
        );
        // Structured conditions: the 보조금24 row would be the one kept.
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json) VALUES($1,'{\"all\":[]}')",
        )
        .bind(gov)
        .execute(&pool)
        .await
        .unwrap();
        for round in 0..2 {
            sync("youth_center").await;
            sync("gov_benefits").await;
            let state: (Vec<bool>, Uuid) = (
                sqlx::query_scalar("SELECT is_active FROM programs WHERE id IN ($1,$2)")
                    .bind(youth)
                    .bind(gov)
                    .fetch_all(&pool)
                    .await
                    .unwrap(),
                sqlx::query_scalar("SELECT program_id FROM user_bookmarks WHERE user_id=$1")
                    .bind(user)
                    .fetch_one(&pool)
                    .await
                    .unwrap(),
            );
            assert_eq!(
                state,
                (vec![true, true], youth),
                "round {round} (cited {cited}, same title {same_title})"
            );
        }
        let (bookmarked, archived): (Uuid, i64) = sqlx::query_as(
            "SELECT (SELECT program_id FROM user_bookmarks WHERE user_id=$1), \
                    (SELECT count(*) FROM program_merge_archive WHERE user_id=$1)",
        )
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!((bookmarked, archived), (youth, 0));

        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_items WHERE run_id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id IN ($1,$2)")
            .bind(youth)
            .bind(gov)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM source_snapshots WHERE (source_name='youth_center' AND source_id=$1) OR (source_name='gov_benefits' AND source_id=$2)")
            .bind(&youth_id)
            .bind(&service)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    /// Review M1: an 온통청년 row whose application link changes to a
    /// 서비스ID another 온통청년 row already links (a bundle) is no copy of
    /// that service, even in the run that brings the change: the bundle is
    /// counted over the stored rows with this run's records in place of
    /// their own. Y1 (→ S) is settled behind 보조금24 G; Y2, bookmarked, now
    /// links S as well. One cache load, Y2 then Y1: Y2 stays listed and
    /// keeps its bookmark.
    #[tokio::test]
    #[ignore = "service-pair merge off; see TITLE/SERVICE flags"]
    async fn a_record_that_joins_a_bundle_in_this_run_merges_nothing() {
        let pool = test_pool().await;
        let tag: String = Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .take(8)
            .collect();
        let service = format!("SVC{}", &Uuid::new_v4().simple().to_string()[..12]);
        let link = format!("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{service}");
        let (y1_id, y2_id) = (format!("yc_bundle_{tag}_1"), format!("yc_bundle_{tag}_2"));
        let mut runs = Vec::new();
        for source in ["youth_center", "gov_benefits"] {
            let run = Uuid::new_v4();
            sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,$2,'running',now(),'renormalization')")
                .bind(run).bind(source).execute(&pool).await.unwrap();
            runs.push(run);
        }
        let youth = |source_id: &str, title: String, apply: &str| {
            let mut payload = youth_payload("0057002", "");
            payload["plcyNo"] = json!(source_id);
            payload["plcyNm"] = json!(title);
            payload["aplyUrlAddr"] = json!(apply);
            RawRecord {
                source_id: source_id.to_owned(),
                content_hash: crate::sources::content_hash(&payload),
                payload,
            }
        };
        let gov_payload = json!({
            "서비스ID": service, "서비스명": format!("고성군 청년 {tag} 취업수당"),
            "소관기관명": "강원특별자치도 고성군",
            "지원대상": "만 19~39세 청년",
        });
        let gov_record = RawRecord {
            source_id: service.clone(),
            content_hash: crate::sources::content_hash(&gov_payload),
            payload: gov_payload,
        };
        let y1 = youth(&y1_id, format!("고성군 청년 {tag} 취업수당"), &link);
        let y2_before = youth(&y2_id, format!("고성군 청년 {tag} 월세"), "");
        let y2 = youth(&y2_id, format!("고성군 청년 {tag} 월세"), &link);
        let process =
            |source: &'static str, record: RawRecord, caches: std::sync::Arc<DedupCaches>| {
                let pool = pool.clone();
                let run = if source == "youth_center" {
                    runs[0]
                } else {
                    runs[1]
                };
                async move {
                    process_record(
                        &pool,
                        source,
                        run,
                        &record,
                        &caches,
                        &HashSet::new(),
                        RecordOrigin::FreshFetch,
                    )
                    .await
                    .unwrap();
                }
            };
        let none = std::sync::Arc::new(DedupCaches::default());
        process("youth_center", y1.clone(), none.clone()).await;
        process("youth_center", y2_before, none.clone()).await;
        process("gov_benefits", gov_record, none).await;
        let id = |source: &'static str, source_id: String| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, Uuid>(
                    "SELECT id FROM programs WHERE source_type=$1 AND source_id=$2",
                )
                .bind(source)
                .bind(source_id)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        let (y1_row, y2_row) = (
            id("youth_center", y1_id.clone()).await,
            id("youth_center", y2_id.clone()).await,
        );
        let gov = id("gov_benefits", service.clone()).await;
        // Structured conditions: G is the row a pair keeps.
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json) VALUES($1,'{\"all\":[]}')",
        )
        .bind(gov)
        .execute(&pool)
        .await
        .unwrap();
        // Y1 ↔ G settle (identity): Y1 retired behind G.
        let caches = std::sync::Arc::new(load_dedup_caches(&pool, "youth_center").await);
        process("youth_center", y1.clone(), caches).await;
        let y1_active: bool = sqlx::query_scalar("SELECT is_active FROM programs WHERE id=$1")
            .bind(y1_row)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(!y1_active, "Y1 settled behind G");
        let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(user)
            .bind(y2_row)
            .execute(&pool)
            .await
            .unwrap();

        // The run that brings Y2's new link: one cache load, Y2 then Y1.
        let batch = [y2.clone(), y1.clone()];
        let caches =
            std::sync::Arc::new(load_dedup_caches_for_batch(&pool, "youth_center", &batch).await);
        for record in batch {
            process("youth_center", record, caches.clone()).await;
        }
        let (y2_active, bookmarked, archived): (bool, Uuid, i64) = sqlx::query_as(
            "SELECT (SELECT is_active FROM programs WHERE id=$1), \
                    (SELECT program_id FROM user_bookmarks WHERE user_id=$2), \
                    (SELECT count(*) FROM program_merge_archive WHERE user_id=$2)",
        )
        .bind(y2_row)
        .bind(user)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            (y2_active, bookmarked, archived),
            (true, y2_row, 0),
            "Y2 stays listed with its bookmark"
        );

        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_items WHERE run_id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id IN ($1,$2,$3)")
            .bind(y1_row)
            .bind(y2_row)
            .bind(gov)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM source_snapshots WHERE (source_name='youth_center' AND source_id IN ($1,$2)) OR (source_name='gov_benefits' AND source_id=$3)")
            .bind(&y1_id)
            .bind(&y2_id)
            .bind(&service)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    /// The pair fixture of the bundle tests: Y1 (application link → S),
    /// another 온통청년 row `other` (`other_apply`, its own title), and
    /// 보조금24 G(S) with structured conditions; Y1 settled behind G.
    struct BundleFixture {
        pool: PgPool,
        runs: Vec<Uuid>,
        service: String,
        link: String,
        y1: RawRecord,
        y1_row: Uuid,
        other_id: String,
        other_row: Uuid,
        gov_record: RawRecord,
        gov: Uuid,
    }

    impl BundleFixture {
        async fn new(other_apply: bool) -> Self {
            let pool = test_pool().await;
            let tag: String = Uuid::new_v4()
                .simple()
                .to_string()
                .chars()
                .filter(|c| c.is_ascii_alphabetic())
                .take(8)
                .collect();
            let service = format!("SVC{}", &Uuid::new_v4().simple().to_string()[..12]);
            let link = format!("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{service}");
            let mut runs = Vec::new();
            for source in ["youth_center", "gov_benefits"] {
                let run = Uuid::new_v4();
                sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,$2,'running',now(),'renormalization')")
                    .bind(run).bind(source).execute(&pool).await.unwrap();
                runs.push(run);
            }
            let gov_payload = json!({
                "서비스ID": service, "서비스명": format!("고성군 청년 {tag} 취업수당"),
                "소관기관명": "강원특별자치도 고성군",
                "지원대상": "만 19~39세 청년",
            });
            let gov_record = RawRecord {
                source_id: service.clone(),
                content_hash: crate::sources::content_hash(&gov_payload),
                payload: gov_payload,
            };
            let y1 = Self::youth(
                &format!("yc_bundle_{tag}_1"),
                &format!("고성군 청년 {tag} 취업수당"),
                &link,
            );
            let other_id = format!("yc_bundle_{tag}_2");
            let other = Self::youth(
                &other_id,
                &format!("고성군 청년 {tag} 월세"),
                if other_apply { &link } else { "" },
            );
            let mut fixture = Self {
                pool,
                runs,
                service,
                link,
                y1: y1.clone(),
                y1_row: Uuid::nil(),
                other_id: other_id.clone(),
                other_row: Uuid::nil(),
                gov_record: gov_record.clone(),
                gov: Uuid::nil(),
            };
            let none = DedupCaches::default();
            fixture.process("youth_center", &y1, &none).await;
            fixture.process("youth_center", &other, &none).await;
            fixture.process("gov_benefits", &gov_record, &none).await;
            fixture.y1_row = fixture.id("youth_center", &y1.source_id).await;
            fixture.other_row = fixture.id("youth_center", &other_id).await;
            fixture.gov = fixture.id("gov_benefits", &fixture.service.clone()).await;
            sqlx::query(
                "INSERT INTO eligibility_rules(program_id,rule_json) VALUES($1,'{\"all\":[]}')",
            )
            .bind(fixture.gov)
            .execute(&fixture.pool)
            .await
            .unwrap();
            fixture
        }

        fn youth(source_id: &str, title: &str, apply: &str) -> RawRecord {
            let mut payload = youth_payload("0057002", "");
            payload["plcyNo"] = json!(source_id);
            payload["plcyNm"] = json!(title);
            payload["aplyUrlAddr"] = json!(apply);
            RawRecord {
                source_id: source_id.to_owned(),
                content_hash: crate::sources::content_hash(&payload),
                payload,
            }
        }

        async fn process(&self, source: &str, record: &RawRecord, caches: &DedupCaches) {
            let run = if source == "youth_center" {
                self.runs[0]
            } else {
                self.runs[1]
            };
            process_record(
                &self.pool,
                source,
                run,
                record,
                caches,
                &HashSet::new(),
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
        }

        async fn id(&self, source: &str, source_id: &str) -> Uuid {
            sqlx::query_scalar("SELECT id FROM programs WHERE source_type=$1 AND source_id=$2")
                .bind(source)
                .bind(source_id)
                .fetch_one(&self.pool)
                .await
                .unwrap()
        }

        async fn state(&self, row: Uuid) -> (bool, Option<String>) {
            sqlx::query_as("SELECT is_active, retirement_reason FROM programs WHERE id=$1")
                .bind(row)
                .fetch_one(&self.pool)
                .await
                .unwrap()
        }

        /// Y1 ↔ G settle on identity: Y1 retired behind G.
        async fn settle(&self) {
            let caches = load_dedup_caches(&self.pool, "youth_center").await;
            self.process("youth_center", &self.y1, &caches).await;
            assert_eq!(
                self.state(self.y1_row).await,
                (false, Some("duplicate".into())),
                "Y1 settled behind G"
            );
        }

        async fn cleanup(self) {
            sqlx::query("DELETE FROM ingestion_items WHERE program_id IN ($1,$2,$3)")
                .bind(self.y1_row)
                .bind(self.other_row)
                .bind(self.gov)
                .execute(&self.pool)
                .await
                .unwrap();
            sqlx::query("DELETE FROM ingestion_items WHERE run_id = ANY($1)")
                .bind(&self.runs)
                .execute(&self.pool)
                .await
                .unwrap();
            sqlx::query("DELETE FROM ingestion_runs WHERE id = ANY($1)")
                .bind(&self.runs)
                .execute(&self.pool)
                .await
                .unwrap();
            sqlx::query("DELETE FROM programs WHERE id IN ($1,$2,$3)")
                .bind(self.y1_row)
                .bind(self.other_row)
                .bind(self.gov)
                .execute(&self.pool)
                .await
                .unwrap();
            sqlx::query("DELETE FROM source_snapshots WHERE (source_name='youth_center' AND source_id IN ($1,$2)) OR (source_name='gov_benefits' AND source_id=$3)")
                .bind(&self.y1.source_id)
                .bind(&self.other_id)
                .bind(&self.service)
                .execute(&self.pool)
                .await
                .unwrap();
            self.pool.close().await;
        }
    }

    /// Review (b4ba40b, MEDIUM): last year's edition Yc (source_removed,
    /// application link → S) and this year's Y1 (→ S, settled behind G).
    /// The stored count leaves Yc out, so S is Y1's identity in both
    /// sources' runs; a batch holding Yc's record (a replay page, or a run
    /// that does not reopen it) must not count it either: Y1 stays settled
    /// and Yc stays removed, and the next 보조금24 run changes nothing.
    #[tokio::test]
    #[ignore = "service-pair merge off; see TITLE/SERVICE flags"]
    async fn a_removed_row_in_the_batch_does_not_bundle_its_link() {
        let fx = BundleFixture::new(true).await;
        let yc_row = fx.other_row;
        sqlx::query("UPDATE programs SET is_active=false, program_status='closed', retirement_reason='source_removed', retired_at=now() WHERE id=$1")
            .bind(yc_row)
            .execute(&fx.pool)
            .await
            .unwrap();
        fx.settle().await;
        let yc = BundleFixture::youth(&fx.other_id, "작년 취업수당", &fx.link);
        let batch = [yc.clone(), fx.y1.clone()];
        let caches = load_dedup_caches_for_batch(&fx.pool, "youth_center", &batch).await;
        for record in &batch {
            process_record(
                &fx.pool,
                "youth_center",
                fx.runs[0],
                record,
                &caches,
                &HashSet::new(),
                RecordOrigin::StoredSnapshot,
            )
            .await
            .unwrap();
        }
        let after_batch = (fx.state(fx.y1_row).await, fx.state(yc_row).await);
        let caches = load_dedup_caches(&fx.pool, "gov_benefits").await;
        fx.process("gov_benefits", &fx.gov_record.clone(), &caches)
            .await;
        let after_gov = fx.state(fx.y1_row).await;
        fx.cleanup().await;
        let settled = (false, Some("duplicate".to_owned()));
        assert_eq!(
            after_batch,
            (settled.clone(), (false, Some("source_removed".to_owned()))),
            "Y1 stays settled, Yc stays removed"
        );
        assert_eq!(after_gov, settled, "the 보조금24 run agrees");
    }

    /// Service-pair merging off: an identity pair (the 온통청년 application
    /// link names the 보조금24 서비스ID; G has structured conditions) stays
    /// two listed rows through both sources' runs, and Y1's bookmark stays.
    #[tokio::test]
    async fn an_identity_service_pair_merges_nothing() {
        let fx = BundleFixture::new(false).await;
        let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
            .fetch_one(&fx.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(user)
            .bind(fx.y1_row)
            .execute(&fx.pool)
            .await
            .unwrap();
        let caches = load_dedup_caches(&fx.pool, "youth_center").await;
        fx.process("youth_center", &fx.y1.clone(), &caches).await;
        let caches = load_dedup_caches(&fx.pool, "gov_benefits").await;
        fx.process("gov_benefits", &fx.gov_record.clone(), &caches)
            .await;
        let state = (fx.state(fx.y1_row).await, fx.state(fx.gov).await);
        let (bookmarked, archived): (Uuid, i64) = sqlx::query_as(
            "SELECT (SELECT program_id FROM user_bookmarks WHERE user_id=$1), \
                    (SELECT count(*) FROM program_merge_archive WHERE user_id=$1)",
        )
        .bind(user)
        .fetch_one(&fx.pool)
        .await
        .unwrap();
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&fx.pool)
            .await
            .unwrap();
        let y1_row = fx.y1_row;
        fx.cleanup().await;
        assert_eq!(
            (state, bookmarked, archived),
            (((true, None), (true, None)), y1_row, 0),
            "both rows listed, no user row moves"
        );
    }

    /// A 온통청년 source serving `records` as one incomplete fetch (no
    /// lifecycle reconciliation touches rows it does not list).
    struct BatchYouth(Vec<RawRecord>);

    impl crate::sources::DataSource for BatchYouth {
        fn name(&self) -> &'static str {
            "youth_center"
        }

        async fn fetch_all(&self) -> anyhow::Result<crate::sources::SourceFetch> {
            Ok(crate::sources::SourceFetch::unfiltered(
                self.0.clone(),
                false,
            ))
        }
    }

    /// Review (b4ba40b, LOW): M1 through `run_ingestion`, so the fresh run's
    /// call site is what passes its records to the bundle count. Y2,
    /// bookmarked, gains Y1's application link in this run: it stays listed
    /// with its bookmark.
    #[tokio::test]
    #[ignore = "service-pair merge off; see TITLE/SERVICE flags"]
    async fn an_ingestion_run_counts_its_records_in_the_bundle() {
        let fx = BundleFixture::new(false).await;
        fx.settle().await;
        let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
            .fetch_one(&fx.pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(user)
            .bind(fx.other_row)
            .execute(&fx.pool)
            .await
            .unwrap();
        let y2 = BundleFixture::youth(
            &fx.other_id,
            &sqlx::query_scalar::<_, String>("SELECT title FROM programs WHERE id=$1")
                .bind(fx.other_row)
                .fetch_one(&fx.pool)
                .await
                .unwrap(),
            &fx.link,
        );
        run_ingestion(&fx.pool, &BatchYouth(vec![y2, fx.y1.clone()]))
            .await
            .unwrap();
        let state: (bool, Uuid) = sqlx::query_as(
            "SELECT (SELECT is_active FROM programs WHERE id=$1), \
                    (SELECT program_id FROM user_bookmarks WHERE user_id=$2)",
        )
        .bind(fx.other_row)
        .bind(user)
        .fetch_one(&fx.pool)
        .await
        .unwrap();
        let run_ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT run_id FROM ingestion_items WHERE program_id IN ($1,$2)",
        )
        .bind(fx.other_row)
        .bind(fx.y1_row)
        .fetch_all(&fx.pool)
        .await
        .unwrap();
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&fx.pool)
            .await
            .unwrap();
        let other_row = fx.other_row;
        fx.cleanup().await;
        let pool = test_pool().await;
        sqlx::query("DELETE FROM ingestion_items WHERE run_id = ANY($1)")
            .bind(&run_ids)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        assert_eq!(
            state,
            (true, other_row),
            "Y2 stays listed with its bookmark"
        );
    }

    /// Round 5 M-A: a row its own run retired behind the other source's row
    /// still counts as a peer. 온통청년 Y1 is retired behind 보조금24 G by
    /// title; a second 온통청년 row Y2 of the same name and scope appears
    /// (an annual re-listing): neither stays retired and Y2's bookmark stays.
    #[tokio::test]
    #[ignore = "title merge off; see wip/reco-title-peers"]
    async fn a_twin_retired_by_its_own_run_still_makes_the_title_ambiguous() {
        let pool = test_pool().await;
        let tag: String = Uuid::new_v4()
            .simple()
            .to_string()
            .chars()
            .filter(|c| c.is_ascii_alphabetic())
            .take(8)
            .collect();
        let service = format!("SVC{}", &Uuid::new_v4().simple().to_string()[..12]);
        let (y1_id, y2_id) = (format!("yc_twin_{tag}_1"), format!("yc_twin_{tag}_2"));
        let title = format!("고성군 청년 {tag} 수당");
        let mut runs = Vec::new();
        for source in ["youth_center", "gov_benefits"] {
            let run = Uuid::new_v4();
            sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,$2,'running',now(),'renormalization')")
                .bind(run).bind(source).execute(&pool).await.unwrap();
            runs.push(run);
        }
        let youth = |id: &str| {
            let mut p = youth_payload("0057002", "");
            p["plcyNo"] = json!(id);
            p["plcyNm"] = json!(title);
            p["rgtrHghrkInstCdNm"] = json!("강원특별자치도 고성군");
            p
        };
        let gov_payload = json!({
            "서비스ID": service, "서비스명": title,
            "소관기관명": "강원특별자치도 고성군", "소관기관유형": "시군구",
            "지원대상": "만 19~39세 청년",
        });
        let sync = |source: &'static str, source_id: String, payload: serde_json::Value| {
            let pool = pool.clone();
            let run = if source == "youth_center" {
                runs[0]
            } else {
                runs[1]
            };
            async move {
                let caches = load_dedup_caches(&pool, source).await;
                let record = RawRecord {
                    source_id,
                    content_hash: crate::sources::content_hash(&payload),
                    payload,
                };
                process_record(
                    &pool,
                    source,
                    run,
                    &record,
                    &caches,
                    &HashSet::new(),
                    RecordOrigin::FreshFetch,
                )
                .await
                .unwrap();
            }
        };
        let row = |source: &'static str, source_id: String| {
            let pool = pool.clone();
            async move {
                sqlx::query_as::<_, (Uuid, bool, Option<String>)>(
                    "SELECT id, is_active, normalized_payload->>'duplicate_of' \
                     FROM programs WHERE source_type=$1 AND source_id=$2",
                )
                .bind(source)
                .bind(source_id)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        sync("gov_benefits", service.clone(), gov_payload.clone()).await;
        let g = row("gov_benefits", service.clone()).await.0;
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json) VALUES($1,'{\"all\":[]}')",
        )
        .bind(g)
        .execute(&pool)
        .await
        .unwrap();
        // Y1 alone: its own run retires it behind G by title.
        sync("youth_center", y1_id.clone(), youth(&y1_id)).await;
        sync("youth_center", y1_id.clone(), youth(&y1_id)).await;
        let y1 = row("youth_center", y1_id.clone()).await;
        assert_eq!(
            (y1.1, y1.2),
            (false, Some(g.to_string())),
            "precondition: Y1 retired behind G"
        );
        // Y2 appears, saved by a user.
        let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
        sync("youth_center", y2_id.clone(), youth(&y2_id)).await;
        let y2 = row("youth_center", y2_id.clone()).await.0;
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(user)
            .bind(y2)
            .execute(&pool)
            .await
            .unwrap();
        for round in 0..2 {
            sync("youth_center", y2_id.clone(), youth(&y2_id)).await;
            sync("youth_center", y1_id.clone(), youth(&y1_id)).await;
            sync("gov_benefits", service.clone(), gov_payload.clone()).await;
            let (y1, y2_row) = (
                row("youth_center", y1_id.clone()).await,
                row("youth_center", y2_id.clone()).await,
            );
            assert!(y1.1 && y2_row.1, "round {round}: Y1 {y1:?}, Y2 {y2_row:?}");
        }
        let bookmarked: Uuid =
            sqlx::query_scalar("SELECT program_id FROM user_bookmarks WHERE user_id=$1")
                .bind(user)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(bookmarked, y2, "no user row moves");

        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_items WHERE run_id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id IN ($1,$2,$3)")
            .bind(g)
            .bind(y1.0)
            .bind(y2)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM source_snapshots WHERE (source_name='youth_center' AND source_id IN ($1,$2)) OR (source_name='gov_benefits' AND source_id=$3)")
            .bind(&y1_id)
            .bind(&y2_id)
            .bind(&service)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    async fn closed_winner_hands_over(first: &'static str, diverged: Diverged) {
        let pool = test_pool().await;
        let service = format!("SVC{}", &Uuid::new_v4().simple().to_string()[..12]);
        let youth_id = format!("yc_win_{}", Uuid::new_v4().simple());
        let mut runs = Vec::new();
        for source in ["youth_center", "gov_benefits"] {
            let run = Uuid::new_v4();
            sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,$2,'running',now(),'renormalization')")
                .bind(run).bind(source).execute(&pool).await.unwrap();
            runs.push(run);
        }
        let run_of = |source: &str| {
            if source == "youth_center" {
                runs[0]
            } else {
                runs[1]
            }
        };
        let mut youth_payload = youth_payload("0057002", "");
        youth_payload["plcyNo"] = json!(youth_id);
        youth_payload["plcyNm"] = json!("고성군 청년 취업수당");
        youth_payload["aplyUrlAddr"] = json!(format!(
            "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{service}"
        ));
        let mut gov_payload = json!({
            "서비스ID": service, "서비스명": "고성군 청년 취업수당",
            "소관기관명": "강원특별자치도 고성군",
            "지원대상": "만 19~39세 청년",
        });
        if diverged == Diverged::Title {
            // A title names a service only within one 시·군·구 list.
            gov_payload["소관기관유형"] = json!("시군구");
        }
        let sync = |source: &'static str, load: bool| {
            let pool = pool.clone();
            let (source_id, payload) = if source == "youth_center" {
                (youth_id.clone(), youth_payload.clone())
            } else {
                (service.clone(), gov_payload.clone())
            };
            let run = run_of(source);
            async move {
                let caches = if load {
                    load_dedup_caches(&pool, source).await
                } else {
                    DedupCaches::default()
                };
                let record = RawRecord {
                    source_id,
                    content_hash: crate::sources::content_hash(&payload),
                    payload,
                };
                process_record(
                    &pool,
                    source,
                    run,
                    &record,
                    &caches,
                    &HashSet::new(),
                    RecordOrigin::FreshFetch,
                )
                .await
                .unwrap();
            }
        };
        sync("youth_center", false).await;
        sync("gov_benefits", false).await;
        let id = |source: &'static str, source_id: String| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, Uuid>(
                    "SELECT id FROM programs WHERE source_type=$1 AND source_id=$2",
                )
                .bind(source)
                .bind(source_id)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };
        let youth = id("youth_center", youth_id.clone()).await;
        let gov = id("gov_benefits", service.clone()).await;
        sqlx::query(
            "INSERT INTO eligibility_rules(program_id,rule_json) VALUES($1,'{\"all\":[]}')",
        )
        .bind(youth)
        .execute(&pool)
        .await
        .unwrap();
        let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
            .bind(user)
            .bind(gov)
            .execute(&pool)
            .await
            .unwrap();
        let state = || {
            let pool = pool.clone();
            async move {
                sqlx::query_as::<_, (bool, bool, Option<Uuid>)>(
                    "SELECT (SELECT is_active FROM programs WHERE id=$1), \
                            (SELECT is_active FROM programs WHERE id=$2), \
                            (SELECT program_id FROM user_bookmarks WHERE user_id=$3)",
                )
                .bind(youth)
                .bind(gov)
                .bind(user)
                .fetch_one(&pool)
                .await
                .unwrap()
            }
        };

        // Both listed: the 온통청년 row (structured conditions) is kept.
        sync("youth_center", true).await;
        assert_eq!(state().await, (true, false, Some(youth)), "{first}: kept");

        // The kept row closes; the next run, of either source, hands over.
        sqlx::query("UPDATE programs SET program_status='closed' WHERE id=$1")
            .bind(youth)
            .execute(&pool)
            .await
            .unwrap();
        let link = format!("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{service}");
        let (title, patch) = match diverged {
            Diverged::No => (None, None),
            Diverged::Renamed => (
                Some("양양군 청년 창업 공간 지원"),
                Some(json!({"aplyUrlAddr": ""})),
            ),
            Diverged::Cited => (None, Some(json!({"aplyUrlAddr": "", "refUrlAddr1": link}))),
            // One jurisdiction a prefix of the other, as a title match needs.
            Diverged::Title => (
                None,
                Some(json!({"aplyUrlAddr": "", "rgtrHghrkInstCdNm": "강원특별자치도 고성군"})),
            ),
        };
        if let Some(patch) = patch {
            sqlx::query(
                "UPDATE programs SET title = COALESCE($2, title), \
                     raw_payload = raw_payload || $3, \
                     region_districts = CASE WHEN $4 \
                         THEN (SELECT region_districts FROM programs WHERE id = $5) \
                         ELSE region_districts END \
                 WHERE id=$1",
            )
            .bind(youth)
            .bind(title)
            .bind(patch)
            .bind(diverged == Diverged::Title)
            .bind(gov)
            .execute(&pool)
            .await
            .unwrap();
        }
        if diverged != Diverged::No {
            // The stored kept row is matched as this variant says.
            let bundled = load_bundled_service_ids(&pool, &[]).await.unwrap();
            let kept = load_service_entry(&mut pool.acquire().await.unwrap(), youth, &bundled)
                .await
                .unwrap();
            let gov_entry = load_service_entry(&mut pool.acquire().await.unwrap(), gov, &bundled)
                .await
                .unwrap()
                .unwrap();
            let level = kept.and_then(|kept| gov_entry.same_service(&kept));
            let expected = match diverged {
                Diverged::Cited => Some(ServiceMatch::Cited),
                Diverged::Title => Some(ServiceMatch::Title),
                _ => None,
            };
            assert_eq!(level, expected, "{diverged:?}");
        }
        let follows = if diverged == Diverged::No { gov } else { youth };
        sync(first, true).await;
        let (_, gov_active, bookmarked) = state().await;
        assert!(gov_active, "{first}: the 보조금24 row is listed again");
        assert_eq!(bookmarked, Some(follows), "{first} (diverged {diverged:?})");
        // The other source's run changes nothing more.
        let second = if first == "youth_center" {
            "gov_benefits"
        } else {
            "youth_center"
        };
        sync(second, true).await;
        assert_eq!(state().await.2, Some(follows), "{first} then {second}");

        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_items WHERE run_id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id = ANY($1)")
            .bind(&runs)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id IN ($1,$2)")
            .bind(gov)
            .bind(youth)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM source_snapshots WHERE (source_name,source_id) IN (('youth_center',$1),('gov_benefits',$2))")
            .bind(&youth_id)
            .bind(&service)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }

    /// HIGH 3/4: a 복지로 row that already exists when its 온통청년 copy
    /// appears is retired, not left live beside it, even with an unchanged
    /// payload; it returns when the 온통청년 intake closes (0057003 keeps
    /// `is_active` but leaves `current_programs`).
    #[tokio::test]
    async fn welfare_row_duplicating_youth_center_is_retired_and_restored_every_run() {
        let mut fx = DupFixture::new("national_welfare").await;
        fx.sync_with("v1", &DedupCaches::default()).await;
        assert_eq!(fx.state().await, LIVE);

        let youth = fx.youth_target().await;
        fx.sync("v1").await;
        assert_eq!(fx.state().await, retired_as(youth), "unchanged payload");
        let url = fx.row_text(youth, "official_url").await.unwrap();
        assert!(url.contains("bokjiro.go.kr"), "{url}");

        // Nothing changed: nothing is written.
        let own = fx.own_id().await;
        let before = fx.row_text(own, "updated_at").await;
        fx.sync("v1").await;
        assert_eq!(fx.state().await, retired_as(youth));
        assert_eq!(fx.row_text(own, "updated_at").await, before, "idempotent");

        // A content change refreshes the hidden row and keeps it retired.
        fx.sync("v2").await;
        assert_eq!(fx.state().await, retired_as(youth));
        assert_eq!(fx.row_text(own, "summary").await.as_deref(), Some("v2"));

        fx.set_target_status(youth, "closed").await;
        fx.sync("v2").await;
        assert_eq!(fx.state().await, LIVE, "target closed: the copy returns");
        fx.cleanup().await;
    }

    /// Round 4 follow-up: a 복지로 title match is unique from both sides,
    /// as on the 온통청년 ↔ 보조금24 path. Two 복지로 rows of one name,
    /// jurisdiction and scope against one 온통청년 or 보조금24 row (W1,W2↔Y,
    /// W1,W2↔G) retire neither and move no user data; with the twin gone the
    /// pair is one service again. Two targets for one record (Y1,Y2↔W,
    /// G1,G2↔W) match nothing either.
    #[tokio::test]
    #[ignore = "title merge off; see wip/reco-title-peers"]
    async fn a_welfare_title_shared_by_two_rows_of_one_source_merges_nothing() {
        for (source, target_kind) in [
            ("national_welfare", "youth_center"),
            ("national_welfare", "gov_benefits"),
            ("local_welfare", "gov_benefits"),
        ] {
            let mut fx = DupFixture::new(source).await;
            fx.sync_with("v1", &DedupCaches::default()).await;
            // The twin: another record of this source, same name and place.
            let mut twin = fx.record("v1");
            let twin_id = format!("{}_twin", fx.source_id);
            twin.payload["servId"] = json!(twin_id);
            twin.source_id = twin_id.clone();
            twin.content_hash = crate::sources::content_hash(&twin.payload);
            process_record(
                &fx.pool,
                source,
                fx.run,
                &twin,
                &DedupCaches::default(),
                &HashSet::new(),
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
            let target = if target_kind == "youth_center" {
                fx.youth_target().await
            } else {
                fx.gov_target().await
            };
            let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
                .fetch_one(&fx.pool)
                .await
                .unwrap();
            let own = fx.own_id().await;
            sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
                .bind(user)
                .bind(own)
                .execute(&fx.pool)
                .await
                .unwrap();
            fx.sync("v1").await;
            assert_eq!(
                fx.state().await,
                LIVE,
                "{source} ↔ {target_kind}: W1,W2↔target"
            );
            let bookmarked: Uuid =
                sqlx::query_scalar("SELECT program_id FROM user_bookmarks WHERE user_id=$1")
                    .bind(user)
                    .fetch_one(&fx.pool)
                    .await
                    .unwrap();
            assert_eq!(bookmarked, own, "{source}: no user row moves");

            // A second target of the same name: two for one record.
            let second = if target_kind == "youth_center" {
                fx.youth_target().await
            } else {
                fx.gov_target().await
            };
            sqlx::query("DELETE FROM programs WHERE source_type=$1 AND source_id=$2")
                .bind(source)
                .bind(&twin_id)
                .execute(&fx.pool)
                .await
                .unwrap();
            fx.sync("v1").await;
            assert_eq!(
                fx.state().await,
                LIVE,
                "{source} ↔ {target_kind}: target1,target2↔W"
            );

            // One of each: the pair is one service.
            sqlx::query("DELETE FROM programs WHERE id=$1")
                .bind(second)
                .execute(&fx.pool)
                .await
                .unwrap();
            fx.sync("v1").await;
            assert_eq!(
                fx.state().await,
                retired_as(target),
                "{source} ↔ {target_kind}: one each"
            );

            sqlx::query("DELETE FROM users WHERE id=$1")
                .bind(user)
                .execute(&fx.pool)
                .await
                .unwrap();
            sqlx::query("DELETE FROM source_snapshots WHERE source_name=$1 AND source_id=$2")
                .bind(source)
                .bind(&twin_id)
                .execute(&fx.pool)
                .await
                .unwrap();
            fx.cleanup().await;
        }
    }

    /// Round 5 M-B: twins the deployed worker retired behind one target
    /// before this branch (`duplicate_of` only, no `duplicate_by`) are peers
    /// too: both come back, and stay back.
    #[tokio::test]
    #[ignore = "title merge off; see wip/reco-title-peers"]
    async fn welfare_twins_retired_before_duplicate_by_both_return() {
        for (source, target_kind) in [
            ("national_welfare", "youth_center"),
            ("local_welfare", "gov_benefits"),
        ] {
            let mut fx = DupFixture::new(source).await;
            fx.sync_with("v1", &DedupCaches::default()).await;
            let mut twin = fx.record("v1");
            let twin_id = format!("{}_twin", fx.source_id);
            twin.payload["servId"] = json!(twin_id);
            twin.source_id = twin_id.clone();
            twin.content_hash = crate::sources::content_hash(&twin.payload);
            process_record(
                &fx.pool,
                source,
                fx.run,
                &twin,
                &DedupCaches::default(),
                &HashSet::new(),
                RecordOrigin::FreshFetch,
            )
            .await
            .unwrap();
            let target = if target_kind == "youth_center" {
                fx.youth_target().await
            } else {
                fx.gov_target().await
            };
            sqlx::query(
                "UPDATE programs SET is_active=false, retirement_reason='duplicate', retired_at=now(), \
                     normalized_payload = COALESCE(normalized_payload,'{}'::jsonb) \
                         || jsonb_build_object('duplicate_of', $3::text) \
                 WHERE source_type=$1 AND source_id = ANY($2)",
            )
            .bind(source)
            .bind(vec![fx.source_id.clone(), twin_id.clone()])
            .bind(target.to_string())
            .execute(&fx.pool)
            .await
            .unwrap();
            for round in 0..2 {
                fx.sync("v1").await;
                let caches = load_dedup_caches(&fx.pool, source).await;
                process_record(
                    &fx.pool,
                    source,
                    fx.run,
                    &twin,
                    &caches,
                    &HashSet::new(),
                    RecordOrigin::FreshFetch,
                )
                .await
                .unwrap();
                let live: Vec<bool> = sqlx::query_scalar(
                    "SELECT is_active FROM programs WHERE source_type=$1 AND source_id = ANY($2)",
                )
                .bind(source)
                .bind(vec![fx.source_id.clone(), twin_id.clone()])
                .fetch_all(&fx.pool)
                .await
                .unwrap();
                assert_eq!(
                    live,
                    vec![true, true],
                    "{source} ↔ {target_kind} round {round}"
                );
            }
            sqlx::query("DELETE FROM programs WHERE source_type=$1 AND source_id=$2")
                .bind(source)
                .bind(&twin_id)
                .execute(&fx.pool)
                .await
                .unwrap();
            sqlx::query("DELETE FROM source_snapshots WHERE source_name=$1 AND source_id=$2")
                .bind(source)
                .bind(&twin_id)
                .execute(&fx.pool)
                .await
                .unwrap();
            fx.cleanup().await;
        }
    }

    /// Title merging off: the users' rows of a 복지로 copy retired earlier
    /// never move, and the copy returns when the row it duplicates closes.
    /// (A listed copy with users is not retired:
    /// `a_saved_copy_is_not_retired_away_from_its_user`.)
    #[tokio::test]
    async fn a_retired_welfare_copy_keeps_its_users() {
        for (source, target_kind) in [
            ("national_welfare", "youth_center"),
            ("local_welfare", "gov_benefits"),
        ] {
            let mut fx = DupFixture::new(source).await;
            fx.sync_with("v1", &DedupCaches::default()).await;
            let own = fx.own_id().await;
            let target = if target_kind == "youth_center" {
                fx.youth_target().await
            } else {
                fx.gov_target().await
            };
            fx.sync("v1").await;
            assert_eq!(fx.state().await, retired_as(target), "{source}: retired");
            let user: Uuid = sqlx::query_scalar("INSERT INTO users DEFAULT VALUES RETURNING id")
                .fetch_one(&fx.pool)
                .await
                .unwrap();
            sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
                .bind(user)
                .bind(own)
                .execute(&fx.pool)
                .await
                .unwrap();
            let bookmarked = || {
                let pool = fx.pool.clone();
                async move {
                    sqlx::query_scalar::<_, Uuid>(
                        "SELECT program_id FROM user_bookmarks WHERE user_id=$1",
                    )
                    .bind(user)
                    .fetch_one(&pool)
                    .await
                    .unwrap()
                }
            };
            fx.sync("v1").await;
            assert_eq!(fx.state().await, retired_as(target), "{source}: retired");
            assert_eq!(bookmarked().await, own, "{source}: the bookmark stays");
            fx.set_target_status(target, "closed").await;
            fx.sync("v1").await;
            assert_eq!(fx.state().await, LIVE, "{source}: back");
            assert_eq!(bookmarked().await, own, "{source}: still there");
            sqlx::query("DELETE FROM users WHERE id=$1")
                .bind(user)
                .execute(&fx.pool)
                .await
                .unwrap();
            fx.cleanup().await;
        }
    }

    /// A copy someone saved stays listed while their data does not move; a
    /// copy nobody saved is retired.
    #[tokio::test]
    async fn a_saved_copy_is_not_retired_away_from_its_user() {
        let mut fx = DupFixture::new("national_welfare").await;
        let youth = fx.youth_target().await;
        fx.sync_with("v1", &DedupCaches::default()).await;
        assert_eq!(fx.state().await, LIVE);
        let user = Uuid::new_v4();
        sqlx::query("INSERT INTO users(id) VALUES($1)")
            .bind(user)
            .execute(&fx.pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO user_bookmarks(user_id,program_id) \
             SELECT $1, id FROM programs WHERE source_type='national_welfare' AND source_id=$2",
        )
        .bind(user)
        .bind(&fx.source_id)
        .execute(&fx.pool)
        .await
        .unwrap();
        fx.sync("v2").await;
        assert_eq!(fx.state().await, LIVE, "saved: stays");
        sqlx::query("DELETE FROM users WHERE id=$1")
            .bind(user)
            .execute(&fx.pool)
            .await
            .unwrap();
        fx.sync("v3").await;
        assert_eq!(fx.state().await, retired_as(youth), "nobody's: retired");
        fx.cleanup().await;
    }

    /// A run whose caches failed (`recheck` false) still upserts a changed
    /// record; the upsert must keep `duplicate_of`, or the hidden row can
    /// never be restored once its target closes.
    #[tokio::test]
    async fn content_change_during_a_cache_failure_keeps_the_duplicate_tag() {
        let mut fx = DupFixture::new("national_welfare").await;
        let youth = fx.youth_target().await;
        fx.sync("v1").await;
        assert_eq!(fx.state().await, retired_as(youth));

        fx.sync_with("v2", &DedupCaches::default()).await;
        assert_eq!(fx.state().await, retired_as(youth), "cache failure");

        fx.set_target_status(youth, "closed").await;
        fx.sync("v3").await;
        assert_eq!(fx.state().await, LIVE, "target closed: the copy returns");
        fx.cleanup().await;
    }

    /// Production state: the youth branch never created the 복지로 row and
    /// marked its snapshot current, so later runs returned before the check.
    #[tokio::test]
    async fn never_created_youth_duplicate_appears_once_the_target_closes() {
        let mut fx = DupFixture::new("national_welfare").await;
        let youth = fx.youth_target().await;
        let record = fx.record("v1");
        sqlx::query("INSERT INTO source_snapshots(id,source_name,source_id,content_hash,raw_payload,normalizer_version,normalized_at) VALUES($1,$2,$3,$4,$5,$6,now())")
            .bind(Uuid::new_v4()).bind(fx.source).bind(&fx.source_id).bind(&record.content_hash)
            .bind(&record.payload).bind(normalizer_version(fx.source)).execute(&fx.pool).await.unwrap();

        fx.sync("v1").await;
        assert_eq!(fx.state().await, retired_as(youth), "stored, hidden");
        fx.set_target_status(youth, "closed").await;
        fx.sync("v1").await;
        assert_eq!(fx.state().await, LIVE);
        fx.cleanup().await;
    }

    /// HIGH 5: the 보조금24 row closing brings the unchanged 복지로 copy back;
    /// a copy whose own window ended while hidden comes back as expired.
    #[tokio::test]
    async fn welfare_copy_returns_when_the_gov_benefits_row_closes() {
        for source in ["national_welfare", "local_welfare"] {
            let mut fx = DupFixture::new(source).await;
            fx.sync_with("v1", &DedupCaches::default()).await;
            assert_eq!(fx.state().await, LIVE, "{source}");
            let gov = fx.gov_target().await;
            fx.sync("v1").await;
            assert_eq!(fx.state().await, retired_as(gov), "{source}");
            fx.set_target_status(gov, "closed").await;
            fx.sync("v1").await;
            assert_eq!(fx.state().await, LIVE, "{source}: target closed");

            fx.set_target_status(gov, "active").await;
            fx.sync("v1").await;
            assert_eq!(fx.state().await, retired_as(gov), "{source}");
            fx.update_row("UPDATE programs SET application_end_at=now()-interval '1 day' WHERE source_type=$1 AND source_id=$2").await;
            fx.set_target_status(gov, "review_required").await;
            fx.sync("v1").await;
            assert_eq!(
                fx.state().await,
                Some((false, Some("expired".into()), None)),
                "{source}: ended while hidden"
            );
            fx.cleanup().await;
        }
    }

    /// MEDIUM: an automatically closed copy is tagged too, so the
    /// source_removed restore cannot reopen it beside the 보조금24 row.
    /// Operator holds are never touched.
    #[tokio::test]
    async fn closed_welfare_copy_is_tagged_and_not_reopened_beside_its_target() {
        let mut fx = DupFixture::new("national_welfare").await;
        fx.sync_with("v1", &DedupCaches::default()).await;
        fx.update_row("UPDATE programs SET is_active=false, program_status='closed', retirement_reason='source_removed', retired_at=now() WHERE source_type=$1 AND source_id=$2").await;
        let gov = fx.gov_target().await;
        fx.sync("v1").await;
        assert_eq!(fx.state().await, retired_as(gov));

        // The source keeps listing it: the source_removed restore skips it.
        let mut tx = fx.pool.begin().await.unwrap();
        insert_run(&mut tx, fx.source, "success", 1).await;
        let run = insert_run(&mut tx, fx.source, "success", 1).await;
        let summary = reconcile_source_lifecycle_tx(
            &mut tx,
            fx.source,
            run,
            true,
            1,
            std::slice::from_ref(&fx.source_id),
            &[],
        )
        .await
        .unwrap();
        assert_eq!(summary.restored, 0);
        tx.rollback().await.unwrap();

        fx.update_row("UPDATE programs SET is_active=false, retirement_reason='manual', normalized_payload=normalized_payload-'duplicate_of' WHERE source_type=$1 AND source_id=$2").await;
        fx.sync("v1").await;
        assert_eq!(fx.state().await, Some((false, Some("manual".into()), None)));
        fx.set_target_status(gov, "closed").await;
        fx.sync("v1").await;
        assert_eq!(fx.state().await, Some((false, Some("manual".into()), None)));
        fx.cleanup().await;
    }

    /// MEDIUM: the 복지로 deep link written into the 온통청년 row is written
    /// again by the next 복지로 run after an 온통청년 upsert replaced it.
    #[tokio::test]
    async fn bokjiro_link_is_reapplied_after_a_youth_center_upsert() {
        let mut fx = DupFixture::new("national_welfare").await;
        let youth = fx.youth_target().await;
        fx.sync("v1").await;
        sqlx::query(
            "UPDATE programs SET official_url='https://www.youthcenter.go.kr/' WHERE id=$1",
        )
        .bind(youth)
        .execute(&fx.pool)
        .await
        .unwrap();
        fx.sync("v1").await;
        let url = fx.row_text(youth, "official_url").await.unwrap();
        assert!(url.contains("bokjiro.go.kr"), "{url}");
        fx.cleanup().await;
    }
}

/// Process a single record and distinguish upstream content changes from a
/// deterministic replay caused only by a normalizer-version bump.
async fn process_record(
    pool: &PgPool,
    source_name: &str,
    run_id: Uuid,
    record: &RawRecord,
    caches: &DedupCaches,
    shared_youth_center_ref_urls: &HashSet<String>,
    origin: RecordOrigin,
) -> Result<ProcessOutcome> {
    // 2. Compare content hash against last snapshot
    let existing_snapshot: Option<(String, i32)> = sqlx::query_as(
        "SELECT content_hash, normalizer_version FROM source_snapshots \
         WHERE source_name = $1 AND source_id = $2",
    )
    .bind(source_name)
    .bind(&record.source_id)
    .fetch_optional(pool)
    .await?;

    let current_normalizer_version = normalizer_version(source_name);
    // The change hash leaves out the source's view counters. It is derived
    // here, not trusted from the record, so every caller hashes alike.
    let content_hash = crate::sources::record_hash(source_name, &record.payload);
    // A stored hash of an earlier scheme (the whole payload, counters
    // included) differs although nothing but a counter changed: the stored
    // payload, hashed the current way, still matches. Such a snapshot is
    // rehashed in place and keeps its applied normalizer version.
    let equivalent_stored_hash = match &existing_snapshot {
        Some((hash, _)) if hash != &content_hash => {
            let stored: Option<serde_json::Value> = sqlx::query_scalar(
                "SELECT raw_payload FROM source_snapshots \
                 WHERE source_name = $1 AND source_id = $2",
            )
            .bind(source_name)
            .bind(&record.source_id)
            .fetch_optional(pool)
            .await?;
            stored
                .filter(|payload| crate::sources::record_hash(source_name, payload) == content_hash)
                .map(|_| hash.clone())
        }
        _ => None,
    };
    let content_changed = existing_snapshot
        .as_ref()
        .map(|(hash, _)| hash != &content_hash && equivalent_stored_hash.is_none())
        .unwrap_or(true);
    let version_stale = existing_snapshot
        .as_ref()
        .map(|(_, version)| *version < current_normalizer_version)
        .unwrap_or(true);

    // A replay must never overwrite a newer concurrently fetched snapshot.
    // Record it as superseded and leave the newer payload for the next pass.
    if origin == RecordOrigin::StoredSnapshot && content_changed {
        sqlx::query(
            "INSERT INTO ingestion_items \
                 (id, run_id, source_id, status, created_at) \
             VALUES ($1, $2, $3, 'superseded_snapshot', now()) \
             ON CONFLICT (run_id, source_id) DO UPDATE \
                 SET status = 'superseded_snapshot', program_id = NULL",
        )
        .bind(Uuid::new_v4())
        .bind(run_id)
        .bind(&record.source_id)
        .execute(pool)
        .await?;
        return Ok(ProcessOutcome::Unchanged);
    }

    // Fresh upstream data replaces the retained payload. A changed hash resets
    // its applied version to zero until the program upsert succeeds; a
    // rehash of the same content ($6, the stored hash judged equivalent
    // above) keeps it.
    if origin == RecordOrigin::FreshFetch {
        sqlx::query(
            "INSERT INTO source_snapshots ( \
             id, source_name, source_id, content_hash, raw_payload, fetched_at, \
             normalizer_version, normalized_at \
         ) VALUES ($1, $2, $3, $4, $5, now(), 0, NULL) \
         ON CONFLICT (source_name, source_id) DO UPDATE \
             SET content_hash = EXCLUDED.content_hash, \
                 raw_payload   = CASE WHEN EXCLUDED.source_name IN ('gov_benefits', 'national_welfare') \
                      AND jsonb_typeof(EXCLUDED.raw_payload) = 'object' AND NOT (EXCLUDED.raw_payload ? 'detail') \
                      AND jsonb_typeof(source_snapshots.raw_payload) = 'object' AND source_snapshots.raw_payload ? 'detail' \
                 THEN EXCLUDED.raw_payload || jsonb_build_object('detail', source_snapshots.raw_payload->'detail') \
                 ELSE EXCLUDED.raw_payload END, \
                 fetched_at    = EXCLUDED.fetched_at, \
                 normalizer_version = CASE \
                     WHEN source_snapshots.content_hash = EXCLUDED.content_hash \
                       OR source_snapshots.content_hash = $6 \
                     THEN source_snapshots.normalizer_version \
                     ELSE 0 \
                 END, \
                 normalized_at = CASE \
                     WHEN source_snapshots.content_hash = EXCLUDED.content_hash \
                       OR source_snapshots.content_hash = $6 \
                     THEN source_snapshots.normalized_at \
                     ELSE NULL \
                 END",
        )
        .bind(Uuid::new_v4())
        .bind(source_name)
        .bind(&record.source_id)
        .bind(&content_hash)
        .bind(&record.payload)
        .bind(equivalent_stored_hash.as_deref())
        .execute(pool)
        .await?;
    }

    // A welfare record's duplicate state depends on 온통청년/보조금24 rows that
    // change without this record changing, so with complete caches it is
    // re-derived on every run instead of returning early as unchanged.
    let processed = content_changed || version_stale;
    if !processed {
        sync_side_documents(pool, source_name, &record.payload, &record.source_id).await?;
    }
    if !processed && !caches.recheck {
        sqlx::query(
            "INSERT INTO ingestion_items \
                 (id, run_id, source_id, status, created_at) \
             VALUES ($1, $2, $3, 'unchanged', now()) \
             ON CONFLICT (run_id, source_id) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(run_id)
        .bind(&record.source_id)
        .execute(pool)
        .await?;
        return Ok(ProcessOutcome::Unchanged);
    }

    // 3. Normalize the raw payload
    let mut norm = normalize(
        source_name,
        &record.source_id,
        &record.payload,
        shared_youth_center_ref_urls,
    );
    validate_normalized_program(&mut norm).map_err(|e| RecordRejection(e.to_string()))?;
    if processed && norm.regions.iter().any(|r| r == crate::regions::UNKNOWN) {
        warn!(source = source_name, source_id = %record.source_id,
            "residence scope unresolved; excluded from local filters and recommendations");
    }

    // An unchanged snapshot normally has its row; one the old duplicate
    // branch skipped does not, and is created now.
    let row_missing = !processed && {
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM programs WHERE source_type = $1 AND source_id = $2)",
        )
        .bind(source_name)
        .bind(&record.source_id)
        .fetch_one(pool)
        .await?;
        !exists
    };

    // 3b. Cross-source duplicates (see `DedupCaches::find_duplicate`). The
    // welfare row is kept current but retired with `duplicate_of`, so it can
    // return as soon as the row it duplicates leaves `current_programs`.
    if let Some(DuplicateOf::Service(entry)) =
        caches.find_duplicate(source_name, &record.source_id, &record.payload, &norm)
    {
        let (program_id, kept) = settle_service_pair(
            pool,
            source_name,
            record,
            &norm,
            entry,
            current_normalizer_version,
            origin,
            processed || row_missing,
        )
        .await?;
        let (item_program, item_status) = if kept {
            (
                program_id,
                if content_changed {
                    "upserted"
                } else if processed || row_missing {
                    "renormalized"
                } else {
                    "unchanged"
                },
            )
        } else {
            (entry.id, entry.item_status)
        };
        sqlx::query(
            "INSERT INTO ingestion_items \
                 (id, run_id, source_id, program_id, status, created_at) \
             VALUES ($1, $2, $3, $4, $5, now()) \
             ON CONFLICT (run_id, source_id) DO UPDATE \
                 SET status = EXCLUDED.status, program_id = EXCLUDED.program_id",
        )
        .bind(Uuid::new_v4())
        .bind(run_id)
        .bind(&record.source_id)
        .bind(item_program)
        .bind(item_status)
        .execute(pool)
        .await?;
        mark_snapshot_normalized(
            pool,
            source_name,
            &record.source_id,
            current_normalizer_version,
        )
        .await?;
        return Ok(if content_changed {
            ProcessOutcome::Changed
        } else if processed || row_missing {
            ProcessOutcome::Renormalized
        } else {
            ProcessOutcome::Unchanged
        });
    }
    let mut duplicate =
        caches.find_duplicate(source_name, &record.source_id, &record.payload, &norm);
    if duplicate.is_some()
        && !TITLE_MERGE_ENABLED
        && saved_by_users(pool, source_name, &record.source_id).await?
    {
        duplicate = None;
    }
    if let Some(dup) = duplicate {
        let target = caches.root(dup.id());
        if let DuplicateOf::YouthCenter(entry) = dup {
            if target == entry.id {
                prefer_bokjiro_link(pool, &norm, entry).await?;
            }
        }
        // Read before the transaction: it must not wait on a second
        // connection while holding one.
        let program_status = if processed || row_missing {
            Some(effective_program_status(pool, source_name, record, &norm).await?)
        } else {
            None
        };
        let mut tx = pool.begin().await?;
        if let Some(program_status) = program_status {
            upsert_program(
                &mut *tx,
                source_name,
                record,
                &norm,
                program_status,
                current_normalizer_version,
                origin,
            )
            .await?;
        }
        retire_as_duplicate(&mut tx, source_name, &record.source_id, target).await?;
        // A 복지로 copy is matched by title: its users' data moves only with
        // title merging on.
        let retired: Option<Uuid> = if !TITLE_MERGE_ENABLED {
            None
        } else {
            sqlx::query_scalar(
                "SELECT id FROM programs WHERE source_type = $1 AND source_id = $2 \
               AND NOT is_active AND retirement_reason = 'duplicate' \
               AND normalized_payload->>'duplicate_of' = $3",
            )
            .bind(source_name)
            .bind(&record.source_id)
            .bind(target.to_string())
            .fetch_optional(&mut *tx)
            .await?
        };
        if let Some(loser) = retired {
            crate::canonical::merge_user_data(&mut tx, loser, target).await?;
        }
        tx.commit().await?;
        sqlx::query(
            "INSERT INTO ingestion_items \
                 (id, run_id, source_id, program_id, status, created_at) \
             VALUES ($1, $2, $3, $4, $5, now()) \
             ON CONFLICT (run_id, source_id) DO UPDATE \
                 SET status = EXCLUDED.status, program_id = EXCLUDED.program_id",
        )
        .bind(Uuid::new_v4())
        .bind(run_id)
        .bind(&record.source_id)
        .bind(target)
        .bind(dup.item_status())
        .execute(pool)
        .await?;
        mark_snapshot_normalized(
            pool,
            source_name,
            &record.source_id,
            current_normalizer_version,
        )
        .await?;
        return Ok(if content_changed {
            ProcessOutcome::Changed
        } else if processed || row_missing {
            ProcessOutcome::Renormalized
        } else {
            ProcessOutcome::Unchanged
        });
    }

    // No longer a duplicate of anything: a duplicate retirement of this
    // record's row is undone. Data moved off it stays where it went, except
    // on the 온통청년 ↔ 보조금24 pair when the kept row has left the listing
    // and is still the same service (`restore_following_users`).
    if caches.recheck {
        let restored = match caches.services.as_ref() {
            Some(services) => {
                let retired: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM programs WHERE source_type = $1 AND source_id = $2 \
                       AND NOT is_active AND retirement_reason = 'duplicate' \
                       AND normalized_payload ? 'duplicate_of')",
                )
                .bind(source_name)
                .bind(&record.source_id)
                .fetch_one(pool)
                .await?;
                if retired {
                    let own = ServiceEntry::of_record(
                        source_name,
                        &record.source_id,
                        &record.payload,
                        &norm,
                        &services.bundled,
                    );
                    let mut tx = pool.begin().await?;
                    let restored = restore_following_users(
                        &mut tx,
                        source_name,
                        &record.source_id,
                        Follow::Recheck(own.as_ref(), &services.bundled),
                    )
                    .await?;
                    tx.commit().await?;
                    restored
                } else {
                    false
                }
            }
            // 복지로: the copy returns; data moved to the kept row stays.
            None => restore_from_duplicate(pool, source_name, &record.source_id).await?,
        };
        if !processed && !row_missing {
            sqlx::query(
                "INSERT INTO ingestion_items \
                     (id, run_id, source_id, status, created_at) \
                 VALUES ($1, $2, $3, $4, now()) \
                 ON CONFLICT (run_id, source_id) DO UPDATE SET status = EXCLUDED.status",
            )
            .bind(Uuid::new_v4())
            .bind(run_id)
            .bind(&record.source_id)
            .bind(if restored { "restored" } else { "unchanged" })
            .execute(pool)
            .await?;
            return Ok(ProcessOutcome::Unchanged);
        }
    }

    // 4. Compute program_status, then 5. upsert into programs table.
    let program_status = effective_program_status(pool, source_name, record, &norm).await?;
    let program_id = upsert_program(
        pool,
        source_name,
        record,
        &norm,
        program_status,
        current_normalizer_version,
        origin,
    )
    .await?;

    // 5b. Conditions the source publishes as codes become the program's own
    // rule conditions, replacing only what an earlier sync compiled.
    if matches!(source_name, "youth_center" | "gov_benefits" | "scholarship") {
        sync_source_rule(pool, program_id, &norm.source_rule_conditions).await?;
    }

    // 6. Record success in ingestion_items
    let item_status = if content_changed {
        "upserted"
    } else {
        "renormalized"
    };
    sqlx::query(
        "INSERT INTO ingestion_items \
             (id, run_id, source_id, program_id, status, created_at) \
         VALUES ($1, $2, $3, $4, $5, now()) \
         ON CONFLICT (run_id, source_id) DO UPDATE \
             SET status = EXCLUDED.status, program_id = EXCLUDED.program_id",
    )
    .bind(Uuid::new_v4())
    .bind(run_id)
    .bind(&record.source_id)
    .bind(program_id)
    .bind(item_status)
    .execute(pool)
    .await?;

    mark_snapshot_normalized(
        pool,
        source_name,
        &record.source_id,
        current_normalizer_version,
    )
    .await?;

    Ok(if content_changed {
        ProcessOutcome::Changed
    } else {
        ProcessOutcome::Renormalized
    })
}

/// 보조금24's 구비서류 is side data (the detail row, outside the change hash),
/// so a record whose hash is unchanged can still carry a new or first
/// documents text. It is written to the row's `submission_documents` alone:
/// no renormalization, no `updated_at`, no ingestion change. This is also
/// how rows stored before the detail mapping are filled in. A record
/// without the text keeps the stored one; an identical text writes nothing.
/// `normalized_payload.submission_documents` is not refreshed here; nothing
/// reads it.
async fn sync_side_documents(
    pool: &PgPool,
    source_name: &str,
    payload: &serde_json::Value,
    source_id: &str,
) -> Result<()> {
    if !matches!(source_name, "gov_benefits" | "national_welfare") {
        return Ok(());
    }
    sync_side_detail(pool, source_name, payload, source_id).await?;
    if source_name != "gov_benefits" {
        return Ok(());
    }
    let Some(documents) = crate::sources::gov_benefits::detail_documents(payload) else {
        return Ok(());
    };
    sqlx::query(
        "UPDATE programs SET submission_documents = $3 \
         WHERE source_type = $1 AND source_id = $2 \
           AND submission_documents IS DISTINCT FROM $3",
    )
    .bind(source_name)
    .bind(source_id)
    .bind(documents)
    .execute(pool)
    .await?;
    Ok(())
}

/// A detail row (보조금24 serviceDetail fields, 복지로 중앙 `applmetList`) is
/// side data: an unchanged record still carries a new or first detail,
/// written into the row's `raw_payload.detail` alone
/// (no renormalization; `ingestion_stable_payload` leaves `detail` out, so
/// AI pins stay valid). This is how stored rows are backfilled on the next
/// sync. A record without a detail (the read stopped) keeps the stored one.
pub(crate) async fn sync_side_detail(
    pool: &PgPool,
    source_name: &str,
    payload: &serde_json::Value,
    source_id: &str,
) -> Result<()> {
    // Both sources keep it under the same key ("detail").
    let Some(detail) = payload.get(crate::sources::national_welfare::DETAIL_KEY) else {
        return Ok(());
    };
    let changed: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM programs \
         WHERE source_type = $1 AND source_id = $2 AND jsonb_typeof(raw_payload) = 'object' \
           AND raw_payload->'detail' IS DISTINCT FROM $3)",
    )
    .bind(source_name)
    .bind(source_id)
    .bind(detail)
    .fetch_one(pool)
    .await?;
    if !changed {
        return Ok(());
    }
    // Not while an intake refresh holds what it read: its write would undo
    // the mark below.
    let mut tx = crate::intake::begin(pool, crate::intake::LOCK_WAIT).await?;
    sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtext('program_intakes'))")
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        // The detail's text is evidence of the intake: read that again.
        "WITH changed AS ( \
             UPDATE programs SET raw_payload = jsonb_set(raw_payload, '{detail}', $3) \
             WHERE source_type = $1 AND source_id = $2 AND jsonb_typeof(raw_payload) = 'object' \
               AND raw_payload->'detail' IS DISTINCT FROM $3 RETURNING id) \
         UPDATE program_intakes i SET rules_version = 'stale' FROM changed c \
         WHERE i.program_id = c.id",
    )
    .bind(source_name)
    .bind(source_id)
    .bind(detail)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The status the row will store: the source's own intake status, else the
/// window the row will actually store. An admin-approved AI date wins over
/// the parsed one while the raw payload is unchanged (see upsert_program), an
/// operator's correction ("no date" included) always, so the status must be
/// derived from that same effective window.
async fn effective_program_status(
    pool: &PgPool,
    source_name: &str,
    record: &RawRecord,
    norm: &NormalizedProgram,
) -> Result<&'static str> {
    if norm.source_status.is_some() {
        return Ok(program_status_for(norm));
    }
    let overrides: Vec<(String, Option<DateTime<Utc>>)> = sqlx::query_as(
        "SELECT o.field, o.timestamp_value FROM program_ai_field_overrides o \
         JOIN programs p ON p.id = o.program_id \
         WHERE p.source_type = $1 AND p.source_id = $2 \
           AND o.field IN ('application_start_at', 'application_end_at') \
           AND (o.origin = 'operator' \
                OR o.raw_payload_md5 IN (md5(ingestion_stable_payload($1, $3::jsonb)::text), md5($3::jsonb::text)))",
    )
    .bind(source_name)
    .bind(&record.source_id)
    .bind(&record.payload)
    .fetch_all(pool)
    .await?;
    let effective = |field: &str, parsed: Option<DateTime<Utc>>| {
        overrides
            .iter()
            .find(|(f, _)| f == field)
            .map_or(parsed, |(_, value)| *value)
    };
    let mut start = effective("application_start_at", norm.application_start_at);
    let mut end = effective("application_end_at", norm.application_end_at);
    // A corrected half that the source's new window has passed is set aside
    // by `programs_keep_operator_corrections`: the row stores the source's.
    if start.zip(end).is_some_and(|(start, end)| start > end) {
        (start, end) = (norm.application_start_at, norm.application_end_at);
    }
    Ok(program_status_with(norm, start, end))
}

/// 복지로's own deep link beats 온통청년's often bare URL. The 온통청년 upsert
/// writes its own URL back; this runs on every 복지로 run, so the link
/// returns on the next one.
async fn prefer_bokjiro_link(
    pool: &PgPool,
    norm: &NormalizedProgram,
    target: &YouthCenterCacheEntry,
) -> Result<()> {
    let target_has_bokjiro = target
        .official_url
        .as_deref()
        .is_some_and(|u| u.contains("bokjiro.go.kr"));
    if norm.official_url.is_none() || target_has_bokjiro {
        return Ok(());
    }
    sqlx::query("UPDATE programs SET official_url = $1, updated_at = now() WHERE id = $2")
        .bind(&norm.official_url)
        .bind(target.id)
        .execute(pool)
        .await?;
    info!(program_id = %target.id, "duplicate of youth_center program — preferred bokjiro deep link");
    Ok(())
}

/// One record of an 온통청년 ↔ 보조금24 pair: upsert its row with its rule
/// conditions when the snapshot changed or the row is missing (`write`), so
/// both rows are judged on current data. With both rows visible, keep the
/// copy [`crate::canonical::pick_winner`] picks: the other is retired behind
/// it (`duplicate_of`, `duplicate_by` = this source) and its users' data
/// moves to it, in one transaction. With a side hidden nothing new is
/// grouped; a pair settled earlier comes apart, and when the row it kept is
/// the hidden one its users' data moves to the row that returns.
/// Returns the record's row id and whether it is the one kept.
#[allow(clippy::too_many_arguments)]
async fn settle_service_pair(
    pool: &PgPool,
    source_name: &str,
    record: &RawRecord,
    norm: &NormalizedProgram,
    other: &ServiceEntry,
    normalizer_version: i32,
    origin: RecordOrigin,
    write: bool,
) -> Result<(Uuid, bool)> {
    // An unchanged snapshot whose row exists is not rewritten.
    let own = if write {
        let program_status = effective_program_status(pool, source_name, record, norm).await?;
        let own = upsert_program(
            pool,
            source_name,
            record,
            norm,
            program_status,
            normalizer_version,
            origin,
        )
        .await?;
        sync_source_rule(pool, own, &norm.source_rule_conditions).await?;
        own
    } else {
        sqlx::query_scalar("SELECT id FROM programs WHERE source_type = $1 AND source_id = $2")
            .bind(source_name)
            .bind(&record.source_id)
            .fetch_one(pool)
            .await?
    };

    let mut tx = pool.begin().await?;
    let (Some(own_facts), Some(other_facts)) = (
        crate::canonical::load_facts(&mut tx, own).await?,
        crate::canonical::load_facts(&mut tx, other.id).await?,
    ) else {
        return Ok((own, true));
    };
    // The pair as it stands: one row already retired behind the other.
    let settled: Option<Uuid> = sqlx::query_scalar(
        "SELECT CASE WHEN id = $1 THEN $2 ELSE $1 END FROM programs \
         WHERE id IN ($1, $2) AND NOT is_active AND retirement_reason = 'duplicate' \
           AND normalized_payload->>'duplicate_of' = (CASE WHEN id = $1 THEN $2 ELSE $1 END)::text \
         LIMIT 1",
    )
    .bind(own)
    .bind(other.id)
    .fetch_optional(&mut *tx)
    .await?;
    // Only two rows users could both see are one service shown twice. With
    // one side closed or out of its window nothing new is retired, and the
    // row retired behind the other earlier comes back. User data follows the
    // row that stays listed: when the kept row is the one now hidden, its
    // users' rows move to the returning row.
    if !crate::canonical::both_visible(&own_facts, &other_facts) {
        if settled == Some(other.id) {
            restore_following_users(&mut tx, source_name, &record.source_id, Follow::Matched)
                .await?;
        } else if settled == Some(own) {
            let source_id: String =
                sqlx::query_scalar("SELECT source_id FROM programs WHERE id = $1")
                    .bind(other.id)
                    .fetch_one(&mut *tx)
                    .await?;
            restore_following_users(
                &mut tx,
                &other_facts.source_type,
                &source_id,
                Follow::Matched,
            )
            .await?;
        }
        tx.commit().await?;
        return Ok((own, true));
    }
    let winner = crate::canonical::pick_winner(&own_facts, &other_facts, settled);
    let kept = winner == own;
    let loser = if kept { other.id } else { own };
    let other_source = other_facts.source_type.as_str();
    if kept {
        restore_from_duplicate(&mut *tx, source_name, &record.source_id).await?;
    } else {
        restore_from_duplicate_by_id(&mut tx, other.id, other_source).await?;
    }
    let retired = retire_row_as_duplicate(&mut tx, loser, winner, source_name).await?;
    if retired {
        crate::canonical::merge_user_data(&mut tx, loser, winner).await?;
        // Rows retired behind the loser now end at the winner (a 복지로
        // copy of the 온통청년 row follows it behind the 보조금24 row).
        let behind: Vec<Uuid> = sqlx::query_scalar(
            "UPDATE programs SET normalized_payload = normalized_payload \
                 || jsonb_build_object('duplicate_of', $2::text), updated_at = now() \
             WHERE NOT is_active AND retirement_reason = 'duplicate' \
               AND normalized_payload->>'duplicate_of' = $1::text AND id <> $2 \
             RETURNING id",
        )
        .bind(loser)
        .bind(winner)
        .fetch_all(&mut *tx)
        .await?;
        // They are 복지로 copies (two 온통청년 rows linking one 서비스ID are a
        // bundle): their users' data moves only with title merging on.
        if TITLE_MERGE_ENABLED {
            for id in behind {
                crate::canonical::merge_user_data(&mut tx, id, winner).await?;
            }
        }
    }
    tx.commit().await?;
    Ok((own, kept))
}

/// How [`restore_following_users`] knows the kept row is still the same
/// service as the returning one.
enum Follow<'a> {
    /// The pair was just matched by this run.
    Matched,
    /// No match this run (the kept row is out of the cache): compare the
    /// record (`None`: not matchable) with the kept row as stored.
    Recheck(Option<&'a ServiceEntry>, &'a HashSet<String>),
}

/// [`restore_from_duplicate`] of an 온통청년 or 보조금24 row, and user data
/// follows the row that stays listed: when the row it was retired behind is
/// no longer visible (closed, under review, window over) and still the same
/// service, that row's users' data moves to the returning one
/// ([`crate::canonical::merge_user_data`]). Returns whether the row is
/// listed again.
async fn restore_following_users(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    source_type: &str,
    source_id: &str,
    follow: Follow<'_>,
) -> Result<bool> {
    let retired: Option<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT id, normalized_payload->>'duplicate_of' FROM programs \
         WHERE source_type = $1 AND source_id = $2 AND NOT is_active \
           AND retirement_reason = 'duplicate'",
    )
    .bind(source_type)
    .bind(source_id)
    .fetch_optional(&mut **tx)
    .await?;
    let restored = restore_from_duplicate(&mut **tx, source_type, source_id).await?;
    let Some((own, Some(kept))) = retired.filter(|_| restored) else {
        return Ok(restored);
    };
    let Ok(kept) = kept.parse::<Uuid>() else {
        return Ok(restored);
    };
    let visible = |facts: Option<crate::canonical::CanonicalFacts>| facts.map(|f| f.visible);
    let kept_visible = visible(crate::canonical::load_facts(tx, kept).await?);
    let own_visible = visible(crate::canonical::load_facts(tx, own).await?);
    if kept_visible != Some(false) || own_visible != Some(true) {
        return Ok(restored);
    }
    let same = match follow {
        Follow::Matched => true,
        Follow::Recheck(Some(record), bundled) => load_service_entry(tx, kept, bundled)
            .await?
            .is_some_and(|kept| record.same_service(&kept).is_some_and(ServiceMatch::merges)),
        Follow::Recheck(None, _) => false,
    };
    if same && SERVICE_PAIR_MERGE_ENABLED {
        crate::canonical::merge_user_data(tx, kept, own).await?;
    }
    Ok(restored)
}

/// [`restore_from_duplicate`] of a row by id.
async fn restore_from_duplicate_by_id(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    source_type: &str,
) -> Result<bool> {
    let source_id: Option<String> =
        sqlx::query_scalar("SELECT source_id FROM programs WHERE id = $1 AND source_type = $2")
            .bind(id)
            .bind(source_type)
            .fetch_optional(&mut **tx)
            .await?;
    match source_id {
        Some(source_id) => restore_from_duplicate(&mut **tx, source_type, &source_id).await,
        None => Ok(false),
    }
}

/// [`retire_as_duplicate`] of a row by id, tagged with the source whose run
/// retired it. Returns whether the row is now retired behind `target`.
async fn retire_row_as_duplicate(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    target: Uuid,
    by: &str,
) -> Result<bool> {
    sqlx::query(
        "UPDATE programs SET is_active = false, \
             retired_at = CASE WHEN is_active OR retired_at IS NULL THEN now() ELSE retired_at END, \
             retirement_reason = 'duplicate', \
             normalized_payload = COALESCE(normalized_payload, '{}'::jsonb) \
                 || jsonb_build_object('duplicate_of', $2::text, 'duplicate_by', $3::text), \
             updated_at = now() \
         WHERE id = $1 \
           AND (is_active OR retirement_reason IN ('expired', 'source_removed', 'duplicate')) \
           AND (is_active OR retirement_reason <> 'duplicate' \
                OR normalized_payload->>'duplicate_of' IS DISTINCT FROM $2::text)",
    )
    .bind(id)
    .bind(target.to_string())
    .bind(by)
    .execute(&mut **tx)
    .await?;
    let retired: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM programs WHERE id = $1 AND NOT is_active \
           AND retirement_reason = 'duplicate' AND normalized_payload->>'duplicate_of' = $2)",
    )
    .bind(id)
    .bind(target.to_string())
    .fetch_one(&mut **tx)
    .await?;
    Ok(retired)
}

/// Retire a welfare row as a duplicate of `target`. Live rows and automatic
/// closures (`expired`, `source_removed`, which ingestion may reopen) are
/// tagged; operator holds are never touched. A row already retired for the
/// same target is not rewritten.
async fn retire_as_duplicate(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    source_name: &str,
    source_id: &str,
    target: Uuid,
) -> Result<()> {
    sqlx::query(
        "UPDATE programs SET is_active = false, \
             retired_at = CASE WHEN is_active OR retired_at IS NULL THEN now() ELSE retired_at END, \
             retirement_reason = 'duplicate', \
             normalized_payload = COALESCE(normalized_payload, '{}'::jsonb) \
                 || jsonb_build_object('duplicate_of', $3::text, 'duplicate_by', $1::text), \
             updated_at = now() \
         WHERE source_type = $1 AND source_id = $2 \
           AND (is_active OR retirement_reason IN ('expired', 'source_removed', 'duplicate')) \
           AND (is_active OR retirement_reason <> 'duplicate' \
                OR normalized_payload->>'duplicate_of' IS DISTINCT FROM $3::text)",
    )
    .bind(source_name)
    .bind(source_id)
    .bind(target.to_string())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Whether users saved, follow or are applying to a listed row. While their
/// data does not move to the kept row ([`TITLE_MERGE_ENABLED`]), such a copy
/// stays listed: retiring it would empty their bookmark and silence its
/// deadline alert. A row already retired is not brought back.
async fn saved_by_users(pool: &PgPool, source_name: &str, source_id: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM programs p \
          WHERE p.source_type = $1 AND p.source_id = $2 AND p.is_active \
            AND (EXISTS (SELECT 1 FROM user_bookmarks u WHERE u.program_id = p.id) \
              OR EXISTS (SELECT 1 FROM alert_subscriptions u WHERE u.program_id = p.id) \
              OR EXISTS (SELECT 1 FROM user_program_states u WHERE u.program_id = p.id) \
              OR EXISTS (SELECT 1 FROM application_preparations u WHERE u.program_id = p.id) \
              OR EXISTS (SELECT 1 FROM application_journeys u WHERE u.program_id = p.id)))",
    )
    .bind(source_name)
    .bind(source_id)
    .fetch_one(pool)
    .await?)
}

/// Undo [`retire_as_duplicate`]. A row whose own window ended (or whose
/// status is closed) while it was hidden comes back as `expired`, which a
/// later fresh fetch with a new window reopens like any other expiry.
/// Users' data moved to the winner when the row was retired
/// (`canonical::merge_user_data`) stays on the winner: the restored row
/// starts with none, and no merge is undone. Returns whether the row became
/// active.
async fn restore_from_duplicate<'e, E: sqlx::PgExecutor<'e>>(
    executor: E,
    source_name: &str,
    source_id: &str,
) -> Result<bool> {
    let restored: Option<bool> = sqlx::query_scalar(&format!(
        "WITH r AS ( \
             SELECT p.id, p.program_status <> 'closed' AND {unexpired} AS open \
             FROM programs p \
             WHERE source_type = $1 AND source_id = $2 AND NOT is_active \
               AND retirement_reason = 'duplicate' AND normalized_payload ? 'duplicate_of' \
         ) \
         UPDATE programs p SET is_active = r.open, \
             program_status = CASE WHEN r.open THEN p.program_status ELSE 'closed' END, \
             retirement_reason = CASE WHEN r.open THEN NULL ELSE 'expired' END, \
             retired_at = CASE WHEN r.open THEN NULL ELSE p.retired_at END, \
             normalized_payload = p.normalized_payload - 'duplicate_of' - 'duplicate_by', \
             updated_at = now() \
         FROM r WHERE p.id = r.id \
         RETURNING p.is_active",
        unexpired = mazimi_core::intake::unexpired_sql("p", "now()")
    ))
    .bind(source_name)
    .bind(source_id)
    .fetch_optional(executor)
    .await?;
    Ok(restored == Some(true))
}

/// Insert or update the catalogue row for one upstream record.
///
/// `search_tsv` is built from title + summary + provider_name with the
/// 'simple' text-search config (no Korean dictionary required); `regions` is
/// cast to TEXT[] explicitly so SQLx knows the target type.
///
/// `is_active` is restored only when a fresh fetch lists a program that was
/// closed automatically (`retirement_reason` expired or source_removed) and
/// the new window is not already closed. Operator holds (manual, or a NULL
/// reason with review_required) are never reopened by ingestion, and a
/// network-free snapshot replay never changes visibility at all.
///
/// `min_age`, `max_age` and the application window keep an admin-approved
/// AI value (`program_ai_field_overrides`) while the incoming raw payload
/// equals the one it was approved against, view counters aside
/// (`ingestion_stable_payload`; a pin written before that key keeps
/// matching the full payload's md5); any other upstream change falls back to
/// the normalizer until a new review. An operator's correction of any field
/// is put back by the trigger `programs_keep_operator_corrections`, as on
/// every other write of the row.
async fn upsert_program<'e, E: sqlx::PgExecutor<'e>>(
    executor: E,
    source_name: &str,
    record: &RawRecord,
    norm: &NormalizedProgram,
    program_status: &str,
    normalizer_version: i32,
    origin: RecordOrigin,
) -> Result<Uuid> {
    let fresh_fetch = origin == RecordOrigin::FreshFetch;
    let program_id: Uuid = sqlx::query_scalar(
        "INSERT INTO programs ( \
             id, program_type, source_type, source_id, \
             title, summary, provider_name, official_url, \
             program_status, application_start_at, application_end_at, \
             min_age, max_age, regions, \
             company_name, benefit_category, provider_kind, \
             raw_payload, normalized_payload, \
             search_tsv, \
             application_method, submission_documents, screening_method, \
             normalizer_version, normalized_at, \
             region_districts, applicant_types, target_groups, \
             target_household_types, target_gender, income_median_bands, \
             age_basis, \
             is_active, last_synced_at, created_at, updated_at \
         ) VALUES ( \
             $1,  $2,  $3,  $4, \
             $5,  $6,  $7,  $8, \
             $9,  $10, $11, \
             $12, $13, $14::text[], \
             $15, $16, $17, \
             $18, $19, \
             to_tsvector('simple', \
                 coalesce($5, '') || ' ' || \
                 coalesce($6, '') || ' ' || \
                 coalesce($7, '') \
             ), \
             $20, $21, $22, \
             $23, now(), \
             $25::text[], $26::text[], $27::text[], \
             $28::text[], $29, $30::text[], \
             $32, \
             true, now(), now(), now() \
         ) \
         ON CONFLICT (source_type, source_id) DO UPDATE SET \
             program_type          = EXCLUDED.program_type, \
             title                 = EXCLUDED.title, \
             summary               = EXCLUDED.summary, \
             provider_name         = EXCLUDED.provider_name, \
             official_url          = EXCLUDED.official_url, \
             program_status        = EXCLUDED.program_status, \
             application_start_at  = COALESCE((SELECT o.timestamp_value FROM program_ai_field_overrides o WHERE o.program_id = programs.id AND o.field = 'application_start_at' AND o.raw_payload_md5 IN (md5(ingestion_stable_payload(EXCLUDED.source_type, EXCLUDED.raw_payload)::text), md5(EXCLUDED.raw_payload::text))), EXCLUDED.application_start_at), \
             application_end_at    = COALESCE((SELECT o.timestamp_value FROM program_ai_field_overrides o WHERE o.program_id = programs.id AND o.field = 'application_end_at' AND o.raw_payload_md5 IN (md5(ingestion_stable_payload(EXCLUDED.source_type, EXCLUDED.raw_payload)::text), md5(EXCLUDED.raw_payload::text))), EXCLUDED.application_end_at), \
             min_age               = COALESCE((SELECT o.int_value FROM program_ai_field_overrides o WHERE o.program_id = programs.id AND o.field = 'min_age' AND o.raw_payload_md5 IN (md5(ingestion_stable_payload(EXCLUDED.source_type, EXCLUDED.raw_payload)::text), md5(EXCLUDED.raw_payload::text))), EXCLUDED.min_age), \
             max_age               = COALESCE((SELECT o.int_value FROM program_ai_field_overrides o WHERE o.program_id = programs.id AND o.field = 'max_age' AND o.raw_payload_md5 IN (md5(ingestion_stable_payload(EXCLUDED.source_type, EXCLUDED.raw_payload)::text), md5(EXCLUDED.raw_payload::text))), EXCLUDED.max_age), \
             regions               = EXCLUDED.regions, \
             company_name          = EXCLUDED.company_name, \
             benefit_category      = EXCLUDED.benefit_category, \
             provider_kind         = EXCLUDED.provider_kind, \
             raw_payload           = CASE WHEN EXCLUDED.source_type IN ('gov_benefits', 'national_welfare') \
                      AND jsonb_typeof(EXCLUDED.raw_payload) = 'object' AND NOT (EXCLUDED.raw_payload ? 'detail') \
                      AND jsonb_typeof(programs.raw_payload) = 'object' AND programs.raw_payload ? 'detail' \
                 THEN EXCLUDED.raw_payload || jsonb_build_object('detail', programs.raw_payload->'detail') \
                 ELSE EXCLUDED.raw_payload END, \
             normalized_payload    = EXCLUDED.normalized_payload || CASE \
                 WHEN programs.retirement_reason = 'duplicate' AND programs.normalized_payload ? 'duplicate_of' \
                 THEN jsonb_build_object('duplicate_of', programs.normalized_payload->'duplicate_of') \
                 ELSE '{}'::jsonb END || CASE \
                 WHEN programs.retirement_reason = 'provider_withdrawn' AND programs.normalized_payload ? 'superseded_by' \
                 THEN jsonb_build_object('superseded_by', programs.normalized_payload->'superseded_by') \
                 ELSE '{}'::jsonb END, \
             search_tsv            = EXCLUDED.search_tsv, \
             application_method    = EXCLUDED.application_method, \
             submission_documents  = CASE WHEN $31 THEN programs.submission_documents \
                                          ELSE EXCLUDED.submission_documents END, \
             screening_method      = EXCLUDED.screening_method, \
             normalizer_version     = EXCLUDED.normalizer_version, \
             normalized_at          = EXCLUDED.normalized_at, \
             region_districts       = EXCLUDED.region_districts, \
             applicant_types        = EXCLUDED.applicant_types, \
             target_groups          = EXCLUDED.target_groups, \
             target_household_types = EXCLUDED.target_household_types, \
             target_gender          = EXCLUDED.target_gender, \
             income_median_bands    = EXCLUDED.income_median_bands, \
             age_basis              = EXCLUDED.age_basis, \
             is_active = CASE \
                 WHEN $24 AND NOT programs.is_active \
                      AND programs.retirement_reason IN ('expired', 'source_removed') \
                 THEN EXCLUDED.program_status <> 'closed' \
                 ELSE programs.is_active END, \
             retired_at = CASE \
                 WHEN $24 AND NOT programs.is_active \
                      AND programs.retirement_reason IN ('expired', 'source_removed') \
                      AND EXCLUDED.program_status <> 'closed' \
                 THEN NULL ELSE programs.retired_at END, \
             retirement_reason = CASE \
                 WHEN $24 AND NOT programs.is_active \
                      AND programs.retirement_reason IN ('expired', 'source_removed') \
                      AND EXCLUDED.program_status <> 'closed' \
                 THEN NULL ELSE programs.retirement_reason END, \
             source_missing_runs   = CASE WHEN $24 THEN 0 ELSE programs.source_missing_runs END, \
             source_missing_since  = CASE WHEN $24 THEN NULL ELSE programs.source_missing_since END, \
             last_synced_at        = now(), \
             updated_at            = now() \
         RETURNING id",
    )
    .bind(Uuid::new_v4()) // $1  id
    .bind(&norm.program_type) // $2  program_type
    .bind(source_name) // $3  source_type
    .bind(&record.source_id) // $4  source_id
    .bind(&norm.title) // $5  title
    .bind(&norm.summary) // $6  summary
    .bind(&norm.provider_name) // $7  provider_name
    .bind(&norm.official_url) // $8  official_url
    .bind(program_status) // $9  program_status
    .bind(norm.application_start_at) // $10 application_start_at
    .bind(norm.application_end_at) // $11 application_end_at
    .bind(norm.min_age) // $12 min_age
    .bind(norm.max_age) // $13 max_age
    .bind(&norm.regions) // $14 regions  (Vec<String> → text[])
    .bind(&norm.company_name) // $15 company_name
    .bind(&norm.benefit_category) // $16 benefit_category
    .bind(&norm.provider_kind) // $17 provider_kind
    .bind(&record.payload) // $18 raw_payload
    .bind(stored_payload(norm)) // $19 normalized_payload
    .bind(&norm.application_method) // $20 application_method
    .bind(&norm.submission_documents) // $21 submission_documents
    .bind(&norm.screening_method) // $22 screening_method
    .bind(normalizer_version) // $23 normalizer_version
    .bind(fresh_fetch) // $24 restore automatic closures only on a live fetch
    .bind(&norm.region_districts) // $25
    .bind(&norm.applicant_types) // $26
    .bind(&norm.target_groups) // $27
    .bind(&norm.target_household_types) // $28
    .bind(&norm.target_gender) // $29
    .bind(&norm.income_median_bands) // $30
    .bind(norm.keep_stored_submission_documents) // $31
    .bind(&norm.age_basis) // $32
    .fetch_one(executor)
    .await?;
    Ok(program_id)
}

/// A deterministic rejection (contract violation in the upstream payload) of
/// a record that has no programme row can neither hide nor corrupt anything a
/// user sees: there is nothing to update. Such records (for example
/// youth_center `20260422005400212868`, whose application window is
/// inverted) are quarantined: counted in the run, never alerted on, so a real
/// rejection of a published programme or a transient failure stays visible.
/// A lookup error keeps the conservative, visible outcome.
async fn quarantines_rejection(pool: &PgPool, source_name: &str, source_id: &str) -> bool {
    match sqlx::query_scalar::<_, bool>(
        "SELECT NOT EXISTS (SELECT 1 FROM programs WHERE source_type = $1 AND source_id = $2)",
    )
    .bind(source_name)
    .bind(source_id)
    .fetch_one(pool)
    .await
    {
        Ok(quarantine) => quarantine,
        Err(error) => {
            warn!(source = source_name, error = %error, "quarantine lookup failed; counting as rejected");
            false
        }
    }
}

async fn mark_snapshot_normalized(
    pool: &PgPool,
    source_name: &str,
    source_id: &str,
    version: i32,
) -> Result<()> {
    sqlx::query(
        "UPDATE source_snapshots \
         SET normalizer_version = $3, normalized_at = now() \
         WHERE source_name = $1 AND source_id = $2",
    )
    .bind(source_name)
    .bind(source_id)
    .bind(version)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, serde::Serialize)]
pub struct SourceRenormalizationSummary {
    pub source_name: String,
    pub normalizer_version: i32,
    pub selected: usize,
    pub renormalized: usize,
    pub failed: usize,
    /// Deterministic rejections of snapshots that never had a programme row.
    pub quarantined: usize,
    pub skipped: usize,
}

#[derive(Debug, Default, serde::Serialize)]
pub struct RenormalizationSummary {
    pub selected: usize,
    pub renormalized: usize,
    pub failed: usize,
    pub quarantined: usize,
    pub skipped: usize,
    pub sources: Vec<SourceRenormalizationSummary>,
}

/// Replay retained raw payloads whose applied normalizer version is stale.
/// No upstream HTTP request is made. A global limit keeps the command bounded;
/// running it again safely continues from the remaining snapshots.
pub async fn renormalize_stored_snapshots(
    pool: &PgPool,
    source_filter: Option<&str>,
    limit: usize,
) -> Result<RenormalizationSummary> {
    replay_snapshots(pool, source_filter, limit, false, None).await
}

/// Reprocess only stale rows visible in the current catalogue. Historical,
/// withheld and future records keep their original normalizer versions.
pub async fn renormalize_current_snapshots(
    pool: &PgPool,
    source_filter: Option<&str>,
    limit: usize,
) -> Result<RenormalizationSummary> {
    replay_snapshots(pool, source_filter, limit, true, None).await
}

fn stale_snapshots_sql(current_only: bool) -> String {
    let scope = if current_only {
        format!(
            "AND EXISTS (SELECT 1 FROM current_programs p
                WHERE p.source_type=s.source_name AND p.source_id=s.source_id AND {})",
            mazimi_core::currently_available_sql("p.", "now()")
        )
    } else {
        String::new()
    };
    format!(
        "SELECT s.source_id, s.content_hash, s.raw_payload
           FROM source_snapshots s
          WHERE s.source_name = $1 AND s.normalizer_version < $2 {scope}
            AND ($4::uuid[] IS NULL OR (s.id = ANY($4) AND s.normalizer_version > 0))
          ORDER BY s.fetched_at, s.source_id LIMIT $3"
    )
}

async fn replay_snapshots(
    pool: &PgPool,
    source_filter: Option<&str>,
    limit: usize,
    current_only: bool,
    selected_ids: Option<&[Uuid]>,
) -> Result<RenormalizationSummary> {
    anyhow::ensure!(
        (1..=100_000).contains(&limit),
        "renormalization limit must be between 1 and 100000"
    );

    let source_filter = source_filter
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let source_names: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT source_name \
         FROM source_snapshots \
         WHERE ($1::text IS NULL OR source_name = $1) \
         ORDER BY source_name",
    )
    .bind(source_filter)
    .fetch_all(pool)
    .await?;

    let mut summary = RenormalizationSummary::default();
    let selection = stale_snapshots_sql(current_only);
    let mut remaining = limit;

    for source_name in source_names {
        if remaining == 0 {
            break;
        }

        let version = normalizer_version(&source_name);
        let stored: Vec<(String, String, serde_json::Value)> = sqlx::query_as(&selection)
            .bind(&source_name)
            .bind(version)
            .bind(remaining as i64)
            .bind(selected_ids)
            .fetch_all(pool)
            .await?;
        if stored.is_empty() {
            continue;
        }

        let records: Vec<RawRecord> = stored
            .into_iter()
            .map(|(source_id, content_hash, payload)| RawRecord {
                source_id,
                content_hash,
                payload,
            })
            .collect();
        remaining -= records.len();

        // A replay changes no row's listing and stores the payloads the rows
        // already hold: the stored rows are the bundle count, as in the
        // 보조금24 run.
        let caches = load_dedup_caches_for_batch(pool, &source_name, &[]).await;

        // URL-sharing detection must consider all retained youth records, not
        // only the limited stale page, or a replay could reintroduce a known
        // copy-pasted deep link.
        let shared_youth_center_ref_urls = if source_name == "youth_center" {
            let all_payloads: Vec<(String, String, serde_json::Value)> = sqlx::query_as(
                "SELECT source_id, content_hash, raw_payload \
                 FROM source_snapshots WHERE source_name = 'youth_center'",
            )
            .fetch_all(pool)
            .await?;
            let all_records: Vec<RawRecord> = all_payloads
                .into_iter()
                .map(|(source_id, content_hash, payload)| RawRecord {
                    source_id,
                    content_hash,
                    payload,
                })
                .collect();
            collect_shared_youth_center_ref_urls(&all_records)
        } else {
            HashSet::new()
        };

        let run_id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO ingestion_runs ( \
                 id, source_name, status, started_at, normalizer_version, run_kind \
             ) VALUES ($1, $2, 'running', now(), $3, 'renormalization')",
        )
        .bind(run_id)
        .bind(&source_name)
        .bind(version)
        .execute(pool)
        .await?;

        let mut stats = ProcessingStats {
            total: records.len(),
            ..ProcessingStats::default()
        };
        for chunk in records.chunks(4) {
            let results = futures_util::future::join_all(chunk.iter().map(|record| {
                process_record(
                    pool,
                    &source_name,
                    run_id,
                    record,
                    &caches,
                    &shared_youth_center_ref_urls,
                    RecordOrigin::StoredSnapshot,
                )
            }))
            .await;
            for (record, result) in chunk.iter().zip(results) {
                match result {
                    Ok(ProcessOutcome::Renormalized) => stats.renormalized += 1,
                    Ok(ProcessOutcome::Changed) => stats.changed += 1,
                    Ok(ProcessOutcome::Unchanged) => {}
                    Err(error) => {
                        let item_status = if is_rejection(&error)
                            && quarantines_rejection(pool, &source_name, &record.source_id).await
                        {
                            stats.quarantined += 1;
                            "quarantined"
                        } else {
                            stats.failed += 1;
                            "failed"
                        };
                        warn!(
                            source = source_name,
                            source_id = %record.source_id,
                            outcome = item_status,
                            error = %error,
                            "stored snapshot renormalization did not complete"
                        );
                        // The replay incident settles from these rows
                        // (`settle_renormalization_partial`); a lost row is
                        // logged, and the settle check then falls back to
                        // every stale snapshot of the source.
                        if let Err(audit_error) = sqlx::query(
                            "INSERT INTO ingestion_items ( \
                             id, run_id, source_id, status, error_message, created_at \
                         ) VALUES ($1, $2, $3, $4, $5, now()) \
                         ON CONFLICT (run_id, source_id) DO UPDATE \
                             SET status = EXCLUDED.status, error_message = EXCLUDED.error_message",
                        )
                        .bind(Uuid::new_v4())
                        .bind(run_id)
                        .bind(&record.source_id)
                        .bind(item_status)
                        .bind(persisted_error(&error))
                        .execute(pool)
                        .await
                        {
                            warn!(source = source_name, source_id = %record.source_id,
                                error = %audit_error, "failed to record the replay item");
                        }
                    }
                }
            }
        }

        let skipped = stats
            .total
            .saturating_sub(stats.renormalized + stats.changed + stats.failed + stats.quarantined);
        sqlx::query(
            "UPDATE ingestion_runs \
             SET status = CASE WHEN $5 > 0 THEN 'failed' ELSE 'success' END, \
                 error_message = CASE WHEN $5 > 0 THEN 'One or more stored records were rejected' ELSE NULL END, \
                 finished_at = now(), total_fetched = $2, \
                 total_changed = $3, total_renormalized = $4, total_failed = $5, \
                 total_quarantined = $6 \
             WHERE id = $1",
        )
        .bind(run_id)
        .bind(stats.total as i32)
        .bind(stats.changed as i32)
        .bind(stats.renormalized as i32)
        .bind(stats.failed as i32)
        .bind(stats.quarantined as i32)
        .execute(pool)
        .await?;

        let fingerprint = format!("renormalization_partial:{source_name}");
        if stats.failed > 0 {
            let run_id_text = run_id.to_string();
            if let Err(event_error) = operations::record_event(
                pool,
                &EventCommand {
                    fingerprint: &fingerprint,
                    severity: Severity::Warning,
                    component: "normalization",
                    event_type: "stored_snapshot_renormalization_partial",
                    subject_type: Some("ingestion_run"),
                    subject_id: Some(&run_id_text),
                    message: "Stored snapshot re-normalization completed with rejected records",
                    details: serde_json::json!({
                        "source": source_name,
                        "selected": stats.total,
                        "failed": stats.failed
                    }),
                },
            )
            .await
            {
                warn!(source = source_name, error = %event_error, "failed to record renormalization incident");
            }
        } else if let Err(event_error) = operations::resolve_event(
            pool,
            &fingerprint,
            None,
            Some(&format!(
                "stored snapshot re-normalization recovered; {} deterministic upstream \
                 defect(s) without a programme row quarantined",
                stats.quarantined
            )),
        )
        .await
        {
            warn!(source = source_name, error = %event_error, "failed to resolve renormalization incident");
        }

        summary.selected += stats.total;
        summary.renormalized += stats.renormalized;
        summary.failed += stats.failed;
        summary.quarantined += stats.quarantined;
        summary.skipped += skipped;
        summary.sources.push(SourceRenormalizationSummary {
            source_name,
            normalizer_version: version,
            selected: stats.total,
            renormalized: stats.renormalized,
            failed: stats.failed,
            quarantined: stats.quarantined,
            skipped,
        });
    }

    Ok(summary)
}

// ── Normalization ─────────────────────────────────────────────────────────────

#[derive(Debug, Default, serde::Serialize)]
pub struct NormalizedProgram {
    pub program_type: String,
    pub title: String,
    pub summary: Option<String>,
    pub provider_name: Option<String>,
    /// Brand/company shown as the benefit provider when explicitly known.
    pub company_name: Option<String>,
    /// Domain category of the benefit, independent from provider origin.
    pub benefit_category: Option<String>,
    /// Origin classification: corporate, government, municipality, etc.
    pub provider_kind: Option<String>,
    pub official_url: Option<String>,
    pub application_start_at: Option<chrono::DateTime<Utc>>,
    pub application_end_at: Option<chrono::DateTime<Utc>>,
    pub min_age: Option<i32>,
    pub max_age: Option<i32>,
    pub regions: Vec<String>,
    /// Every dated round the source states, when more than one
    /// (`normalized_payload.application_rounds`); the window columns hold
    /// the current one, and the daily step moves them to the next round
    /// when one ends ([`crate::data_maintenance`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application_rounds: Option<Vec<ApplicationRound>>,
    /// The day the notice counts age on, when it states one
    /// (`programs.age_basis`, [`mazimi_core::models::NoticeAgeBasis`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_basis: Option<String>,
    /// 신청 방법 안내 텍스트 (신청 가이드 카드용)
    pub application_method: Option<String>,
    /// 제출 서류 안내 텍스트 (신청 가이드 카드용)
    pub submission_documents: Option<String>,
    /// The record came without its documents field: 보조금24 keeps 구비서류
    /// in the side-data detail row, which a failed or partial serviceDetail
    /// read leaves out. The stored `submission_documents` is kept instead of
    /// being blanked (`raw_payload` is still replaced, so the documents
    /// citation, which needs the text in the stored payload, is not shown).
    #[serde(skip)]
    pub keep_stored_submission_documents: bool,
    /// 심사 방법 안내 텍스트 (신청 가이드 카드용)
    pub screening_method: Option<String>,
    /// Intake status the source itself declares (온통청년 `aplyPrdSeCd`).
    /// When set it replaces the date-derived status on every sync, so it
    /// follows the source in both directions. `None`: the dates decide.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_status: Option<&'static str>,
    /// The source's own business period: an application window equal to it is
    /// no deadline ([`mazimi_core::intake`]).
    #[serde(skip)]
    pub business_period: Option<(NaiveDate, NaiveDate)>,
    /// Current 법정동 시군구 codes the residence scope is limited to
    /// (`programs.region_districts`); see [`crate::regions::Scope`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region_districts: Option<Vec<String>>,
    /// Why the residence scope was resolved as it was, when not from one
    /// plain field ([`crate::regions::Scope::note`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope_note: Option<&'static str>,
    /// Who may apply: individual, household, small_business, organization
    /// (`programs.applicant_types`). `None`: the source does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applicant_types: Option<Vec<String>>,
    /// The personal characteristics a programme is limited to, any of which
    /// qualifies (`programs.target_groups`). `None`: no restriction stated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_groups: Option<Vec<String>>,
    /// The household types a programme is limited to, any of which qualifies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_household_types: Option<Vec<String>>,
    /// "male" or "female" when only one is eligible.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_gender: Option<String>,
    /// Accepted 기준 중위소득 bands, when not all of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub income_median_bands: Option<Vec<String>>,
    /// Profile `enrollment_status` values the programme requires; read by the
    /// structural check from `normalized_payload.enrollment_statuses`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enrollment_statuses: Option<Vec<String>>,
    /// The youth source's coded conditions, for display and audit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub youth_conditions: Option<crate::eligibility_codes::YouthConditions>,
    /// What the notice text adds to, or holds against, the codes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eligibility_text: Option<mazimi_core::eligibility_text::EligibilityText>,
    /// What the consistency gate found ([`crate::gate`]): the source's value
    /// beside what contradicts it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub gate: Vec<crate::gate::Finding>,
    /// The source's own ages, before anything read in the text changes
    /// `min_age` and `max_age`.
    #[serde(skip)]
    pub source_ages: mazimi_core::eligibility_text::AgeBand,
    /// Hard-filter conditions compiled from source codes; written to
    /// `eligibility_rules` by [`sync_source_rule`], not stored here.
    #[serde(skip)]
    pub source_rule_conditions: Vec<serde_json::Value>,
    /// The housing facts of a 공공주택 모집공고 (`normalized_payload.housing`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub housing: Option<crate::sources::myhome_notice::HousingNotice>,
}

/// `programs.normalized_payload`. An age the source gives stays in it also
/// where the text took it off the row: an operator's correction is held
/// against what the source says (`programs_keep_operator_corrections`), and
/// would end as agreed when only this reading comes to agree with it.
fn stored_payload(norm: &NormalizedProgram) -> Option<serde_json::Value> {
    let mut payload = serde_json::to_value(norm).ok()?;
    for (end, served, source) in [
        ("min_age", norm.min_age, norm.source_ages.min),
        ("max_age", norm.max_age, norm.source_ages.max),
    ] {
        payload[end] = serde_json::json!(served.or(source));
    }
    Some(payload)
}

/// The `program_status` a normalized record is stored with, when it stores
/// its own parsed window.
fn program_status_for(norm: &NormalizedProgram) -> &'static str {
    program_status_with(norm, norm.application_start_at, norm.application_end_at)
}

/// The source's own intake status, else the status of the window the row
/// will actually store (which an approved AI override may replace).
fn program_status_with(
    norm: &NormalizedProgram,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
) -> &'static str {
    norm.source_status
        .unwrap_or_else(|| compute_program_status(norm.business_period, start, end))
}

#[cfg(test)]
mod held_business_period_tests {
    use super::*;

    /// A re-ingested business year stays open for its source until May; an
    /// application window of its own closes at its end.
    #[test]
    fn a_business_period_is_held_over_the_new_year() {
        let day = |text: &str| -> NaiveDate { text.parse().unwrap() };
        let status = |now: &str, start: &str, end: &str| {
            status_on(
                now.parse().unwrap(),
                Some((day("2026-03-01"), day("2026-12-31"))),
                Some(kst_start_of_day(day(start))),
                Some(kst_end_of_day(day(end))),
            )
        };
        let after = "2026-12-31T15:10:00Z";
        assert_eq!(status(after, "2026-01-01", "2026-12-31"), "active");
        assert_eq!(status(after, "2026-03-01", "2026-12-31"), "active");
        assert_eq!(status(after, "2026-02-01", "2026-12-31"), "closed");
        assert_eq!(status(after, "2026-03-01", "2026-12-30"), "closed");
        let may = "2027-04-30T15:00:00Z";
        assert_eq!(status(may, "2026-01-01", "2026-12-31"), "closed");
    }
}

#[cfg(test)]
mod normalization_golden_tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    struct GoldenCase {
        name: String,
        source_name: String,
        source_id: String,
        normalizer_version: i32,
        raw: serde_json::Value,
        expected: serde_json::Value,
        /// The compiled source-code rule conditions, which `expected` does
        /// not carry (`source_rule_conditions` is not serialised): pinned
        /// where a case exercises them, so a compiler change is reviewed.
        #[serde(default)]
        expected_source_rules: Option<serde_json::Value>,
    }

    #[test]
    fn source_normalizers_match_reviewed_golden_outputs() {
        let cases: Vec<GoldenCase> = serde_json::from_str(include_str!(
            "../tests/fixtures/normalization_golden_cases.json"
        ))
        .expect("golden fixture must be valid JSON");

        assert!(!cases.is_empty(), "at least one golden case is required");
        for case in cases {
            assert_eq!(
                normalizer_version(&case.source_name),
                case.normalizer_version,
                "{} has an unreviewed normalizer version",
                case.name
            );
            let mut normalized = normalize(
                &case.source_name,
                &case.source_id,
                &case.raw,
                &HashSet::new(),
            );
            validate_normalized_program(&mut normalized)
                .expect("golden output must satisfy the storage contract");
            let rules = serde_json::Value::from(normalized.source_rule_conditions.clone());
            // GOLDEN_PRINT_RULES=1 prints each case's outputs, to review a
            // version bump before writing them into the fixture.
            if std::env::var_os("GOLDEN_PRINT_RULES").is_some() {
                eprintln!("RULES {} {}", case.name, rules);
            }
            if let Some(expected) = &case.expected_source_rules {
                assert_eq!(&rules, expected, "golden rule mismatch: {}", case.name);
            }
            let actual =
                serde_json::to_value(normalized).expect("normalized output must serialize");
            if std::env::var_os("GOLDEN_PRINT_RULES").is_some() {
                eprintln!("ACTUAL {} {}", case.name, actual);
            }
            assert_eq!(actual, case.expected, "golden mismatch: {}", case.name);
        }
    }

    /// One real record of each kind the consistency gate ([`crate::gate`])
    /// changes, through the normaliser: a call into the gate that is lost
    /// fails here. `expect`: values of the stored form, `null` for none;
    /// `check`: the finding; `children_from`: the number the rule asks for.
    #[test]
    fn the_gate_is_part_of_the_normaliser() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../tests/fixtures/gate_cases.json")).unwrap();
        for case in &cases {
            let item = case["item"].as_str().unwrap();
            let norm = normalize(
                case["source"].as_str().unwrap(),
                "case",
                &case["raw"],
                &HashSet::new(),
            );
            let children = norm
                .source_rule_conditions
                .iter()
                .find(|rule| rule["field"] == "children_count" && rule["value"] != 1)
                .map_or(serde_json::Value::Null, |rule| rule["value"].clone());
            let checks: Vec<_> = norm.gate.iter().map(|f| f.check.to_string()).collect();
            let stored = serde_json::to_value(&norm).unwrap();
            for (field, expected) in case["expect"].as_object().unwrap() {
                match field.as_str() {
                    "check" => assert!(checks.iter().any(|c| expected == c), "{item}: {checks:?}"),
                    "children_from" => assert_eq!(&children, expected, "{item}"),
                    "stated_ages" => {
                        let ages = &stored["eligibility_text"]["age"]["stated"];
                        assert_eq!(ages, expected, "{item}");
                    }
                    _ => assert_eq!(&stored[field], expected, "{item}: {field}"),
                }
            }
        }
    }

    #[test]
    fn guide_texts_are_capped_for_every_source() {
        let long = "가".repeat(MAX_GUIDE_TEXT_CHARS + 10);
        let mut program = normalize(
            "gov_benefits",
            "x",
            &serde_json::json!({"서비스명": "x", "서비스목적요약": long, "신청방법": long}),
            &HashSet::new(),
        );
        validate_normalized_program(&mut program).unwrap();
        assert_eq!(
            program.summary.unwrap().chars().count(),
            MAX_GUIDE_TEXT_CHARS
        );
        assert_eq!(
            program.application_method.unwrap().chars().count(),
            MAX_GUIDE_TEXT_CHARS
        );
    }

    #[test]
    fn youth_age_sentinels_become_unknown() {
        assert_eq!(parse_youth_age(Some("0")), None);
        assert_eq!(parse_youth_age(Some("999")), None);
        assert_eq!(parse_youth_age(Some("19")), Some(19));
    }

    /// 16 Incheon rows were entered as 34–99: the youth upper bound typed as
    /// the minimum (db60197a, 천원의 아침밥 for university students).
    #[test]
    fn a_youth_band_that_starts_where_youth_ends_states_no_age() {
        let norm = |min: &str, max: &str, text: &str| {
            let raw = serde_json::json!({"plcyNm": "x", "sprtTrgtAgeLmtYn": "Y",
                "sprtTrgtMinAge": min, "sprtTrgtMaxAge": max, "addAplyQlfcCndCn": text});
            normalize("youth_center", "p", &raw, &HashSet::new())
        };
        let entry_error = norm("34", "99", "인천시 관내 소재 대학의 재학생");
        assert_eq!((entry_error.min_age, entry_error.max_age), (None, None));
        assert!(entry_error.eligibility_text.is_none());

        // The row's own text is all that is left. cf70e979, 5562fd85: the age
        // is one group's, and the others have none, so no limit is served.
        for (text, band) in [
            (
                "◉ 소득기준\r\n - (청년) 신청일 기준 만18세~39세이하로 연소득 5천만원 이하\r\n - (청년 외) 연소득 6천만원 이하(기혼자는 부부합산임)\r\n - (신혼부부) 신청일 기준 혼인신고일 7년이내인 부부, 부부합산 연소득 7천5백만원 이하",
                (Some(18), Some(39)),
            ),
            (
                "-  청년: 무주택자인 미혼 청년(대학생, 대학 또는 고등학교 졸업하거나 중퇴 후 2년 이내인 취업준비생, 19세 이상 39세 이하)\r\n ․ 1순위: 수급자, 한부모가족, 자립준비청년 등\r\n-  신혼: 무주택 세대구성원으로서 (예비)신혼부부, 6세 이하 자녀가 있는 혼인가구 등",
                (Some(19), Some(39)),
            ),
        ] {
            let row = norm("34", "99", text);
            assert_eq!((row.min_age, row.max_age), (None, None));
            let age = row.eligibility_text.and_then(|t| t.age).expect("stated");
            assert_eq!(age.coded, None);
            assert_eq!(
                age.stated,
                [mazimi_core::eligibility_text::AgeBand {
                    min: band.0,
                    max: band.1
                }]
            );
            assert!(age.other_routes, "{text}");
        }
        // Everybody's: the only entry, or a condition among others.
        for text in [
            "- 만 18세 ~ 39세 미취업 청년",
            "- (나이) 만 18세 ~ 39세\r\n- (소득) 기준중위소득 150% 이하",
        ] {
            let row = norm("34", "99", text);
            assert_eq!((row.min_age, row.max_age), (Some(18), Some(39)), "{text}");
        }

        // Real bands: 34–39 (ae89b350), 35–39, 40–49, 30–45, 1–99, 19–99.
        for (min, max) in [
            (34, 39),
            (35, 39),
            (40, 49),
            (30, 45),
            (1, 99),
            (19, 99),
            (33, 99),
        ] {
            let row = norm(&min.to_string(), &max.to_string(), "");
            assert_eq!((row.min_age, row.max_age), (Some(min), Some(max)));
        }
    }

    #[test]
    fn financial_support_is_not_confused_with_education_or_item_lending() {
        for title in [
            "청년내일저축계좌",
            "대학생 학자금 대출이자 지원",
            "청년 전세보증금 반환보증 보증료 지원",
            "기쁨두배통장",
        ] {
            assert!(is_financial_support_title(title), "{title}");
        }
        for title in [
            "청년 금융교육",
            "저축과 대출 특강",
            "채무조정 상담",
            "도서대출 서비스",
            "장난감 대출",
            "취업 장려금",
            "미래인재 장학금",
        ] {
            assert!(!is_financial_support_title(title), "{title}");
        }
    }

    #[test]
    fn scholarship_loans_need_product_evidence_not_just_a_loan_reference() {
        for (kind, name, expected) in [
            (
                "학자금",
                "제대군인대부지원(나라사랑대출)",
                "financial_product",
            ),
            ("학자금", "군인 자녀 대학 학자금 대부", "financial_product"),
            ("학자금", "취업 후 상환 학자금대출", "financial_product"),
            ("학자금", "생활안정자금 융자", "financial_product"),
            ("학자금", "대여학자금", "financial_product"),
            ("학자금", "학자금 대출이자 지원", "scholarship"),
            ("학자금", "학자금 대출 상환 지원", "scholarship"),
            ("학자금", "도전인재 장학금", "scholarship"),
            ("장학금", "학자금대출 원금상환", "scholarship"),
            ("학자금대출", "대출 이자 지원", "scholarship"),
            ("학자금대출", "대학생 지원", "financial_product"),
        ] {
            let row = serde_json::json!({"상품구분": kind, "상품명": name,
                "운영기관명": "교육재단", "지원내역 상세내용": "기존 학자금대출 내역 확인"});
            let norm = normalize_scholarship(&row);
            assert_eq!(norm.program_type, expected, "{kind} / {name}");
            assert_eq!(norm.benefit_category.as_deref(), Some(expected));
        }
    }

    #[test]
    fn government_awards_do_not_require_an_audience_keyword() {
        for (name, support, summary, expected) in [
            (
                "국비유학생 선발 파견",
                "현금(장학금)",
                "장학금 및 항공료 지원",
                "scholarship",
            ),
            (
                "다자녀가구 등록금 지원",
                "현금",
                "1인당 100만 원",
                "scholarship",
            ),
            (
                "주소 이전 대학생 학자금 지원",
                "현금",
                "시청 홈페이지에서 확인",
                "scholarship",
            ),
            (
                "교육비 지원",
                "현금",
                "대학생에게 대학 등록금 지원",
                "scholarship",
            ),
            (
                "청년 취업 학원비 지원",
                "현금(장학금)",
                "수강료 반값 지원",
                "benefit",
            ),
            ("온라인 강의 지원", "현금(장학금)", "수강권 지급", "benefit"),
            (
                "자격증 취득비 지원",
                "현금",
                "다른 장학금 수혜자 제외",
                "benefit",
            ),
            ("생활비 지원", "현금", "등록금 지원 대상자 제외", "benefit"),
            (
                "통학비 지원",
                "현금",
                "한국장학재단 소득구간 확인",
                "benefit",
            ),
            (
                "현장학습비 지원",
                "현금",
                "장학금 중복 수혜 불가",
                "benefit",
            ),
            (
                "학자금 대출 이자 지원",
                "현금(장학금)",
                "이자 전액",
                "financial_product",
            ),
        ] {
            let row = serde_json::json!({"서비스명": name, "지원유형": support,
                "서비스목적요약": summary, "지원대상": "관내 거주 대학생"});
            let norm = normalize_gov_benefits(&row);
            assert_eq!(norm.program_type, expected, "{name} / {summary}");
            assert_eq!(norm.benefit_category.as_deref(), Some(expected));
        }
    }

    #[test]
    fn government_audience_does_not_determine_scholarship_alone() {
        for (name, support, summary, expected) in [
            (
                "제대군인 대부지원",
                "상담/법률지원||현금(융자)",
                "장기 저리 대출",
                "financial_product",
            ),
            (
                "건설노동자 대부금 지원",
                "현금(융자)",
                "대부금 지원",
                "financial_product",
            ),
            (
                "평생교육이용권 지원",
                "이용권",
                "수강료 및 교재비 지원",
                "benefit",
            ),
            (
                "테마식 현장학습비 지원",
                "현금",
                "현장학습 학생 지원",
                "benefit",
            ),
            (
                "채무 상환 유예",
                "기타",
                "한국장학재단 대출 채무자",
                "benefit",
            ),
            (
                "취득세 감면",
                "현금(감면)",
                "대부금으로 취득한 주택",
                "benefit",
            ),
            (
                "학업 장려",
                "현금(장학금)",
                "1인당 정액 지원",
                "scholarship",
            ),
            ("인재 육성", "현금", "장학금 지급", "scholarship"),
            ("대학생 등록금 지원", "현금", "학기별 지급", "scholarship"),
        ] {
            let row = serde_json::json!({"서비스명": name, "지원유형": support,
                "서비스목적요약": summary, "지원대상": "학자금 대출자 또는 타 장학금 수혜자 제외"});
            let norm = normalize_gov_benefits(&row);
            assert_eq!(norm.program_type, expected, "{name}");
            assert_eq!(norm.benefit_category.as_deref(), Some(expected));
        }
    }

    /// k-뉴딜 아카데미 5eec1af3: coded 미취업자, 재학생 left out by the text.
    /// A student is asked, not ticked and not refused; the code still decides
    /// for the others.
    #[test]
    fn a_student_the_text_leaves_out_is_left_to_check() {
        use mazimi_core::rule_engine::{evaluate, parse_rule_json, AgeBasis, RuleVerdict};
        let raw = serde_json::json!({
            "plcyNm": "아카데미", "zipCd": "11110", "jobCd": "0013003",
            "addAplyQlfcCndCn": "미취업 청년(만 15세 이상~만 34세 이하)",
            "ptcpPrpTrgtCn": "① 취업 중인 사람\n② 대학(원) 재학생",
        });
        let norm = normalize("youth_center", "x", &raw, &HashSet::new());
        let tree =
            parse_rule_json(&serde_json::json!({ "all": norm.source_rule_conditions })).unwrap();
        for (status, expected) in [
            ("student", RuleVerdict::Unknown),
            ("unemployed", RuleVerdict::Pass),
            ("employed", RuleVerdict::Fail),
        ] {
            let profile: mazimi_core::models::ProfileInput = serde_json::from_value(
                serde_json::json!({"birth_year": 2002, "region_code": "seoul", "employment_status": status}),
            )
            .unwrap();
            let found = evaluate(&profile, &tree, &AgeBasis::today()).verdict;
            assert_eq!(found, expected, "{status}");
        }
    }

    /// Review B1: the app's "대학 (전문대 포함)" answer is stored as
    /// `university` and cannot tell 4년제 from 전문대. A 전문대-only row is
    /// never hidden from it and a 4년제-only row never passes it; only the
    /// 대학원 side is decided.
    #[test]
    fn a_university_answer_cannot_tell_4year_from_junior_college() {
        use mazimi_core::rule_engine::{evaluate, parse_rule_json, AgeBasis, RuleVerdict};
        let verdict = |school: &str, profile: serde_json::Value| {
            let raw = serde_json::json!({"상품명": "X", "운영기관명": "A재단", "상품구분": "장학금",
                "대학구분": school, "학년구분": "대학1학기,대학2학기", "모집종료일": "2026-12-31"});
            let norm = normalize("scholarship", "A재단_X", &raw, &HashSet::new());
            let tree = parse_rule_json(&serde_json::json!({ "all": norm.source_rule_conditions }))
                .unwrap();
            let mut base = serde_json::json!({"birth_year": 2006, "region_code": "seoul"});
            base.as_object_mut()
                .unwrap()
                .extend(profile.as_object().unwrap().clone());
            let profile: mazimi_core::models::ProfileInput = serde_json::from_value(base).unwrap();
            evaluate(&profile, &tree, &AgeBasis::today()).verdict
        };
        let app_student = serde_json::json!({"school_type": "university",
            "enrollment_status": "enrolled", "school_year": 1});
        assert_eq!(
            verdict("전문대(2~3년제)", app_student.clone()),
            RuleVerdict::Unknown
        );
        assert_eq!(
            verdict("4년제(5~6년제포함)", app_student.clone()),
            RuleVerdict::Unknown
        );
        assert_eq!(
            verdict("4년제(5~6년제포함),전문대(2~3년제)", app_student),
            RuleVerdict::Pass
        );
        let graduate_student =
            serde_json::json!({"school_type": "graduate", "enrollment_status": "enrolled"});
        assert_eq!(
            verdict("전문대(2~3년제)", graduate_student),
            RuleVerdict::Fail
        );
    }

    /// Audit H2: a 학자금지원정보 row keeps its school and year conditions,
    /// and a 학자금대출 is not a scholarship.
    #[test]
    fn scholarship_rows_keep_their_school_conditions() {
        use mazimi_core::rule_engine::{evaluate, parse_rule_json, AgeBasis, RuleVerdict};
        let raw = serde_json::json!({"상품명": "X", "운영기관명": "A재단", "상품구분": "장학금",
            "대학구분": "전문대", "학년구분": "대학신입생", "모집종료일": "2026-12-31",
            "지역거주여부 상세내용": "해당없음"});
        let norm = normalize("scholarship", "A재단_X", &raw, &HashSet::new());
        assert_eq!(norm.program_type, "scholarship");
        let rules = &norm.source_rule_conditions;
        assert!(
            rules.iter().any(|r| r["field"] == "education_stage"),
            "{rules:?}"
        );
        let tree = parse_rule_json(&serde_json::json!({ "all": rules })).unwrap();
        let profile = |extra: serde_json::Value| {
            let mut base = serde_json::json!({"birth_year": 1997, "region_code": "seoul"});
            base.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            serde_json::from_value::<mazimi_core::models::ProfileInput>(base).unwrap()
        };
        let graduate = profile(serde_json::json!({"school_type": "university",
            "enrollment_status": "graduated", "employment_status": "employed"}));
        assert_ne!(
            evaluate(&graduate, &tree, &AgeBasis::today()).verdict,
            RuleVerdict::Pass
        );
        let fresher = profile(serde_json::json!({"school_type": "college",
            "enrollment_status": "enrolled", "school_year": 1}));
        assert_eq!(
            evaluate(&fresher, &tree, &AgeBasis::today()).verdict,
            RuleVerdict::Pass
        );

        // Enrolled 4년제 students only: another school type is outside it.
        let raw = serde_json::json!({"상품명": "Y", "운영기관명": "B재단", "상품구분": "장학금",
            "대학구분": "4년제(5~6년제포함)", "학년구분": "대학3학기,대학4학기", "모집종료일": "2026-12-31"});
        let norm = normalize("scholarship", "B재단_Y", &raw, &HashSet::new());
        let tree =
            parse_rule_json(&serde_json::json!({ "all": norm.source_rule_conditions })).unwrap();
        let college =
            profile(serde_json::json!({"school_type": "college", "enrollment_status": "enrolled"}));
        assert_eq!(
            evaluate(&college, &tree, &AgeBasis::today()).verdict,
            RuleVerdict::Fail
        );
        // The app's `university` answer includes 전문대 (review B1): a check.
        let student = profile(serde_json::json!({"school_type": "university",
            "enrollment_status": "enrolled", "school_year": 2}));
        assert_eq!(
            evaluate(&student, &tree, &AgeBasis::today()).verdict,
            RuleVerdict::Unknown
        );

        // 제한없음 or an unknown token says nothing.
        for (school, year) in [("제한없음", "제한없음"), ("해외대학", "대학원신입생")]
        {
            let raw = serde_json::json!({"상품명": "Z", "운영기관명": "C", "대학구분": school,
                "학년구분": year, "모집종료일": "2026-12-31"});
            let norm = normalize("scholarship", "C_Z", &raw, &HashSet::new());
            assert!(norm.source_rule_conditions.is_empty(), "{school} {year}");
        }

        let loan = serde_json::json!({"상품명": "학자금 대출", "운영기관명": "D", "상품구분": "학자금대출",
            "모집종료일": "2026-12-31"});
        assert_eq!(
            normalize("scholarship", "D_L", &loan, &HashSet::new()).program_type,
            "financial_product"
        );
    }

    /// Audit M6: a record that extends its upper age for military service
    /// (real payload 20261008005400113930) never hides a 36-year-old who may
    /// have served. The band it serves is the one it states.
    #[test]
    fn a_stated_military_age_extension_never_hides_on_the_stated_upper_age() {
        let page: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/youth_center_page_inverted_window.json"
        ))
        .unwrap();
        let raw = page["result"]["youthPolicyList"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["plcyNo"] == "20261008005400113930")
            .unwrap()
            .clone();
        let norm = normalize(
            "youth_center",
            "20261008005400113930",
            &raw,
            &HashSet::new(),
        );
        assert_eq!(
            norm.max_age,
            parse_youth_age(raw["sprtTrgtMaxAge"].as_str())
        );
        let facts = norm.eligibility_text.expect("an extension");
        assert_eq!(facts.service_extension.expect("an extension").years, 6);
        assert!(norm
            .source_rule_conditions
            .iter()
            .all(|r| r["field"] != "age"));
        // A record without the wording states none.
        let plain =
            serde_json::json!({"plcyNm": "x", "sprtTrgtMinAge": "19", "sprtTrgtMaxAge": "34"});
        let plain = normalize("youth_center", "p", &plain, &HashSet::new());
        assert_eq!(plain.max_age, Some(34));
        assert!(plain.eligibility_text.is_none());
    }

    /// 제주 중개수수료 (c22c0339): the youth birth range is one of four
    /// routes; a newlywed born in 1980 is not outside the notice.
    #[test]
    fn a_birth_range_of_one_route_hides_nobody() {
        let raw = serde_json::json!({"서비스명": "주택 중개수수료 지원",
            "지원대상": "○ 지원대상: 제주특별자치도에 거주하는 사람 중 다음 각 호에 해당하는 사람\n   1. 19세부터 39세*까지의 청년 중 무주택자 (*출생연도 : 1986년생 ~ 2007년생)\n   2. 신혼부부 중 무주택자\n   3. 수급자 및 차상위계층",
            "supportConditions": {"JA0110": 19, "JA0111": 39}});
        let rule = |raw: &serde_json::Value| {
            normalize("gov_benefits", "g", raw, &HashSet::new())
                .source_rule_conditions
                .into_iter()
                .find(|c| c["field"] == "birth_year")
                .expect("a birth rule")
        };
        let route = rule(&raw);
        assert_eq!(route["severity"], "label");
        assert_eq!(route["cohort_year"], 2026);
        let mut only = raw;
        only["지원대상"] = "19세~39세 청년 (1986년생 ~ 2007년생)".into();
        assert!(rule(&only).get("severity").is_none());
    }

    /// Audit M5: every round of 온통청년 `aplyYmd` is read; the first line's
    /// end is not the deadline once that round is over.
    #[test]
    fn youth_application_rounds_are_all_read() {
        let raw = serde_json::json!({"plcyNm": "청년 2회 모집",
            "aplyYmd": "20260301 ~ 20260331\\N20260901 ~ 20260930"});
        let norm = normalize("youth_center", "R1", &raw, &HashSet::new());
        let march = kst_end_of_day(NaiveDate::from_ymd_opt(2026, 3, 31).unwrap());
        assert_ne!(norm.application_end_at, Some(march));
        assert_eq!(norm.application_rounds.as_ref().map(Vec::len), Some(2));
        let single = serde_json::json!({"plcyNm": "청년", "aplyYmd": "20260101 ~ 20261231"});
        let norm = normalize("youth_center", "R2", &single, &HashSet::new());
        assert!(norm.application_rounds.is_none());
        assert_eq!(
            norm.application_end_at,
            Some(kst_end_of_day(
                NaiveDate::from_ymd_opt(2026, 12, 31).unwrap()
            ))
        );
    }

    /// 복지로 rows state an award as 보조금24 rows do: in the name or in what
    /// is offered, never in who is excluded.
    /// A summary may name somebody else's award to explain its own benefit.
    #[test]
    fn an_award_the_summary_only_refers_to_is_not_offered() {
        for (summary, offered) in [
            (
                "기존 공항소음지역 내 고등학교, 대학생 장학금 지원에 상응하여 초등학생의 교육복지 형평성을 고려",
                false,
            ),
            ("장학금에 준하는 학습비", false),
            ("국가장학금과 별도로 입학 준비금", false),
            ("대학생 장학금 지원과 별도로 고교생 장학금 지급", true),
            ("저소득주민자녀 장학금지원사업을 통해 학습의욕 고취", true),
            ("고등학생 및 대학생에게 장학금 지원", true),
        ] {
            assert_eq!(offers_award("입학 축하금 지원사업", summary), offered, "{summary}");
        }
        assert!(offers_award("장학금 지원", "기존 장학금에 준하는 지원"));
    }

    #[test]
    fn a_welfare_award_is_a_scholarship() {
        for (name, offer, expected) in [
            (
                "국가장학금(Ⅰ, Ⅱ유형)",
                "대학 등록금을 차등 지원합니다.",
                "scholarship",
            ),
            (
                "다자녀가정 지원사업",
                "다자녀 가정의 학자금 지원을 통한 생활 안정",
                "scholarship",
            ),
            (
                "대학생 학자금 대출이자 지원",
                "학자금 지원",
                "financial_product",
            ),
            ("생활비 지원", "등록금 지원 대상자 제외", "welfare"),
            ("교육비 지원", "학용품 구입비 지급", "welfare"),
        ] {
            for source in ["national_welfare", "local_welfare"] {
                let raw = serde_json::json!({"servNm": name, "servDgst": offer});
                let norm = normalize(source, "award-test", &raw, &HashSet::new());
                assert_eq!(norm.program_type, expected, "{source} {name}");
                assert_eq!(norm.benefit_category.as_deref(), Some(expected));
            }
        }
    }

    #[test]
    fn official_sources_reach_the_correct_browsing_tabs() {
        for source in [
            "youth_center",
            "gov_benefits",
            "national_welfare",
            "local_welfare",
        ] {
            let raw = serde_json::json!({
                "plcyNm": "청년내일저축계좌", "서비스명": "청년내일저축계좌",
                "servNm": "청년내일저축계좌", "lclsfNm": "복지문화", "서비스분야": "생활안정"
            });
            assert_eq!(
                normalize(source, "category-test", &raw, &HashSet::new()).program_type,
                "financial_product",
                "{source}"
            );
        }
        for source in ["national_welfare", "local_welfare"] {
            let raw = serde_json::json!({"servNm": "긴급 생계 지원", "srvPvsnNm": "현금"});
            assert_eq!(
                normalize(source, "category-test", &raw, &HashSet::new()).program_type,
                "welfare",
                "{source}"
            );
        }
        let raw = serde_json::json!({"plcyNm": "청년 참여위원회", "lclsfNm": "참여권리"});
        assert_eq!(
            normalize("youth_center", "category-test", &raw, &HashSet::new()).program_type,
            "policy"
        );
        let raw = serde_json::json!({"plcyNm": "청년 금융교육", "lclsfNm": "교육"});
        assert_eq!(
            normalize("youth_center", "category-test", &raw, &HashSet::new()).program_type,
            "policy"
        );
    }
}

/// Longest guide text (summary, 신청방법, 제출서류, 심사방법) a programme stores,
/// for every source (review2-fss L9): a provider field of megabytes is cut,
/// not served. The raw payload keeps the whole text.
const MAX_GUIDE_TEXT_CHARS: usize = 4000;

fn validate_normalized_program(program: &mut NormalizedProgram) -> Result<()> {
    program.program_type = program.program_type.trim().to_string();
    program.title = program.title.trim().to_string();
    program.official_url = program
        .official_url
        .take()
        .map(|url| crate::link_resolver::candidates::restore_query_mark(url.trim()));
    for text in [
        &mut program.summary,
        &mut program.application_method,
        &mut program.submission_documents,
        &mut program.screening_method,
    ]
    .into_iter()
    .flatten()
    {
        if let Some((cut, _)) = text.char_indices().nth(MAX_GUIDE_TEXT_CHARS) {
            text.truncate(cut);
        }
    }
    anyhow::ensure!(
        mazimi_core::is_program_type(&program.program_type),
        "normalized program_type {:?} is not a canonical program type",
        program.program_type
    );
    anyhow::ensure!(
        !program.title.is_empty()
            && program.title != "Unknown"
            && program.title.chars().count() <= 300,
        "normalized title must contain 1 to 300 non-placeholder characters"
    );
    anyhow::ensure!(
        program.min_age.is_none_or(|age| (0..=100).contains(&age))
            && program.max_age.is_none_or(|age| (0..=100).contains(&age))
            && program
                .min_age
                .zip(program.max_age)
                .is_none_or(|(minimum, maximum)| minimum <= maximum),
        "normalized age range is invalid"
    );
    anyhow::ensure!(
        !matches!(
            (program.application_start_at, program.application_end_at),
            (Some(start), Some(end)) if end < start
        ),
        "normalized application date range is invalid"
    );

    let mut regions = HashSet::new();
    for region in &program.regions {
        // An explicit unknown scope must never become the empty (=nationwide)
        // array. It is source data, not a selectable user profile region.
        if region == crate::regions::UNKNOWN {
            regions.clear();
            regions.insert(crate::regions::UNKNOWN.to_string());
            break;
        }
        let canonical = mazimi_core::canonical_region_code(region)
            .ok_or_else(|| anyhow::anyhow!("normalized region is not canonicalizable"))?;
        regions.insert(canonical.to_string());
    }
    program.regions = regions.into_iter().collect();
    program.regions.sort_unstable();
    Ok(())
}

#[cfg(test)]
pub(crate) fn normalize_for_test(source: &str, payload: &serde_json::Value) -> NormalizedProgram {
    normalize(source, "test", payload, &HashSet::new())
}

fn normalize(
    source_name: &str,
    _source_id: &str,
    payload: &serde_json::Value,
    shared_youth_center_ref_urls: &HashSet<String>,
) -> NormalizedProgram {
    match source_name {
        "youth_center" => normalize_youth_center(payload, shared_youth_center_ref_urls),
        "gov_benefits" => normalize_gov_benefits(payload),
        "scholarship" => normalize_scholarship(payload),
        // local_scraper payloads come from HTML-scraped portals.
        // source_name is always "local_scraper"; the per-portal name lives
        // inside payload["source_portal"]. We dispatch on that inner field.
        "local_scraper" => normalize_local_scraper(payload),
        "fss_financial" => crate::sources::financial::normalize_financial(payload),
        "national_welfare" => crate::sources::national_welfare::normalize_national_welfare(payload),
        "local_welfare" => crate::sources::local_welfare::normalize_local_welfare(payload),
        crate::sources::myhome_notice::SOURCE => {
            crate::sources::myhome_notice::normalize_myhome_notice(payload)
        }
        _ => NormalizedProgram {
            program_type: "benefit".into(),
            title: payload["title"].as_str().unwrap_or("Unknown").to_string(),
            summary: None,
            provider_name: None,
            company_name: None,
            benefit_category: None,
            provider_kind: None,
            official_url: None,
            application_start_at: None,
            application_end_at: None,
            min_age: None,
            max_age: None,
            regions: vec![],
            application_method: None,
            submission_documents: None,
            screening_method: None,
            source_status: None,
            business_period: None,
            ..Default::default()
        },
    }
}

fn normalize_youth_center(
    p: &serde_json::Value,
    shared_ref_urls: &HashSet<String>,
) -> NormalizedProgram {
    let title = p["plcyNm"].as_str().unwrap_or("Unknown").to_string();

    // plcySprtCn (지원 내용) → plcyExplnCn (정책 설명) 순 fallback
    let summary = p["plcySprtCn"]
        .as_str()
        .or_else(|| p["plcyExplnCn"].as_str())
        .map(|s| s.to_string());

    let office = crate::gate::office_with_government(p);
    let provider_name = office.or_else(|| p["sprvsnInstCdNm"].as_str().map(|s| s.to_string()));

    // URL selection: prefer the most "specific" (non-homepage) candidate.
    // aplyUrlAddr is populated on only ~19% of records and is often just the
    // provider's bare homepage; refUrlAddr1/2 frequently point to the actual
    // detail/application page instead. When none of those are specific, fall
    // back to 온통청년's own detail page (built from plcyNo), which renders a
    // real detail/apply page for ~100% of records. See select_official_url
    // for the full priority rules.
    let official_url = select_official_url(
        p["aplyUrlAddr"].as_str(),
        p["refUrlAddr1"].as_str(),
        p["refUrlAddr2"].as_str(),
        p["plcyNo"].as_str(),
        shared_ref_urls,
    );

    // 신청 가이드 텍스트 필드 (모바일 가이드 카드용 원문 캡처)
    let application_method = p["plcyAplyMthdCn"].as_str().map(|s| s.to_string());
    let submission_documents = p["sbmsnDcmntCn"].as_str().map(|s| s.to_string());
    let screening_method = p["srngMthdCn"].as_str().map(|s| s.to_string());

    let min_age = parse_youth_age(p["sprtTrgtMinAge"].as_str());
    let max_age = parse_youth_age(p["sprtTrgtMaxAge"].as_str());
    let age_entry_error = starts_where_youth_ends(min_age, max_age);
    let childs_band = crate::gate::is_childs_band(min_age, max_age);
    let (min_age, max_age) = if age_entry_error || childs_band {
        (None, None)
    } else {
        (min_age, max_age)
    };

    // aplyYmd: "YYYYMMDD ~ YYYYMMDD", one line per round. The one window
    // parser of 보조금24 reads it (audit M5); free text ("예산소진시까지",
    // "상시") carries no window.
    let rounds = p["aplyYmd"]
        .as_str()
        .and_then(crate::sources::gov_benefits::parse_stated_rounds);
    let window = current_round_on(rounds.as_deref());
    // A range written with both years but inverted is a provider defect the
    // record is rejected for (validate_normalized_program), never "no window".
    let inverted = p["aplyYmd"]
        .as_str()
        .filter(|_| window.is_none())
        .and_then(crate::sources::gov_benefits::stated_inverted_range);
    let (start, end) = match inverted {
        Some((start, end)) => (Some(kst_start_of_day(start)), Some(kst_end_of_day(end))),
        None => (
            window.and_then(|w| w.start).map(kst_start_of_day),
            window.map(|w| kst_end_of_day(w.end)),
        ),
    };

    // lclsfNm (대분류) 기반 타입 매핑
    let lclsf = p["lclsfNm"].as_str().unwrap_or("");
    let mclsf = p["mclsfNm"].as_str().unwrap_or("");
    let keyword = p["plcyKywdNm"].as_str().unwrap_or("");
    let combined = format!("{} {} {} {}", title, lclsf, mclsf, keyword);

    let mut scope = crate::regions::youth_scope(p);
    let mut gate = crate::gate::youth_place(p, &mut scope);
    if childs_band {
        let coded = |field: &str| parse_youth_age(p[field].as_str());
        gate.push(crate::gate::childs_age(
            coded("sprtTrgtMinAge"),
            coded("sprtTrgtMaxAge"),
            "the age of a child",
        ));
    }
    let conditions = crate::eligibility_codes::youth_conditions(p);
    let mut rule_texts = texts_of(p, YOUTH_TEXT_FIELDS);
    rule_texts.push(&title);

    let program_type = if is_financial_support_title(&title) {
        "financial_product"
    } else if combined.contains("장학") || combined.contains("학자금") {
        "scholarship"
    } else if combined.contains("주거") || combined.contains("임대") || combined.contains("전세")
    {
        "housing"
    } else if combined.contains("일자리")
        || combined.contains("취업")
        || combined.contains("창업")
        || combined.contains("고용")
    {
        "employment"
    } else if combined.contains("복지") {
        "welfare"
    } else {
        "policy"
    }
    .to_string();

    let mut norm = NormalizedProgram {
        program_type: program_type.clone(),
        title: title.clone(),
        summary,
        provider_name,
        company_name: None,
        benefit_category: Some(program_type.clone()),
        provider_kind: None,
        official_url,
        application_start_at: start,
        application_end_at: end,
        application_rounds: stored_rounds(rounds.as_deref()),
        min_age,
        max_age,
        regions: scope.regions,
        application_method,
        submission_documents,
        screening_method,
        source_status: youth_center_intake_status(p["aplyPrdSeCd"].as_str()),
        business_period: mazimi_core::intake::stated_business_period(p),
        region_districts: scope.districts,
        scope_note: scope.note,
        target_groups: conditions.target_groups.clone(),
        target_gender: conditions.target_gender.clone(),
        // As the schoolCd rule: only a schooling the text also states hides.
        enrollment_statuses: conditions
            .enrollment_statuses
            .clone()
            .filter(|_| crate::eligibility_text::states_education(&rule_texts)),
        source_rule_conditions: crate::eligibility_codes::youth_rule_conditions(
            &conditions,
            &rule_texts,
        ),
        youth_conditions: (conditions != Default::default()).then_some(conditions),
        gate,
        ..Default::default()
    };
    apply_age_statements(
        &texts_of(p, &["addAplyQlfcCndCn", "ptcpPrpTrgtCn", "plcyExplnCn"]),
        &mut norm,
    );
    norm.source_rule_conditions
        .extend(crate::eligibility_codes::students_left_out(
            p,
            &norm.youth_conditions.clone().unwrap_or_default(),
        ));
    if childs_band {
        let childs_text = [
            norm.title.as_str(),
            &texts_of(p, &["addAplyQlfcCndCn", "ptcpPrpTrgtCn"]).join("\n"),
        ]
        .join("\n");
        norm.source_rule_conditions
            .push(match parse_youth_age(p["sprtTrgtMaxAge"].as_str()) {
                Some(max) if crate::gate::the_young_apply(&childs_text) => {
                    crate::eligibility_codes::child_or_parent_condition(
                        parse_youth_age(p["sprtTrgtMinAge"].as_str()),
                        max,
                    )
                }
                _ => crate::eligibility_codes::parent_condition(),
            });
    }
    let texts = texts_of(p, YOUTH_TEXT_FIELDS);
    let coded = mazimi_core::eligibility_text::AgeBand {
        min: norm.min_age,
        max: norm.max_age,
    };
    let applicants = texts_of(
        p,
        &YOUTH_TEXT_FIELDS
            .iter()
            .copied()
            .filter(|field| *field != YOUTH_LEFT_OUT_FIELD)
            .collect::<Vec<_>>(),
    );
    apply_eligibility_text(
        &texts,
        &applicants,
        !age_entry_error && !childs_band,
        &mut norm,
    );
    crate::gate::ages(&applicants, coded, &mut norm);
    tell_other_ways(&applicants, p["plcySprtCn"].as_str(), &mut norm);
    norm
}

/// A youth-policy band from the statutory youth upper bound (34, 청년기본법)
/// or later with no upper end: the bound was entered as the minimum. It
/// contradicts its source and states no age.
fn starts_where_youth_ends(min: Option<i32>, max: Option<i32>) -> bool {
    min.is_some_and(|min| min >= 34) && max.is_none_or(|max| max >= 99)
}

/// The 온통청년 fields that say who may apply; the policy content repeats the
/// target line of many records.
pub(crate) const YOUTH_TEXT_FIELDS: &[&str] = &[
    "addAplyQlfcCndCn",
    "ptcpPrpTrgtCn",
    "plcyExplnCn",
    "plcySprtCn",
];
/// Of [`YOUTH_TEXT_FIELDS`] the one that says who may not take part.
const YOUTH_LEFT_OUT_FIELD: &str = "ptcpPrpTrgtCn";

/// 온통청년 `aplyPrdSeCd` (신청기간 구분). The meanings come from the
/// official detail page's own script (`ythPlcyDetail`): `0057001 // 특정기간`,
/// `0057002 // 상시`, `0057003 // 마감`. In the retained payloads every
/// 0057002 and 0057003 record has an empty `aplyYmd`, and every 0057001
/// record has one, so the code is the only intake signal for the first two.
fn youth_center_intake_status(code: Option<&str>) -> Option<&'static str> {
    match code.map(str::trim).unwrap_or("") {
        "0057003" => Some("closed"),
        "0057002" => Some("always_open"),
        // 특정기간, or no code at all: the period fields decide.
        "0057001" | "" => None,
        unknown => {
            warn!(
                code = unknown,
                "unknown youth_center aplyPrdSeCd; application dates decide"
            );
            None
        }
    }
}

fn parse_youth_age(value: Option<&str>) -> Option<i32> {
    value
        .map(str::trim)
        .and_then(|value| value.parse::<i32>().ok())
        .filter(|age| (1..=100).contains(age))
}

/// Pick the most "specific" URL from the 온통청년 candidate fields
/// (aplyUrlAddr, refUrlAddr1, refUrlAddr2), falling back to the platform's
/// own detail page (keyed by plcyNo) before giving up entirely.
///
/// "특정" (specific) means the URL is http/https AND has a path beyond the
/// bare domain (e.g. `/notice/view.do`) or a query string (e.g. `?id=42`).
/// A bare homepage like `https://example.go.kr` or `https://example.go.kr/`
/// is NOT specific.
///
/// `shared_ref_urls` is the batch-wide set of refUrlAddr1/2 values that were
/// observed on 2+ distinct records (see
/// `collect_shared_youth_center_ref_urls`). 온통청년 occasionally copy-pastes
/// the same refUrl into unrelated policy records — e.g. two different
/// plcyNo both pointing at the same 경남 detail page (policy_no=1816). A
/// refUrl in this set is untrusted as a deep link and is skipped as if it
/// weren't specific, even though its shape passes `is_specific_url`.
/// aplyUrlAddr is never subject to this guard — it's the provider's own
/// authoritative apply link, not a copy-pasted reference. Pass an empty set
/// to disable the guard entirely (existing callers/behavior unaffected).
///
/// Priority order:
///   1. specific aplyUrlAddr
///   2. specific refUrlAddr1, unless it's in `shared_ref_urls`
///   3. specific refUrlAddr2, unless it's in `shared_ref_urls`
///   4. (no specific/trusted candidate) 온통청년 detail page built from
///      plcyNo —
///      `https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/{plcyNo}`.
///      Verified via curl to return 200 for records with a plcyNo, and always
///      renders a real detail/apply page (never a bare homepage).
///   5. (no plcyNo either) non-empty aplyUrlAddr
///   6. (no plcyNo, no aplyUrlAddr) refUrlAddr1
///
/// Any URL candidate that isn't http/https (e.g. plain text like "전화문의")
/// is discarded entirely.
fn select_official_url(
    aply_url: Option<&str>,
    ref_url1: Option<&str>,
    ref_url2: Option<&str>,
    plcy_no: Option<&str>,
    shared_ref_urls: &HashSet<String>,
) -> Option<String> {
    fn clean(s: Option<&str>) -> Option<&str> {
        s.map(|s| s.trim())
            .filter(|s| !s.is_empty() && is_http_url(s))
    }

    let aply = clean(aply_url);
    // A press article or a private site's rewrite about the policy is not its
    // official page, whichever slot of the list it would fill.
    let ref1 = clean(ref_url1).filter(|u| !is_third_party_repost(u));
    let ref2 = clean(ref_url2).filter(|u| !is_third_party_repost(u));

    if let Some(u) = aply.filter(|u| is_specific_url(u)) {
        return Some(u.to_string());
    }
    if let Some(u) = ref1.filter(|u| is_specific_url(u) && !is_shared_ref_url(u, shared_ref_urls)) {
        return Some(u.to_string());
    }
    if let Some(u) = ref2.filter(|u| is_specific_url(u) && !is_shared_ref_url(u, shared_ref_urls)) {
        return Some(u.to_string());
    }

    // No specific candidate among aply/ref1/ref2 — fall back to 온통청년's
    // own detail page, which is guaranteed to be a real detail/apply page
    // (not a bare homepage) for any valid plcyNo.
    if let Some(no) = plcy_no.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        return Some(youth_center_detail_url(no));
    }

    // No plcyNo either — fall back to whatever non-empty http(s) URL exists,
    // preferring aplyUrlAddr over refUrlAddr1.
    // (refUrlAddr2 is intentionally excluded from this bare fallback.)
    aply.or(ref1).map(|u| u.to_string())
}

/// Build the 온통청년 platform's own detail page URL for a given plcyNo.
/// This always renders a real detail page with an apply button, unlike the
/// provider-supplied aplyUrlAddr/refUrlAddr fields which are frequently a
/// bare homepage or empty.
fn youth_center_detail_url(plcy_no: &str) -> String {
    format!("https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/{plcy_no}")
}

/// Aggregate refUrlAddr1/2 values that appear as a *specific* URL (see
/// `is_specific_url`) on 2+ distinct records (identified by `source_id`,
/// i.e. plcyNo — see `youth_center::fetch_all`) within a single youth_center
/// ingestion batch.
///
/// This exists because the upstream API occasionally copy-pastes the same
/// refUrl into unrelated policy records — observed in production: two
/// different plcyNo values both carrying the same 경남 detail page as their
/// refUrl (policy_no=1816). Trusting that refUrl as a deep link sends the
/// user to the wrong policy's detail page. `select_official_url` consults
/// the returned set (via `is_shared_ref_url`) and refuses to use a refUrl
/// found here as a deep link, falling back to 온통청년's own plcyNo detail
/// page instead.
///
/// Only meaningful for the youth_center source — see the call site in
/// `process_source`, which only computes a non-empty set when
/// `source_name == "youth_center"`. No effect on national_welfare,
/// local_welfare, gov_benefits, etc.
///
/// Normalization for the dedup comparison is deliberately minimal (trim +
/// strip trailing slash, via `normalize_ref_url_for_dedup`) so we don't mask
/// genuinely different URLs as duplicates. Only "specific" candidates are
/// tracked — a bare homepage shared across many unrelated policies is
/// common and legitimate (it was never going to win the "specific" priority
/// tier anyway), so including it here would just be noise.
fn collect_shared_youth_center_ref_urls(records: &[RawRecord]) -> HashSet<String> {
    let mut owners: HashMap<String, HashSet<&str>> = HashMap::new();

    for record in records {
        for field in ["refUrlAddr1", "refUrlAddr2"] {
            let Some(raw) = record.payload[field].as_str() else {
                continue;
            };
            let trimmed = raw.trim();
            if trimmed.is_empty() || !is_http_url(trimmed) || !is_specific_url(trimmed) {
                continue;
            }
            owners
                .entry(normalize_ref_url_for_dedup(trimmed))
                .or_default()
                .insert(record.source_id.as_str());
        }
    }

    owners
        .into_iter()
        .filter(|(_, source_ids)| source_ids.len() >= 2)
        .map(|(url, _)| url)
        .collect()
}

/// Returns true if `url` (after minimal normalization) is in the batch-wide
/// shared/untrusted refUrl set produced by
/// `collect_shared_youth_center_ref_urls`.
fn is_shared_ref_url(url: &str, shared_ref_urls: &HashSet<String>) -> bool {
    shared_ref_urls.contains(&normalize_ref_url_for_dedup(url))
}

/// Minimal normalization for refUrl dedup comparison: trim whitespace and
/// strip trailing slash(es). Deliberately does NOT lowercase, strip query
/// strings, or otherwise touch the URL — over-normalizing risks treating
/// genuinely different pages as the same shared/untrusted URL.
fn normalize_ref_url_for_dedup(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

/// A private site's page about a policy it does not run: a news article (the
/// path says so) or a site that republishes policy notices. Public-sector
/// hosts and the government's own news site are never one.
fn is_third_party_repost(url: &str) -> bool {
    const REPUBLISHERS: &[&str] = &["welfarehello.com"];
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    let host = url.host_str().unwrap_or("").trim_start_matches("www.");
    if crate::link_resolver::candidates::is_public_sector(&format!(".{host}")) || host == "korea.kr"
    {
        return false;
    }
    REPUBLISHERS.contains(&host)
        || url.path_segments().is_some_and(|mut segments| {
            segments.any(|s| {
                let s = s.to_ascii_lowercase();
                s.strip_prefix("article").is_some_and(|rest| {
                    !rest.starts_with(|c: char| c.is_ascii_lowercase()) || rest.starts_with("view")
                })
            })
        })
}

/// Returns true if `s` starts with an http/https scheme.
fn is_http_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

/// Returns true if the URL has a path beyond the bare domain or a query
/// string. Caller must already ensure `url` is http/https.
fn is_specific_url(url: &str) -> bool {
    if mazimi_core::application_resources::is_generic_portal(url) {
        return false;
    }
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    match rest.find('/') {
        // No slash after the domain at all — only specific if there's a
        // query string glued directly onto the domain (rare, but handle it).
        None => rest.contains('?'),
        Some(idx) => {
            let after_domain = &rest[idx..]; // starts with '/'
            !after_domain.trim_start_matches('/').is_empty()
        }
    }
}

fn normalize_gov_benefits(p: &serde_json::Value) -> NormalizedProgram {
    let title = p["서비스명"].as_str().unwrap_or("Unknown").to_string();
    let summary = p["서비스목적요약"].as_str().map(|s| s.to_string());
    let provider_name = p["소관기관명"].as_str().map(|s| s.to_string());
    let official_url = p["상세조회URL"].as_str().map(|s| s.to_string());

    let program_type = infer_gov_program_type(p);

    // 신청기한 is free text. Only explicit dated rounds become dates; "상시"
    // and anything ambiguous stay undated. The current round is stored; all
    // rounds go to `application_rounds` for the daily step that opens the
    // next one (audit M4).
    let rounds = p["신청기한"]
        .as_str()
        .and_then(crate::sources::gov_benefits::parse_stated_rounds);
    let window = current_round_on(rounds.as_deref());
    // "신규신청불가": nobody can apply, whatever the dates say.
    let source_status = p["신청기한"]
        .as_str()
        .is_some_and(crate::sources::gov_benefits::declares_not_open)
        .then_some("closed")
        // Held from every list, kept for review.
        .or(crate::gate::is_test_entry(p).then_some("review_required"));
    let scope = crate::regions::government_scope(p);
    let mut conditions = crate::eligibility_codes::gov_conditions(p);
    let gate = crate::gate::gov_groups(p, &mut conditions);
    let source_rule_conditions = crate::eligibility_codes::gov_rule_conditions(&conditions);
    let documents = crate::sources::gov_benefits::detail_documents(p);

    let mut norm = NormalizedProgram {
        program_type: program_type.clone(),
        title,
        summary,
        provider_name,
        company_name: None,
        benefit_category: Some(program_type.clone()),
        provider_kind: Some("government".into()),
        official_url,
        application_start_at: window.and_then(|w| w.start).map(kst_start_of_day),
        application_end_at: window.map(|w| kst_end_of_day(w.end)),
        application_rounds: stored_rounds(rounds.as_deref()),
        min_age: conditions.min_age,
        max_age: conditions.max_age,
        regions: scope.regions,
        application_method: source_text(p, "신청방법"),
        // 구비서류 is a serviceDetail field, stored under the detail key, not
        // a serviceList field.
        keep_stored_submission_documents: documents.is_none(),
        submission_documents: documents,
        screening_method: None,
        source_status,
        region_districts: scope.districts,
        scope_note: scope.note,
        applicant_types: conditions.applicant_types,
        target_groups: conditions.target_groups,
        source_rule_conditions,
        target_household_types: conditions.target_household_types,
        target_gender: conditions.target_gender,
        income_median_bands: conditions.income_median_bands,
        gate,
        ..Default::default()
    };
    let texts = texts_of(p, &["지원대상", "선정기준"]);
    apply_age_statements(&texts, &mut norm);
    let coded = mazimi_core::eligibility_text::AgeBand {
        min: norm.min_age,
        max: norm.max_age,
    };
    apply_eligibility_text(&texts, &texts, true, &mut norm);
    crate::gate::ages(&texts, coded, &mut norm);
    tell_other_ways(&texts, p["지원내용"].as_str(), &mut norm);
    norm
}

/// Preserve source guidance without inventing a submission channel or consent.
pub(crate) fn source_text(payload: &serde_json::Value, field: &str) -> Option<String> {
    payload[field]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn normalize_scholarship(p: &serde_json::Value) -> NormalizedProgram {
    let title = p["상품명"].as_str().unwrap_or("Unknown").to_string();

    // 지원내역 상세내용 is the most useful summary; fall back to 소득기준 상세내용
    let summary = p["지원내역 상세내용"]
        .as_str()
        .or_else(|| p["소득기준 상세내용"].as_str())
        .map(|s| s.to_string());

    let provider_name = p["운영기관명"].as_str().map(|s| s.to_string());
    let official_url = p["홈페이지 주소"].as_str().map(|s| s.to_string());
    let provider_kind = classify_scholarship_provider(p["운영기관구분"].as_str());

    // 모집시작일 / 모집종료일 format is "2024-09-23" (YYYY-MM-DD); "상시모집"
    // and similar free text yield None.
    let start = parse_yyyy_mm_dd(p["모집시작일"].as_str()).map(kst_start_of_day);
    let end = parse_yyyy_mm_dd(p["모집종료일"].as_str()).map(kst_end_of_day);

    let scope = crate::regions::scholarship_scope(p);
    let program_type = scholarship_program_type(p);

    let round = (program_type == "scholarship")
        .then(|| mazimi_core::scholarship::reviewed_round(p))
        .flatten();
    let mut norm = NormalizedProgram {
        program_type: program_type.into(),
        title,
        summary,
        provider_name,
        company_name: None,
        benefit_category: Some(program_type.into()),
        provider_kind,
        official_url,
        application_start_at: start,
        application_end_at: round.map_or(end, |r| r.limit(end)),
        min_age: None,
        max_age: None,
        regions: scope.regions,
        region_districts: scope.districts,
        scope_note: scope.note,
        application_method: round.map(|r| r.method.clone()),
        // The source's own documents field, verbatim (the API splits it
        // into a checklist for display).
        submission_documents: source_text(p, "제출서류 상세내용"),
        screening_method: (program_type == "scholarship")
            .then(|| mazimi_core::scholarship::screening(p))
            .flatten(),
        source_status: None,
        source_rule_conditions: crate::eligibility_codes::scholarship_conditions(p),
        ..Default::default()
    };
    let texts = texts_of(p, &["특정자격 상세내용", "자격제한 상세내용"]);
    apply_age_statements(&texts, &mut norm);
    apply_eligibility_text(&texts, &texts, true, &mut norm);
    tell_other_ways(&texts, p["지원내역 상세내용"].as_str(), &mut norm);
    norm
}

fn scholarship_program_type(p: &serde_json::Value) -> &'static str {
    if crate::eligibility_codes::scholarship_is_loan(p) {
        "financial_product"
    } else {
        "scholarship"
    }
}

fn classify_scholarship_provider(kind: Option<&str>) -> Option<String> {
    let kind = kind?.trim();
    if kind.contains("민간") {
        Some("private_foundation".into())
    } else if kind.contains("대학") {
        Some("university".into())
    } else if kind.contains("지자체") || kind.contains("지방자치") {
        Some("municipality".into())
    } else if kind.contains("정부") || kind.contains("중앙부처") {
        Some("government".into())
    } else if kind.contains("공공") {
        Some("public_agency".into())
    } else {
        None
    }
}

#[cfg(test)]
mod age_statement_tests {
    use super::*;

    /// A row with a 19–34 band whose application runs in 2026.
    fn youth_row() -> NormalizedProgram {
        NormalizedProgram {
            min_age: Some(19),
            max_age: Some(34),
            application_start_at: Some(
                chrono::DateTime::parse_from_rfc3339("2026-03-01T00:00:00+09:00")
                    .unwrap()
                    .with_timezone(&Utc),
            ),
            ..Default::default()
        }
    }

    fn birth_rules(norm: &NormalizedProgram) -> usize {
        norm.source_rule_conditions
            .iter()
            .filter(|r| r["field"] == "birth_year")
            .count()
    }

    /// Review B3 (a): a child's birth range is not the applicant's; a range
    /// counts only when it agrees with the row's own age band.
    #[test]
    fn a_childs_birth_range_is_not_an_applicant_rule() {
        for text in [
            "○ 2025. 1. 1. ~ 2025. 12. 31. 출생한 자녀의 부 또는 모",
            "○ 2024~2026년 출생아 부모",
            "○ 2019년생 ~ 2022년생 자녀를 양육하는 가구",
            "2026.1.1.~2026.12.31. 출생아 1인당 200만원 지원",
        ] {
            for mut norm in [youth_row(), NormalizedProgram::default()] {
                let band = (norm.min_age, norm.max_age);
                apply_age_statements(&[text], &mut norm);
                assert_eq!(birth_rules(&norm), 0, "{text}");
                assert_eq!((norm.min_age, norm.max_age), band, "{text}");
            }
        }
        // The applicant's own range, agreeing with 만 19–34 in 2026.
        let mut norm = youth_row();
        apply_age_statements(&["만 19세~34세(1991.1.1.~2007.12.31. 출생자)"], &mut norm);
        assert_eq!(birth_rules(&norm), 1);
    }

    /// Review B3 (b, c): a negated 연 나이 states nothing, and a date counts
    /// only inside the applicant's age expression.
    #[test]
    fn a_reference_day_is_read_only_inside_the_age_expression() {
        for text in [
            "※ 연 나이가 아닌 만 나이 기준입니다",
            "만 19세 ~ 34세 (연 나이 아님)",
            "부산시 거주 만 19~34세 미취업 청년 (2026.1.1. 기준 주민등록)",
            "소득기준: 2025. 12. 31. 기준 건강보험료, 연령: 만 19~39세",
            "1월 1일 기준 주민등록상 부산 거주, 만 19~34세",
        ] {
            let mut norm = youth_row();
            apply_age_statements(&[text], &mut norm);
            assert_eq!(norm.age_basis, None, "{text}");
        }
    }

    /// Verify V-M2: a 연 나이 mention its sentence negates states nothing,
    /// and a date in a parenthetical that names another fact (거주,
    /// 주민등록 …) is no age reference day.
    #[test]
    fn a_negated_or_residence_reference_is_no_age_basis() {
        let read: Vec<(&str, Option<String>)> = [
            "연 나이 기준 아님",
            "연 나이로 계산하지 않음, 만 19~34세",
            "만 나이 기준 (연 나이 적용 안 함)",
            "만 19세~34세 (2026. 1. 1. 기준 부산 거주자)",
            "만 19~34세 (주민등록 2026.1.1. 기준)",
        ]
        .into_iter()
        .map(|text| {
            let mut norm = youth_row();
            apply_age_statements(&[text], &mut norm);
            (text, norm.age_basis)
        })
        .filter(|(_, basis)| basis.is_some())
        .collect();
        assert!(read.is_empty(), "read: {read:?}");
        // The applicant's own reference day still reads.
        let mut norm = youth_row();
        apply_age_statements(&["만 19세~34세 (2026. 1. 1. 기준)"], &mut norm);
        assert!(norm.age_basis.is_some());
    }
}

#[cfg(test)]
mod provider_kind_tests {
    use super::classify_scholarship_provider;

    #[test]
    fn classifies_only_explicit_scholarship_provider_types() {
        assert_eq!(
            classify_scholarship_provider(Some("민간 장학재단")).as_deref(),
            Some("private_foundation")
        );
        assert_eq!(
            classify_scholarship_provider(Some("지방자치단체")).as_deref(),
            Some("municipality")
        );
        assert_eq!(classify_scholarship_provider(Some("기타")), None);
        assert_eq!(classify_scholarship_provider(None), None);
    }
}

/// Normalise a payload produced by `LocalScraperSource`.
///
/// The payload shape is:
/// ```json
/// {
///   "source_portal": "부산청년센터",
///   "region":        "busan",
///   "title":         "...",
///   "description":   "...",
///   "deadline_text": "...",
///   "link":          "https://...",
/// }
/// ```
///
/// Deadline text is free-form (e.g. "~2026.04.30", "2026년 4월 30일까지").
/// We do a best-effort parse; unrecognised strings become `None`.
fn normalize_local_scraper(p: &serde_json::Value) -> NormalizedProgram {
    let title = p["title"].as_str().unwrap_or("Unknown").to_string();
    let summary = p["description"].as_str().map(|s| s.to_string());
    let official_url = p["link"].as_str().map(|s| s.to_string());

    // Provider name is the portal name stored in source_portal.
    let provider_name = p["source_portal"].as_str().map(|s| s.to_string());

    // Region comes from the static ScraperSource definition.
    let region = p["region"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let regions = region.map(|r| vec![r]).unwrap_or_default();

    // Best-effort deadline parsing from free-form Korean/mixed text.
    let end = p["deadline_text"].as_str().and_then(parse_scraper_deadline);

    // Heuristic program_type from title keywords.
    let program_type = infer_scraper_program_type(title.as_str());

    NormalizedProgram {
        program_type: program_type.clone(),
        title,
        summary,
        provider_name,
        company_name: None,
        benefit_category: Some(program_type.clone()),
        provider_kind: None,
        official_url,
        application_start_at: None,
        application_end_at: end,
        min_age: None,
        max_age: None,
        regions,
        application_method: None,
        submission_documents: None,
        screening_method: None,
        source_status: None,
        ..Default::default()
    }
}

/// Parse a free-form deadline string into the end of that Korean calendar day.
///
/// Handles common patterns found on Korean government portals:
///   "~2026.04.30"  "2026년 4월 30일" "2026-04-30" "2026/04/30"
/// Returns None for anything that doesn't match.
fn parse_scraper_deadline(s: &str) -> Option<DateTime<Utc>> {
    // Strip leading "~" or "까지" and whitespace/punctuation.
    let cleaned = s
        .trim_start_matches('~')
        .trim()
        .trim_end_matches("까지")
        .trim();

    // Try YYYYMMDD (no separator).
    if cleaned.len() == 8 && cleaned.chars().all(|c| c.is_ascii_digit()) {
        return parse_yyyymmdd(Some(cleaned)).map(kst_end_of_day);
    }

    // Extract up to 3 digit runs of length 1-4; interpret as year, month, day.
    let parts: Vec<u32> = cleaned
        .split(|c: char| !c.is_ascii_digit())
        .filter(|t| !t.is_empty() && t.len() <= 4)
        .filter_map(|t| t.parse().ok())
        .collect();

    match parts.as_slice() {
        [y, m, d] if *y >= 2000 && *y <= 2100 => {
            NaiveDate::from_ymd_opt(*y as i32, *m, *d).map(kst_end_of_day)
        }
        _ => None,
    }
}

/// Infer program_type from scraped title keywords.
fn infer_scraper_program_type(title: &str) -> String {
    let t = title.to_lowercase();
    if t.contains("장학") || t.contains("학자금") || t.contains("scholarship") {
        "scholarship".into()
    } else if t.contains("주거")
        || t.contains("임대")
        || t.contains("전세")
        || t.contains("청년주택")
    {
        "housing".into()
    } else if t.contains("취업") || t.contains("창업") || t.contains("인턴") || t.contains("고용")
    {
        "employment".into()
    } else {
        "benefit".into()
    }
}

/// Only explicit product/support names establish a finance category. A
/// financial education or counselling event must not look like a loan offer.
/// This is a browsing category, never an eligibility or application guarantee.
pub(crate) fn is_financial_support_title(title: &str) -> bool {
    let title: String = title.chars().filter(|c| !c.is_whitespace()).collect();
    if [
        "교육",
        "상담",
        "강좌",
        "특강",
        "컨설팅",
        "도서대출",
        "장난감대출",
    ]
    .iter()
    .any(|word| title.contains(word))
    {
        return false;
    }
    [
        "대출",
        "융자",
        "적금",
        "저축",
        "자산형성",
        "이자지원",
        "이차보전",
        "보증료",
        "채무조정",
        "신용회복",
        "도약계좌",
        "내일채움공제",
        "기쁨두배통장",
        "희망두배청년통장",
        "청년통장",
    ]
    .iter()
    .any(|word| title.contains(word))
}

/// Whether `text` (no whitespace) names a scholarship or tuition award,
/// other than to compare with it ("장학금 지원에 상응하여", "장학금과 별도로").
fn names_award(text: &str) -> bool {
    static COMPARED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new("^(?:지원|지급)?(?:에(?:상응|준하)|[와과](?:별도|달리))")
            .expect("static pattern compiles")
    });
    [
        "장학금",
        "장학생",
        "장학사업",
        "장학지원",
        "등록금지원",
        "학자금지원",
    ]
    .iter()
    .flat_map(|word| text.match_indices(word))
    .any(|(at, word)| !COMPARED.is_match(&text[at + word.len()..]))
}

/// Whether a programme gives a scholarship or tuition award, by its name or
/// by what its summary offers. A summary that excludes someone may name an
/// award only to say who cannot apply.
pub(crate) fn offers_award(title: &str, summary: &str) -> bool {
    let compact = |s: &str| s.split_whitespace().collect::<String>();
    let summary = compact(summary);
    let excluded = ["제외", "중복", "불가", "미수혜", "미지급"]
        .iter()
        .any(|word| summary.contains(word));
    names_award(&compact(title)) || (!excluded && names_award(&summary))
}

/// The audience can mention excluded scholarship recipients or a previous
/// student loan. Look for evidence in what the agency actually offers.
fn infer_gov_program_type(p: &serde_json::Value) -> String {
    let field = |key: &str| p[key].as_str().unwrap_or_default();
    let title = field("서비스명");
    let support = field("지원유형");
    let theme = field("서비스분야");
    let combined = format!("{} {}", field("지원대상"), theme);
    let compact = |s: &str| s.split_whitespace().collect::<String>();
    // Some agencies also use 현금(장학금) for course vouchers, trips
    // and moving bonuses. Require evidence of an award in the offer.
    let direct_award = offers_award(title, field("서비스목적요약"))
        || (support.contains("현금(장학금)")
            && (names_award(&compact(theme)) || compact(title).contains("학업장려")));
    if is_financial_support_title(title)
        || (support.contains("현금(융자)") && title.contains("대부"))
    {
        "financial_product".into()
    } else if direct_award {
        "scholarship".into()
    } else if combined.contains("주거") || combined.contains("임대") || combined.contains("전세")
    {
        "housing".into()
    } else if combined.contains("취업") || combined.contains("창업") || combined.contains("고용")
    {
        "employment".into()
    } else {
        "benefit".into()
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// What the notice texts state about age beyond the coded band (review
/// R-M1): the reference day, stored as `age_basis`, and a birth-date range,
/// which becomes a birth-year source condition. A range of whole calendar
/// years replaces the age band, which cannot express it on any one day.
fn apply_age_statements(texts: &[&str], norm: &mut NormalizedProgram) {
    use chrono::Datelike;
    norm.source_ages = mazimi_core::eligibility_text::AgeBand {
        min: norm.min_age,
        max: norm.max_age,
    };
    norm.age_basis = age_basis::stated_age_basis(texts).map(|b| b.as_stored());
    // The notice's own years; today's when it states none.
    let mut years: Vec<i32> = [norm.application_start_at, norm.application_end_at]
        .into_iter()
        .flatten()
        .map(|at| mazimi_core::seoul_date(at).year())
        .collect();
    if years.is_empty() {
        years.push(mazimi_core::seoul_date(Utc::now()).year());
    }
    if let Some(range) = age_basis::birth_range(texts, (norm.min_age, norm.max_age), &years) {
        let whole = range.whole_years();
        // One route of several, or a range military service extends, is a
        // named check: the other applicants are not outside the notice.
        let decides = whole
            && !crate::eligibility_text::birth_range_is_one_route(texts)
            && !crate::eligibility_text::extends_for_service(texts);
        let cohort_year = range.last.year() + norm.min_age.unwrap_or_default();
        norm.source_rule_conditions
            .push(crate::eligibility_codes::birth_year_condition(
                range.first.year(),
                range.last.year(),
                cohort_year,
                decides,
            ));
        if whole {
            norm.min_age = None;
            norm.max_age = None;
        }
    }
}

/// What the notice texts state about who may apply that the codes do not
/// hold or contradict ([`crate::eligibility_text`]), with the age band to
/// serve. After [`apply_age_statements`]: a band that a birth range replaced
/// is gone by then. `applicants` are those of `texts` that say who may apply,
/// not who may not. `code_states_age` is false when the source's band is no
/// statement about age.
fn apply_eligibility_text(
    texts: &[&str],
    applicants: &[&str],
    code_states_age: bool,
    norm: &mut NormalizedProgram,
) {
    use mazimi_core::eligibility_text::AgeBand;
    let own: Vec<&str> = [Some(norm.title.as_str()), norm.provider_name.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let coded = code_states_age.then_some(AgeBand {
        min: norm.min_age,
        max: norm.max_age,
    });
    let (facts, served) =
        crate::eligibility_text::read(texts, applicants, &own, coded, &norm.regions);
    (norm.min_age, norm.max_age) = (served.min, served.max);
    norm.eligibility_text = facts;
}

/// Names the people the `applicants` texts let in beside the ages, once all
/// ages are read. Nobody, where the title or what is given names more.
fn tell_other_ways(applicants: &[&str], given: Option<&str>, norm: &mut NormalizedProgram) {
    let age = norm.eligibility_text.as_mut().and_then(|t| t.age.as_mut());
    if let Some(age) = age.filter(|age| age.other_routes) {
        let ways = crate::eligibility_text::other_ways(applicants, &age.stated);
        let beside = [norm.title.as_str(), given.unwrap_or("")];
        if !crate::eligibility_text::names_others(&beside, &ways) {
            age.ways = ways;
        }
    }
}

/// The non-empty text fields of a payload.
pub(crate) fn texts_of<'a>(p: &'a serde_json::Value, fields: &[&str]) -> Vec<&'a str> {
    fields
        .iter()
        .filter_map(|f| p[*f].as_str())
        .filter(|t| !t.trim().is_empty())
        .collect()
}

/// One stated application round in stored form: whole Korean days.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ApplicationRound {
    pub start: Option<DateTime<Utc>>,
    pub end: DateTime<Utc>,
}

/// The round a programme stands in today (Korean date).
fn current_round_on(
    rounds: Option<&[crate::sources::gov_benefits::StatedWindow]>,
) -> Option<crate::sources::gov_benefits::StatedWindow> {
    let today = mazimi_core::seoul_date(Utc::now());
    rounds
        .filter(|r| !r.is_empty())
        .map(|r| crate::sources::gov_benefits::current_round(r, today))
}

/// Rounds worth storing: only several.
fn stored_rounds(
    rounds: Option<&[crate::sources::gov_benefits::StatedWindow]>,
) -> Option<Vec<ApplicationRound>> {
    rounds.filter(|r| r.len() > 1).map(|r| {
        r.iter()
            .map(|w| ApplicationRound {
                start: w.start.map(kst_start_of_day),
                end: kst_end_of_day(w.end),
            })
            .collect()
    })
}

/// Determine program_status from application window relative to now (UTC).
///
/// - No dates at all  → "active" (assume always-open)
/// - Before start     → "upcoming"
/// - Within window    → "active"
/// - After end        → "closed", unless the window is a business period
///   (`business`, the source's own) still held for its source
///   ([`mazimi_core::intake::held_until`])
fn compute_program_status(
    business: Option<(NaiveDate, NaiveDate)>,
    start: Option<chrono::DateTime<Utc>>,
    end: Option<chrono::DateTime<Utc>>,
) -> &'static str {
    status_on(Utc::now(), business, start, end)
}

fn status_on(
    now: DateTime<Utc>,
    business: Option<(NaiveDate, NaiveDate)>,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
) -> &'static str {
    use mazimi_core::{deadline_date, intake, seoul_date};
    let held = |end: DateTime<Utc>| {
        let last = deadline_date(end);
        start.is_some_and(|start| intake::is_business_period(seoul_date(start), last, business))
            && now < intake::held_until(last)
    };
    if start.is_some_and(|start| now < start) {
        "upcoming"
    } else if end.is_some_and(|end| now > end && !held(end)) {
        "closed"
    } else {
        "active"
    }
}

/// Korea Standard Time has no daylight saving, so a fixed +09:00 is exact.
const KST_OFFSET: Duration = Duration::hours(9);

/// The first instant of a Korean calendar day: 00:00 KST = 15:00Z the day before.
pub fn kst_start_of_day(date: NaiveDate) -> DateTime<Utc> {
    date.and_time(NaiveTime::MIN).and_utc() - KST_OFFSET
}

/// The last whole second of a Korean calendar day: 23:59:59 KST = 14:59:59Z.
/// An upstream "~ 20261231" deadline means the applicant has all of Dec 31 in
/// Korea, so the program must stay open until then.
pub fn kst_end_of_day(date: NaiveDate) -> DateTime<Utc> {
    kst_start_of_day(date) + Duration::seconds(24 * 60 * 60 - 1)
}

/// Parse a calendar date from the first `len` bytes of `s` when they are all
/// ASCII digits (and the separator positions in `sep_at` are non-digits).
/// Upstream fields carry free text such as "예산소진시까지" or "상시모집";
/// multi-byte input must never be byte-sliced, so this returns None instead.
fn parse_fixed_width_date(s: &str, len: usize, sep_at: &[usize]) -> Option<NaiveDate> {
    let s = s.trim();
    let head = s.get(..len)?;
    let digit_positions_ok = head
        .bytes()
        .enumerate()
        .all(|(index, byte)| sep_at.contains(&index) || byte.is_ascii_digit());
    if !digit_positions_ok || !head.is_ascii() {
        return None;
    }
    let year: i32 = head[0..4].parse().ok()?;
    let (month_at, day_at) = if sep_at.is_empty() { (4, 6) } else { (5, 8) };
    let month: u32 = head[month_at..month_at + 2].parse().ok()?;
    let day: u32 = head[day_at..day_at + 2].parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

/// Parse "YYYYMMDD" → calendar date. Callers pick the KST boundary.
fn parse_yyyymmdd(s: Option<&str>) -> Option<NaiveDate> {
    parse_fixed_width_date(s?, 8, &[])
}

/// Parse "YYYY-MM-DD" (any single-byte separator) → calendar date.
fn parse_yyyy_mm_dd(s: Option<&str>) -> Option<NaiveDate> {
    parse_fixed_width_date(s?, 10, &[4, 7])
}

/// Read-only dry run of the intake-signal mapping (온통청년 aplyPrdSeCd,
/// gov_benefits 신청기한) over an export of production snapshots: one JSON
/// object per line with the fields the normalizer reads and the program's
/// current state. The export query is in the handoff report
/// `stale-intake-signals.md`. Nothing is written anywhere.
///
/// `INTAKE_DRY_RUN=/path/intake.jsonl cargo test -p mazimi-worker --lib
/// intake_dry_run -- --ignored --nocapture`; `INTAKE_DRY_RUN_OUT` optionally
/// receives the ids of programs that would stop being available.
#[cfg(test)]
mod intake_dry_run {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(serde::Deserialize)]
    struct Row {
        source: String,
        source_id: String,
        payload: serde_json::Value,
        program: Option<Current>,
    }

    #[derive(serde::Deserialize)]
    struct Current {
        id: Uuid,
        is_active: bool,
        status: String,
        reason: Option<String>,
        start: Option<DateTime<Utc>>,
        end: Option<DateTime<Utc>>,
        deadline: Option<DateTime<Utc>>,
        valid_until: Option<DateTime<Utc>>,
        available: bool,
        date_override: bool,
    }

    /// The row after one fresh fetch (`upsert_program`) and one expiry run
    /// (`expire_all_programs`), mirrored from their SQL.
    fn after_sync(cur: &Current, norm: &NormalizedProgram, now: DateTime<Utc>) -> (bool, bool) {
        let status = program_status_for(norm);
        // An admin-approved AI window wins while the raw payload is unchanged.
        let (start, end) = if cur.date_override {
            (cur.start, cur.end)
        } else {
            (norm.application_start_at, norm.application_end_at)
        };
        let reopened = !cur.is_active
            && matches!(cur.reason.as_deref(), Some("expired" | "source_removed"))
            && status != "closed";
        let mut active = cur.is_active || reopened;
        let last = [cur.valid_until, cur.deadline, end]
            .into_iter()
            .flatten()
            .min();
        if active && last.is_some_and(|last| last <= now) {
            active = false;
        }
        let available = active
            && mazimi_core::models::OPEN_PROGRAM_STATUSES.contains(&status)
            && start.is_none_or(|s| s <= now)
            && last.is_none_or(|l| l > now);
        (available, reopened)
    }

    #[test]
    #[ignore = "needs INTAKE_DRY_RUN export"]
    fn intake_dry_run() {
        let Ok(path) = std::env::var("INTAKE_DRY_RUN") else {
            return;
        };
        let now = Utc::now();
        let mut counts: BTreeMap<String, i64> = BTreeMap::new();
        let mut bump = |key: String| *counts.entry(key).or_default() += 1;
        let mut closed_ids = Vec::new();
        for line in std::fs::read_to_string(path).unwrap().lines() {
            let row: Row = serde_json::from_str(line).expect("export line is JSON");
            let src = row.source.as_str();
            let Some(cur) = row.program else {
                bump(format!("{src}: snapshot without program row"));
                continue;
            };
            let norm = normalize(src, &row.source_id, &row.payload, &HashSet::new());
            let (available, reopened) = after_sync(&cur, &norm, now);
            bump(format!("{src}: programs"));
            if cur.available {
                bump(format!("{src}: available before"));
            }
            if available {
                bump(format!("{src}: available after"));
            }
            if cur.available && !available {
                bump(format!("{src}: becomes unavailable"));
                closed_ids.push(cur.id.to_string());
            }
            if !cur.available && available {
                bump(format!("{src}: becomes available"));
            }
            if reopened {
                bump(format!("{src}: automatic closure reopened"));
            }
            if src == "youth_center" {
                let code = row.payload["aplyPrdSeCd"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let code = if code.is_empty() {
                    "blank".into()
                } else {
                    code
                };
                bump(format!("youth_center {code}: programs"));
                if cur.available {
                    bump(format!("youth_center {code}: available before"));
                }
                if cur.available && !available {
                    bump(format!("youth_center {code}: becomes unavailable"));
                }
                if cur.reason.as_deref() == Some("manual") {
                    bump(format!("youth_center {code}: manual hold (left closed)"));
                }
                let new_status = program_status_for(&norm);
                if new_status != cur.status {
                    bump(format!(
                        "youth_center {code}: status {} -> {new_status}",
                        cur.status
                    ));
                }
            }
            if src == "gov_benefits"
                && (norm.application_start_at.is_some() || norm.application_end_at.is_some())
            {
                bump("gov_benefits dated: programs".into());
                if cur.start.is_none() && cur.end.is_none() {
                    bump("gov_benefits dated: dates newly filled".into());
                }
                if cur.date_override {
                    bump("gov_benefits dated: AI override kept".into());
                }
                let end = norm.application_end_at;
                let start = norm.application_start_at;
                let phase = if end.is_some_and(|e| e <= now) {
                    "window passed (closed, then expired)"
                } else if start.is_some_and(|s| s > now) {
                    "window not open yet (upcoming)"
                } else {
                    "window open now"
                };
                bump(format!("gov_benefits dated: {phase}"));
                if cur.available {
                    bump(format!("gov_benefits dated, available before: {phase}"));
                }
            }
        }
        for (key, value) in &counts {
            println!("{value:>7}  {key}");
        }
        if let Ok(out) = std::env::var("INTAKE_DRY_RUN_OUT") {
            std::fs::write(out, closed_ids.join("\n")).unwrap();
        }
    }
}

/// Read-only dry run of the eligibility/scope mapping (gov_benefits v6,
/// youth_center v7, local_welfare v5, welfare ↔ 보조금24 dedup) over an
/// export of production snapshots: one JSON object per line,
/// `{"source", "source_id", "payload", "program": {"id", "regions", "min_age",
/// "max_age", "is_active", ...} | null}`, e.g. exported read-only with
/// `psql -At -c "SELECT json_build_object('source', s.source_name,
/// 'source_id', s.source_id, 'payload', s.raw_payload, 'program', (SELECT
/// json_build_object('id', p.id, 'title', p.title, 'regions', p.regions,
/// 'is_active', p.is_active, 'served', true, 'min_age', p.min_age, 'max_age',
/// p.max_age, 'region_districts', p.region_districts, 'source_rule', (SELECT
/// r.hard_filter_json FROM
/// eligibility_rules r WHERE r.program_id = p.id ORDER BY r.version DESC
/// LIMIT 1)) FROM programs p WHERE p.source_type = s.source_name AND
/// p.source_id = s.source_id)) FROM source_snapshots s WHERE s.source_name IN
/// ('gov_benefits', 'youth_center', 'national_welfare', 'local_welfare')"`.
/// `source_rule` (the latest hard filter) is optional; with it the run
/// reports which programmes gain, change or lose source-code conditions.
/// Nothing is written anywhere.
///
/// `RECO_DRY_RUN=/path/snapshots.jsonl cargo test -p mazimi-worker --lib
/// reco_ingestion_dry_run -- --ignored --nocapture`; `RECO_DRY_RUN_OUT`
/// optionally receives per-change program ids (TSV) for spot checks.
#[cfg(test)]
mod reco_ingestion_dry_run {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(serde::Deserialize)]
    struct Row {
        source: String,
        source_id: String,
        payload: serde_json::Value,
        program: Option<Current>,
    }

    #[derive(serde::Deserialize)]
    struct Current {
        id: Uuid,
        title: Option<String>,
        regions: Option<Vec<String>>,
        is_active: bool,
        #[serde(default)]
        source_rule: Option<serde_json::Value>,
        /// Served columns, compared when the export carries them
        /// (`served: true`).
        #[serde(default)]
        served: bool,
        #[serde(default)]
        min_age: Option<i32>,
        #[serde(default)]
        max_age: Option<i32>,
        #[serde(default)]
        region_districts: Option<Vec<String>>,
    }

    /// `field` of a leaf, `any(a|b)` of a group: what a condition checks.
    fn rule_shape(rule: &serde_json::Value) -> String {
        match rule["any"].as_array() {
            Some(children) => format!(
                "any({})",
                children
                    .iter()
                    .map(rule_shape)
                    .collect::<Vec<_>>()
                    .join("|")
            ),
            None => format!(
                "{}{}",
                rule["field"].as_str().unwrap_or("?"),
                if rule["severity"] == "label" {
                    "~label"
                } else {
                    ""
                }
            ),
        }
    }

    fn scope_kind(regions: &[String]) -> &'static str {
        if regions.is_empty() {
            "nationwide"
        } else if regions.iter().any(|r| r == crate::regions::UNKNOWN) {
            "unknown"
        } else {
            "regional"
        }
    }

    #[test]
    #[ignore = "needs RECO_DRY_RUN export"]
    fn reco_ingestion_dry_run() {
        let Ok(path) = std::env::var("RECO_DRY_RUN") else {
            return;
        };
        let mut counts: BTreeMap<String, i64> = BTreeMap::new();
        let mut bump = |key: String| *counts.entry(key).or_default() += 1;
        let mut changes: Vec<String> = Vec::new();
        let mut gov_cache = Vec::new();
        let mut welfare = Vec::new();
        for line in std::fs::read_to_string(path).unwrap().lines() {
            let row: Row = serde_json::from_str(line).expect("export line is JSON");
            let src = row.source.as_str();
            let Some(cur) = row.program else {
                bump(format!("{src}: snapshot without program row"));
                continue;
            };
            let mut norm = normalize(src, &row.source_id, &row.payload, &HashSet::new());
            if validate_normalized_program(&mut norm).is_err() {
                bump(format!("{src}: rejected by validation"));
                continue;
            }
            bump(format!("{src}: programs"));
            let id = cur.id.to_string();
            let note = |key: String, changes: &mut Vec<String>| {
                changes.push(format!(
                    "{key}\t{id}\t{}",
                    cur.title.as_deref().unwrap_or("")
                ));
            };
            let before = cur.regions.clone().unwrap_or_default();
            let (was, now) = (scope_kind(&before), scope_kind(&norm.regions));
            let mut sorted_before = before.clone();
            sorted_before.sort();
            if was != now {
                let key = format!("{src}: scope {was} -> {now}");
                bump(key.clone());
                note(key, &mut changes);
            } else if sorted_before != norm.regions {
                bump(format!("{src}: scope regions changed ({was})"));
            }
            if let Some(n) = norm.scope_note {
                let key = format!("{src}: scope note {n}");
                bump(key.clone());
                note(key, &mut changes);
            }
            match norm.region_districts.as_deref() {
                Some([]) => bump(format!("{src}: districts sido-wide (empty list)")),
                Some(_) => bump(format!("{src}: districts listed")),
                None if src == "local_welfare"
                    && row.payload["sggNm"]
                        .as_str()
                        .is_some_and(|s| !s.trim().is_empty()) =>
                {
                    let key = format!("{src}: sggNm not resolved to a district");
                    bump(key.clone());
                    note(key, &mut changes);
                }
                None => {}
            }
            if cur.served {
                let active = if cur.is_active {
                    " (active)"
                } else {
                    " (inactive)"
                };
                if (cur.min_age, cur.max_age) != (norm.min_age, norm.max_age) {
                    let key = format!(
                        "{src}: age band {:?}-{:?} -> {:?}-{:?}{active}",
                        cur.min_age, cur.max_age, norm.min_age, norm.max_age
                    );
                    bump(format!("{src}: age band changes{active}"));
                    note(key, &mut changes);
                }
                let sorted = |d: &Option<Vec<String>>| {
                    d.clone().map(|mut d| {
                        d.sort();
                        d
                    })
                };
                if sorted(&cur.region_districts) != sorted(&norm.region_districts) {
                    let key = format!(
                        "{src}: districts {:?} -> {:?}{active}",
                        cur.region_districts, norm.region_districts
                    );
                    bump(format!("{src}: districts change{active}"));
                    note(key, &mut changes);
                }
                if sorted_before != norm.regions {
                    bump(format!("{src}: regions change{active}"));
                }
            }
            if norm.min_age.is_some() || norm.max_age.is_some() {
                bump(format!("{src}: has an age band"));
            }
            if norm.source_status == Some("closed") && src == "gov_benefits" {
                let key = "gov_benefits: closed by 신청기한 (신규신청불가)".to_string();
                bump(key.clone());
                if cur.is_active {
                    note(key, &mut changes);
                }
            }
            if let Some(types) = &norm.applicant_types {
                bump(format!("{src}: applicant_types {}", types.join("+")));
                if !types.iter().any(|t| t == "individual" || t == "household") {
                    let key = format!("{src}: no individual or household applicant");
                    bump(key.clone());
                    if cur.is_active {
                        bump(format!(
                            "{src}: no individual or household applicant (active)"
                        ));
                    }
                }
            }
            if norm.target_groups.is_some() {
                bump(format!("{src}: target_groups set"));
            }
            if norm.target_household_types.is_some() {
                bump(format!("{src}: target_household_types set"));
            }
            if norm.target_gender.is_some() {
                bump(format!("{src}: target_gender set"));
            }
            if norm.income_median_bands.is_some() {
                bump(format!("{src}: income_median_bands set"));
            }
            if src == "gov_benefits" {
                if row.payload[crate::sources::gov_benefits::SUPPORT_CONDITIONS_KEY].is_object() {
                    bump("gov_benefits: supportConditions present".into());
                }
                let personal = norm
                    .applicant_types
                    .as_ref()
                    .is_none_or(|a| a.iter().any(|t| t == "individual" || t == "household"));
                if cur.is_active
                    && personal
                    && now != "unknown"
                    && norm.scope_note != Some(crate::regions::NOTE_NATIONAL_AREA_CONDITION)
                {
                    gov_cache.push(GovCacheEntry::new(
                        cur.id,
                        &norm.title,
                        norm.provider_name.as_deref().unwrap_or(""),
                        norm.regions.clone(),
                    ));
                }
            }
            if src == "youth_center" {
                if let Some(c) = &norm.youth_conditions {
                    for (flag, label) in [
                        (c.employment_statuses.is_some(), "employment rule"),
                        (c.employment_requirements.is_some(), "jobCd restricted"),
                        (c.enrollment_statuses.is_some(), "enrollment_statuses gate"),
                        (c.education_requirements.is_some(), "schoolCd restricted"),
                        (c.marital_status.is_some(), "marital status"),
                        (c.major_requirements.is_some(), "major restricted"),
                        (c.education_stages.is_some(), "education_stage rule"),
                        (c.major_categories.is_some(), "major_category rule"),
                        (
                            c.income_annual_max_manwon.is_some()
                                || c.income_annual_min_manwon.is_some(),
                            "annual income bounds",
                        ),
                        (
                            c.income_condition_text.is_some(),
                            "income free text (AI queue)",
                        ),
                    ] {
                        if flag {
                            bump(format!("youth_center: {label}"));
                        }
                    }
                }
            }
            if matches!(src, "youth_center" | "gov_benefits") {
                let desired = &norm.source_rule_conditions;
                let current: Vec<serde_json::Value> =
                    mazimi_core::rule_engine::top_level_conditions(cur.source_rule.as_ref())
                        .into_iter()
                        .filter(|c| mazimi_core::rule_engine::is_source_condition(c))
                        .cloned()
                        .collect();
                let active = if cur.is_active {
                    " (active)"
                } else {
                    " (inactive)"
                };
                if !desired.is_empty() {
                    bump(format!("{src}: writes a source-code rule{active}"));
                }
                for rule in desired {
                    bump(format!("{src}: rule {}{active}", rule_shape(rule)));
                }
                let change = match (current.is_empty(), desired.is_empty()) {
                    (true, false) => Some("gains a source-code rule"),
                    (false, true) => Some("loses its source-code rule"),
                    (false, false) if current != *desired => Some("source-code rule changes"),
                    _ => None,
                };
                if let Some(change) = change {
                    let key = format!("{src}: {change}{active}");
                    bump(key.clone());
                    note(key, &mut changes);
                    let had: Vec<String> = current.iter().map(rule_shape).collect();
                    for shape in desired.iter().map(rule_shape) {
                        if !had.contains(&shape) {
                            bump(format!("{src}: adds {shape}{active}"));
                        }
                    }
                }
            }
            if matches!(src, "national_welfare" | "local_welfare") && cur.is_active {
                let jurisdiction = welfare_jurisdiction(src, &row.payload, &norm);
                welfare.push((
                    src.to_string(),
                    id.clone(),
                    norm.title.clone(),
                    norm.regions.clone(),
                    jurisdiction,
                ));
            }
        }
        for (src, id, title, regions, jurisdiction) in welfare {
            let dup = jurisdiction
                .as_deref()
                .and_then(|j| find_gov_benefits_duplicate(&title, j, &regions, &gov_cache));
            if let Some(dup) = dup {
                let key = format!("{src}: retired as duplicate of gov_benefits");
                bump(key.clone());
                changes.push(format!("{key}\t{id}\t{title}\t{}", dup.id));
            }
        }
        for (key, value) in &counts {
            println!("{value:>7}  {key}");
        }
        if let Ok(out) = std::env::var("RECO_DRY_RUN_OUT") {
            std::fs::write(out, changes.join("\n")).unwrap();
        }
    }
}

#[cfg(test)]
mod date_parsing_tests {
    use super::*;

    #[test]
    fn korean_free_text_dates_are_none_not_panics() {
        // Byte 4 of "예산소진시까지" is inside a multi-byte character; the old
        // slice-based parser panicked here and took down the whole daily run.
        assert_eq!(parse_yyyymmdd(Some("예산소진시까지")), None);
        assert_eq!(parse_yyyy_mm_dd(Some("상시모집")), None);
        assert_eq!(parse_yyyy_mm_dd(Some("상시모집 2026년")), None);
        assert_eq!(parse_yyyymmdd(Some("2026년12월31일")), None);
        assert_eq!(parse_yyyymmdd(Some("")), None);
        assert_eq!(parse_yyyymmdd(Some("2026123")), None);
        assert_eq!(parse_yyyymmdd(Some("20261332")), None);
        assert_eq!(parse_yyyy_mm_dd(Some("2026-1-01")), None);
    }

    #[test]
    fn digit_dates_parse_with_trailing_text_ignored() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        assert_eq!(parse_yyyymmdd(Some("20261231")), Some(date));
        assert_eq!(parse_yyyymmdd(Some(" 20261231 ")), Some(date));
        assert_eq!(parse_yyyy_mm_dd(Some("2026-12-31")), Some(date));
        assert_eq!(parse_yyyy_mm_dd(Some("2026.12.31")), Some(date));
        assert_eq!(parse_yyyy_mm_dd(Some("2026-12-31T00:00:00")), Some(date));
    }

    #[test]
    fn application_windows_cover_the_whole_korean_day() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        assert_eq!(
            kst_start_of_day(date).to_rfc3339(),
            "2026-12-30T15:00:00+00:00"
        );
        assert_eq!(
            kst_end_of_day(date).to_rfc3339(),
            "2026-12-31T14:59:59+00:00"
        );
        // 10:00 KST on the deadline day is still inside the window.
        let morning_kst: DateTime<Utc> = "2026-12-31T01:00:00Z".parse().unwrap();
        assert!(morning_kst < kst_end_of_day(date));
        assert_eq!(
            compute_program_status(None, None, Some(kst_end_of_day(date))),
            "active"
        );
    }

    #[test]
    fn youth_center_free_text_window_normalizes_without_dates() {
        let raw = serde_json::json!({
            "plcyNo": "R1", "plcyNm": "예산 소진형 지원", "aplyYmd": "예산소진시까지"
        });
        let normalized = normalize("youth_center", "R1", &raw, &HashSet::new());
        assert_eq!(normalized.application_start_at, None);
        assert_eq!(normalized.application_end_at, None);
        let raw = serde_json::json!({"상품명": "상시 장학", "모집시작일": "상시모집", "모집종료일": "상시모집"});
        let normalized = normalize("scholarship", "K1", &raw, &HashSet::new());
        assert_eq!(normalized.application_start_at, None);
        assert_eq!(normalized.application_end_at, None);
    }

    #[test]
    fn scholarship_uses_the_last_society_deadline_only_for_the_matching_round() {
        let mut raw = serde_json::json!({"운영기관명":"재단법인 한독제석재단", "상품명":"연구지원금",
            "모집시작일":"2026-11-03","모집종료일":"2026-12-14", "선발방법 상세내용":"○ 학회 추천○ 서류 심사"});
        let p = normalize_scholarship(&raw);
        assert_eq!(
            p.screening_method.as_deref(),
            Some("○ 학회 추천○ 서류 심사")
        );
        assert_eq!(
            p.application_end_at.unwrap().to_rfc3339(),
            "2026-12-09T14:59:59+00:00"
        );
        raw["모집종료일"] = "2027-12-14".into();
        assert_eq!(
            normalize_scholarship(&raw)
                .application_end_at
                .unwrap()
                .to_rfc3339(),
            "2027-12-14T14:59:59+00:00"
        );
    }

    #[test]
    fn scholarship_keeps_its_documents_field() {
        let raw = serde_json::json!({"상품명": "상시 장학"});
        assert_eq!(normalize_scholarship(&raw).submission_documents, None);
        let with_documents =
            serde_json::json!({"상품명": "장학", "제출서류 상세내용": " ○ 신청서○ 재학증명서 "});
        assert_eq!(
            normalize_scholarship(&with_documents)
                .submission_documents
                .as_deref(),
            Some("○ 신청서○ 재학증명서")
        );
    }

    #[test]
    fn scraper_deadline_uses_korean_end_of_day() {
        let expected = kst_end_of_day(NaiveDate::from_ymd_opt(2026, 4, 30).unwrap());
        for text in [
            "~2026.04.30",
            "2026년 4월 30일까지",
            "20260430",
            "2026-04-30",
        ] {
            assert_eq!(parse_scraper_deadline(text), Some(expected), "{text}");
        }
        assert_eq!(parse_scraper_deadline("상시"), None);
    }
}

// ── Cross-source duplicate detection (national_welfare ↔ youth_center) ──────
//
// 온통청년 (youth_center) and 복지로's 중앙부처 서비스 (national_welfare) list
// some national youth programmes twice (청년내일저축계좌, 국민취업지원제도).
// The 온통청년 row stays and takes 복지로's deep link; the 복지로 row is retired
// as a duplicate. A pair is one programme only on structured facts both
// sources carry, the same rule as the 보조금24 check below:
// - the same title key ([`cross_source_title_key`]: years, brackets and
//   spacing removed, round numbers kept, so "1차" and "2차" stay apart);
// - the same ministry: 복지로's 소관부처 (`jurMnofNm`) opens the 온통청년 row's
//   주관기관 (`sprvsnInstCdNm`) or 등록 상위기관 (`rgtrHghrkInstCdNm`);
// - the same residence scope: both nationwide ([`nationwide`]: 온통청년
//   lists every sido for a national programme) or the same sidos. A
//   시·도 programme that shares a ministry programme's name ("청년월세
//   지원", 경남) is never the national one.
// Title similarity only breaks a tie between rows that already match on all
// three; a tie it cannot break matches nothing. The match must also be unique
// from the other side: when another row of the record's own source names the
// same 온통청년 row, none of them is retired (`DedupCaches::peers`).
//
// local_welfare is EXCLUDED: its 1,202 청년-tagged rows (2026-07) are mostly
// generically named 시·군·구 programmes (공공근로사업, 결혼축하금 지원사업)
// whose 온통청년 copies cannot be told apart by a ministry; they are checked
// against 보조금24 only, by jurisdiction.

struct YouthCenterCacheEntry {
    id: Uuid,
    title: String,
    official_url: Option<String>,
    /// [`compact`] 주관기관 (`sprvsnInstCdNm`, the stored `provider_name`)
    /// and 등록 상위기관 (`rgtrHghrkInstCdNm`), either of which names the
    /// ministry of a national programme.
    jurisdictions: Vec<String>,
    /// Resolved residence regions, sorted; see [`nationwide`].
    regions: Vec<String>,
}

/// Load the youth_center programs users can see (`current_programs`: an
/// 온통청년 마감 keeps `is_active` but must not hide the 복지로 copy) for
/// in-memory duplicate matching. Cheap at current scale (~2k rows); run once
/// per national_welfare ingestion run, not once per record.
async fn load_youth_center_cache(pool: &PgPool) -> Result<Vec<YouthCenterCacheEntry>> {
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        Uuid,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<Vec<String>>,
    )> = sqlx::query_as(&format!(
        "SELECT p.id, p.title, p.official_url, p.provider_name, \
                p.raw_payload->>'rgtrHghrkInstCdNm', p.regions \
         FROM programs p WHERE p.source_type = $1 AND {}",
        WELFARE_TARGET_SQL
    ))
    .bind("youth_center")
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|(id, title, official_url, provider, registrar, regions)| {
            youth_cache_entry(id, title, official_url, provider, registrar, regions)
        })
        .collect())
}

fn youth_cache_entry(
    id: Uuid,
    title: String,
    official_url: Option<String>,
    provider: Option<String>,
    registrar: Option<String>,
    regions: Option<Vec<String>>,
) -> YouthCenterCacheEntry {
    let jurisdictions = [provider, registrar]
        .into_iter()
        .flatten()
        .map(|name| compact(&name))
        .filter(|name| !name.is_empty())
        .collect();
    let mut regions = regions.unwrap_or_default();
    regions.sort();
    YouthCenterCacheEntry {
        id,
        title,
        official_url,
        jurisdictions,
        regions,
    }
}

/// A residence scope that covers the whole country: no region (nationwide)
/// or every sido.
fn nationwide(regions: &[String]) -> bool {
    regions.is_empty()
        || mazimi_core::agent::REGION_CODES
            .iter()
            .all(|code| regions.iter().any(|r| r == code))
}

/// Whether two resolved scopes are the same: both nationwide, or the same
/// sidos. An unknown scope is never the same as anything.
fn same_scope(a: &[String], b: &[String]) -> bool {
    let unknown = |r: &[String]| r.iter().any(|x| x == crate::regions::UNKNOWN);
    if unknown(a) || unknown(b) {
        return false;
    }
    if nationwide(a) || nationwide(b) {
        return nationwide(a) && nationwide(b);
    }
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    a.sort();
    b.sort();
    a == b
}

/// The 온통청년 row a national_welfare record is a copy of (see the section
/// comment): same title key, same ministry, same residence scope; title
/// similarity breaks a tie, and an unbroken tie matches nothing.
fn find_youth_center_duplicate<'a>(
    title: &str,
    jurisdiction: &str,
    regions: &[String],
    cache: &'a [YouthCenterCacheEntry],
) -> Option<&'a YouthCenterCacheEntry> {
    let key = cross_source_title_key(title);
    let jurisdiction = compact(jurisdiction);
    if key.chars().count() < 3 || jurisdiction.is_empty() {
        return None;
    }
    let mut candidates: Vec<(f64, &YouthCenterCacheEntry)> = cache
        .iter()
        .filter(|entry| youth_center_title_match(&key, &jurisdiction, regions, entry))
        .map(|entry| {
            (
                dice_bigram_similarity(&compact(title), &compact(&entry.title)),
                entry,
            )
        })
        .collect();
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    match candidates.as_slice() {
        [] => None,
        [(_, only)] => Some(only),
        [(best, entry), (next, _), ..] => (best > next).then_some(*entry),
    }
}

/// Whether a welfare row (title key, [`compact`] jurisdiction, regions)
/// names `entry` by title: the same key, a jurisdiction of the entry that
/// starts with the row's, the same residence scope.
fn youth_center_title_match(
    key: &str,
    jurisdiction: &str,
    regions: &[String],
    entry: &YouthCenterCacheEntry,
) -> bool {
    key.chars().count() >= 3
        && !jurisdiction.is_empty()
        && cross_source_title_key(&entry.title) == key
        && entry
            .jurisdictions
            .iter()
            .any(|j| j.starts_with(jurisdiction))
        && same_scope(regions, &entry.regions)
}

/// Normalize a program title for duplicate detection: strip parenthetical
/// notes, 4-digit years (optionally followed by "년"), punctuation and all
/// whitespace. Other digits stay: "1차" and "2차", "1인 가구" name what the
/// programme is.
fn normalize_title_for_dedup(title: &str) -> String {
    let no_parens = strip_parenthetical(title);
    let chars: Vec<char> = no_parens.chars().collect();
    let mut out = String::with_capacity(chars.len());
    let mut i = 0;
    while i < chars.len() {
        // Skip a run of exactly 4 digits (a year mention), optionally
        // followed by '년'.
        let run = chars[i..].iter().take_while(|c| c.is_ascii_digit()).count();
        if run == 4 && (i == 0 || !chars[i - 1].is_ascii_digit()) {
            i += 4;
            if i < chars.len() && chars[i] == '년' {
                i += 1;
            }
            continue;
        }
        if run > 0 {
            out.extend(&chars[i..i + run]);
            i += run;
            continue;
        }
        let c = chars[i];
        if c.is_whitespace() || matches!(c, '.' | '-' | '/' | ':' | '~' | ',') {
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// Strip `(...)` parenthetical notes (non-nested-aware but tolerant of stray
/// unmatched parens, since these are free-text government titles).
fn strip_parenthetical(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => {
                if depth > 0 {
                    depth -= 1;
                }
            }
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Sørensen-Dice coefficient over character bigrams (multiset intersection).
/// Unicode-safe: operates on `char`, not bytes, so multi-byte Korean
/// characters are never split mid-codepoint.
fn dice_bigram_similarity(a: &str, b: &str) -> f64 {
    fn bigrams(s: &str) -> Vec<(char, char)> {
        let chars: Vec<char> = s.chars().collect();
        if chars.len() < 2 {
            return Vec::new();
        }
        chars.windows(2).map(|w| (w[0], w[1])).collect()
    }

    let ba = bigrams(a);
    let bb = bigrams(b);
    if ba.is_empty() || bb.is_empty() {
        return 0.0;
    }

    let mut counts: HashMap<(char, char), i32> = HashMap::new();
    for bg in &ba {
        *counts.entry(*bg).or_insert(0) += 1;
    }
    let mut intersection = 0i32;
    for bg in &bb {
        if let Some(c) = counts.get_mut(bg) {
            if *c > 0 {
                *c -= 1;
                intersection += 1;
            }
        }
    }

    2.0 * intersection as f64 / (ba.len() + bb.len()) as f64
}

/// Per-run caches for cross-source duplicate checks, loaded once per run.
/// A cache that failed to load is `None`: it retires nothing.
#[derive(Default)]
pub(crate) struct DedupCaches {
    /// national_welfare ↔ youth_center (title only; see above).
    youth: Option<Vec<YouthCenterCacheEntry>>,
    /// national/local welfare ↔ 보조금24 (title and jurisdiction).
    gov: Option<Vec<GovCacheEntry>>,
    /// 온통청년 ↔ 보조금24, both ways: the other source's rows (see
    /// [`ServiceEntry`]).
    services: Option<ServiceCache>,
    /// The welfare source's own rows: a title match another of them also
    /// has is ambiguous and merges nothing.
    peers: Vec<WelfarePeer>,
    /// A welfare record's match that is itself a retired duplicate, to the
    /// visible row its chain ends at (`program_duplicate_root`): the record
    /// is retired behind that row, never behind a hidden one.
    roots: HashMap<Uuid, Uuid>,
    /// Every cache this source uses loaded, so "no match" is authoritative:
    /// each record is re-checked on every run, unchanged or not, and an
    /// earlier duplicate retirement that no longer matches is undone.
    recheck: bool,
}

/// Which row of another source a record duplicates.
#[derive(Clone, Copy)]
enum DuplicateOf<'a> {
    YouthCenter(&'a YouthCenterCacheEntry),
    GovBenefits(&'a GovCacheEntry),
    /// 온통청년 ↔ 보조금24, either way.
    Service(&'a ServiceEntry),
}

impl DuplicateOf<'_> {
    fn id(self) -> Uuid {
        match self {
            Self::YouthCenter(e) => e.id,
            Self::GovBenefits(e) => e.id,
            Self::Service(e) => e.id,
        }
    }

    fn item_status(self) -> &'static str {
        match self {
            Self::YouthCenter(_) => "duplicate_of_youth_center",
            Self::GovBenefits(_) => "duplicate_of_gov_benefits",
            Self::Service(e) => e.item_status,
        }
    }
}

impl DedupCaches {
    /// The welfare source's own rows. Without them a title match cannot be
    /// shown unique, so a failed load fails closed: nothing is matched.
    fn set_peers(&mut self, source_name: &str, peers: Result<Vec<WelfarePeer>>) {
        match peers {
            Ok(peers) => self.peers = peers,
            Err(e) => {
                warn!(source = source_name, error = %e, "failed to load the source's own rows, continuing without dedup");
                self.youth = None;
                self.gov = None;
                self.peers = Vec::new();
            }
        }
    }

    /// Every cache `source_name` uses is loaded (see `recheck`).
    fn complete(&self, source_name: &str) -> bool {
        match source_name {
            "national_welfare" => self.youth.is_some() && self.gov.is_some(),
            "local_welfare" => self.gov.is_some(),
            "youth_center" | "gov_benefits" => self.services.is_some(),
            _ => false,
        }
    }

    /// The row a welfare record matching `id` is retired behind.
    fn root(&self, id: Uuid) -> Uuid {
        self.roots.get(&id).copied().unwrap_or(id)
    }

    /// 온통청년 first (national_welfare only), then 보조금24.
    fn find_duplicate(
        &self,
        source_name: &str,
        source_id: &str,
        payload: &serde_json::Value,
        norm: &NormalizedProgram,
    ) -> Option<DuplicateOf<'_>> {
        if matches!(source_name, "youth_center" | "gov_benefits") {
            if !SERVICE_PAIR_MERGE_ENABLED {
                return None;
            }
            let services = self.services.as_ref()?;
            let own =
                ServiceEntry::of_record(source_name, source_id, payload, norm, &services.bundled)?;
            return find_service_duplicate(&own, &services.rows, &services.peers)
                .filter(|entry| own.same_service(entry).is_some_and(ServiceMatch::merges))
                .map(DuplicateOf::Service);
        }
        // A title match is unique from both sides: another row of this
        // source naming the same row makes it ambiguous (title merging on).
        let others = || {
            self.peers
                .iter()
                .filter(|p| TITLE_MERGE_ENABLED && p.source_id != source_id)
        };
        let jurisdiction = welfare_jurisdiction(source_name, payload, norm)?;
        if let Some(entry) = self.youth.as_deref().and_then(|cache| {
            find_youth_center_duplicate(&norm.title, &jurisdiction, &norm.regions, cache)
        }) {
            let shared = others().any(|p| {
                youth_center_title_match(&p.title_key, &p.jurisdiction, &p.regions, entry)
            });
            if !shared {
                return Some(DuplicateOf::YouthCenter(entry));
            }
        }
        let gov = self.gov.as_deref()?;
        let entry = find_gov_benefits_duplicate(&norm.title, &jurisdiction, &norm.regions, gov)
            .or_else(|| {
                (source_name == "national_welfare")
                    .then(|| find_agency_duplicate(&norm.title, payload, &norm.regions, gov))?
            })?;
        let shared = others().any(|p| {
            gov_benefits_title_match(
                &p.title_key,
                &p.title_note,
                &p.jurisdiction,
                &p.regions,
                entry,
            )
        });
        (!shared).then_some(DuplicateOf::GovBenefits(entry))
    }
}

/// [`load_dedup_caches_for_batch`] with no records of the run (tests that
/// sync one record at a time).
#[cfg(test)]
async fn load_dedup_caches(pool: &PgPool, source_name: &str) -> DedupCaches {
    load_dedup_caches_for_batch(pool, source_name, &[]).await
}

/// [`load_dedup_caches`] for a fetch of `batch`: an 온통청년 run counts the
/// bundled 서비스IDs with its records in place of their counted stored rows
/// ([`load_bundled_service_ids`]).
async fn load_dedup_caches_for_batch(
    pool: &PgPool,
    source_name: &str,
    batch: &[RawRecord],
) -> DedupCaches {
    let mut caches = DedupCaches::default();
    if source_name == "national_welfare" {
        caches.youth = load_youth_center_cache(pool)
            .await
            .inspect_err(|e| {
                warn!(source = source_name, error = %e, "failed to load youth_center dedup cache, continuing without dedup");
            })
            .ok();
    }
    if matches!(source_name, "national_welfare" | "local_welfare") {
        caches.gov = load_gov_benefits_cache(pool)
            .await
            .inspect_err(|e| {
                warn!(source = source_name, error = %e, "failed to load gov_benefits dedup cache, continuing without dedup");
            })
            .ok();
    }
    if matches!(source_name, "national_welfare" | "local_welfare") {
        let roots: std::result::Result<Vec<(Uuid, Uuid)>, sqlx::Error> = sqlx::query_as(
            "SELECT p.id, program_duplicate_root(p.id) FROM programs p \
             WHERE p.source_type IN ('youth_center', 'gov_benefits') \
               AND NOT p.is_active AND p.retirement_reason = 'duplicate'",
        )
        .fetch_all(pool)
        .await;
        match roots {
            Ok(rows) => caches.roots = rows.into_iter().filter(|(a, b)| a != b).collect(),
            Err(e) => {
                warn!(source = source_name, error = %e, "failed to load duplicate roots, continuing without dedup");
                caches.youth = None;
                caches.gov = None;
            }
        }
        if TITLE_MERGE_ENABLED {
            caches.set_peers(source_name, load_welfare_peers(pool, source_name).await);
        }
    }
    if matches!(source_name, "youth_center" | "gov_benefits") {
        caches.services = load_service_cache(pool, source_name, batch)
            .await
            .inspect_err(|e| {
                warn!(source = source_name, error = %e, "failed to load the 온통청년/보조금24 dedup cache, continuing without dedup");
            })
            .ok();
    }
    caches.recheck = caches.complete(source_name);
    caches
}

/// Title-based merging (owner decision, 2026-12-09: off for this release).
/// Off: an 온통청년 ↔ 보조금24 pair groups only when the 온통청년
/// application link names the 보조금24 서비스ID ([`ServiceMatch::Identity`]);
/// a reference link citing it ([`ServiceMatch::Cited`]) groups nothing and
/// moves no user data; a 복지로 copy is retired by title as before this branch, its
/// users' data stays where it is, and the two-sided title rule is not
/// applied. The title path, tested, is kept on branch wip/reco-title-peers
/// for turning back on.
pub(crate) const TITLE_MERGE_ENABLED: bool = false;

/// 온통청년 ↔ 보조금24 merging (owner decision, 2026-12-10: off for this
/// release). Off: [`DedupCaches::find_duplicate`] finds no pair for either
/// source, so no row is retired as a service-pair duplicate, no user data
/// moves ([`crate::canonical::merge_user_data`]) and the closed-winner
/// hand-back ([`restore_following_users`]) moves nothing. No row was ever
/// retired that way in production (the code was never deployed), so
/// nothing needs restoring. 복지로 copies are retired as on main, without
/// moving user data ([`TITLE_MERGE_ENABLED`]).
pub(crate) const SERVICE_PAIR_MERGE_ENABLED: bool = false;

// ── Cross-source duplicate detection (온통청년 ↔ 보조금24) ───────────────────
//
// 온통청년 (youth_center) lists many national and local youth services that
// 보조금24 (gov_benefits) also lists. The pair is checked from both sources'
// runs, and `canonical::preferred` decides which copy stays. Two rows are one
// service when they resolve to the same residence regions (neither unknown)
// and either
//   (a) the 온통청년 record links to the 보조금24 detail page of the service
//       (`gov.kr/…/rcvfvrSvc/dtlEx/{서비스ID}` or `?svcId={서비스ID}`), the
//       보조금24 row's source_id, preferred over (b): as its application link
//       (aplyUrlAddr) that is the identity; as a reference link
//       (refUrlAddr1/2) only with a jurisdiction prefix or the same title
//       key as well, since a policy may cite an unrelated 보조금24 page; or
//   (b) the titles are identical after [`cross_source_title_key`] and one
//       jurisdiction names the other as a prefix ("보건복지부" and
//       "보건복지부청년정책과"; the 온통청년 주관기관 or 등록 상위기관 against
//       보조금24's 소관기관명), within one exact scope: nationwide, or the
//       same 시·군·구 list (`region_districts`, collected on both).
// A record linking two services, or a 서비스ID linked by two 온통청년 rows, is
// a bundle, not a copy: (a) ignores it. Two rows matching one record is
// ambiguous and merges nothing; a title match (b) must also be unique from the
// other side: when a second row of the record's own source matches the same
// row, none of them merges (two 온통청년 rows of one name and scope against
// one 보조금24 row stay apart). Same-named 시·군·구 programmes stay apart: their
// districts differ. The losing row is retired, never deleted. User data
// follows the row that stays listed: it moves to the winner, and back to the
// returning row when the winner leaves the listing (`restore_following_users`);
// if the pair only breaks, it stays on the winner.

/// The other source's rows, and the 서비스IDs that are bundles.
pub(crate) struct ServiceCache {
    rows: Vec<ServiceEntry>,
    /// The record's own source's rows ([`peer_sql`]): a title match another
    /// of them also has is ambiguous.
    peers: Vec<ServiceEntry>,
    /// 서비스IDs linked by two or more 온통청년 rows: no row's identity.
    bundled: HashSet<String>,
}

/// One row of the pair, from the stored row or the record being synced.
pub(crate) struct ServiceEntry {
    id: Uuid,
    /// The row's (or record's) source_id within its own source.
    source_id: String,
    /// 보조금24 서비스IDs that are the row's identity: its own source_id, or
    /// the one an 온통청년 record names as its application link.
    service_ids: Vec<String>,
    /// The 서비스ID an 온통청년 record only cites (refUrlAddr1/2): a match
    /// needs a jurisdiction prefix or the same title key as well.
    ref_ids: Vec<String>,
    title_key: String,
    /// [`compact`] jurisdiction names.
    jurisdictions: Vec<String>,
    /// Resolved residence regions, sorted.
    regions: Vec<String>,
    /// 시·군·구 codes, sorted (`programs.region_districts`; `None` = not
    /// collected).
    districts: Option<Vec<String>>,
    /// `ingestion_items.status` of a record this row keeps out.
    item_status: &'static str,
}

/// Every 서비스ID an 온통청년 payload links to.
fn all_linked_service_ids(payload: &serde_json::Value) -> BTreeSet<String> {
    ["aplyUrlAddr", "refUrlAddr1", "refUrlAddr2"]
        .into_iter()
        .filter_map(|k| payload[k].as_str())
        .filter_map(gov24_service_id)
        .collect()
}

/// The one 서비스ID an 온통청년 payload may be a copy of: it links exactly
/// one service, and no other 온통청년 row links that one (`bundled`).
/// Returned as (identity, cited): the identity when aplyUrlAddr names it,
/// otherwise cited by a reference link only.
fn linked_service_ids(
    payload: &serde_json::Value,
    bundled: &HashSet<String>,
) -> (Vec<String>, Vec<String>) {
    let ids = all_linked_service_ids(payload);
    // Links to two services: a bundle, not one copy of either.
    let id = match ids.into_iter().collect::<Vec<_>>().as_slice() {
        [id] if !bundled.contains(id) => id.clone(),
        _ => return (Vec::new(), Vec::new()),
    };
    let applies = payload["aplyUrlAddr"]
        .as_str()
        .and_then(gov24_service_id)
        .is_some_and(|apply| apply == id);
    if applies {
        (vec![id], Vec::new())
    } else {
        (Vec::new(), vec![id])
    }
}

/// 서비스IDs linked by two or more 온통청년 rows still in the catalogue
/// (anything but `source_removed`). Both sources' runs read it from the
/// same rows, so they agree on which links are identities. `youth_batch`:
/// the records of an 온통청년 fetch. A record stands in for its stored row
/// only when that row is counted already (the last record of a source_id
/// wins), so a link a listed row gains in this run bundles before any record
/// of the run is matched (review M1). A `source_removed` row, or a record
/// with no row yet, counts from the next run, once stored: this run may not
/// reopen or store it, and the 보조금24 run counts what is stored.
async fn load_bundled_service_ids(
    pool: &PgPool,
    youth_batch: &[RawRecord],
) -> Result<HashSet<String>> {
    let rows: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT COALESCE(source_id, id::text), \
                jsonb_build_object('aplyUrlAddr', raw_payload->'aplyUrlAddr', \
                'refUrlAddr1', raw_payload->'refUrlAddr1', 'refUrlAddr2', raw_payload->'refUrlAddr2') \
         FROM programs WHERE source_type = 'youth_center' \
           AND retirement_reason IS DISTINCT FROM 'source_removed'",
    )
    .fetch_all(pool)
    .await?;
    let mut links: HashMap<String, BTreeSet<String>> = rows
        .iter()
        .map(|(source_id, payload)| (source_id.clone(), all_linked_service_ids(payload)))
        .collect();
    for record in youth_batch {
        if let Some(counted) = links.get_mut(&record.source_id) {
            *counted = all_linked_service_ids(&record.payload);
        }
    }
    let mut seen = HashSet::new();
    let mut bundled = HashSet::new();
    for id in links.into_values().flatten() {
        if !seen.insert(id.clone()) {
            bundled.insert(id);
        }
    }
    Ok(bundled)
}

fn jurisdictions_of<'a>(names: impl IntoIterator<Item = Option<&'a str>>) -> Vec<String> {
    names
        .into_iter()
        .flatten()
        .map(compact)
        .filter(|n| n.chars().count() >= 2)
        .collect()
}

impl ServiceEntry {
    /// The record being synced (its row id is not needed to match).
    fn of_record(
        source_name: &str,
        source_id: &str,
        payload: &serde_json::Value,
        norm: &NormalizedProgram,
        bundled: &HashSet<String>,
    ) -> Option<Self> {
        // The same scope filter the other side applies to this row.
        let scoped = gov_cache_entry(
            Uuid::nil(),
            &norm.title,
            None,
            Some(norm.regions.clone()),
            norm.applicant_types.clone(),
        )?;
        let ((service_ids, ref_ids), jurisdictions) = match source_name {
            "youth_center" => (
                linked_service_ids(payload, bundled),
                jurisdictions_of([
                    norm.provider_name.as_deref(),
                    payload["rgtrHghrkInstCdNm"].as_str(),
                ]),
            ),
            "gov_benefits" => (
                (vec![norm_source_id(payload)?], Vec::new()),
                jurisdictions_of([norm.provider_name.as_deref()]),
            ),
            _ => return None,
        };
        Some(Self {
            id: Uuid::nil(),
            source_id: source_id.to_owned(),
            service_ids,
            ref_ids,
            title_key: scoped.title_key,
            jurisdictions,
            regions: scoped.regions,
            districts: sorted_districts(norm.region_districts.clone()),
            item_status: "",
        })
    }

    fn same_service(&self, other: &Self) -> Option<ServiceMatch> {
        let unknown = |r: &[String]| r.iter().any(|r| r == crate::regions::UNKNOWN);
        if self.regions != other.regions || unknown(&self.regions) {
            return None;
        }
        let identity =
            |a: &Self, b: &Self| a.service_ids.iter().any(|id| b.service_ids.contains(id));
        let cites = |a: &Self, b: &Self| a.ref_ids.iter().any(|id| b.service_ids.contains(id));
        if identity(self, other) {
            return Some(ServiceMatch::Identity);
        }
        let prefix = self.jurisdictions.iter().any(|a| {
            other
                .jurisdictions
                .iter()
                .any(|b| a.starts_with(b.as_str()) || b.starts_with(a.as_str()))
        });
        let same_title = self.title_key.chars().count() >= 3 && self.title_key == other.title_key;
        // A cited page is the service only when the names agree as well.
        if (cites(self, other) || cites(other, self)) && (prefix || same_title) {
            return Some(ServiceMatch::Cited);
        }
        // A title names a service only within one exact scope: the same
        // 시·군·구 list, or nationwide. A 도 programme and a 시 programme of the
        // same name and 도 differ in their districts.
        let same_scope = self.regions.is_empty()
            || (self.districts.is_some() && self.districts == other.districts);
        (same_title && prefix && same_scope).then_some(ServiceMatch::Title)
    }
}

/// How an 온통청년 row and a 보조금24 row were found to be one service
/// ([`ServiceEntry::same_service`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceMatch {
    /// The 온통청년 application link (aplyUrlAddr) names the 서비스ID.
    Identity,
    /// A reference link (refUrlAddr1/2) cites the 서비스ID, and the
    /// jurisdictions or title keys agree.
    Cited,
    /// The same title key, jurisdiction prefix and scope, no link.
    Title,
}

impl ServiceMatch {
    /// Whether this match may retire a row and move its users' data: only
    /// the application-link identity while title merging is off.
    fn merges(self) -> bool {
        self == Self::Identity || TITLE_MERGE_ENABLED
    }
}

fn sorted_districts(districts: Option<Vec<String>>) -> Option<Vec<String>> {
    districts.map(|mut d| {
        d.sort();
        d.dedup();
        d
    })
}

/// 보조금24's 서비스ID of a payload.
fn norm_source_id(payload: &serde_json::Value) -> Option<String> {
    payload["서비스ID"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

/// The one row `own` duplicates: a 서비스ID match first, then a title and
/// jurisdiction match; two candidates at the same level merge nothing, and
/// a title match that another of `peers` (the record's own source) also has
/// merges nothing.
fn find_service_duplicate<'a>(
    own: &ServiceEntry,
    cache: &'a [ServiceEntry],
    peers: &[ServiceEntry],
) -> Option<&'a ServiceEntry> {
    let mut by_id = Vec::new();
    let mut by_title = Vec::new();
    for entry in cache {
        match own.same_service(entry) {
            Some(ServiceMatch::Identity | ServiceMatch::Cited) => by_id.push(entry),
            Some(ServiceMatch::Title) => by_title.push(entry),
            None => {}
        }
    }
    let one = |found: Vec<&'a ServiceEntry>| (found.len() == 1).then(|| found[0]);
    if !by_id.is_empty() {
        return one(by_id);
    }
    let found = one(by_title)?;
    let shared = peers
        .iter()
        .any(|peer| peer.source_id != own.source_id && peer.same_service(found).is_some());
    (!shared).then_some(found)
}

/// The other source's rows a record of `source_name` may duplicate: the
/// visible ones, and those this source itself retired as duplicates of its
/// own rows (so a record that kept its row keeps finding the copy it
/// retired and settles the pair again). `peers`: the record's own source
/// ([`peer_sql`]: visible, or retired as a duplicate by any run).
async fn load_service_cache(
    pool: &PgPool,
    source_name: &str,
    batch: &[RawRecord],
) -> Result<ServiceCache> {
    let youth_batch = if source_name == "youth_center" {
        batch
    } else {
        &[]
    };
    let bundled = load_bundled_service_ids(pool, youth_batch).await?;
    let other = if source_name == "youth_center" {
        "gov_benefits"
    } else {
        "youth_center"
    };
    let rows = load_service_rows(pool, other, Some(source_name), &bundled).await?;
    let peers = load_service_rows(pool, source_name, None, &bundled).await?;
    Ok(ServiceCache {
        rows,
        peers,
        bundled,
    })
}

/// The columns a [`ServiceEntry`] is read from (alias `p`).
const SERVICE_ROW_SQL: &str =
    "SELECT p.id, p.source_type, p.source_id, p.title, p.provider_name, p.regions, \
            p.region_districts, p.applicant_types, \
            jsonb_build_object('aplyUrlAddr', p.raw_payload->'aplyUrlAddr', \
                'refUrlAddr1', p.raw_payload->'refUrlAddr1', \
                'refUrlAddr2', p.raw_payload->'refUrlAddr2', \
                'rgtrHghrkInstCdNm', p.raw_payload->'rgtrHghrkInstCdNm') \
     FROM programs p";

type ServiceRow = (
    Uuid,
    String,
    String,
    String,
    Option<String>,
    Option<Vec<String>>,
    Option<Vec<String>>,
    Option<Vec<String>>,
    serde_json::Value,
);

/// [`ServiceEntry`] rows of `source`: candidates (`by` = the run's source:
/// visible, or retired by that run as duplicates), or the record's own
/// source's peers (`by` = None, [`peer_sql`]).
async fn load_service_rows(
    pool: &PgPool,
    source: &str,
    by: Option<&str>,
    bundled: &HashSet<String>,
) -> Result<Vec<ServiceEntry>> {
    let filter = match by {
        Some(_) => duplicate_candidate_sql("p"),
        None => peer_sql("p"),
    };
    let sql = format!(
        "{SERVICE_ROW_SQL} WHERE p.source_type = $1 AND p.source_id IS NOT NULL AND {filter}"
    );
    let mut query = sqlx::query_as::<_, ServiceRow>(&sql).bind(source);
    if let Some(by) = by {
        query = query.bind(by);
    }
    Ok(query
        .fetch_all(pool)
        .await?
        .into_iter()
        .filter_map(|row| service_entry(row, bundled))
        .collect())
}

/// One stored row as a [`ServiceEntry`], whatever its visibility; `None`
/// when it is no 온통청년/보조금24 row a copy could be matched against.
async fn load_service_entry(
    conn: &mut sqlx::PgConnection,
    id: Uuid,
    bundled: &HashSet<String>,
) -> Result<Option<ServiceEntry>> {
    let row: Option<ServiceRow> = sqlx::query_as(&format!(
        "{SERVICE_ROW_SQL} WHERE p.id = $1 AND p.source_id IS NOT NULL"
    ))
    .bind(id)
    .fetch_optional(conn)
    .await?;
    Ok(row.and_then(|row| service_entry(row, bundled)))
}

fn service_entry(row: ServiceRow, bundled: &HashSet<String>) -> Option<ServiceEntry> {
    let (id, source, source_id, title, provider, regions, districts, applicants, links) = row;
    // A row hidden by scope or not for individuals takes no copy down.
    let gov = gov_cache_entry(id, &title, provider.clone(), regions, applicants)?;
    let ((service_ids, ref_ids), jurisdictions, item_status) = match source.as_str() {
        "gov_benefits" => (
            (vec![source_id.trim().to_owned()], Vec::new()),
            jurisdictions_of([provider.as_deref()]),
            "duplicate_of_gov_benefits",
        ),
        "youth_center" => (
            linked_service_ids(&links, bundled),
            jurisdictions_of([provider.as_deref(), links["rgtrHghrkInstCdNm"].as_str()]),
            "duplicate_of_youth_center",
        ),
        _ => return None,
    };
    Some(ServiceEntry {
        id,
        source_id,
        service_ids,
        ref_ids,
        title_key: gov.title_key,
        jurisdictions,
        regions: gov.regions,
        districts: sorted_districts(districts),
        item_status,
    })
}

/// The 온통청년 and 보조금24 rows a welfare record may be retired behind
/// (alias `p`): visible ones, and retired duplicates whose chain ends at a
/// visible row (`catalogue_programs`: a copy behind a row its text closed
/// must not come back as open; a 복지로 copy of an 온통청년 row that is itself
/// a copy of a 보조금24 row goes behind the 보조금24 row; see `DedupCaches::root`).
const WELFARE_TARGET_SQL: &str = "(p.id IN (SELECT id FROM catalogue_programs) \
     OR (NOT p.is_active AND p.retirement_reason = 'duplicate' \
         AND program_duplicate_root(p.id) IN (SELECT id FROM catalogue_programs)))";

/// A row of the record's own source that makes a title match ambiguous
/// (alias `alias`): visible, or retired as a duplicate by any run (with or
/// without `duplicate_by`) while otherwise open. The same condition as
/// `canonical::load_facts` visibility and the dry-run SQL's `rows`.
fn peer_sql(alias: &str) -> String {
    format!(
        "(({a}.is_active OR {a}.retirement_reason = 'duplicate') \
          AND {a}.program_status NOT IN ('closed', 'review_required') \
          AND {unexpired})",
        a = alias,
        unexpired = mazimi_core::intake::unexpired_sql(alias, "now()")
    )
}

/// The rows of a source a record may be matched against (alias `alias`):
/// visible ones (`catalogue_programs`), and rows the source `$2` retired as
/// duplicates of its own records while they are otherwise open, so the
/// record keeps seeing the copy it keeps out.
fn duplicate_candidate_sql(alias: &str) -> String {
    format!(
        "({a}.id IN (SELECT id FROM catalogue_programs) \
          OR ({a}.retirement_reason = 'duplicate' \
              AND {a}.normalized_payload->>'duplicate_by' = $2 \
              AND {a}.program_status NOT IN ('closed', 'review_required') \
              AND {unexpired}))",
        a = alias,
        unexpired = mazimi_core::intake::unexpired_sql(alias, "now()")
    )
}

/// The 보조금24 서비스ID a link names: `…/rcvfvrSvc/dtlEx/{id}` or a
/// `svcId={id}` query, on gov.kr or one of its subdomains over http(s).
fn gov24_service_id(link: &str) -> Option<String> {
    let url = reqwest::Url::parse(link.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if host != "gov.kr" && !host.ends_with(".gov.kr") {
        return None;
    }
    let valid = |id: &str| {
        (6..=40).contains(&id.len()) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    let mut segments = url.path_segments()?;
    if segments.any(|s| s.eq_ignore_ascii_case("dtlEx")) {
        if let Some(id) = segments.next().filter(|id| valid(id)) {
            return Some(id.to_owned());
        }
    }
    url.query_pairs()
        .find(|(k, _)| k.eq_ignore_ascii_case("svcId"))
        .map(|(_, v)| v.trim().to_owned())
        .filter(|id| valid(id))
}

// ── Cross-source duplicate detection (welfare ↔ gov_benefits) ───────────────
//
// 복지로 (national_welfare, local_welfare) and 보조금24 (gov_benefits) list
// many of the same services. Fuzzy title matching is not safe here: generic
// names ("청년 이사비 지원사업") are registered by many 시·군·구. A pair is a
// duplicate only when (a) the titles are identical after removing years,
// brackets, spacing and a trailing 사업/안내/서비스/제도, (b) the jurisdiction is
// the same — the ministry name for national_welfare, "시도 시군구" for
// local_welfare, against 보조금24's 소관기관명 — and (c) the 보조금24 row is
// visible to users (`current_programs`: active, not closed or under review,
// not expired) with the same resolved residence regions. Two 보조금24 rows for
// one record, or two rows of the record's source for one 보조금24 row, match
// nothing. The 보조금24 copy wins because it carries supportConditions.

#[derive(Clone)]
struct GovCacheEntry {
    id: Uuid,
    title_key: String,
    /// [`title_note`] of the title.
    title_note: String,
    /// The title with its notes, spacing aside.
    title: String,
    provider: String,
    regions: Vec<String>,
    /// [`phone_numbers`] of its 전화문의.
    phones: Vec<String>,
}

impl GovCacheEntry {
    fn new(id: Uuid, title: &str, provider: &str, mut regions: Vec<String>) -> Self {
        regions.sort();
        Self {
            id,
            title_key: cross_source_title_key(title),
            title_note: title_note(title),
            title: compact(title),
            provider: compact(provider),
            regions,
            phones: Vec::new(),
        }
    }
}

/// The 보조금24 rows a 복지로 copy may be retired behind. One whose area is
/// left to check is none: the copy may state the whole country plainly. Nor
/// is one for school pupils whose minimum age is above theirs (현장실습
/// 지원금: 고등학교 3학년, from 19): behind it the pupils would lose the only
/// row they can see.
async fn load_gov_benefits_cache(pool: &PgPool) -> Result<Vec<GovCacheEntry>> {
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        Uuid,
        String,
        Option<String>,
        Option<Vec<String>>,
        Option<Vec<String>>,
        Option<String>,
    )> = sqlx::query_as(&format!(
        "SELECT p.id, p.title, p.provider_name, p.regions, p.applicant_types, \
                p.raw_payload->>'전화문의' FROM programs p \
         WHERE p.source_type = $1 AND {} \
           AND p.normalized_payload->>'scope_note' IS DISTINCT FROM '{}' \
           AND (COALESCE(p.min_age, 0) <= 18 OR NOT COALESCE(p.target_groups, '{{}}') && \
                ARRAY['elementary_student', 'middle_school_student', 'high_school_student'])",
        WELFARE_TARGET_SQL,
        crate::regions::NOTE_NATIONAL_AREA_CONDITION
    ))
    .bind("gov_benefits")
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, title, provider, regions, applicants, phones)| {
            let mut entry = gov_cache_entry(id, &title, provider, regions, applicants)?;
            entry.phones = phone_numbers(phones.as_deref().unwrap_or(""));
            Some(entry)
        })
        .collect())
}

/// A 보조금24 row that is hidden (scope unknown) or not for individuals must
/// not take the welfare copy down with it.
fn gov_cache_entry(
    id: Uuid,
    title: &str,
    provider: Option<String>,
    regions: Option<Vec<String>>,
    applicants: Option<Vec<String>>,
) -> Option<GovCacheEntry> {
    let regions = regions.unwrap_or_default();
    let personal =
        applicants.is_none_or(|a| a.iter().any(|t| t == "individual" || t == "household"));
    if !personal || regions.iter().any(|r| r == crate::regions::UNKNOWN) {
        return None;
    }
    Some(GovCacheEntry::new(
        id,
        title,
        provider.as_deref().unwrap_or(""),
        regions,
    ))
}

/// What a title says in brackets, spacing and punctuation aside. The key
/// drops it, but it can be all that tells two services apart: "의료급여
/// (요양비)" and "의료급여(의료급여)", or a city's 연료비 and 안경구입비.
fn title_note(title: &str) -> String {
    let mut depth = 0;
    title
        .chars()
        .filter(|c| {
            match c {
                '(' => depth += 1,
                ')' => depth = (depth - 1).max(0),
                _ => return depth > 0 && c.is_alphanumeric(),
            }
            false
        })
        .collect()
}

/// Two notes that can belong to one service: one says no more than the other.
fn notes_agree(a: &str, b: &str) -> bool {
    a.contains(b) || b.contains(a)
}

/// The phone numbers in a contact line, digits only ("서민금융콜센터/1397").
fn phone_numbers(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '-'))
        .map(|run| run.chars().filter(char::is_ascii_digit).collect::<String>())
        .filter(|digits| (3..=11).contains(&digits.len()))
        .collect()
}

fn compact(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Title identity across sources: [`normalize_title_for_dedup`] plus one
/// trailing generic word ("청년월세 지원사업" = "청년월세 지원").
fn cross_source_title_key(title: &str) -> String {
    let mut key = normalize_title_for_dedup(title);
    for suffix in ["사업", "안내", "서비스", "제도"] {
        if let Some(stripped) = key.strip_suffix(suffix) {
            if stripped.chars().count() >= 3 {
                key = stripped.to_string();
                break;
            }
        }
    }
    key
}

/// The jurisdiction a welfare record names, in 보조금24 소관기관명 form.
fn welfare_jurisdiction(
    source_name: &str,
    payload: &serde_json::Value,
    norm: &NormalizedProgram,
) -> Option<String> {
    match source_name {
        "national_welfare" => norm.provider_name.as_deref().map(compact),
        // An education office is a jurisdiction of its own (소관기관명
        // "울산광역시교육청"), not a department of the 시·도.
        "local_welfare" if education_office(norm.provider_name.as_deref()).is_some() => {
            education_office(norm.provider_name.as_deref())
        }
        "local_welfare" => {
            let sido = payload["ctpvNm"].as_str()?.trim();
            let district = payload["sggNm"].as_str().unwrap_or("").trim();
            Some(compact(&format!("{sido}{district}")))
        }
        _ => None,
    }
    .filter(|j| !j.is_empty())
}

/// "울산광역시교육청" of "울산광역시교육청 행정국 재정복지과".
fn education_office(provider: Option<&str>) -> Option<String> {
    provider?
        .split_whitespace()
        .next()
        .filter(|office| office.ends_with("교육청"))
        .map(str::to_owned)
}

/// The 보조금24 row of the agency that runs a ministry's programme: 복지로
/// names the ministry (금융위원회), 보조금24 the agency (서민금융진흥원).
/// Nothing in either record says one belongs to the other, so both the
/// whole title, notes included, and the phone line for enquiries must be the
/// same, and no other row may have that title.
fn find_agency_duplicate<'a>(
    title: &str,
    payload: &serde_json::Value,
    regions: &[String],
    cache: &'a [GovCacheEntry],
) -> Option<&'a GovCacheEntry> {
    let phones = phone_numbers(payload["rprsCtadr"].as_str()?);
    let title = compact(title);
    let mut same = cache
        .iter()
        .filter(|e| e.title == title && e.regions == regions);
    let entry = same.next()?;
    (same.next().is_none() && entry.phones.iter().any(|p| phones.contains(p))).then_some(entry)
}

fn find_gov_benefits_duplicate<'a>(
    title: &str,
    jurisdiction: &str,
    regions: &[String],
    cache: &'a [GovCacheEntry],
) -> Option<&'a GovCacheEntry> {
    let key = cross_source_title_key(title);
    if key.chars().count() < 3 || regions.iter().any(|r| r == crate::regions::UNKNOWN) {
        return None;
    }
    let note = title_note(title);
    let matches: Vec<&GovCacheEntry> = cache
        .iter()
        .filter(|e| gov_benefits_title_match(&key, &note, jurisdiction, regions, e))
        .collect();
    let exact: Vec<&GovCacheEntry> = matches
        .iter()
        .copied()
        .filter(|e| e.title_note == note)
        .collect();
    // Two 보조금24 rows for one welfare record: ambiguous, keep everything.
    match (exact.as_slice(), matches.as_slice()) {
        ([one], _) | ([], [one]) => Some(one),
        _ => None,
    }
}

/// Whether a welfare row (title key and note, jurisdiction, regions) names
/// `entry`: the same key, jurisdiction and resolved regions, none unknown,
/// and notes that agree.
fn gov_benefits_title_match(
    key: &str,
    note: &str,
    jurisdiction: &str,
    regions: &[String],
    entry: &GovCacheEntry,
) -> bool {
    if key.chars().count() < 3 || regions.iter().any(|r| r == crate::regions::UNKNOWN) {
        return false;
    }
    let mut regions = regions.to_vec();
    regions.sort();
    entry.title_key == key
        && notes_agree(&entry.title_note, note)
        && entry.provider == jurisdiction
        && entry.regions == regions
}

/// A stored row of the welfare source being synced, read the way its record
/// is matched: a title match it shares with the record is ambiguous.
pub(crate) struct WelfarePeer {
    source_id: String,
    title_key: String,
    title_note: String,
    /// [`welfare_jurisdiction`] of the stored row.
    jurisdiction: String,
    regions: Vec<String>,
}

/// The source's own rows a duplicate check compares against ([`peer_sql`]:
/// visible, or retired as a duplicate by any run, including rows retired
/// before `duplicate_by` was written).
async fn load_welfare_peers(pool: &PgPool, source_name: &str) -> Result<Vec<WelfarePeer>> {
    #[allow(clippy::type_complexity)]
    let rows: Vec<(
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<Vec<String>>,
    )> = sqlx::query_as(&format!(
        "SELECT p.source_id, p.title, p.provider_name, p.raw_payload->>'ctpvNm', \
                p.raw_payload->>'sggNm', p.regions \
         FROM programs p WHERE p.source_type = $1 AND p.source_id IS NOT NULL AND {}",
        peer_sql("p")
    ))
    .bind(source_name)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(source_id, title, provider, sido, district, regions)| {
            let jurisdiction = match source_name {
                "national_welfare" => compact(provider.as_deref().unwrap_or("")),
                _ => education_office(provider.as_deref()).unwrap_or_else(|| {
                    compact(&format!(
                        "{}{}",
                        sido.as_deref().unwrap_or("").trim(),
                        district.as_deref().unwrap_or("").trim()
                    ))
                }),
            };
            (!jurisdiction.is_empty()).then(|| WelfarePeer {
                source_id,
                title_key: cross_source_title_key(&title),
                title_note: title_note(&title),
                jurisdiction,
                regions: regions.unwrap_or_default(),
            })
        })
        .collect())
}

// ── Source-code rules ──────────────────────────────────────────────────────

/// `eligibility_rules.created_by` of a version written by [`sync_source_rule`].
pub(crate) const SOURCE_RULE_AUTHOR: &str = mazimi_core::rule_engine::SOURCE_RULE_AUTHOR;

/// Owned [`mazimi_core::rule_engine::top_level_conditions`].
fn rule_children(tree: Option<&serde_json::Value>) -> Vec<serde_json::Value> {
    mazimi_core::rule_engine::top_level_conditions(tree)
        .into_iter()
        .cloned()
        .collect()
}

/// Make the program's latest rule carry exactly `desired` as its source-code
/// conditions, in both `hard_filter_json` and `rule_json`, keeping every other
/// condition (seeds, reviewed or AI-applied) as it is. Writes a new version
/// only when something changes; when nothing but this function's own
/// conditions would remain, its own versions are removed instead, restoring
/// the version below them.
async fn sync_source_rule(
    pool: &PgPool,
    program_id: Uuid,
    desired: &[serde_json::Value],
) -> Result<()> {
    let mut tx = pool.begin().await?;
    // Serializes with an AI or admin apply, which locks the program row.
    sqlx::query("SELECT 1 FROM programs WHERE id = $1 FOR UPDATE")
        .bind(program_id)
        .execute(&mut *tx)
        .await?;
    #[allow(clippy::type_complexity)]
    let latest: Option<(
        serde_json::Value,
        Option<serde_json::Value>,
        Option<serde_json::Value>,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT rule_json, hard_filter_json, explain_json, created_by FROM eligibility_rules \
         WHERE program_id = $1 ORDER BY version DESC LIMIT 1",
    )
    .bind(program_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((rule_json, hard_json, explain_json, created_by)) = latest else {
        if !desired.is_empty() {
            insert_source_rule(
                &mut tx,
                program_id,
                desired.to_vec(),
                desired.to_vec(),
                None,
            )
            .await?;
        }
        tx.commit().await?;
        return Ok(());
    };
    let soft = rule_children(Some(&rule_json));
    let hard = rule_children(hard_json.as_ref());
    let ours = |children: &[serde_json::Value]| -> Vec<serde_json::Value> {
        children
            .iter()
            .filter(|c| mazimi_core::rule_engine::is_source_condition(c))
            .cloned()
            .collect()
    };
    if ours(&soft) == desired && ours(&hard) == desired {
        tx.commit().await?;
        return Ok(());
    }
    let keep = |children: Vec<serde_json::Value>| -> Vec<serde_json::Value> {
        children
            .into_iter()
            .filter(|c| !mazimi_core::rule_engine::is_source_condition(c))
            .chain(desired.iter().cloned())
            .collect()
    };
    let (soft, hard) = (keep(soft), keep(hard));
    if soft.is_empty() && hard.is_empty() {
        if created_by.as_deref() == Some(SOURCE_RULE_AUTHOR) {
            sqlx::query(
                "DELETE FROM eligibility_rules WHERE program_id = $1 AND created_by = $2 \
                   AND version > COALESCE((SELECT max(version) FROM eligibility_rules \
                       WHERE program_id = $1 AND created_by IS DISTINCT FROM $2), 0)",
            )
            .bind(program_id)
            .bind(SOURCE_RULE_AUTHOR)
            .execute(&mut *tx)
            .await?;
        } else {
            warn!(%program_id, "source-code conditions withdrawn but another author's rule holds only them; left for review");
        }
        tx.commit().await?;
        return Ok(());
    }
    insert_source_rule(&mut tx, program_id, soft, hard, explain_json).await?;
    tx.commit().await?;
    Ok(())
}

async fn insert_source_rule(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    program_id: Uuid,
    soft: Vec<serde_json::Value>,
    hard: Vec<serde_json::Value>,
    explain_json: Option<serde_json::Value>,
) -> Result<()> {
    let hard_tree = (!hard.is_empty()).then(|| serde_json::json!({ "all": hard }));
    let soft_tree = if soft.is_empty() {
        hard_tree
            .clone()
            .unwrap_or_else(|| serde_json::json!({ "all": [] }))
    } else {
        serde_json::json!({ "all": soft })
    };
    for tree in [Some(&soft_tree), hard_tree.as_ref()].into_iter().flatten() {
        mazimi_core::rule_engine::parse_rule_json(tree)
            .map_err(|e| anyhow::anyhow!("compiled source rule is invalid: {e}"))?;
    }
    sqlx::query(
        "INSERT INTO eligibility_rules ( \
             program_id, rule_json, hard_filter_json, explain_json, version, \
             created_by, compiled_at, created_at, updated_at \
         ) VALUES ($1, $2, $3, $4, \
             (SELECT COALESCE(max(version), 0) + 1 FROM eligibility_rules WHERE program_id = $1), \
             $5, now(), now(), now())",
    )
    .bind(program_id)
    .bind(&soft_tree)
    .bind(&hard_tree)
    .bind(&explain_json)
    .bind(SOURCE_RULE_AUTHOR)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod cross_source_tests {
    use super::*;
    use serde_json::json;

    fn gov(title: &str, provider: &str, regions: &[&str]) -> GovCacheEntry {
        GovCacheEntry::new(
            Uuid::new_v4(),
            title,
            provider,
            regions.iter().map(|r| r.to_string()).collect(),
        )
    }

    #[test]
    fn a_gov24_link_names_its_service_id() {
        for (link, id) in [
            ("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/305000000174", Some("305000000174")),
            ("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/WII000001131?Mcode=11166", Some("WII000001131")),
            (" http://gov.kr/portal/rcvfvrSvc/dtlEx/000000465790/ ", Some("000000465790")),
            ("https://plus.gov.kr/portal/benefitV2/benefitTotalSrvcList/benefitSrvcDtl/?svcSeq=2147905&svcId=319000000167", Some("319000000167")),
            // Not a service page, or not gov.kr.
            ("https://www.gov.kr/portal/rcvfvrSvc/svcFind/svcSearchAll", None),
            ("https://evilgov.kr/portal/rcvfvrSvc/dtlEx/305000000174", None),
            ("https://www.gov.kr.example.com/portal/rcvfvrSvc/dtlEx/305000000174", None),
            ("https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch?svcId=305000000174", None),
            ("ftp://www.gov.kr/portal/rcvfvrSvc/dtlEx/305000000174", None),
            ("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/1", None),
            ("", None),
        ] {
            assert_eq!(gov24_service_id(link).as_deref(), id, "{link}");
        }
    }

    fn service(
        ids: &[&str],
        title: &str,
        jurisdictions: &[&str],
        regions: &[&str],
        districts: Option<&[&str]>,
    ) -> ServiceEntry {
        let id = Uuid::new_v4();
        ServiceEntry {
            id,
            source_id: id.to_string(),
            service_ids: ids.iter().map(|s| s.to_string()).collect(),
            ref_ids: Vec::new(),
            title_key: cross_source_title_key(title),
            jurisdictions: jurisdictions.iter().map(|j| compact(j)).collect(),
            regions: regions.iter().map(|s| s.to_string()).collect(),
            districts: districts.map(|d| d.iter().map(|s| s.to_string()).collect()),
            item_status: "duplicate_of_gov_benefits",
        }
    }

    #[test]
    fn a_youth_center_record_links_one_service_id() {
        let link = |id: &str| format!("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{id}");
        let none = HashSet::new();
        let empty = (Vec::<String>::new(), Vec::<String>::new());
        // A reference link only cites the service.
        let payload = json!({"refUrlAddr1": link("305000000174"), "aplyUrlAddr": ""});
        assert_eq!(
            linked_service_ids(&payload, &none),
            (vec![], vec!["305000000174".to_owned()])
        );
        // Links to two services: a bundle, not one copy of either.
        let two = json!({"refUrlAddr1": link("305000000174"), "refUrlAddr2": link("305000000999")});
        assert_eq!(linked_service_ids(&two, &none), empty);
        // The application link is the identity; the same service twice is one.
        let same = json!({"aplyUrlAddr": link("305000000174"), "refUrlAddr2": format!("{}?x=1", link("305000000174"))});
        assert_eq!(
            linked_service_ids(&same, &none),
            (vec!["305000000174".to_owned()], vec![])
        );
        // A service two 온통청년 rows link to is no row's identity.
        let bundled: HashSet<String> = ["305000000174".to_owned()].into();
        assert_eq!(linked_service_ids(&payload, &bundled), empty);
    }

    /// 온통청년 ↔ 보조금24: the URL-derived 서비스ID, else title + jurisdiction
    /// prefix + the same scope; same-named 시·군·구 programmes stay apart.
    #[test]
    fn youth_center_and_gov24_rows_pair_by_service_id_or_title_within_one_scope() {
        let busan = ["busan"];
        let gov = service(
            &["305000000174"],
            "부산 청년 기쁨두배통장",
            &["부산광역시"],
            &busan,
            Some(&[]),
        );
        // 서비스ID: another title, same regions.
        let youth = service(
            &["305000000174"],
            "기쁨두배통장 2026",
            &["부산광역시청년정책과"],
            &busan,
            None,
        );
        assert_eq!(youth.same_service(&gov), Some(ServiceMatch::Identity));
        assert_eq!(
            gov.same_service(&youth),
            Some(ServiceMatch::Identity),
            "symmetric"
        );
        // Only cited (refUrlAddr): the names must agree as well.
        let mut cited = service(
            &[],
            "기쁨두배통장 2026",
            &["부산광역시청년정책과"],
            &busan,
            None,
        );
        cited.ref_ids = vec!["305000000174".into()];
        assert_eq!(
            cited.same_service(&gov),
            Some(ServiceMatch::Cited),
            "jurisdiction prefix"
        );
        assert_eq!(
            gov.same_service(&cited),
            Some(ServiceMatch::Cited),
            "symmetric"
        );
        // Only the application link merges while title merging is off.
        assert!(ServiceMatch::Identity.merges());
        assert_eq!(ServiceMatch::Cited.merges(), TITLE_MERGE_ENABLED);
        assert_eq!(ServiceMatch::Title.merges(), TITLE_MERGE_ENABLED);
        // A nationwide policy citing an unrelated 보조금24 page is no copy.
        let national_page = service(&["135200000777"], "기초연금", &["보건복지부"], &[], None);
        let mut citing = service(&[], "청년 일자리 도약 장려금", &["고용노동부"], &[], None);
        citing.ref_ids = vec!["135200000777".into()];
        assert_eq!(citing.same_service(&national_page), None);
        assert_eq!(national_page.same_service(&citing), None);
        // The same 서비스ID cited by a record of another region scope: a top-up.
        let seoul = service(
            &["305000000174"],
            "서울 청년 통장",
            &["서울특별시"],
            &["seoul"],
            None,
        );
        assert_eq!(seoul.same_service(&gov), None);
        let unknown = service(
            &["305000000174"],
            "x",
            &[],
            &[crate::regions::UNKNOWN],
            None,
        );
        assert_eq!(unknown.same_service(&unknown), None);

        // Title + jurisdiction prefix, nationwide: 보건복지부 ⊂ 보건복지부 청년정책과.
        let national_gov = service(
            &["135200005001"],
            "청년마음건강지원사업",
            &["보건복지부"],
            &[],
            None,
        );
        let national_youth = service(
            &[],
            "2026년 청년마음건강지원",
            &["보건복지부 청년정책과"],
            &[],
            None,
        );
        assert_eq!(
            national_youth.same_service(&national_gov),
            Some(ServiceMatch::Title)
        );
        assert_eq!(
            national_gov.same_service(&national_youth),
            Some(ServiceMatch::Title)
        );
        // Another ministry: no prefix.
        let other_ministry = service(&[], "청년마음건강지원", &["고용노동부"], &[], None);
        assert_eq!(other_ministry.same_service(&national_gov), None);

        // Same-named 시·군·구 programmes of one 도: different districts.
        let yongin = service(
            &[],
            "청년 이사비 지원사업",
            &["경기도 용인시"],
            &["gyeonggi"],
            Some(&["41460"]),
        );
        let pyeongtaek = service(
            &[],
            "청년 이사비 지원",
            &["경기도 평택시"],
            &["gyeonggi"],
            Some(&["41220"]),
        );
        let province = service(
            &[],
            "청년 이사비 지원",
            &["경기도"],
            &["gyeonggi"],
            Some(&[]),
        );
        assert_eq!(yongin.same_service(&pyeongtaek), None);
        assert_eq!(
            province.same_service(&yongin),
            None,
            "경기도 is a prefix of 경기도용인시, not the same scope"
        );
        // Districts not collected: no title match below nationwide.
        let unscoped = service(
            &[],
            "청년 이사비 지원",
            &["경기도 용인시"],
            &["gyeonggi"],
            None,
        );
        assert_eq!(unscoped.same_service(&yongin), None);
        let same_city = service(
            &[],
            "청년 이사비 지원",
            &["경기도용인시청"],
            &["gyeonggi"],
            Some(&["41460"]),
        );
        assert_eq!(same_city.same_service(&yongin), Some(ServiceMatch::Title));

        // One row per record, a 서비스ID match first; two at one level: none.
        let cache = [gov, national_gov];
        assert_eq!(
            find_service_duplicate(&youth, &cache, &[]).map(|e| e.id),
            Some(cache[0].id)
        );
        assert_eq!(
            find_service_duplicate(&national_youth, &cache, &[]).map(|e| e.id),
            Some(cache[1].id)
        );
        let twins = [
            service(&[], "청년마음건강지원", &["보건복지부"], &[], None),
            service(&[], "청년마음건강지원", &["보건복지부"], &[], None),
        ];
        assert!(find_service_duplicate(&national_youth, &twins, &[]).is_none());
    }

    /// Round 5: without the source's own rows no title match can be shown
    /// unique, so a failed load matches nothing and re-checks nothing.
    #[test]
    fn a_failed_peers_load_fails_closed() {
        for source in ["national_welfare", "local_welfare"] {
            let mut caches = DedupCaches {
                youth: Some(Vec::new()),
                gov: Some(Vec::new()),
                ..Default::default()
            };
            assert!(caches.complete(source));
            caches.set_peers(source, Err(anyhow::anyhow!("connection reset")));
            assert!(caches.youth.is_none() && caches.gov.is_none(), "{source}");
            assert!(!caches.complete(source), "{source}: no re-check");
        }
    }

    /// Round 4 M1: a title match is unique from both sides. Two rows of one
    /// source with one name and scope against one row of the other merge
    /// nothing, whichever side's run looks (production: two 강진 온통청년
    /// rows "강진품애(愛) 청년 주거비 지원사업" against one 보조금24 row).
    #[test]
    fn a_title_shared_by_two_rows_of_one_source_merges_nothing() {
        let gangjin = |ids: &[&str]| {
            service(
                ids,
                "강진품애(愛) 청년 주거비 지원사업",
                &["전라남도 강진군"],
                &["jeonnam"],
                Some(&["46810"]),
            )
        };
        let (y1, y2, g) = (gangjin(&[]), gangjin(&[]), gangjin(&["SVC-GANGJIN"]));
        let youth_rows = [y1, y2];
        let gov_rows = [g];
        // Y1,Y2 ↔ G: neither 온통청년 record takes G.
        for y in &youth_rows {
            assert!(find_service_duplicate(y, &gov_rows, &youth_rows).is_none());
        }
        // From G's own run: two candidates, nothing.
        assert!(find_service_duplicate(&gov_rows[0], &youth_rows, &gov_rows).is_none());
        // With its twin gone the remaining pair is one service again.
        assert_eq!(
            find_service_duplicate(&youth_rows[0], &gov_rows, &youth_rows[..1]).map(|e| e.id),
            Some(gov_rows[0].id)
        );

        // G1,G2 ↔ Y: the mirror.
        let (g1, g2, y) = (gangjin(&["SVC-1"]), gangjin(&["SVC-2"]), gangjin(&[]));
        let gov_rows = [g1, g2];
        let youth_rows = [y];
        for g in &gov_rows {
            assert!(find_service_duplicate(g, &youth_rows, &gov_rows).is_none());
        }
        assert!(find_service_duplicate(&youth_rows[0], &gov_rows, &youth_rows).is_none());

        // A 서비스ID identity is not a title match: a same-named sibling does
        // not block it.
        let linked = gangjin(&["SVC-1"]);
        let sibling = gangjin(&[]);
        assert_eq!(
            find_service_duplicate(&linked, &gov_rows[..1], &[sibling]).map(|e| e.id),
            Some(gov_rows[0].id)
        );
    }

    #[test]
    fn same_service_under_the_same_jurisdiction_is_a_duplicate() {
        // 청년월세: national_welfare 0c6767f2 and gov_benefits c7323b31.
        let cache = [gov("청년월세 지원", "국토교통부", &[])];
        assert!(
            find_gov_benefits_duplicate("청년월세 지원사업", "국토교통부", &[], &cache).is_some()
        );
        assert!(
            find_gov_benefits_duplicate("2026년 청년월세 지원사업", "국토교통부", &[], &cache)
                .is_some()
        );
    }

    /// Audit ING-6: notes in brackets were dropped, so the three 의료급여
    /// rows were ambiguous, and 오산시's 연료비 was hidden behind its 안경구입비.
    #[test]
    fn a_note_in_brackets_tells_services_apart() {
        let cache = [
            gov("의료급여 (요양비)", "보건복지부", &[]),
            gov("의료급여 (의료급여 건강생활 유지비)", "보건복지부", &[]),
            gov("의료급여 (의료급여)", "보건복지부", &[]),
        ];
        for (title, at) in [
            ("의료급여(요양비)", 0),
            ("의료급여(의료급여건강생활유지비)", 1),
            ("의료급여(의료급여)", 2),
        ] {
            let found = find_gov_benefits_duplicate(title, "보건복지부", &[], &cache);
            assert_eq!(found.map(|e| e.id), Some(cache[at].id), "{title}");
        }
        assert!(find_gov_benefits_duplicate("의료급여", "보건복지부", &[], &cache).is_none());
        let regions = ["gyeonggi".to_string()];
        let cache = [gov(
            "저소득 한부모가정 지원(안경구입비 지원)",
            "경기도 오산시",
            &["gyeonggi"],
        )];
        let find = |title| find_gov_benefits_duplicate(title, "경기도오산시", &regions, &cache);
        assert!(find("저소득 한부모가정 지원 (연료비)").is_none());
        assert!(find("저소득 한부모가정 지원 (안경구입비)").is_some());
        assert!(find("저소득 한부모가정 지원").is_some());
    }

    /// 복지로 names the ministry, 보조금24 the agency that runs it.
    #[test]
    fn an_agency_row_matches_on_the_whole_title_and_the_phone_line() {
        let row = |title: &str, provider: &str, phones: &str| {
            let mut entry = gov(title, provider, &[]);
            entry.phones = phone_numbers(phones);
            entry
        };
        let cache = [
            row("청년미래적금", "서민금융진흥원", "서민금융콜센터/1397"),
            row(
                "전기 요금 복지할인",
                "한국전력공사",
                "한전 고객센터 (국번없이)/123",
            ),
            row(
                "근로·자녀장려금",
                "국세청",
                "해당지역 지자체(세무서)/관할 세무서",
            ),
        ];
        let find = |title: &str, phone: &str| {
            find_agency_duplicate(title, &json!({ "rprsCtadr": phone }), &[], &cache).map(|e| e.id)
        };
        assert_eq!(find("청년미래적금", "1397"), Some(cache[0].id));
        assert_eq!(find("전기요금 복지할인", "123"), Some(cache[1].id));
        // Another line, a line only one side names, another title.
        assert_eq!(find("청년미래적금", "02-2100-2500"), None);
        assert_eq!(find("근로·자녀장려금", "126"), None);
        assert_eq!(find("청년미래적금(우대형)", "1397"), None);
        let twice = [cache[0].clone(), row("청년미래적금", "금융감독원", "1332")];
        let payload = json!({ "rprsCtadr": "1397" });
        assert!(find_agency_duplicate("청년미래적금", &payload, &[], &twice).is_none());
        assert_eq!(phone_numbers("상담센터/1800-0499"), ["18000499"]);
    }

    #[test]
    fn an_education_office_is_its_own_jurisdiction() {
        assert_eq!(
            education_office(Some("울산광역시교육청 행정국 재정복지과")).as_deref(),
            Some("울산광역시교육청")
        );
        assert_eq!(education_office(Some("울산광역시 교육청소년과")), None);
    }

    #[test]
    fn a_different_jurisdiction_region_or_title_is_not() {
        let cache = [gov("청년 이사비 지원", "경기도 용인시", &["gyeonggi"])];
        assert!(find_gov_benefits_duplicate(
            "청년 이사비 지원사업",
            "경기도평택시",
            &["gyeonggi".into()],
            &cache
        )
        .is_none());
        assert!(find_gov_benefits_duplicate(
            "청년 이사비 지원사업",
            "경기도용인시",
            &["seoul".into()],
            &cache
        )
        .is_none());
        assert!(find_gov_benefits_duplicate(
            "청년 이사비 지원사업",
            "경기도용인시",
            &["gyeonggi".into()],
            &cache
        )
        .is_some());
        let cache = [gov("청년월세 지원", "국토교통부", &[])];
        assert!(
            find_gov_benefits_duplicate("청년월세 특별지원", "국토교통부", &[], &cache).is_none()
        );
        // Two candidate rows: ambiguous.
        let cache = [
            gov("청년월세 지원", "국토교통부", &[]),
            gov("청년월세 지원사업", "국토교통부", &[]),
        ];
        assert!(find_gov_benefits_duplicate("청년월세 지원", "국토교통부", &[], &cache).is_none());
    }

    #[test]
    fn rule_children_keep_non_all_trees_whole() {
        let any = serde_json::json!({"any": [{"field": "age", "op": "gte", "value": 19}]});
        assert_eq!(rule_children(Some(&any)), vec![any.clone()]);
        let all = serde_json::json!({"all": [any.clone()]});
        assert_eq!(rule_children(Some(&all)), vec![any]);
        assert!(rule_children(None).is_empty());
    }
}

#[cfg(test)]
mod dedup_tests {
    use super::*;

    fn entry(id: Uuid, title: &str, official_url: Option<&str>) -> YouthCenterCacheEntry {
        youth(id, title, official_url, "보건복지부", &[])
    }

    fn youth(
        id: Uuid,
        title: &str,
        official_url: Option<&str>,
        provider: &str,
        regions: &[&str],
    ) -> YouthCenterCacheEntry {
        YouthCenterCacheEntry {
            id,
            title: title.to_string(),
            official_url: official_url.map(String::from),
            jurisdictions: vec![compact(provider)],
            regions: regions.iter().map(|r| r.to_string()).collect(),
        }
    }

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

    /// Audit H3: the national_welfare ↔ youth_center check needs the same
    /// ministry and the same residence scope, not only a similar title.
    #[test]
    fn a_regional_or_other_ministry_youth_row_is_not_the_national_programme() {
        let id = Uuid::new_v4();
        // 경남-only 청년월세 vs 국토교통부's nationwide 청년 월세 지원.
        let cache = vec![youth(
            id,
            "청년월세지원(2026년)",
            None,
            "경상남도",
            &["gyeongnam"],
        )];
        assert!(find_youth_center_duplicate("청년 월세 지원", "국토교통부", &[], &cache).is_none());
        let cache = vec![youth(
            id,
            "청년월세지원(2026년)",
            None,
            "국토교통부",
            &["gyeongnam"],
        )];
        assert!(find_youth_center_duplicate("청년 월세 지원", "국토교통부", &[], &cache).is_none());
        let cache = vec![youth(id, "청년 월세 지원", None, "고용노동부", &[])];
        assert!(find_youth_center_duplicate("청년 월세 지원", "국토교통부", &[], &cache).is_none());
        // Rounds are different programmes.
        let cache = vec![youth(id, "청년 도약 지원 1차", None, "국토교통부", &[])];
        assert!(
            find_youth_center_duplicate("청년 도약 지원 2차", "국토교통부", &[], &cache).is_none()
        );
        // Same ministry, nationwide on both sides (온통청년 lists every sido).
        let cache = vec![
            youth(
                Uuid::new_v4(),
                "청년월세지원(2026년)",
                None,
                "경상남도",
                &["gyeongnam"],
            ),
            youth(
                id,
                "2026년 청년월세 지원사업",
                None,
                "국토교통부",
                &ALL_SIDOS,
            ),
        ];
        assert_eq!(
            find_youth_center_duplicate("청년월세 지원", "국토교통부", &[], &cache).map(|e| e.id),
            Some(id)
        );
    }

    // ── normalize_title_for_dedup ────────────────────────────────────────

    #[test]
    fn strips_year_prefix_and_parens_and_whitespace() {
        assert_eq!(
            normalize_title_for_dedup("2026년 청년월세 지원사업"),
            normalize_title_for_dedup("청년월세 지원사업")
        );
        assert_eq!(
            normalize_title_for_dedup("(동구) 2026년 동구 청년 컬처페이 지원사업 (접수마감)"),
            "동구청년컬처페이지원사업"
        );
    }

    // ── dice_bigram_similarity ────────────────────────────────────────────

    #[test]
    fn identical_strings_score_one() {
        assert_eq!(
            dice_bigram_similarity("청년내일저축계좌", "청년내일저축계좌"),
            1.0
        );
    }

    #[test]
    fn completely_different_strings_score_zero() {
        assert_eq!(dice_bigram_similarity("가나다라", "마바사아"), 0.0);
    }

    /// The labelled pairs of `tests/fixtures/dedupe_20261111`: no false
    /// merge and no miss (the e31d9d4f title-only rule: 4 false merges, 0
    /// misses of 8).
    #[test]
    fn labelled_welfare_youth_pairs_merge_only_the_same_programme() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/dedupe_20261111/welfare_youth_pairs.json"
        ))
        .unwrap();
        let strings = |v: &serde_json::Value| -> Vec<String> {
            match v.as_str() {
                Some("ALL") => mazimi_core::agent::REGION_CODES
                    .iter()
                    .map(|r| r.to_string())
                    .collect(),
                _ => serde_json::from_value(v.clone()).unwrap(),
            }
        };
        let mut wrong = Vec::new();
        for pair in fixture["pairs"].as_array().unwrap() {
            let (w, y) = (&pair["welfare"], &pair["youth"]);
            let cache = vec![youth_cache_entry(
                Uuid::new_v4(),
                y["title"].as_str().unwrap().into(),
                None,
                y["provider"].as_str().map(String::from),
                y["registrar"].as_str().map(String::from),
                Some(strings(&y["regions"])),
            )];
            let merged = find_youth_center_duplicate(
                w["title"].as_str().unwrap(),
                w["ministry"].as_str().unwrap(),
                &strings(&w["regions"]),
                &cache,
            )
            .is_some();
            if merged != pair["same"].as_bool().unwrap() {
                wrong.push(pair["name"].as_str().unwrap().to_string());
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    #[test]
    fn round_numbers_stay_in_the_title_key_and_years_do_not() {
        assert_ne!(
            normalize_title_for_dedup("청년 도약 지원 1차"),
            normalize_title_for_dedup("청년 도약 지원 2차")
        );
        assert_eq!(
            normalize_title_for_dedup("1인가구 2026년 지원"),
            "1인가구지원"
        );
        assert_eq!(normalize_title_for_dedup("20261231 공고"), "20261231공고");
    }

    #[test]
    fn similarity_only_breaks_a_tie() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        // Both keys equal "청년내일저축계좌"; the closer full title wins.
        let cache = vec![
            youth(
                a,
                "청년내일저축계좌(2026년 하반기)",
                None,
                "보건복지부",
                &[],
            ),
            youth(b, "청년내일저축계좌", None, "보건복지부", &[]),
        ];
        assert_eq!(
            find_youth_center_duplicate("청년내일저축계좌", "보건복지부", &[], &cache)
                .map(|e| e.id),
            Some(b)
        );
        let cache = vec![
            youth(a, "청년내일저축계좌", None, "보건복지부", &[]),
            youth(b, "청년내일저축계좌", None, "보건복지부", &[]),
        ];
        assert!(
            find_youth_center_duplicate("청년내일저축계좌", "보건복지부", &[], &cache).is_none()
        );
    }

    // ── find_youth_center_duplicate ──────────────────────────────────────

    #[test]
    fn finds_high_confidence_duplicate() {
        let id = Uuid::new_v4();
        let cache = vec![
            entry(id, "청년내일저축계좌", Some("https://example.go.kr")),
            entry(
                Uuid::new_v4(),
                "청년 부동산 중개보수 및 이사비 지원사업",
                None,
            ),
        ];
        let dup = find_youth_center_duplicate("청년내일저축계좌", "보건복지부", &[], &cache);
        assert!(dup.is_some());
        assert_eq!(dup.unwrap().id, id);
    }

    #[test]
    fn does_not_match_below_threshold() {
        let cache = vec![entry(
            Uuid::new_v4(),
            "인천형 대중교통비 환급 지원(인천 i-패스)",
            None,
        )];
        let dup = find_youth_center_duplicate(
            "대중교통비 환급 지원(모두의카드)",
            "보건복지부",
            &[],
            &cache,
        );
        assert!(dup.is_none());
    }

    #[test]
    fn empty_cache_never_matches() {
        assert!(find_youth_center_duplicate("청년내일저축계좌", "보건복지부", &[], &[]).is_none());
    }
}

#[cfg(test)]
mod official_url_tests {
    use super::*;

    /// Audit ING-7: 5f5927da and three rows that linked a newspaper.
    #[test]
    fn a_repost_is_not_the_official_page() {
        for (url, repost) in [
            (
                "https://www.welfarehello.com/community/hometownNews/abc",
                true,
            ),
            (
                "https://www.kyongbuk.co.kr/news/articleView.html?idxno=4064274",
                true,
            ),
            (
                "https://www.kukinews.com/article/view/kuk202602130188",
                true,
            ),
            ("https://www.newsro.kr/article243/1142302/", true),
            (
                "https://www.impactsquare.com/news-1/isq-local-2026-731-1800",
                false,
            ),
            (
                "https://www.korea.kr/news/customizedNewsView.do?newsId=148957867",
                false,
            ),
            (
                "https://www.chilgok.go.kr/portal/article/view.do?id=1",
                false,
            ),
            ("https://www.flagup.kr/application/intro.php", false),
        ] {
            assert_eq!(is_third_party_repost(url), repost, "{url}");
        }
        let none = HashSet::new();
        assert_eq!(
            select_official_url(
                None,
                Some("https://www.welfarehello.com/community/hometownNews/abc"),
                None,
                Some("20261020005400214114"),
                &none
            ),
            Some(youth_center_detail_url("20261020005400214114"))
        );
    }

    /// The data portal serves KOSAF links without the `?` (32 rows).
    #[test]
    fn a_link_without_its_question_mark_is_repaired_for_every_source() {
        let mut program = normalize(
            "scholarship",
            "fixture",
            &serde_json::json!({
                "상품명": "다문화 멘토링장학금",
                "홈페이지 주소": "https://www.kosaf.go.kr/ko/mkinfo.dopg=PTMKKsSrvMntoringCult_01M&naviParam=MK030301",
            }),
            &HashSet::new(),
        );
        validate_normalized_program(&mut program).unwrap();
        assert_eq!(
            program.official_url.as_deref(),
            Some("https://www.kosaf.go.kr/ko/mkinfo.do?pg=PTMKKsSrvMntoringCult_01M&naviParam=MK030301")
        );
    }

    /// Shorthand for "guard disabled" — matches pre-guard call sites/behavior.
    fn no_shared() -> HashSet<String> {
        HashSet::new()
    }

    // ── is_specific_url ──────────────────────────────────────────────────

    #[test]
    fn bare_homepage_is_not_specific() {
        assert!(!is_specific_url("https://example.go.kr"));
        assert!(!is_specific_url("https://example.go.kr/"));
    }

    #[test]
    fn path_makes_it_specific() {
        assert!(is_specific_url("https://example.go.kr/notice/view.do"));
        assert!(is_specific_url("http://example.go.kr/apply/123"));
    }

    #[test]
    fn query_string_makes_it_specific() {
        assert!(is_specific_url("https://example.go.kr/board/detail?no=7"));
        // Query glued directly onto the bare domain (no slash at all).
        assert!(is_specific_url("https://example.go.kr?no=7"));
    }

    // ── select_official_url ──────────────────────────────────────────────

    #[test]
    fn prefers_specific_aply_url_over_everything() {
        let result = select_official_url(
            Some("https://apply.example.go.kr/apply/123"),
            Some("https://example.go.kr/notice/view.do?id=42"),
            Some("https://example.go.kr/board/detail?no=7"),
            Some("12345"),
            &no_shared(),
        );
        assert_eq!(
            result,
            Some("https://apply.example.go.kr/apply/123".to_string())
        );
    }

    #[test]
    fn falls_back_to_specific_ref_url1_when_aply_is_bare_homepage() {
        let result = select_official_url(
            Some("https://example.go.kr"),
            Some("https://example.go.kr/notice/view.do?id=42"),
            None,
            Some("12345"),
            &no_shared(),
        );
        assert_eq!(
            result,
            Some("https://example.go.kr/notice/view.do?id=42".to_string())
        );
    }

    #[test]
    fn falls_back_to_specific_ref_url2_when_aply_and_ref1_are_bare() {
        let result = select_official_url(
            Some("https://example.go.kr"),
            Some("https://example.go.kr/"),
            Some("https://example.go.kr/board/detail?no=7"),
            Some("12345"),
            &no_shared(),
        );
        assert_eq!(
            result,
            Some("https://example.go.kr/board/detail?no=7".to_string())
        );
    }

    #[test]
    fn falls_back_to_youth_center_detail_page_when_nothing_is_specific() {
        // aply/ref1 are bare homepages and ref2 is absent, but plcyNo is
        // present — the 온통청년 detail page template must win over the bare
        // homepage fallback (this is the ~37% case that used to dead-end on
        // a bare homepage before the plcyNo fallback was added).
        let result = select_official_url(
            Some("https://example.go.kr"),
            Some("https://example.go.kr/"),
            None,
            Some("12345"),
            &no_shared(),
        );
        assert_eq!(
            result,
            Some(
                "https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/12345"
                    .to_string()
            )
        );
    }

    #[test]
    fn youth_center_detail_page_wins_over_bare_fallback_even_with_no_ref_urls() {
        // No ref URLs at all, only a bare aply homepage + plcyNo. The detail
        // page template still takes priority over falling back to the bare
        // aply URL.
        let result = select_official_url(
            Some("https://example.go.kr/"),
            None,
            None,
            Some("999"),
            &no_shared(),
        );
        assert_eq!(
            result,
            Some(
                "https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/999"
                    .to_string()
            )
        );
    }

    #[test]
    fn falls_back_to_bare_aply_url_when_nothing_specific_and_no_plcy_no() {
        let result = select_official_url(
            Some("https://example.go.kr"),
            Some("https://example.go.kr/"),
            None,
            None,
            &no_shared(),
        );
        assert_eq!(result, Some("https://example.go.kr".to_string()));
    }

    #[test]
    fn falls_back_to_ref_url1_when_aply_is_empty_and_no_plcy_no() {
        let result = select_official_url(
            Some(""),
            Some("https://example.go.kr"),
            None,
            None,
            &no_shared(),
        );
        assert_eq!(result, Some("https://example.go.kr".to_string()));
    }

    #[test]
    fn blank_plcy_no_is_treated_as_absent() {
        // Whitespace-only plcyNo must not produce a bogus detail URL; it
        // should fall through to the bare-URL fallback tier.
        let result = select_official_url(
            Some("https://example.go.kr"),
            None,
            None,
            Some("   "),
            &no_shared(),
        );
        assert_eq!(result, Some("https://example.go.kr".to_string()));
    }

    #[test]
    fn returns_none_when_everything_is_empty_or_missing() {
        assert_eq!(
            select_official_url(None, None, None, None, &no_shared()),
            None
        );
        assert_eq!(
            select_official_url(Some(""), Some(""), Some(""), Some(""), &no_shared()),
            None
        );
    }

    #[test]
    fn rejects_non_http_schemes_and_plain_text() {
        // Non-http scheme and plain Korean text (e.g. "전화문의") must be
        // discarded entirely, even though they're non-empty. With no plcyNo
        // either, the result is None.
        let result = select_official_url(
            Some("ftp://example.com/file"),
            Some("전화문의"),
            None,
            None,
            &no_shared(),
        );
        assert_eq!(result, None);
    }

    #[test]
    fn bare_fallback_ignores_ref_url2() {
        // When only ref_url2 is a non-empty candidate (bare or otherwise),
        // aply/ref1 are absent, and there's no plcyNo, the spec says the
        // bare fallback should NOT reach into ref_url2 — but a *specific*
        // ref_url2 still wins earlier in the priority chain. This test
        // covers the case where ref_url2 is itself just a bare homepage: no
        // candidate should be returned.
        let result = select_official_url(
            None,
            None,
            Some("https://example.go.kr"),
            None,
            &no_shared(),
        );
        assert_eq!(result, None);
    }

    // ── shared/untrusted refUrl guard ─────────────────────────────────────

    #[test]
    fn shared_specific_ref_url1_is_skipped_in_favor_of_plcy_no_fallback() {
        // The real-world bug this guards against: two different plcyNo
        // records both carry the same (specific) refUrlAddr1, e.g. a
        // copy-pasted 경남 detail page. That refUrl must not be trusted as
        // this record's deep link — the plcyNo detail-page fallback wins
        // instead, even though ref1 passes is_specific_url.
        let shared: HashSet<String> = ["https://example.go.kr/policy?no=1816".to_string()].into();
        let result = select_official_url(
            None,
            Some("https://example.go.kr/policy?no=1816"),
            None,
            Some("12345"),
            &shared,
        );
        assert_eq!(
            result,
            Some(
                "https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/12345"
                    .to_string()
            )
        );
    }

    #[test]
    fn shared_specific_ref_url1_falls_through_to_specific_ref_url2_when_ref2_is_untainted() {
        // ref1 is shared/untrusted but ref2 is a distinct, non-shared,
        // specific URL — ref2 should still win over jumping straight to the
        // plcyNo fallback.
        let shared: HashSet<String> = ["https://example.go.kr/policy?no=1816".to_string()].into();
        let result = select_official_url(
            None,
            Some("https://example.go.kr/policy?no=1816"),
            Some("https://example.go.kr/board/detail?no=7"),
            Some("12345"),
            &shared,
        );
        assert_eq!(
            result,
            Some("https://example.go.kr/board/detail?no=7".to_string())
        );
    }

    #[test]
    fn shared_ref_url_guard_ignores_unrelated_urls() {
        // Regression safety: a shared set containing some other URL must not
        // affect selection of an unrelated, non-shared ref1.
        let shared: HashSet<String> = ["https://other.go.kr/detail?no=1".to_string()].into();
        let result = select_official_url(
            None,
            Some("https://example.go.kr/notice/view.do?id=42"),
            None,
            Some("12345"),
            &shared,
        );
        assert_eq!(
            result,
            Some("https://example.go.kr/notice/view.do?id=42".to_string())
        );
    }

    #[test]
    fn shared_ref_url_guard_normalizes_trailing_slash_before_matching() {
        // collect_shared_youth_center_ref_urls normalizes with a trailing
        // slash stripped; select_official_url must compare using the same
        // normalization so a trailing-slash mismatch doesn't let a shared
        // URL slip through.
        let shared: HashSet<String> = ["https://example.go.kr/policy/1816".to_string()].into();
        let result = select_official_url(
            None,
            Some("https://example.go.kr/policy/1816/"),
            None,
            Some("12345"),
            &shared,
        );
        assert_eq!(
            result,
            Some(
                "https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/12345"
                    .to_string()
            )
        );
    }

    #[test]
    fn aply_url_is_never_guarded_even_if_present_in_shared_set() {
        // aplyUrlAddr is the provider's own authoritative apply link, never a
        // copy-pasted reference — the shared-refUrl guard must not apply to
        // it even if (hypothetically) the exact same string shows up in the
        // shared set.
        let shared: HashSet<String> = ["https://apply.example.go.kr/apply/123".to_string()].into();
        let result = select_official_url(
            Some("https://apply.example.go.kr/apply/123"),
            None,
            None,
            Some("12345"),
            &shared,
        );
        assert_eq!(
            result,
            Some("https://apply.example.go.kr/apply/123".to_string())
        );
    }

    // ── collect_shared_youth_center_ref_urls ──────────────────────────────

    fn raw_record(source_id: &str, ref1: Option<&str>, ref2: Option<&str>) -> RawRecord {
        RawRecord {
            source_id: source_id.to_string(),
            payload: serde_json::json!({
                "refUrlAddr1": ref1,
                "refUrlAddr2": ref2,
            }),
            content_hash: "irrelevant".to_string(),
        }
    }

    #[test]
    fn flags_ref_url_shared_across_two_distinct_plcy_no() {
        let records = vec![
            raw_record("111", Some("https://example.go.kr/policy?no=1816"), None),
            raw_record("222", Some("https://example.go.kr/policy?no=1816"), None),
        ];
        let shared = collect_shared_youth_center_ref_urls(&records);
        assert!(shared.contains("https://example.go.kr/policy?no=1816"));
    }

    #[test]
    fn flags_ref_url_shared_across_ref1_and_ref2_slots() {
        // The bug isn't tied to a specific field — the same URL value can
        // land in refUrlAddr1 on one record and refUrlAddr2 on another.
        let records = vec![
            raw_record("111", Some("https://example.go.kr/policy?no=1816"), None),
            raw_record("222", None, Some("https://example.go.kr/policy?no=1816")),
        ];
        let shared = collect_shared_youth_center_ref_urls(&records);
        assert!(shared.contains("https://example.go.kr/policy?no=1816"));
    }

    #[test]
    fn does_not_flag_ref_url_appearing_once_per_record_even_in_both_slots() {
        // Same plcyNo (single distinct owner) using the identical URL in
        // both ref1 and ref2 is not the bug pattern — only 2+ *distinct*
        // records sharing a URL should be flagged.
        let records = vec![raw_record(
            "111",
            Some("https://example.go.kr/policy?no=1816"),
            Some("https://example.go.kr/policy?no=1816"),
        )];
        let shared = collect_shared_youth_center_ref_urls(&records);
        assert!(shared.is_empty());
    }

    #[test]
    fn does_not_flag_distinct_ref_urls() {
        let records = vec![
            raw_record("111", Some("https://example.go.kr/policy?no=1816"), None),
            raw_record("222", Some("https://example.go.kr/policy?no=2000"), None),
        ];
        let shared = collect_shared_youth_center_ref_urls(&records);
        assert!(shared.is_empty());
    }

    #[test]
    fn does_not_flag_shared_bare_homepage() {
        // Many unrelated policies legitimately share the same provider
        // homepage as refUrlAddr1 — that's not the copy-paste bug and must
        // not be flagged (it wouldn't win the "specific" priority tier
        // anyway, but keeping it out of the set keeps the guard's intent
        // clear).
        let records = vec![
            raw_record("111", Some("https://example.go.kr"), None),
            raw_record("222", Some("https://example.go.kr"), None),
        ];
        let shared = collect_shared_youth_center_ref_urls(&records);
        assert!(shared.is_empty());
    }

    #[test]
    fn matches_shared_url_regardless_of_trailing_slash_variance() {
        let records = vec![
            raw_record("111", Some("https://example.go.kr/policy/1816"), None),
            raw_record("222", Some("https://example.go.kr/policy/1816/"), None),
        ];
        let shared = collect_shared_youth_center_ref_urls(&records);
        assert!(shared.contains("https://example.go.kr/policy/1816"));
    }

    #[test]
    fn empty_batch_yields_empty_set() {
        assert!(collect_shared_youth_center_ref_urls(&[]).is_empty());
    }
}

/// What the first welfare runs after the duplicate-lifecycle fix will do,
/// computed from a production export with the pipeline's own matchers.
/// Nothing is written anywhere.
///
/// `DUP_DRY_RUN=/path/export.jsonl cargo test -p mazimi-worker --lib
/// duplicate_lifecycle_dry_run -- --ignored --nocapture`; the export lines
/// are produced by the SQL in the duplicate-lifecycle handoff.
#[cfg(test)]
mod duplicate_dry_run {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    enum Line {
        Welfare {
            source: String,
            source_id: String,
            payload: serde_json::Value,
            program: Option<Current>,
        },
        Youth {
            id: Uuid,
            title: String,
            official_url: Option<String>,
            #[serde(default)]
            provider: Option<String>,
            /// `raw_payload->>'rgtrHghrkInstCdNm'`.
            #[serde(default)]
            registrar: Option<String>,
            #[serde(default)]
            regions: Option<Vec<String>>,
        },
        Gov {
            id: Uuid,
            title: String,
            provider: Option<String>,
            regions: Option<Vec<String>>,
            applicants: Option<Vec<String>>,
            phones: Option<String>,
        },
    }

    #[derive(serde::Deserialize)]
    struct Current {
        id: Uuid,
        is_active: bool,
        status: String,
        reason: Option<String>,
        duplicate_of: Option<String>,
        /// LEAST(benefit_valid_until, deadline_at, application_end_at)
        ends: Option<DateTime<Utc>>,
        visible: bool,
    }

    #[test]
    #[ignore = "needs DUP_DRY_RUN export"]
    fn duplicate_lifecycle_dry_run() {
        let Ok(path) = std::env::var("DUP_DRY_RUN") else {
            return;
        };
        let mut youth = Vec::new();
        let mut gov = Vec::new();
        let mut welfare = Vec::new();
        for line in std::fs::read_to_string(path).unwrap().lines() {
            match serde_json::from_str::<Line>(line).expect("export line is JSON") {
                Line::Youth {
                    id,
                    title,
                    official_url,
                    provider,
                    registrar,
                    regions,
                } => youth.push(youth_cache_entry(
                    id,
                    title,
                    official_url,
                    provider,
                    registrar,
                    regions,
                )),
                Line::Gov {
                    id,
                    title,
                    provider,
                    regions,
                    applicants,
                    phones,
                } => gov.extend(
                    gov_cache_entry(id, &title, provider, regions, applicants).map(|mut e| {
                        e.phones = phone_numbers(phones.as_deref().unwrap_or(""));
                        e
                    }),
                ),
                Line::Welfare {
                    source,
                    source_id,
                    payload,
                    program,
                } => welfare.push((source, source_id, payload, program)),
            }
        }
        let national = DedupCaches {
            youth: Some(youth),
            gov: Some(gov),
            recheck: true,
            ..Default::default()
        };
        let local = DedupCaches {
            youth: None,
            gov: national.gov.clone(),
            recheck: true,
            ..Default::default()
        };
        let now = Utc::now();
        let mut counts: BTreeMap<String, i64> = BTreeMap::new();
        for (src, source_id, payload, cur) in &welfare {
            let caches = if src == "national_welfare" {
                &national
            } else {
                &local
            };
            let mut norm = normalize(src, source_id, payload, &HashSet::new());
            if validate_normalized_program(&mut norm).is_err() {
                *counts.entry(format!("{src}: rejected")).or_default() += 1;
                continue;
            }
            let dup = caches.find_duplicate(src, source_id, payload, &norm);
            let change = match (cur, dup) {
                (None, Some(d)) => format!("create retired ({})", d.item_status()),
                (None, None) => "create live".into(),
                (Some(c), Some(d)) => {
                    let target = caches.root(d.id()).to_string();
                    let automatic =
                        matches!(c.reason.as_deref(), Some("expired" | "source_removed"));
                    if c.is_active {
                        format!(
                            "retire live row ({}){}",
                            d.item_status(),
                            if c.visible { ", was visible" } else { "" }
                        )
                    } else if automatic {
                        format!("tag closed copy ({})", d.item_status())
                    } else if c.reason.as_deref() == Some("duplicate")
                        && c.duplicate_of.as_deref() != Some(target.as_str())
                    {
                        format!("retarget ({})", d.item_status())
                    } else {
                        "no change".into()
                    }
                }
                (Some(c), None) => {
                    if !c.is_active
                        && c.reason.as_deref() == Some("duplicate")
                        && c.duplicate_of.is_some()
                    {
                        let open = c.status != "closed" && c.ends.is_none_or(|e| e > now);
                        if open {
                            "restore live".into()
                        } else {
                            "restore as expired".into()
                        }
                    } else {
                        "no change".into()
                    }
                }
            };
            let id = cur.as_ref().map(|c| c.id.to_string()).unwrap_or_default();
            if change != "no change" {
                println!("{src}\t{change}\t{source_id}\t{id}\t{}", norm.title);
            }
            *counts.entry(format!("{src}: {change}")).or_default() += 1;
        }
        for (key, value) in &counts {
            println!("{value:>7}  {key}");
        }
    }
}

/// The 온통청년 ↔ 보조금24 pairs the next runs would group, read with the
/// pipeline's own matchers from a database in a read-only session (every
/// statement refused a write). One tab-separated line per pair: match
/// (`id` = 서비스ID, application or corroborated reference link; `title` =
/// title + jurisdiction + scope), whether both rows are visible (a pair with
/// a hidden side is left alone), the row that would stay, the row that would
/// be retired, and both titles.
///
/// `SERVICE_PAIR_DRY_RUN_URL=postgres://… cargo test -p mazimi-worker --lib
/// service_pair_dry_run -- --ignored --nocapture`
#[cfg(test)]
mod service_pair_dry_run {
    use super::*;
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use std::str::FromStr;

    #[tokio::test]
    #[ignore = "needs SERVICE_PAIR_DRY_RUN_URL"]
    async fn service_pair_dry_run() {
        let Ok(url) = std::env::var("SERVICE_PAIR_DRY_RUN_URL") else {
            return;
        };
        let options = PgConnectOptions::from_str(&url)
            .expect("database URL")
            .options([("default_transaction_read_only", "on")]);
        let pool = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect");
        // Seen from the 온통청년 side: its records against the 보조금24 rows.
        let gov_rows = load_service_cache(&pool, "youth_center", &[])
            .await
            .unwrap();
        let youth_rows = load_service_cache(&pool, "gov_benefits", &[])
            .await
            .unwrap();
        let mut conn = pool.acquire().await.unwrap();
        let title = |id: Uuid| {
            sqlx::query_scalar::<_, String>("SELECT title FROM programs WHERE id = $1").bind(id)
        };
        let mut pairs = 0;
        println!("match\tmerges\tboth_visible\tkept\tretired\tkept_title\tretired_title");
        for youth in &youth_rows.rows {
            let Some(gov) = find_service_duplicate(youth, &gov_rows.rows, &gov_rows.peers) else {
                continue;
            };
            let Some(level) = youth.same_service(gov) else {
                continue;
            };
            let kind = match level {
                ServiceMatch::Identity => "identity",
                ServiceMatch::Cited => "cited",
                ServiceMatch::Title => "title",
            };
            let (Some(y), Some(g)) = (
                crate::canonical::load_facts(&mut conn, youth.id)
                    .await
                    .unwrap(),
                crate::canonical::load_facts(&mut conn, gov.id)
                    .await
                    .unwrap(),
            ) else {
                continue;
            };
            let settled: Option<Uuid> = sqlx::query_scalar(
                "SELECT CASE WHEN id = $1 THEN $2 ELSE $1 END FROM programs \
                 WHERE id IN ($1, $2) AND NOT is_active AND retirement_reason = 'duplicate' \
                   AND normalized_payload->>'duplicate_of' = (CASE WHEN id = $1 THEN $2 ELSE $1 END)::text \
                 LIMIT 1",
            )
            .bind(y.id)
            .bind(g.id)
            .fetch_optional(&mut *conn)
            .await
            .unwrap();
            let kept = crate::canonical::pick_winner(&y, &g, settled);
            let retired = if kept == y.id { g.id } else { y.id };
            println!(
                "{kind}\t{}\t{}\t{kept}\t{retired}\t{}\t{}",
                level.merges(),
                crate::canonical::both_visible(&y, &g),
                title(kept).fetch_one(&mut *conn).await.unwrap(),
                title(retired).fetch_one(&mut *conn).await.unwrap(),
            );
            pairs += 1;
        }
        eprintln!("{pairs} pairs");
    }
}
