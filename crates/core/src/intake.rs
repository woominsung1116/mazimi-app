//! When a programme takes applications: the one answer every feature reads.
//!
//! [`Evidence`] collects everything known of a row's intake once, and
//! [`Evidence::at`] weighs it at an instant. The strongest evidence decides:
//!
//! 1. the source closed the row, or a reviewed round covers it
//!    ([`intake_rounds`]);
//! 2. a badge in the source's own words ([`stated_window::closed_notice`]);
//! 3. the stored dates;
//! 4. the period field's text ([`stated_window::read`]);
//! 5. a labelled period elsewhere in the row's text ("모집기간: 5.4.~5.20.");
//! 6. the source's 상시 code.
//!
//! [`Phase::Closed`] needs proof, as [`StatedWindow`] does. Evidence that
//! contradicts what outranks it never closes a row: the state is
//! [`Phase::Unknown`] and no date is shown.
//!
//! An open state that no date supports ("상시신청", "연중") is only as good as
//! the rest of the row: once the year in the title is over ([`title_until`]),
//! or every period the text gives for the programme, it is unknown. Nothing
//! says the programme goes on, and nothing says it does not.
//!
//! A stored window that is a business period ([`Evidence::business_period`])
//! says nothing of when applications end. It gives no closing time, and once
//! it is over the row is unknown until [`held_until`], because the source
//! rewrites such rows weeks or months into the new year.
//!
//! 온통청년's period field ends on 31 December also where it only repeats the
//! project's year: 부산's row says "20260801 ~ 20261231", the intake ran for a
//! week in August. Such an end ([`Evidence::year_end`]) needs the row's own
//! text beside it, a project that ends on another day, or a period too short
//! to be a project's year; else the row is open without a date until then.
//!
//! The worker stores [`Evidence::timeline`] in `program_intakes`, and the view
//! `current_programs` picks the entry of `now()`: an opening or closing takes
//! effect without a refresh.

use crate::{
    intake_rounds::{self, Round},
    models::{Program, OPEN_PROGRAM_STATUSES},
    scholarship, seoul_date,
    stated_window::{self, After, StatedWindow, WindowState},
};
use chrono::{DateTime, Datelike, Days, Duration, Months, NaiveDate, NaiveTime, Utc};
use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

/// Bump when the reading changes: every stored timeline is computed again.
pub const RULES_VERSION: &str = "intake-14";

/// The `raw_payload` keys [`Evidence::of`] reads, for a query that does not
/// fetch whole payloads. `detail` is reduced to its `신청방법`.
pub const RAW_KEYS: &[&str] = &[
    "신청기한",
    "aplyYmd",
    "bizPrdBgngYmd",
    "bizPrdEndYmd",
    "bizPrdEtcCn",
    "수정일시",
    "lastMdfcnDt",
    "lastModYmd",
    "지원내용",
    "plcyAplyMthdCn",
    "plcySprtCn",
    "plcyExplnCn",
    "etcMttrCn",
    "운영기관명",
    "상품명",
    "모집시작일",
    "모집종료일",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Taking applications, as far as the evidence says.
    Open,
    /// A stated intake has not begun.
    Upcoming,
    /// Outside the months it names every year.
    OffSeason,
    /// Proven over.
    Closed,
    /// Nothing says, or the evidence disagrees.
    Unknown,
}

impl Phase {
    /// The stored form (`current_programs.intake_phase`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Upcoming => "upcoming",
            Self::OffSeason => "off_season",
            Self::Closed => "closed",
            Self::Unknown => "unknown",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        [
            Self::Open,
            Self::Upcoming,
            Self::OffSeason,
            Self::Closed,
            Self::Unknown,
        ]
        .into_iter()
        .find(|phase| phase.as_str() == stored)
    }
}

/// What decided the phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    ReviewedRound,
    StoredDate,
    StatedText,
    ProviderBadge,
}

impl Basis {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReviewedRound => "reviewed_round",
            Self::StoredDate => "stored_date",
            Self::StatedText => "stated_text",
            Self::ProviderBadge => "provider_badge",
        }
    }

    pub fn parse(stored: &str) -> Option<Self> {
        [
            Self::ReviewedRound,
            Self::StoredDate,
            Self::StatedText,
            Self::ProviderBadge,
        ]
        .into_iter()
        .find(|basis| basis.as_str() == stored)
    }
}

/// The intake of a programme at one instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Intake {
    pub phase: Phase,
    /// The start and end of the intake `phase` speaks of. Set only when the
    /// evidence gives a day: the one source of every shown date.
    pub opens_at: Option<DateTime<Utc>>,
    pub closes_at: Option<DateTime<Utc>>,
    pub basis: Option<Basis>,
    /// Open at any time, in the source's own words or code (상시).
    pub rolling: bool,
}

impl Intake {
    const UNKNOWN: Self = Self {
        phase: Phase::Unknown,
        opens_at: None,
        closes_at: None,
        basis: None,
        rolling: false,
    };

    fn new(phase: Phase, basis: Basis) -> Self {
        Self {
            phase,
            basis: Some(basis),
            ..Self::UNKNOWN
        }
    }

    fn dated(self, opens_at: Option<DateTime<Utc>>, closes_at: Option<DateTime<Utc>>) -> Self {
        Self {
            opens_at,
            closes_at,
            ..self
        }
    }

    /// Open only because the source marks the row 상시.
    fn is_badge_only(&self) -> bool {
        self.phase == Phase::Open && self.rolling && self.basis == Some(Basis::ProviderBadge)
    }

    /// Taking applications now, or not known to be closed: what a list of
    /// open programmes may hold.
    pub fn may_be_open(&self) -> bool {
        matches!(self.phase, Phase::Open | Phase::Unknown)
    }

    /// The `program_status` clients already read, for a published row stored
    /// with `stored`.
    pub fn program_status(&self, stored: &str) -> &'static str {
        match self.phase {
            Phase::Closed => "closed",
            Phase::Upcoming => "upcoming",
            Phase::Open if self.rolling => "always_open",
            _ if stored == "open" => "open",
            _ => "active",
        }
    }
}

/// 00:00 KST of `day`.
fn day_start(day: NaiveDate) -> DateTime<Utc> {
    day.and_time(NaiveTime::MIN).and_utc() - Duration::hours(9)
}

/// The last second of `day` in Korea, as the stored ends are written.
fn day_end(day: NaiveDate) -> DateTime<Utc> {
    day_start(day) + Duration::seconds(24 * 60 * 60 - 1)
}

/// Whether `start..=end` is a business year, or a business period to the end
/// of the year (`business`, the source's own): no time to apply in.
pub fn is_business_period(
    start: NaiveDate,
    end: NaiveDate,
    business: Option<(NaiveDate, NaiveDate)>,
) -> bool {
    stated_window::whole_years(start, end)
        || ((end.month(), end.day()) == (12, 31) && business == Some((start, end)))
}

/// Until when a row whose business period ended on `end` waits for its
/// source: the first of May after it. 온통청년 registers a year's programmes
/// from January to April.
pub fn held_until(end: NaiveDate) -> DateTime<Utc> {
    day_start(NaiveDate::from_ymd_opt(end.year() + 1, 5, 1).unwrap_or(end))
}

/// Whether a stored row (alias `a`) has no end that is over at `now`: a
/// business year is held after its last day (`intake_is_held` in SQL).
pub fn unexpired_sql(a: &str, now: &str) -> String {
    let end = format!("LEAST({a}.benefit_valid_until, {a}.deadline_at, {a}.application_end_at)");
    format!(
        "({end} IS NULL OR {end} > {now} OR intake_is_held({a}.program_type, \
         {a}.application_start_at, {end}, {a}.raw_payload, {now}))"
    )
}

/// 온통청년's own business period (`bizPrdBgngYmd`, `bizPrdEndYmd`).
pub fn stated_business_period(raw: &serde_json::Value) -> Option<(NaiveDate, NaiveDate)> {
    let day = |key: &str| NaiveDate::parse_from_str(raw.get(key)?.as_str()?.trim(), "%Y%m%d").ok();
    Some((day("bizPrdBgngYmd")?, day("bizPrdEndYmd")?))
}

/// Everything known of a row's intake, read once.
#[derive(Clone)]
pub struct Evidence {
    /// The source or an operator closed the row.
    closed: bool,
    /// The source's 상시 code.
    always: bool,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
    /// The stored window is a business period, and no text says it is when
    /// applications are taken.
    business: bool,
    /// The stored end is a 31 December nothing confirms: no day to apply by.
    year_end: bool,
    /// What the source says in its period field, or a badge.
    stated: StatedWindow,
    /// The period field says 상시.
    rolling: bool,
    /// The period field says something, whether it could be read or not.
    worded: bool,
    /// Labelled periods elsewhere in the text.
    labelled: Vec<StatedWindow>,
    /// Every labelled period, also a month's or one beside 상시, 수시 or a
    /// second round: too weak to close a row, enough to doubt an open state
    /// without a date.
    mentioned: Vec<StatedWindow>,
    /// The programme's own periods ("사업기간", "감면기간", "2026년"), as weak. Apart from the
    /// intake's: one that still runs says nothing for an intake that is over.
    own: Vec<StatedWindow>,
    /// The last day of the year the title names ([`title_until`]).
    title_until: Option<NaiveDate>,
    /// The end of the business period of an always-open row.
    business_end: Option<NaiveDate>,
    /// What the text of an always-open row says of its intake's time.
    said: Said,
    rounds: Vec<&'static Round>,
    /// The other sources' rows of the same programme ([`crate::copies`]).
    copies: Vec<Evidence>,
}

impl Evidence {
    pub fn of(p: &Program) -> Self {
        let raw = p.raw_payload.as_ref();
        let end = scholarship::for_program(p).map_or_else(
            || p.effective_deadline(),
            |r| r.limit(p.effective_deadline()),
        );
        let days = p
            .application_start_at
            .map(seoul_date)
            .zip(end.map(crate::deadline_date));
        let business = p.program_type != "corporate_benefit"
            && days.is_some_and(|(start, end)| {
                is_business_period(start, end, raw.and_then(stated_business_period))
            });
        let [labelled, mentioned, own] = if p.program_type == "corporate_benefit" {
            Default::default()
        } else {
            labelled_periods(p, days.map(|(start, _)| start.year()))
        };
        let confirmed = days.is_some_and(|(_, last)| {
            labelled.iter().any(|window| {
                matches!(window, StatedWindow::Dated { end: Some(end), end_day: true, .. } if *end == last)
            })
        });
        // 수시, 상시 or a second round beside the day does not take it back.
        let named = days.is_some_and(|(_, last)| {
            mentioned.iter().any(|window| {
                matches!(window, StatedWindow::Dated { end: Some(end), end_day: true, .. } if *end == last)
            })
        });
        let year_end = p.source_type == "youth_center"
            && days.is_some_and(|(first, last)| {
                (last.month(), last.day()) == (12, 31)
                    && (last - first).num_days() >= SHORT_PERIOD_DAYS
                    && !raw.is_some_and(|raw| repeats(raw, first, last))
                    && raw
                        .and_then(stated_business_period)
                        .is_none_or(|(_, end)| end == last)
            });
        let period = stated_period(p);
        let since_event = period.is_some_and(stated_window::since_event);
        Self {
            closed: p.program_status == "closed",
            always: p.program_status == "always_open",
            start: p.application_start_at,
            end,
            business: business && !confirmed,
            year_end: year_end && !confirmed && !named,
            stated: window(p),
            rolling: period.is_some_and(stated_window::always),
            worded: period.is_some_and(|text| !text.trim().is_empty()),
            labelled,
            mentioned,
            // Counted from the applicant's own event ("상해일로부터 3년"): the
            // year and the insured period say which events count, not until
            // when one claims.
            own: if since_event { Vec::new() } else { own },
            title_until: (p.program_type != "corporate_benefit" && !since_event)
                .then(|| title_until(&p.title))
                .flatten(),
            business_end: raw.and_then(business_end),
            said: if p.program_status == "always_open" {
                raw.map(|raw| said(raw, edited(p))).unwrap_or_default()
            } else {
                Said::default()
            },
            rounds: intake_rounds::covering(p).collect(),
            copies: Vec::new(),
        }
    }

    /// The evidence of a row and of the other rows of its programme.
    pub fn with_copies(self, copies: Vec<Evidence>) -> Self {
        Self { copies, ..self }
    }

    /// The intake at `now`. A row that says nothing itself, or only that its
    /// source marks it 상시, is closed while a copy's dated intake of this
    /// year is over and no copy has another. Only a dated intake counts:
    /// 온통청년 marks 구직급여 and 국민내일배움카드 closed, which never close.
    pub fn at(&self, now: DateTime<Utc>) -> Intake {
        let own = self.own_at(now);
        // A row that says it is open and is doubted is not silent.
        let said = self.said_at(now);
        let silent = !self.business && (said == Intake::UNKNOWN || said.is_badge_only());
        if !silent || self.copies.is_empty() {
            return own;
        }
        let copies: Vec<Intake> = self.copies.iter().map(|copy| copy.own_at(now)).collect();
        let another = copies.iter().any(|intake| {
            intake.basis != Some(Basis::ProviderBadge)
                && matches!(
                    intake.phase,
                    Phase::Open | Phase::Upcoming | Phase::OffSeason
                )
        });
        let over = copies
            .into_iter()
            .zip(&self.copies)
            .filter(|(intake, copy)| intake.phase == Phase::Closed && !copy.business)
            .filter_map(|(intake, _)| Some((intake.closes_at?, intake)))
            .max_by_key(|(closes, _)| *closes);
        match over {
            Some((closes, intake)) if !another => {
                if crate::deadline_date(closes).year() == seoul_date(now).year() {
                    intake
                } else {
                    // The next cycle: 상시 was not true of the last one.
                    Intake::UNKNOWN
                }
            }
            _ => own,
        }
    }

