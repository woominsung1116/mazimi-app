//! When a notice says it takes applications, read from its free-text period
//! ("2026년 상반기", "매년 1월", "상시신청").
//!
//! Most of the catalogue has no deadline column, only such a sentence. A
//! window that is wholly past closes the row, a yearly season ranks it down
//! outside the season, and a sentence that states no time is unknown. Only
//! what is written is read: no season is guessed. A past intake says nothing
//! of the next one, so the cycle after it is unknown, not closed and not
//! open.

use chrono::{Datelike, NaiveDate};
use regex::{Captures, Regex};
use std::sync::LazyLock;

/// What a period sentence states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatedWindow {
    /// Nothing about when ("-", "사업별 공고 확인", "추후 공지").
    #[default]
    Unknown,
    /// Any time ("상시신청", "연중", "매월", "출생일로부터 1년 이내").
    Open,
    /// The same months every year; bit 0 is January.
    Season(u16),
    /// Dates in named years, `year` the latest. `end` is the last end the
    /// sentence states, `latest` the start of its last period, `after` what
    /// it says of the time once `end` is over.
    Dated {
        start: NaiveDate,
        end: Option<NaiveDate>,
        latest: NaiveDate,
        year: i32,
        after: After,
        /// The intake is a school term's ("2026-2학기 신청기간").
        term: bool,
    },
}

/// What a dated sentence leaves open once its last stated end is over, the
/// least open first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum After {
    /// Every period has a stated end.
    Over,
    /// A period without a readable end, or a later round without dates.
    Unsure,
    /// A date that starts something ("2026. 7. 1. 시행"), or an intake the
    /// text says comes every year.
    Lasting,
    /// Until the money or the places run out: through `year`.
    Running,
}

/// A [`StatedWindow`] on a given day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    Open,
    /// Not now, but again: outside the yearly season, or not started.
    OffSeason,
    /// Wholly past.
    Past,
    Unknown,
}

impl StatedWindow {
    pub fn on(self, today: NaiveDate) -> WindowState {
        match self {
            Self::Unknown => WindowState::Unknown,
            Self::Open => WindowState::Open,
            Self::Season(months) if months & (1 << today.month0()) != 0 => WindowState::Open,
            Self::Season(_) => WindowState::OffSeason,
            Self::Dated { start, .. } if start > today => WindowState::OffSeason,
            Self::Dated { end: Some(end), .. } if end >= today => WindowState::Open,
            Self::Dated {
                end,
                year,
                after,
                term,
                ..
            } => match after {
                After::Lasting => WindowState::Unknown,
                After::Running if year < today.year() => WindowState::Past,
                After::Running => WindowState::Open,
                After::Unsure if year == today.year() => WindowState::Unknown,
                _ if next_cycle(end, year, term, today) => WindowState::Unknown,
                _ => WindowState::Past,
            },
        }
    }
}

/// Whether `today` is in the cycle after an intake that ended on `end` (in
/// `year`, the latest one named): a new round may be open although nobody
/// has rewritten the sentence. A term's intake is followed by the next
/// half-year's, any other by the next year's until the same day. Only that
/// one cycle: a sentence left alone for longer says nothing of today.
fn next_cycle(end: Option<NaiveDate>, year: i32, term: bool, today: NaiveDate) -> bool {
    let end = end.or_else(|| NaiveDate::from_ymd_opt(year, 12, 31));
    let Some(end) = end else {
        return false;
    };
    if term {
        let half = |day: NaiveDate| day.year() * 2 + i32::from(day.month() > 6);
        return (1..=2).contains(&(half(today) - half(end)));
    }
    today.year() == end.year() + 1 && (today.month(), today.day()) <= (end.month(), end.day())
}

macro_rules! pattern {
    ($name:ident, $re:literal) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap());
    };
}

