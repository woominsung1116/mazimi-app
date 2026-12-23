//! `Past` hides a row, so it needs proof: a stated end that has gone by with
//! nothing later in the text, or words saying the intake itself is over.
//! Checked over every period sentence of the catalogue and every week of
//! seven years, not only on examples.

use chrono::{Datelike, Days, NaiveDate};
use mazimi_core::stated_window::{closed_notice, read, StatedWindow, WindowState};
use regex::Regex;

/// `end<TAB>sentence`: the last end a reader finds stated in the sentence
/// when nothing in it is later, open or uncertain, else `-`.
const SENTENCES: &str = include_str!("fixtures/stated_periods.tsv");

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn sentences() -> impl Iterator<Item = (Option<NaiveDate>, &'static str)> {
    SENTENCES.lines().map(|line| {
        let (end, text) = line.split_once('\t').unwrap();
        ((end != "-").then(|| day(end)), text)
    })
}

/// Every week from 2023 to 2029 and both sides of every new year.
fn days() -> Vec<NaiveDate> {
    let mut days: Vec<NaiveDate> = (0..365)
        .map(|week| day("2023-01-02") + Days::new(week * 7))
        .collect();
    for year in 2023..=2029 {
        days.push(NaiveDate::from_ymd_opt(year, 1, 1).unwrap());
        days.push(NaiveDate::from_ymd_opt(year, 12, 31).unwrap());
    }
    days
}

fn past(window: StatedWindow) -> Option<NaiveDate> {
    days()
        .into_iter()
        .find(|day| window.on(*day) == WindowState::Past)
}

#[test]
fn a_catalogue_sentence_is_past_only_after_the_end_it_states() {
    let mut wrong = Vec::new();
    let mut proven = 0;
    for (end, text) in sentences() {
        let window = read(text);
        proven += usize::from(end.is_some());
        for on in days() {
            let is_past = window.on(on) == WindowState::Past;
            // The year after the end is the next cycle, so the end alone
            // does not say when a past window is past; until the new year
            // it is.
            let expected = match end {
                None => Some(false),
                Some(end) if on <= end => Some(false),
                Some(end) if on.year() == end.year() => Some(true),
                Some(_) => None,
            };
            if expected.is_some_and(|expected| expected != is_past) {
                wrong.push(format!("{text} | {on} past={is_past}"));
                break;
            }
        }
    }
    assert!(proven > 100, "{proven}");
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

/// The last day a sentence writes, read with a plain grammar of its own
/// that shares nothing with the parser: strip what is no date, then take the
/// latest of the days, months, halves and quarters left.
fn written_end(text: &str) -> Option<NaiveDate> {
    let re = |pattern: &str| Regex::new(pattern).unwrap();
    let mut text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    for (noise, with) in [
        (
            r"\([월화수목금토일]\)|^000[0-9]{5}|[0-9]차-?|매월[0-9~]+일|[0-9]+시까지|※26년",
            "",
        ),
        (r"20[0-9]{2}-[12]학기", ""),
        (r"(20[0-9]{2})([01][0-9])([0-3][0-9])", "$1년$2월$3일"),
        (
            r"(^|[^0-9.])['’]?(2[0-9])(?:년(?:기준)?|\.)([0-9]{1,2}(?:[월.]|분기)|하반기)",
            "${1}20$2년$3",
        ),
        (r"(20[0-9]{2})(?:년도?|[.-])?", "$1년"),
    ] {
        text = re(noise).replace_all(&text, with).into_owned();
    }
    let month_end = |year: i32, month: u32| {
        let next = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
        NaiveDate::from_ymd_opt(next.0, next.1, 1)?.pred_opt()
    };
    let token = re(
        r"(20[0-9]{2})년|([0-9]{1,2})[월.-]([0-9]{1,2})(?:일|[^0-9월]|$)|([0-9]{1,2})(?:월|[.~,(]|$)|(하반기|4분기)",
    );
    let (mut year, mut month, mut end, mut half) = (None, 0, None, None);
    for c in token.captures_iter(&text) {
        let number = |group: usize| c.get(group).map(|m| m.as_str().parse::<u32>().unwrap());
        if let Some(named) = number(1) {
            (year, month) = (Some(named as i32), 0);
            continue;
        }
        if c.get(5).is_some() {
            half = month_end(year?, 12);
            continue;
        }
        let next = number(2).or(number(4))?;
        if next < month {
            year = year.map(|year| year + 1);
        }
        month = next;
        let day = number(3).and_then(|day| NaiveDate::from_ymd_opt(year?, month, day));
        end = end.max(day.or(month_end(year?, month)));
    }
    end.or(half)
}

/// The recorded ends are the ones the sentences write, and none rests on
/// words that say another intake may follow or that money decides the end.
#[test]
fn a_recorded_end_is_written_in_its_sentence() {
    let open = Regex::new(r"(?:반기|분기)[^0-9)]*소진|상시|매년|추후|부터").unwrap();
    let first = Regex::new(r"상반기|[1-3]분기").unwrap();
    let last = Regex::new(r"하반기|4분기").unwrap();
    let mut wrong = Vec::new();
    for (end, text) in sentences() {
        let Some(end) = end else { continue };
        let one_of_several = first.is_match(text) && !last.is_match(text);
        if written_end(text) != Some(end) || one_of_several || open.is_match(text) {
            wrong.push(format!("{end} {:?} {text}", written_end(text)));
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

/// Whatever a sentence says, another intake named after it is an intake a
/// reader could apply to.
#[test]
fn a_later_intake_in_the_text_is_never_past() {
    let mut wrong = Vec::new();
    for (_, text) in sentences() {
        for later in [
            ", 다음 모집 2031.1.4.",
            " / 2031년 1월 재모집",
            " / 2031년 1월 5일 공고 예정",
            " / 2031년 모집",
            " (2차 추후 공고)",
            ", 2차 모집",
            " / 모집 예정",
            " 이후 매월 신청",
            " (이후에도 신청 가능)",
            " (매월 신청 가능)",
            " (현재 접수중)",
            ", 그 외 지역 상시 접수",
            " / 2026. 7. 1. ~",
            " / 2026. 7. 1.부터",
            " / 2026. 7. 1. ~ 예산 소진 시까지",
        ] {
            let text = format!("{text}{later}");
            if let Some(on) = past(read(&text)) {
                wrong.push(format!("{text} | {on}"));
            }
            // Nor does such a text let a badge close the row.
            for title in ["예시 지원", "예시 지원 (접수마감)"] {
                if let Some(window) = closed_notice(title, &text, Some(day("2026-10-28"))) {
                    if let Some(on) = past(window) {
                        wrong.push(format!("{title} | {text} | {on}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}

/// Cut after its first "~", a sentence states only a start.
#[test]
fn a_start_without_an_end_is_never_past() {
    let mut wrong = Vec::new();
    let mut seen = 0;
    for (_, text) in sentences() {
        let Some((start, _)) = text.split_once(['~', '∼']) else {
            continue;
        };
        for open in ["~", "부터", "~ 예산 소진 시까지", "부터 접수예정"] {
            let text = format!("{start}{open}");
            seen += 1;
            if let Some(on) = past(read(&text)) {
                wrong.push(format!("{text} | {on}"));
            }
        }
    }
    assert!(seen > 400, "{seen}");
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong.join("\n"));
}