    fn own_at(&self, now: DateTime<Utc>) -> Intake {
        let intake = self.said_at(now);
        if self.doubted(&intake, now) {
            Intake::UNKNOWN
        } else {
            intake
        }
    }

    /// What the row says, before anything weaker doubts it.
    fn said_at(&self, now: DateTime<Utc>) -> Intake {
        let today = seoul_date(now);
        if self.closed {
            return Intake::new(Phase::Closed, Basis::ProviderBadge).dated(self.start, self.end);
        }
        if let Some(round) = self.round(now) {
            let dates = (Some(round.opens_at()), Some(round.closes_at));
            let phase = match round.on(now) {
                WindowState::Open => Phase::Open,
                _ => Phase::Closed,
            };
            return Intake::new(phase, Basis::ReviewedRound).dated(dates.0, dates.1);
        }
        if let StatedWindow::Closed { .. } = self.stated {
            if self.stated.on(today) == WindowState::Past {
                return Intake::new(Phase::Closed, Basis::ProviderBadge);
            }
        }
        if self.business {
            return self.business_at(now, today);
        }
        if self.start.is_some() || self.end.is_some() {
            self.stored_at(now, today)
        } else {
            self.stated_at(today)
        }
    }

    /// Whether the rest of the row speaks against an open `intake` that no
    /// date supports.
    fn doubted(&self, intake: &Intake, now: DateTime<Utc>) -> bool {
        let today = seoul_date(now);
        if intake.phase != Phase::Open
            || intake.basis == Some(Basis::ReviewedRound)
            || self.business
            || self.dated_open(today)
        {
            return false;
        }
        // A reviewer read dated rounds: 상시, as a mark or as the whole period,
        // was not true of them and is no evidence that the next one is open.
        let dated_rounds = self
            .rounds
            .iter()
            .any(|round| !round.ended() && round.closes_at <= now);
        (dated_rounds && intake.rolling)
            || self.mentioned_over(today)
            || self.title_until.is_some_and(|last| last < today)
    }

    /// A period the row states for its intake runs, also one in months:
    /// nothing weaker doubts it.
    fn dated_open(&self, today: NaiveDate) -> bool {
        (self.end.is_some() && !self.year_end)
            || [self.stated]
                .iter()
                .chain(&self.labelled)
                .chain(&self.mentioned)
                .chain(&self.said.windows)
                .any(|window| {
                    matches!(window, StatedWindow::Dated { .. })
                        && window.on(today) == WindowState::Open
                })
    }

    /// Every period the text gives for the intake, or every one for the
    /// programme, has ended. Also in the next cycle, where
    /// [`StatedWindow::on`] no longer calls it past: a new year is no proof
    /// that the programme goes on.
    ///
    /// Where the period field names the same months every year and those run,
    /// the dates of last year's round are over and say nothing against this
    /// one. A round of this season, or one of longer ago, does.
    fn mentioned_over(&self, today: NaiveDate) -> bool {
        let season = match self.stated {
            StatedWindow::Season(months) => season_start(months, today),
            _ => None,
        };
        let last_round = |end: NaiveDate| {
            season.is_some_and(|start| end < start && Some(end) >= start.checked_sub_months(YEAR))
        };
        [&self.mentioned, &self.own].into_iter().any(|periods| {
            let ends: Option<Vec<NaiveDate>> = periods
                .iter()
                .map(|window| match window {
                    StatedWindow::Dated { end, .. } => *end,
                    _ => None,
                })
                .collect();
            ends.and_then(|ends| ends.into_iter().max())
                .is_some_and(|last| last < today && !last_round(last))
        })
    }

    /// The reviewed round that decides at `now`: none once the source states
    /// an intake that starts after the round closed. The round was read
    /// before that intake was known. A programme that ended for good returns
    /// only by a new review.
    pub fn round(&self, now: DateTime<Utc>) -> Option<&'static Round> {
        let round = *self.rounds.iter().find(|round| round.decides(now))?;
        let later = !round.ended()
            && last_intake(self.stated, self.start, self.end)
                .is_some_and(|start| start > seoul_date(round.closes_at));
        (!later).then_some(round)
    }

    /// A labelled period says the intake is over, and none says otherwise.
    fn labelled_over(&self, today: NaiveDate) -> bool {
        !self.labelled.is_empty()
            && self
                .labelled
                .iter()
                .all(|window| window.on(today) == WindowState::Past)
    }

    fn business_at(&self, now: DateTime<Utc>, today: NaiveDate) -> Intake {
        let (Some(start), Some(end)) = (self.start, self.end) else {
            return Intake::UNKNOWN;
        };
        if now < start {
            // The source opens the row with its business period.
            Intake::new(Phase::Upcoming, Basis::StoredDate).dated(Some(start), None)
        } else if end > now {
            if self.labelled_over(today) || self.mentioned_over(today) {
                Intake::UNKNOWN
            } else {
                Intake::new(Phase::Open, Basis::StoredDate)
            }
        } else if now < held_until(crate::deadline_date(end)) {
            Intake::UNKNOWN
        } else {
            Intake::new(Phase::Closed, Basis::StoredDate)
        }
    }

    fn stored_at(&self, now: DateTime<Utc>, today: NaiveDate) -> Intake {
        let phase = if self.end.is_some_and(|end| end <= now) {
            Phase::Closed
        } else if self.start.is_some_and(|start| start > now) {
            Phase::Upcoming
        } else if self.labelled_over(today) {
            return Intake::UNKNOWN;
        } else {
            Phase::Open
        };
        let intake = Intake::new(phase, Basis::StoredDate);
        match phase {
            Phase::Open if self.year_end => intake,
            Phase::Upcoming if self.year_end => intake.dated(self.start, None),
            _ => intake.dated(self.start, self.end),
        }
    }

    /// A row without stored dates.
    fn stated_at(&self, today: NaiveDate) -> Intake {
        let over = self.labelled_over(today);
        match self.stated.on(today) {
            WindowState::Past => {
                let contradicted = self
                    .labelled
                    .iter()
                    .any(|w| matches!(w.on(today), WindowState::Open | WindowState::OffSeason));
                if contradicted {
                    Intake::UNKNOWN
                } else {
                    text(Phase::Closed, self.stated, today)
                }
            }
            WindowState::Open if over => Intake::UNKNOWN,
            WindowState::Open => Intake {
                rolling: self.rolling,
                ..text(Phase::Open, self.stated, today)
            },
            WindowState::OffSeason => match self.stated {
                StatedWindow::Dated {
                    start_day: true, ..
                } => text(Phase::Upcoming, self.stated, today),
                _ => Intake::new(Phase::OffSeason, Basis::StatedText),
            },
            // An unread period field or a 상시 code may speak of a later
            // intake: the label alone does not close such a row.
            WindowState::Unknown if over && (self.worded || self.always) => Intake::UNKNOWN,
            WindowState::Unknown if over => {
                let last = self.labelled.iter().copied().max_by_key(|w| match w {
                    StatedWindow::Dated { end, .. } => *end,
                    _ => None,
                });
                text(Phase::Closed, last.unwrap_or_default(), today)
            }
            WindowState::Unknown => {
                if let Some(open) = self
                    .labelled
                    .iter()
                    .find(|w| w.on(today) == WindowState::Open)
                {
                    return text(Phase::Open, *open, today);
                }
                if self.always
                    && self.business_end.is_none_or(|end| end >= today)
                    && !self.said.against_always(today)
                {
                    if let Some(round) = self.said.round(today) {
                        return text(Phase::Open, round, today);
                    }
                    return Intake {
                        rolling: true,
                        ..Intake::new(Phase::Open, Basis::ProviderBadge)
                    };
                }
                Intake::UNKNOWN
            }
        }
    }

    /// The moments other than a midnight at which the intake may change.
    fn moments(&self) -> impl Iterator<Item = DateTime<Utc>> + '_ {
        self.start
            .into_iter()
            .chain(self.end)
            .chain(self.rounds.iter().flat_map(|round| round.moments()))
            .chain(
                self.copies
                    .iter()
                    .flat_map(|copy| [copy.start, copy.end])
                    .flatten(),
            )
    }

    /// The intake now and every change in the next `days`, in order: the
    /// entry of an instant is the last one that starts at or before it.
    pub fn timeline(&self, now: DateTime<Utc>, days: u64) -> Timeline {
        let today = seoul_date(now);
        let first = day_start(today);
        let last = first + Duration::days(days as i64);
        let mut moments: Vec<DateTime<Utc>> = (0..=days)
            .filter_map(|n| today.checked_add_days(Days::new(n)))
            .map(day_start)
            .chain(self.moments())
            .filter(|at| (first..=last).contains(at))
            .collect();
        moments.sort_unstable();
        moments.dedup();
        let mut entries: Vec<(DateTime<Utc>, Intake)> = Vec::new();
        for at in moments {
            let intake = self.at(at);
            if entries.last().is_none_or(|(_, last)| *last != intake) {
                entries.push((at, intake));
            }
        }
        Timeline(entries)
    }
}

/// `phase` with the days `window` states. A month is no day.
fn text(phase: Phase, window: StatedWindow, today: NaiveDate) -> Intake {
    let intake = Intake::new(phase, Basis::StatedText);
    let StatedWindow::Dated {
        start,
        end,
        latest,
        after,
        start_day,
        end_day,
        ..
    } = window
    else {
        return intake;
    };
    // With another round ahead the last end is not this round's, and a
    // business year has no end to apply by.
    let one = start == latest || latest <= today;
    let whole = end.is_some_and(|end| stated_window::whole_years(start, end));
    let closes = end.filter(|_| end_day && one && after == After::Over && !whole);
    intake.dated(
        (start_day && start == latest && !whole).then(|| day_start(start)),
        closes.map(day_end),
    )
}

/// The intake of a programme now and at its next changes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Timeline(pub Vec<(DateTime<Utc>, Intake)>);

impl Timeline {
    pub fn at(&self, now: DateTime<Utc>) -> Option<Intake> {
        let next = self.0.partition_point(|(from, _)| *from <= now);
        next.checked_sub(1).map(|i| self.0[i].1)
    }
}

/// The dates a row's source gave, whatever its intake makes of them: what a
/// fingerprint of the notice is taken over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub struct SourceDates {
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub deadline: Option<DateTime<Utc>>,
    pub valid_until: Option<DateTime<Utc>>,
}

/// The stored timeline of a row read from `programs` (alias `p`), for
/// [`Program::apply_intake`]. The row's own evidence cannot replace it: a
/// silent row may be closed by its copies.
pub const STORED_SQL: &str =
    "(SELECT stored.intake FROM catalogue_programs stored WHERE stored.id = p.id) AS intake";

/// `current_programs.intake`: the stored timeline, one array per field, and
/// the dates the view's own replaced.
#[derive(Debug, Clone, Deserialize)]
pub struct StoredTimeline {
    from_at: Vec<DateTime<Utc>>,
    phases: Vec<String>,
    opens_at: Vec<Option<DateTime<Utc>>>,
    closes_at: Vec<Option<DateTime<Utc>>>,
    bases: Vec<Option<String>>,
    rolling: Vec<bool>,
    source: SourceDates,
}

impl StoredTimeline {
    fn new(timeline: &Timeline, source: SourceDates) -> Self {
        fn list<T>(timeline: &Timeline, value: impl Fn(&Intake) -> T) -> Vec<T> {
            timeline.0.iter().map(|(_, intake)| value(intake)).collect()
        }
        Self {
            from_at: timeline.0.iter().map(|(from, _)| *from).collect(),
            phases: list(timeline, |i| i.phase.as_str().to_owned()),
            opens_at: list(timeline, |i| i.opens_at),
            closes_at: list(timeline, |i| i.closes_at),
            bases: list(timeline, |i| i.basis.map(|b| b.as_str().to_owned())),
            rolling: list(timeline, |i| i.rolling),
            source,
        }
    }

    /// The intake this timeline gives for `now`: two timelines read at one
    /// instant differ only where the notice, or our reading of it, changed.
    pub fn at(&self, now: DateTime<Utc>) -> Option<Intake> {
        self.read()?.at(now)
    }

    /// The first instant it covers.
    pub fn from(&self) -> Option<DateTime<Utc>> {
        self.from_at.first().copied()
    }

    fn read(&self) -> Option<Timeline> {
        let entries = (0..self.from_at.len()).map(|i| {
            Some((
                self.from_at[i],
                Intake {
                    phase: Phase::parse(self.phases.get(i)?)?,
                    opens_at: *self.opens_at.get(i)?,
                    closes_at: *self.closes_at.get(i)?,
                    basis: self.bases.get(i)?.as_deref().and_then(Basis::parse),
                    rolling: *self.rolling.get(i)?,
                },
            ))
        });
        entries
            .collect::<Option<Vec<_>>>()
            .filter(|entries| !entries.is_empty())
            .map(Timeline)
    }
}

/// The intake of a loaded row at any instant: the stored timeline when the
/// row was read with it, else its own evidence.
#[derive(Clone)]
pub enum Schedule {
    Stored(Timeline),
    Read(Box<Evidence>),
}

impl Schedule {
    /// The moments at which the answer changes, as far as they are known.
    pub fn moments(&self) -> Vec<DateTime<Utc>> {
        match self {
            Self::Stored(timeline) => timeline.0.iter().map(|(from, _)| *from).collect(),
            Self::Read(evidence) => evidence.moments().collect(),
        }
    }

