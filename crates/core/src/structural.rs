//! Structural eligibility: the column-level conditions every programme carries
//! outside its rule tree (age band, residence regions, campus school,
//! enrollment statuses). One function serves both the recommendation filter
//! and the assistant's explanation, so a programme listed as `pass` can never
//! be explained as `fail`.
//!
//! Semantics, shared by every caller:
//! - Age: `min_age`/`max_age` via [`rule_engine::age_gate_on`] over the
//!   programme's [`rule_engine::AgeBasis`]: the exact 만 나이 on each
//!   reference day when the date of birth is known, else the bare birth year,
//!   whose boundary cohort is `Unknown`, not `Fail`. A birthday inside the
//!   window is `Unknown` too. A band the notice text contradicts, and an
//!   upper age it raises for military service, are read from
//!   [`crate::eligibility_text`] ([`age_status`]).
//! - Region: no regions = nationwide (no check), except a national row
//!   limited to a kind of area ([`NOTE_NATIONAL_AREA_CONDITION`]), which is
//!   `Unknown` and listed. `["unknown"]` = the source
//!   scope is unresolved → `Unknown` with `unresolved_scope`. Otherwise the
//!   saved region (canonicalised) must be listed. A notice that also admits
//!   people who work, study or are active in the area, or will move there,
//!   turns the mismatch (here and in the district check) into `Unknown` for
//!   the users that route is plausible for
//!   ([`crate::eligibility_text::EligibilityText::admits_from_outside`]).
//! - Exposure only ([`region_is_exposure`]): the `regions` of some rows say
//!   where the benefit is used or supplied, not where the applicant must
//!   live. Their region and district checks still decide who the row is
//!   shown to (`Fail` hides it) and carry `exposure_only`: a `Pass` is no
//!   condition met, and no caller states it as a residence condition. An
//!   undetermined district of such a row is no check at all.
//! - School: `campus_benefit` only. The selected school must resolve in the
//!   university catalogue and equal the programme's `university_id`; an
//!   unresolved school on either side is `Unknown` with `unresolved_scope`.
//! - Enrollment: any programme type whose normalized payload lists
//!   `enrollment_statuses` (non-empty array) requires one of them.
//! - District ([`district_check`]): a regional programme is for the whole
//!   sido only when that was collected (an empty `region_districts`, no
//!   listed district of the user's sido, or every one of them) or its
//!   provider is the sido government. With listed districts the user's `city_code` must be covered
//!   by one of their sido (`Fail` if not); a missing, or coarser (시 for a 구
//!   programme), `city_code` is `Unknown` with "시·군·구 확인 필요". With no
//!   collected districts (`None`) the scope inside the sido is undetermined:
//!   `Unknown`, listed but never confirmed. A catalogue list filtered to one
//!   district hides exactly the `Fail` rows ([`DistrictFilter`]).
//!
//! Listing policy ([`listable`]): a recommendation hides `Fail` and any
//! unresolved scope (a university-only or region-unresolved offer is not a
//! nationwide offer). The explanation shows those as `Unknown`, never `Fail`.
use crate::{
    eligibility_text::EligibilityText,
    models::{ExclusionReason, Program},
    rule_engine::{self, RuleVerdict},
};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    Age,
    Region,
    School,
    Enrollment,
    District,
    /// Who among individuals the row is reserved for
    /// ([`crate::audience::membership`]).
    Audience,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuralCheck {
    pub kind: CheckKind,
    pub status: RuleVerdict,
    /// Profile field that would resolve an `Unknown`, when the gap is ours.
    pub missing_field: Option<&'static str>,
    /// `Unknown` because the programme or school scope is unresolved, not
    /// because the user left a field blank.
    pub unresolved_scope: bool,
    /// The check decides only who the row is shown to
    /// ([`region_is_exposure`]): the programme states no such condition, so
    /// a `Pass` is never counted or stated as a condition met.
    pub exposure_only: bool,
    /// `Unknown` only because the notice states another way in (military
    /// service above the age limit, work or study in the area, teachers
    /// beside the students): the plain
    /// condition fails. Such a row is listed after the user's own rows, as
    /// one admitted by a review override is.
    pub exception: bool,
}

impl StructuralCheck {
    /// The override target ([`crate::condition_review::overrides`]) whose
    /// exception wording names this check, when it is an [`Self::exception`].
    pub fn exception_target(&self) -> Option<&'static str> {
        match self.kind {
            _ if !self.exception => None,
            CheckKind::Age => Some("S-age"),
            CheckKind::Region => Some("S-region"),
            CheckKind::District => Some("S-district"),
            CheckKind::Enrollment => Some("S-enrollment"),
            CheckKind::School | CheckKind::Audience => None,
        }
    }
}

/// `normalized_payload.scope_note` of a housing notice whose `regions` are
/// where the homes are (마이홈 모집공고). Written by the 마이홈 collector
/// (`mazimi_worker::regions::NOTE_HOUSING_SUPPLY_LOCATION`), which is off
/// unless `MYHOME_NOTICES_ENABLED` is set.
pub const NOTE_HOUSING_SUPPLY_LOCATION: &str = "housing_supply_location";

/// `normalized_payload.scope_note` of a row whose `regions` are where the
/// benefit is used, with no residence requirement.
pub const NOTE_USAGE_AREA_NOT_RESIDENCE: &str = "usage_area_not_residence";

/// `normalized_payload.scope_note` of a row whose `regions` are its
/// registrar's own district, because the record lists the whole country.
pub const NOTE_REGISTRAR_DISTRICT: &str = "registrar_district";

/// `normalized_payload.scope_note` of a row whose `regions` are the one
/// place its text names, without saying whose residence counts.
pub const NOTE_STATED_PLACE: &str = "stated_place";

/// `normalized_payload.scope_note` of a national body's row limited to a
/// kind of area (농어촌, 인구감소지역) that names no place. Its `regions` are
/// empty, but the area is still to check: see [`structural_checks_at`].
pub const NOTE_NATIONAL_AREA_CONDITION: &str = "national_area_condition";

/// The scope notes under which `regions` are not a residence condition.
pub const EXPOSURE_SCOPE_NOTES: [&str; 4] = [
    NOTE_HOUSING_SUPPLY_LOCATION,
    NOTE_USAGE_AREA_NOT_RESIDENCE,
    NOTE_REGISTRAR_DISTRICT,
    NOTE_STATED_PLACE,
];

fn scope_note(program: &Program) -> Option<&str> {
    program
        .normalized_payload
        .as_ref()
        .and_then(|payload| payload.get("scope_note"))
        .and_then(Value::as_str)
}

/// Whether the row covers only a kind of area its source does not name
/// ([`NOTE_NATIONAL_AREA_CONDITION`]) and says so by no stored region.
pub fn area_left_to_check(program: &Program) -> bool {
    program.regions.as_ref().is_some_and(Vec::is_empty)
        && scope_note(program) == Some(NOTE_NATIONAL_AREA_CONDITION)
}

/// Whether the programme's `regions` (and districts) say where the benefit
/// is used or supplied rather than where the applicant must live
/// ([`EXPOSURE_SCOPE_NOTES`]).
pub fn region_is_exposure(program: &Program) -> bool {
    scope_note(program).is_some_and(|note| EXPOSURE_SCOPE_NOTES.contains(&note))
}

/// The profile facts structural checks read. `university_id` is the catalogue
/// id the saved/entered school resolved to (`None` = no resolvable school).
#[derive(Debug, Clone, Copy, Default)]
pub struct StructuralProfile<'a> {
    pub birth_year: Option<i32>,
    /// Date of birth when known: the age check then uses the exact 만 나이.
    pub birth_date: Option<chrono::NaiveDate>,
    pub region_code: Option<&'a str>,
    pub enrollment_status: Option<&'a str>,
    pub university_id: Option<&'a str>,
    /// 시군구 code of the user's residence (`city_code`). A value that is not
    /// a 시군구 code, or lies outside `region_code`'s sido, reads as absent.
    pub city_code: Option<&'a str>,
    /// `employment_status` as saved: whether the user can hold a workplace
    /// in another area.
    pub employment_status: Option<&'a str>,
    /// `none` | `planned` | `serving` | `discharged`.
    pub military_status: Option<&'a str>,
    /// The sido of the catalogue school `university_id` names.
    pub school_region: Option<&'a str>,
}

/// Canonical 5-digit 시군구 code: an all-digit value of 5 or 10 characters
/// (법정동 codes carry the 시군구 code as their prefix). Renumbered provinces
/// (강원 42→51, 전북 45→52) take the current prefix so both spellings compare
/// equal.
pub fn district_code(value: &str) -> Option<String> {
    let v = value.trim();
    if !(v.len() == 5 || v.len() == 10) || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let code = &v[..5];
    Some(match &code[..2] {
        "42" => format!("51{}", &code[2..]),
        "45" => format!("52{}", &code[2..]),
        _ => code.to_owned(),
    })
}