// Each pattern is tried at the scanner's position in the text, whitespace
// and weekdays removed.
pattern!(COMPACT_DATE, r"^(20[0-9]{2})([01][0-9])([0-3][0-9])");
pattern!(YEAR, r"^(20[0-9]{2})(?:학년도|년도|년|[./-])?");
pattern!(QUOTED_YEAR, r"^['’‘`]([0-9]{2})(?:학년도|년도|년|\.)?");
// A bare two-digit year only where a date follows: "20년 이상" is no year.
pattern!(
    SHORT_YEAR,
    r"^(2[0-9])(?:년도?(?:기준)?(?:[상하]반기|[0-9]{1,2}월|[1-4]분기)|\.[0-9]{1,2}\.(?:[0-9~]|부터))"
);
pattern!(
    MONTH_DAY,
    r"^([0-9]{1,2})(?:월([0-9]{1,2})일|[./-]([0-9]{1,2})(?:[^0-9월개년]|$))"
);
pattern!(
    MONTHS,
    r"^([0-9]{1,2}(?:월?(?:초|중순|말|중|경)?[~,·/-][0-9]{1,2})*)월(?:(?:초|중순|말|중|경)*(까지))?"
);
pattern!(LONE_MONTH, r"^([0-9]{1,2})(?:[.~,/(]|$)");
pattern!(BOTH_HALVES, r"^상[,·/.]?하반기");
pattern!(HALF, r"^([상하])반기");
pattern!(QUARTER, r"^([1-4])(?:/4)?분기");
pattern!(YEAR_START, r"^(?:연초|년초|매년도?초)");
// The year after the one named before it.
pattern!(
    NEXT_YEAR,
    r"^(?:익년도?|다음해|다음연도|이듬해|차년도|내년도?)"
);
pattern!(DIGITS, r"^[0-9]+");
// "2026.1.2-12.31": a dash between two month-days is a range.
pattern!(
    DASHED_RANGE,
    r"([./][0-9]{1,2}[./][0-9]{1,2}\.?)-((?:20[0-9]{2}[./])?[0-9]{1,2}[./][0-9]{1,2})"
);
pattern!(WEEKDAY, r"\([월화수목금토일]\)");
// A period counted from the applicant's own event.
pattern!(
    SINCE_EVENT,
    r"(?:로부터|이후|후|날부터)[^0-9]{0,3}[0-9]+(?:일|개월|년)"
);

/// Open whatever months are named with it.
const ALWAYS: &[&str] = &["상시", "수시", "연중"];
/// Open when no month is named.
const REPEATED: &[&str] = &["매월", "매달", "분기별", "소진"];
/// The date before it is a start.
const STARTS: &[&str] = &[
    "출시", "이후", "시행", "시작", "개시", "오픈", "신설", "부터",
];
/// The period before it ends when the money or the places do.
const RUNS_OUT: &[&str] = &["소진", "선착순", "완료시", "종료시"];
/// The date before it is an end.
const ENDS: &[&str] = &["까지", "마감", "종료"];
/// Words that leave a month what it is, the time applications are taken
/// ("2026년 7월 모집", "2026.8월중").
const IN_MONTH: &[&str] = &[
    "중순", "신청", "접수", "모집", "공고", "진행", "실시", "중", "초", "말", "경",
];
/// A plan. "10월중 예정" is still that month; "10월 예정" may begin then.
const PLANNED: &[&str] = &["예정", "예상"];
/// The intake comes back whatever year is named beside it.
const YEARLY: &[&str] = &["매년", "해마다", "매학기"];
/// Another round or an extension follows.
const LATER: &[&str] = &[
    "추후",
    "미정",
    "연장",
    "추가모집",
    "추가접수",
    "재공고",
    "진행중",
    "접수중",
    "모집중",
];

fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

fn number(captures: &Captures, group: usize) -> Option<u32> {
    captures.get(group)?.as_str().parse().ok()
}

/// First and last day of the months `from..=to` of `year`.
fn span(year: i32, from: u32, to: u32) -> Option<(NaiveDate, NaiveDate)> {
    let (next_year, next) = if to == 12 {
        (year + 1, 1)
    } else {
        (year, to + 1)
    };
    Some((
        NaiveDate::from_ymd_opt(year, from, 1)?,
        NaiveDate::from_ymd_opt(next_year, next, 1)?.pred_opt()?,
    ))
}

/// The months `from..=to`, across the new year when `to` is earlier.
fn months(from: u32, to: u32) -> u16 {
    let mut mask = 0;
    let mut month = from;
    loop {
        mask |= 1 << (month - 1);
        if month == to {
            return mask;
        }
        month = month % 12 + 1;
    }
}

/// One period the text names: months, and the exact days when given.
#[derive(Clone, Copy)]
struct Period {
    year: Option<i32>,
    from: u32,
    to: u32,
    days: Option<(u32, u32)>,
    /// Half-years, quarters and "연초": dropped when the text also names
    /// months ("상반기 3~4월").
    coarse: bool,
}