    pub fn of(p: &Program) -> Self {
        p.intake
            .as_ref()
            .and_then(|stored| stored.0.read())
            .map_or_else(|| Self::Read(Box::new(Evidence::of(p))), Self::Stored)
    }

    pub fn at(&self, now: DateTime<Utc>) -> Intake {
        match self {
            Self::Stored(timeline) => timeline.at(now).unwrap_or(Intake::UNKNOWN),
            Self::Read(evidence) => evidence.at(now),
        }
    }
}

impl Program {
    /// The programme's intake at `now` ([`Schedule`]).
    pub fn intake_at(&self, now: DateTime<Utc>) -> Intake {
        Schedule::of(self).at(now)
    }

    /// The dates the source gave ([`SourceDates`]).
    pub fn source_dates(&self) -> SourceDates {
        self.intake.as_ref().map_or(
            SourceDates {
                start: self.application_start_at,
                end: self.application_end_at,
                deadline: self.deadline_at,
                valid_until: self.benefit_valid_until,
            },
            |stored| stored.0.source,
        )
    }

    /// Put the intake at `now` in the fields clients read, as
    /// `current_programs` does, on a published row read from `programs` with
    /// [`STORED_SQL`].
    pub fn apply_intake(&mut self, now: DateTime<Utc>) {
        let published = OPEN_PROGRAM_STATUSES.contains(&self.program_status.as_str())
            || self.program_status == "upcoming";
        if self.program_type == "corporate_benefit" || !self.is_active || !published {
            return;
        }
        let timeline = match Schedule::of(self) {
            Schedule::Stored(timeline) => timeline,
            Schedule::Read(evidence) => evidence.timeline(now, 1),
        };
        let source = self.source_dates();
        let intake = timeline.at(now).unwrap_or(Intake::UNKNOWN);
        self.intake = Some(sqlx::types::Json(StoredTimeline::new(&timeline, source)));
        self.program_status = intake.program_status(&self.program_status).to_owned();
        self.application_start_at = intake.opens_at;
        if intake.closes_at.is_none() || intake.closes_at != self.effective_deadline() {
            self.application_end_at = intake.closes_at;
            self.deadline_at = None;
            self.benefit_valid_until = None;
        }
    }
}

/// The days before a deadline an alert goes out on.
pub const ALERT_DAYS: [i64; 3] = [7, 3, 1];

/// Whether a deadline alert can still go out for an intake that ends at
/// `closes_at`: an alert day is ahead, or is today before the last hourly
/// run (20:00 KST).
pub fn alert_can_fire(closes_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    closes_at.is_some_and(|end| {
        let left = crate::days_until(end, now);
        let last_run = day_start(seoul_date(now)) + Duration::hours(20);
        ALERT_DAYS
            .iter()
            .any(|day| left > *day || (left == *day && now < last_run))
    })
}

/// The source's own words for when a row without any stored deadline takes
/// applications.
pub fn stated_period(p: &Program) -> Option<&str> {
    if p.effective_deadline().is_some() {
        return None;
    }
    let key = match p.source_type.as_str() {
        "gov_benefits" => "신청기한",
        "youth_center" => "aplyYmd",
        _ => return None,
    };
    p.raw_payload.as_ref()?.get(key)?.as_str()
}

/// The day the source last edited the row ("20261028105048",
/// "2026-04-07 16:49:09").
fn edited(p: &Program) -> Option<NaiveDate> {
    let raw = p.raw_payload.as_ref()?;
    let text = ["수정일시", "lastMdfcnDt", "lastModYmd"]
        .iter()
        .find_map(|key| raw.get(key)?.as_str())?;
    let digits: String = text.chars().filter(char::is_ascii_digit).take(8).collect();
    NaiveDate::parse_from_str(&digits, "%Y%m%d").ok()
}

/// What the row's source says of its intake: that it is closed
/// ([`stated_window::closed_notice`]), else [`stated_window::read`] of its
/// [`stated_period`]. A badge closes the intake it was written about: not a
/// stored one that starts after it, nor one it cannot be dated against.
pub fn window(p: &Program) -> StatedWindow {
    let period = stated_period(p);
    let written = edited(p);
    let start = p.application_start_at.map(seoul_date);
    let another = match written {
        Some(written) => start.is_some_and(|start| start > written),
        None => start.is_some() || p.effective_deadline().is_some(),
    };
    let badge = (!another)
        .then(|| stated_window::closed_notice(&p.title, period.unwrap_or(""), written))
        .flatten();
    badge.unwrap_or_else(|| period.map_or(StatedWindow::Unknown, stated_window::read))
}

/// The start of the last intake the row's source states: in its period
/// sentence, else its own dates.
pub fn last_intake(
    stated: StatedWindow,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
) -> Option<NaiveDate> {
    if let StatedWindow::Dated { intake, .. } = stated {
        return intake;
    }
    let start = seoul_date(start?);
    let end = end.map(seoul_date);
    (!end.is_some_and(|end| stated_window::whole_years(start, end))).then_some(start)
}

/// The last day of the year a title names as the programme's: "2026년 구민
/// 안전보험", "2025~2026 …", "2026~27년 …", "2026학년도 …" (to the end of
/// February). A range of years is one period and ends with its last. The
/// latest one counts. None for a year that starts something ("2015년 12월
/// 이후", "2026년 신설", "2024~"), a birth year ("2006~2007년생"), or an age
/// group ("2030 청년").
fn title_until(title: &str) -> Option<NaiveDate> {
    // The end of a range in two digits needs its 년: "2026-12", "2026~30대".
    static YEARS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?x)(?:^|[^0-9]) (?P<year>20[0-9]{2}) (?P<unit>학년도|년도|년)?
              (?: \s*[~∼～〜–-]\s* ['’‘′]?
                  (?: (?P<to>20[0-9]{2}) (?P<to_unit>학년도|년도|년)?
                    | (?P<short>[0-9]{2}) (?P<short_unit>학년도|년도|년) ) )?
              (?P<rest>[^0-9]|$)",
        )
        .expect("static pattern")
    });
    static STARTS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[\s.]*[0-9]{1,2}\s*[월.](?:\s*[0-9]{1,2}\s*일?)?)?\s*(?:이후|부터|생|출생|이전|신설|개편|시행|[~∼～〜–-]\s*(?:[^0-9\s]|$))")
            .expect("static pattern")
    });
    // "2026년 12월~2월": into the next year.
    static WINTER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?P<from>[0-9]{1,2})월?\s*[~∼～〜–-]\s*(?P<to>[0-9]{1,2})월")
            .expect("static pattern")
    });
    let mut last = None;
    let mut from = 0;
    while let Some(found) = YEARS.captures_at(title, from) {
        let part = |names: [&str; 2]| names.iter().find_map(|name| found.name(name));
        let rest = found.name("rest").map_or(title.len(), |rest| rest.start());
        // The character after this year may stand before the next one.
        from = rest;
        let year: i32 = found["year"].parse().ok()?;
        let to = part(["to", "short"]).and_then(|to| to.as_str().parse::<i32>().ok());
        let ends = to.map(|to| if to < 100 { 2000 + to } else { to });
        let ends = ends.filter(|to| *to >= year);
        let unit = part(["to_unit", "short_unit"])
            .or(found.name("unit"))
            .map(|unit| unit.as_str());
        if (ends.is_none() && unit.is_none() && year % 10 == 0) || STARTS.is_match(&title[rest..]) {
            continue;
        }
        let ends = ends.unwrap_or(year);
        let month = |name: &str, found: &regex::Captures| found[name].parse::<u32>().ok();
        let winter = WINTER.captures(&title[rest..]).and_then(|months| {
            let (first, to) = (month("from", &months)?, month("to", &months)?);
            (to < first && to < 12).then_some(to)
        });
        let day = match (winter, unit) {
            (Some(to), _) => NaiveDate::from_ymd_opt(ends + 1, to + 1, 1)?.pred_opt(),
            (None, Some("학년도")) => NaiveDate::from_ymd_opt(ends + 1, 3, 1)?.pred_opt(),
            _ => NaiveDate::from_ymd_opt(ends, 12, 31),
        };
        last = last.max(day);
    }
    last
}

const YEAR: Months = Months::new(12);

/// The first day of the stretch of `months` (bit 0 is January) `today` lies
/// in, also over the new year ("11월 ~ 2월"). None outside them.
fn season_start(months: u16, today: NaiveDate) -> Option<NaiveDate> {
    let mut first = today.with_day(1)?;
    let runs = |day: NaiveDate| months & (1 << day.month0()) != 0;
    if !runs(first) {
        return None;
    }
    for _ in 1..12 {
        let before = first.checked_sub_months(Months::new(1))?;
        if !runs(before) {
            break;
        }
        first = before;
    }
    Some(first)
}

/// A stored period of at most this many days, both ends counted, is an intake:
/// no project's year is as short.
const SHORT_PERIOD_DAYS: i64 = 62;

/// The text gives both days of the stored period beside a word for the intake,
/// as "1/9~12/31. 상시접수" does, and not as the programme's own period. `bizPrdEtcCn` is that period.
fn repeats(raw: &serde_json::Value, first: NaiveDate, last: NaiveDate) -> bool {
    static RANGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?x)(?P<own>(?:사업|지원|운영|사용|이용|보장|보험)\s*기\s*간[^0-9]{0,8})?
              (?:(?P<y1>[0-9]{2,4})\s*[./년-]\s*)?(?P<m1>[0-9]{1,2})\s*[./월-]\s*(?P<d1>[0-9]{1,2})
              [\s.일]*(?:\([^()]{0,4}\))?\s*[~∼～〜–—-]\s*['’‘`]?
              (?:(?P<y2>[0-9]{2,4})\s*[./년-]\s*)?(?P<m2>[0-9]{1,2})\s*[./월-]\s*(?P<d2>[0-9]{1,2})",
        )
        .expect("static pattern")
    });
    static BEFORE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:신청|접수|모집)[^0-9\n]{0,12}$").expect("static pattern"));
    static AFTER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[^0-9\n]{0,12}(?:신청|접수|모집)").expect("static pattern"));
    ["plcyAplyMthdCn", "plcySprtCn", "plcyExplnCn", "etcMttrCn"]
        .into_iter()
        .filter_map(|key| raw.get(key)?.as_str())
        .flat_map(|text| RANGE.captures_iter(text).map(move |range| (text, range)))
        .any(|(text, range)| {
            let all = range.get(0).map_or(0..0, |all| all.range());
            let number = |name: &str| {
                range
                    .name(name)
                    .and_then(|n| n.as_str().parse::<u32>().ok())
            };
            let is = |[year, month, day]: [&str; 3], date: NaiveDate| {
                number(month) == Some(date.month())
                    && number(day) == Some(date.day())
                    && number(year).is_none_or(|year| year % 100 == date.year() as u32 % 100)
            };
            range.name("own").is_none()
                && (BEFORE.is_match(&text[..all.start]) || AFTER.is_match(&text[all.end..]))
                && is(["y1", "m1", "d1"], first)
                && is(["y2", "m2", "d2"], last)
        })
}

/// The end of the business period of a row the source calls 상시: weak
/// evidence, which takes the 상시 away and never closes the row.
fn business_end(raw: &serde_json::Value) -> Option<NaiveDate> {
    if let Some((_, end)) = stated_business_period(raw) {
        return Some(end);
    }
    static FIRST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(r"^\s*(?:\[[^\]\n]*\]\s*)?(?P<when>{WHEN})")).expect("static pattern")
    });
    let text = raw.get("bizPrdEtcCn")?.as_str()?;
    let window = over(text, None).or_else(|| {
        // Words follow it: "2026. 4 ~ 12월 매월 둘째주", "2026년 하반기".
        let when = FIRST.captures(text)?.name("when")?;
        own_period(when.as_str(), &text[when.end()..])
            .filter(|window| stated_window::last_year(text) <= window_end(window).map(|d| d.year()))
    })?;
    window_end(&window)
}

/// What a period of the programme is written in.
const WHEN: &str =
    r"['’‘`′]?[0-9](?:[0-9\s.,~∼～〜–—:/'’‘`′월일년초말부터-]|\([^()\n]{0,20}\))*(?:까지)?";

fn window_end(window: &StatedWindow) -> Option<NaiveDate> {
    match window {
        StatedWindow::Dated { end, .. } => *end,
        _ => None,
    }
}

/// `when` as a period with an end. One without a year takes `year`.
fn over(when: &str, year: Option<i32>) -> Option<StatedWindow> {
    // "8월 3일 ~ 31일": the same month.
    static SAME_MONTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"([0-9]{1,2}월)(\s*[0-9]{1,2}일\s*[~∼～〜–—-]\s*)([0-9]{1,2}일)")
            .expect("static pattern")
    });
    let when = SAME_MONTH.replace_all(when, "${1}${2}${1} ${3}");
    let mut window = stated_window::read(&when);
    if let (StatedWindow::Season(_), Some(year)) = (window, year) {
        window = stated_window::read(&format!("{year}년 {when}"));
    }
    matches!(
        window,
        StatedWindow::Dated {
            after: After::Over,
            end: Some(_),
            ..
        }
    )
    .then_some(window)
}

fn ranged(when: &str) -> bool {
    when.contains(['~', '∼', '～', '〜', '–', '—']) || when.ends_with("까지")
}