/// Canonical region key of a district code's sido.
pub fn district_region(code: &str) -> Option<&'static str> {
    Some(match code.get(..2)? {
        "11" => "seoul",
        "26" => "busan",
        "27" => "daegu",
        "28" => "incheon",
        "29" => "gwangju",
        "30" => "daejeon",
        "31" => "ulsan",
        "36" => "sejong",
        "41" => "gyeonggi",
        "42" | "51" => "gangwon",
        "43" => "chungbuk",
        "44" => "chungnam",
        "45" | "52" => "jeonbuk",
        "46" => "jeonnam",
        "47" => "gyeongbuk",
        "48" => "gyeongnam",
        "50" => "jeju",
        _ => return None,
    })
}

/// Whether a canonical 시군구 code ([`district_code`]) is a current
/// 시·군·구 in the numbering this module reads ([`crate::districts::CITY_CODES`]).
pub fn is_known_district(code: &str) -> bool {
    crate::districts::CITY_CODES.binary_search(&code).is_ok()
}

/// Number of canonical sido keys: a programme listing all of them is
/// nationwide, not regional.
pub const SIDO_COUNT: usize = 17;

/// How the programme's district scope matched the user, for ranking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DistrictMatch {
    /// A listed district covers the user's district.
    Matched,
    /// Collected as covering the whole of the user's sido.
    SidoWide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cover {
    Yes,
    No,
    /// The user gave a 시 (수원시 41110) and the programme names one of its 구
    /// (영통구 41117): cannot tell.
    Ambiguous,
}

/// The 시 a 구 belongs to (영통구 41117 → 수원시 41110), from the generated
/// [`crate::districts::CITY_PARENTS`]. Never read from the digits: 영동군
/// 43740 and 증평군 43745 share four.
fn parent_city(code: &str) -> Option<&'static str> {
    let parents = crate::districts::CITY_PARENTS;
    parents
        .binary_search_by_key(&code, |(child, _)| child)
        .ok()
        .map(|at| parents[at].1)
}

/// A district covers itself and, for a 시, each of its 구.
fn covers(program: &str, user: &str) -> Cover {
    if program == user || parent_city(user) == Some(program) {
        Cover::Yes
    } else if parent_city(program) == Some(user) {
        Cover::Ambiguous
    } else {
        Cover::No
    }
}

/// Whether a provider name is the government of `region`'s whole sido
/// ("부산광역시", "부산광역시 청년산학국 청년정책과", "부산광역시교육청"),
/// not one of its 시·군·구 ("부산광역시 수영구", "경기도 수원시"). Used only
/// for ranking while `region_districts` is not collected.
pub fn sido_wide_provider(provider: &str, region: &str) -> bool {
    let mut tokens = provider.split_whitespace();
    let Some(head) = tokens.next() else {
        return false;
    };
    let head = head.strip_suffix("교육청").unwrap_or(head);
    if crate::canonical_region_code(head) != Some(region) {
        return false;
    }
    match tokens.next() {
        None => true,
        Some(next) => {
            let district =
                ['시', '군', '구'].iter().any(|s| next.ends_with(*s)) && next.chars().count() <= 6;
            !district
        }
    }
}

/// Whether the canonical district `program` covers the user's canonical
/// district `user` ([`district_code`] form): `Some(true)` covers,
/// `Some(false)` does not, `None` cannot tell (the user gave a 시 and the
/// programme names one of its 구). The rule [`district_check`] applies.
pub fn district_covers(program: &str, user: &str) -> Option<bool> {
    match covers(program, user) {
        Cover::Yes => Some(true),
        Cover::No => Some(false),
        Cover::Ambiguous => None,
    }
}

/// What a district value is against the current table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Current {
    /// A current 시·군·구 ([`district_code`], then the official 12xxx
    /// numbering's [`crate::districts::CODE_ALIASES`]).
    Current(String),
    /// A district code that is not current (retired or a sido code). The
    /// official file the generator reads lists current rows only, so this is
    /// "not current", not a listed retirement.
    Retired,
    /// No district code at all ("수영구").
    NotACode,
}

/// The one reader of a district value, for the programme side and the user
/// side alike.
pub fn current_district(value: &str) -> Current {
    let Some(code) = district_code(value) else {
        return Current::NotACode;
    };
    if is_known_district(&code) {
        return Current::Current(code);
    }
    let aliases = crate::districts::CODE_ALIASES;
    match aliases.binary_search_by_key(&code.as_str(), |(official, _)| official) {
        Ok(at) => Current::Current(aliases[at].1.to_owned()),
        Err(_) => Current::Retired,
    }
}

/// A programme's `region_districts` read against the current table: each
/// entry is a current code (after [`district_code`] and the official
/// numbering's [`crate::districts::CODE_ALIASES`]) or unresolved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgrammeDistricts {
    /// Current codes, deduplicated, in listed order.
    pub codes: Vec<String>,
    /// The sido of each unresolved entry: `Some` for a code that is not a
    /// current district (retired with no listed successor, or a sido code),
    /// `None` for an entry that is no code at all ("수영구").
    pub unresolved: Vec<Option<&'static str>>,
}

impl ProgrammeDistricts {
    /// Whether an unresolved entry may lie in `region`.
    pub fn unresolved_in(&self, region: &str) -> bool {
        self.unresolved
            .iter()
            .any(|sido| sido.is_none_or(|sido| sido == region))
    }
}

/// The one reading of a programme's listed districts; [`district_check`]
/// and the review overrides' `S-district` rule both use it.
pub fn programme_districts(listed: &[String]) -> ProgrammeDistricts {
    let mut out = ProgrammeDistricts::default();
    for entry in listed {
        match current_district(entry) {
            Current::Current(code) if !out.codes.contains(&code) => out.codes.push(code),
            Current::Current(_) => {}
            Current::Retired => out
                .unresolved
                .push(district_code(entry).and_then(|code| district_region(&code))),
            Current::NotACode => out.unresolved.push(None),
        }
    }
    out
}

/// Whether `codes` (current ones) cover every district of `region`, so that
/// a list of them limits nobody who lives there. A 시 stands for its 구, and
/// its 구 together for the 시.
fn covers_sido(codes: &[&String], region: &str) -> bool {
    /// Each sido's districts that no other divides.
    static SMALLEST: std::sync::LazyLock<Vec<(&str, Vec<&str>)>> = std::sync::LazyLock::new(|| {
        let mut sidos: Vec<(&str, Vec<&str>)> = Vec::new();
        for code in crate::districts::CITY_CODES {
            let divided = crate::districts::CITY_PARENTS
                .iter()
                .any(|(_, city)| city == code);
            let Some(region) = district_region(code).filter(|_| !divided) else {
                continue;
            };
            match sidos.iter_mut().find(|(sido, _)| *sido == region) {
                Some((_, own)) => own.push(code),
                None => sidos.push((region, vec![code])),
            }
        }
        sidos
    });
    SMALLEST
        .iter()
        .find(|(sido, _)| *sido == region)
        .is_some_and(|(_, own)| {
            own.iter()
                .all(|user| codes.iter().any(|code| covers(code, user) == Cover::Yes))
        })
}

/// The district condition of one programme for one user, and how it matched.
/// No check when no listed district limits the user's sido: none of it is
/// listed, or all of it is ([`covers_sido`]). An unresolved
/// entry that may lie in the user's sido turns a mismatch into `Unknown`
/// (shown, never confirmed, no ranking bonus): the programme may cover the
/// user. Districts that were not collected are [`uncollected_district`].
pub fn district_check(
    program: &Program,
    profile: &StructuralProfile,
) -> (Option<StructuralCheck>, Option<DistrictMatch>) {
    let Some(listed) = program.region_districts.as_ref() else {
        return uncollected_district(program, profile);
    };
    let user_region = profile.region_code.and_then(crate::canonical_region_code);
    let sido_listed = user_region.is_some_and(|region| {
        program
            .regions
            .as_ref()
            .is_some_and(|regions| regions.iter().any(|r| r == region))
    });
    let districts = programme_districts(listed);
    let limited = !districts.codes.is_empty() || !districts.unresolved.is_empty();
    let mut c = check(CheckKind::District, RuleVerdict::Unknown);
    let Some(region) = user_region else {
        if !limited {
            return (None, None);
        }
        c.missing_field = Some("city_code");
        return (Some(c), None);
    };
    let mine: Vec<&String> = districts
        .codes
        .iter()
        .filter(|code| district_region(code) == Some(region))
        .collect();
    // A code retired across sidos (군위 47720, now 대구) may cover any listed
    // sido: an unresolved entry reaches every sido in `regions`.
    let unresolved_mine =
        districts.unresolved_in(region) || (sido_listed && !districts.unresolved.is_empty());
    if sido_listed && covers_sido(&mine, region) {
        return (None, Some(DistrictMatch::SidoWide));
    }
    if mine.is_empty() && !unresolved_mine {
        if sido_listed {
            return (None, Some(DistrictMatch::SidoWide));
        }
        if !limited {
            return (None, None);
        }
        // Limited to districts of other sidos only.
        c.status = RuleVerdict::Fail;
        return (Some(c), None);
    }
    // A saved code that is not current (a profile from before a
    // reorganisation) is a missing city_code, never a mismatch.
    let user = profile
        .city_code
        .and_then(|value| match current_district(value) {
            Current::Current(code) => Some(code),
            Current::Retired | Current::NotACode => None,
        })
        .filter(|code| district_region(code) == Some(region));
    let Some(user) = user else {
        c.missing_field = Some("city_code");
        return (Some(c), None);
    };
    let found: Vec<Cover> = mine.iter().map(|code| covers(code, &user)).collect();
    if found.contains(&Cover::Yes) {
        c.status = RuleVerdict::Pass;
        (Some(c), Some(DistrictMatch::Matched))
    } else if found.contains(&Cover::Ambiguous) {
        c.missing_field = Some("city_code");
        (Some(c), None)
    } else if unresolved_mine {
        // The user's answer is complete; the programme's scope is not.
        (Some(c), None)
    } else {
        c.status = RuleVerdict::Fail;
        (Some(c), None)
    }
}

