use super::wording::{self, Words};
use crate::services::{profile_validation::School, program_content};
use mazimi_core::{
    applicant_review::ReviewEffect,
    audience::{self, Group},
    condition_review::{self, overrides::CodeOverride},
    eligibility_text::EligibilityText,
    income::IncomeCondition,
    models::{
        CheckEvidence, EligibilityRule, Evidence, EvidenceCheck, ExclusionReason, Program,
        UserProfile,
    },
    rule_engine::{self, EligibilityProfile, RuleNode, RuleVerdict},
    structural::{self, CheckKind, StructuralProfile},
};
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Serialize)]
pub struct Assessment {
    pub status: RuleVerdict,
    pub summary: &'static str,
    pub checks: Vec<Check>,
    pub missing_fields: Vec<String>,
    pub profile_version: Option<i32>,
    /// Structural checks a current review's code override replaced, with
    /// the replacement's status and, when the profile is listed only through
    /// the override, the list's exception label (grounded Q&A reports these,
    /// not the code).
    #[serde(skip)]
    pub overridden: Vec<(CheckKind, RuleVerdict, Option<&'static str>)>,
    /// The income leaves of the hard rule read alone ([`income_leaves`]);
    /// `None` when it has none.
    #[serde(skip)]
    income_in_rule: Option<RuleVerdict>,
    /// How the recommendation list decides this programme for the saved
    /// profile ([`recommendations::decide`]): `Ok(pass)` listed, `Err`
    /// hidden; `None` until applied or when the list cannot decide (no
    /// birth year or region). Only a listed `pass` lets the card pass.
    ///
    /// [`recommendations::decide`]: crate::services::recommendations::decide
    #[serde(skip)]
    listed: ListDecision,
}

/// A list decision for a single programme ([`crate::services::recommendations::Listing`]),
/// `None` when the list cannot decide; see [`Assessment::apply_list_decision`].
pub type ListDecision = Option<crate::services::recommendations::Listing>;

/// What a check is about. The grounded verdict selects checks by it, never
/// by label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Age,
    Region,
    District,
    School,
    Enrollment,
    /// A condition of the registered hard rule, or the lack of one.
    HardRule,
    /// Conditions the notice only writes out: nothing compared them. The
    /// row never decides the status, which the list does without it.
    Stated,
    /// The coded 기준 중위소득 condition ([`mazimi_core::income`]).
    Income,
    ApplicantClass,
    CorporateTerms,
    /// A notice condition a code override or a reviewed rule decides.
    Notice,
    /// The target group the list reads from the notice or its youth_fit
    /// verdict.
    Audience,
    /// A reviewed application window.
    Window,
}

/// One row of the card. Rows about the same thing are one row
/// ([`add`]), so a label names a row.
pub struct Check {
    pub kind: Kind,
    pub label: &'static str,
    pub status: RuleVerdict,
    pub words: Words,
    /// Citations for this condition; omitted when none exist.
    pub evidence: Vec<Evidence>,
    cites: Option<EvidenceCheck>,
    /// Hard-rule fields the row requires: an approved fact about one of them
    /// is cited here.
    fields: Vec<String>,
    /// Conditions left to the notice as a whole: the row names nothing to
    /// check by itself; the assessment's missing profile fields do (the
    /// 비서's answer says those, never this row's label).
    pub bundle: bool,
    /// The notice's one short condition, shown in place of the label. It is
    /// the very line the detail page lists, which leaves it out below.
    title: Option<String>,
}

impl Check {
    fn new(kind: Kind, label: &'static str, status: RuleVerdict, words: Words) -> Self {
        Self {
            kind,
            label,
            status,
            words,
            evidence: Vec::new(),
            cites: None,
            fields: Vec::new(),
            bundle: false,
            title: None,
        }
    }

    /// The row without the person's own answers: what the assistant model
    /// and its answers may read.
    pub fn detail(&self) -> String {
        self.words.detail(self.status)
    }
}

/// The person's own screen: `detail` includes their answers. Nothing else
/// serializes a check; the assistant's tools read [`Check::detail`].
impl Serialize for Check {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Row<'a> {
            label: &'a str,
            status: RuleVerdict,
            detail: String,
            #[serde(skip_serializing_if = "<[_]>::is_empty")]
            evidence: &'a [Evidence],
        }
        Row {
            label: self.title.as_deref().unwrap_or(self.label),
            status: self.status,
            detail: self.words.shown(self.status),
            evidence: &self.evidence,
        }
        .serialize(serializer)
    }
}

/// Add a row, or join it to the row of the same label: both are required, so
/// the worse status holds and the overall status is the same either way.
fn add(checks: &mut Vec<Check>, check: Check) {
    let Some(row) = checks.iter_mut().find(|c| c.label == check.label) else {
        checks.push(check);
        return;
    };
    row.words.merge(check.words);
    row.status = worse(row.status, check.status);
    if row.kind == Kind::HardRule {
        row.kind = check.kind;
    }
    row.cites = row.cites.or(check.cites);
    row.fields.extend(check.fields);
    row.bundle |= check.bundle;
}

/// Label of the row for conditions only the notice states.
const STATED: &str = "공고에 적힌 조건";

/// The notice's 시·군·구 is not known, so no answer of the person settles it.
const DISTRICT_IN_NOTICE: &str = "대상 시·군·구를 공고에서 확인해 주세요";

/// Characters of a notice line that still reads as the title of a row.
const TITLE: usize = 60;

fn stated_row(kind: Kind, program: &Program) -> Check {
    let words = Words::note("공고에서 직접 확인해 주세요");
    let title = match program_content::stated_lines(program).as_slice() {
        [only] if !only.contains('\n') && only.chars().count() <= TITLE => Some(only.clone()),
        _ => None,
    };
    Check {
        bundle: true,
        title: title.filter(|_| program_content::states_conditions(program)),
        ..Check::new(kind, STATED, RuleVerdict::Unknown, words)
    }
}

impl Assessment {
    /// Status of the income conditions: the coded 기준 중위소득 check and
    /// the income leaves of the hard rule, the worse of the two; `None` when
    /// the programme registers neither.
    pub fn income(&self) -> Option<RuleVerdict> {
        self.checks
            .iter()
            .filter(|c| c.kind == Kind::Income)
            .map(|c| c.status)
            .chain(self.income_in_rule)
            .reduce(worse)
    }

    /// What the grounded verdict reads of this assessment.
    pub fn overall(&self) -> crate::services::grounded_qa::verdict::Overall<'_> {
        crate::services::grounded_qa::verdict::Overall {
            status: self.status,
            summary: self.summary,
            income: self.income(),
            overridden: &self.overridden,
        }
    }

    /// Add the reviewed applicant class as a check. A hidden (`organisation`
    /// / `business`) programme fails it, so the assistant never answers
    /// "일치해요" for a programme the list leaves out as not applicable by an
    /// individual. A demoted (`indirect`) one gets an unconfirmed note but
    /// keeps its status, as the list keeps its `eligibility_status`.
    pub fn apply_applicant_review(&mut self, effect: ReviewEffect) {
        let (status, detail) = match effect {
            ReviewEffect::None => return,
            ReviewEffect::Hide => (
                RuleVerdict::Fail,
                "기관·기업이 신청하는 사업이라 개인은 직접 신청할 수 없어요",
            ),
            ReviewEffect::Demote => (
                RuleVerdict::Unknown,
                "기업·대학 같은 참여기관을 통해 신청해요. 참여기관인지 확인해 주세요",
            ),
        };
        let words = Words::note(detail);
        add(
            &mut self.checks,
            Check::new(Kind::ApplicantClass, "신청 주체", status, words),
        );
        self.settle();
    }

    /// Take the recommendation list's decision for this programme
    /// ([`recommendations::decide_on`]). The card is `pass` only when the
    /// list lists it as `pass` and every check passes. A hidden row is never
    /// `pass`: a gate the card has no check for adds one naming the list's
    /// reason ([`hidden_check`]) when no check already fails; a reason the
    /// card's own checks state (age, region, school, enrollment, income: the
    /// same functions) is left to them, so a hide on a value the profile
    /// lacks reads `unknown`, not `fail`. A target-group hide is one of
    /// those: a stated contradiction fails through the card's own
    /// `audience::membership` check, and the stored youth_fit verdict hides
    /// without reading an answer, so the hide reads like an open audience.
    ///
    /// [`recommendations::decide_on`]: crate::services::recommendations::decide_on
    pub fn apply_list_decision(&mut self, listed: ListDecision) {
        use crate::services::recommendations::Listing;
        match listed {
            Some(Listing::Hidden(reason)) if reason != ExclusionReason::TargetGroup => {
                let named = self.checks.iter().any(|c| c.status == RuleVerdict::Fail);
                if let (false, Some((kind, label, note))) = (named, hidden_check(reason)) {
                    let words = Words::note(note);
                    add(
                        &mut self.checks,
                        Check::new(kind, label, RuleVerdict::Fail, words),
                    );
                }
            }
            // Listed on an open audience check, or hidden for the target
            // group: the card's own membership check (the same
            // `audience::membership`) names it when it is not a pass; never two.
            Some(
                Listing::Open {
                    audience_open: true,
                }
                | Listing::Hidden(ExclusionReason::TargetGroup),
            ) if !self
                .checks
                .iter()
                .any(|c| c.kind == Kind::Audience && c.status != RuleVerdict::Pass) =>
            {
                let words = Words::note("공고에서 대상을 확인해 주세요");
                add(
                    &mut self.checks,
                    Check::new(Kind::Audience, "지원 대상", RuleVerdict::Unknown, words),
                );
            }
            // Every condition of the notice was reviewed and passed.
            Some(Listing::Pass { verified: true }) => {
                self.checks.retain(|c| c.kind != Kind::Stated);
            }
            // Listed on a check only the review names.
            Some(Listing::Open { .. })
                if self
                    .checks
                    .iter()
                    .all(|c| c.status == RuleVerdict::Pass || c.kind == Kind::ApplicantClass) =>
            {
                let words = Words::note("추가 자격 조건 확인이 필요해요");
                add(
                    &mut self.checks,
                    Check::new(Kind::Notice, "공고 조건", RuleVerdict::Unknown, words),
                );
            }
            _ => {}
        }
        self.listed = listed;
        self.settle();
    }

    /// Status and summary from the checks and the list's decision; the rows
    /// that need the person first (failed, open, passed).
    fn settle(&mut self) {
        let status = if self.checks.iter().any(|c| c.status == RuleVerdict::Fail) {
            RuleVerdict::Fail
        } else if matches!(
            self.listed,
            Some(crate::services::recommendations::Listing::Pass { .. })
        )
            // A demoted applicant class keeps the list's status (review M2),
            // and so do conditions nothing compared.
            && self.checks.iter().all(|c| {
                c.status == RuleVerdict::Pass
                    || matches!(c.kind, Kind::ApplicantClass | Kind::Stated)
            })
        {
            RuleVerdict::Pass
        } else {
            RuleVerdict::Unknown
        };
        self.status = status;
        self.summary = summary(status);
        self.checks.sort_by_key(|c| match c.status {
            RuleVerdict::Fail => 0,
            // Last: the app draws the notice's own lines under it.
            RuleVerdict::Unknown if c.bundle => 3,
            RuleVerdict::Unknown => 1,
            RuleVerdict::Pass => 2,
        });
    }

    /// Attach each citation to the check it supports.
    pub fn cite(&mut self, evidence: &[CheckEvidence]) {
        for check in &mut self.checks {
            check.evidence = evidence
                .iter()
                .filter(|e| match &e.rule_field {
                    Some(field) => check.fields.contains(field),
                    None => check.cites == Some(e.check),
                })
                .map(|e| e.evidence.clone())
                .collect();
        }
    }
}

struct OptionalProfile<'a>(Option<&'a UserProfile>);
impl EligibilityProfile for OptionalProfile<'_> {
    fn eligibility_value(&self, field: &str) -> Option<Value> {
        self.0.and_then(|p| p.eligibility_value(field))
    }

    fn eligibility_candidates(&self, field: &str) -> Option<Vec<Value>> {
        self.0.and_then(|p| p.eligibility_candidates(field))
    }

    fn birth(&self) -> Option<(i32, Option<chrono::NaiveDate>)> {
        self.0.and_then(|p| p.birth())
    }
}

/// Missing fields users are asked for first: the ones most checks depend on.
const MISSING_PRIORITY: &[&str] = &[
    "birth_year",
    "region_code",
    "enrollment_status",
    "income_bracket",
];

fn missing_rank(field: &str) -> (usize, &str) {
    (
        MISSING_PRIORITY
            .iter()
            .position(|f| *f == field)
            .unwrap_or(MISSING_PRIORITY.len()),
        field,
    )
}

/// Explain the saved profile against a programme. Structural conditions come
/// from [`structural::structural_checks`], the same function the
/// recommendation list filters with; `school` is the catalogue school the saved
/// school resolved to.
/// In production the list's decision comes from
/// [`crate::services::recommendations::decide_on`]; here from
/// [`crate::services::recommendations::decide`] with no audience text,
/// youth_fit verdict or review.
#[cfg(test)]
pub fn assess(
    program: &Program,
    program_university_id: Option<&str>,
    profile: Option<&UserProfile>,
    school: Option<&School>,
    rule: Option<&EligibilityRule>,
) -> Assessment {
    use crate::services::recommendations::{decide, GateColumns, ReviewContext};
    let mut assessment = assess_with_overrides(
        program,
        program_university_id,
        profile,
        school,
        rule,
        &[],
        None,
    );
    let listed = profile
        .cloned()
        .and_then(super::bundles::profile_input)
        .map(|input| {
            let gate = GateColumns::default();
            let facts = gate.facts(program, None);
            decide(
                program,
                program_university_id,
                &input,
                school,
                rule,
                &facts,
                ReviewContext::none(chrono::Utc::now()),
            )
        });
    assessment
        .apply_list_decision(listed.map(|d| crate::services::recommendations::Listing::of(&d)));
    assessment
}

/// The structural check an `S-` target replaces, its card label and the
/// evidence it cites; `C-` targets are named after the rule fields.
fn override_card(
    target: &CodeOverride,
) -> (Option<CheckKind>, &'static str, Option<EvidenceCheck>) {
    match target.structural_kind() {
        Some(CheckKind::Age) => (Some(CheckKind::Age), "연령", Some(EvidenceCheck::Age)),
        Some(CheckKind::Region) => (Some(CheckKind::Region), "지역", Some(EvidenceCheck::Region)),
        Some(CheckKind::District) => (
            Some(CheckKind::District),
            "시·군·구",
            Some(EvidenceCheck::Region),
        ),
        Some(CheckKind::Enrollment) => (
            Some(CheckKind::Enrollment),
            "학적",
            Some(EvidenceCheck::Enrollment),
        ),
        _ => (
            None,
            match target.target.as_str() {
                "C-job" => "취업 상태",
                "C-school" => "학력",
                "C-major" => "전공 계열",
                _ => "지원 대상",
            },
            None,
        ),
    }
}