/// The programme's period `when`, `after` the words behind it: a range, or
/// years alone ("2026년", "2022년~2026년"), which last to the end of the last.
fn own_period(when: &str, after: &str) -> Option<StatedWindow> {
    // "2026. 3월(공고일) ~ 11월말": a note beside a date.
    static NOTE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\([^()]*\)?").expect("static pattern"));
    static YEARS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?x)^\s* (?P<from>20[0-9]{2}|['’‘`′][0-9]{2}) \s*[년도.]*
              (?:\s*[~∼～〜–—-]\s* ['’‘`′]?(?P<to>(?:20)?[0-9]{2}) \s*[년도.]*)? \s*$",
        )
        .expect("static pattern")
    });
    static GOES_ON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?:이후|이래|부터|시행|시작|개시|출시|신설|도입|현재|계속|~)")
            .expect("static pattern")
    });
    // "26.1~12월": no month is 26.
    static SHORT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*(2[0-9]\.\s*[0-9])").expect("static pattern"));
    let clean = |when: &str| {
        let when = NOTE.replace_all(when, "");
        SHORT.replace(&when, "20${1}").into_owned()
    };
    // Years alone end with their line: the next one starts with a number too.
    let (first, after) = match when.split_once('\n') {
        Some((first, _)) => (first, ""),
        None => (when, after),
    };
    let first = clean(first);
    let years = YEARS.captures(&first).filter(|_| !GOES_ON.is_match(after));
    if let Some(years) = years {
        let year = |name: &str| {
            let digits: String = years
                .name(name)?
                .as_str()
                .chars()
                .filter(char::is_ascii_digit)
                .collect();
            let year: i32 = digits.parse().ok()?;
            Some(if year < 100 { 2000 + year } else { year })
        };
        let from = year("from")?;
        let to = year("to").unwrap_or(from);
        return over(&format!("{from}. 1. 1. ~ {to}. 12. 31."), None);
    }
    let when = clean(when);
    ranged(&when).then(|| over(&when, None)).flatten()
}

/// What the text of a row says of when it takes applications, where nothing
/// but its source's 상시 code calls it open. Weak evidence, as
/// [`business_end`]: it takes the 상시 away and never closes the row.
#[derive(Clone, Default)]
struct Said {
    windows: Vec<StatedWindow>,
    /// The time is given elsewhere: by a notice, or for each part.
    elsewhere: bool,
    /// There is no intake: "2026년 신규 모집 없음", "미정", "2027년 예정".
    /// A planned start is one until the text changes, not until its year.
    none: bool,
    standing: bool,
    /// The last day of its events.
    event: Option<NaiveDate>,
    /// The year the business period begins in.
    begins: Option<i32>,
}

impl Said {
    /// The times it states that may be now.
    fn now(&self, today: NaiveDate) -> impl Iterator<Item = StatedWindow> + '_ {
        self.windows
            .iter()
            .copied()
            .filter(move |window| match window.on(today) {
                WindowState::Open => true,
                WindowState::Unknown => {
                    !matches!(window, StatedWindow::Dated { end: Some(end), .. } if *end < today)
                }
                WindowState::Past | WindowState::OffSeason => false,
            })
    }

    /// The round that is open now, where every time it states is one: months
    /// or an end, not a whole year.
    fn round(&self, today: NaiveDate) -> Option<StatedWindow> {
        let bounded = |window: &StatedWindow| match window {
            StatedWindow::Season(_) => true,
            StatedWindow::Dated {
                start,
                end: Some(end),
                ..
            } => !stated_window::whole_years(*start, *end),
            _ => false,
        };
        let round = self.now(today).next()?;
        (!self.standing && self.now(today).all(|window| bounded(&window))).then_some(round)
    }

    /// No time it states is now.
    fn against_always(&self, today: NaiveDate) -> bool {
        let told = self.elsewhere || !self.windows.is_empty();
        self.none
            || self.begins.is_some_and(|year| year > today.year())
            || (!self.standing
                && self.now(today).next().is_none()
                && (told || self.event.is_some_and(|day| day < today)))
    }
}

fn said(raw: &serde_json::Value, written: Option<NaiveDate>) -> Said {
    // "신청기간 : …", "(모집일정) …", "공지된 신청기간 내", to the end of the line.
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?P<told>공[지고]된\s*)?(?:신청|접수|모집|선발|공모)\s?(?:기간|기한|시기|일정)(?P<when>[^\n○ㅇ❍□※•]*)",
        )
        .expect("static pattern")
    });
    // The last day of an event: "일 시 : 2026. 10. 02.(금) 13:00",
    // "일시 : 2026. 3. 4. ~ 2027. 12. 31.".
    static EVENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"일\s*시\s*[:：]\s*(?P<year>20[0-9]{2})\s*[.년-]\s*(?P<month>[0-9]{1,2})\s*[.월-]\s*(?P<day>[0-9]{1,2})(?:[^~\n]{0,20}~\s*(?:(?P<to_year>20[0-9]{2})\s*[.년-]\s*)?(?P<to_month>[0-9]{1,2})\s*[.월-]\s*(?P<to_day>[0-9]{1,2}))?",
        )
        .expect("static pattern")
    });
    static ELSEWHERE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"공고|공지|상이|다르|달라").expect("static pattern"));
    static NONE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"모집\s*없음").expect("static pattern"));
    // "2027년 예정", "2028년 도입 목표", "27년 상반기 모집 예정": no other
    // number between the year and the plan.
    static PLANNED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[^0-9]*(20[0-9]{2})(?:\s*[년.]\s*[0-9]{1,2}\s*[월.])?[^0-9]*(?:예정|목표)")
            .expect("static pattern")
    });
    // A plan about something else: "2025년~계속(지원대상 확대 예정)". Only
    // where the year had begun when the source wrote it: "2027년 상시 모집
    // 예정" is a start, and today's year would turn it open by itself.
    static RUNNING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"계속|상시|연중|수시|(?:확대|마감|종료|소진).*(?:예정|목표)")
            .expect("static pattern")
    });
    static UNDECIDED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(?:미정|(?:정책\s*)?검토(?:\s*중)?)\s*$").expect("static pattern")
    });
    static INTAKE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"신청|접수|모집|선발|공고").expect("static pattern"));
    // "27년 상반기": in a period the number before 년 is a year.
    static SHORT_YEAR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(^|[^0-9])(2[0-9]년)").expect("static pattern"));
    let year = |when: &str| SHORT_YEAR.replace_all(when, "${1}20$2").into_owned();
    let planned = |text: &str| {
        PLANNED.captures(&year(text)).is_some_and(|captures| {
            let begun = written.is_some_and(|on| captures[1].parse().is_ok_and(|y| on.year() >= y));
            !(begun && RUNNING.is_match(text))
        })
    };
    let field = |key: &str| raw.get(key).and_then(|value| value.as_str());
    let mut out = Said::default();
    let mut event = None;
    let mut intake = |when: &str, told: bool| {
        let when = stated_window::without_denied(when);
        let when = when.as_str();
        out.standing |= stated_window::standing(when);
        out.elsewhere |= told || ELSEWHERE.is_match(when);
        out.none |= NONE.is_match(when) || planned(when);
        let window = stated_window::read(&year(when));
        if window != StatedWindow::Unknown {
            out.windows.push(window);
        }
    };
    for text in ["plcyAplyMthdCn", "plcySprtCn", "plcyExplnCn", "etcMttrCn"]
        .into_iter()
        .filter_map(field)
    {
        for captures in LABEL.captures_iter(text) {
            intake(&captures["when"], captures.name("told").is_some());
        }
        for captures in EVENT.captures_iter(text) {
            let part = |name: &str| captures.name(name)?.as_str().parse::<u32>().ok();
            let day = |year: Option<u32>, month: &str, day: &str| {
                NaiveDate::from_ymd_opt(year? as i32, part(month)?, part(day)?)
            };
            let first = day(part("year"), "month", "day");
            let last = day(part("to_year").or(part("year")), "to_month", "to_day");
            event = event.max(first).max(last);
        }
    }
    out.event = event;
    // The business period speaks of the intake in its words only, or when
    // the business is still to begin.
    if let Some(period) = field("bizPrdEtcCn") {
        if INTAKE.is_match(period) {
            intake(period, false);
        } else {
            out.none |= UNDECIDED.is_match(period) || planned(period);
            out.begins = stated_window::first_year(&year(period));
        }
    }
    out
}

