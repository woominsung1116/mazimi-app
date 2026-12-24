//! When a notice says it takes applications, read from its free-text period
//! ("2026년 상반기", "매년 1월", "상시신청").
//!
//! Most of the catalogue has no deadline column, only such a sentence. A
//! window that is wholly past closes the row, a yearly season ranks it down
//! outside the season, and a sentence that states no time is unknown. Only
//! what is written is read: no season is guessed. A past intake says nothing
//! of the next one, so the cycle after it is unknown, not closed and not
//! open.
//!
//! Past hides a row, so it needs proof ([`StatedWindow::over`]): a stated
//! end that has gone by in a sentence whose every word is accounted for
//! ([`SETTLED`]), or words saying the intake itself is over
//! ([`closed_notice`]). Whatever else a sentence says, known or not, leaves
//! it open or unknown.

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
    /// sentence states, `latest` the start of its last period, `intake` that
    /// of the last one it says applications are taken in ([`Interval::intake`]),
    /// `after` what it says of the time once `end` is over.
    Dated {
        start: NaiveDate,
        end: Option<NaiveDate>,
        latest: NaiveDate,
        intake: Option<NaiveDate>,
        year: i32,
        after: After,
        /// The intake is a school term's ("2026-2학기 신청기간").
        term: bool,
        /// `start` and `end` are stated days, not the first and last of a
        /// month, half-year or year: only a stated day is shown as a date.
        start_day: bool,
        end_day: bool,
    },
    /// Said to be over, by the source's badge or a reviewed notice: from
    /// `from` to the day before `until`, or until told otherwise.
    Closed {
        from: NaiveDate,
        until: Option<NaiveDate>,
    },
}

/// What a dated sentence leaves open once its last stated end is over, the
/// least open first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum After {
    /// Every period has a stated end, and the text says nothing else.
    Over,
    /// A period without a readable end, or words that may tell of another.
    Unsure,
    /// A date that starts something ("2026. 7. 1. 시행"), or an intake the
    /// text says comes every year.
    Lasting,
    /// From a start, or until the money or the places run out: open through
    /// `year`, and nothing says until when after it.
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
        if self.over(today) {
            return WindowState::Past;
        }
        match self {
            Self::Unknown => WindowState::Unknown,
            Self::Open => WindowState::Open,
            Self::Season(months) if months & (1 << today.month0()) != 0 => WindowState::Open,
            Self::Season(_) => WindowState::OffSeason,
            Self::Dated { start, .. } if start > today => WindowState::OffSeason,
            Self::Dated { end: Some(end), .. } if end >= today => WindowState::Open,
            Self::Dated { year, after, .. } if after == After::Running && year >= today.year() => {
                WindowState::Open
            }
            Self::Dated { .. } | Self::Closed { .. } => WindowState::Unknown,
        }
    }

    /// The proof that the intake is over on `today`, and the only way to
    /// [`WindowState::Past`].
    fn over(self, today: NaiveDate) -> bool {
        match self {
            Self::Closed { from, until } => {
                from <= today && until.is_none_or(|until| today < until)
            }
            Self::Dated {
                end: Some(end),
                after: After::Over,
                term,
                ..
            } => end < today && !next_cycle(end, term, today),
            _ => false,
        }
    }
}

/// Whether `today` is in the cycle after an intake that ended on `end`: a
/// new round may be open although nobody has rewritten the sentence. A
/// term's intake is followed by the next half-year's, any other by the next
/// year's until the same day. Only that one cycle: a sentence left alone for
/// longer says nothing of today.
fn next_cycle(end: NaiveDate, term: bool, today: NaiveDate) -> bool {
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

// Open whatever months are named beside it, where [`standing`] finds it.
pattern!(
    ALWAYS,
    r"(?:상시|수시|연\s?중)(?:\s*(?:상시|수시|연\s?중))*(?:\s?(?:무휴|내내|언제나)|로)?"
);
// Taking applications, or the end of the word: "상시신청", "연중 추가 접수",
// "수시(…)". Not "공고문 수시 참고", "연중계획", "연중 모집공고", "상시신청 불가".
pattern!(
    TAKEN,
    r"^\s*(?:추가\s*)?(?:신청|접수|모집|가입|청구|이용|채용|지원|실시|운영|가능)(?P<other>공고|대상|계획|\s*(?:불가|중단))?"
);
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
fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

fn has_end(text: &str, ends: &[&str]) -> bool {
    ends.iter().any(|end| text.ends_with(end))
}

/// `text` with full-width forms ("（", "：", "２") and the prime as ASCII.
fn half_width(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            '\u{3000}' => ' ',
            // The prime of "′25. 1.".
            '\u{2032}' => '\'',
            _ => c,
        })
        .collect()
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
            NaiveDate::from_ymd_opt(year, self.to, b).unwrap_or(last),
        ))
    }
}