impl Period {
    fn dates(self) -> Option<(NaiveDate, NaiveDate)> {
        let year = self.year?;
        let (first, last) = span(year, self.from, self.to)?;
        let Some((a, b)) = self.days else {
            return Some((first, last));
        };
        Some((
            NaiveDate::from_ymd_opt(year, self.from, a.max(1)).unwrap_or(first),
            NaiveDate::from_ymd_opt(year, self.to, b.max(1)).unwrap_or(last),
        ))
    }
}

/// One stretch of time the text names: a period alone, or a range.
struct Interval {
    from: Period,
    to: Option<Period>,
    /// "~" or "부터" follows.
    ranged: bool,
    /// Only "~" comes before it: an end without a start ("~26. 2. 4.").
    until: bool,
    /// The words after it, to the next separator.
    tail: String,
    tail_open: bool,
}

impl Interval {
    fn start(&self) -> Option<NaiveDate> {
        if self.until {
            return NaiveDate::from_ymd_opt(self.from.year?, 1, 1);
        }
        self.from.dates().map(|d| d.0)
    }

    /// The end it states, or what it says instead.
    fn end(&self) -> Result<NaiveDate, After> {
        let last = |p: Period| p.dates().map(|d| d.1).ok_or(After::Unsure);
        if let Some(to) = self.to {
            let end = last(to)?;
            // "2026.01.15.~2025.12.15.": a slip, not an end.
            return if self.start().is_some_and(|start| start <= end) {
                Ok(end)
            } else {
                Err(After::Unsure)
            };
        }
        if self.ranged || has(&self.tail, RUNS_OUT) {
            return Err(After::Running);
        }
        if self.until || has(&self.tail, ENDS) {
            return last(self.from);
        }
        if has(&self.tail, STARTS) {
            return Err(After::Lasting);
        }
        let mut rest = self.tail.clone();
        for word in IN_MONTH {
            rest = rest.replace(word, "");
        }
        // A half-year or a quarter planned is that half-year; so is
        // "10월중 예정".
        if self.from.coarse || rest != self.tail {
            for word in PLANNED {
                rest = rest.replace(word, "");
            }
        }
        if self.from.days.is_none() && !rest.chars().any(char::is_alphanumeric) {
            last(self.from)
        } else {
            Err(After::Unsure)
        }
    }

    /// Whether `other`, a named half-year or quarter, only heads this one
    /// ("(상반기) 3~4월").
    fn is_within(&self, other: &Period) -> bool {
        let (Some(start), Some((first, last))) = (self.start(), other.dates()) else {
            return false;
        };
        (first..=last).contains(&start)
    }
}

/// The periods of `text`, whether some range ended in a date, and whether
/// the last range was left without one.
struct Scan {
    intervals: Vec<Interval>,
    periods: Vec<Period>,
    years: Vec<i32>,
    mask: u16,
    closed_range: bool,
    dangling: bool,
    /// "~" was the last thing read, a year aside.
    after_tilde: bool,
}