/// [`district_check`] of a programme whose districts were not collected
/// (`region_districts` is `None`). A nationwide row, one whose region scope
/// is unresolved, and one outside the user's sido have no district
/// question (the region check decides them). A regional row of the user's
/// sido is sido-wide only when its provider is that sido's government
/// ([`sido_wide_provider`]); any other provider (a 구's foundation, a public
/// corporation) leaves the scope inside the sido undetermined: `Unknown`
/// with no field to ask for, since no answer of the user settles it.
fn uncollected_district(
    program: &Program,
    profile: &StructuralProfile,
) -> (Option<StructuralCheck>, Option<DistrictMatch>) {
    let Some(regions) = program
        .regions
        .as_ref()
        .filter(|r| !r.is_empty() && r.len() < SIDO_COUNT)
    else {
        return (None, None);
    };
    let Some(region) = profile.region_code.and_then(crate::canonical_region_code) else {
        return (None, None);
    };
    if !regions.iter().any(|r| r == region) {
        return (None, None);
    }
    let sido_government = regions.len() == 1
        && program
            .provider_name
            .as_deref()
            .is_some_and(|provider| sido_wide_provider(provider, region));
    if sido_government {
        return (None, Some(DistrictMatch::SidoWide));
    }
    (Some(check(CheckKind::District, RuleVerdict::Unknown)), None)
}

/// Every spelling [`current_district`] reads as the current district
/// `code`: the code, its retired province prefix (강원 42, 전북 45) and the
/// official numbering's alias.
fn spellings(code: &str) -> Vec<String> {
    let mut out = vec![code.to_owned()];
    match &code[..2] {
        "51" => out.push(format!("42{}", &code[2..])),
        "52" => out.push(format!("45{}", &code[2..])),
        _ => {}
    }
    out.extend(
        crate::districts::CODE_ALIASES
            .iter()
            .filter(|(_, current)| *current == code)
            .map(|(official, _)| (*official).to_owned()),
    );
    out
}

/// Every spelling of every current district.
fn known_spellings() -> &'static [String] {
    static KNOWN: std::sync::LazyLock<Vec<String>> = std::sync::LazyLock::new(|| {
        crate::districts::CITY_CODES
            .iter()
            .flat_map(|code| spellings(code))
            .collect()
    });
    &KNOWN
}

/// A catalogue list narrowed to one user's 시·군·구: the rows
/// [`district_check`] fails for that user are hidden, every other row
/// (sido-wide, covering, undetermined, unresolved) stays. The same decision
/// as two set tests a database can run ([`Self::hidden_sql`]); a listed
/// value in a spelling outside [`known_spellings`] keeps its row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistrictFilter {
    /// Every spelling of every current district of the user's sido.
    pub sido: Vec<String>,
    /// Every spelling of the districts that cover the user's (itself, its
    /// 시) or that it covers (its 구: cannot tell).
    pub near: Vec<String>,
}

impl DistrictFilter {
    /// The filter of a user in `region_code` living in `city_code`. `None`
    /// when the district is not a current 시·군·구 of that sido: it reads as
    /// absent, as in [`district_check`].
    pub fn of(region_code: &str, city_code: &str) -> Option<Self> {
        let region = crate::canonical_region_code(region_code)?;
        let Current::Current(user) = current_district(city_code) else {
            return None;
        };
        if district_region(&user) != Some(region) {
            return None;
        }
        let codes = crate::districts::CITY_CODES;
        let sido = codes
            .iter()
            .filter(|code| district_region(code) == Some(region))
            .flat_map(|code| spellings(code))
            .collect();
        let near = codes
            .iter()
            .filter(|code| covers(code, &user) != Cover::No)
            .flat_map(|code| spellings(code))
            .collect();
        Some(Self { sido, near })
    }

    /// Every spelling of every current district: the third bind of
    /// [`Self::hidden_sql`].
    pub fn known() -> &'static [String] {
        known_spellings()
    }

    /// Whether the list hides a row of the user's sido listing `districts`
    /// (`None` = not collected): every entry is a current district, one of
    /// them lies in the user's sido and none is near the user's.
    pub fn hides(&self, districts: Option<&[String]>) -> bool {
        let Some(listed) = districts else {
            return false;
        };
        let any_in = |set: &[String]| listed.iter().any(|entry| set.contains(entry));
        listed.iter().all(|entry| known_spellings().contains(entry))
            && any_in(&self.sido)
            && !any_in(&self.near)
    }

    /// [`Self::hides`] as a SQL predicate over the `text[]` expression
    /// `column`, with [`Self::known`], [`Self::sido`] and [`Self::near`]
    /// bound as `text[]` at the three named parameters.
    pub fn hidden_sql(column: &str, known: &str, sido: &str, near: &str) -> String {
        format!(
            "({column} IS NOT NULL AND {column} <@ {known}::text[]               AND {column} && {sido}::text[] AND NOT {column} && {near}::text[])"
        )
    }
}

fn verdict(pass: bool) -> RuleVerdict {
    if pass {
        RuleVerdict::Pass
    } else {
        RuleVerdict::Fail
    }
}

fn check(kind: CheckKind, status: RuleVerdict) -> StructuralCheck {
    StructuralCheck {
        kind,
        status,
        missing_field: None,
        unresolved_scope: false,
        exposure_only: false,
        exception: false,
    }
}

/// The age verdict of `program`, and whether an `Unknown` is only the
/// stated military extension. `Pass` and `Fail` need the source's coded band
/// and the ages its text states to agree; where they differ the notice is
/// the user's to check.
fn age_status(
    program: &Program,
    text: Option<&EligibilityText>,
    profile: &StructuralProfile,
    birth_year: i32,
    basis: &rule_engine::AgeBasis,
) -> AgeStatus {
    let gate = |min, max| rule_engine::age_gate_on(birth_year, profile.birth_date, min, max, basis);
    let (status, open, upper) = match text.and_then(|t| t.age.as_ref()) {
        None => {
            let status = gate(program.min_age, program.max_age);
            (status, status == RuleVerdict::Unknown, program.max_age)
        }
        Some(age) => {
            let coded = age.coded.map(|band| gate(band.min, band.max));
            let stated: Vec<RuleVerdict> = age.stated.iter().map(|b| gate(b.min, b.max)).collect();
            let stated = if stated.contains(&RuleVerdict::Pass) {
                RuleVerdict::Pass
            } else if stated.contains(&RuleVerdict::Unknown) {
                RuleVerdict::Unknown
            } else {
                RuleVerdict::Fail
            };
            let status = match coded {
                Some(coded) if coded != stated => RuleVerdict::Unknown,
                _ if stated == RuleVerdict::Fail && age.other_routes => RuleVerdict::Unknown,
                _ => stated,
            };
            let open = [coded, Some(stated)].contains(&Some(RuleVerdict::Unknown));
            (status, open, age.upper())
        }
    };
    let extension = text.and_then(|t| t.service_extension.as_ref());
    if let (RuleVerdict::Fail, Some(upper), Some(extension)) = (status, upper, extension) {
        let served = !matches!(profile.military_status, Some("none" | "planned"));
        if served && gate(Some(upper), Some(extension.upper(upper))) != RuleVerdict::Fail {
            return AgeStatus {
                status: RuleVerdict::Unknown,
                date_open: false,
                exception: true,
            };
        }
    }
    AgeStatus {
        status,
        date_open: open,
        exception: false,
    }
}

struct AgeStatus {
    status: RuleVerdict,
    /// The date of birth could still settle it.
    date_open: bool,
    exception: bool,
}