/// Whether `start..=end` is whole calendar years: a budget's or a business
/// year, which says nothing of when applications are taken.
pub fn whole_years(start: NaiveDate, end: NaiveDate) -> bool {
    (start.month(), start.day(), end.month(), end.day()) == (1, 1, 12, 31)
}

/// One stretch of time the text names: a period alone, or a range.
struct Interval {
    from: Period,
    to: Option<Period>,
    /// "~" or "부터" follows.
    ranged: bool,
    /// Only "~" comes before it: an end without a start ("~26. 2. 4.").
    until: bool,
    /// The words before it, from the last separator or period.
    label: String,
    /// The words after it, to the next separator.
    tail: String,
    tail_open: bool,
}

impl Interval {
    /// The day it ends on is written out ("~ 5.20.", not "~ 5월").
    fn ends_on_a_day(&self) -> bool {
        self.to.unwrap_or(self.from).days.is_some()
    }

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
            // "~상반기 예산 소진 시까지": the money's end within it, not its
            // last day. A stated day stays one.
            if to.days.is_none() && has(&self.tail, RUNS_OUT) {
                return Err(After::Running);
            }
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

    /// Its start, when it is a time to apply in: neither whole years nor the
    /// period of something else ("지급기간 2026.7월~12월").
    fn intake(&self) -> Option<NaiveDate> {
        pattern!(
            APPLYING,
            r"(?:신청|접수|모집|가입)(?:기간|기한|일정)?[:(]*@|@.*(?:신청|접수|모집|가입)(?:예정|시작)?$"
        );
        let start = self.start()?;
        let words = format!("{}{PERIOD}{}", self.label, self.tail);
        let applying =
            SETTLED.is_match(&words) || APPLYING.is_match(&words) || has(&self.tail, RUNS_OUT);
        let whole = self.end().is_ok_and(|end| whole_years(start, end));
        (applying && !whole).then_some(start)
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
    /// A separator came after the range left open: "5. ~ / 7. 1. ~" is two.
    parted: bool,
    /// "~" was the last thing read, a year aside.
    after_tilde: bool,
    /// The words since the last separator or period.
    label: String,
    /// The text with each period as [`PERIOD`] and the years left out.
    rest: String,
}

/// A period's place in [`Scan::rest`].
const PERIOD: char = '@';

fn scan(text: &str) -> Scan {
    let mut out = Scan {
        intervals: Vec::new(),
        periods: Vec::new(),
        years: Vec::new(),
        mask: 0,
        closed_range: false,
        dangling: false,
        parted: false,
        after_tilde: false,
        label: String::new(),
        rest: String::new(),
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
            out.dangling &= !out.parted;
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
                out.rest.extend((from != month).then_some('~'));
                out.rest.push(PERIOD);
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
            let ranged = out.dangling && !out.parted;
            out.dangling = false;
            out.rest.push(PERIOD);
            out.interval(period, ranged);
            push(&mut out, period, ranged);
        }
        if taken == 0 {
            let c = rest.chars().next().expect("rest is not empty");
            taken = c.len_utf8();
            if matches!(c, ',' | '/' | '※' | ';') {
                out.parted = true;
            } else if c == '~' {
                out.dangling = true;
                out.parted = false;
            } else if rest.starts_with("부터") {
                out.dangling = true;
                out.parted = false;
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
        let label = std::mem::take(&mut self.label);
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
            label,
            tail: String::new(),
            tail_open: true,
        });
        self.after_tilde = false;
    }