fn scan(text: &str) -> Scan {
    let mut out = Scan {
        intervals: Vec::new(),
        periods: Vec::new(),
        years: Vec::new(),
        mask: 0,
        closed_range: false,
        dangling: false,
        after_tilde: false,
    };
    let mut year: Option<i32> = None;
    let mut after_year = false;
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let mut named: Option<i32> = None;
        let mut taken = 0;
        let mut period: Option<Period> = None;
        let new = |from: u32, to: u32, days, coarse| {
            ((1..=12).contains(&from) && (1..=12).contains(&to)).then_some(Period {
                year,
                from,
                to,
                days,
                coarse,
            })
        };
        if let Some(c) = COMPACT_DATE.captures(rest) {
            named = number(&c, 1).map(|y| y as i32);
            if let (Some(m), Some(d)) = (number(&c, 2), number(&c, 3)) {
                period = new(m, m, Some((d, d)), false).map(|p| Period { year: named, ..p });
            }
            taken = c[0].len();
        } else if let Some(c) = YEAR.captures(rest) {
            named = number(&c, 1).map(|y| y as i32);
            taken = c[0].len();
        } else if let Some(c) = QUOTED_YEAR.captures(rest) {
            named = number(&c, 1).map(|y| 2000 + y as i32);
            taken = c[0].len();
        } else if let Some(c) = SHORT_YEAR.captures(rest) {
            named = number(&c, 1).map(|y| 2000 + y as i32);
            taken = if rest[2..].starts_with('.') { 3 } else { 2 };
        } else if let (Some(m), Some(y)) = (NEXT_YEAR.find(rest), year) {
            named = Some(y + 1);
            taken = m.end();
        } else if let Some(c) = QUARTER.captures(rest) {
            let q = number(&c, 1).unwrap_or(1);
            period = new(q * 3 - 2, q * 3, None, true);
            taken = c[0].len();
        } else if let Some(c) = MONTH_DAY.captures(rest) {
            let day = number(&c, 2).or_else(|| number(&c, 3)).unwrap_or(0);
            let month = number(&c, 1).unwrap_or(0);
            if day <= 31 {
                period = new(month, month, Some((day, day)), false);
            }
            // Leave the closing character: it may open a range.
            taken = c.get(2).or_else(|| c.get(3)).map_or(1, |m| m.end());
        } else if let Some(c) = MONTHS.captures(rest) {
            let list = &c[1];
            let mut previous: Option<(u32, bool)> = None;
            for part in list.split_inclusive(['~', ',', '·', '/', '-']) {
                let ranged = part.ends_with(['~', '-']);
                let digits: String = part.chars().filter(char::is_ascii_digit).collect();
                let Ok(month) = digits.parse::<u32>() else {
                    continue;
                };
                if !(1..=12).contains(&month) {
                    continue;
                }
                let from = match previous {
                    Some((from, true)) => from,
                    _ => month,
                };
                if from != month {
                    // "3~4월": the list holds its own "~".
                    if let Some(first) = out.intervals.last_mut() {
                        first.ranged = true;
                    }
                }
                out.interval(
                    new(month, month, None, false),
                    from != month || (previous.is_none() && out.dangling),
                );
                out.closed_range |= from != month;
                out.mask |= months(from, month);
                push(&mut out, new(month, month, None, false), false);
                if from != month {
                    push(&mut out, new(from, from, None, false), false);
                }
                previous = Some((month, ranged));
            }
            // The list's first month closes a range opened before it.
            if out.dangling {
                if let (Some(first), Some(last)) = (
                    out.periods.iter().rev().nth(1).copied(),
                    out.periods.last().copied(),
                ) {
                    out.mask |= months(first.from, last.to);
                    out.closed_range = true;
                }
                out.dangling = false;
            } else if c.get(2).is_some() && !out.closed_range {
                // "2월까지": from the start of the year.
                if let Some((last, _)) = previous {
                    out.mask |= months(1, last);
                    push(&mut out, new(1, last, None, false), false);
                }
            }
            after_year = false;
            at += c[0].len();
            continue;
        } else if let Some(c) = LONE_MONTH
            .captures(rest)
            .filter(|_| after_year || (out.dangling && year.is_some()))
        {
            let month = number(&c, 1).unwrap_or(0);
            period = new(month, month, None, false);
            taken = c[1].len();
        } else if let Some(m) = BOTH_HALVES.find(rest) {
            period = new(1, 12, None, true);
            taken = m.end();
        } else if let Some(c) = HALF.captures(rest) {
            period = if &c[1] == "상" {
                new(1, 6, None, true)
            } else {
                new(7, 12, None, true)
            };
            taken = c[0].len();
        } else if let Some(m) = YEAR_START.find(rest) {
            period = new(1, 2, None, true);
            taken = m.end();
        } else if rest.starts_with("연말") {
            period = new(12, 12, None, true);
            taken = "연말".len();
        } else if let Some(m) = DIGITS.find(rest) {
            taken = m.end();
        }
        if let Some(y) = named {
            year = Some(y);
            out.years.push(y);
        }
        after_year = named.is_some() && period.is_none();
        if period.is_some() {
            let ranged = out.dangling;
            out.dangling = false;
            out.interval(period, ranged);
            push(&mut out, period, ranged);
        }
        if taken == 0 {
            let c = rest.chars().next().expect("rest is not empty");
            taken = c.len_utf8();
            if c == '~' {
                out.dangling = true;
            } else if rest.starts_with("부터") {
                out.dangling = true;
                taken = "부터".len();
            }
        }
        if period.is_none() && named.is_none() {
            out.words(&rest[..taken]);
        }
        at += taken;
    }
    out
}