pub fn enrollment_statuses(program: &Program) -> Option<&Vec<Value>> {
    let payload = program.normalized_payload.as_ref()?;
    payload
        .get("enrollment_statuses")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        // A row for university students with no stated list (an
        // auto-published "대학생" offer, audit M3) admits the statuses of a
        // university student; a graduate is outside it.
        .or_else(|| {
            (payload.get("audience_scope").and_then(Value::as_str) == Some(HIGHER_EDUCATION))
                .then(|| &*UNIVERSITY_STUDENT_STATUSES)
        })
}

/// `normalized_payload.audience_scope` of a row for university students.
pub const HIGHER_EDUCATION: &str = "higher_education";

/// The enrollment statuses of a university student ([`enrollment_statuses`]
/// for a [`HIGHER_EDUCATION`] row without its own list): 재학, 휴학, 연구생.
static UNIVERSITY_STUDENT_STATUSES: std::sync::LazyLock<Vec<Value>> =
    std::sync::LazyLock::new(|| {
        ["enrolled", "on_leave", "research_student"]
            .into_iter()
            .map(Value::from)
            .collect()
    });

/// Somebody named beside the students a text is for: "학생과 교사는",
/// "학생·교육자용", "교직원과 재학·휴학 중인 학생". Read alike by the database.
const BESIDE_STUDENTS: &str = "학생들?[[:space:]]*(?:[·ㆍ,/]|및|과|와|이나|또는)[[:space:]]*\
     (?:[가-힣]{1,4}[[:space:]])?(?:[가-힣]{1,5}자|[가-힣]{0,5}(?:[교직구]원|교사|청년|주민|시민|직장인))\
     (?:[가이은는을를의용에들도·,.)[:space:]]|$)\
     |(?:[가-힣]자|[교직구]원|교사|청년|주민|시민|직장인)들?[[:space:]]*(?:[·ㆍ/]|및|과|와|이나|또는)\
     [[:space:]]*(?:[가-힣·]+[[:space:]]){0,3}[가-힣]{0,4}학생";

/// SQL: whether the text of a row with enrollment statuses names somebody
/// beside the students ([`names_beside_students`]); the decision query stores
/// it as `beside_students_text`. Binds nothing.
pub fn beside_students_sql() -> String {
    format!(
        "(CASE WHEN normalized_payload->'enrollment_statuses' IS NOT NULL \
         OR normalized_payload->>'audience_scope' = '{HIGHER_EDUCATION}' \
         THEN concat_ws(' ', title, summary) ~ '{BESIDE_STUDENTS}' ELSE false END)"
    )
}

/// The decision query's flag when present, else the loaded text itself.
fn names_beside_students(program: &Program) -> bool {
    static PATTERN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(BESIDE_STUDENTS).expect("static pattern compiles")
    });
    program
        .normalized_payload
        .as_ref()
        .and_then(|p| p.get("beside_students_text"))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            let summary = program.summary.as_deref().unwrap_or("");
            PATTERN.is_match(&format!("{} {summary}", program.title))
        })
}

pub fn structural_checks(
    program: &Program,
    program_university_id: Option<&str>,
    profile: &StructuralProfile,
) -> Vec<StructuralCheck> {
    let today = crate::seoul_date(chrono::Utc::now());
    structural_checks_at(program, program_university_id, profile, today)
}

/// [`structural_checks`] seen on the Korean date `today`: the age check
/// counts 만 나이 on the programme's [`rule_engine::AgeBasis`].
pub fn structural_checks_at(
    program: &Program,
    program_university_id: Option<&str>,
    profile: &StructuralProfile,
    today: chrono::NaiveDate,
) -> Vec<StructuralCheck> {
    let mut checks = Vec::new();
    let exposure = region_is_exposure(program);
    let text = EligibilityText::of(program);
    let text = text.as_ref();
    if program.min_age.is_some()
        || program.max_age.is_some()
        || text.is_some_and(|t| t.age.is_some())
    {
        let mut c = check(CheckKind::Age, RuleVerdict::Unknown);
        match profile.birth_year {
            None => c.missing_field = Some("birth_year"),
            Some(year) => {
                let basis = rule_engine::AgeBasis::for_program(program, today);
                let age = age_status(program, text, profile, year, &basis);
                c.status = age.status;
                c.exception = age.exception;
                // Only a bare birth year is the user's gap: an inverted band
                // (L7), or a birthday inside the notice window with the date
                // of birth given, is Unknown whatever the user enters.
                let inverted = matches!((program.min_age, program.max_age),
                    (Some(min), Some(max)) if min > max);
                if c.status == RuleVerdict::Unknown
                    && age.date_open
                    && !inverted
                    && profile.birth_date.is_none()
                {
                    c.missing_field = Some("birth_year");
                }
            }
        }
        checks.push(c);
    }
    if let Some(regions) = program.regions.as_ref().filter(|r| !r.is_empty()) {
        let mut c = check(CheckKind::Region, RuleVerdict::Unknown);
        c.exposure_only = exposure;
        if regions.iter().any(|r| r == "unknown") {
            c.unresolved_scope = true;
        } else {
            match profile.region_code.and_then(crate::canonical_region_code) {
                None => c.missing_field = Some("region_code"),
                Some(region) => c.status = verdict(regions.iter().any(|r| r == region)),
            }
        }
        through_route(&mut c, text, program, profile);
        checks.push(c);
    } else if scope_note(program) == Some(NOTE_NATIONAL_AREA_CONDITION) {
        // Open across the country to one kind of area: listed, never
        // confirmed, and no answer of the profile settles it.
        checks.push(check(CheckKind::Region, RuleVerdict::Unknown));
    }
    if program.program_type == "campus_benefit" {
        let mut c = check(CheckKind::School, RuleVerdict::Unknown);
        match (profile.university_id, program_university_id) {
            (Some(mine), Some(theirs)) => c.status = verdict(mine == theirs),
            (None, _) => {
                c.missing_field = Some("school_name");
                c.unresolved_scope = true;
            }
            (Some(_), None) => c.unresolved_scope = true,
        }
        checks.push(c);
    }
    if let Some(statuses) = enrollment_statuses(program) {
        let mut c = check(CheckKind::Enrollment, RuleVerdict::Unknown);
        // Both sides compare as canonical codes: a list written "재학" admits
        // a profile saved as "enrolled", and a value neither side's vocabulary
        // knows ("졸업예정자" before it was mapped) is no contradiction.
        let listed: Vec<&str> = statuses
            .iter()
            .filter_map(Value::as_str)
            .filter_map(crate::canonical_enrollment_status)
            .collect();
        match profile.enrollment_status.filter(|s| !s.is_empty()) {
            None => c.missing_field = Some("enrollment_status"),
            Some(s) => {
                let mine = crate::enrollment_status_candidates(s);
                let admitted = mine.iter().filter(|code| listed.contains(code)).count();
                if admitted > 0 {
                    // Some readings of the answer admitted, some not: open.
                    if admitted == mine.len() {
                        c.status = RuleVerdict::Pass;
                    }
                } else if !mine.is_empty() && listed.len() == statuses.len() {
                    // The code names the students alone; the text may not.
                    c.exception = names_beside_students(program);
                    if !c.exception {
                        c.status = RuleVerdict::Fail;
                    }
                }
                // Else an unread answer, or a listed status no code covers.
            }
        }
        checks.push(c);
    }
    if let (Some(mut c), _) = district_check(program, profile) {
        c.exposure_only = exposure;
        through_route(&mut c, text, program, profile);
        // Where a benefit is used or supplied is nothing to confirm with
        // the user: only a district that is not theirs is kept (it hides).
        if !exposure || c.status != RuleVerdict::Unknown {
            checks.push(c);
        }
    }
    checks
}

/// A residence mismatch the notice's own text may still admit is `Unknown`,
/// never hidden and never met.
fn through_route(
    c: &mut StructuralCheck,
    text: Option<&EligibilityText>,
    program: &Program,
    profile: &StructuralProfile,
) {
    if c.status == RuleVerdict::Fail
        && !c.exposure_only
        && text.is_some_and(|t| t.admits_from_outside(program, profile))
    {
        c.status = RuleVerdict::Unknown;
        c.exception = true;
    }
}

/// Whether a recommendation list may show the programme at all.
pub fn listable(checks: &[StructuralCheck]) -> bool {
    exclusion(checks).is_none()
}

/// Why a recommendation list hides the programme: the first check that is a
/// `Fail` or an unresolved scope. An unresolved residence scope is reported
/// as [`ExclusionReason::ScopeUnconfirmed`], not as a region mismatch.
pub fn exclusion(checks: &[StructuralCheck]) -> Option<ExclusionReason> {
    checks
        .iter()
        .find(|c| c.status == RuleVerdict::Fail || c.unresolved_scope)
        .map(|c| match c.kind {
            CheckKind::Age => ExclusionReason::Age,
            CheckKind::Region if c.unresolved_scope => ExclusionReason::ScopeUnconfirmed,
            CheckKind::Region | CheckKind::District => ExclusionReason::Region,
            CheckKind::School => ExclusionReason::School,
            CheckKind::Enrollment => ExclusionReason::Enrollment,
            CheckKind::Audience => ExclusionReason::TargetGroup,
        })
}