/// The card's checks with the applied code overrides of a current condition review
/// ([`mazimi_core::condition_review::overrides::applicable`]), so the card
/// reads a row exactly as the recommendation list does: an overridden
/// structural check or compiled source condition is replaced by its
/// replacement (`fail` only when the profile contradicts it, else `unknown`
/// with the override's check), never reported as the narrower code rule.
/// The status is never `pass` here: only the list's decision
/// ([`Assessment::apply_list_decision`]) can make it so.
pub fn assess_with_overrides(
    program: &Program,
    program_university_id: Option<&str>,
    profile: Option<&UserProfile>,
    school: Option<&School>,
    rule: Option<&EligibilityRule>,
    overrides: &[&CodeOverride],
    tier: Option<mazimi_core::youth_fit::Tier>,
) -> Assessment {
    let mut checks = Vec::new();
    let mut overridden = Vec::new();
    let mut missing = BTreeSet::new();
    // Rule leaves count `age` on the programme's reference days, as the
    // structural age check does.
    let optional = OptionalProfile(profile);
    let basis = rule_engine::AgeBasis::of(program);
    let facts = StructuralProfile {
        birth_year: profile.and_then(|p| p.birth_year),
        birth_date: profile.and_then(|p| p.birth_date),
        region_code: profile.and_then(|p| p.region_code.as_deref()),
        enrollment_status: profile.and_then(|p| p.enrollment_status.as_deref()),
        university_id: school.map(|s| s.id.as_str()),
        city_code: profile.and_then(|p| p.city_code.as_deref()),
        employment_status: profile.and_then(|p| p.employment_status.as_deref()),
        military_status: profile.and_then(|p| p.military_status.as_deref()),
        school_region: school.and_then(|s| s.region.as_deref()),
    };
    let code_checks = structural::structural_checks(program, program_university_id, &facts);
    // Open in the notice; a 시·군·구 the person has not saved is a row of its own.
    let district_open = code_checks.iter().any(|c| {
        c.kind == CheckKind::District
            && c.status == RuleVerdict::Unknown
            && c.missing_field.is_none()
            && !c.exposure_only
    });
    for check in code_checks
        .iter()
        .filter(|c| {
            !overrides
                .iter()
                .any(|o| o.structural_kind() == Some(c.kind) && !o.idle(&code_checks))
        })
        // A region the row is only shown by is no condition: neither met
        // nor unmet is cited for it.
        .filter(|c| !c.exposure_only)
    {
        if let Some(field) = check.missing_field {
            missing.insert(field.to_owned());
        }
        let cites = match check.kind {
            CheckKind::Age => Some(EvidenceCheck::Age),
            CheckKind::Region | CheckKind::District => Some(EvidenceCheck::Region),
            CheckKind::Enrollment => Some(EvidenceCheck::Enrollment),
            CheckKind::School | CheckKind::Audience => None,
        };
        let mine = |field| profile.and_then(|p| wording::mine(field, p, &basis));
        let districts = || {
            program
                .region_districts
                .as_deref()
                // A place met only by some of those it is for: named to the
                // ones who meet it, to check for the others.
                .filter(|codes| {
                    check.status == RuleVerdict::Pass
                        || structural::programme_districts(codes).unresolved.is_empty()
                })
                .and_then(|codes| wording::districts(codes, profile))
        };
        // The right sido alone, a 시·군·구 still open: the residence is not met.
        let status = match (check.kind, check.status) {
            (CheckKind::Region, RuleVerdict::Pass) if district_open => RuleVerdict::Unknown,
            (_, status) => status,
        };
        // Region and 시·군·구 of one status are one row, which names the
        // 시·군·구 and the person's own.
        let same = |c: &Check| c.kind == Kind::Region && c.status == status;
        if let (CheckKind::District, Some(region)) =
            (check.kind, checks.iter_mut().find(|c| same(c)))
        {
            match districts() {
                Some(districts) => {
                    let place = mine("city_code").or_else(|| mine("region_code"));
                    region.words.condition = Words::asks(districts).mine(place).condition;
                }
                None => region.words.merge(Words::note(DISTRICT_IN_NOTICE)),
            }
            region.words.enter.extend(
                check
                    .missing_field
                    .and_then(|field| wording::enter(field, None)),
            );
            continue;
        }
        let (label, mut words) = match check.kind {
            CheckKind::Age => {
                // Ages the text states otherwise than the code: the stated
                // ones ("만 6~23세, 만 65세 이상").
                let bands = match EligibilityText::of(program).and_then(|t| t.age) {
                    Some(age) => age.stated.iter().map(|b| (b.min, b.max)).collect(),
                    None => vec![(program.min_age, program.max_age)],
                };
                let bounds = bands
                    .iter()
                    .filter_map(|(min, max)| wording::ages(*min, *max))
                    .collect::<Vec<_>>()
                    .join(", ");
                // Another reference day moves the age by a year at most.
                let day_decides = facts.birth_year.is_some_and(|year| {
                    let today = rule_engine::AgeBasis::today();
                    let (age, _) = rule_engine::ages(year, facts.birth_date, &today);
                    let inside = |age: i32| {
                        bands.iter().any(|(min, max)| {
                            min.is_none_or(|min| age >= min) && max.is_none_or(|max| age <= max)
                        })
                    };
                    inside(age - 1) != inside(age) || inside(age + 1) != inside(age)
                });
                let mut words = match bounds.is_empty() {
                    true => Words::default(),
                    false => Words::asks(bounds),
                }
                .mine(mine("age"));
                // The birthday is known and still does not settle it.
                if facts.birth_date.is_some() && !check.exception && day_decides {
                    words
                        .notes
                        .push("공고의 나이 기준일을 확인해 주세요".into());
                }
                ("연령", words)
            }
            CheckKind::Region => {
                let regions = program
                    .shown_regions()
                    .filter(|_| !check.unresolved_scope)
                    .and_then(|r| mazimi_core::regions_display(r.iter().map(String::as_str)));
                let words = match regions {
                    Some(regions) => {
                        let values = regions.split(" · ").map(str::to_owned).collect();
                        let text = regions.replace(" · ", "·");
                        Words::asks(wording::Condition::any_of(text, values))
                    }
                    None => Words::note("대상 지역을 공고에서 확인해 주세요"),
                };
                ("지역", words.mine(mine("region_code")))
            }
            CheckKind::District => {
                let words = match districts() {
                    Some(districts) => Words::asks(districts),
                    None => Words::note(DISTRICT_IN_NOTICE),
                };
                let mine = mine("city_code").or_else(|| mine("region_code"));
                ("시·군·구", words.mine(mine))
            }
            CheckKind::School => (
                "학교",
                Words::asks(
                    program
                        .provider_name
                        .clone()
                        .unwrap_or_else(|| "공고를 낸 학교".into()),
                )
                .mine(profile.and_then(|p| p.school_name.clone())),
            ),
            CheckKind::Enrollment => (
                "학적",
                Words::asks(wording::asked(
                    &rule_engine::RuleNode::Condition {
                        field: "enrollment_status".into(),
                        op: rule_engine::RuleOp::In,
                        value: structural::enrollment_statuses(program)
                            .cloned()
                            .unwrap_or_default()
                            .into(),
                        weight: 1.0,
                        severity: Default::default(),
                        cohort_year: None,
                        exclusion: false,
                        only_answered: false,
                        lifts_from: None,
                    },
                    None,
                ))
                .mine(mine("enrollment_status")),
            ),
            CheckKind::Audience => unreachable!("structural_checks has no audience check"),
        };
        words.enter.extend(
            check
                .missing_field
                .and_then(|field| wording::enter(field, None)),
        );
        // Listed through an exception the notice states: the list's wording.
        if let Some(target) = check.exception_target() {
            words.notes.insert(
                0,
                condition_review::overrides::exception_label(target).into(),
            );
        }
        let kind = match check.kind {
            CheckKind::Age => Kind::Age,
            CheckKind::Region => Kind::Region,
            CheckKind::District => Kind::District,
            CheckKind::School => Kind::School,
            CheckKind::Enrollment => Kind::Enrollment,
            CheckKind::Audience => Kind::Audience,
        };
        add(
            &mut checks,
            Check {
                cites,
                ..Check::new(kind, label, status, words)
            },
        );
    }
    // Who the row is reserved for: the list's membership check, read from
    // the same text and stored tier (`audience::membership`), so the card
    // never passes a row the list caps at unknown.
    let audience_profile = crate::services::recommendations::saved_audience_profile(
        profile,
        mazimi_core::seoul_date(chrono::Utc::now()),
    );
    let membership =
        crate::services::recommendations::program_membership(program, tier, &audience_profile);
    let audience = mazimi_core::youth_fit::program_audience(program);
    // Everything that decides the check, each with the groups it means: the
    // text's groups, what must be held, and the classifier's own group.
    let mut reserved: Vec<(String, Vec<Group>)> = Vec::new();
    let outside_service = audience.outside_service(&audience_profile);
    if outside_service {
        reserved.push((wording::service(&audience.service), Vec::new()));
    } else {
        // Each list is one condition: any of its groups, and both must admit.
        for groups in [&audience.groups, &audience.open_groups] {
            if !groups.is_empty() {
                let mut names: Vec<_> = groups.iter().map(|g| wording::group(*g)).collect();
                names.dedup();
                reserved.push((names.join(", "), groups.clone()));
            }
        }
        if let Some(holder) = &audience.holder {
            let held = rule_engine::field_label(holder.field.name());
            reserved.push((format!("{held} 조건"), Vec::new()));
        }
        if let Some((tier, group)) = tier.and_then(|t| Some((t, audience::tier_group(t)?))) {
            // Beside groups the text names, only for another group and where
            // they alone would not give this answer.
            let of_text = audience::membership(&audience, None, &audience_profile);
            let first = |m: &audience::Membership| m.checks().first().map(|c| c.status);
            let mut lists = audience.groups.iter().chain(&audience.open_groups);
            let explained = lists.clone().next().is_some() && first(&of_text) == first(&membership)
                || lists.any(|g| *g == group);
            let label = tier.verdict.label().filter(|_| !explained);
            reserved.extend(label.map(|label| (label.to_owned(), vec![group])));
        }
    }
    for check in membership.checks() {
        if let Some(field) = check.missing_field {
            missing.insert(field.to_owned());
        }
        let mut words = Words::default();
        for (text, groups) in &reserved {
            let mut one = Words::asks(text.as_str());
            if let Some(p) = profile.filter(|_| check.status != RuleVerdict::Unknown) {
                for group in groups {
                    one = one.mine(wording::group_answer(*group, p));
                }
                if outside_service {
                    one = one.mine(wording::service_answer(p));
                }
            }
            words.merge(one);
        }
        match check.missing_field.map(|f| wording::enter(f, profile)) {
            Some(Some(enter)) => words.enter.push(enter),
            _ => words.notice = true,
        }
        add(
            &mut checks,
            Check::new(Kind::Audience, "지원 대상", check.status, words),
        );
    }
    // Overrides the profile is listed through (the code rule hides it): the
    // card names the exception with the list's wording.
    let columns = condition_review::overrides::CodeColumns::of(
        program,
        rule.and_then(|r| r.hard_filter_json.as_ref()),
    );
    let admitted = condition_review::overrides::admitting(
        program,
        program_university_id,
        &facts,
        &optional,
        overrides,
        &columns,
        mazimi_core::seoul_date(chrono::Utc::now()),
    );
    for o in overrides {
        let note = condition_review::CHECK_KINDS
            .iter()
            .find(|(k, _)| *k == o.check_kind)
            .map_or("추가 자격 조건 확인이 필요해요", |(_, label)| label);
        // The plain age check above stands; only a condition of another
        // kind is left of the override.
        if o.idle(&code_checks) {
            if o.leaves_check(&code_checks) {
                add(
                    &mut checks,
                    Check::new(
                        Kind::Notice,
                        "공고 조건",
                        RuleVerdict::Unknown,
                        Words::note(note),
                    ),
                );
            }
            continue;
        }
        let mut words = Words::default();
        let status = match &o.replacement {
            Some(replacement) => {
                let evaluation = condition_review::overrides::evaluate_replacement(
                    &optional,
                    replacement,
                    &basis,
                );
                if evaluation.verdict == RuleVerdict::Unknown {
                    missing.extend(
                        rule_engine::fields_to_ask(&evaluation.unknown_rules).map(str::to_owned),
                    );
                }
                if let Ok(node) = serde_json::from_value(replacement.clone()) {
                    words = part_words(profile, &node, &evaluation, &basis);
                }
                match evaluation.verdict {
                    RuleVerdict::Fail => RuleVerdict::Fail,
                    _ => RuleVerdict::Unknown,
                }
            }
            None => RuleVerdict::Unknown,
        };
        let (kind, label, cites) = override_card(o);
        let card_kind = match kind {
            Some(CheckKind::Age) => Kind::Age,
            Some(CheckKind::Region) => Kind::Region,
            Some(CheckKind::District) => Kind::District,
            Some(CheckKind::Enrollment) => Kind::Enrollment,
            Some(CheckKind::Audience) => Kind::Audience,
            Some(CheckKind::School) | None => Kind::Notice,
        };
        let exception = (status != RuleVerdict::Fail
            && admitted.iter().any(|a| std::ptr::eq(*a, *o)))
        .then(|| condition_review::overrides::exception_label(&o.target));
        if let Some(kind) = kind {
            overridden.push((kind, status, exception));
        }
        words
            .notes
            .extend(exception.into_iter().chain([note]).map(str::to_owned));
        // The note names the check.
        words.notice = false;
        add(
            &mut checks,
            Check {
                cites,
                ..Check::new(card_kind, label, status, words)
            },
        );
    }
    // Compiled source conditions an override replaced are not compared.
    let code_targets: Vec<&CodeOverride> = overrides
        .iter()
        .copied()
        .filter(|o| o.structural_kind().is_none())
        .collect();
    let stripped_hard = rule.and_then(|r| {
        if code_targets.is_empty() {
            r.hard_filter_json.clone()
        } else {
            condition_review::overrides::strip_targets(r.hard_filter_json.as_ref(), &code_targets)
        }
    });
    let hard = stripped_hard.as_ref();
    let parsed = hard.and_then(|v| rule_engine::parse_rule_json(v).ok());
    let mut income_in_rule = None;
    if let Some(node) = parsed {
        let result = rule_engine::evaluate(&optional, &node, &basis);
        // A failed leaf in an OR group is not a failed mandatory condition.
        // Only the full tree verdict is used, and missing optional alternatives
        // do not prompt unnecessary questions once the tree already passes.
        if result.verdict == RuleVerdict::Unknown {
            missing.extend(rule_engine::fields_to_ask(&result.unknown_rules).map(str::to_owned));
        }
        income_in_rule = income_leaves(&optional, &node, &basis, true);
        // One row per required part. A failed leaf of an OR group is not a
        // failed condition: the group is one row with its own verdict.
        let mut nothing_met = true;
        for part in required_parts(&node) {
            let result = rule_engine::evaluate(&optional, part, &basis);
            if result.met_nothing() {
                continue;
            }
            nothing_met = false;
            let label = wording::label(part);
            let kind = match label {
                "지원 대상" => Kind::Audience,
                _ => Kind::HardRule,
            };
            add(
                &mut checks,
                Check {
                    fields: match part {
                        RuleNode::Condition { field, .. } => vec![field.clone()],
                        _ => Vec::new(),
                    },
                    ..Check::new(
                        kind,
                        label,
                        result.verdict,
                        part_words(profile, part, &result, &basis),
                    )
                },
            );
        }
        // A list and a rule part that name the same groups are one condition,
        // in the rule's more exact words. Where one names a group the other
        // lacks both stay: either may be incomplete.
        let parts = required_parts(&node);
        for (text, groups) in reserved.iter().filter(|(_, groups)| !groups.is_empty()) {
            for part in &parts {
                let codes = wording::target_codes(part);
                let names = |g: &Group, code: &String| wording::kinds(*g).contains(&code.as_str());
                if codes.len() >= wording::leaves(part).len()
                    && codes
                        .iter()
                        .all(|code| groups.iter().any(|g| names(g, code)))
                    && groups
                        .iter()
                        .all(|g| codes.iter().any(|code| names(g, code)))
                {
                    for row in checks.iter_mut().filter(|c| c.kind == Kind::Audience) {
                        row.words.say_once(text, &wording::condition(part));
                    }
                }
            }
        }
        // A rule that only leaves others out compared nothing of the notice.
        if nothing_met {
            add(&mut checks, stated_row(Kind::HardRule, program));
        } else if program_content::states_conditions(program) {
            add(&mut checks, stated_row(Kind::Stated, program));
        }
    } else {
        add(&mut checks, stated_row(Kind::HardRule, program));
    }
    // A coded income condition is named and never decided, as on the
    // recommendation card ([`mazimi_core::income`]).
    let band = profile.and_then(|p| p.income_median_band.as_deref());
    if let Some(income) = mazimi_core::income::check(
        program,
        band,
        profile.and_then(|p| p.is_low_income_household),
    ) {
        let status = income.verdict;
        let bound = mazimi_core::income::decision_bound(program);
        let mut words = match (bound, mazimi_core::income::condition(program)) {
            (Some(bound), _) => Words::asks(format!("기준 중위소득 {bound}% 이하")),
            (None, Some(IncomeCondition::AnnualIncome { min, max })) => {
                Words::asks(wording::annual_income(min, max))
            }
            _ => Words::asks("소득 기준 있음"),
        };
        if bound.is_some() {
            words = words.mine(profile.and_then(wording::median_band));
        }
        if income.status_unconfirmed {
            words
                .notes
                .push("수급자·차상위 같은 자격을 공고에서 확인해 주세요".into());
        } else if bound.is_some()
            && band.is_none_or(|b| b == mazimi_core::rule_engine::INCOME_MEDIAN_UNKNOWN)
        {
            words
                .enter
                .extend(wording::enter("income_median_pct", profile));
        } else {
            words.notice = true;
        }
        add(&mut checks, Check::new(Kind::Income, "소득", status, words));
    }
    if program.program_type == "corporate_benefit" {
        let words = Words::note("회원 인증·결제수단 같은 이용 조건을 확인해 주세요");
        add(
            &mut checks,
            Check::new(
                Kind::CorporateTerms,
                "기업 이용 조건",
                RuleVerdict::Unknown,
                words,
            ),
        );
    }
    let mut assessment = Assessment {
        status: RuleVerdict::Unknown,
        summary: summary(RuleVerdict::Unknown),
        checks,
        missing_fields: {
            let mut fields: Vec<_> = missing.into_iter().collect();
            fields.sort_by(|a, b| missing_rank(a).cmp(&missing_rank(b)));
            fields.truncate(2);
            fields
        },
        profile_version: profile.map(|p| p.profile_version),
        overridden,
        income_in_rule,
        listed: None,
    };
    assessment.settle();
    assessment
}