impl Scan {
    /// Add `period` as an interval, or as the end of the last one.
    fn interval(&mut self, period: Option<Period>, ranged: bool) {
        let Some(mut period) = period else {
            return;
        };
        if let Some(last) = self
            .intervals
            .last_mut()
            .filter(|last| ranged && last.ranged && last.to.is_none() && last.start().is_some())
            .filter(|last| !has(&last.tail, RUNS_OUT))
        {
            if last.from.year == period.year && period.to < last.from.from {
                period.year = period.year.map(|y| y + 1);
            }
            last.to = Some(period);
            last.tail.clear();
            last.tail_open = true;
            self.after_tilde = false;
            return;
        }
        self.intervals.push(Interval {
            from: period,
            to: None,
            ranged: false,
            until: self.after_tilde,
            tail: String::new(),
            tail_open: true,
        });
        self.after_tilde = false;
    }

    /// Words that are no date: the tail of the interval before them.
    fn words(&mut self, words: &str) {
        self.after_tilde = words == "~";
        let Some(last) = self.intervals.last_mut() else {
            return;
        };
        if words == "~" || words == "부터" {
            // A range of its own ("매월 1~10일") opens nothing here.
            last.ranged |= last.to.is_none() && !last.tail.contains(|c: char| c.is_numeric());
        } else if last.ranged && last.to.is_none() {
            last.tail.push_str(words);
        } else if words.contains([',', '/', '(', ')', '※', '·', ';']) {
            last.tail_open = false;
        } else if last.tail_open {
            last.tail.push_str(words);
        }
    }
}

/// Whether `text` announces another round or an extension without its dates.
fn later_round(text: &str) -> bool {
    pattern!(ROUND, r"[2-9]차");
    let mut marks: Vec<(usize, usize, bool)> = ROUND
        .find_iter(text)
        .map(|m| (m.start(), m.end(), true))
        .collect();
    for word in LATER {
        marks.extend(
            text.match_indices(word)
                .map(|(at, w)| (at, at + w.len(), false)),
        );
    }
    marks.sort_unstable();
    marks.iter().enumerate().any(|(i, &(_, end, numbered))| {
        let next = marks[i + 1..].iter().find(|m| m.2);
        let segment = &text[end..next.map_or(text.len(), |m| m.0.max(end))];
        // "3.2.~3.9.(2차)" names the round after its dates.
        let named_after = numbered
            && !segment.starts_with(|c: char| c.is_alphanumeric())
            && !segment.contains(|c: char| c.is_alphabetic());
        !named_after && scan(segment).periods.is_empty()
    })
}

// "(접수마감)", "모집완료 / …", "26년 접수 마감" at the end; "[2026년 마감]".
pattern!(
    CLOSED,
    r"(?:접수|신청|모집)(?:마감|종료|완료)(?:[)\]/,-]|$)|[(\[](?:20[0-9]{2}년도?)?마감[)\]]"
);

/// The source's own word that the intake is closed: a badge in the
/// programme's name `title`, or the last thing its period `text` says. It
/// holds for the year it names, else the year the row was `written`; the
/// year after, a new intake may be open. `None` when neither year is known,
/// when the text goes on to another intake, or while a stated end is ahead.
pub fn closed_notice(title: &str, text: &str, written: Option<NaiveDate>) -> Option<StatedWindow> {
    let squash = |text: &str| -> String { text.chars().filter(|c| !c.is_whitespace()).collect() };
    let (title, text) = (squash(title), squash(text));
    let said = if CLOSED.is_match(&title) {
        &title
    } else {
        let badge = CLOSED.find_iter(&text).last()?;
        let ahead = match read(&text) {
            StatedWindow::Dated { end, .. } => end >= written && end.is_some(),
            _ => false,
        };
        let before = scan(&text[..badge.start()]);
        // "예산 소진 시 신청 마감" is a condition, months of no year a
        // schedule.
        if ahead
            || text[..badge.start()].ends_with('시')
            || (before.years.is_empty() && !before.periods.is_empty())
            || has(&text, YEARLY)
            || later_round(&text)
            || !scan(&text[badge.end()..]).periods.is_empty()
        {
            return None;
        }
        &text
    };
    let named = scan(said).years.into_iter().max();
    let year = named.or(written.map(|day| day.year()))?;
    let start = NaiveDate::from_ymd_opt(year, 1, 1)?;
    Some(StatedWindow::Dated {
        start,
        end: None,
        latest: start,
        year,
        after: After::Over,
        term: false,
    })
}

