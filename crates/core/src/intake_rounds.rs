//! Reviewed application rounds of nationwide programmes whose collected copy
//! does not say when they take applications (국가장학금, 청년월세).
//!
//! Each round is data: the source rows it covers, its dates and the official
//! notice they were read from. A round acts by its dates alone. It gives the
//! row a closing time while it is open, keeps the row out of the
//! recommendations from its close, and lapses at `holds_until`, the first day
//! a later round could be open. A file nobody updates therefore never hides
//! a new round: the row returns to what its source says. Only a programme
//! whose notice says it ended for good has no `holds_until`: a new review
//! reopens it.

use crate::{
    models::Program,
    scholarship::Notice,
    seoul_date,
    stated_window::{StatedWindow, WindowState},
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Round {
    /// `(source_type, source_id)` of every collected copy.
    programs: Vec<(String, String)>,
    opens_at: DateTime<Utc>,
    pub closes_at: DateTime<Utc>,
    holds_until: Option<DateTime<Utc>>,
    /// The official page `holds_until` was read from, when it is not `notice`.
    /// A date it calls tentative only holds the row; it is never shown.
    #[serde(default)]
    pub holds_notice: Option<Notice>,
    /// The dates in words, for the programme's schedule note.
    pub period: String,
    /// The official page the dates were read from.
    pub notice: Notice,
}

impl Round {
    fn covers(&self, program: &Program, id: &str) -> bool {
        self.lists(&program.source_type, id)
    }

    fn lists(&self, source_type: &str, id: &str) -> bool {
        self.programs
            .iter()
            .any(|(source, row)| source == source_type && row == id)
    }

    /// Whether the notice ends the programme, not one intake of it.
    pub fn ended(&self) -> bool {
        self.holds_until.is_none()
    }

    pub fn opens_at(&self) -> DateTime<Utc> {
        self.opens_at
    }

    /// The round decides from its opening until it lapses.
    pub fn decides(&self, now: DateTime<Utc>) -> bool {
        self.opens_at <= now && self.holds_until.is_none_or(|until| now < until)
    }

    /// Every moment the round changes a row.
    pub fn moments(&self) -> impl Iterator<Item = DateTime<Utc>> {
        [Some(self.opens_at), Some(self.closes_at), self.holds_until]
            .into_iter()
            .flatten()
    }

    pub fn on(&self, now: DateTime<Utc>) -> WindowState {
        if now < self.closes_at {
            WindowState::Open
        } else {
            StatedWindow::Closed {
                from: seoul_date(self.closes_at),
                until: self.holds_until.map(seoul_date),
            }
            .on(seoul_date(now))
        }
    }
}

static ROUNDS: LazyLock<Vec<Round>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("intake_rounds.json")).expect("reviewed intake rounds")
});

/// The reviewed round of `program` that `now` falls in: from its opening
/// until it lapses.
pub fn for_program(program: &Program, now: DateTime<Utc>) -> Option<&'static Round> {
    covering(program).find(|round| round.decides(now))
}

/// Every reviewed round of `program`, whatever the date.
pub fn covering(program: &Program) -> impl Iterator<Item = &'static Round> + '_ {
    let id = program.source_id.as_deref();
    ROUNDS
        .iter()
        .filter(move |round| id.is_some_and(|id| round.covers(program, id)))
}

/// The last reviewed round of `program` that no longer decides at `now`.
pub fn lapsed(program: &Program, now: DateTime<Utc>) -> Option<&'static Round> {
    let id = program.source_id.as_deref()?;
    ROUNDS
        .iter()
        .filter(|round| round.holds_until.is_some_and(|until| until <= now))
        .filter(|round| round.covers(program, id))
        .max_by_key(|round| round.closes_at)
}

/// The programme a source's row is a collected copy of, as a reviewer
/// recorded it ([`Round`] lists every copy), whatever the date: a number the
/// copies share.
pub fn programme(source_type: &str, source_id: Option<&str>) -> Option<usize> {
    let id = source_id?;
    ROUNDS.iter().position(|round| round.lists(source_type, id))
}

/// Every moment a round changes a row: a list computed before one does not
/// hold after it.
pub fn boundaries() -> impl Iterator<Item = DateTime<Utc>> {
    ROUNDS.iter().flat_map(Round::moments)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_act_by_their_dates_and_cite_an_official_page() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        for round in ROUNDS.iter() {
            assert!(round.opens_at < round.closes_at);
            assert!(round
                .holds_until
                .is_none_or(|until| round.closes_at < until));
            assert!(!round.period.is_empty() && !round.programs.is_empty());
            for notice in [&round.notice].into_iter().chain(&round.holds_notice) {
                let host = notice.url.split('/').nth(2).unwrap();
                assert!(host.ends_with(".go.kr"), "{host}");
                assert!(crate::source_policy::canonicalize_public_https_url(&notice.url).is_ok());
            }
        }
        let mut program = crate::structural::test_program("policy");
        program.source_type = "national_welfare".into();
        program.source_id = Some("national_welfare_WLF00003197".into());
        let state = |now: &str| for_program(&program, at(now)).map(|r| r.on(at(now)));
        assert_eq!(state("2026-11-23T00:00:00Z"), None);
        assert_eq!(state("2026-12-23T00:00:00Z"), Some(WindowState::Open));
        assert_eq!(state("2027-01-07T08:59:59Z"), Some(WindowState::Open));
        assert_eq!(state("2027-01-07T09:00:00Z"), Some(WindowState::Past));
        assert_eq!(state("2027-01-31T15:00:00Z"), None);
        // The same id under another source is another row.
        program.source_type = "gov_benefits".into();
        assert!(for_program(&program, at("2026-12-23T00:00:00Z")).is_none());
        assert_eq!(
            programme(&program.source_type, program.source_id.as_deref()),
            None
        );
        // The copies of one programme share its number.
        program.source_id = Some("GES000000120".into());
        let copy = programme(&program.source_type, program.source_id.as_deref());
        program.source_type = "national_welfare".into();
        program.source_id = Some("national_welfare_WLF00001060".into());
        assert!(
            copy.is_some() && copy == programme(&program.source_type, program.source_id.as_deref())
        );
    }
}