    /// Words that are no date: the tail of the interval before them.
    fn words(&mut self, words: &str) {
        self.rest.push_str(words);
        if words.contains([',', '/', '※', ';']) {
            self.label.clear();
        } else {
            self.label.push_str(words);
        }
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

// What may stand beside the periods of an intake that is wholly stated: the
// words of taking applications, the number of a round, and what can only end
// a stated range sooner ("~4월(예산 소진 시까지)"). A list of what is known,
// so that a word nobody thought of never hides a row.
pattern!(
    SETTLED,
    r"(?x)^(?:[가-힣]{2,3}[군구])?(?:
        [@~.,/()\[\]※:;·*○-] | \\N
      | 신규 | 신청 | 접수 | 모집 | 선착순 | 현재
      | 기[간한] | 기간중 | 학?년도? | 기준 | 2[0-9]년 | 까지 | 마감 | 완료 | 종료 | 예산소진
      | [0-9]{1,2}(?::[0-9]{2}|시(?:[0-9]{2}분)?)까지 | 000[0-9]{5} | 공고일?\(?~@
      | (?:[1-9](?:차|기|회차|학기)(?:신청|접수|모집|기간|[:().-])*)?
        @일?\.?(?:중순|중|초|말|경)?(?:신청|접수|모집|진행|실시)*(?:예정)?(?:\([1-9]차\))?
      | ~@일?\.?(?:매월[0-9~]+일
          | [(※]*(?:단,)?(?:예산|자금|재원|사업비|한도|[가-힣]{2}규모)소진시(?:까지)?
            (?:조기(?:마감|종료)(?:될수있(?:음|습니다)|가능)?)?)
    )*$"
);

/// Whether the text says nothing of its intake but the periods in `found`:
/// no word of anything else, no intake without its period, no later year, no
/// first round alone, no half-year or quarter without the year's last.
fn settled(found: &Scan, end: Option<NaiveDate>) -> bool {
    pattern!(ROUND, r"([1-9])(?:차|기|회차)");
    let rounds: Vec<&str> = ROUND
        .captures_iter(&found.rest)
        .map(|c| c.extract::<1>().1[0])
        .collect();
    // "26년" with no date after it.
    pattern!(BARE_YEAR, r"(2[0-9])년");
    let bare_years = BARE_YEAR
        .captures_iter(&found.rest)
        .filter_map(|c| Some(2000 + number(&c, 1)? as i32));
    let year = found.years.iter().copied().chain(bare_years).max();
    let part = found.periods.iter().filter(|p| p.coarse).map(|p| p.to);
    let dated = |interval: &Interval| interval.from.coarse || interval.start().is_some();
    // ", 모집" tells of an intake as much as ", 모집 예정" does.
    let told = |part: &str| {
        part.contains(PERIOD)
            || has(part, &["마감", "완료", "종료"])
            || !has(part, &["신청", "접수", "모집"])
    };
    SETTLED.is_match(&found.rest)
        && parts(&found.rest, &['(', ')', '[', ']', ',', '/', '※', ';']).all(told)
        && found.intervals.iter().all(dated)
        && year <= end.map(|end| end.year())
        && part.max().is_none_or(|month| month == 12)
        && rounds.len() <= found.intervals.len()
        && (rounds.is_empty() || rounds.iter().any(|round| *round != "1"))
}

// A statement, whole, that the intake is over: "접수마감", "26년 접수 마감",
// "신규 사업참여 신청 종료", "2026년은 신규 대상자 미 모집".
pattern!(
    BADGE,
    r"(?x)^(?:['’]?(?:20)?(?P<year>[0-9]{2})(?:
          년도?[은는]? | [년.](?P<since>[0-9]{1,2}월)부터 ))?
      (?:현재)?(?:
          (?:신규|추가|사업|대상자?|참여|가입|신청|접수|모집)*
            (?:마감|(?:신청|접수|모집|가입)(?:종료|완료|중단))
        | 신규(?:사업|대상자?|참여|가입|신청|접수|모집)*(?:불가|미모집|미지원|계획없음)
      )$"
);
// Beside it, an intake that is always on: what the badge closed.
pattern!(STANDING, r"^(?:상시|수시|연중|신청|접수|모집|가능)*$");

/// The parts of `text` between brackets and separators, none empty.
fn parts<'a>(text: &'a str, separators: &'a [char]) -> impl Iterator<Item = &'a str> {
    text.split(separators).filter(|part| !part.is_empty())
}

/// The source's own words that the intake is over: a badge in the
/// programme's name `title`, or its period `text`. They hold for the year
/// they name, else the year the row was `written`; the year after, a new
/// intake may be open. `None` when neither year is known, and for anything
/// but a bare badge: a condition ("선착순 접수마감"), a day ("매월 20일
/// 접수마감"), one round or region of several, or an intake the text still
/// has ahead.
pub fn closed_notice(title: &str, text: &str, written: Option<NaiveDate>) -> Option<StatedWindow> {
    pattern!(
        OTHER_INTAKE,
        r"[0-9](?:차|기)|(?:신청|접수|모집)(?:중(?:[^단]|$)|예정|가능)"
    );
    let squash = |text: &str| -> String { text.chars().filter(|c| !c.is_whitespace()).collect() };
    let (title, text) = (squash(title), squash(text));
    let bare = |part: &&str| BADGE.is_match(part);
    let said: Vec<&str> = parts(&text, &['(', ')', '[', ']', ',', '/', '※', '-']).collect();
    let standing = said
        .iter()
        .all(|part| bare(part) || STANDING.is_match(part));
    let badge = if standing && said.last().is_some_and(bare) {
        said.last().copied()?
    } else {
        // The name's badge speaks of the one intake the text states, if it
        // had begun when the badge was written.
        let begun = match read(&text) {
            StatedWindow::Dated {
                latest,
                after: After::Over,
                ..
            } => written.is_some_and(|written| latest <= written),
            _ => false,
        };
        if !(standing || begun) || OTHER_INTAKE.is_match(&title) {
            return None;
        }
        // A whole bracket, or what follows the name after a dash.
        let after_dash = title.rsplit(['(', ')', '[', ']', '-']).next();
        parts(&title, &['(', ')', '[', ']'])
            .chain(after_dash)
            .find(bare)?
    };
    let found = BADGE.captures(badge)?;
    let named = found.name("year").filter(|_| found.name("since").is_none());
    let year = match named {
        Some(year) => 2000 + year.as_str().parse::<i32>().ok()?,
        None => written?.year(),
    };
    Some(StatedWindow::Closed {
        from: NaiveDate::from_ymd_opt(year, 1, 1)?,
        until: NaiveDate::from_ymd_opt(year + 1, 1, 1),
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

/// The window of a text that names years, `year` the latest; `always` as
/// [`standing`] says.
fn dated(text: &str, found: &Scan, year: i32, always: bool) -> StatedWindow {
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
    // The same in brackets: "~상반기(예산 소진 시까지)".
    let to_coarse = |i: &&Interval| i.to.is_some_and(|to| to.coarse);
    if intervals.iter().any(to_coarse) && has(text, RUNS_OUT) {
        after = After::Running;
    }
    if has(text, YEARLY) {
        after = After::Lasting;
    }
    if after == After::Lasting && has(text, RUNS_OUT) {
        after = After::Running;
    }
    if after == After::Over {
        if always && !found.closed_range {
            after = After::Running;
        } else if !settled(found, end) {
            after = After::Unsure;
        }
    }
    StatedWindow::Dated {
        start: starts().min().unwrap_or(first),
        end,
        latest: starts().max().unwrap_or(first),
        intake: intervals.iter().filter_map(|i| i.intake()).max(),
        year,
        after,
        term: text.contains("학기"),
        start_day: intervals
            .iter()
            .filter(|i| i.start() == starts().min())
            .any(|i| i.from.days.is_some() && !i.until),
        end_day: intervals
            .iter()
            .any(|i| end.is_some() && i.end().ok() == end && i.ends_on_a_day()),
    }
}

/// Whether `text` says in a word of its own that applications are taken at
/// any time, and gives that word no months and no separate notice: not
/// "접수시기", "수시: 1월~2월", "상시신청(매년 2~11월)", "4월부터 11월까지 상시".
pub(crate) fn standing(text: &str) -> bool {
    let text = without_denied(&half_width(text));
    let text = text.as_str();
    let hangul = |c: char| ('가'..='힣').contains(&c);
    let months = |text: &str| {
        let squashed: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        !scan(&squashed).periods.is_empty()
    };
    // Months of a payment are not the intake's, and a notice to read is no
    // notice to wait for ("공고문 참조").
    pattern!(BY_NOTICE, r"공고(?:[^문]|$)");
    pattern!(PAYMENT, r"^[^신접모]*지급[^신접모]*$");
    let bounds = |text: &str| (months(text) && !PAYMENT.is_match(text)) || BY_NOTICE.is_match(text);
    // The bracket `text` starts with, others within it, and what follows it.
    let bracket = |text: &str| -> Option<(String, String)> {
        let inner = text.strip_prefix(['(', '['])?;
        let mut depth = 1;
        let end = inner.char_indices().find_map(|(at, c)| {
            depth += match c {
                '(' | '[' => 1,
                ')' | ']' => -1,
                _ => 0,
            };
            (depth == 0).then_some(at)
        });
        let end = end.unwrap_or(inner.len());
        let after = inner.get(end + 1..).unwrap_or("");
        Some((inner[..end].to_owned(), after.to_owned()))
    };
    ALWAYS.find_iter(text).any(|word| {
        let before = text[..word.start()].trim_end();
        let joined = before.len() == word.start() && before.ends_with(hangul);
        if joined && !before.ends_with("까지") {
            return false;
        }
        let after = &text[word.end()..];
        let taken = TAKEN.captures(after);
        if taken.as_ref().is_some_and(|c| c.name("other").is_some()) {
            return false;
        }
        let rest = taken.as_ref().map_or(after, |c| &after[c[0].len()..]);
        let rest = rest.trim_start();
        let beside = bracket(rest);
        // "수시(추가자금)배정": the noun follows the bracket.
        let noun = beside.as_ref().map_or(rest, |(_, after)| after);
        if taken.is_none() && noun.starts_with(hangul) && !TAKEN.is_match(noun) {
            return false;
        }
        let said = beside.map(|(inside, _)| inside).or_else(|| {
            // "수시: 1월~2월", "수시 1월~2월".
            let digit = |c: char| c.is_ascii_digit();
            let after = rest
                .strip_prefix(':')
                .or(rest.starts_with(digit).then_some(rest))?;
            Some(after.split([',', '/', '○']).next()?.to_owned())
        });
        // "4월부터 (11월 말까지) 상시", "3월~11월 상시": the range before it.
        let range = before.trim_end_matches([')', ']']);
        let range = range.rsplit(['(', '[', ',', '/', '○']).next();
        let range = range.filter(|range| has_end(range, &["까지", "부터", "월", "일"]));
        !said.is_some_and(|said| bounds(&said)) && !range.is_some_and(months)
    })
}

/// `text` without "별도 모집 없음" and the like: that nothing further is
/// announced is no word against the intake.
pub(crate) fn without_denied(text: &str) -> String {
    pattern!(DENIED, r"별도의?\s*(?:모집|공고|공지|신청)\s*없음");
    DENIED.replace_all(text, "").into_owned()
}

/// The earliest year `text` names.
pub(crate) fn first_year(text: &str) -> Option<i32> {
    let squashed: String = half_width(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    scan(&squashed).years.into_iter().min()
}

/// Whether `text` counts from the applicant's own event ("상해일로부터 3년").
pub(crate) fn since_event(text: &str) -> bool {
    let squashed: String = half_width(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    SINCE_EVENT.is_match(&squashed)
}

/// The latest year `text` names.
pub(crate) fn last_year(text: &str) -> Option<i32> {
    let squashed: String = half_width(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    scan(&squashed).years.into_iter().max()
}

/// Whether `text` says applications are taken at any time ("상시신청",
/// "연중"), and names no period.
pub fn always(text: &str) -> bool {
    standing(text) && read(text) == StatedWindow::Open
}

/// What `text` states. See the module documentation.
pub fn read(text: &str) -> StatedWindow {
    let always = standing(text);
    let squashed: String = half_width(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '∼' | '〜' | '–' | '—' | '―' | '→' => '~',
            _ => c,
        })
        .collect();
    let text = WEEKDAY.replace_all(&squashed, "");
    let text = DASHED_RANGE.replace_all(&text, "$1~$2");
    let mut found = scan(&text);
    // "12월~1월에 공고하여 매년 상반기 신청": the notice's months are not the
    // intake's when the text goes on to name that.
    pattern!(
        NOTICED,
        r"[0-9]{1,2}(?:월?(?:초|말)?[~,·-][0-9]{1,2})*월(?:초|말|중|경)*에?(?:사업|모집)?공고(?:하여|하고|후)"
    );
    let without = NOTICED.replace_all(&text, "");
    if without != text {
        let after = scan(&without);
        if !after.periods.is_empty() {
            found = after;
        }
    }
    // Counted from the applicant's own event: a date beside it says which
    // events count, unless it is a period of its own.
    let since_event = SINCE_EVENT.is_match(&text);
    if since_event && !found.closed_range {
        return StatedWindow::Open;
    }
    if let Some(year) = found.years.iter().copied().max() {
        return dated(&text, &found, year, always);
    }
    if always {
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
            ("2025-07-14 ~ 예산소진 시까지", Unknown),
            ("'25.1월중", Past),
            ("2024년", Unknown),
            // Half-years, quarters and months of this year.
            ("2026년 상반기", Unknown),
            ("2026년도 1분기", Unknown),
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

    /// Stored 신청기한: 상시, 수시 and 연중 count as words of their own that
    /// say when applications are taken, and not when the text bounds them.
    #[test]
    fn a_standing_word_is_a_word_about_the_intake() {
        for text in [
            "상시신청",
            "수시",
            "연 중",
            "연중수시",
            "연중신청가능",
            "연중접수기관에 문의",
            "연중(수시) → 시군청 복지 부서로 직접문의",
            "수시채용",
            "연중수시 [입영(소집)통지서 수령일~입영(소집)일로부터 6개월이 되는 날이 속한 달 말일까지 신청가능]",
            "상시 청구(사고발생일로부터 3년 이내 청구 가능)",
            "분만전까지 상시신청",
            "사업비 소진시까지상시신청",
            "시군 공고 후 상시신청",
            "상시신청이나 예산 조기 소진시 지원불가",
            "상시신청(단, 매월1일~15일 신청시, 당월 말일 지급 예정)",
            "연초 사업신청 기간 내 접수, 사업 추진 상황에 따라 연중 추가 접수 가능",
            "단체 : 2 ~ 3월 / 개인 : 연중",
            "인플루엔자(10월~익년 4월), 대상포진 및 백일해(연중)",
            "집중신청기간: 매년 12월~1월 초 / 상시신청 가능",
            "○ 정기접수: 매년 3월 초 및 9월 초 , ○ 수시접수: 정기접수 기간 이외 기간",
            "정기신청(3월 중) 및 수시신청(신규 선정배치 시)",
            "매년 12월 접수(연중 대기자 상시신청)",
            "연중무휴 접수",
            "연중내내",
            "연중 언제나",
            "상시로 신청",
            "상시신청（공고문 참조）",
            "공고일로부터 상시",
            "상시신청(1월, 7월 지급)",
        ] {
            assert!(always(text), "{text}: {:?}", read(text));
        }
        let season = |from, to| StatedWindow::Season(months(from, to));
        for (text, window) in [
            // Inside another word, or not about taking applications.
            ("국가공무원 시험 원서접수시", StatedWindow::Unknown),
            ("공고문에 접수시기 안내(매년 1월~2월)", season(1, 2)),
            (
                "장학금별 접수시기 상이(홈페이지 공지사항 내 공고문 수시 참고)",
                StatedWindow::Unknown,
            ),
            (
                "공모시(공모시기는 연중계획에 따름)",
                StatedWindow::Unknown,
            ),
            (
                "건강보험공단에서 대상자 수시 지원대상자 선정",
                StatedWindow::Unknown,
            ),
            // Bounded by months or by a separate notice.
            ("수시: 매년 1월중 ~ 2월초", season(1, 2)),
            ("상시신청(매년2~11월)", season(2, 11)),
            ("수시 또는 정기 접수(4~9월 중 2회)", season(4, 9)),
            (
                "1~2차 집중신청 기간 운영후에  4월 부터  (초: 11월 말까지 / 중고: 10월 말까지) 상시 신청 운영",
                season(4, 11),
            ),
            ("수시：1월～2월", season(1, 2)),
            ("상시신청（매년 2～11월）", season(2, 11)),
            ("수시 1월~2월", season(1, 2)),
            ("3월~11월 상시", season(3, 11)),
            ("상시신청 불가", StatedWindow::Unknown),
            ("상시접수 중단", StatedWindow::Unknown),
            // The months of the notice, not of the intake.
            (
                "전년 12월~1월에 사업 공고하여 매년 상반기 신청(1회) 및 정기배정, 수시(포기자금, 추가자금 등)배정",
                season(1, 6),
            ),
            ("매년 1월 공고 후 신청", season(1, 1)),
            ("연중 모집공고에 따름", StatedWindow::Unknown),
            ("연중 공고기한 내 신청가능", StatedWindow::Unknown),
            ("수시(공급물량 공고시)", StatedWindow::Unknown),
        ] {
            assert!(!always(text), "{text}");
            assert_eq!(read(text), window, "{text}");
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
            ("상반기 공고(~26. 2. 4.)", Unknown),
            ("00020220 ~ 20260308", Past),
            ("2026년 8월~10월 예정", Past),
            ("2026.6.30.까지", Past),
            ("2026. 11. 30. 18:00까지", Past),
            ("2026. 5월 신청 마감", Past),
            ("2026년 7월 모집", Past),
            ("2026.8월중", Past),
            ("2026년 1월(상반기), 7월(하반기)", Past),
            ("2026.4.~ 9.  매월 1~10일 신청", Past),
            // The money ends it, not the half-year.
            ("2026. 1. 29.(목) ~ 상반기 지원규모 소진 시까지", Open),
            ("2026.2.2.~상반기 예산소진시까지", Open),
            ("2026.2.2.~상반기(예산 소진 시까지)", Open),
            ("2026.2.2.~1분기 예산 소진 시까지", Open),
            ("2026.2.2.~6월 예산 소진 시까지", Open),
            ("2026.3.2.~3.31. 예산소진시까지", Past),
            ("2026.3.2.~3.31.(예산 소진 시까지)", Past),
            // One half or quarter of several.
            ("2026년 상반기 모집", Unknown),
            ("(상반기) 2026.3.2.~3.31.", Unknown),
            ("2026년 2분기", Unknown),
            ("2026년 상반기, 하반기 9월", Past),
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
            ("2024. 2. ~ 2. 29.", &[("2025-02-28", Unknown)]),
            // The text itself says every year.
            (
                "매년 2월경, 2024년 8월경 추가모집 예정",
                &[("2026-12-23", Unknown)],
            ),
            // Nothing says the money ran out with its year.
            (
                "2026. 3. 3. ~ 자금 소진 시",
                &[("2026-12-31", Open), ("2027-01-01", Unknown)],
            ),
        ] {
            for (on, state) in days {
                assert_eq!(read(text).on(day(on)), *state, "{text} on {on}");
            }
        }
    }

    /// Past needs a stated end with nothing later in the text. Each of these
    /// read as Past on some day before.
    #[test]
    fn past_needs_an_end_and_nothing_later() {
        let mut wrong = Vec::new();
        for text in [
            // Only a start, or a year: open in its year, unknown after it.
            "2026-07-06 ~",
            "2026. 4월~",
            "26.4.부터",
            "2026년 3월부터 접수예정",
            "2026년 1월 중(※ 취약계층: 상시 신청 가능)",
            "2025-07-14 ~ 예산소진 시까지",
            "2024년",
            // A later intake.
            "2026.9.1.~9.30., 다음 모집 2027.1.4.",
            "2026. 3. 1. ~ 3. 31. / 2027년 1월 재모집",
            "2026년 3월 / 2027년 1월 5일 공고 예정",
            "2026. 3. 1. ~ 3. 31. / 2027년 모집",
            "2026.3.2.~3.31. 2027년",
            // An end that is none.
            "2026년 7월(예산 소진 시까지)",
            "2026년 3월 (매월 신청 가능)",
            "2026. 3. 1. ~ 3. 31. 이후 매월 신청",
            "집중신청기간 2026. 3. 2. ~ 3. 20. (이후에도 신청 가능)",
            "2026년 3월 공고 예정",
            "1차 2026. 3. 1. ~ 3. 31.",
            // Not an intake's period.
            "보장기간 : 2025. 1. 1. ~ 2025. 12. 31. (12개월간)",
            "사업기간 : 2026. 1.~2026. 6.",
        ] {
            let window = read(text);
            let first = day("2024-01-01");
            for on in (0..2200).map(|n| first + chrono::Days::new(n)) {
                if window.on(on) == WindowState::Past {
                    wrong.push(format!("{text} | {on}"));
                    break;
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// A date that starts something has no end, whatever its year.
    #[test]
    fn a_start_word_gives_no_end() {
        for text in [
            "2025. 7. 1. 시행",
            "2025년 9월 오픈",
            "2025년 9월 신청 시작",
            "2025년 신설",
        ] {
            assert!(
                matches!(
                    read(text),
                    StatedWindow::Dated {
                        end: None,
                        after: After::Lasting,
                        ..
                    }
                ),
                "{text}: {:?}",
                read(text)
            );
        }
    }

    #[test]
    fn only_a_bare_badge_closes_an_intake() {
        let written = Some(day("2026-10-28"));
        let on = day("2026-12-24");
        let state = |title: &str, text: &str| {
            closed_notice(title, text, written).map(|window| window.on(on))
        };
        let mut wrong = Vec::new();
        for (title, text, closed) in [
            ("예시", "신청마감", true),
            ("예시", "신규 사업참여 신청 종료", true),
            ("예시", "상시 신청(2026년 접수 마감)", true),
            ("예시", "26년 접수 마감", true),
            ("예시", "2026년은 신규 대상자 미 모집", true),
            ("예시", "2019. 7월부터 신규대상자 미지원", true),
            ("예시 (접수마감)", "", true),
            ("예시 (접수마감)", "20260202 ~ 20261231", true),
            ("예시 (추가모집 접수마감)", "상시신청", true),
            ("[2026년 마감][연수구] 예시", "상시신청", true),
            ("예시 - 신청 마감", "", true),
            // A condition or a date by which intakes close.
            ("예시", "상시신청 (선착순 접수 마감)", false),
            ("예시", "상시신청, 선착순 신청마감", false),
            ("예시", "매월 20일 접수 마감", false),
            ("예시", "매월 말일 신청마감", false),
            ("예시", "행사 7일 전까지 접수마감", false),
            ("예시", "상시신청(예산소진에 따라 신청마감)", false),
            ("예시", "상시신청(예산 소진 시 조기 신청마감)", false),
            ("예시", "신청불가", false),
            // One round, region or group of several.
            ("예시", "1기 모집완료, 2기 모집", false),
            ("예시", "서울지역 접수마감, 경기지역 상시 접수", false),
            ("예시", "2017년 이후 출생아 신규가입 불가", false),
            // No intake word, or a date beside it.
            ("학업(중단) 청소년 지원", "", false),
            ("보호(종료) 아동 지원", "", false),
            ("예시 (사업종료)", "", false),
            ("예시 (신청마감-12.31.)", "", false),
            ("예시 (예산소진-신청마감)", "", false),
            ("예시 (신청종료)", "", true),
            ("예시 (모집중단)", "", true),
            ("예시 (1차 접수마감, 2차 접수중)", "", false),
            ("예시 (접수마감) (2차 접수중)", "", false),
            ("예시 (1차 모집완료)", "2026.12.1.~2027.1.31.", false),
            ("예시 (1차 모집완료)", "상시신청", false),
            // A later intake under a badge in the title.
            (
                "예시 (접수마감)",
                "2026.9.1.~9.30., 다음 모집 2027.1.4.",
                false,
            ),
            ("예시 (접수마감)", "2026.12.1.~2027.1.31.", false),
            ("예시 (접수마감)", "매년 11~12월", false),
        ] {
            if (state(title, text) == Some(WindowState::Past)) != closed {
                wrong.push(format!("{title} | {text} | {:?}", state(title, text)));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        // What holds for one year says nothing of the next.
        let badge = closed_notice("예시", "신청마감", written).unwrap();
        for next in ["2027-01-01", "2028-06-01"] {
            assert_eq!(badge.on(day(next)), WindowState::Unknown);
        }
        assert_eq!(closed_notice("예시", "신청마감", None), None);
    }

    #[test]
    fn a_season_opens_in_its_months_and_a_year_ends_by_itself() {
        let season = read("매년 1~2월");
        assert_eq!(season.on(day("2027-01-05")), WindowState::Open);
        assert_eq!(season.on(day("2027-03-01")), WindowState::OffSeason);
        let budget = read("2026. 3. 3. ~ 자금 소진 시");
        assert_eq!(budget.on(day("2026-02-01")), WindowState::OffSeason);
        assert_eq!(budget.on(day("2026-12-31")), WindowState::Open);
        assert_eq!(budget.on(day("2027-01-01")), WindowState::Unknown);
    }
}