/// Add `period`; as the end of a range it reaches back to the one before,
/// into the next year when its month is earlier ("2026. 10. ~ 4.").
fn push(out: &mut Scan, period: Option<Period>, ranged: bool) {
    let Some(mut period) = period else {
        return;
    };
    let previous = out.periods.last().copied().filter(|_| ranged);
    if let Some(start) = previous {
        out.closed_range = true;
        out.mask |= months(start.from, period.to);
        if start.year.is_some() && start.year == period.year && period.to < start.from {
            period.year = period.year.map(|y| y + 1);
            out.years.extend(period.year);
        }
    } else if !period.coarse {
        out.mask |= months(period.from, period.to);
    }
    out.periods.push(period);
}

/// The window of a text that names years, `year` the latest.
fn dated(text: &str, found: &Scan, year: i32, since_event: bool) -> StatedWindow {
    let fine: Vec<&Interval> = found.intervals.iter().filter(|i| !i.from.coarse).collect();
    let intervals: Vec<&Interval> = found
        .intervals
        .iter()
        .filter(|i| {
            !(i.from.coarse
                && i.to.is_none()
                && !i.ranged
                && fine.iter().any(|f| f.is_within(&i.from)))
        })
        .filter(|i| i.start().is_some())
        .collect();
    let first = NaiveDate::from_ymd_opt(year, 1, 1).unwrap_or_default();
    let starts = || intervals.iter().filter_map(|i| i.start());
    let mut end = None;
    let mut after = if intervals.is_empty() {
        // Only a year: it lasts the year, unless something began in it.
        if has(text, STARTS) {
            After::Lasting
        } else {
            After::Running
        }
    } else {
        After::Over
    };
    for interval in &intervals {
        match interval.end() {
            Ok(date) => end = end.max(Some(date)),
            Err(open) => after = after.max(open),
        }
    }
    if has(text, YEARLY) {
        after = After::Lasting;
    }
    if after == After::Lasting && has(text, RUNS_OUT) {
        after = After::Running;
    }
    if after == After::Over {
        if has(text, ALWAYS) && !found.closed_range {
            after = After::Running;
        } else if since_event || has(text, ALWAYS) || later_round(text) {
            after = After::Unsure;
        }
    }
    StatedWindow::Dated {
        start: starts().min().unwrap_or(first),
        end,
        latest: starts().max().unwrap_or(first),
        year,
        after,
        term: text.contains("학기"),
    }
}