/// The periods the row's text labels as its intake's, outside the period
/// field: "모집기간: '26.5.4.(월) ~ '26.5.20.(수)". Only a label with a
/// stated period directly after it counts. A period without a year takes
/// `year`, that of the stored dates.
///
/// The first list may close a row: only whole days, and none in a text that
/// speaks of several rounds or of an intake that is always on, where which of
/// them the label means is a guess. The second is every one found, the third
/// every period of the programme itself.
///
/// Where claims are counted from an accident ("사고일로부터 3년"), a cover's
/// period ("보험기간", "가입기간") says which accidents count, not until when
/// one claims. It is in no list, and the programme's own periods then doubt
/// nothing. Only an accident: "이사일로부터 3개월" beside "신청기간 : 2026" is an
/// intake of that year.
fn labelled_periods(p: &Program, year: Option<i32>) -> [Vec<StatedWindow>; 3] {
    static LABEL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?x)(?:신청|접수|모집|공모|가입) [\s-]* (?:기\s*간|기한|시기|일정)? [\s)\]:：]* [(]?
              (?P<when>['’‘`]?[0-9][0-9\s.,~∼～〜–—:/'’‘`()월화수목금토일년시분-]*(?:까지)?)",
        )
        .expect("static pattern")
    });
    // A period of the programme, or of a part of it: "사업기간", "감면기간",
    // "시기". It never closes a row.
    static OWN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(&format!(
            r"(?P<label>[가-힣]*\s?(?:기\s*간|시\s*기))(?P<beside>[은는]?[\s)\]:：]*)[(]?(?P<when>{WHEN})",
        ))
        .expect("static pattern")
    });
    static INTAKE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"신청|접수|모집|공모|가입").expect("static pattern"));
    // These are periods also without a mark after them ("사업기간 2026. 1. ~").
    static PLAIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:사업|지원|운영|사용|이용|보장|보험)\s*기\s*간$").expect("static pattern")
    });
    static LAST_DAY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:신청|접수|모집)\s*(?:중단|마감|종료)일\s*[:：]\s*(?P<day>['’‘0-9][0-9\s.년월-]*[0-9])")
            .expect("static pattern")
    });
    static SEVERAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[0-9]\s*차|추가\s*(?:모집|신청|접수)|상시|수시|연중|상반기|하반기|재공고|매년|매월|분기")
            .expect("static pattern")
    });
    // "사고발생일로부터 3년", "사고에 대해 발생일로부터 3년", "사고 발생 후 3년".
    static FROM_ACCIDENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:사고|상해)[^.\n]{0,10}(?:부터|후|기준)\s*[0-9]+\s*년")
            .expect("static pattern")
    });
    static COVER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:보험|보장|가입|해당)\s*기\s*간").expect("static pattern"));
    let raw = p.raw_payload.as_ref();
    let field = |key: &str| raw.and_then(|raw| raw.get(key)?.as_str());
    let texts: Vec<&str> = [
        p.summary.as_deref(),
        p.application_method.as_deref(),
        field("지원내용"),
        field("plcyAplyMthdCn"),
        field("plcySprtCn"),
        field("plcyExplnCn"),
        field("etcMttrCn"),
        raw.and_then(|raw| raw.pointer("/detail/신청방법")?.as_str()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let several = texts.iter().any(|text| SEVERAL.is_match(text));
    let from_accident = texts
        .iter()
        .copied()
        .chain(stated_period(p))
        .any(|text| FROM_ACCIDENT.is_match(text));
    let is_cover = |label: &str| from_accident && COVER.is_match(label);
    let mut covered = false;
    let [mut closing, mut mentioned, mut own] = [const { Vec::new() }; 3];
    for text in texts {
        for captures in LABEL.captures_iter(text) {
            if is_cover(&captures[0]) {
                covered = true;
                continue;
            }
            let when = &captures["when"];
            // "~ 11. 24.(월) / 3주간", "~ 12. 4. 수시 접수": up to the last date.
            let dates = when.trim_end_matches(|c| !matches!(c, '.' | ')' | '월' | '일'));
            let whole = over(when, year);
            if let Some(window) = whole.filter(|window| {
                !several && matches!(window, StatedWindow::Dated { end_day: true, .. })
            }) {
                closing.push(window);
            }
            // One month alone may be the busy one ("집중신청: 24년 7월").
            if ranged(when) {
                mentioned.extend(whole.or_else(|| over(dates, year)));
            }
        }
        for captures in OWN.captures_iter(text) {
            let label = &captures["label"];
            if !(PLAIN.is_match(label)
                || captures["beside"].contains([':', '：', ')', ']', '은', '는']))
            {
                continue;
            }
            if is_cover(label) {
                covered = true;
                continue;
            }
            let after = captures.get(0).map_or("", |all| &text[all.end()..]);
            let period = own_period(&captures["when"], after);
            if INTAKE.is_match(label) {
                mentioned.extend(period);
            } else {
                own.extend(period);
            }
        }
        for captures in LAST_DAY.captures_iter(text) {
            mentioned.extend(over(&format!("~ {}", &captures["day"]), year));
        }
    }
    if covered {
        own.clear();
    }
    [closing, mentioned, own]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn at(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    /// A stored row; `fields` overrides the defaults.
    fn row(fields: Value) -> Program {
        let mut row = json!({
            "id": uuid::Uuid::nil(), "program_type": "policy", "source_type": "youth_center",
            "title": "사업", "program_status": "active", "is_active": true,
            "created_at": "2026-09-23T00:00:00Z", "updated_at": "2026-09-23T00:00:00Z",
        });
        for (key, value) in fields.as_object().unwrap() {
            row[key] = value.clone();
        }
        serde_json::from_value(row).unwrap()
    }

    fn phase(p: &Program, now: &str) -> Phase {
        Evidence::of(p).at(at(now)).phase
    }

    const TODAY: &str = "2026-12-24T03:00:00Z";
    const BEFORE: &str = "2026-12-31T14:59:00Z"; // 23:59 KST
    const AFTER: &str = "2026-12-31T15:10:00Z"; // 00:10 KST

    /// 청년내일저축계좌: no stored date, the intake is in the summary.
    #[test]
    fn a_labelled_period_in_the_summary_closes_the_row() {
        let p = row(json!({
            "source_type": "national_welfare", "source_id": "x", "title": "청년내일저축계좌",
            "summary": "자산형성을 지원합니다. (2026년 모집기간: '26.5.4.(월) ~ '26.5.20.(수))",
        }));
        let intake = Evidence::of(&p).at(at(TODAY));
        assert_eq!(
            (intake.phase, intake.basis),
            (Phase::Closed, Some(Basis::StatedText))
        );
        assert_eq!(intake.closes_at, Some(at("2026-05-20T14:59:59Z")));
        assert_eq!(phase(&p, "2026-05-10T03:00:00Z"), Phase::Open);
    }

    /// 울산 청년 월세 지원: the application period is the business year.
    #[test]
    fn a_business_year_is_no_deadline() {
        let p = row(json!({
            "title": "청년 월세 지원", "summary": "○ 사업기간 : ’26. 1. ~ 12.",
            "application_start_at": "2025-12-31T15:00:00Z", "application_end_at": "2026-12-31T14:59:59Z",
            "raw_payload": {"aplyYmd": "20260101 ~ 20261231", "bizPrdBgngYmd": "20260101", "bizPrdEndYmd": "20261231"},
        }));
        let intake = Evidence::of(&p).at(at(TODAY));
        assert_eq!((intake.phase, intake.closes_at), (Phase::Open, None));
        assert_eq!(phase(&p, BEFORE), Phase::Open);
        assert_eq!(phase(&p, AFTER), Phase::Unknown);
        assert_eq!(phase(&p, "2027-04-30T14:59:59Z"), Phase::Unknown);
        assert_eq!(phase(&p, "2027-04-30T15:00:00Z"), Phase::Closed);
    }

    #[test]
    fn a_december_end_beside_the_project_year_is_no_deadline() {
        let p = |biz: &str, end: &str| {
            row(json!({
                "application_start_at": "2026-02-28T15:00:00Z", "application_end_at": end,
                "raw_payload": {"bizPrdBgngYmd": biz, "bizPrdEndYmd": "20261231"},
            }))
        };
        assert_eq!(
            phase(&p("20260301", "2026-12-31T14:59:59Z"), AFTER),
            Phase::Unknown
        );
        // 서귀포 응시료, 익산 주택구입: another start than the project's.
        let own = p("20260101", "2026-12-31T14:59:59Z");
        assert_eq!(Evidence::of(&own).at(at(TODAY)).closes_at, None);
        assert_eq!(phase(&own, BEFORE), Phase::Open);
        assert_eq!(phase(&own, AFTER), Phase::Closed);
        assert_eq!(
            phase(&p("20260301", "2026-11-30T14:59:59Z"), TODAY),
            Phase::Closed
        );
    }

    /// 부산 중개보수 및 이사비: "20260801 ~ 20261231" was entered in May, the
    /// intake ran from 18 to 24 August.
    #[test]
    fn a_year_end_nothing_confirms_is_no_deadline() {
        let p = |raw: Value| {
            row(json!({
                "application_start_at": "2026-07-31T15:00:00Z", "application_end_at": "2026-12-31T14:59:59Z",
                "raw_payload": raw,
            }))
        };
        for raw in [
            json!({"bizPrdBgngYmd": "        ", "bizPrdEndYmd": "        ", "bizPrdEtcCn": "상시"}),
            // The project ends that day too.
            json!({"bizPrdBgngYmd": "20260209", "bizPrdEndYmd": "20261231"}),
        ] {
            let p = p(raw);
            let intake = Evidence::of(&p).at(at(TODAY));
            assert_eq!(
                (intake.phase, intake.opens_at, intake.closes_at),
                (Phase::Open, None, None)
            );
            assert_eq!(phase(&p, "2026-07-01T03:00:00Z"), Phase::Upcoming);
            assert_eq!(phase(&p, BEFORE), Phase::Open);
            assert_eq!(phase(&p, AFTER), Phase::Closed);
        }
        // The text names another intake.
        let another = p(json!({"plcyAplyMthdCn": "신청기간 : 2026. 8. 18. ~ 8. 24. 18:00"}));
        assert_eq!(phase(&another, TODAY), Phase::Unknown);
    }

    /// 삼척 청년몰: the text gives the same day. 영월 주거비: the project ends
    /// on another day, so the date is the intake's own.
    #[test]
    fn a_confirmed_or_separate_year_end_keeps_its_date() {
        for (source, raw) in [
            (
                "youth_center",
                json!({"plcyAplyMthdCn": "◦ (신청서접수) 2026. 8. 31.(월) ~ 12. 31.(목)\n◦ 상시 상담"}),
            ),
            (
                "youth_center",
                json!({"bizPrdBgngYmd": "20260202", "bizPrdEndYmd": "20270202"}),
            ),
            // 제주 대출이자: the label follows the days.
            (
                "youth_center",
                json!({"bizPrdBgngYmd": "20260101", "bizPrdEndYmd": "20261231",
                    "plcyAplyMthdCn": "※ 연월세 이자지원(8/1~12/31. 상시접수)\n※ 전세자금(1차 종료/ 2차 5~6월 예정)"}),
            ),
            // Read from the source's own sentence.
            (
                "gov_benefits",
                json!({"신청기한": "2026. 8. 1. ~ 2026. 12. 31."}),
            ),
        ] {
            let p = row(json!({
                "source_type": source, "raw_payload": raw,
                "application_start_at": "2026-07-31T15:00:00Z", "application_end_at": "2026-12-31T14:59:59Z",
            }));
            let intake = Evidence::of(&p).at(at(TODAY));
            assert_eq!(
                (intake.phase, intake.closes_at),
                (Phase::Open, p.application_end_at)
            );
        }
    }

    /// The two days say nothing as the project's period, in another year or
    /// from another start.
    #[test]
    fn a_year_end_repeated_for_something_else_is_no_deadline() {
        for raw in [
            json!({"plcySprtCn": "○ 사업기간 : 2026. 8. 1. ~ 12. 31."}),
            json!({"plcySprtCn": "○ 지원 기간(2026.8.1.~2026.12.31.)"}),
            json!({"bizPrdEtcCn": "2026.8.1. ~ 2026.12.31."}),
            json!({"plcyAplyMthdCn": "(2025. 8. 1. ~ 12. 31. 접수분 지급 완료)"}),
            json!({"plcyAplyMthdCn": "(9/1~12/31. 방문)"}),
            json!({"plcyExplnCn": "교육기간 : 2026. 8. 1. ~ 12. 31."}),
            json!({"plcyExplnCn": "사업기간 : (1차) 2026. 8. 1. ~ 12. 31."}),
        ] {
            let p = row(json!({
                "raw_payload": raw,
                "application_start_at": "2026-07-31T15:00:00Z", "application_end_at": "2026-12-31T14:59:59Z",
            }));
            assert_eq!(Evidence::of(&p).at(at(TODAY)).closes_at, None, "{raw}");
        }
    }

    /// 서귀포 스타트업베이 takes applications in December for the next year: a
    /// period of two months at most is no project's year.
    #[test]
    fn a_short_period_to_the_year_end_keeps_its_date() {
        for year in [2026, 2027] {
            let p = |start: &str| {
                row(json!({
                    "application_start_at": format!("{year}-{start}T15:00:00Z"),
                    "application_end_at": format!("{year}-12-31T14:59:59Z"),
                    "raw_payload": {"bizPrdBgngYmd": format!("{year}0101"), "bizPrdEndYmd": format!("{year}1231")},
                }))
            };
            let closes = |start: &str| {
                let p = p(start);
                let intake = Evidence::of(&p).at(at(&format!("{year}-12-24T03:00:00Z")));
                assert_eq!(intake.phase, Phase::Open);
                intake
                    .closes_at
                    .map(|end| end == p.application_end_at.unwrap())
            };
            assert_eq!(closes("11-30"), Some(true));
            assert_eq!(closes("10-30"), Some(true)); // 31 October: 62 days
            assert_eq!(closes("10-29"), None);
        }
    }

    /// 부산's page: applications from 18 August 10:00 to 24 August 18:00.
    #[test]
    fn the_moving_cost_round_of_busan_is_over() {
        for (source, id, end) in [
            (
                "youth_center",
                "20260513005400213198",
                json!("2026-12-31T14:59:59Z"),
            ),
            ("local_welfare", "local_welfare_WLF00006513", Value::Null),
        ] {
            let p = row(json!({
                "source_type": source, "source_id": id,
                "application_start_at": end.as_str().map(|_| "2026-07-31T15:00:00Z"), "application_end_at": end,
            }));
            assert_eq!(phase(&p, "2026-08-24T08:59:00Z"), Phase::Open);
            assert_eq!(phase(&p, "2026-08-24T09:00:00Z"), Phase::Closed);
            assert_eq!(phase(&p, TODAY), Phase::Closed);
            assert_ne!(phase(&p, AFTER), Phase::Open);
        }
    }

    /// 영월 양봉, 동래 교복: the period field names the months of every year,
    /// the text the days of last year's round.
    #[test]
    fn last_years_round_does_not_doubt_a_season_that_runs() {
        let p = |title: &str, months: &str, text: &str| {
            row(json!({
                "source_type": "gov_benefits", "title": title,
                "raw_payload": {"신청기한": months, "지원내용": text},
            }))
        };
        let bees = p(
            "양봉산업 육성",
            "1월 중",
            "4. 신청기간: 2026. 1. ~ 2.(매년 연초 추진계획 공고)",
        );
        assert_eq!(phase(&bees, TODAY), Phase::OffSeason);
        assert_eq!(phase(&bees, AFTER), Phase::Open);
        assert_eq!(phase(&bees, "2027-02-01T03:00:00Z"), Phase::OffSeason);
        let uniform = p(
            "교복구입비",
            "매년 3~11월",
            "□ 신청기간: 2026. 3. 3.(화) ~ 11. 30.(월)",
        );
        assert_eq!(phase(&uniform, "2027-03-02T03:00:00Z"), Phase::Open);
        // A round of this season that is over, and a project of years ago.
        let spring = p("교복구입비", "매년 3~11월", "모집기간: 2026. 3. ~ 4.");
        assert_eq!(phase(&spring, "2026-05-12T03:00:00Z"), Phase::Unknown);
        assert_eq!(phase(&spring, "2027-03-02T03:00:00Z"), Phase::Open);
        let project = p(
            "교복구입비",
            "매년 3~11월",
            "사업기간: 2021. 1. ~ 2023. 12.",
        );
        assert_eq!(phase(&project, "2024-03-02T03:00:00Z"), Phase::Open);
        assert_eq!(phase(&project, "2027-03-02T03:00:00Z"), Phase::Unknown);
        // A season over the new year is one season.
        let winter = p("난방비", "11월 ~ 2월", "모집기간: 2026. 11. ~ 12.");
        assert_eq!(phase(&winter, "2026-12-10T03:00:00Z"), Phase::Open);
        assert_eq!(phase(&winter, "2027-01-10T03:00:00Z"), Phase::Unknown);
        assert_eq!(phase(&winter, "2027-11-10T03:00:00Z"), Phase::Open);
        // A year in the title is that year's programme.
        let titled = p("2026년 교복구입비", "매년 3~11월", "");
        assert_eq!(phase(&titled, "2027-03-02T03:00:00Z"), Phase::Unknown);
        // Any time is no season.
        let always = p("이사비", "상시신청", "사업기간: 2026. 1. ~ 12.");
        assert_eq!(phase(&always, AFTER), Phase::Unknown);
    }

    /// 대전 결혼장려금, 한방난임: the text says applications end that day.
    #[test]
    fn a_confirmed_year_end_closes() {
        for (key, said) in [
            (
                "지원내용",
                json!("○ 접수기간 : 2026. 1. 1. ~ 2026. 12. 31.※ 혼인신고 후 1년 이내"),
            ),
            (
                "detail",
                json!({"신청방법": "- 신청기간: '26.1.1. ~ 12.31까지 \r\n - 지원인원: 25명"}),
            ),
        ] {
            let mut raw = json!({});
            raw[key] = said;
            let p = row(json!({
                "source_type": "gov_benefits", "raw_payload": raw,
                "application_start_at": "2025-12-31T15:00:00Z", "application_end_at": "2026-12-31T14:59:59Z",
            }));
            let intake = Evidence::of(&p).at(at(TODAY));
            assert_eq!(
                (intake.phase, intake.closes_at),
                (Phase::Open, p.application_end_at)
            );
            assert_eq!(phase(&p, BEFORE), Phase::Open);
            assert_eq!(phase(&p, AFTER), Phase::Closed);
        }
    }

    /// 드림링크: the business year is open, the text says March. Neither wins.
    #[test]
    fn contradictory_evidence_is_unknown() {
        let method = "참여대학: 잡아바어플라이(apply.jobaba.net) 신청(3. 18.~3.31.)";
        let p = row(json!({
            "application_method": method,
            "raw_payload": {"plcyAplyMthdCn": method},
            "application_start_at": "2025-12-31T15:00:00Z", "application_end_at": "2026-12-31T14:59:59Z",
        }));
        assert_eq!(phase(&p, TODAY), Phase::Unknown);
        let always = row(json!({
            "source_type": "gov_benefits", "raw_payload": {"신청기한": "상시신청"},
            "summary": "모집기간: 2026.5.4. ~ 2026.5.20.",
        }));
        assert_eq!(phase(&always, TODAY), Phase::Unknown);
    }

    /// 대전 유급병가: the period field cannot be read. 광주 남구 증명사진: the
    /// source's code is 상시. The label may be last round's.
    #[test]
    fn a_label_does_not_close_against_an_unread_field_or_a_code() {
        let unread = row(json!({
            "source_type": "gov_benefits",
            "raw_payload": {
                "신청기한": "2025. 3. 4. ~ 2026. 6. 30. (예산소진 시까지) / 신청기한: 퇴원일로부터 6개월 이내",
                "지원내용": "신청기간) 2025. 3. 4. ~ 2026. 6. 30.",
            },
        }));
        assert_eq!(phase(&unread, TODAY), Phase::Unknown);
        let code = row(json!({
            "program_status": "always_open",
            "summary": "신청기간: 2026. 7. 27. ~ 12. 18.    ※ 예산 소진 시 조기 종료",
        }));
        assert_eq!(phase(&code, TODAY), Phase::Unknown);
    }

    /// "계획 없음" closes the year it names; "신청불필요" closes nothing.
    #[test]
    fn no_plan_for_a_year_closes_that_year_only() {
        let p = |text: &str| {
            row(
                json!({"source_type": "gov_benefits", "raw_payload": {"신청기한": text, "수정일시": "20261028105048"}}),
            )
        };
        let none = p("2026년 신규모집 계획 없음");
        assert_eq!(phase(&none, TODAY), Phase::Closed);
        assert_eq!(phase(&none, AFTER), Phase::Unknown);
        assert_eq!(phase(&p("신청불필요"), TODAY), Phase::Unknown);
    }

    /// Only a stated day makes a row "upcoming".
    #[test]
    fn a_future_year_is_not_an_opening() {
        let p = |text: &str| {
            row(json!({"source_type": "gov_benefits", "raw_payload": {"신청기한": text}}))
        };
        assert_eq!(
            phase(&p("'27년도 신규과제 지원 없음('28년도 종료 사업)"), TODAY),
            Phase::OffSeason
        );
        let opens = Evidence::of(&p("2027년 1월 1일 ~")).at(at(TODAY));
        assert_eq!(
            (opens.phase, opens.opens_at),
            (Phase::Upcoming, Some(at("2026-12-31T15:00:00Z")))
        );
        assert_eq!(phase(&p("2027년 1월 1일 ~"), AFTER), Phase::Open);
    }

    /// A round among several, or one of a yearly intake, proves nothing.
    #[test]
    fn one_round_of_several_does_not_close() {
        for text in [
            "1차 모집기간: 2026.5.4. ~ 2026.5.20. / 2차 추후 공고",
            "매년 5월 모집 (모집기간: 2026.5.4. ~ 2026.5.20.)",
            "사업기간: 2026.5.4. ~ 2026.5.20.",
            "모집기간: 2026.5.4. ~ 예산 소진시까지",
        ] {
            let p = row(json!({"source_type": "national_welfare", "summary": text}));
            assert_eq!(phase(&p, TODAY), Phase::Unknown, "{text}");
        }
    }

    #[test]
    fn an_always_open_code_with_a_business_period_over_is_unknown() {
        let p = |end: &str| {
            row(
                json!({"program_status": "always_open", "raw_payload": {"bizPrdBgngYmd": "20260101", "bizPrdEndYmd": end}}),
            )
        };
        let open = Evidence::of(&p("20261231")).at(at(TODAY));
        assert_eq!((open.phase, open.rolling), (Phase::Open, true));
        assert_eq!(phase(&p("20261231"), AFTER), Phase::Unknown);
        assert_eq!(phase(&p("20251231"), TODAY), Phase::Unknown);
    }

    /// 국가장학금: the reviewed round gives the day everywhere.
    #[test]
    fn a_reviewed_round_gives_the_dates() {
        let p = row(json!({
            "source_type": "national_welfare", "source_id": "national_welfare_WLF00003197",
            "program_type": "scholarship", "title": "국가장학금(Ⅰ, Ⅱ유형)", "provider_name": "교육부",
        }));
        let intake = Evidence::of(&p).at(at(TODAY));
        assert_eq!(
            (intake.phase, intake.basis),
            (Phase::Open, Some(Basis::ReviewedRound))
        );
        assert_eq!(
            intake.closes_at.map(crate::deadline_date),
            NaiveDate::from_ymd_opt(2027, 1, 7)
        );
        assert_eq!(phase(&p, "2027-01-07T09:00:00Z"), Phase::Closed);
        assert_eq!(phase(&p, "2027-02-02T00:00:00Z"), Phase::Unknown);
    }

    #[test]
    fn the_timeline_answers_as_the_evidence_does() {
        let p = row(json!({
            "application_start_at": "2026-12-26T01:00:00Z", "application_end_at": "2027-01-05T09:00:00Z",
        }));
        let evidence = Evidence::of(&p);
        let timeline = evidence.timeline(at(TODAY), 30);
        assert_eq!(timeline.0.len(), 3);
        for hour in 0..30 * 24 {
            let now = at(TODAY) + Duration::hours(hour);
            assert_eq!(timeline.at(now), Some(evidence.at(now)), "{now}");
        }
    }

    /// A row read from `programs` shows what the view shows, twice too, and
    /// keeps the dates its fingerprints were taken over.
    #[test]
    fn an_applied_intake_is_stable() {
        let raw = row(json!({
            "application_start_at": "2025-12-31T15:00:00Z", "application_end_at": "2026-12-31T14:59:59Z",
            "raw_payload": {"aplyYmd": "20260101 ~ 20261231"},
        }));
        for now in [BEFORE, AFTER] {
            let mut p = raw.clone();
            let expected = raw.intake_at(at(now));
            for _ in 0..2 {
                p.apply_intake(at(now));
                assert_eq!(p.intake_at(at(now)), expected);
                assert_eq!(
                    (p.program_status.as_str(), p.effective_deadline()),
                    ("active", None)
                );
                assert_eq!(p.source_dates(), raw.source_dates());
            }
        }
    }

    #[test]
    fn an_alert_needs_a_day_ahead() {
        let end = Some(at("2027-01-07T09:00:00Z"));
        assert!(alert_can_fire(end, at(TODAY)));
        assert!(alert_can_fire(end, at("2027-01-06T10:59:00Z")));
        assert!(!alert_can_fire(end, at("2027-01-06T11:00:00Z")));
        assert!(!alert_can_fire(end, at("2027-01-08T00:00:00Z")));
        assert!(!alert_can_fire(None, at(TODAY)));
    }

    #[test]
    fn a_month_is_not_shown_as_a_day() {
        let p = |text: &str| {
            row(json!({"source_type": "gov_benefits", "raw_payload": {"신청기한": text}}))
        };
        let month = Evidence::of(&p("2026년 3월 ~ 2027년 2월")).at(at(TODAY));
        assert_eq!((month.phase, month.closes_at), (Phase::Open, None));
    }

    /// 청년내일저축계좌: 인천's row is only marked 상시. The reviewed round
    /// closes it, and after the round lapses the mark opens nothing.
    #[test]
    fn a_reviewed_round_outlasts_the_mark_of_an_always_open_row() {
        let p = row(json!({
            "source_id": "20260406005400212495", "title": "청년내일저축계좌",
            "program_status": "always_open", "raw_payload": {"bizPrdEtcCn": "20265. 1. ~ 12."},
        }));
        assert_eq!(phase(&p, "2026-05-10T03:00:00Z"), Phase::Open);
        assert_eq!(phase(&p, TODAY), Phase::Closed);
        assert_eq!(phase(&p, BEFORE), Phase::Closed);
        assert_eq!(phase(&p, AFTER), Phase::Unknown);
    }

    /// 청년월세: the plan for 2027 takes applications from March, tentatively.
    #[test]
    fn the_monthly_rent_round_holds_until_march_and_shows_no_opening() {
        let p = row(json!({"source_id": "20261030005400214649", "program_status": "always_open"}));
        for now in [AFTER, "2027-02-28T14:59:00Z"] {
            let intake = Evidence::of(&p).at(at(now));
            assert_eq!(intake.phase, Phase::Closed, "{now}");
            assert!(intake.opens_at.is_none_or(|opens| opens < at(TODAY)));
        }
        assert_eq!(phase(&p, "2027-02-28T15:00:00Z"), Phase::Unknown);
        // 당진시's row of the same round says 상시신청 in its period field.
        let p = row(json!({
            "source_type": "gov_benefits", "source_id": "568000000347",
            "raw_payload": {"신청기한": "상시신청"},
        }));
        assert_eq!(phase(&p, AFTER), Phase::Closed);
        assert_eq!(phase(&p, "2027-02-28T15:00:00Z"), Phase::Unknown);
    }

    /// 예비창업패키지: 보조금24 says "공고 확인", 온통청년 the days.
    #[test]
    fn a_dated_closure_reaches_a_silent_copy_only() {
        let gov = |deadline: &str| {
            Evidence::of(&row(json!({
                "source_type": "gov_benefits", "title": "예비창업패키지",
                "raw_payload": {"신청기한": deadline},
            })))
        };
        let youth = |fields: Value| Evidence::of(&row(fields));
        let over = || {
            youth(json!({
                "program_status": "closed", "is_active": false,
                "application_start_at": "2026-03-05T15:00:00Z",
                "application_end_at": "2026-03-26T14:59:59Z",
            }))
        };
        let phase = |own: Evidence, copies: Vec<Evidence>, now: &str| {
            own.with_copies(copies).at(at(now)).phase
        };
        let closed = gov("공고 확인").with_copies(vec![over()]).at(at(TODAY));
        assert_eq!(closed.phase, Phase::Closed);
        assert_eq!(closed.closes_at, Some(at("2026-03-26T14:59:59Z")));
        assert_eq!(phase(gov("공고 확인"), vec![over()], AFTER), Phase::Unknown);
        // The row speaks for itself.
        assert_eq!(phase(gov("상시신청"), vec![over()], TODAY), Phase::Open);
        // Another copy has a later round.
        let next = || {
            youth(json!({
                "application_start_at": "2026-12-01T00:00:00Z",
                "application_end_at": "2027-01-10T14:59:59Z",
            }))
        };
        assert_eq!(
            phase(gov("공고 확인"), vec![over(), next()], TODAY),
            Phase::Unknown
        );
        // 구직급여: 온통청년 marks it closed without a date; a business year
        // is no intake either.
        let marked = youth(json!({"program_status": "closed"}));
        assert_eq!(phase(gov("공고 확인"), vec![marked], TODAY), Phase::Unknown);
        let year = youth(json!({
            "program_status": "closed",
            "application_start_at": "2024-12-31T15:00:00Z",
            "application_end_at": "2025-12-31T14:59:59Z",
        }));
        assert_eq!(phase(gov("공고 확인"), vec![year], TODAY), Phase::Unknown);
    }

    /// Rows of 2026-12-24 whose source marks them 상시 while their own text
    /// labels a period that is over: neither open at any time nor closed.
    /// Texts of rows 온통청년 marks 상시 (2026-12-24) that say otherwise.
    const AGAINST_THE_MARK: &[(&str, &str)] = &[
        (
            "plcyExplnCn",
            "❍ 일  시 : 2026. 10. 02.(금) 13:00 ~ 17:00 ※ 개막식 14:00",
        ),
        ("bizPrdEtcCn", "27년 이후 사업 추진 예정"),
        ("bizPrdEtcCn", "2028년 도입 목표"),
        (
            "plcyAplyMthdCn",
            "대회 트랙별 신청기간이 상이함으로 홈페이지에서 확인 필요",
        ),
        (
            "plcyAplyMthdCn",
            "3. 온라인 신청 공지사항에 공지된 신청기간 내 신청",
        ),
        ("etcMttrCn", "(모집일정) 27년 상반기 모집 예정"),
        ("bizPrdEtcCn", "2026년 6월, 11월 총 2회 모집"),
        (
            "bizPrdEtcCn",
            "매년 반기별로 2회 파견 인턴 선발(4-5월경, 10-11월경)",
        ),
        ("bizPrdEtcCn", "모집공고 참고"),
        (
            "plcyAplyMthdCn",
            "교육기관 및 교육과정별로 신청 기간이 달라, 홈페이지에서 확인하여 신청",
        ),
        ("bizPrdEtcCn", "2026년 신규 모집 없음"),
        ("bizPrdEtcCn", "연중(기수별 개별 공고)"),
        ("bizPrdEtcCn", "2027년 예정"),
        ("bizPrdEtcCn", "2027~ (예정)"),
        ("bizPrdEtcCn", "미정"),
        ("bizPrdEtcCn", "검토 중"),
        ("bizPrdEtcCn", "정책검토"),
    ];
    /// The mark stands: a business period, an event to come, no time said.
    const BESIDE_THE_MARK: &[(&str, &str)] = &[
        ("bizPrdEtcCn", "2026. 1. ~ 12."),
        ("bizPrdEtcCn", "2018년~계속"),
        ("bizPrdEtcCn", "3월~11월 교육 진행"),
        ("bizPrdEtcCn", "2025년~2029년"),
        ("bizPrdEtcCn", "'20.6월~'25.7월(1단계) / '26~'30(2단계)"),
        ("bizPrdEtcCn", "2026. 12. 31.까지"),
        ("bizPrdEtcCn", "상시 모집"),
        ("bizPrdEtcCn", "수시 모집(프로그램별 상이)"),
        ("bizPrdEtcCn", "2026. 2. 24. ~ 선착순 모집"),
        ("bizPrdEtcCn", "프로그램별 상이"),
        ("plcyExplnCn", "일시 : 2027. 1. 16.(토) 14:00"),
        (
            "plcyExplnCn",
            "- 신청기간 : 연중 (예식일 기준 3개월 전까지 신청 가능)",
        ),
        (
            "plcyExplnCn",
            "□ 신청시기 : 소유권이전등기를 하기 전에 신청",
        ),
        ("plcyExplnCn", "만기 일시지급"),
        ("plcyExplnCn", "일시 : 2026. 3. 4. ~ 2027. 12. 31."),
        ("bizPrdEtcCn", "별도 모집 없음(자동 가입)"),
        ("bizPrdEtcCn", "상시(별도 모집 없음)"),
        ("bizPrdEtcCn", "연중 신청(별도 공고 없음)"),
        ("bizPrdEtcCn", "계속 예정"),
        // Plans about something else than the start.
        ("bizPrdEtcCn", "2025년~계속(지원대상 확대 예정)"),
        ("bizPrdEtcCn", "2025년 시작, 지원대상 확대 예정"),
        ("bizPrdEtcCn", "2026년 상시 모집(조기 마감 예정)"),
        ("bizPrdEtcCn", "2026년 연중 신청(물량 소진 시 종료 예정)"),
        ("bizPrdEtcCn", "2025년~2029년(연장 예정)"),
        (
            "bizPrdEtcCn",
            "정기 세무조사 사전 통지서를 받고 조사착수 예정일 5일 전까지",
        ),
        (
            "bizPrdEtcCn",
            "재직자 및 채용예정자 프로그램 일정에 따라 훈련",
        ),
    ];

    fn marked(key: &str, text: &str) -> Program {
        written(key, text, Some("2026-10-02 10:00:00"))
    }

    fn written(key: &str, text: &str, on: Option<&str>) -> Program {
        row(json!({
            "program_status": "always_open",
            "raw_payload": {key: text, "lastMdfcnDt": on},
        }))
    }

    /// The row's text takes the mark away and closes nothing.
    #[test]
    fn the_sources_mark_yields_to_the_rows_own_text() {
        for (key, text) in AGAINST_THE_MARK {
            let intake = Evidence::of(&marked(key, text)).at(at(TODAY));
            assert_eq!(intake, Intake::UNKNOWN, "{text}");
        }
        for (key, text) in BESIDE_THE_MARK {
            let intake = Evidence::of(&marked(key, text)).at(at(TODAY));
            assert_eq!(
                (intake.phase, intake.rolling),
                (Phase::Open, true),
                "{text}"
            );
        }
    }

    /// A planned start is no intake once its year begins: the clock alone
    /// does not bring the mark back.
    #[test]
    fn a_planned_start_stays_unknown_when_its_year_begins() {
        for (key, text, now) in [
            ("bizPrdEtcCn", "2027년 예정", "2027-01-05T03:00:00Z"),
            ("bizPrdEtcCn", "2027~ (예정)", "2027-01-05T03:00:00Z"),
            (
                "bizPrdEtcCn",
                "27년 이후 사업 추진 예정",
                "2027-01-05T03:00:00Z",
            ),
            ("bizPrdEtcCn", "2028년 도입 목표", "2028-01-05T03:00:00Z"),
            (
                "etcMttrCn",
                "(모집일정) 27년 상반기 모집 예정",
                "2027-01-05T03:00:00Z",
            ),
        ] {
            let intake = Evidence::of(&marked(key, text)).at(at(now));
            assert_eq!(intake, Intake::UNKNOWN, "{text}");
        }
        // Whatever it plans, before its year and in it.
        for text in [
            "2027년 상시 모집 예정",
            "2027년 수시 모집 예정",
            "2027년부터 연중 운영 예정",
            "2027년부터 계속사업 추진 예정",
            "2027년 확대 시행 예정",
        ] {
            for now in [TODAY, "2027-01-05T03:00:00Z", "2027-06-10T03:00:00Z"] {
                let intake = Evidence::of(&marked("bizPrdEtcCn", text)).at(at(now));
                assert_eq!(intake, Intake::UNKNOWN, "{text} {now}");
            }
        }
        // The year had begun when the text was written; undated, it is not known.
        let running = "2026년 상시 모집(조기 마감 예정)";
        for (on, phase) in [
            (Some("2026-01-20 10:36:22"), Phase::Open),
            (Some("2025-12-20 10:36:22"), Phase::Unknown),
            (None, Phase::Unknown),
        ] {
            let intake = Evidence::of(&written("bizPrdEtcCn", running, on)).at(at(TODAY));
            assert_eq!(
                (intake.phase, intake.rolling),
                (phase, phase == Phase::Open),
                "{on:?}"
            );
        }
    }

    /// In the months it names a marked row is open for a round, not 상시.
    #[test]
    fn a_marked_row_is_open_in_its_round_and_not_always() {
        let shown = |key: &str, text: &str, now: &str| {
            let intake = Evidence::of(&marked(key, text)).at(at(now));
            (intake.phase, intake.rolling, intake.closes_at)
        };
        let june = "2027-06-10T03:00:00Z";
        let rounds = "2026년 6월, 11월 총 2회 모집";
        assert_eq!(
            shown("bizPrdEtcCn", rounds, "2026-06-10T03:00:00Z"),
            (Phase::Open, false, None)
        );
        assert_eq!(
            shown("plcyExplnCn", "신청기간 : 매년 6월", june),
            (Phase::Open, false, None)
        );
        assert_eq!(
            shown("plcyExplnCn", "신청기간 : 2027. 6. 1. ~ 2027. 6. 20.", june),
            (Phase::Open, false, Some(at("2027-06-20T14:59:59Z")))
        );
        for text in [
            "신청기간 : 연중",
            "신청기간 : 2027. 1. ~ 12.",
            "모집기간 : 2027. 5. 14. ~ 충원 시 까지",
        ] {
            assert_eq!(
                shown("plcyExplnCn", text, june),
                (Phase::Open, true, None),
                "{text}"
            );
        }
    }

    /// Stored timelines are read again only under another [`RULES_VERSION`].
    /// The answers over the catalogue's sentences, the marked rows and the
    /// reviewed rounds are folded into one number: when it changes, raise the version with it.
    #[test]
    fn another_reading_has_another_version() {
        let mut print = 0xcbf2_9ce4_8422_2325_u64;
        let mut add = |text: &str| {
            for byte in text.bytes() {
                print = (print ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        add(include_str!("intake_rounds.json"));
        add(include_str!("scholarship_rounds.json"));
        for line in include_str!("../tests/fixtures/stated_periods.tsv").lines() {
            let text = line.split_once('\t').unwrap().1;
            for row in [
                json!({"source_type": "gov_benefits", "raw_payload": {"신청기한": text}}),
                json!({"program_status": "always_open", "raw_payload": {"bizPrdEtcCn": text}}),
                json!({"program_status": "always_open", "raw_payload": {
                    "plcyExplnCn": format!("신청기간: {text}")}}),
            ]
            .map(row)
            {
                for now in [TODAY, "2027-03-02T03:00:00Z", "2027-08-02T03:00:00Z"] {
                    add(&format!("{:?}", Evidence::of(&row).at(at(now))));
                }
            }
        }
        for (key, text) in AGAINST_THE_MARK.iter().chain(BESIDE_THE_MARK) {
            for now in [TODAY, "2027-01-05T03:00:00Z", "2027-03-02T03:00:00Z"] {
                add(&format!(
                    "{:?}",
                    Evidence::of(&marked(key, text)).at(at(now))
                ));
            }
        }
        for biz in [
            json!({}),
            json!({"bizPrdBgngYmd": "20260202", "bizPrdEndYmd": "20270202"}),
            json!({"plcyAplyMthdCn": "(8/1~12/31. 상시접수)"}),
        ] {
            let row = row(json!({
                "application_start_at": "2026-07-31T15:00:00Z",
                "application_end_at": "2026-12-31T14:59:59Z", "raw_payload": biz,
            }));
            add(&format!("{:?}", Evidence::of(&row).at(at(TODAY))));
        }
        let stated = "사업기간 : 2026. 1. ~ 11.\n신청기간 : 2027년 1월 ~ 2월";
        for text in [stated, "접수기간 : 2026년 3월 ~ 4월"] {
            let doubted = Evidence::of(&row(json!({
                "source_type": "gov_benefits",
                "raw_payload": {"신청기한": "상시신청", "지원내용": text},
            })));
            let copy = Evidence::of(&row(json!({
                "application_start_at": "2026-02-28T15:00:00Z",
                "application_end_at": "2026-04-30T14:59:59Z",
            })));
            let evidence = doubted.with_copies(vec![copy]);
            for now in [TODAY, "2027-01-20T03:00:00Z"] {
                add(&format!("{:?}", evidence.at(at(now))));
            }
        }
        for (title, period) in [
            ("2026~2030 청년정책", "상시신청"),
            ("2026년 12월~2월 한파 지원", "상시신청"),
            ("2006~2007년생 문화예술패스", "상시신청"),
            ("2026년 신설 청년 지원", "상시신청"),
            ("2026년 시민안전보험", "상해일로부터 3년"),
        ] {
            let row = row(json!({
                "source_type": "gov_benefits", "title": title,
                "raw_payload": {"신청기한": period},
            }));
            for now in ["2027-01-05T03:00:00Z", "2027-03-02T03:00:00Z"] {
                add(&format!("{:?}", Evidence::of(&row).at(at(now))));
            }
        }
        for text in [
            "사업기간 : 2022년~2026년",
            "5. 지원기간 : 2026년 예산 소진시까지",
            "- (감면기간) '26.1.1.~′26.12.31.",
            "신청기간은 2026.1.1. ~ 12.31",
            "※기간 : 2026년 8월 3일 ~ 31일",
            "추진기간 : 2025년 이후 계속",
        ] {
            let row = row(json!({
                "source_type": "gov_benefits",
                "raw_payload": {"신청기한": "상시신청", "지원내용": text},
            }));
            add(&format!(
                "{:?}",
                Evidence::of(&row).at(at("2027-01-05T03:00:00Z"))
            ));
        }
        assert_eq!((RULES_VERSION, print), ("intake-14", 12706962038156187504));
    }

    #[test]
    fn always_against_the_rows_own_ended_period_is_unknown() {
        let gov = |text: &str| {
            row(json!({
                "source_type": "gov_benefits",
                "raw_payload": {"신청기한": "상시신청", "지원내용": text},
            }))
        };
        for text in [
            "사용이 정지될 수 있습니다. (접수 중단일 : 2026.12.01.)",
            "○ 신청 및 접수 - 기 간 : 2026. 3월 ~ 4월 - 신청·접수 장소",
            "○ 신청기간 : 2026. 1. 2. ~ 2026. 12. 4. 수시 접수",
            "- 신청기간 : 2026년 2월 ~ 11월 (예산소진시까지)",
            "※ 접수기간: 2026. 8월 ~ 11월",
        ] {
            assert_eq!(phase(&gov(text), TODAY), Phase::Unknown, "{text}");
        }
        let code = row(json!({
            "program_status": "always_open",
            "application_method": "모집기간 : 2025. 11. 3.(월) ~ 11. 24.(월) / 3주간",
        }));
        assert_eq!(phase(&code, TODAY), Phase::Unknown);
        // Still open: a busy month, a period to come, no period at all.
        for text in [
            "- 집중신청: 24년 7월(카드제작 소요기간 고려)",
            "○ 신청기간 : 2026년 2월 ~ 11월, 추가 신청기간 : 2027. 1. 4. ~ 2027. 1. 20.",
            "언제나 신청",
        ] {
            assert_eq!(phase(&gov(text), TODAY), Phase::Open, "{text}");
        }
        // Before the period ends the mark stands.
        let p = gov("○ 신청기간 : 2026. 1. 2. ~ 2026. 12. 4. 수시 접수");
        assert_eq!(phase(&p, "2026-12-01T03:00:00Z"), Phase::Open);
    }

    const NEW_YEAR: &str = "2027-01-05T03:00:00Z";

    /// 2026년 마포구 구민안전보험: 상시, and nothing says 2027 has one.
    #[test]
    fn an_open_state_without_a_date_ends_with_the_year_in_the_title() {
        let gov = |title: &str, period: &str| {
            row(json!({
                "source_type": "gov_benefits", "title": title,
                "raw_payload": {"신청기한": period},
            }))
        };
        let badge = |title: &str| row(json!({"title": title, "program_status": "always_open"}));
        for p in [
            gov("2026년 마포구 구민안전보험", "상시신청"),
            gov("[2025~2026] 시민안전보험", "매월 20일까지"),
            badge("2026년 전남광주통합특별시 청년축제"),
        ] {
            assert_eq!(phase(&p, BEFORE), Phase::Open, "{}", p.title);
            assert_eq!(phase(&p, AFTER), Phase::Unknown, "{}", p.title);
            // For good: another year is no proof either.
            assert_eq!(phase(&p, "2028-03-01T03:00:00Z"), Phase::Unknown);
        }
        // Already over.
        assert_eq!(
            phase(&gov("2024년 김해시 시민안전보험", "상시신청"), TODAY),
            Phase::Unknown
        );
        // A school year ends in February.
        let p = badge("2026학년도 장학생");
        assert_eq!(phase(&p, NEW_YEAR), Phase::Open);
        assert_eq!(phase(&p, "2027-03-01T03:00:00Z"), Phase::Unknown);
        // No year of the programme's, or one still to come.
        for title in [
            "시민안전보험",
            "2030 맞춤형 사회진출 지원사업",
            "2020년 이후 출생아 지원",
            "청년수당(2015년 12월 이후 신규)",
            "2024~ 청년도전지원사업",
            "2025~2027 청년도전지원사업",
            "2005년생 문화예술패스",
        ] {
            assert_eq!(phase(&badge(title), NEW_YEAR), Phase::Open, "{title}");
        }
    }

    #[test]
    fn a_range_of_years_in_the_title_is_one_period() {
        let phase_of = |title: &str, now: &str| {
            phase(
                &row(json!({"title": title, "program_status": "always_open"})),
                now,
            )
        };
        for (title, last, after) in [
            (
                "2026~2030 청년정책",
                "2030-12-31T03:00:00Z",
                "2031-01-01T03:00:00Z",
            ),
            (
                "2026~27년 청년 지원",
                "2027-12-31T03:00:00Z",
                "2028-01-01T03:00:00Z",
            ),
            (
                "2026년 ~ ’27년 청년 지원",
                "2027-12-31T03:00:00Z",
                "2028-01-01T03:00:00Z",
            ),
            (
                "2026-2027학년도 장학생",
                "2028-02-29T03:00:00Z",
                "2028-03-01T03:00:00Z",
            ),
            (
                "2026년 12월~2월 한파 지원",
                "2027-02-28T03:00:00Z",
                "2027-03-01T03:00:00Z",
            ),
            (
                "2026년 3월~11월 한파 지원",
                "2026-12-31T03:00:00Z",
                "2027-01-01T03:00:00Z",
            ),
            (
                "2026-12월 지원",
                "2026-12-31T03:00:00Z",
                "2027-01-01T03:00:00Z",
            ),
        ] {
            assert_eq!(phase_of(title, last), Phase::Open, "{title}");
            assert_eq!(phase_of(title, after), Phase::Unknown, "{title}");
        }
        // Birth years, and years something began in.
        for title in [
            "2006~2007년생 문화예술패스",
            "2006년~2007년 출생 청년 지원",
            "2026년 신설 청년 지원",
            "2026년 개편 청년 지원",
            "2026년 1월 1일 시행 청년 지원",
        ] {
            assert_eq!(phase_of(title, NEW_YEAR), Phase::Open, "{title}");
        }
    }

    /// 안성시 시민안전보험: who is hurt in 2026 claims until 2029.
    #[test]
    fn a_claim_counted_from_the_applicants_event_outlasts_the_title() {
        for period in [
            "상해일로부터 3년",
            "생식세포 채취일로부터 6개월 (2025.1.1. 을 포함하여 그 이후에 채취한 자일 것)",
            "아동의 생일 이후 120일 이내",
        ] {
            let p = row(json!({
                "source_type": "gov_benefits", "title": "2025년 지원",
                "raw_payload": {"신청기한": period, "지원내용": "보험기간 : 2025. 2. 1. ~ 2026. 1. 31."},
            }));
            assert_eq!(phase(&p, TODAY), Phase::Open, "{period}");
        }
    }

    /// 하남, 천안, 도봉 시민안전보험: the finished period is the cover's, and
    /// who was hurt in it claims for three years more.
    #[test]
    fn a_finished_cover_does_not_end_claims_counted_from_the_accident() {
        let gov = |period: &str, text: &str, how: &str| {
            row(json!({
                "source_type": "gov_benefits",
                "raw_payload": {"신청기한": period, "지원내용": text, "detail": {"신청방법": how}},
            }))
        };
        for p in [
            gov(
                "상시신청",
                "",
                "○ 해당기간 : 2026.01.23.~ 2026.12.22.\r\n○ 접수기간 : 사고일로부터 3년",
            ),
            gov(
                "상시신청",
                "ο 보험기간 : 2026. 1. 1. ~ 2026. 12. 31.\r\n (사고일로부터 3년 이내 청구 가능)",
                "",
            ),
            gov(
                "상시신청",
                "-보장기간: 2025. 5. 20. ~ 2026. 5. 19. (사고발생일로부터 3년내 청구가능)",
                "",
            ),
            gov(
                "보험기간 중 발생한 사고발생일로부터 3년 이내(한도액 소진 시 조기마감)",
                " 3. (가입기간) 2025. 2. 11. ~ 2026. 2. 10.(1년) ※ 청구기간 : 사고일로부터 3년",
                "",
            ),
            // The project's year beside the cover's.
            gov(
                "상시신청",
                "사업기간 : 2026년\n보장기간 : 2026년\n상해일로부터 3년 이내 청구",
                "",
            ),
        ] {
            let text = p.raw_payload.as_ref().unwrap();
            assert_eq!(phase(&p, NEW_YEAR), Phase::Open, "{text}");
        }
        for p in [
            // 장흥 이사비, 웨딩포토비: the intake of the year, not a cover.
            gov("상시신청", "4. 신청기간: 2026. 1. ~ 12.(연중)\r\n5. 지원대상: 최초1회, 이사일로부터 3개월 이내", ""),
            gov("상시신청", "4. 신청기간: 2026. 1. ~ 12.(연중)\r\n5. 지원대상: 최초1회, 혼인신고일로부터 6개월이내", ""),
            // An intake or a project beside claims from the accident.
            gov("상시신청", "신청기간: 2026. 1. ~ 12.\n사고일로부터 3년 이내", ""),
            gov("상시신청", "사업기간: 2026. 1. ~ 12.\n사고일로부터 3년 이내", ""),
            // A cover nobody counts claims for from the accident.
            gov("상시신청", "보험기간 : 2026. 1. 1. ~ 2026. 12. 31.", ""),
            gov("상시신청", "가입기간 : 2026. 1. 1. ~ 2026. 12. 31.\n이사일로부터 3년 이내", ""),
        ] {
            let text = p.raw_payload.as_ref().unwrap();
            assert_eq!(phase(&p, NEW_YEAR), Phase::Unknown, "{text}");
        }
    }

    #[test]
    fn a_stated_period_in_any_form_ends_an_open_state_without_a_date() {
        let gov = |text: &str| {
            row(json!({
                "source_type": "gov_benefits",
                "raw_payload": {"신청기한": "상시신청", "지원내용": text},
            }))
        };
        let business = |text: &str| {
            row(json!({"program_status": "always_open", "raw_payload": {"bizPrdEtcCn": text}}))
        };
        for p in [
            // A year, or years, alone.
            gov("□ 사업기간 : 2026년\n□ 사업대상 : 한부모"),
            gov("ㅇ (사업 기간) 2022년~2026년"),
            gov("(사업 기간) 2023~2026년\n1) 사업 내용"),
            gov("5. 지원기간 : 2026년 예산 소진시까지"),
            business("2026년"),
            business("2023년~2026년"),
            business("2022. ~ 2026.(5년)"),
            business("‘26. 하반기(초가을 경)"),
            // Words after it, a prime mark, two-digit years.
            business("[보험기간]  2024. 3. 1. ~ 2026. 12. 31. \r\n * 보험청구기간은 3년"),
            business("2026. 4 ~ 12월 매월 둘째·넷째주 수요일 13:00 – 17:00"),
            business("26.1~12월"),
            gov("○   사업기간 : ′26. 01. ~ ′26. 12.\n○ 종자대"),
            // Any label that ends in 기간 or 시기.
            gov("- 기       간 : ’26. 3. ~ 12. ※ 예산 소진 시 조기 마감 가능"),
            gov("- 시기 : 2026년 2월~ 12월\n- 장소 : 8개 읍면"),
            gov("- (감면기간) '26.1.1.~'26.12.31."),
            gov(" 운행기간 : 2026. 01. 01. ~ 2026. 12. 31.\n 운행대수 : 20대"),
            gov("- 예외사항 : 신청기간은 2026.1.1. ~ 12.31"),
        ] {
            let text = p.raw_payload.as_ref().unwrap();
            assert_eq!(phase(&p, BEFORE), Phase::Open, "{text}");
            assert_eq!(phase(&p, NEW_YEAR), Phase::Unknown, "{text}");
        }
        assert_eq!(
            phase(
                &gov("○ 신청 : 읍면동사무소  ※기간 : 2026년 8월 3일 ~ 31일"),
                TODAY
            ),
            Phase::Unknown
        );
        // It goes on, or the words speak of something else.
        for p in [
            gov("사업기간 : 2025년~계속"),
            gov("사업기간 : 2025년부터"),
            gov("시행시기 : 2024. 3. 21.(조례효력 발생일) 이후 전입자"),
            gov("지급시기 : 2023년 1월부터 매달 지급"),
            gov("추진기간 : 2025년 이후 계속"),
            gov("사업기간 : 2025 ~ 2029"),
            gov("거주기간 2025년 1월 ~ 12월 사이 1개월 이상"),
            gov("- 연이율 : 3.0%, 상환기간 : 20년 균등상환"),
            business("'20.6월~'25.7월(1단계) / '26~'30(2단계)"),
            business("2022년 이후 2년마다 조사"),
            business("2026년 ~ 2027년 12월"),
        ] {
            let text = p.raw_payload.as_ref().unwrap();
            assert_eq!(phase(&p, NEW_YEAR), Phase::Open, "{text}");
        }
    }

    #[test]
    fn a_date_still_ahead_outranks_the_year_in_the_title() {
        let p = row(json!({
            "source_type": "gov_benefits", "title": "2026년 창업 지원",
            "raw_payload": {"신청기한": "2026. 11. 1. ~ 2027. 2. 28."},
        }));
        assert_eq!(phase(&p, NEW_YEAR), Phase::Open);
        // 온통청년 enters the period of 2027 under last year's title.
        let p = row(json!({
            "title": "2026 청년주거 씨앗펀드",
            "application_start_at": "2026-12-31T15:00:00Z", "application_end_at": "2027-12-31T14:59:59Z",
            "raw_payload": {"bizPrdBgngYmd": "20270101", "bizPrdEndYmd": "20271231"},
        }));
        assert_eq!(phase(&p, BEFORE), Phase::Upcoming);
        assert_eq!(phase(&p, NEW_YEAR), Phase::Open);
    }

    /// The next intake is stated in months, last year's programme is over.
    #[test]
    fn a_stated_intake_that_runs_is_not_doubted() {
        let p = row(json!({
            "source_type": "gov_benefits", "title": "2026년 창업 지원",
            "raw_payload": {
                "신청기한": "상시신청",
                "지원내용": "사업기간 : 2026. 1. ~ 12.\n신청기간 : 2027년 1월 ~ 2월",
            },
        }));
        assert_eq!(phase(&p, "2027-01-20T03:00:00Z"), Phase::Open);
        assert_eq!(phase(&p, "2027-03-02T03:00:00Z"), Phase::Unknown);
    }

    /// A copy closes a row that says nothing, not one that says it is open
    /// and is doubted for its programme's own period or title.
    #[test]
    fn a_copy_does_not_close_a_doubted_open_row() {
        let copy = Evidence::of(&row(json!({
            "application_start_at": "2026-02-28T15:00:00Z", "application_end_at": "2026-04-30T14:59:59Z",
        })));
        let with_copy = |fields: Value| Evidence::of(&row(fields)).with_copies(vec![copy.clone()]);
        for raw in [
            json!({"신청기한": "상시신청", "지원내용": "사업기간 : 2026. 1. ~ 11."}),
            json!({"신청기한": "상시신청", "지원내용": "접수기간 : 2026년 3월 ~ 4월"}),
        ] {
            let p = with_copy(json!({"source_type": "gov_benefits", "raw_payload": raw}));
            assert_eq!(p.at(at(TODAY)).phase, Phase::Unknown);
        }
        // As before: nothing said, or no more than the source's mark.
        for fields in [
            json!({}),
            json!({"program_status": "always_open"}),
            json!({"program_status": "always_open", "title": "2025년 사업"}),
        ] {
            assert_eq!(with_copy(fields).at(at(TODAY)).phase, Phase::Closed);
        }
    }

    #[test]
    fn an_open_state_without_a_date_ends_with_the_programmes_own_period() {
        let gov = |text: &str| {
            row(json!({
                "source_type": "gov_benefits",
                "raw_payload": {"신청기한": "상시신청", "지원내용": text},
            }))
        };
        for text in [
            "❍ 사업기간: 2025.1. ~ 12. \n❍ 지원대상: 수급자",
            "○ 사업기간 : 2026. 3월(공고일) ~ 11월말\n○ 지원대상 : 주택",
            "○사용기간 : 2026년 3월 30일 ~ 12월 15일까지 ※ 소멸",
            "- 보장기간 : 2025. 2. 20. ~ 2026. 2. 19.\n - 청구기간 : 3년",
            // The programme still runs, its intake is over.
            "- 지원기간: 2026. 1월 ~ 12월    ※ 접수기간: 2026. 2월 ~ 3월",
        ] {
            // Also in the cycle after it: the new year reopens nothing.
            for now in [TODAY, NEW_YEAR, "2028-01-05T03:00:00Z"] {
                assert_eq!(phase(&gov(text), now), Phase::Unknown, "{text} {now}");
            }
        }
        // Until its last month is over the mark stands.
        let p = gov("○ 사업기간 : 2026. 3월(공고일) ~ 11월말");
        assert_eq!(phase(&p, "2026-10-05T03:00:00Z"), Phase::Open);
        for text in [
            "○ 사업기간 : 2026. 1. ~ 계속",
            "○ 사업기간 : 연중",
            "○ 지원기간 : 최대 12개월",
            "○ 사업기간 : 2025. 1. ~ 2027. 12.",
            "○ 1차 사업기간 : 2025. 1. ~ 12.\n○ 2차 사업기간 : 2026. 1. ~ 2027. 12.",
        ] {
            assert_eq!(phase(&gov(text), TODAY), Phase::Open, "{text}");
        }
    }
}