/// Combined structural verdict: any `Fail` fails, all `Pass` (or no checks)
/// passes, otherwise `Unknown`.
pub fn combined(checks: &[StructuralCheck]) -> RuleVerdict {
    if checks.iter().any(|c| c.status == RuleVerdict::Fail) {
        RuleVerdict::Fail
    } else if checks.iter().all(|c| c.status == RuleVerdict::Pass) {
        RuleVerdict::Pass
    } else {
        RuleVerdict::Unknown
    }
}

#[cfg(test)]
pub(crate) fn test_program(program_type: &str) -> Program {
    let now = chrono::Utc::now();
    Program {
        id: uuid::Uuid::nil(),
        program_type: program_type.into(),
        source_type: "manual".into(),
        source_id: None,
        title: "t".into(),
        summary: None,
        provider_name: None,
        official_url: None,
        program_status: "active".into(),
        application_start_at: None,
        application_end_at: None,
        benefit_amount_monthly: None,
        benefit_amount_semester: None,
        benefit_amount_once: None,
        region_scope: None,
        school_scope: None,
        tags: None,
        raw_payload: None,
        normalized_payload: None,
        min_age: None,
        max_age: None,
        regions: None,
        deadline_at: None,
        benefit_valid_until: None,
        is_active: true,
        last_synced_at: None,
        created_at: now,
        updated_at: now,
        company_name: None,
        company_logo_url: None,
        benefit_category: None,
        provider_kind: None,
        application_steps: None,
        application_method: None,
        submission_documents: None,
        screening_method: None,
        region_districts: None,
        eligibility_condition: None,
        holder_requirement: None,
        age_basis: None,
        intake: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn statuses(checks: &[StructuralCheck]) -> Vec<(CheckKind, RuleVerdict)> {
        checks.iter().map(|c| (c.kind, c.status)).collect()
    }

    #[test]
    fn enrollment_applies_to_every_programme_type() {
        for program_type in [
            "scholarship",
            "policy",
            "campus_benefit",
            "corporate_benefit",
        ] {
            let mut p = test_program(program_type);
            p.normalized_payload = Some(json!({"enrollment_statuses":["enrolled"]}));
            let profile = StructuralProfile {
                enrollment_status: Some("on_leave"),
                university_id: Some("pusan"),
                ..Default::default()
            };
            let checks = structural_checks(&p, Some("pusan"), &profile);
            assert!(
                checks
                    .iter()
                    .any(|c| c.kind == CheckKind::Enrollment && c.status == RuleVerdict::Fail),
                "{program_type}"
            );
            assert!(!listable(&checks));
        }
    }

    #[test]
    fn unresolved_region_and_school_are_unknown_and_not_listable() {
        let mut p = test_program("campus_benefit");
        p.regions = Some(vec!["unknown".into()]);
        let checks = structural_checks(
            &p,
            Some("pusan"),
            &StructuralProfile {
                region_code: Some("busan"),
                ..Default::default()
            },
        );
        assert_eq!(
            statuses(&checks),
            [
                (CheckKind::Region, RuleVerdict::Unknown),
                (CheckKind::School, RuleVerdict::Unknown)
            ]
        );
        assert!(checks.iter().all(|c| c.unresolved_scope));
        assert!(!listable(&checks));
        assert_eq!(exclusion(&checks), Some(ExclusionReason::ScopeUnconfirmed));
        assert_eq!(combined(&checks), RuleVerdict::Unknown);
    }

    #[test]
    fn region_is_canonicalised_and_missing_region_asks_for_it() {
        let mut p = test_program("policy");
        p.regions = Some(vec!["busan".into()]);
        // Collected as the whole sido: the region is the only condition.
        p.region_districts = Some(vec![]);
        let pass = structural_checks(
            &p,
            None,
            &StructuralProfile {
                region_code: Some("부산광역시"),
                ..Default::default()
            },
        );
        assert_eq!(combined(&pass), RuleVerdict::Pass);
        let missing = structural_checks(&p, None, &StructuralProfile::default());
        assert_eq!(missing[0].missing_field, Some("region_code"));
        assert!(
            listable(&missing),
            "a blank field is not an unresolved scope"
        );
        let seoul = structural_checks(
            &p,
            None,
            &StructuralProfile {
                region_code: Some("seoul"),
                ..Default::default()
            },
        );
        assert_eq!(combined(&seoul), RuleVerdict::Fail);
        assert_eq!(exclusion(&seoul), Some(ExclusionReason::Region));
        assert_eq!(exclusion(&missing), None);
    }

    #[test]
    fn age_uses_the_three_state_gate() {
        let mut p = test_program("policy");
        p.max_age = Some(34);
        let year = rule_engine::age_candidates(2000)[1] + 2000;
        let at = |birth| {
            combined(&structural_checks(
                &p,
                None,
                &StructuralProfile {
                    birth_year: Some(birth),
                    ..Default::default()
                },
            ))
        };
        assert_eq!(at(year - 20), RuleVerdict::Pass);
        assert_eq!(at(year - 35), RuleVerdict::Unknown);
        assert_eq!(at(year - 40), RuleVerdict::Fail);
        // An inverted band is Unknown and asks for nothing (verifier gap 13).
        p.min_age = Some(40);
        let inverted = structural_checks(
            &p,
            None,
            &StructuralProfile {
                birth_year: Some(year - 20),
                ..Default::default()
            },
        );
        assert_eq!(
            (inverted[0].status, inverted[0].missing_field),
            (RuleVerdict::Unknown, None)
        );
    }

    #[test]
    fn a_date_of_birth_settles_the_age_check() {
        use chrono::Datelike;
        let mut p = test_program("policy");
        p.max_age = Some(34);
        let today = crate::seoul_date(chrono::Utc::now());
        let year = today.year() - 35;
        let check = |birth_date| {
            combined(&structural_checks(
                &p,
                None,
                &StructuralProfile {
                    birth_year: Some(year),
                    birth_date,
                    ..Default::default()
                },
            ))
        };
        assert_eq!(check(None), RuleVerdict::Unknown);
        assert_eq!(
            check(chrono::NaiveDate::from_ymd_opt(year, 1, 1)),
            RuleVerdict::Fail
        );
        if (today.month(), today.day()) != (12, 31) {
            assert_eq!(
                check(chrono::NaiveDate::from_ymd_opt(year, 12, 31)),
                RuleVerdict::Pass
            );
        }
    }

    /// Audit H1, structural side: the age column counts 만 나이 on the
    /// notice's window, not on today alone. The clock is injected.
    #[test]
    fn a_birthday_inside_the_window_is_unknown() {
        use chrono::TimeZone;
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 10).unwrap();
        let mut p = test_program("policy");
        p.max_age = Some(34);
        p.application_start_at = Some(
            chrono::Utc
                .with_ymd_and_hms(2026, 10, 24, 15, 0, 0)
                .unwrap(),
        );
        p.application_end_at = Some(
            chrono::Utc
                .with_ymd_and_hms(2026, 11, 30, 14, 59, 59)
                .unwrap(),
        );
        let age = |p: &Program, born: (i32, u32, u32)| {
            let checks = structural_checks_at(
                p,
                None,
                &StructuralProfile {
                    birth_year: Some(born.0),
                    birth_date: chrono::NaiveDate::from_ymd_opt(born.0, born.1, born.2),
                    ..Default::default()
                },
                today,
            );
            (checks[0].status, checks[0].missing_field)
        };
        // The date of birth is given: nothing to ask (review R-L1).
        assert_eq!(age(&p, (1991, 10, 28)), (RuleVerdict::Unknown, None));
        assert_eq!(age(&p, (1991, 11, 20)).0, RuleVerdict::Unknown);
        assert_eq!(age(&p, (1991, 12, 15)).0, RuleVerdict::Pass);
        assert_eq!(age(&p, (1991, 10, 1)).0, RuleVerdict::Fail);
        // No closing date: counted on today, as before.
        p.application_end_at = None;
        assert_eq!(age(&p, (1991, 10, 28)).0, RuleVerdict::Fail);
        assert_eq!(age(&p, (1991, 11, 20)).0, RuleVerdict::Pass);
    }

    fn district(p: &Program, region: &str, city: Option<&str>) -> Option<StructuralCheck> {
        let profile = StructuralProfile {
            region_code: Some(region),
            city_code: city,
            ..Default::default()
        };
        let checks = structural_checks(p, None, &profile);
        checks.into_iter().find(|c| c.kind == CheckKind::District)
    }

    #[test]
    fn district_codes_normalise() {
        assert_eq!(district_code("26410").as_deref(), Some("26410"));
        assert_eq!(district_code("2641000000").as_deref(), Some("26410"));
        assert_eq!(district_code("42110").as_deref(), Some("51110"));
        assert_eq!(district_code("45111").as_deref(), Some("52111"));
        for bad in ["gangnam", "2641", "264100", "", "2641O"] {
            assert_eq!(district_code(bad), None, "{bad}");
        }
        assert_eq!(district_region("51110"), Some("gangwon"));
        assert_eq!(district_region("99999"), None);
    }

    #[test]
    fn nationwide_or_sido_wide_districts_add_no_check() {
        let mut p = test_program("policy");
        assert_eq!(district(&p, "busan", Some("26410")), None);
        p.regions = Some(vec!["busan".into()]);
        p.region_districts = Some(vec![]);
        assert_eq!(district(&p, "busan", None), None);
        assert_eq!(
            district_check(
                &p,
                &StructuralProfile {
                    region_code: Some("busan"),
                    ..Default::default()
                }
            )
            .1,
            Some(DistrictMatch::SidoWide)
        );
    }

    /// Districts that were not collected: a regional row of the user's sido
    /// is listed as unknown (never confirmed, never hidden) unless the sido
    /// government itself provides it.
    #[test]
    fn uncollected_districts_of_the_users_sido_are_undetermined() {
        let mut p = test_program("policy");
        p.regions = Some(vec!["busan".into()]);
        for provider in [None, Some("수영구장학재단"), Some("부산시설공단")] {
            p.provider_name = provider.map(str::to_owned);
            let checks = structural_checks(
                &p,
                None,
                &StructuralProfile {
                    region_code: Some("busan"),
                    city_code: Some("26410"),
                    ..Default::default()
                },
            );
            let c = checks
                .iter()
                .find(|c| c.kind == CheckKind::District)
                .unwrap_or_else(|| panic!("{provider:?}: a district check"));
            assert_eq!(
                (c.status, c.missing_field, c.unresolved_scope),
                (RuleVerdict::Unknown, None, false),
                "{provider:?}"
            );
            assert!(listable(&checks), "{provider:?}: listed");
            assert_eq!(combined(&checks), RuleVerdict::Unknown, "{provider:?}");
        }
        // The sido government's own row is for the whole sido.
        p.provider_name = Some("부산광역시 청년산학국 청년정책과".into());
        let busan = StructuralProfile {
            region_code: Some("busan"),
            city_code: Some("26410"),
            ..Default::default()
        };
        assert_eq!(
            district_check(&p, &busan),
            (None, Some(DistrictMatch::SidoWide))
        );
        // Outside the sido the region check decides; no district question.
        p.provider_name = None;
        assert_eq!(district(&p, "seoul", Some("11620")), None);
        // Two sidos listed: no one government covers both.
        p.regions = Some(vec!["busan".into(), "ulsan".into()]);
        p.provider_name = Some("부산광역시".into());
        assert_eq!(
            district(&p, "busan", Some("26410")).map(|c| c.status),
            Some(RuleVerdict::Unknown)
        );
        // Every sido listed is nationwide.
        p.regions = Some(vec!["busan".into(); SIDO_COUNT]);
        assert_eq!(district(&p, "busan", Some("26410")), None);
    }

    /// A national row limited to a kind of area is listed for everyone and
    /// confirmed for no one; a plain nationwide row has no region check.
    #[test]
    fn a_national_area_condition_is_listed_and_never_confirmed() {
        let profile = StructuralProfile {
            region_code: Some("busan"),
            ..Default::default()
        };
        let mut p = test_program("policy");
        p.regions = Some(vec![]);
        assert!(structural_checks(&p, None, &profile).is_empty());
        p.normalized_payload = Some(json!({ "scope_note": NOTE_NATIONAL_AREA_CONDITION }));
        let checks = structural_checks(&p, None, &profile);
        assert_eq!(
            statuses(&checks),
            [(CheckKind::Region, RuleVerdict::Unknown)]
        );
        assert_eq!(checks[0].missing_field, None);
        assert!(listable(&checks));
        assert_eq!(combined(&checks), RuleVerdict::Unknown);
    }

    /// A row whose regions say where the benefit is used or supplied: the
    /// region and district still hide it from other areas, a match is
    /// marked exposure-only, and an undetermined district is no check.
    #[test]
    fn a_supply_or_usage_region_is_exposure_only() {
        let profile = |region: &'static str, city: Option<&'static str>| StructuralProfile {
            region_code: Some(region),
            city_code: city,
            ..Default::default()
        };
        for note in EXPOSURE_SCOPE_NOTES {
            let mut p = test_program("policy");
            p.regions = Some(vec!["busan".into()]);
            p.normalized_payload = Some(json!({ "scope_note": note }));
            assert!(region_is_exposure(&p));
            // Not collected, or no city saved: nothing to confirm.
            for (districts, city) in [
                (None, Some("26410")),
                (Some(vec!["26410".to_owned()]), None),
            ] {
                p.region_districts = districts;
                let checks = structural_checks(&p, None, &profile("busan", city));
                assert_eq!(checks.len(), 1, "{note}: {checks:?}");
                assert_eq!(checks[0].kind, CheckKind::Region);
                assert_eq!(checks[0].status, RuleVerdict::Pass);
                assert!(checks[0].exposure_only);
            }
            // Another district, another sido: hidden as before.
            p.region_districts = Some(vec!["26350".into()]);
            let other_gu = structural_checks(&p, None, &profile("busan", Some("26410")));
            assert_eq!(exclusion(&other_gu), Some(ExclusionReason::Region));
            assert!(other_gu.iter().all(|c| c.exposure_only));
            let other_sido = structural_checks(&p, None, &profile("seoul", None));
            assert_eq!(exclusion(&other_sido), Some(ExclusionReason::Region));
        }
        // Any other note, or none, is a residence condition.
        let mut p = test_program("policy");
        p.regions = Some(vec!["busan".into()]);
        p.region_districts = Some(vec![]);
        for payload in [None, Some(json!({"scope_note": "provider_name_prefix"}))] {
            p.normalized_payload = payload;
            assert!(!region_is_exposure(&p));
            let checks = structural_checks(&p, None, &profile("busan", None));
            assert!(checks.iter().all(|c| !c.exposure_only), "{checks:?}");
        }
    }

    /// The list filter of a 금정구 (26410) user: a 해운대구-only row is
    /// hidden; sido-wide, covering, uncollected and unresolved rows stay.
    #[test]
    fn the_district_filter_hides_only_other_districts_rows() {
        let filter = DistrictFilter::of("busan", "26410").expect("금정구");
        let list = |codes: &[&str]| -> Vec<String> { codes.iter().map(|c| (*c).into()).collect() };
        assert!(filter.hides(Some(&list(&["26350"]))), "해운대구 only");
        assert!(filter.hides(Some(&list(&["26350", "26500"]))));
        assert!(!filter.hides(Some(&list(&["26410"]))), "금정구");
        assert!(!filter.hides(Some(&list(&["26350", "26410"]))));
        assert!(!filter.hides(Some(&[])), "collected sido-wide");
        assert!(!filter.hides(None), "not collected");
        assert!(!filter.hides(Some(&list(&["수영구"]))), "unresolved");
        assert!(!filter.hides(Some(&list(&["26350", "수영구"]))));
        assert!(!filter.hides(Some(&list(&["11620"]))), "another sido only");
        // A 시 covers its 구, and a 구 of the user's 시 cannot be told apart.
        let suwon_gu = DistrictFilter::of("gyeonggi", "41117").expect("영통구");
        assert!(!suwon_gu.hides(Some(&list(&["41110"]))));
        assert!(suwon_gu.hides(Some(&list(&["41460"]))));
        let suwon = DistrictFilter::of("gyeonggi", "41110").expect("수원시");
        assert!(!suwon.hides(Some(&list(&["41117"]))));
        // A district outside the sido, retired or unreadable reads as absent.
        assert_eq!(DistrictFilter::of("busan", "11620"), None);
        assert_eq!(DistrictFilter::of("incheon", "28110"), None);
        assert_eq!(DistrictFilter::of("busan", "금정구"), None);
        // Both spellings of a renumbered province are one district.
        let chuncheon = DistrictFilter::of("gangwon", "42110").expect("춘천시");
        assert!(!chuncheon.hides(Some(&list(&["51110"]))));
        assert!(!chuncheon.hides(Some(&list(&["42110"]))));
        assert!(chuncheon.hides(Some(&list(&["42130"]))));
    }

    /// The list filter and the structural check are one decision: over
    /// every current district as the user and every one- and two-entry
    /// list of that sido (with an unresolved or foreign entry mixed in), the
    /// filter hides a row exactly when the check fails.
    #[test]
    fn the_district_filter_hides_exactly_the_failed_checks() {
        let codes = crate::districts::CITY_CODES;
        let mut p = test_program("policy");
        let mut compared = 0;
        for user in codes.iter().step_by(7) {
            let region = district_region(user).expect("a sido");
            let filter = DistrictFilter::of(region, user).expect("a current district");
            let same: Vec<&str> = codes
                .iter()
                .copied()
                .filter(|c| district_region(c) == Some(region))
                .collect();
            let mut lists: Vec<Option<Vec<String>>> = vec![None, Some(vec![])];
            for a in &same {
                lists.push(Some(vec![(*a).into()]));
                lists.push(Some(vec![(*a).into(), "수영구".into()]));
                lists.push(Some(vec![(*a).into(), "28110".into()]));
                lists.push(Some(vec![(*a).into(), "11110".into()]));
                lists.push(Some(vec![(*a).into(), same[0].into()]));
            }
            p.regions = Some(vec![region.into()]);
            p.provider_name = None;
            for listed in lists {
                p.region_districts = listed.clone();
                let failed =
                    district(&p, region, Some(user)).is_some_and(|c| c.status == RuleVerdict::Fail);
                assert_eq!(
                    filter.hides(listed.as_deref()),
                    failed,
                    "user {user}, listed {listed:?}"
                );
                compared += 1;
            }
        }
        assert!(compared > 1000, "{compared}");
    }

    #[test]
    fn district_mismatch_excludes_and_missing_city_asks_for_it() {
        // 부산 수영구 only (audit 00638ac6); P1 lives in 금정구.
        let mut p = test_program("policy");
        p.regions = Some(vec!["busan".into()]);
        p.region_districts = Some(vec!["26500".into()]);
        let fail = district(&p, "busan", Some("26410")).unwrap();
        assert_eq!(fail.status, RuleVerdict::Fail);
        assert_eq!(exclusion(&[fail]), Some(ExclusionReason::Region));

        let pass = district(&p, "busan", Some("26500")).unwrap();
        assert_eq!(pass.status, RuleVerdict::Pass);

        let missing = district(&p, "busan", None).unwrap();
        assert_eq!(missing.status, RuleVerdict::Unknown);
        assert_eq!(missing.missing_field, Some("city_code"));
        assert!(
            listable(&[missing]),
            "a blank district is not a hidden scope"
        );

        // A city_code outside the saved sido is not trusted as the district.
        let elsewhere = district(&p, "busan", Some("11620")).unwrap();
        assert_eq!(elsewhere.missing_field, Some("city_code"));
    }

    /// 2026 청년 월세 지원 (서울) lists all 25 자치구: a Seoul resident has no
    /// district left to say. Every sido alike, in the form its source sends
    /// (the 구 of a 시 without the 시, or the 시 alone); one district less is
    /// a limit again.
    #[test]
    fn a_list_of_every_district_is_the_whole_sido() {
        let mut p = test_program("policy");
        p.provider_name = None;
        let mut sidos = std::collections::BTreeSet::new();
        for code in crate::districts::CITY_CODES {
            sidos.insert(district_region(code).expect("a sido"));
        }
        assert_eq!(sidos.len(), SIDO_COUNT);
        for region in sidos {
            let own = || {
                crate::districts::CITY_CODES
                    .iter()
                    .filter(move |code| district_region(code) == Some(region))
            };
            let is_city = |code: &str| {
                crate::districts::CITY_PARENTS
                    .iter()
                    .any(|(_, city)| *city == code)
            };
            let smallest: Vec<String> = own()
                .filter(|code| !is_city(code))
                .map(|code| spellings(code).pop().expect("a spelling"))
                .collect();
            let largest: Vec<String> = own()
                .filter(|code| parent_city(code).is_none())
                .map(|code| (*code).to_owned())
                .collect();
            p.regions = Some(vec![region.into()]);
            for listed in [smallest, largest] {
                let user = own().next().copied();
                for city in [None, user] {
                    p.region_districts = Some(listed.clone());
                    assert_eq!(district(&p, region, city), None, "{region} {city:?}");
                }
                for left_out in 0..listed.len() {
                    let mut fewer = listed.clone();
                    fewer.remove(left_out);
                    if fewer.is_empty() {
                        continue; // 세종 is one district.
                    }
                    p.region_districts = Some(fewer);
                    let check = district(&p, region, None).expect("a limit");
                    assert_eq!(check.missing_field, Some("city_code"), "{region}");
                }
            }
        }
    }

    #[test]
    fn city_covers_its_gu_and_a_coarser_user_city_is_unknown() {
        let mut p = test_program("policy");
        p.regions = Some(vec!["gyeonggi".into()]);
        p.region_districts = Some(vec!["41110".into()]); // 수원시
        assert_eq!(
            district(&p, "gyeonggi", Some("41117")).unwrap().status, // 영통구
            RuleVerdict::Pass
        );
        assert_eq!(
            district(&p, "gyeonggi", Some("41460")).unwrap().status, // 용인시
            RuleVerdict::Fail
        );
        p.region_districts = Some(vec!["41117".into()]);
        let coarse = district(&p, "gyeonggi", Some("41110")).unwrap();
        assert_eq!(coarse.status, RuleVerdict::Unknown);
        assert_eq!(coarse.missing_field, Some("city_code"));
        // Metropolitan 구 never join by prefix: 금정구 26410 vs 해운대구 26350.
        p.regions = Some(vec!["busan".into()]);
        p.region_districts = Some(vec!["26350".into()]);
        assert_eq!(
            district(&p, "busan", Some("26410")).unwrap().status,
            RuleVerdict::Fail
        );
    }

    /// Audit H2: 영동군 43740 ends in 0 and shares four digits with 증평군
    /// 43745, but it is not a 시 with 구. Parentage comes from the official
    /// table, not from the digits.
    #[test]
    fn a_gun_is_not_the_parent_of_its_numeric_neighbour() {
        let mut p = test_program("policy");
        p.regions = Some(vec!["chungbuk".into()]);
        p.region_districts = Some(vec!["43740".into()]); // 영동군
        let check = district(&p, "chungbuk", Some("43745")).unwrap(); // 증평군
        assert_eq!(check.status, RuleVerdict::Fail);
        assert_eq!(
            district_check(
                &p,
                &StructuralProfile {
                    region_code: Some("chungbuk"),
                    city_code: Some("43745"),
                    ..Default::default()
                }
            )
            .1,
            None
        );
        p.region_districts = Some(vec!["43745".into()]);
        let reverse = district(&p, "chungbuk", Some("43740")).unwrap();
        assert_eq!(reverse.status, RuleVerdict::Fail);
        assert_eq!(reverse.missing_field, None);
        // 청주시 43110 is the parent of 상당구 43111.
        p.region_districts = Some(vec!["43110".into()]);
        assert_eq!(
            district(&p, "chungbuk", Some("43111")).unwrap().status,
            RuleVerdict::Pass
        );
    }

    /// Audit M2: a programme entry that is not a current code is not a
    /// mismatch. A retired code with no successor in the official table
    /// (인천 중구 28110, 군위군 47720) or a name ("수영구") leaves the user's
    /// district unknown: shown as 확인 필요, never hidden, never confirmed,
    /// and no district ranking bonus. The official 광주·전남 12xxx numbering
    /// reads as the client code (12210 → 29110).
    #[test]
    fn a_retired_or_unparseable_district_is_unresolved_not_a_mismatch() {
        let listed_unknown = |p: &Program, region: &str, city: &str| {
            let profile = StructuralProfile {
                region_code: Some(region),
                city_code: Some(city),
                ..Default::default()
            };
            let (check, matched) = district_check(p, &profile);
            let check = check.expect("a district check");
            assert_eq!(check.status, RuleVerdict::Unknown, "{city}");
            assert_eq!(check.missing_field, None, "{city}");
            assert!(listable(&[check]), "{city}");
            assert_eq!(matched, None, "{city}");
        };
        let mut p = test_program("policy");
        p.regions = Some(vec!["incheon".into()]);
        p.region_districts = Some(vec!["28110".into()]);
        listed_unknown(&p, "incheon", "28125");
        // Another sido's retired code still limits the row to that sido.
        p.regions = Some(vec!["incheon".into()]);
        assert_eq!(
            district(&p, "busan", Some("26410")).unwrap().status,
            RuleVerdict::Fail
        );

        p.regions = Some(vec!["gyeongbuk".into()]);
        p.region_districts = Some(vec!["47720".into()]);
        listed_unknown(&p, "gyeongbuk", "47730");

        p.regions = Some(vec!["busan".into()]);
        p.region_districts = Some(vec!["수영구".into()]);
        listed_unknown(&p, "busan", "26410");
        // A listed current code still decides for its own users.
        p.region_districts = Some(vec!["수영구".into(), "26500".into()]);
        assert_eq!(
            district(&p, "busan", Some("26500")).unwrap().status,
            RuleVerdict::Pass
        );
        listed_unknown(&p, "busan", "26410");

        p.regions = Some(vec!["gwangju".into()]);
        p.region_districts = Some(vec!["12210".into()]); // 광주 동구, official numbering
        assert_eq!(
            district(&p, "gwangju", Some("29110")).unwrap().status,
            RuleVerdict::Pass
        );
        assert_eq!(
            district(&p, "gwangju", Some("29140")).unwrap().status,
            RuleVerdict::Fail
        );
    }

    /// Review R-M4: an unresolved programme entry leaves every listed sido
    /// unknown (a retired code may have moved sido: 군위 47720 is now 대구),
    /// and a saved user code that is not current is a missing city_code,
    /// never a mismatch.
    #[test]
    fn a_retired_code_on_either_side_is_unknown_not_a_mismatch() {
        let mut p = test_program("policy");
        p.regions = Some(vec!["daegu".into()]);
        p.region_districts = Some(vec!["47720".into()]);
        let (check, matched) = district_check(
            &p,
            &StructuralProfile {
                region_code: Some("daegu"),
                city_code: Some("27110"),
                ..Default::default()
            },
        );
        assert_eq!(check.map(|c| c.status), Some(RuleVerdict::Unknown));
        assert_eq!(matched, None);
        p.regions = Some(vec!["incheon".into()]);
        p.region_districts = Some(vec!["28125".into()]);
        let stale = district(&p, "incheon", Some("28110")).unwrap();
        assert_eq!(
            (stale.status, stale.missing_field),
            (RuleVerdict::Unknown, Some("city_code"))
        );
        assert_eq!(current_district("28125"), Current::Current("28125".into()));
        assert_eq!(
            current_district("2812500000"),
            Current::Current("28125".into())
        );
        assert_eq!(current_district("12210"), Current::Current("29110".into()));
        assert_eq!(current_district("28110"), Current::Retired);
        assert_eq!(current_district("수영구"), Current::NotACode);
    }

    /// Audit H2 table: among every pair of current codes that share four
    /// digits, only a listed (구, 시) pair joins.
    #[test]
    fn only_listed_parents_cover_a_numeric_neighbour() {
        let codes = crate::districts::CITY_CODES;
        let listed =
            |child: &str, parent: &str| crate::districts::CITY_PARENTS.contains(&(child, parent));
        for a in codes {
            for b in codes {
                if a == b || a[..4] != b[..4] {
                    continue;
                }
                assert_eq!(
                    district_covers(a, b) == Some(true),
                    listed(b, a),
                    "programme {a} user {b}"
                );
                assert_eq!(
                    district_covers(a, b).is_none(),
                    listed(a, b),
                    "programme {a} user {b}"
                );
            }
        }
        assert!(crate::districts::CITY_PARENTS
            .windows(2)
            .all(|w| w[0].0 < w[1].0));
        for (child, parent) in crate::districts::CITY_PARENTS {
            assert!(is_known_district(child) && is_known_district(parent));
        }
    }

    #[test]
    fn sido_government_providers_are_sido_wide_and_districts_are_not() {
        for wide in [
            "부산광역시",
            "부산광역시 청년산학국 청년정책과",
            "부산광역시교육청",
        ] {
            assert!(sido_wide_provider(wide, "busan"), "{wide}");
        }
        for not in [
            "부산광역시 수영구",
            "부산광역시 기장군",
            "경기도 수원시",
            "부산진구",
            "경제교통국",
            "",
        ] {
            assert!(!sido_wide_provider(not, "busan"), "{not}");
        }
        assert!(!sido_wide_provider("서울특별시", "busan"));
    }

    #[test]
    fn a_sido_listed_without_its_districts_is_sido_wide() {
        // 부산 전체 + 경남 김해시 only.
        let mut p = test_program("policy");
        p.regions = Some(vec!["busan".into(), "gyeongnam".into()]);
        p.region_districts = Some(vec!["48250".into()]);
        assert_eq!(district(&p, "busan", Some("26410")), None);
        assert_eq!(
            district(&p, "gyeongnam", Some("48121")).unwrap().status,
            RuleVerdict::Fail
        );
        assert_eq!(
            district(&p, "gyeongnam", Some("48250")).unwrap().status,
            RuleVerdict::Pass
        );
    }

    /// Audit 2026-12-09 (미검증 졸업예정자): the enrollment list and the
    /// profile compare as canonical codes. An exact string match failed a
    /// profile saved as "enrolled" against a list written "재학", and failed
    /// every profile against a status the vocabulary does not know.
    #[test]
    fn enrollment_lists_compare_canonical_codes() {
        let decide = |listed: Value, mine: Option<&str>| {
            let mut p = test_program("policy");
            p.normalized_payload = Some(json!({ "enrollment_statuses": listed }));
            let profile = StructuralProfile {
                enrollment_status: mine,
                ..Default::default()
            };
            structural_checks(&p, None, &profile)
                .into_iter()
                .find(|c| c.kind == CheckKind::Enrollment)
                .unwrap()
                .status
        };
        assert_eq!(decide(json!(["재학"]), Some("enrolled")), RuleVerdict::Pass);
        assert_eq!(
            decide(json!(["enrolled"]), Some("졸업예정")),
            RuleVerdict::Pass
        );
        assert_eq!(
            decide(json!(["enrolled", "재학"]), Some("on_leave")),
            RuleVerdict::Fail
        );
        assert_eq!(
            decide(json!(["휴학"]), Some("graduated")),
            RuleVerdict::Fail
        );
        // A listed status no code covers: never a contradiction.
        assert_eq!(
            decide(json!(["졸업예정자"]), Some("enrolled")),
            RuleVerdict::Unknown
        );
        assert_eq!(
            decide(json!(["재학", "졸업예정자"]), Some("graduated")),
            RuleVerdict::Unknown
        );
        // An answer the vocabulary does not know: unknown, not fail.
        assert_eq!(
            decide(json!(["enrolled"]), Some("모름")),
            RuleVerdict::Unknown
        );
        assert_eq!(decide(json!(["enrolled"]), None), RuleVerdict::Unknown);
    }

    /// "해당 없음" says the user is not a student now. It contradicts a list
    /// of student states, and may or may not be a graduate.
    #[test]
    fn a_person_who_is_no_student_is_outside_student_lists_only() {
        let check = |listed: Value| {
            let mut p = test_program("policy");
            p.normalized_payload = Some(json!({ "enrollment_statuses": listed }));
            let profile = StructuralProfile {
                enrollment_status: Some("not_student"),
                ..Default::default()
            };
            structural_checks(&p, None, &profile)
                .into_iter()
                .find(|c| c.kind == CheckKind::Enrollment)
                .unwrap()
        };
        for listed in [
            json!(["enrolled"]),
            json!(["재학", "휴학"]),
            json!(["enrolled", "on_leave", "research_student"]),
        ] {
            assert_eq!(check(listed.clone()).status, RuleVerdict::Fail, "{listed}");
        }
        for listed in [
            json!(["graduated"]),
            json!(["enrolled", "졸업"]),
            json!(["enrolled", "졸업예정자"]),
        ] {
            let found = check(listed.clone());
            assert_eq!(found.status, RuleVerdict::Unknown, "{listed}");
            // Answered: the same question again would settle nothing.
            assert_eq!(found.missing_field, None, "{listed}");
        }
    }

    /// a35a0e9b, 4067fb7a, 392a74c0, 45fe3831, c85783e0: teachers, staff and
    /// others beside the students; 619dd820: students alone.
    #[test]
    fn a_student_code_refuses_nobody_the_text_names_beside_the_students() {
        let check = |title: &str, summary: &str, flag: Option<bool>| {
            let mut p = test_program("corporate_benefit");
            p.title = title.into();
            p.summary = Some(summary.into());
            p.normalized_payload =
                Some(json!({ "audience_scope": "higher_education", "beside_students_text": flag }));
            let profile = StructuralProfile {
                enrollment_status: Some("not_student"),
                ..Default::default()
            };
            let check = structural_checks(&p, None, &profile)
                .into_iter()
                .find(|c| c.kind == CheckKind::Enrollment)
                .unwrap();
            (check.status, check.exception_target())
        };
        let open = (RuleVerdict::Unknown, Some("S-enrollment"));
        let shut = (RuleVerdict::Fail, None);
        for (title, summary, want) in [
            ("JetBrains 학생·교사용 무료 라이선스", "", open),
            ("학생·교육자용 Office 365 A1 무료", "", open),
            (
                "Paperpile 학생 50% 할인",
                "학생, 교직원, 연구자는 할인을 받습니다.",
                open,
            ),
            (
                "부산대 산지니 AI",
                "부산대 교직원과 재학·휴학 중인 학생은 산지니 AI에서",
                open,
            ),
            (
                "청년 취업역량강화 지원사업",
                "재학생 및 지역 청년을 대상으로",
                open,
            ),
            (
                "대학 재학생 맞춤형 고용서비스",
                "심층 상담을 통해 포트폴리오 설계",
                shut,
            ),
            (
                "대학생 천원의 아침밥",
                "관내 거주 재학 및 휴학생, 최대 4학기 지원",
                shut,
            ),
        ] {
            assert_eq!(check(title, summary, None), want, "{title}");
        }
        // The decision query carries the flag instead of the text.
        assert_eq!(check("Paperpile 학생 50% 할인", "", Some(true)), open);
    }
}