/// The failed check a hidden row's reason adds to the card, `None` when the card
/// already states it or the row's data could not be read. A target-group
/// hide never comes here ([`Assessment::apply_list_decision`]).
fn hidden_check(reason: ExclusionReason) -> Option<(Kind, &'static str, &'static str)> {
    Some(match reason {
        ExclusionReason::HardRule => (
            Kind::Notice,
            "공고 조건",
            "내 정보와 다른 조건이 있어요. 공고에서 확인해 주세요",
        ),
        ExclusionReason::NotIndividual => (
            Kind::ApplicantClass,
            "신청 주체",
            "개인은 직접 신청할 수 없는 사업이에요",
        ),
        ExclusionReason::NotOpen => (Kind::Window, "신청 기간", "지금은 신청 기간이 아니에요"),
        ExclusionReason::TargetGroup
        | ExclusionReason::Age
        | ExclusionReason::Region
        | ExclusionReason::School
        | ExclusionReason::Enrollment
        | ExclusionReason::Income
        | ExclusionReason::RuleUnavailable
        | ExclusionReason::ScopeUnconfirmed
        | ExclusionReason::OutsideYouthScope => return None,
    })
}

/// Rule fields that state an income condition.
const INCOME_FIELDS: &[&str] = &[
    "income_bracket",
    "kosaf_support_bracket",
    "income_median_pct",
    "is_low_income_household",
];

/// Fail outranks unknown, unknown outranks pass.
fn worse(a: RuleVerdict, b: RuleVerdict) -> RuleVerdict {
    match (a, b) {
        (RuleVerdict::Fail, _) | (_, RuleVerdict::Fail) => RuleVerdict::Fail,
        (RuleVerdict::Unknown, _) | (_, RuleVerdict::Unknown) => RuleVerdict::Unknown,
        _ => RuleVerdict::Pass,
    }
}

/// The income leaves of `node`, each read alone: `fail` when a leaf every
/// path requires (no `any` above it) fails, `pass` when every income leaf
/// passes, else `unknown`; `None` without income leaves. An `any`
/// alternative that fails says nothing about the whole condition.
fn income_leaves(
    profile: &impl EligibilityProfile,
    node: &RuleNode,
    basis: &rule_engine::AgeBasis,
    required: bool,
) -> Option<RuleVerdict> {
    match node {
        RuleNode::Condition { field, .. } => INCOME_FIELDS.contains(&field.as_str()).then(|| {
            match rule_engine::evaluate(profile, node, basis).verdict {
                RuleVerdict::Fail if !required => RuleVerdict::Unknown,
                verdict => verdict,
            }
        }),
        RuleNode::All { all } => all
            .iter()
            .filter_map(|n| income_leaves(profile, n, basis, required))
            .reduce(worse),
        RuleNode::Any { any } => any
            .iter()
            .filter_map(|n| income_leaves(profile, n, basis, false))
            .reduce(worse),
    }
}

fn summary(status: RuleVerdict) -> &'static str {
    match status {
        RuleVerdict::Pass => {
            "등록된 조건 중 확인한 항목은 저장한 정보와 맞아요. 최종 자격은 기관 확인이 필요해요."
        }
        RuleVerdict::Fail => "현재 저장된 정보와 맞지 않는 조건이 있어요. 신청 전에 확인해 주세요.",
        RuleVerdict::Unknown => "아직 확인할 조건이 있어요.",
    }
}

/// The parts of a rule that must all pass.
fn required_parts(node: &RuleNode) -> Vec<&RuleNode> {
    match node {
        RuleNode::All { all } => all.iter().flat_map(required_parts).collect(),
        part => vec![part],
    }
}