/// What `text` states. See the module documentation.
pub fn read(text: &str) -> StatedWindow {
    let squashed: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '∼' | '～' | '〜' | '–' | '—' | '―' | '→' => '~',
            _ => c,
        })
        .collect();
    let text = WEEKDAY.replace_all(&squashed, "");
    let text = DASHED_RANGE.replace_all(&text, "$1~$2");
    let found = scan(&text);
    // Counted from the applicant's own event: a date beside it says which
    // events count, unless it is a period of its own.
    let since_event = SINCE_EVENT.is_match(&text);
    if since_event && !found.closed_range {
        return StatedWindow::Open;
    }
    if let Some(year) = found.years.iter().copied().max() {
        return dated(&text, &found, year, since_event);
    }
    if has(&text, ALWAYS) {
        return StatedWindow::Open;
    }
    let mut mask = found.mask;
    if mask == 0 {
        for period in &found.periods {
            mask |= months(period.from, period.to);
        }
    }
    if mask != 0 {
        if found.dangling {
            // "1월 ~ 예산소진시까지": through the year.
            let first = mask.trailing_zeros() + 1;
            mask |= months(first, 12);
        }
        return StatedWindow::Season(mask);
    }
    if has(&text, REPEATED) {
        StatedWindow::Open
    } else {
        StatedWindow::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        text.parse().unwrap()
    }

    /// Every sentence is a stored 신청기한; the day is the replay's.
    #[test]
    fn stated_periods_are_read_on_a_december_day() {
        use WindowState::*;
        let today = day("2026-12-23");
        for (text, state) in [
            // Years, as before, and two-digit ones.
            ("2025년 2~4월중 신청예정", Past),
            ("2025-07-14 ~ 예산소진 시까지", Past),
            ("'25.1월중", Past),
            ("2024년", Past),
            // Half-years, quarters and months of this year.
            ("2026년 상반기", Past),
            ("2026년도 1분기", Past),
            ("2026. 1. ~ 3.", Past),
            ("2026.1.~2026.2.", Past),
            ("26.5.11~26.5.29", Past),
            ("26.1.29. ~ 2.13.", Past),
            ("26년기준 11월 2일 ~ 11월 13일", Past),
            ("2026-2학기 신청기간 : 2026.7.1.~2026.11.17.", Past),
            ("(상반기)2026. 3 ~ 4월 / (하반기)2026. 8 ~ 9월", Past),
            (
                "26.3.23.~26.11.30. (예산소진시 조기마감 될수 있습니다.)",
                Past,
            ),
            ("2026.3. ~12.11.", Past),
            ("2026.2월까지", Past),
            (
                "(1차) 2025. 12. 17. ~ 2026. 1. 9., (2차) 2026. 4. 17 ~ 2026. 5. 6.",
                Past,
            ),
            // Not over: later end, no end, or only a start.
            ("2026년 하반기 예정", Open),
            ("2026. 3. ~ 12.", Open),
            ("2026. 12. ~ 2027. 1.", Open),
            ("2026. 10.~2027. 4.", Open),
            ("2026.12.01.", Unknown),
            ("'26.1월 ~ 연간 계획된 예산소진 시까지", Open),
            ("2026. 10. 22.(목) ~ 백신 소진시까지", Open),
            ("26.4.부터", Open),
            ("'26.6월 출시", Unknown),
            ("2026년 1월 중(※ 취약계층: 상시 신청 가능)", Open),
            ("2026년", Open),
            ("2027. 3. 2.(화) ~ 2027. 9. 1.(수)", OffSeason),
            // Every year.
            ("매년 1월", OffSeason),
            ("매년 01-01~01-31", OffSeason),
            ("매년 상반기", OffSeason),
            ("1-3월중 신청", OffSeason),
            ("신청: 2,5,8,11월", OffSeason),
            ("매년 2월까지", OffSeason),
            ("매년 연초", OffSeason),
            ("상반기 3~4월. 하반기 9~10월", OffSeason),
            ("9. 9. ~ 9. 30.", OffSeason),
            ("하반기", Open),
            ("매년 11월~2월", Open),
            ("12월말~1월초", Open),
            ("매년 연말 ~ 연초", Open),
            ("1월 ~ 예산소진시까지", Open),
            // Any time, or from the applicant's own event.
            ("상시신청", Open),
            ("수시신청(예산소진시까지)", Open),
            ("매월 1일~15일", Open),
            ("출생일로부터 1년 이내", Open),
            (
                "태아 기형아 검사일로부터 6개월 이내(2026. 1. 1. 이후인 건에 한하여 지원)",
                Open,
            ),
            // States no time.
            ("-", Unknown),
            ("", Unknown),
            ("접수기관 별 상이", Unknown),
            ("사업별 공고 확인", Unknown),
            ("추후 공지", Unknown),
            ("매년", Unknown),
            ("20년 이상 거주자", Unknown),
            ("정확한 신청기간은 041-660-2374로 문의바랍니다.", Unknown),
        ] {
            assert_eq!(read(text).on(today), state, "{text}: {:?}", read(text));
        }
    }

    /// Hiding needs an end the text states. A date that only starts
    /// something, an end next year, and a later round without dates are no
    /// end.
    #[test]
    fn a_period_without_a_stated_end_is_never_past() {
        use WindowState::*;
        let today = day("2026-12-23");
        for (text, state) in [
            // The date starts something.
            ("2026. 7. 1. 시행", Unknown),
            ("2026.7.1. 신청개시", Unknown),
            ("2026년 3월 3일 9시 신청 시작", Unknown),
            ("2026년 9월 오픈", Unknown),
            ("2026년 7월 신설", Unknown),
            ("2026. 7월 신청 시작", Unknown),
            ("2025. 7. 1. 시행", Unknown),
            ("2026년 10월 예정", Unknown),
            ("2026년 7월 1일부터 시행", Open),
            ("2026. 9. 1. 접수 시작, 예산 소진 시 마감", Open),
            ("2026-03-02 ~", Open),
            // The end is next year or the end of this one.
            ("2026년 1월 ~ 익년 2월", Open),
            ("2026년 3월 ~ 다음해 4월", Open),
            ("2026. 9. 1. ~ 익년 2. 28.", Open),
            ("2026년 1월 1일 ~ 연말", Open),
            ("2026.11.1. ~ 1.31.", Open),
            ("2025년 1월 ~ 익년 2월", Past),
            // Another round follows.
            ("1차 2026.3~4월 , 2차 하반기", Open),
            ("2026년 상반기(3월) / 하반기(미정)", Open),
            ("2026.6.30.까지 1차, 2차는 추후공고", Unknown),
            ("2026. 3. 2. ~ 11. 30. (추가모집 진행 중)", Unknown),
            ("2026. 3. 2. ~ 11. 30. (추가모집 12월 중)", Open),
            // The dates say whose event counts.
            ("출생일로부터 1년 이내 (2026.1.1.~6.30. 출생아)", Unknown),
            // Other ways to write a range.
            ("2026. 1. 2 - 12. 31", Open),
            ("2026. 1. 2. – 2026. 12. 31.", Open),
            ("2026.1.1.→2026.12.31.", Open),
            ("2026. 1. 2. – 3. 31.", Past),
            ("2026년 10월(하반기~)", Open),
            // Ends the text states.
            ("상반기 공고(~26. 2. 4.)", Past),
            ("00020220 ~ 20260308", Past),
            ("2026년 8월~10월 예정", Past),
            ("2026.6.30.까지", Past),
            ("2026. 11. 30. 18:00까지", Past),
            ("2026. 5월 신청 마감", Past),
            ("2026년 7월 모집", Past),
            ("2026.8월중", Past),
            ("2026년 1월(상반기), 7월(하반기)", Past),
            ("2026.4.~ 9.  매월 1~10일 신청", Past),
            ("2026. 1. 29.(목) ~ 상반기 지원규모 소진 시까지", Past),
        ] {
            assert_eq!(read(text).on(today), state, "{text}: {:?}", read(text));
        }
    }

    /// Nobody rewrites the sentence on the day the next round opens: the
    /// cycle after a stated intake is unknown, and never open.
    #[test]
    fn the_cycle_after_a_past_intake_is_unknown() {
        use WindowState::*;
        for (text, days) in [
            // Termly: from the next half-year (한국장학재단's loans opened on
            // 5 January of 2026).
            (
                "2026-2학기 신청기간 : 2026.7.1.~2026.11.17.",
                &[
                    ("2026-11-17", Open),
                    ("2026-12-31", Past),
                    ("2027-01-01", Unknown),
                    ("2027-08-01", Unknown),
                    ("2028-01-01", Past),
                ][..],
            ),
            (
                "2026-1학기 신청기간 : 2026.1.5.~2026.5.20.",
                &[("2026-06-30", Past), ("2026-07-01", Unknown)],
            ),
            // Yearly: from the new year until the day it ended last year.
            (
                "2026. 1. ~ 3.",
                &[
                    ("2026-12-31", Past),
                    ("2027-01-01", Unknown),
                    ("2027-03-31", Unknown),
                    ("2027-04-01", Past),
                    ("2028-02-01", Past),
                ],
            ),
            (
                "2026년 상반기",
                &[("2026-12-31", Past), ("2027-01-01", Unknown)],
            ),
            ("2024. 2. ~ 2. 29.", &[("2025-02-28", Unknown)]),
            // The text itself says every year.
            (
                "매년 2월경, 2024년 8월경 추가모집 예정",
                &[("2026-12-23", Unknown)],
            ),
            // A budget that ran out with its year.
            ("2026. 3. 3. ~ 자금 소진 시", &[("2027-01-01", Past)]),
        ] {
            for (on, state) in days {
                assert_eq!(read(text).on(day(on)), *state, "{text} on {on}");
            }
        }
    }

    #[test]
    fn a_season_opens_in_its_months_and_a_year_ends_by_itself() {
        let season = read("매년 1~2월");
        assert_eq!(season.on(day("2027-01-05")), WindowState::Open);
        assert_eq!(season.on(day("2027-03-01")), WindowState::OffSeason);
        let budget = read("2026. 3. 3. ~ 자금 소진 시");
        assert_eq!(budget.on(day("2026-02-01")), WindowState::OffSeason);
        assert_eq!(budget.on(day("2026-12-31")), WindowState::Open);
        assert_eq!(budget.on(day("2027-01-01")), WindowState::Past);
    }
}