/// The words of one rule part: what it asks, the answers that decided it and
/// what would settle it. Of an OR group that passed, only the ways that did.
fn part_words(
    profile: Option<&UserProfile>,
    part: &RuleNode,
    result: &rule_engine::RuleEvalResult,
    basis: &rule_engine::AgeBasis,
) -> Words {
    let group = matches!(part, RuleNode::Any { .. });
    let mut words = Words::asks(wording::asked(part, profile));
    for (field, leaf) in wording::leaves(part) {
        let shown = !group
            || match result.verdict {
                RuleVerdict::Fail => true,
                RuleVerdict::Unknown => false,
                RuleVerdict::Pass => {
                    rule_engine::evaluate(&OptionalProfile(profile), leaf, basis).verdict
                        == RuleVerdict::Pass
                }
            };
        let answer = profile.filter(|_| shown);
        words = words.mine(answer.and_then(|p| wording::mine(field, p, basis)));
    }
    for open in &result.unknown_rules {
        match wording::enter(&open.field, profile).filter(|_| open.actual.is_none()) {
            Some(enter) if !words.enter.contains(&enter) => words.enter.push(enter),
            Some(_) => {}
            None => words.notice = true,
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::recommendations::evaluate;
    use mazimi_core::models::ProfileInput;
    use serde_json::json;

    fn school(id: &str) -> School {
        School {
            id: id.into(),
            name: id.into(),
            region: Some("busan".into()),
        }
    }

    fn program(
        program_type: &str,
        regions: Option<Vec<&str>>,
        enrollment: Option<Vec<&str>>,
        ages: (Option<i32>, Option<i32>),
    ) -> Program {
        let now = chrono::Utc::now();
        // A regional fixture is collected as the whole sido.
        let districts = regions.as_ref().map(|_| Vec::<String>::new());
        serde_json::from_value(json!({
            "region_districts": districts,
            "id": uuid::Uuid::new_v4(), "program_type": program_type, "source_type": "manual",
            "source_id": null, "title": "property", "summary": null, "provider_name": null,
            "official_url": null, "program_status": "active", "application_start_at": null,
            "application_end_at": null, "benefit_amount_monthly": null,
            "benefit_amount_semester": null, "benefit_amount_once": null, "region_scope": null,
            "school_scope": null, "tags": null, "raw_payload": null,
            "normalized_payload": enrollment.map(|e| json!({"enrollment_statuses": e})),
            "min_age": ages.0, "max_age": ages.1, "regions": regions, "deadline_at": null,
            "benefit_valid_until": null, "is_active": true, "last_synced_at": null,
            "created_at": now, "updated_at": now, "company_name": null,
            "company_logo_url": null, "benefit_category": null, "provider_kind": null,
            "application_steps": null, "application_method": null,
            "submission_documents": null, "screening_method": null
        }))
        .unwrap()
    }

    fn input(
        birth_year: i32,
        region: &str,
        enrollment: Option<&str>,
        income: Option<i32>,
    ) -> ProfileInput {
        serde_json::from_value(json!({
            "birth_year": birth_year, "region_code": region,
            "enrollment_status": enrollment, "income_bracket": income
        }))
        .unwrap()
    }

    fn saved(input: &ProfileInput) -> UserProfile {
        serde_json::from_value(json!({
            "user_id": uuid::Uuid::nil(), "birth_year": input.birth_year,
            "region_code": input.region_code, "city_code": null, "school_name": null,
            "school_year": null, "enrollment_status": input.enrollment_status,
            "employment_status": null, "major_group": null,
            "income_bracket": input.income_bracket, "kosaf_support_bracket": null,
            "housing_type": null, "household_size": null,
            "has_disability": input.has_disability,
            "is_multicultural_family": input.is_multicultural_family,
            "is_low_income_household": input.is_low_income_household,
            "veteran_family": input.veteran_family, "preferred_categories": [], "school_type": null,
            "age_band": null, "profile_version": 1, "updated_at": chrono::Utc::now(),
            "nickname": null, "profile_image_url": null
        }))
        .unwrap()
    }

    fn rule(hard: Option<Value>) -> Option<EligibilityRule> {
        hard.map(|hard| {
            serde_json::from_value(json!({
                "id": uuid::Uuid::new_v4(), "program_id": uuid::Uuid::nil(),
                "rule_json": hard, "hard_filter_json": hard, "version": 1,
                "created_at": chrono::Utc::now(), "updated_at": chrono::Utc::now()
            }))
            .unwrap()
        })
    }

    /// A reviewed `organisation`/`business` row (hidden from the list as
    /// not_individual) is never "일치해요"; a listed `indirect` row is never
    /// `fail` and keeps the list's `pass` (H2, review M2).
    #[test]
    fn applicant_review_matches_the_list() {
        let p = program("policy", Some(vec!["busan"]), None, (None, None));
        let i = input(2000, "busan", None, None);
        let profile = saved(&i);
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let assessed = || assess(&p, None, Some(&profile), None, hard.as_ref());
        assert_eq!(assessed().status, RuleVerdict::Pass);

        let mut hidden = assessed();
        hidden.apply_applicant_review(ReviewEffect::Hide);
        assert_eq!(hidden.status, RuleVerdict::Fail);
        assert_eq!(hidden.summary, summary(RuleVerdict::Fail));
        assert!(hidden.checks.iter().any(|c| c.label == "신청 주체"));

        // Review M2: the list keeps a demoted row's `pass`; so does the card,
        // which still carries the "신청 주체" note.
        let mut demoted = assessed();
        demoted.apply_applicant_review(ReviewEffect::Demote);
        assert_eq!(demoted.status, RuleVerdict::Pass);
        assert_eq!(demoted.summary, summary(RuleVerdict::Pass));
        let note = demoted.checks.iter().find(|c| c.label == "신청 주체");
        assert_eq!(note.map(|c| c.status), Some(RuleVerdict::Unknown));

        let mut unchanged = assessed();
        unchanged.apply_applicant_review(ReviewEffect::None);
        assert_eq!(unchanged.status, RuleVerdict::Pass);
        assert_eq!(unchanged.checks.len(), assessed().checks.len());

        // A demotion never softens an existing failure.
        let mut failing = assess(
            &p,
            None,
            Some(&saved(&input(2000, "seoul", None, None))),
            None,
            hard.as_ref(),
        );
        assert_eq!(failing.status, RuleVerdict::Fail);
        failing.apply_applicant_review(ReviewEffect::Demote);
        assert_eq!(failing.status, RuleVerdict::Fail);
    }

    /// Verifier gap 2 (audit H1 at the entry points): a hard `age lte 34`
    /// leaf counts on the notice window on the list and on the card. A
    /// birthday inside the window is unknown on both; one outside passes.
    #[test]
    fn rule_leaves_count_age_on_the_notice_window() {
        use chrono::{Datelike, Duration};
        let now = chrono::Utc::now();
        let today = mazimi_core::seoul_date(now);
        let mut p = program("policy", Some(vec!["busan"]), None, (None, None));
        p.application_start_at = Some(now - Duration::days(10));
        p.application_end_at = Some(now + Duration::days(20));
        let hard = rule(Some(json!({"all": [
            {"field": "region_code", "op": "eq", "value": "busan"},
            {"field": "age", "op": "lte", "value": 34}
        ]})));
        let born = |days_ahead: i64| {
            let birthday = today + Duration::days(days_ahead);
            birthday
                .with_year(birthday.year() - 35)
                .unwrap_or(birthday - Duration::days(1))
        };
        for (days, list, card) in [
            (5, "unknown", RuleVerdict::Unknown),
            (60, "pass", RuleVerdict::Pass),
        ] {
            let birth = born(days);
            let mut i = input(birth.year(), "busan", None, None);
            i.birth_date = Some(birth);
            let mut profile = saved(&i);
            profile.birth_date = Some(birth);
            let listed = evaluate(&p, None, &i, None, hard.as_ref()).unwrap().1;
            assert_eq!(listed.eligibility_status, list, "{birth}");
            let assessed = assess(&p, None, Some(&profile), None, hard.as_ref());
            assert_eq!(assessed.status, card, "{birth}");
        }
    }

    /// Review R-H3: the card takes the list's membership check. A row
    /// reserved for 장애인 with a passing rule is unknown on the card for a
    /// user who never answered the flag, with the question and a "지원 대상"
    /// check; the list says the same. A known member passes.
    #[test]
    fn the_card_caps_a_reserved_row_as_the_list_does() {
        let mut p = program("policy", Some(vec!["busan"]), None, (None, None));
        p.title = "장애인 보조기기 지원".into();
        p.source_type = "gov_benefits".into();
        p.raw_payload = Some(json!({"지원대상": "○ 등록 장애인", "사용자구분": "개인"}));
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let i = input(2000, "busan", None, None);
        let profile = saved(&i);
        let card = assess(&p, None, Some(&profile), None, hard.as_ref());
        assert_eq!(card.status, RuleVerdict::Unknown);
        let check = card.checks.iter().find(|c| c.label == "지원 대상").unwrap();
        assert_eq!(check.status, RuleVerdict::Unknown);
        assert!(
            card.missing_fields.contains(&"has_disability".to_owned()),
            "{:?}",
            card.missing_fields
        );
        let listed = evaluate(&p, None, &i, None, hard.as_ref()).unwrap().1;
        assert_eq!(listed.eligibility_status, "unknown");
        let mut member = profile.clone();
        member.has_disability = Some(true);
        assert_eq!(
            assess(&p, None, Some(&member), None, hard.as_ref()).status,
            RuleVerdict::Pass
        );
        // The stored tier alone reserves it too.
        let mut plain = p.clone();
        plain.title = "보조기기 지원".into();
        plain.raw_payload = None;
        let tiered = assess_with_overrides(
            &plain,
            None,
            Some(&profile),
            None,
            hard.as_ref(),
            &[],
            Some(mazimi_core::youth_fit::Tier {
                verdict: mazimi_core::youth_fit::Verdict::DisabilityOnly,
                target: Some(mazimi_core::youth_fit::Target::Disability),
            }),
        );
        assert_eq!(tiered.status, RuleVerdict::Unknown);
    }

    /// F6.1: the card names a coded income condition and never passes on
    /// it, as the list does.
    #[test]
    fn a_coded_income_condition_is_an_unknown_card() {
        let mut p = program("policy", Some(vec!["busan"]), None, (None, None));
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let i = input(2000, "busan", None, None);
        let profile = saved(&i);
        assert_eq!(
            assess(&p, None, Some(&profile), None, hard.as_ref()).status,
            RuleVerdict::Pass
        );
        p.normalized_payload = Some(json!({"income_median_bands": ["0-50"]}));
        // Audit M1: the coded bound decides only when the notice states it.
        p.raw_payload = Some(json!({"지원대상": "기준 중위소득 50% 이하 청년"}));
        // No band answer: unknown, on the card and in the list.
        let assessed = assess(&p, None, Some(&profile), None, hard.as_ref());
        assert_eq!(assessed.status, RuleVerdict::Unknown);
        let card = assessed.checks.iter().find(|c| c.label == "소득").unwrap();
        assert_eq!(card.status, RuleVerdict::Unknown);
        let listed = evaluate(&p, None, &i, None, hard.as_ref()).unwrap().1;
        assert_eq!(listed.eligibility_status, "unknown");
        // A band within the bound passes on both; one above it fails on
        // the card and is not listed.
        for (band, status) in [("le50", RuleVerdict::Pass), ("le60", RuleVerdict::Fail)] {
            let mut answered = i.clone();
            answered.income_median_band = Some(band.into());
            let mut saved_answer = saved(&answered);
            saved_answer.income_median_band = Some(band.into());
            let assessed = assess(&p, None, Some(&saved_answer), None, hard.as_ref());
            let card = assessed.checks.iter().find(|c| c.label == "소득").unwrap();
            assert_eq!(card.status, status, "{band}");
            assert_eq!(assessed.status, status, "{band}");
            let listed = evaluate(&p, None, &answered, None, hard.as_ref());
            match status {
                RuleVerdict::Pass => assert_eq!(listed.unwrap().1.eligibility_status, "pass"),
                _ => assert_eq!(
                    listed.err(),
                    Some(mazimi_core::models::ExclusionReason::Income)
                ),
            }
        }
        // A bound the text does not state is a named check, never a hide.
        p.raw_payload = Some(json!({"지원대상": "관내 거주 청년 누구나"}));
        let mut above = i.clone();
        above.income_median_band = Some("le60".into());
        let listed = evaluate(&p, None, &above, None, hard.as_ref()).unwrap().1;
        assert_eq!(listed.eligibility_status, "unknown");
    }

    /// Code overrides of a current review the property feeds: none; widen
    /// age, region and job and drop enrollment; drop age and widen job; widen
    /// age for service.
    fn override_sets() -> [Option<Value>; 4] {
        let other = |o: Value| {
            let mut o = o;
            o["check_kind"] = json!("other");
            o["evidence"] = json!("x");
            o
        };
        [
            None,
            Some(json!([
                other(json!({"target": "S-age", "action": "widen",
                    "replacement": {"field": "age", "op": "between", "value": [15, 40]}})),
                other(json!({"target": "S-region", "action": "widen",
                    "replacement": {"field": "region_code", "op": "in", "value": ["busan", "seoul"]}})),
                other(json!({"target": "S-enrollment", "action": "drop"})),
                other(json!({"target": "C-job", "action": "drop"})),
            ])),
            Some(json!([
                other(json!({"target": "S-age", "action": "drop"})),
                other(json!({"target": "C-job", "action": "widen",
                    "replacement": {"field": "employment_status", "op": "in",
                                    "value": ["preparing", "student", "unemployed", "employed"]}})),
            ])),
            // 03163bd8: service raises the upper age alone.
            Some(
                json!([{"target": "S-age", "action": "widen", "evidence": "x",
                "check_kind": "military_service",
                "replacement": {"field": "age", "op": "between", "value": [0, 40]}}]),
            ),
        ]
    }

    /// H2 property: whatever the recommendation list shows, the assistant
    /// never explains as `fail`; a listed `pass` is explained as `pass`.
    /// Re-review M: the same holds for rows a current review's code
    /// overrides widen (the card reads the row as the list does).
    #[test]
    fn listed_programmes_are_never_explained_as_fail() {
        use crate::services::condition_reviews::ReviewFacts;
        use crate::services::recommendations::{evaluate_ranked, Relevance, ReviewContext};
        use mazimi_core::condition_review::{overrides, ServeReview};
        let year = rule_engine::age_candidates(2000)[1] + 2000;
        let now = chrono::Utc::now();
        let job = json!({"field": "employment_status", "op": "in",
                         "value": ["preparing", "student", "unemployed"], "origin": "source_codes"});
        let mut listed = 0;
        let mut passes = 0;
        let mut overridden_listed = 0;
        for program_type in [
            "scholarship",
            "policy",
            "campus_benefit",
            "corporate_benefit",
        ] {
            for regions in [
                None,
                Some(vec![]),
                Some(vec!["busan"]),
                Some(vec!["seoul"]),
                Some(vec!["unknown"]),
            ] {
                for enrollment in [
                    None,
                    Some(vec!["enrolled"]),
                    Some(vec!["on_leave", "graduated"]),
                ] {
                    for ages in [(None, None), (Some(19), Some(34)), (None, Some(24))] {
                        for univ in [None, Some("pusan"), Some("snu")] {
                            for hard in [
                                None,
                                Some(json!({"field":"income_bracket","op":"lte","value":5})),
                                Some(json!({"all": [job.clone()]})),
                            ] {
                                let p = program(
                                    program_type,
                                    regions.clone(),
                                    enrollment.clone(),
                                    ages,
                                );
                                let r = rule(hard.clone());
                                for set in override_sets() {
                                    let facts = set.as_ref().map(|list| ReviewFacts {
                                        review: Some(
                                            ServeReview::from_columns(
                                                "incomplete",
                                                None,
                                                &json!({"kind": "unknown"}),
                                                vec!["other".into()],
                                                None,
                                                true,
                                            )
                                            .with_code_overrides(Some(list)),
                                        ),
                                        applicant: None,
                                    });
                                    let applied: Vec<&CodeOverride> = facts
                                        .as_ref()
                                        .and_then(|f| f.review.as_ref())
                                        .map(|review| {
                                            overrides::applicable(
                                                &review.code_overrides,
                                                &overrides::CodeColumns::of(
                                                    &p,
                                                    r.as_ref()
                                                        .and_then(|r| r.hard_filter_json.as_ref()),
                                                ),
                                            )
                                        })
                                        .unwrap_or_default();
                                    for birth in [year - 20, year - 25, year - 35] {
                                        for status in [None, Some("enrolled"), Some("on_leave")] {
                                            for income in [None, Some(3), Some(9)] {
                                                for school in [None, Some("pusan"), Some("snu")]
                                                    .map(|id| id.map(school))
                                                {
                                                    let school = school.as_ref();
                                                    // Overrides never touch the school check:
                                                    // one school pair is enough for them.
                                                    if set.is_some()
                                                        && (univ == Some("snu")
                                                            || school
                                                                .is_some_and(|s| s.id == "snu"))
                                                    {
                                                        continue;
                                                    }
                                                    let mut i =
                                                        input(birth, "busan", status, income);
                                                    // Income 9 also answers employment, so the
                                                    // job rule and its overrides are decided.
                                                    if income == Some(9) {
                                                        i.employment_status =
                                                            Some("employed".into());
                                                    }
                                                    let mut profile = saved(&i);
                                                    profile.employment_status =
                                                        i.employment_status.clone();
                                                    let Ok((_, item)) = evaluate_ranked(
                                                        &p,
                                                        univ,
                                                        &i,
                                                        school,
                                                        r.as_ref(), &crate::services::recommendations::unreserved(),
                                                        Relevance::default(),
                                                        ReviewContext {
                                                            facts: facts.as_ref(),
                                                            now,
                                                            section_enabled: false,
                                                        }) else {
                                                        continue;
                                                    };
                                                    listed += 1;
                                                    if !applied.is_empty() {
                                                        overridden_listed += 1;
                                                    }
                                                    let assessed = || {
                                                        let mut a = assess_with_overrides(
                                                            &p,
                                                            univ,
                                                            Some(&profile),
                                                            school,
                                                            r.as_ref(),
                                                            &applied,
                                                            None,
                                                        );
                                                        use crate::services::recommendations::Listing;
                                                        a.apply_list_decision(Some(
                                                            if item.eligibility_status == "pass" {
                                                                Listing::Pass { verified: false }
                                                            } else {
                                                                Listing::Open {
                                                                    audience_open: false,
                                                                }
                                                            },
                                                        ));
                                                        a
                                                    };
                                                    let a = assessed();
                                                    // A reviewed `indirect` row stays listed
                                                    // with its status (review M2).
                                                    let mut demoted = assessed();
                                                    demoted.apply_applicant_review(
                                                        ReviewEffect::Demote,
                                                    );
                                                    for a in [&a, &demoted] {
                                                        assert_ne!(a.status, RuleVerdict::Fail, "{program_type} {regions:?} {enrollment:?} {ages:?} {univ:?} {hard:?} {set:?} {birth} {status:?} {income:?} {school:?}");
                                                        if item.eligibility_status == "pass" {
                                                            assert_eq!(a.status, RuleVerdict::Pass, "{program_type} {regions:?} {enrollment:?} {status:?} {school:?} {set:?}");
                                                        } else {
                                                            // The other direction: a row the list does not pass never passes on the card.
                                                            assert_ne!(a.status, RuleVerdict::Pass, "{program_type} {regions:?} {enrollment:?} {status:?} {school:?} {set:?}");
                                                        }
                                                    }
                                                    if item.eligibility_status == "pass" {
                                                        passes += 1;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(
            listed > 1000 && passes > 50 && overridden_listed > 1000,
            "{listed} listed, {passes} pass, {overridden_listed} overridden"
        );
    }

    /// Pre-merge (mutation b): a card whose own checks all pass is `pass`
    /// only when the list passes the row. An open listing (a disagreement
    /// between the two evaluators, or an open audience) keeps it `unknown`.
    #[test]
    fn an_open_listing_never_passes_the_card() {
        use crate::services::recommendations::Listing;
        let p = program("policy", Some(vec!["busan"]), None, (None, None));
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let profile = saved(&input(2000, "busan", None, None));
        let card =
            || assess_with_overrides(&p, None, Some(&profile), None, hard.as_ref(), &[], None);
        let own = card();
        assert!(
            own.checks.iter().all(|c| c.status == RuleVerdict::Pass),
            "every check of the card passes on its own"
        );
        let mut passed = card();
        passed.apply_list_decision(Some(Listing::Pass { verified: false }));
        assert_eq!(passed.status, RuleVerdict::Pass);
        for listing in [
            Listing::Open {
                audience_open: false,
            },
            Listing::Open {
                audience_open: true,
            },
        ] {
            let mut a = card();
            a.apply_list_decision(Some(listing));
            assert_eq!(a.status, RuleVerdict::Unknown, "{listing:?}");
            assert_eq!(a.summary, summary(RuleVerdict::Unknown), "{listing:?}");
        }
        let mut undecided = card();
        undecided.apply_list_decision(None);
        assert_eq!(undecided.status, RuleVerdict::Unknown);
    }

    /// 9f24ddb3 leaves students out and codes no other job: being employed is
    /// no condition met, so card and list say what they say without the rule.
    #[test]
    fn being_none_of_those_left_out_ticks_nothing_and_passes_nothing() {
        use crate::services::recommendations::Listing;
        let p = program("policy", None, None, (None, None));
        let left_out = json!({"op": "ne", "field": "employment_status", "value": "student",
            "origin": "source_codes", "weight": 0, "severity": "label", "exclusion": true});
        let region = json!({"field": "region_code", "op": "eq", "value": "busan"});
        let alone = rule(Some(json!({"all": [left_out.clone()]})));
        let beside = rule(Some(json!({"all": [region, left_out]})));
        for (job, asked) in [
            (Some("employed"), false),
            (Some("student"), true),
            (None, true),
        ] {
            let mut i = input(2000, "busan", None, None);
            i.employment_status = job.map(str::to_owned);
            let mut profile = saved(&i);
            profile.employment_status = job.map(str::to_owned);
            let assessed = |rule: Option<&EligibilityRule>| {
                let mut card = assess(&p, None, Some(&profile), None, rule);
                let item = evaluate(&p, None, &i, None, rule).expect("listed").1;
                let pass = item.eligibility_status == "pass";
                if pass {
                    card.apply_list_decision(Some(Listing::Pass { verified: false }));
                }
                let reasons = item.reasons.join(" ");
                assert!(
                    !reasons.contains("취업 상태 조건 맞음"),
                    "{job:?}: {reasons}"
                );
                let job_rows: Vec<RuleVerdict> = card
                    .checks
                    .iter()
                    .filter(|c| c.fields.iter().any(|field| field == "employment_status"))
                    .map(|c| c.status)
                    .collect();
                let rows = if asked && rule.is_some() {
                    vec![RuleVerdict::Unknown]
                } else {
                    vec![]
                };
                assert_eq!(job_rows, rows, "{job:?}");
                (card.status, card.checks.len(), pass)
            };
            let (status, rows, pass) = assessed(alone.as_ref());
            assert_eq!((status, pass), (RuleVerdict::Unknown, false), "{job:?}");
            if !asked {
                assert_eq!((status, rows, pass), assessed(None), "{job:?}");
            }
            let pass = if asked {
                RuleVerdict::Unknown
            } else {
                RuleVerdict::Pass
            };
            assert_eq!(assessed(beside.as_ref()).0, pass, "{job:?}, beside another");
        }
    }

    /// The user's sido fits, whose districts the notice covers is not known
    /// (a town's foundation): one place row, to check in the notice.
    #[test]
    fn an_open_district_leaves_the_region_row_unconfirmed() {
        let mut p = program("scholarship", Some(vec!["gyeonggi"]), None, (None, None));
        p.provider_name = Some("재단법인안양시인재육성재단".into());
        p.region_districts = None;
        let mut profile = saved(&input(2000, "gyeonggi", None, None));
        profile.city_code = Some("41590".into());
        let regional = |p: &Program| -> Vec<(&'static str, RuleVerdict, Vec<String>)> {
            assess_with_overrides(p, None, Some(&profile), None, None, &[], None)
                .checks
                .into_iter()
                .filter(|c| matches!(c.label, "지역" | "시·군·구"))
                .map(|c| (c.label, c.status, c.words.notes))
                .collect()
        };
        assert_eq!(
            regional(&p),
            [(
                "지역",
                RuleVerdict::Unknown,
                vec![DISTRICT_IN_NOTICE.to_owned()]
            )]
        );
        p.region_districts = Some(vec![]);
        assert!(regional(&p).iter().all(|c| c.1 == RuleVerdict::Pass));
    }

    /// A notice whose region is where its homes are, or where a pass is
    /// used, states no residence condition: the card of a user of another
    /// sido has no region check to fail (and the card of a user of that
    /// sido none to pass). A residence region is checked as before.
    #[test]
    fn a_supply_location_is_no_region_check_on_the_card() {
        let regional = |c: &Check| matches!(c.label, "지역" | "시·군·구");
        let labels = |card: &Assessment| {
            card.checks
                .iter()
                .map(|c| (c.label, c.status))
                .collect::<Vec<_>>()
        };
        for note in mazimi_core::structural::EXPOSURE_SCOPE_NOTES {
            let mut p = program("policy", Some(vec!["gyeongnam"]), None, (None, None));
            p.normalized_payload = Some(json!({ "scope_note": note }));
            for region in ["seoul", "gyeongnam"] {
                let profile = saved(&input(2000, region, None, None));
                let card = assess_with_overrides(&p, None, Some(&profile), None, None, &[], None);
                assert!(
                    !card.checks.iter().any(regional),
                    "{note} {region}: {:?}",
                    labels(&card)
                );
                assert!(
                    card.checks.iter().all(|c| c.status != RuleVerdict::Fail),
                    "{note} {region}: {:?}",
                    labels(&card)
                );
                assert_ne!(card.status, RuleVerdict::Fail, "{note} {region}");
            }
        }
        let p = program("policy", Some(vec!["gyeongnam"]), None, (None, None));
        let profile = saved(&input(2000, "seoul", None, None));
        let card = assess_with_overrides(&p, None, Some(&profile), None, None, &[], None);
        assert!(card
            .checks
            .iter()
            .any(|c| regional(c) && c.status == RuleVerdict::Fail));
    }

    /// Re-review M: the 37-year-old veteran case. The list shows the row
    /// (age widened to 39); the card and the grounded age verdict must not
    /// say the age condition fails.
    #[test]
    fn a_widened_age_is_never_explained_as_a_fail() {
        use crate::assistant_provider::Topic;
        use crate::services::grounded_qa::verdict::{self, VerdictCheck};
        let year = rule_engine::age_candidates(2000)[1] + 2000;
        let p = program("policy", None, None, (Some(18), Some(34)));
        let veteran: CodeOverride = serde_json::from_value(json!({
            "target": "S-age", "action": "widen",
            "replacement": {"field": "age", "op": "between", "value": [18, 39]},
            "check_kind": "military_service", "evidence": "x"}))
        .unwrap();
        let profile = saved(&input(year - 37, "busan", None, None));
        let facts = StructuralProfile {
            birth_year: profile.birth_year,
            region_code: profile.region_code.as_deref(),
            ..Default::default()
        };
        let card = |o: &[&CodeOverride]| {
            assess_with_overrides(&p, None, Some(&profile), None, None, o, None)
        };
        let before = card(&[]);
        assert_eq!(
            before.status,
            RuleVerdict::Fail,
            "the code alone says 18-34"
        );
        let after = card(&[&veteran]);
        assert_ne!(after.status, RuleVerdict::Fail);
        let age = after.checks.iter().find(|c| c.label == "연령").unwrap();
        assert_eq!(age.status, RuleVerdict::Unknown);
        assert!(
            age.detail().contains("병역 조건 확인이 필요해요"),
            "{}",
            age.detail()
        );
        let v = verdict::verdict(
            "나이 제한 있어?",
            &[Topic::Eligibility],
            &p,
            None,
            &facts,
            &after.overall(),
        )
        .unwrap();
        assert_eq!(v.check, VerdictCheck::Age);
        assert_eq!(v.status, RuleVerdict::Unknown);
        // Listed only through the exception: the list's wording, on both.
        let exception = "연령 조건 예외에 해당하는지 확인이 필요해요";
        assert!(age.detail().contains(exception), "{}", age.detail());
        assert!(v.summary.starts_with(exception), "{}", v.summary);
        // Inside the code band the override admits nothing: no exception.
        let younger = saved(&input(year - 30, "busan", None, None));
        let inside = assess_with_overrides(&p, None, Some(&younger), None, None, &[&veteran], None);
        let age = inside.checks.iter().find(|c| c.label == "연령").unwrap();
        assert!(!age.detail().contains(exception), "{}", age.detail());
        let v = verdict::verdict(
            "나이 제한 있어?",
            &[Topic::Eligibility],
            &p,
            None,
            &StructuralProfile {
                birth_year: younger.birth_year,
                region_code: younger.region_code.as_deref(),
                ..Default::default()
            },
            &inside.overall(),
        )
        .unwrap();
        assert!(!v.summary.contains(exception), "{}", v.summary);
        // Past the widened band it still fails, on both.
        let older = saved(&input(year - 45, "busan", None, None));
        assert_eq!(
            assess_with_overrides(&p, None, Some(&older), None, None, &[&veteran], None).status,
            RuleVerdict::Fail
        );
    }

    /// Grounded Q&A property: the verdict next to quoted passages never
    /// contradicts the eligibility card (same check, same status) and is
    /// never `fail` for a programme the recommendation list shows.
    #[test]
    fn grounded_verdicts_never_contradict_the_assessment() {
        use crate::assistant_provider::Topic;
        use crate::services::grounded_qa::verdict::{self, VerdictCheck};
        let year = rule_engine::age_candidates(2000)[1] + 2000;
        let questions = [
            "휴학생도 돼?",
            "부산 살아도 돼?",
            "서울 살면 돼?",
            "나이 제한 있어?",
            "학교 상관없어?",
            "소득 기준은?",
            "나도 받을 수 있어?",
        ];
        let mut compared = 0;
        for program_type in ["scholarship", "campus_benefit", "corporate_benefit"] {
            for regions in [
                None,
                Some(vec!["busan"]),
                Some(vec!["seoul"]),
                Some(vec!["unknown"]),
            ] {
                for enrollment in [None, Some(vec!["enrolled"]), Some(vec!["on_leave"])] {
                    for ages in [(None, None), (Some(19), Some(34))] {
                        for hard in [
                            None,
                            Some(json!({"field":"income_bracket","op":"lte","value":5})),
                        ] {
                            let p =
                                program(program_type, regions.clone(), enrollment.clone(), ages);
                            let r = rule(hard.clone());
                            for birth in [year - 20, year - 35] {
                                for status in [None, Some("enrolled"), Some("on_leave")] {
                                    for school in [None, Some("pusan")].map(|id| id.map(school)) {
                                        let school = school.as_ref();
                                        let i = input(birth, "busan", status, Some(3));
                                        let profile = saved(&i);
                                        let a = assess(
                                            &p,
                                            Some("pusan"),
                                            Some(&profile),
                                            school,
                                            r.as_ref(),
                                        );
                                        let listed =
                                            evaluate(&p, Some("pusan"), &i, school, r.as_ref())
                                                .is_ok();
                                        let facts = StructuralProfile {
                                            birth_year: profile.birth_year,
                                            birth_date: profile.birth_date,
                                            region_code: profile.region_code.as_deref(),
                                            enrollment_status: profile.enrollment_status.as_deref(),
                                            university_id: school.map(|s| s.id.as_str()),
                                            city_code: profile.city_code.as_deref(),
                                            employment_status: profile.employment_status.as_deref(),
                                            ..Default::default()
                                        };
                                        let overall = a.overall();
                                        for question in questions {
                                            let v = verdict::verdict(
                                                question,
                                                &[Topic::Eligibility],
                                                &p,
                                                Some("pusan"),
                                                &facts,
                                                &overall,
                                            )
                                            .expect("eligibility questions get a verdict");
                                            let card = |label: &str| {
                                                a.checks
                                                    .iter()
                                                    .find(|c| c.label == label)
                                                    .map(|c| c.status)
                                            };
                                            let expected = match v.check {
                                                VerdictCheck::Overall => Some(a.status),
                                                VerdictCheck::Income => a.income(),
                                                VerdictCheck::Age => card("연령"),
                                                VerdictCheck::Region => card("지역"),
                                                VerdictCheck::School => card("학교"),
                                                VerdictCheck::Enrollment => card("학적"),
                                            };
                                            assert_eq!(
                                                v.registered,
                                                expected.is_some(),
                                                "{question} {program_type}"
                                            );
                                            assert_eq!(v.status, expected.unwrap_or(RuleVerdict::Unknown), "{question} {program_type} {regions:?} {enrollment:?} {status:?}");
                                            if listed {
                                                assert_ne!(
                                                    v.status,
                                                    RuleVerdict::Fail,
                                                    "{question} listed {program_type}"
                                                );
                                            }
                                            compared += 1;
                                        }
                                        // Round 2 (code M-7): a two-condition
                                        // question is its worst part as a
                                        // pair, the named value counted.
                                        for (both, parts) in [
                                            (
                                                "서울 사는데 소득 기준은?",
                                                ["서울 살면 돼?", "소득 기준은?"],
                                            ),
                                            (
                                                "휴학생인데 나이 제한 있어?",
                                                ["휴학생도 돼?", "나이 제한 있어?"],
                                            ),
                                            (
                                                "부산 살고 나이 제한 있어?",
                                                ["부산 살아도 돼?", "나이 제한 있어?"],
                                            ),
                                        ] {
                                            let ask = |q: &str| {
                                                verdict::verdict(
                                                    q,
                                                    &[Topic::Eligibility],
                                                    &p,
                                                    Some("pusan"),
                                                    &facts,
                                                    &overall,
                                                )
                                                .unwrap()
                                            };
                                            let rank = |s: RuleVerdict| match s {
                                                RuleVerdict::Pass => 0,
                                                RuleVerdict::Unknown => 1,
                                                RuleVerdict::Fail => 2,
                                            };
                                            let parts: Vec<_> = parts
                                                .iter()
                                                .map(|q| {
                                                    let v = ask(q);
                                                    let part =
                                                        v.asked_status.map_or(v.status, |a| {
                                                            if rank(a) > rank(v.status) {
                                                                a
                                                            } else {
                                                                v.status
                                                            }
                                                        });
                                                    (v.check, part)
                                                })
                                                .collect();
                                            let worst = parts
                                                .iter()
                                                .copied()
                                                .max_by_key(|(_, s)| rank(*s))
                                                .unwrap();
                                            let v = ask(both);
                                            assert_eq!((v.check, v.status), worst, "{both} {program_type} {regions:?} {enrollment:?} {status:?}");
                                            assert_eq!(v.asked_value, None);
                                            compared += 1;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(compared > 5000, "{compared}");
    }

    /// Audit H2: an income question is answered by the income conditions
    /// (the coded 기준 중위소득 check and income leaves of the hard rule),
    /// never by the status of the whole hard-rule bundle.
    #[test]
    fn an_income_question_reads_the_income_conditions() {
        use crate::assistant_provider::Topic;
        use crate::services::grounded_qa::verdict;
        let ask = |p: &Program, profile: &UserProfile, hard: Option<&EligibilityRule>| {
            let a = assess(p, None, Some(profile), None, hard);
            let facts = StructuralProfile {
                birth_year: profile.birth_year,
                region_code: profile.region_code.as_deref(),
                ..Default::default()
            };
            verdict::verdict(
                "소득 기준 넘어도 돼?",
                &[Topic::Eligibility],
                p,
                None,
                &facts,
                &a.overall(),
            )
            .unwrap()
        };
        let region = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let mut p = program("policy", Some(vec!["busan"]), None, (None, None));
        let mut profile = saved(&input(2000, "busan", None, None));
        // No income condition anywhere: nothing registered, unknown.
        let v = ask(&p, &profile, region.as_ref());
        assert_eq!((v.status, v.registered), (RuleVerdict::Unknown, false));
        // A coded bound the notice does not state decides nothing (the
        // sibling's income reader): unknown, registered.
        p.normalized_payload = Some(json!({"income_median_bands": ["0-50"]}));
        profile.income_median_band = Some("le60".into());
        let v = ask(&p, &profile, region.as_ref());
        assert_eq!((v.status, v.registered), (RuleVerdict::Unknown, true));
        // The bound stated in the notice, the saved band above it: fail,
        // whatever the bundle.
        p.raw_payload = Some(json!({"지원대상": "기준 중위소득 50% 이하 청년"}));
        let v = ask(&p, &profile, region.as_ref());
        assert_eq!((v.status, v.registered), (RuleVerdict::Fail, true));
        // No band saved: unknown.
        profile.income_median_band = None;
        assert_eq!(
            ask(&p, &profile, region.as_ref()).status,
            RuleVerdict::Unknown
        );
        // An income leaf of the hard rule is read alone.
        let p = program("policy", Some(vec!["busan"]), None, (None, None));
        let leaf = rule(Some(json!({"all": [
            {"field": "region_code", "op": "eq", "value": "busan"},
            {"field": "income_bracket", "op": "lte", "value": 5}
        ]})));
        for (bracket, status) in [(3, RuleVerdict::Pass), (9, RuleVerdict::Fail)] {
            let profile = saved(&input(2000, "busan", None, Some(bracket)));
            let v = ask(&p, &profile, leaf.as_ref());
            assert_eq!((v.status, v.registered), (status, true), "{bracket}");
        }
    }

    /// Audit H1, the reverse property: a row the recommendation list hides
    /// is never explained as `pass`. The four gates the card skipped: the
    /// audience text, the stored youth_fit verdict, and a complete current
    /// review whose rule fails or whose window is closed.
    #[test]
    fn rows_the_list_hides_are_never_explained_as_pass() {
        use crate::services::condition_reviews::ReviewFacts;
        use crate::services::recommendations::{self, GateColumns, ReviewContext};
        use mazimi_core::condition_review::ServeReview;
        let now = chrono::Utc::now();
        let today = mazimi_core::seoul_date(now);
        let window = |opens: chrono::NaiveDate, closes: chrono::NaiveDate| json!({"kind": "dated", "opens_at": opens, "closes_at": closes});
        let open = window(today - chrono::Days::new(10), today + chrono::Days::new(10));
        let closed = window(today - chrono::Days::new(30), today - chrono::Days::new(1));
        let review = |rule: Option<Value>, window: &Value| ReviewFacts {
            review: Some(ServeReview::from_columns(
                "complete",
                rule.as_ref(),
                window,
                Vec::new(),
                None,
                true,
            )),
            applicant: None,
        };
        let job = json!({"all": [{"id": "R1", "field": "employment_status", "op": "in",
            "value": ["unemployed", "preparing"], "origin": "review", "evidence": "미취업 청년"}]});
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let mut profile = saved(&input(2000, "busan", None, None));
        profile.employment_status = Some("employed".into());
        // The list reads the saved profile, as `decide_on` does.
        let i = list_input(&profile);
        // (title, youth_fit verdict and target, review, card status). A
        // stated contradiction (an age outside a closed list) fails through
        // the card's own membership check. A saved flag is never an
        // answered "no" (`stored_flag`), so a reserved tier is listed open
        // (`a_reserved_row_with_an_unanswered_flag_never_passes`); youth_fit
        // hides without an answer read unknown
        // (`a_youth_fit_target_hide_is_never_a_fail`).
        type Case<'a> = (
            &'a str,
            Option<(&'a str, &'a str)>,
            Option<ReviewFacts>,
            RuleVerdict,
        );
        let cases: [Case; 4] = [
            // A closed list the profile's age is outside of.
            ("어르신 교통비 지원", None, None, RuleVerdict::Fail),
            (
                "청년 교통비 지원",
                Some(("off_target", "organisation")),
                None,
                RuleVerdict::Fail,
            ),
            (
                "청년 교통비 지원",
                None,
                Some(review(Some(job), &open)),
                RuleVerdict::Fail,
            ),
            (
                "청년 교통비 지원",
                None,
                Some(review(None, &closed)),
                RuleVerdict::Fail,
            ),
        ];
        for (title, fit, facts, expected) in cases {
            let mut p = program("policy", Some(vec!["busan"]), None, (None, None));
            p.title = title.into();
            let gate = GateColumns {
                youth_fit: fit.map(|(v, _)| v.to_owned()),
                youth_fit_target: fit.map(|(_, t)| t.to_owned()),
                ..GateColumns::default()
            };
            let row = gate.facts(&p, None);
            let review = ReviewContext {
                facts: facts.as_ref(),
                now,
                section_enabled: false,
            };
            let listed = recommendations::decide(&p, None, &i, None, hard.as_ref(), &row, review);
            assert!(listed.is_err(), "{title} {fit:?}: the list hides it");
            let tier = fit.and_then(|(v, t)| mazimi_core::youth_fit::Tier::parse(v, Some(t)));
            let mut card =
                assess_with_overrides(&p, None, Some(&profile), None, hard.as_ref(), &[], tier);
            card.apply_list_decision(Some(recommendations::Listing::of(&listed)));
            assert_eq!(card.status, expected, "{title} {fit:?}");
            assert_eq!(card.summary, summary(expected));
            assert!(
                card.checks.iter().any(|c| c.status == expected),
                "{title}: a check names why"
            );
        }
    }

    /// The list's decision input from a saved profile, as `decide_on` builds it.
    fn list_input(profile: &UserProfile) -> ProfileInput {
        let mut i = super::super::bundles::profile_input(profile.clone()).expect("decidable");
        crate::services::profile_validation::normalize_profile(&mut i).expect("valid");
        i
    }

    /// Final review H-1: the list hides `off_target` (farm, elder, other,
    /// none) and `child_only` rows by the stored youth_fit verdict without
    /// reading an answer. The hide carries nothing the card lacks: the card
    /// reads `unknown` with exactly one non-pass "지원 대상" check, never
    /// `fail` (the briefing's "현재 조건 불일치 확인" keys on `fail`).
    #[test]
    fn a_youth_fit_target_hide_is_never_a_fail() {
        use crate::services::recommendations::{self, GateColumns, Listing, ReviewContext};
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let now = chrono::Utc::now();
        let year = mazimi_core::seoul_year(now);
        // (title, verdict, target, birth year)
        let rows: [(&str, &str, Option<&str>, i32); 7] = [
            (
                "농업인 경영 지원",
                "off_target",
                Some("farm_fishery"),
                year - 24,
            ),
            ("생활 지원", "off_target", Some("elder"), year - 24),
            // Old enough: listed, and still to check, as the row states no age.
            ("어르신 생활 지원", "off_target", Some("elder"), year - 62),
            ("직업병 환자 지원", "off_target", Some("other"), year - 24),
            ("생활 지원", "off_target", None, year - 24),
            // Under 25, household unanswered: a birth may be on the way, a
            // pupil is there or not.
            ("첫만남이용권", "child_only", Some("child"), year - 24),
            ("초등학생 입학 지원", "child_only", Some("child"), year - 24),
        ];
        for (title, verdict, target, birth_year) in rows {
            let mut p = program("policy", Some(vec!["busan"]), None, (None, None));
            p.title = title.into();
            let gate = GateColumns {
                youth_fit: Some(verdict.to_owned()),
                youth_fit_target: target.map(str::to_owned),
                ..GateColumns::default()
            };
            let profile = saved(&input(birth_year, "busan", None, None));
            let listed = recommendations::decide(
                &p,
                None,
                &list_input(&profile),
                None,
                hard.as_ref(),
                &gate.facts(&p, None),
                ReviewContext::none(now),
            );
            let case = format!("{title} {verdict} {target:?} {birth_year}");
            let want = if birth_year == year - 62 || title == "첫만남이용권" {
                Listing::Open {
                    audience_open: true,
                }
            } else {
                Listing::Hidden(ExclusionReason::TargetGroup)
            };
            assert_eq!(Listing::of(&listed), want, "{case}");
            let tier = mazimi_core::youth_fit::Tier::parse(verdict, target);
            let mut card =
                assess_with_overrides(&p, None, Some(&profile), None, hard.as_ref(), &[], tier);
            card.apply_list_decision(Some(Listing::of(&listed)));
            assert_eq!(card.status, RuleVerdict::Unknown, "{case}");
            assert_eq!(card.summary, summary(RuleVerdict::Unknown), "{case}");
            let open: Vec<_> = card
                .checks
                .iter()
                .filter(|c| c.label == "지원 대상" && c.status != RuleVerdict::Pass)
                .collect();
            assert_eq!(open.len(), 1, "{case}: one open audience check");
            assert_eq!(open[0].status, RuleVerdict::Unknown, "{case}");
        }
    }

    /// Rebase (arch H1): a row reserved for a group, its flag unanswered,
    /// its rule passing, is listed but never `pass`: the list, `decide`
    /// and the card all read `unknown` with a named "지원 대상" check; a
    /// member passes on all three. Both the audience text path and the
    /// youth_fit tier path; an assumed region keeps it open.
    #[test]
    fn a_reserved_row_with_an_unanswered_flag_never_passes() {
        use crate::services::recommendations::{self, GateColumns, Listing, ReviewContext};
        use mazimi_core::youth_fit::Verdict;
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let now = chrono::Utc::now();
        // (title, audience text, stored tier)
        let rows: [(&str, Option<&str>, Option<Verdict>); 2] = [
            ("장애인 보조기기 지원", Some("○ 등록 장애인"), None),
            ("보조기기 지원", None, Some(Verdict::DisabilityOnly)),
        ];
        for (title, target, tier) in rows {
            let mut p = program("policy", Some(vec!["busan"]), None, (None, None));
            p.title = title.into();
            p.source_type = "gov_benefits".into();
            p.raw_payload = Some(json!({"사용자구분": "개인", "지원대상": target.unwrap_or("")}));
            let gate = GateColumns {
                audience_target: target.map(str::to_owned),
                applicant_kinds: Some("개인".into()),
                youth_fit: tier.map(|t| t.as_str().to_owned()),
                ..GateColumns::default()
            };
            let tier = tier.map(|verdict| mazimi_core::youth_fit::Tier {
                verdict,
                target: None,
            });
            for member in [false, true] {
                let mut i = input(2000, "busan", None, None);
                if member {
                    i.has_disability = Some(true);
                }
                let mut profile = saved(&i);
                profile.has_disability = member.then_some(true);
                let decided = recommendations::decide(
                    &p,
                    None,
                    &i,
                    None,
                    hard.as_ref(),
                    &gate.facts(&p, None),
                    ReviewContext::none(now),
                );
                let listing = Listing::of(&decided);
                let mut card =
                    assess_with_overrides(&p, None, Some(&profile), None, hard.as_ref(), &[], tier);
                card.apply_list_decision(Some(listing));
                if member {
                    assert_eq!(listing, Listing::Pass { verified: false }, "{title}");
                    assert_eq!(card.status, RuleVerdict::Pass, "{title}");
                } else {
                    assert_eq!(
                        listing,
                        Listing::Open {
                            audience_open: true
                        },
                        "{title}"
                    );
                    let item = decided.unwrap().item;
                    assert_eq!(item.eligibility_status, "unknown", "{title}");
                    assert!(!item.verified && !item.conditions_verified, "{title}");
                    assert_eq!(card.status, RuleVerdict::Unknown, "{title}");
                    assert!(
                        card.checks
                            .iter()
                            .any(|c| c.label == "지원 대상" && c.status == RuleVerdict::Unknown),
                        "{title}: the open check is named"
                    );
                    // Under an assumed region the row stays open.
                    let membership = recommendations::program_membership(
                        &p,
                        tier,
                        &recommendations::saved_audience_profile(
                            Some(&profile),
                            mazimi_core::seoul_date(now),
                        ),
                    );
                    let (_, assumed) = recommendations::evaluate_assumed(
                        &p,
                        None,
                        &i,
                        None,
                        hard.as_ref(),
                        &membership,
                        Default::default(),
                        ReviewContext::none(now),
                        &["region_code"],
                    )
                    .unwrap();
                    assert_eq!(assumed.eligibility_status, "unknown", "{title}");
                }
            }
        }
    }

    /// 청년도전지원사업 (03163bd8), 18–34 and up to 39 for service: a wider
    /// band concerns only people outside the plain one. A note on another
    /// condition (2d1dbcbc, business_detail) stays open for everybody.
    #[test]
    fn a_widened_age_leaves_the_plain_band_decided() {
        use crate::services::condition_reviews::ReviewFacts;
        use crate::services::recommendations::{self, GateColumns, Listing, ReviewContext};
        use mazimi_core::condition_review::ServeReview;
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let now = chrono::Utc::now();
        let year = mazimi_core::seoul_year(now);
        let p = program("policy", Some(vec!["busan"]), None, (Some(18), Some(34)));
        // (check kind, age, the card's age check, the verdict); with +, the
        // review names one more open check.
        for (kind, age, age_check, verdict) in [
            ("military_service", 25, RuleVerdict::Pass, RuleVerdict::Pass),
            (
                "military_service+",
                25,
                RuleVerdict::Pass,
                RuleVerdict::Unknown,
            ),
            (
                "military_service",
                37,
                RuleVerdict::Unknown,
                RuleVerdict::Unknown,
            ),
            ("military_service", 45, RuleVerdict::Fail, RuleVerdict::Fail),
            (
                "business_detail",
                25,
                RuleVerdict::Pass,
                RuleVerdict::Unknown,
            ),
        ] {
            let more = kind.ends_with('+');
            let kind = kind.trim_end_matches('+');
            let facts = ReviewFacts {
                review: Some(
                    ServeReview::from_columns(
                        if more { "incomplete" } else { "complete" },
                        None,
                        &json!({"kind": "rolling", "evidence": "x"}),
                        if more {
                            vec!["business_detail".into()]
                        } else {
                            Vec::new()
                        },
                        Some(now),
                        true,
                    )
                    .with_code_overrides(Some(&json!([{"target": "S-age",
                        "action": "widen", "check_kind": kind, "evidence": "x",
                        "replacement": {"field": "age", "op": "between", "value": [18, 39]}}]))),
                ),
                applicant: Some(mazimi_core::applicant_review::ApplicantClass::Individual),
            };
            let applied: Vec<&CodeOverride> = facts
                .review
                .as_ref()
                .unwrap()
                .code_overrides
                .iter()
                .collect();
            assert_eq!(applied.len(), 1);
            let profile = saved(&input(year - age, "busan", None, None));
            let listing = Listing::of(&recommendations::decide(
                &p,
                None,
                &list_input(&profile),
                None,
                hard.as_ref(),
                &GateColumns::default().facts(&p, None),
                ReviewContext {
                    facts: Some(&facts),
                    now,
                    section_enabled: false,
                },
            ));
            let mut card = assess_with_overrides(
                &p,
                None,
                Some(&profile),
                None,
                hard.as_ref(),
                &applied,
                None,
            );
            card.apply_list_decision(Some(listing));
            let case = format!("{kind} {age} {listing:?}");
            let ages: Vec<_> = card.checks.iter().filter(|c| c.kind == Kind::Age).collect();
            assert_eq!(ages.len(), 1, "{case}");
            assert_eq!(ages[0].status, age_check, "{case}");
            assert_eq!(card.status, verdict, "{case}");
            assert!(card.checks.iter().any(|c| c.status == verdict), "{case}");
            assert_eq!(
                matches!(listing, Listing::Pass { .. }),
                verdict == RuleVerdict::Pass,
                "{case}"
            );
        }
    }

    /// 인천 보증료 지원 (cf70e979), entered as 34–99 with 만18세~39세이하 in its
    /// text: the text alone admits, and refuses nobody.
    #[test]
    fn an_age_only_the_text_states_admits_and_never_refuses() {
        use crate::services::recommendations::{self, GateColumns, Listing, ReviewContext};
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "incheon"}),
        ));
        let now = chrono::Utc::now();
        let year = mazimi_core::seoul_year(now);
        let mut p = program("policy", Some(vec!["incheon"]), None, (Some(18), Some(39)));
        p.normalized_payload = Some(json!({"eligibility_text": {"age": {"coded": null,
            "stated": [{"min": 18, "max": 39}], "other_routes": true, "quote": "만18세~39세이하"}}}));
        for (age, expected) in [(25, RuleVerdict::Pass), (50, RuleVerdict::Unknown)] {
            let profile = saved(&input(year - age, "incheon", None, None));
            let listing = Listing::of(&recommendations::decide(
                &p,
                None,
                &list_input(&profile),
                None,
                hard.as_ref(),
                &GateColumns::default().facts(&p, None),
                ReviewContext::none(now),
            ));
            assert!(!matches!(listing, Listing::Hidden(_)), "{age}: {listing:?}");
            let mut card =
                assess_with_overrides(&p, None, Some(&profile), None, hard.as_ref(), &[], None);
            card.apply_list_decision(Some(listing));
            assert_eq!(card.status, expected, "{age}");
        }
    }

    /// A programme for soldiers alone (production row 9080f97f): the list and
    /// the card read the same service answer, and no answer decides nothing.
    #[test]
    fn the_service_answer_decides_the_list_and_the_card_alike() {
        use crate::services::recommendations::{self, GateColumns, Listing, ReviewContext};
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let now = chrono::Utc::now();
        let mut p = program("policy", Some(vec!["busan"]), None, (None, None));
        p.title = "군인 금연 지원".into();
        p.source_type = "gov_benefits".into();
        p.raw_payload = Some(json!({"사용자구분": "개인", "지원대상": "○ 군인"}));
        let gate = GateColumns {
            audience_target: Some("○ 군인".into()),
            applicant_kinds: Some("개인".into()),
            ..GateColumns::default()
        };
        for (status, hidden) in [
            (None, false),
            (Some("none"), true),
            (Some("planned"), false),
            (Some("serving"), false),
            (Some("discharged"), true),
        ] {
            let mut profile = saved(&input(2000, "busan", None, None));
            profile.military_status = status.map(str::to_owned);
            let listing = Listing::of(&recommendations::decide(
                &p,
                None,
                &list_input(&profile),
                None,
                hard.as_ref(),
                &gate.facts(&p, None),
                ReviewContext::none(now),
            ));
            let mut card =
                assess_with_overrides(&p, None, Some(&profile), None, hard.as_ref(), &[], None);
            card.apply_list_decision(Some(listing));
            let failed = card
                .checks
                .iter()
                .any(|c| c.label == "지원 대상" && c.status == RuleVerdict::Fail);
            assert_eq!(
                listing == Listing::Hidden(ExclusionReason::TargetGroup),
                hidden,
                "{status:?}"
            );
            assert_eq!(failed, hidden, "{status:?}");
            assert_eq!(card.status == RuleVerdict::Fail, hidden, "{status:?}");
        }
    }

    /// Audit M4: one question can ask several conditions; each is answered
    /// and the verdict is the worst of them. "대학생" is a target word, not
    /// an enrollment status.
    #[test]
    fn every_condition_a_question_asks_is_answered() {
        use crate::assistant_provider::Topic;
        use crate::services::grounded_qa::verdict::{self, VerdictCheck};
        let mut p = program(
            "scholarship",
            Some(vec!["busan"]),
            Some(vec!["enrolled"]),
            (None, None),
        );
        p.normalized_payload = Some(json!({"enrollment_statuses": ["enrolled"],
            "income_median_bands": ["0-50"]}));
        // The notice states the bound, so the coded band decides.
        p.raw_payload = Some(json!({"지원대상": "기준 중위소득 50% 이하 재학생"}));
        let hard = rule(Some(
            json!({"field": "region_code", "op": "eq", "value": "busan"}),
        ));
        let mut profile = saved(&input(2000, "busan", Some("enrolled"), None));
        profile.income_median_band = Some("le60".into());
        let a = assess(&p, None, Some(&profile), None, hard.as_ref());
        let facts = StructuralProfile {
            birth_year: profile.birth_year,
            region_code: profile.region_code.as_deref(),
            enrollment_status: profile.enrollment_status.as_deref(),
            ..Default::default()
        };
        let v = verdict::verdict(
            "부산 대학생인데 소득 기준 돼?",
            &[Topic::Eligibility],
            &p,
            None,
            &facts,
            &a.overall(),
        )
        .unwrap();
        // Round 2 (code M-7): check and status come from the worst part as
        // a pair; the passing region is not reported as failing.
        assert_eq!(v.check, VerdictCheck::Income, "{v:?}");
        assert_eq!(v.asked_value, None, "{v:?}");
        assert_eq!(v.status, RuleVerdict::Fail, "{v:?}");
        assert!(v.summary.contains("소득 조건"), "{}", v.summary);
        assert!(v.summary.contains("지역"), "{}", v.summary);
        // A value the question names counts: 서울 is not the programme's
        // region even though the saved region and the income pass.
        profile.income_median_band = Some("le50".into());
        let a = assess(&p, None, Some(&profile), None, hard.as_ref());
        let v = verdict::verdict(
            "서울 사는데 소득 기준 돼?",
            &[Topic::Eligibility],
            &p,
            None,
            &facts,
            &a.overall(),
        )
        .unwrap();
        assert_eq!(
            (v.check, v.status),
            (VerdictCheck::Region, RuleVerdict::Fail),
            "{v:?}"
        );
    }

    /// Review B5: a coded group or gender leaf names a check, never a
    /// profile field to ask, so it neither reads "추가 프로필 조건" on the
    /// card nor pushes an answerable field out of the first two.
    #[test]
    fn a_field_no_profile_answers_is_never_asked() {
        let p = program("policy", Some(vec!["busan"]), None, (None, None));
        let r = rule(Some(json!({"all": [
            {"field": "region_code", "op": "eq", "value": "busan"},
            {"field": "gender", "op": "eq", "value": "female", "severity": "label"},
            {"field": "target_group", "op": "in", "value": ["farmer"], "severity": "label"},
            {"field": "income_bracket", "op": "lte", "value": 5}
        ]})));
        let profile = saved(&input(2000, "busan", None, None));
        let card = assess(&p, None, Some(&profile), None, r.as_ref());
        for field in mazimi_core::rule_engine::NO_PROFILE_ANSWER {
            assert!(
                !card.missing_fields.iter().any(|f| f == field),
                "{:?}",
                card.missing_fields
            );
        }
        assert!(
            card.missing_fields.contains(&"income_bracket".to_owned()),
            "{:?}",
            card.missing_fields
        );
    }

    /// Verify V-M1: a field the profile answered is never asked again, even
    /// when its answer leaves the leaf undecided ("대학 (전문대 포함)" on a
    /// 전문대-only row): re-answering cannot change the result.
    #[test]
    fn an_answered_field_is_never_asked_again() {
        let p = program("scholarship", Some(vec!["busan"]), None, (None, None));
        let r = rule(Some(json!({"all": [
            {"field": "school_type", "op": "in", "value": ["college"]},
            {"field": "income_bracket", "op": "lte", "value": 5}
        ]})));
        let mut profile = saved(&input(2000, "busan", None, None));
        profile.school_type = Some("university".into());
        let card = assess(&p, None, Some(&profile), None, r.as_ref());
        assert!(
            !card.missing_fields.contains(&"school_type".to_owned()),
            "{:?}",
            card.missing_fields
        );
        assert!(
            card.missing_fields.contains(&"income_bracket".to_owned()),
            "{:?}",
            card.missing_fields
        );
    }

    #[test]
    fn missing_fields_follow_priority_not_alphabet() {
        let p = program(
            "scholarship",
            Some(vec!["busan"]),
            Some(vec!["enrolled"]),
            (None, Some(34)),
        );
        let r = rule(Some(json!({"field":"income_bracket","op":"lte","value":5})));
        assert_eq!(
            assess(&p, None, None, None, r.as_ref()).missing_fields,
            ["birth_year", "region_code"]
        );
        let mut profile = saved(&input(2000, "busan", None, None));
        assert_eq!(
            assess(&p, None, Some(&profile), None, r.as_ref()).missing_fields,
            ["enrollment_status", "income_bracket"]
        );
        profile.enrollment_status = Some("enrolled".into());
        assert_eq!(
            assess(&p, None, Some(&profile), None, r.as_ref()).missing_fields,
            ["income_bracket"]
        );
    }

    /// Rule values seen in production (2026-10-22) read as Korean labels.
    #[test]
    fn rule_and_region_details_never_show_codes() {
        let node = rule_engine::parse_rule_json(&json!({"all": [
            {"field": "employment_status", "op": "in", "value": ["preparing", "student", "unemployed"]},
            {"field": "enrollment_status", "op": "in", "value": ["enrolled", "재학", "on_leave"]},
            {"field": "housing_type", "op": "in", "value": ["rental", "boarding"]},
            {"field": "region_code", "op": "eq", "value": "ulsan"},
            {"field": "school_name", "op": "in", "value": ["부산대학교"]},
            {"field": "city_code", "op": "in", "value": ["26410", "99999"]}
        ]}))
        .unwrap();
        let more = rule_engine::parse_rule_json(&json!({"any": [
            {"field": "major_group", "op": "in", "value": ["engineering", "it"]},
            {"field": "age_band", "op": "eq", "value": "19-24"},
            {"field": "marital_status", "op": "eq", "value": "married"}
        ]}))
        .unwrap();
        let text = format!(
            "{}\n{}",
            wording::condition(&node),
            wording::condition(&more)
        );
        for code in [
            "preparing",
            "student",
            "unemployed",
            "enrolled",
            "on_leave",
            "rental",
            "boarding",
            "ulsan",
            "city_code",
            "[\"",
            "26410",
            "99999",
            "engineering",
            "19-24",
            "married",
        ] {
            assert!(!text.contains(code), "{code} in {text}");
        }
        assert_eq!(
            text,
            "취업 준비·학생·미취업, 그리고 재학·휴학, 그리고 임차·하숙, 그리고 울산, \
             그리고 부산대학교, 그리고 부산 금정구, 기타 시·군·구\n\
             다음 중 하나: 공학계열, 기타 전공, 만 19~24세, 기혼"
        );
        // Every stored code of a listed domain has a label.
        for (field, codes) in [
            ("target_group", mazimi_core::models::TARGET_GROUPS),
            ("gender", mazimi_core::models::GENDERS),
        ] {
            for code in codes {
                let leaf = json!({"field": field, "op": "in", "value": [code]});
                let label = wording::condition(&serde_json::from_value(leaf).unwrap());
                assert!(
                    label != "공고가 정한 대상" && label != "기타" && !label.contains(code),
                    "{code}: {label}"
                );
            }
        }

        let p = program(
            "policy",
            Some(vec!["Ulsan", "busan", "ulsan"]),
            None,
            (None, None),
        );
        let profile = saved(&input(2000, "ulsan", None, None));
        let region = assess(&p, None, Some(&profile), None, None)
            .checks
            .into_iter()
            .find(|c| c.label == "지역")
            .expect("region check");
        assert_eq!(region.detail(), "울산·부산");
    }

    /// (label, status, detail) of each row as the app receives it.
    fn rows(card: &Assessment) -> Vec<(String, String, String)> {
        let card = serde_json::to_value(card).unwrap();
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        card["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| (text(&c["label"]), text(&c["status"]), text(&c["detail"])))
            .collect()
    }

    fn row(card: &Assessment, label: &str) -> (String, String) {
        let rows = rows(card);
        let found: Vec<_> = rows.iter().filter(|r| r.0 == label).collect();
        assert_eq!(found.len(), 1, "one {label} row in {rows:?}");
        (found[0].1.clone(), found[0].2.clone())
    }

    fn is(status: &str, detail: &str) -> (String, String) {
        (status.into(), detail.into())
    }

    /// The town that runs a benefit, with the rest of its sido left open
    /// ("44000"): met by its residents, to check for the others, who are asked
    /// for their city, and refused to nobody.
    #[test]
    fn a_town_with_the_rest_of_its_sido_open_refuses_nobody() {
        let mut p = program("policy", Some(vec!["chungnam"]), None, (None, None));
        p.region_districts = Some(vec!["44210".into(), "44000".into()]);
        let card = |city: Option<&str>| {
            let mut profile = saved(&input(1990, "chungnam", None, None));
            profile.city_code = city.map(str::to_owned);
            assess(&p, None, Some(&profile), None, None)
        };
        let own = card(Some("44210"));
        assert_eq!(
            row(&own, "지역"),
            is("pass", "충남 서산시\n내 정보: 충남 서산시")
        );
        for city in [Some("44825"), None] {
            let other = card(city);
            assert_eq!(other.status, RuleVerdict::Unknown, "{city:?}");
            assert!(rows(&other).iter().any(|r| r.1 == "unknown"), "{city:?}");
            assert!(
                rows(&other).iter().all(|r| !r.2.starts_with("충남 서산시")),
                "{:?}",
                rows(&other)
            );
        }
        assert!(card(None).missing_fields.iter().any(|f| f == "city_code"));
    }

    /// The production row of the report (2026-12-24, "대학생 학습지원단 운영",
    /// 공주시): four rows that named no condition and one line of rule text.
    /// Now each condition is a row with what is asked and the answer.
    #[test]
    fn each_required_condition_is_a_row_with_what_is_asked_and_my_answer() {
        let mut p = program(
            "policy",
            Some(vec!["chungnam"]),
            Some(vec!["enrolled", "on_leave"]),
            (None, None),
        );
        p.source_type = "youth_center".into();
        p.region_districts = Some(vec!["44150".into()]);
        p.raw_payload = Some(
            json!({"addAplyQlfcCndCn": "학습지원단의 성격상 교원양성전문대학에 가산점 적용", "ptcpPrpTrgtCn": "해당없음"}),
        );
        let hard = rule(Some(json!({"all": [
            {"field": "employment_status", "op": "in", "value": ["preparing", "student", "unemployed"]},
            {"field": "education_stage", "op": "in", "value": ["univ_enrolled", "univ_expected", "postgrad"]}
        ]})));
        let mut profile = saved(&input(2004, "chungnam", Some("enrolled"), None));
        profile.city_code = Some("44150".into());
        profile.employment_status = Some("student".into());
        profile.school_type = Some("university".into());
        profile.school_year = Some(3);
        let card = assess(&p, None, Some(&profile), None, hard.as_ref());
        assert_eq!(card.status, RuleVerdict::Pass);
        // A bonus is no condition: nothing is left to check.
        assert_eq!(
            rows(&card),
            [
                ("지역", "충남 공주시\n내 정보: 충남 공주시"),
                ("학적", "재학·휴학\n내 정보: 재학"),
                ("취업 상태", "취업 준비·학생·미취업\n내 정보: 학생"),
                (
                    "학력",
                    "대학 재학, 대졸 예정, 석·박사\n내 정보: 대학교 재학 3학년"
                ),
            ]
            .map(|(label, detail)| (label.into(), "pass".into(), detail.into()))
        );

        // One condition fails and one answer is missing: they come first and
        // say what to do; the others keep their own mark.
        profile.employment_status = Some("employed".into());
        profile.city_code = None;
        let card = assess(&p, None, Some(&profile), None, hard.as_ref());
        assert_eq!(card.status, RuleVerdict::Fail);
        let labels: Vec<_> = rows(&card).into_iter().map(|r| r.0).collect();
        assert_eq!(labels[..2], ["취업 상태", "시·군·구"]);
        assert_eq!(
            row(&card, "취업 상태"),
            is(
                "fail",
                "취업 준비·학생·미취업\n내 정보: 재직\n내 정보가 다르면 수정해 주세요"
            )
        );
        assert_eq!(
            row(&card, "시·군·구"),
            is(
                "unknown",
                "충남 공주시\n내 정보: 충남\n시·군·구를 입력해 주세요"
            )
        );
        assert_eq!(row(&card, "학력").0, "pass");

        // The assistant model reads the same rows without the answers.
        for check in &card.checks {
            assert!(!check.detail().contains("내 정보:"), "{}", check.detail());
        }

        // A written condition nobody compared is one open row, and the
        // status stays the list's.
        p.raw_payload = Some(json!({"addAplyQlfcCndCn": "직전 학기 평균 B학점 이상"}));
        profile.employment_status = Some("student".into());
        profile.city_code = Some("44150".into());
        let card = assess(&p, None, Some(&profile), None, hard.as_ref());
        assert_eq!(card.status, RuleVerdict::Pass);
        // A short one is the row itself, in the very words of the detail
        // page's line; the model's row keeps the plain label.
        assert_eq!(
            row(&card, "필수 조건: 직전 학기 평균 B학점 이상"),
            is("unknown", "공고에서 직접 확인해 주세요")
        );
        assert!(card.checks.iter().any(|c| c.label == STATED));
        p.raw_payload =
            Some(json!({"addAplyQlfcCndCn": "- 직전 학기 평균 B학점 이상\n- 중복지원 불가"}));
        let long = assess(&p, None, Some(&profile), None, hard.as_ref());
        assert_eq!(
            row(&long, STATED),
            is("unknown", "공고에서 직접 확인해 주세요")
        );
        let mut reviewed = assess(&p, None, Some(&profile), None, hard.as_ref());
        reviewed.apply_list_decision(Some(crate::services::recommendations::Listing::Pass {
            verified: true,
        }));
        assert!(reviewed.checks.iter().all(|c| c.label != STATED));
        assert_eq!(reviewed.status, RuleVerdict::Pass);
    }

    /// Everything that decides the 지원 대상 row is named in it, and an
    /// answer never outlives the text it answers (production rows cb5a4f45,
    /// 9080f97f).
    #[test]
    fn the_target_row_names_what_decides_it() {
        use mazimi_core::youth_fit::Tier;
        let card = |tier: Option<Tier>, group: &str, title: &str, profile: &UserProfile| {
            let mut p = program("policy", None, None, (None, None));
            p.title = title.into();
            let hard = rule(Some(
                json!({"field": "target_group", "op": "in", "value": [group]}),
            ));
            assess_with_overrides(&p, None, Some(profile), None, hard.as_ref(), &[], tier)
        };
        let mut profile = saved(&input(2000, "busan", None, None));
        profile.has_disability = Some(false);
        profile.employment_status = Some("self_employed".into());
        let detail = |card: &Assessment| row(card, "지원 대상").1;
        // The classifier decides, the rule names another group: both stay.
        let disability = Tier::parse("disability_only", None);
        let shown = detail(&card(disability, "patient", "의료비 지원", &profile));
        assert!(shown.contains("장애인 대상일 수 있음"), "{shown}");
        assert!(shown.contains("내 정보: 장애 없음"), "{shown}");
        // The text's own group already gives this answer: no second guess.
        let child = Tier::parse("child_only", None);
        let shown = detail(&card(child, "patient", "장애인 의료비 지원", &profile));
        assert!(!shown.contains("수 있음"), "{shown}");
        // The rule names the same group: its words stand alone.
        let shown = detail(&card(disability, "disabled", "의료비 지원", &profile));
        assert!(!shown.contains("수 있음"), "{shown}");
        assert_eq!(shown.matches("장애 없음").count(), 1, "{shown}");
        // A pass shows the answer that passed.
        let business = Tier::parse("business_only", None);
        let shown = detail(&card(business, "patient", "융자 지원", &profile));
        assert!(shown.contains("내 정보: 자영업"), "{shown}");
        // Military service: the stage and the saved answer.
        profile.military_status = Some("none".into());
        let shown = detail(&card(None, "patient", "군인 금연 지원", &profile));
        assert!(shown.contains("군 복무 중"), "{shown}");
        assert!(shown.contains("내 정보: 군 복무 해당 없음"), "{shown}");
    }

    /// Two lists of the same groups are one line; a group only one of them
    /// names is never left out (production rows f5975767, fb2ca2c1, 37fd4683).
    #[test]
    fn the_target_row_merges_only_the_same_groups() {
        use mazimi_core::youth_fit::Tier;
        let mut profile = saved(&input(2000, "busan", None, None));
        profile.has_disability = Some(false);
        let shown = |title: &str, tier: Option<Tier>, codes: &[&str]| {
            let mut p = program("policy", None, None, (None, None));
            p.title = title.into();
            let hard = rule(Some(
                json!({"field": "target_group", "op": "in", "value": codes}),
            ));
            let card =
                assess_with_overrides(&p, None, Some(&profile), None, hard.as_ref(), &[], tier);
            row(&card, "지원 대상").1
        };
        let same = shown("장애인 의료비 지원", None, &["disabled"]);
        assert!(same.starts_with("장애인\n내 정보: 장애 없음\n"), "{same}");
        for (title, codes, lines) in [
            (
                "노인 및 장애인 이동 지원",
                ["disabled"].as_slice(),
                "어르신, 장애인\n장애인\n",
            ),
            (
                "장애인가정 출산지원금",
                &["childbirth_adoption"],
                "장애인, 임신·출산 가정\n출산·입양 가정\n",
            ),
            (
                "장애인 요금 감면",
                &["disabled", "veteran"],
                "장애인\n장애인, 보훈 대상자·가족\n",
            ),
            (
                "장애인 의료비 지원",
                &["patient"],
                "장애인\n질병이 있는 분\n",
            ),
        ] {
            let detail = shown(title, None, codes);
            assert!(detail.starts_with(lines), "{detail}");
        }
        // The classifier names a group the text names.
        let tier = Tier::parse("disability_only", None);
        let detail = shown("노인 및 장애인 이동 지원", tier, &["patient"]);
        assert!(
            detail.starts_with("어르신, 장애인\n질병이 있는 분\n"),
            "{detail}"
        );
    }

    /// The reference day is named only where a year could change the answer,
    /// and a band widened for service says nothing to those inside anyway.
    #[test]
    fn an_age_row_asks_only_what_could_change_it() {
        let year = mazimi_core::seoul_year(chrono::Utc::now());
        let age = |age: i32, bounds, overrides: &[&CodeOverride]| {
            let p = program("policy", None, None, bounds);
            let mut profile = saved(&input(year - age, "busan", None, None));
            profile.birth_date = chrono::NaiveDate::from_ymd_opt(year - age, 1, 1);
            let card = assess_with_overrides(&p, None, Some(&profile), None, None, overrides, None);
            row(&card, "연령")
        };
        let day = "공고의 나이 기준일을 확인해 주세요";
        assert!(!age(27, (Some(65), None), &[]).1.contains(day));
        assert!(age(64, (Some(65), None), &[]).1.contains(day));
        assert!(age(35, (Some(19), Some(34)), &[]).1.contains(day));
        // 03163bd8: 18~34, up to 39 with service.
        let wider: CodeOverride = serde_json::from_value(json!({
            "target": "S-age", "action": "widen", "check_kind": "military_service",
            "replacement": {"field": "age", "op": "between", "value": [18, 39]},
            "evidence": "군 경력자는 복무기간에 비례하여 참여 제한 연령을 연동하여 적용"
        }))
        .unwrap();
        let service = |years| age(years, (Some(18), Some(34)), &[&wider]);
        assert_eq!(service(29), is("pass", "만 18~34세\n내 정보: 만 29세"));
        assert!(service(37).1.contains("병역 조건 확인이 필요해요"));
    }

    /// A long region list names the person's own first, on their screen only.
    #[test]
    fn a_long_place_list_shows_the_persons_own() {
        let mut p = program("policy", Some(vec!["gyeonggi"]), None, (None, None));
        let codes = [
            "41150", "41210", "41220", "41250", "41310", "41360", "41370", "41390", "41410",
            "41430", "41450", "41480",
        ];
        p.region_districts = Some(codes.map(str::to_owned).to_vec());
        let mut profile = saved(&input(2000, "gyeonggi", None, None));
        profile.city_code = Some("41480".into());
        let card = assess(&p, None, Some(&profile), None, None);
        let (status, shown) = row(&card, "지역");
        assert_eq!(status, "pass");
        assert!(shown.starts_with("경기 파주시·"), "{shown}");
        let region = card.checks.iter().find(|c| c.label == "지역").unwrap();
        assert!(!region.detail().contains("파주시"), "{}", region.detail());
    }

    /// An OR group is one row that lists the ways in; a way that fails is
    /// not a failed condition, and a passed group shows the way that did.
    #[test]
    fn an_or_group_is_one_row() {
        let p = program("policy", Some(vec!["busan"]), None, (None, None));
        let hard = rule(Some(json!({"all": [{"any": [
            {"field": "employment_status", "op": "in", "value": ["unemployed", "preparing"]},
            {"field": "has_disability", "op": "is_true"},
            {"field": "children_count", "op": "gte", "value": 2}
        ]}]})));
        let asks = "다음 중 하나: 미취업, 취업 준비, 장애인, 자녀 2명 이상";
        let mut profile = saved(&input(2000, "busan", None, None));
        profile.employment_status = Some("employed".into());
        let card = |profile: &UserProfile| {
            row(
                &assess(&p, None, Some(profile), None, hard.as_ref()),
                "지원 대상",
            )
        };
        // The app asks neither open way: the notice settles them.
        assert_eq!(
            card(&profile),
            is("unknown", &format!("{asks}\n공고에서 확인해 주세요"))
        );
        profile.has_disability = Some(true);
        assert_eq!(
            card(&profile),
            is("pass", &format!("{asks}\n내 정보: 장애인"))
        );
        profile.has_disability = Some(false);
        profile.children_count = Some(0);
        assert_eq!(
            card(&profile),
            is(
                "fail",
                &format!(
                    "{asks}\n내 정보: 재직, 장애 없음, 자녀 없음\n내 정보가 다르면 수정해 주세요"
                )
            )
        );
    }

    /// Two required conditions of one label keep both texts, whichever failed
    /// (production, 2026-12-24: "장애인" was lost from a row it had failed).
    #[test]
    fn a_failed_condition_is_never_dropped_from_its_row() {
        let mut p = program("policy", Some(vec!["busan"]), None, (None, None));
        p.title = "장애인 가구 지원".into();
        p.summary = Some("장애인만 신청할 수 있어요".into());
        let hard = rule(Some(json!({"all": [
            {"field": "has_disability", "op": "is_true"},
            {"any": [
                {"field": "is_multicultural_family", "op": "is_true"},
                {"field": "homeless_household", "op": "is_true"}
            ]}
        ]})));
        let mut profile = saved(&input(2000, "busan", None, None));
        profile.has_disability = Some(false);
        profile.is_multicultural_family = Some(true);
        let card = assess(&p, None, Some(&profile), None, hard.as_ref());
        let (status, detail) = row(&card, "지원 대상");
        assert_eq!(status, "fail");
        assert!(
            detail.starts_with("장애인\n다음 중 하나: 다문화가족, 무주택 세대\n"),
            "{detail}"
        );
    }

    /// Age, income and conditions of the same label.
    #[test]
    fn ages_incomes_and_same_label_conditions_read_as_one_row_each() {
        let mut p = program("policy", Some(vec!["busan"]), None, (Some(19), Some(34)));
        p.normalized_payload = Some(json!({"income_median_bands": ["0-50"]}));
        p.raw_payload = Some(json!({"지원대상": "기준 중위소득 50% 이하 청년"}));
        let hard = rule(Some(json!({"all": [
            {"field": "region_code", "op": "eq", "value": "busan"},
            {"field": "target_group", "op": "in", "value": ["farmer", "fisher"], "severity": "label"},
            {"field": "gender", "op": "eq", "value": "female", "severity": "label"}
        ]})));
        let year = mazimi_core::seoul_year(chrono::Utc::now());
        let mut profile = saved(&input(year - 25, "busan", None, None));
        let card = assess(&p, None, Some(&profile), None, hard.as_ref());
        assert_eq!(row(&card, "지역"), is("pass", "부산\n내 정보: 부산"));
        assert_eq!(
            row(&card, "연령"),
            is("pass", &format!("만 19~34세\n내 정보: {}년생", year - 25))
        );
        assert_eq!(
            row(&card, "소득"),
            is(
                "unknown",
                "기준 중위소득 50% 이하\n소득 구간을 입력해 주세요"
            )
        );
        assert_eq!(
            row(&card, "지원 대상"),
            is("unknown", "농업인·어업인\n공고에서 확인해 주세요")
        );
        assert_eq!(
            row(&card, "성별"),
            is("unknown", "여성\n공고에서 확인해 주세요")
        );
        // The year alone cannot settle the edge: the birthday can.
        profile.birth_year = Some(year - 35);
        profile.income_median_band = Some("le120".into());
        let card = assess(&p, None, Some(&profile), None, hard.as_ref());
        assert_eq!(
            row(&card, "연령"),
            is(
                "unknown",
                &format!(
                    "만 19~34세\n내 정보: {}년생\n생년월일을 입력해 주세요",
                    year - 35
                )
            )
        );
        assert_eq!(
            row(&card, "소득"),
            is(
                "fail",
                "기준 중위소득 50% 이하\n내 정보: 기준 중위소득 100~120%\n내 정보가 다르면 수정해 주세요"
            )
        );
    }
}
