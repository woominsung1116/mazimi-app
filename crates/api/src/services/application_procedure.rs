//! The detail page's 신청 방법 (Figma 34065:11144) and 신청 진행 단계
//! (34065:10997), from the programme's own fields and the user's records.
//!
//! [`derive`] assembles the Figma 신청 방법 body: the organisation, the
//! "전화 문의 / 방문 신청 / 온라인 신청" lines, the application period, then
//! the notice's own procedure steps ([`mazimi_core::application_procedure`]).
//! A line or step exists only when a field states it.
//! [`progress`] reads what is recorded for one user; the stage states come
//! from the single function [`mazimi_core::application_procedure::stages`].
use super::application_destination;
use super::application_policy::ApplicationPolicy;
use super::application_workflow;
use chrono::NaiveDate;
use mazimi_core::application_procedure::{
    self as procedure, Progress, StageView, Step, Submission,
};
use mazimi_core::models::Program;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

/// One "label : value" line of the Figma body text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub label: &'static str,
    pub value: Option<String>,
    /// A checked public HTTPS link for the value.
    pub url: Option<String>,
    pub source: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ApplicationProcedure {
    /// The body's organisation line (Figma "서울주거포털").
    pub organization: Option<String>,
    pub lines: Vec<Line>,
    pub intro: Option<String>,
    pub steps: Vec<Step>,
    pub ordered: bool,
}

/// Longest upstream text copied into a line or the organisation (characters).
const RAW_TEXT_MAX_CHARS: usize = 300;

fn raw_whole<'a>(program: &'a Program, path: &[&str]) -> Option<&'a str> {
    let mut value = program.raw_payload.as_ref()?;
    for key in path {
        value = value.get(key)?;
    }
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// The same, cut at [`RAW_TEXT_MAX_CHARS`].
fn raw<'a>(program: &'a Program, path: &[&str]) -> Option<&'a str> {
    let text = raw_whole(program, path)?;
    Some(match text.char_indices().nth(RAW_TEXT_MAX_CHARS) {
        Some((at, _)) => &text[..at],
        None => text,
    })
}

/// Longest application text read into steps (characters); a longer one is
/// cut, never in the middle of the lines every notice has.
const METHOD_TEXT_MAX_CHARS: usize = 4_000;

/// The notice's own application text and the field it is in. 보조금24: the
/// serviceDetail row's 신청방법 (the list's is channel codes); elsewhere the
/// collected method. The one text the steps, the documents and the
/// assistant's passages are read from.
pub fn method_text(program: &Program) -> Option<(&str, &'static str)> {
    let detail = (program.source_type == "gov_benefits")
        .then(|| {
            program
                .raw_payload
                .as_ref()?
                .pointer("/detail/신청방법")?
                .as_str()
        })
        .flatten()
        .map(|text| (text, "serviceDetail.신청방법"));
    let collected = program.application_method.as_deref().map(|text| {
        let source = if program.source_type == "youth_center" {
            "plcyAplyMthdCn"
        } else {
            "application_method"
        };
        (text, source)
    });
    [detail, collected]
        .into_iter()
        .flatten()
        .map(|(text, source)| (text.trim(), source))
        .find(|(text, _)| !text.is_empty())
        .map(|(text, source)| {
            let end = text
                .char_indices()
                .nth(METHOD_TEXT_MAX_CHARS)
                .map_or(text.len(), |(at, _)| at);
            (&text[..end], source)
        })
}

/// Where the online line says to apply: (site name, link, source field). The
/// site the source's field names, 정부24 when the source's own code says so,
/// else the page's application link. A page that only describes the
/// programme is not a place to apply and gives no name.
///
/// A link opens the named site only through an address the link resolver
/// vetted: the page's own destination, or the checked form of the named
/// address.
fn online_sites(
    program: &Program,
    policy: &ApplicationPolicy,
) -> Vec<(String, Option<String>, &'static str)> {
    let destination = policy.destination.as_ref();
    let link = |host: &str| {
        destination
            .into_iter()
            .chain(policy.notice_destination.as_ref())
            .map(|d| &d.url)
            .chain(policy.resources.site.as_ref())
            .find(|url| application_destination::leads_to(url, host))
            .cloned()
    };
    let field = |path: &[&str], source| {
        let site = application_destination::named_site(raw(program, path)?)?;
        Some((site, source))
    };
    let named = field(&["detail", "온라인신청사이트URL"], "온라인신청사이트URL")
        .or_else(|| field(&["aplyUrlAddr"], "aplyUrlAddr"));
    // "정부24온라인신청" is 보조금24's code for an application on 정부24; other
    // sources write it too.
    let gov24 = [
        program.application_method.as_deref(),
        method_text(program).map(|(text, _)| text),
    ]
    .into_iter()
    .flatten()
    .any(|text| text.replace(' ', "").contains("정부24온라인신청"))
    .then(|| application_destination::named_site("www.gov.kr"))
    .flatten()
    .map(|site| (site, "application_method"));
    let mut sites: Vec<(String, Option<String>, &'static str)> = Vec::new();
    for (site, source) in named.into_iter().chain(gov24) {
        if !sites.iter().any(|(name, _, _)| *name == site.name) {
            sites.push((site.name, link(&site.host), source));
        }
    }
    if sites.is_empty() {
        sites.extend(
            destination
                .filter(|d| {
                    matches!(d.kind, "application" | "login_required")
                        // 복지로's own catalogue says "인터넷" of its own pages.
                        || matches!(
                            program.source_type.as_str(),
                            "local_welfare" | "national_welfare"
                        )
                })
                .map(|d| {
                    (
                        application_destination::site_name(d),
                        Some(d.url.clone()),
                        "destination",
                    )
                }),
        );
    }
    sites
}

/// 보조금24's 전화문의 ("부서/번호||부서/번호") as text: a comma between
/// contacts, without the form's empty numbers ("-", "0", "()") and a part
/// written twice. As many whole contacts as [`RAW_TEXT_MAX_CHARS`] holds,
/// the first in any case.
fn contacts(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut length = 0;
    for entry in text.split("||") {
        let mut parts: Vec<&str> = Vec::new();
        for part in entry.split('/').map(str::trim) {
            let filled = part.chars().any(char::is_alphabetic)
                || part.chars().filter(char::is_ascii_digit).count() >= 3;
            if filled && !parts.contains(&part) {
                parts.push(part);
            }
        }
        let entry = parts.join(" ");
        if !entry.is_empty() && !out.contains(&entry) {
            length += entry.chars().count();
            if !out.is_empty() && length > RAW_TEXT_MAX_CHARS {
                break;
            }
            length += ", ".len();
            out.push(entry);
        }
    }
    out.join(", ")
}

/// Letters and digits only, an address without its scheme and "www.": how
/// two statements of one thing are compared.
fn bare(text: &str) -> String {
    text.to_lowercase()
        .replace("https://", "")
        .replace("http://", "")
        .replace("www.", "")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

fn shown(day: NaiveDate) -> String {
    day.format("%Y.%m.%d").to_string()
}

/// 온통청년's own period (`aplyYmd`) of a row that shows no date, because
/// nothing confirms its 31 December as a deadline: the source's days as text.
/// Not a business year, which is no time to apply in, nor one that is over.
fn unconfirmed_period(program: &Program, today: NaiveDate) -> Option<String> {
    let payload = program.raw_payload.as_ref()?;
    let (start, end) = raw(program, &["aplyYmd"])?.split_once('~')?;
    let day = |text: &str| NaiveDate::parse_from_str(text.trim(), "%Y%m%d").ok();
    let (start, end) = (day(start)?, day(end)?);
    let business = mazimi_core::intake::stated_business_period(payload);
    (end >= today && !mazimi_core::intake::is_business_period(start, end, business))
        .then(|| format!("{} ~ {}", shown(start), shown(end)))
}

/// `text` without the list symbols its lines and items open with. Every word,
/// number, line break and "※" remark inside a line stays.
pub(super) fn unmarked(text: &str) -> String {
    use mazimi_core::display_text::{inline_jamo, inline_symbol, without_symbols};
    let line = |line: &str| {
        let line = without_symbols(line);
        let mut out = String::new();
        for (at, c) in line.char_indices() {
            if !(inline_symbol(c) && c != '※' || inline_jamo(line, at)) {
                out.push(c);
                continue;
            }
            // "A / ○ B" has its divider already.
            out.truncate(out.trim_end().len());
            out.push_str(if out.ends_with(['/', ',']) { "" } else { " ·" });
            if !line[at + c.len_utf8()..].starts_with(char::is_whitespace) {
                out.push(' ');
            }
        }
        out
    };
    text.lines().map(line).collect::<Vec<_>>().join("\n")
}

/// The application window: the stored dates, else the source's own text.
fn period(program: &Program) -> Option<(String, &'static str)> {
    if let Some(round) = mazimi_core::scholarship::for_program(program) {
        return Some((round.period.clone(), "reviewed_period"));
    }
    let start = program.application_start_at.map(mazimi_core::seoul_date);
    // An intake that closes at midnight ends on the day before.
    let end = program.application_end_at.or(program.deadline_at);
    match (start, end.map(mazimi_core::deadline_date)) {
        (Some(start), Some(end)) => Some((
            format!("{} ~ {}", shown(start), shown(end)),
            "application_period",
        )),
        (None, Some(end)) => Some((format!("~ {}", shown(end)), "application_period")),
        (Some(start), None) => Some((format!("{} ~", shown(start)), "application_period")),
        (None, None) if program.source_type == "youth_center" => {
            let today = mazimi_core::seoul_date(chrono::Utc::now());
            unconfirmed_period(program, today).map(|text| (text, "aplyYmd"))
        }
        (None, None) => raw(program, &["신청기한"])
            // "신청기간" alone is the field's name typed into it.
            .filter(|t| {
                let word: String = t.split_whitespace().collect();
                !mazimi_core::display_text::says_nothing(&word)
                    && !matches!(word.as_str(), "신청기간" | "신청기한")
            })
            .map(|t| (unmarked(t), "신청기한")),
    }
}

/// 신청 방법 of one programme. `policy` is the detail page's own policy, so
/// the online line links only where the 신청하기 button does.
pub fn derive(program: &Program, policy: &ApplicationPolicy) -> ApplicationProcedure {
    let screening_source = if program.source_type == "youth_center" {
        "srngMthdCn"
    } else {
        "screening_method"
    };
    // An enumerated channel list ("기타 온라인신청||방문신청") is never a
    // procedure.
    let method = method_text(program).filter(|(m, _)| !application_workflow::enumerated_only(m));
    let screening = program
        .screening_method
        .as_deref()
        .map(|s| (s, screening_source));
    // 복지로 중앙: the detail API's stage list (worker sources/national_welfare.rs).
    let listed: Vec<(Option<&str>, &str)> = program
        .raw_payload
        .as_ref()
        .and_then(|raw| raw.pointer("/detail/applmetList"))
        .and_then(Value::as_array)
        .map(|entries| {
            entries
                .iter()
                .filter_map(|e| {
                    Some((
                        e.get("stage").and_then(Value::as_str),
                        e.get("text")?.as_str()?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    let steps = if listed.is_empty() {
        procedure::procedure_steps(method, screening)
    } else {
        procedure::listed_stages(&listed, "applmetList")
    };

    let mut lines = Vec::new();
    if let Some(round) = mazimi_core::scholarship::for_program(program) {
        for notice in &round.notices {
            if let Some(d) = application_destination::resolve(Some(&notice.url)) {
                lines.push(Line {
                    label: "모집 공고",
                    value: Some(notice.label.clone()),
                    url: Some(d.url),
                    source: "reviewed_notice",
                });
            }
        }
    }
    let contact = raw_whole(program, &["전화문의"])
        .map(|t| (contacts(t), "전화문의"))
        .filter(|(text, _)| !text.is_empty())
        .or_else(|| raw(program, &["rprsCtadr"]).map(|t| (t.to_owned(), "rprsCtadr")))
        // "주소지 관할 보건소 -" has an office and no number; "0" and "()"
        // have neither.
        .map(|(t, source)| (t.trim_end_matches([' ', '-']).to_owned(), source))
        .filter(|(t, _)| {
            t.chars().any(char::is_alphabetic)
                || t.chars().filter(char::is_ascii_digit).count() >= 3
        });
    if let Some((value, source)) = contact {
        lines.push(Line {
            label: "전화 문의",
            value: Some(value),
            url: None,
            source,
        });
    }
    let online_sites = online_sites(program, policy);
    let office = raw(program, &["접수기관"])
        .map(|t| (t, "접수기관"))
        .or_else(|| raw(program, &["detail", "접수기관명"]).map(|t| (t, "접수기관명")));
    // Whether the notice's own steps say that one applies online.
    let told_online = {
        let text: Vec<&str> = steps
            .steps
            .iter()
            .flat_map(|s| [Some(s.title.as_str()), s.detail.as_deref()])
            .chain([steps.intro.as_deref()])
            .flatten()
            .collect();
        application_workflow::classify_stated(None, Some(&text.join("\n"))).accepts_online()
    };
    for channel in &policy.workflow.channels {
        let Some(label) = channel_label(channel.id) else {
            continue;
        };
        if channel.id == "online" && !online_sites.is_empty() {
            lines.extend(online_sites.iter().map(|(name, url, source)| Line {
                label,
                value: Some(name.clone()),
                url: url.clone(),
                source,
            }));
            continue;
        }
        let (value, url, source) = match channel.id {
            "visit" => match office {
                Some((name, source)) => (Some(unmarked(name)), None, source),
                None => (None, None, "application_method"),
            },
            _ => (None, None, "application_method"),
        };
        // The notice's own steps usually say how; a bare channel name would repeat them.
        if steps.steps.is_empty() || value.is_some() || (channel.id == "online" && !told_online) {
            lines.push(Line {
                label,
                value,
                url,
                source,
            });
        }
    }
    if !policy.workflow.no_application_required {
        if let Some((value, source)) = period(program) {
            lines.push(Line {
                label: "신청 기간",
                value: Some(value),
                url: None,
                source,
            });
        }
    }
    let organization = raw(program, &["operInstCdNm"])
        .or_else(|| raw(program, &["bizChrDeptNm"]))
        .map(str::to_owned)
        .or_else(
            || match (raw(program, &["jurMnofNm"]), raw(program, &["jurOrgNm"])) {
                (Some(ministry), Some(office)) => Some(format!("{ministry} {office}")),
                (ministry, office) => ministry.or(office).map(str::to_owned),
            },
        );
    // A step that only names a channel ("온라인신청") says what a line, read
    // off another field, already says. What the notice writes under that name
    // (site, menu path, papers to bring) stays, unless a line shows it too.
    let on_a_line = |text: &str| {
        let text = bare(text);
        lines.iter().any(|line| {
            line.value
                .as_deref()
                .is_some_and(|v| bare(v).contains(&text))
                || line.url.as_deref().is_some_and(|url| bare(url) == text)
        })
    };
    let stated = |step: &Step| {
        application_workflow::enumerated_only(&step.title)
            && application_workflow::classify(Some(&step.title))
                .channels
                .iter()
                .all(|c| {
                    channel_label(c.id).is_some_and(|l| lines.iter().any(|line| line.label == l))
                })
            && step
                .detail
                .as_deref()
                .is_none_or(|detail| detail.split(" · ").all(on_a_line))
    };
    let steps_kept: Vec<Step> = steps.steps.into_iter().filter(|s| !stated(s)).collect();
    ApplicationProcedure {
        organization,
        intro: steps.intro,
        ordered: steps.ordered,
        steps: steps_kept,
        lines,
    }
}

impl ApplicationProcedure {
    /// The body as text lines, each with the field it was read from: the
    /// contact and channel lines, the intro, then the steps. The checklist's
    /// procedure task and the assistant's passages say these words, so they
    /// say what the detail page shows. The application period is left out:
    /// both state it from the intake dates.
    pub fn text_lines(&self) -> Vec<(String, &'static str)> {
        let lines = self
            .lines
            .iter()
            .filter(|line| !PERIOD_SOURCES.contains(&line.source))
            .map(|line| {
                let text = match &line.value {
                    Some(value) => format!("{}: {value}", line.label),
                    None => line.label.to_owned(),
                };
                (text, line.source)
            });
        let source = self
            .steps
            .first()
            .map_or("application_method", |s| s.source);
        // One word over the steps ("우편접수") says nothing as a line alone.
        let intro = self
            .intro
            .iter()
            .filter(|intro| intro.contains(char::is_whitespace))
            .map(|intro| (intro.clone(), source));
        let steps = self.steps.iter().map(|step| {
            let text = match &step.detail {
                // A title that is a whole sentence takes no colon.
                Some(detail) if step.title.ends_with(['.', '!', '?']) => {
                    format!("{} {detail}", step.title)
                }
                Some(detail) => format!("{}: {detail}", step.title),
                None => step.title.clone(),
            };
            (text, step.source)
        });
        lines.chain(intro).chain(steps).collect()
    }
}

/// Sources of the application period line ([`period`]).
const PERIOD_SOURCES: &[&str] = &[
    "reviewed_period",
    "application_period",
    "신청기한",
    "aplyYmd",
];

/// The 신청 방법 line label of a channel; `None` for one without a line.
fn channel_label(id: &str) -> Option<&'static str> {
    Some(match id {
        "online" => "온라인 신청",
        "visit" => "방문 신청",
        "postal" => "우편 신청",
        "email" => "이메일 신청",
        "phone" => "전화 신청",
        "fax" => "팩스 신청",
        "mobile" => "앱 신청",
        _ => return None,
    })
}

/// The checklist's document tasks: listed documents, or the one "check the
/// documents" task when none are listed.
fn is_document_task(id: &str) -> bool {
    id.starts_with("document:") || id == "documents:confirm"
}

/// What is recorded for `user` and `program`; `None` when no such programme
/// exists. Reads only: the checklist (`application_preparations`; the
/// current plan's tasks, or the stored ticks of a closed programme), the
/// handoff and report (`application_journeys`), the user's own status
/// (`user_program_states`), and the latest connector submission
/// (`application_submissions`). A signed-in viewer of the detail page has
/// found the programme. Database errors are returned, never read as "no
/// progress".
pub async fn progress(
    connection: &mut sqlx::PgConnection,
    user: Uuid,
    program: Uuid,
) -> Result<Option<Progress>, super::application_preparation::Error> {
    let db = crate::errors::internal_error;
    // A withheld source's row (금융 콘텐츠 운영 E안) is not found, as on the
    // detail page.
    let exists: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS(SELECT 1 FROM programs WHERE id=$1 AND NOT {})",
        mazimi_core::withheld::withheld_sql("programs")
    ))
    .bind(program)
    .fetch_one(&mut *connection)
    .await
    .map_err(db)?;
    if !exists {
        return Ok(None);
    }
    let mut p = Progress {
        discovered: true,
        ..Default::default()
    };
    match super::application_preparation::load_on(connection, user, program).await {
        Ok(plan) => {
            let done = |id: &str| plan.completed_tasks.iter().any(|t| t == id);
            p.eligibility_confirmed = done("eligibility");
            let documents: Vec<&str> = plan
                .tasks
                .iter()
                .map(|t| t.id.as_str())
                .filter(|id| is_document_task(id))
                .collect();
            p.documents_total = documents.len();
            p.documents_done = documents.iter().filter(|id| done(id)).count();
            p.documents_not_required = documents.is_empty();
        }
        // Closed or not yet open: no current plan, but the user's ticks stand.
        Err((status, _)) if status == axum::http::StatusCode::NOT_FOUND => {
            let ticked: Option<Vec<String>> = sqlx::query_scalar(
                "SELECT completed_tasks FROM application_preparations WHERE user_id=$1 AND program_id=$2",
            )
            .bind(user)
            .bind(program)
            .fetch_optional(&mut *connection)
            .await
            .map_err(db)?;
            let ticked = ticked.unwrap_or_default();
            p.eligibility_confirmed = ticked.iter().any(|t| t == "eligibility");
            p.documents_done = ticked.iter().filter(|t| is_document_task(t)).count();
        }
        Err(error) => return Err(error),
    }
    let journey: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT outcome, receipt_reference FROM application_journeys WHERE user_id=$1 AND program_id=$2",
    )
    .bind(user)
    .bind(program)
    .fetch_optional(&mut *connection)
    .await
    .map_err(db)?;
    let state: Option<String> = sqlx::query_scalar(
        "SELECT state FROM user_program_states WHERE user_id=$1 AND program_id=$2",
    )
    .bind(user)
    .bind(program)
    .fetch_optional(&mut *connection)
    .await
    .map_err(db)?;
    let submission: Option<String> = sqlx::query_scalar(
        "SELECT state FROM application_submissions WHERE user_id=$1 AND program_id=$2 ORDER BY updated_at DESC LIMIT 1",
    )
    .bind(user)
    .bind(program)
    .fetch_optional(&mut *connection)
    .await
    .map_err(db)?;
    p.handed_off = journey.is_some();
    p.reported_applied = journey
        .as_ref()
        .is_some_and(|(outcome, receipt)| outcome == "reported_applied" || receipt.is_some())
        || matches!(state.as_deref(), Some("applied" | "waiting" | "received"));
    p.preparing = state.as_deref() == Some("applying");
    p.submission = submission.as_deref().and_then(Submission::parse);
    Ok(Some(p))
}

/// The stepper of a guest: every stage ahead, 발견 highlighted.
pub fn guest_stages() -> Vec<StageView> {
    procedure::stages(&Progress::default())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::services::application_policy::with_resources;
    use serde_json::json;

    pub(crate) fn program(source_type: &str, fields: Value) -> Program {
        let now = chrono::Utc::now();
        let mut base = json!({
            "id": Uuid::nil(), "program_type": "policy", "source_type": source_type,
            "title": "t", "program_status": "active", "is_active": true,
            "created_at": now, "updated_at": now
        });
        base.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let mut p: Program = serde_json::from_value(base.clone()).unwrap();
        // raw_payload is skip_serializing but deserializes; set it explicitly.
        p.raw_payload = base.get("raw_payload").cloned();
        p
    }

    fn derived(p: &Program) -> ApplicationProcedure {
        derive(p, &with_resources(p, Default::default()))
    }

    fn line<'a>(d: &'a ApplicationProcedure, label: &str) -> Option<&'a Line> {
        d.lines.iter().find(|l| l.label == label)
    }

    /// 보조금24 기장군 청년 면접수당 지원 (svcId 340000000130), production row.
    fn gijang() -> Program {
        program(
            "gov_benefits",
            json!({
                "title": "기장군 청년 면접수당 지원",
                "official_url": "https://plus.gov.kr/portal/benefitV2/benefitTotalSrvcList/benefitSrvcDtl?svcSeq=2128527&bnefType=all&svcId=340000000130",
                "application_method": "기타 온라인신청",
                "application_start_at": "2026-02-01T15:00:00Z",
                "application_end_at": "2026-12-10T14:59:59Z",
                "raw_payload": {
                    "detail": {
                        "구비서류": "1. [행정정보 공동이용 사전동의서] 또는 [주민등록표 등초본, 건강보험자격득실확인서] 중 선택\r\n2. 사실증명(사업자등록사실여부)\r\n3. 채용공고\r\n4. 면접확인서 및 증빙자료\r\n5. 통장사본 등",
                        "온라인신청사이트URL": "https://www.gijang.go.kr/index.gijang?menuCd=DOM_000000104009011001&amp;cpath="
                    },
                    "신청기한": "2026.02.02~2026.12.10",
                    "신청방법": "기타 온라인신청",
                    "전화문의": "기장군청 일자리경제과/051-709-4395",
                    "선정기준": null,
                    "접수기관": null
                }
            }),
        )
    }

    #[test]
    fn gijang_shows_its_contact_site_and_period_and_no_invented_steps() {
        let d = derived(&gijang());
        assert_eq!(
            d.lines,
            [
                Line {
                    label: "전화 문의",
                    value: Some("기장군청 일자리경제과 051-709-4395".into()),
                    url: None,
                    source: "전화문의"
                },
                Line {
                    label: "온라인 신청",
                    value: Some("gijang.go.kr".into()),
                    url: None,
                    source: "온라인신청사이트URL"
                },
                Line {
                    label: "신청 기간",
                    value: Some("2026.02.02 ~ 2026.12.10".into()),
                    url: None,
                    source: "application_period"
                },
            ]
        );
        // "기타 온라인신청" is a channel code, not a procedure: no 심사, no 지급.
        assert!(d.steps.is_empty());
        assert_eq!(d.organization, None);
    }

    #[test]
    fn a_period_that_names_only_its_field_is_no_line() {
        for (stated, shown) in [
            ("신청 기간", false),
            ("-", false),
            ("상시신청", true),
            ("신청 기한: 매월 말", true),
        ] {
            let mut program = gijang();
            program.application_start_at = None;
            program.application_end_at = None;
            program.deadline_at = None;
            program.raw_payload.as_mut().unwrap()["신청기한"] = stated.into();
            assert_eq!(period(&program).is_some(), shown, "{stated}");
        }
    }

    /// k-뉴딜 아카데미 (5eec1af3): open to 31 December, which nothing confirms.
    #[test]
    fn a_period_without_a_confirmed_end_is_the_sources_text() {
        let text = |period: &str, business: [&str; 2], today: &str| {
            let mut p = gijang();
            p.source_type = "youth_center".into();
            p.raw_payload = Some(json!({"aplyYmd": period,
                "bizPrdBgngYmd": business[0], "bizPrdEndYmd": business[1]}));
            unconfirmed_period(&p, today.parse().unwrap())
        };
        let none = ["        ", "        "];
        let shown = Some("2026.07.07 ~ 2026.12.31".to_owned());
        let period = "20260707 ~ 20261231";
        assert_eq!(text(period, none, "2026-12-31"), shown);
        assert_eq!(text(period, none, "2027-01-01"), None);
        // The project's own year is no time to apply in.
        assert_eq!(text(period, ["20260707", "20261231"], "2026-12-31"), None);
        assert_eq!(text("20260101 ~ 20261231", none, "2026-12-31"), None);
        assert_eq!(text("", none, "2026-12-31"), None);
    }

    /// d16c82f7, 6b8a4ef2: values that open with a list symbol.
    #[test]
    fn a_line_shows_no_list_symbol() {
        for (stated, shown) in [
            (
                "○ 보증연계 : 선착순○ 투자연계 : 선착순",
                "보증연계 : 선착순 · 투자연계 : 선착순",
            ),
            (
                "ㅁ(상반기) 1월\nㅁ(하반기) 6월",
                "(상반기) 1월\n(하반기) 6월",
            ),
            ("1. 상반기 2월", "1. 상반기 2월"),
            ("○ 1차: 3월 / ○ 2차: 9월", "1차: 3월 / 2차: 9월"),
            (
                "매년 2월. ~ 3월. ※ 변동 가능",
                "매년 2월. ~ 3월. ※ 변동 가능",
            ),
            ("매년 1월 ~ 2월", "매년 1월 ~ 2월"),
        ] {
            assert_eq!(unmarked(stated), shown);
        }
    }

    /// 73 rows list more offices than the line holds; 34 of them ended in the
    /// middle of a number.
    #[test]
    fn a_long_list_of_contacts_ends_after_a_whole_one() {
        let one = |n: usize| format!("{n}동 주민센터/02-2620-{:04}", 4000 + n);
        let many: Vec<String> = (1..40).map(one).collect();
        let mut p = gijang();
        p.raw_payload.as_mut().unwrap()["전화문의"] = many.join("||").into();
        let line = derived(&p).lines.remove(0).value.unwrap();
        assert!(line.chars().count() <= RAW_TEXT_MAX_CHARS);
        let entries: Vec<&str> = line.split(", ").collect();
        assert!(entries.len() > 10);
        for (at, entry) in entries.iter().enumerate() {
            assert_eq!(*entry, one(at + 1).replace('/', " "));
        }
        // 9817d3fb, the whole list: sixteen offices in 299 characters.
        let sixteen = "중구청/051-600-4355||서구청/051-240-4357||동구청/051-440-4354||영도구청/051-419-4381||부산진구청/051-605-4365||동래구청/051-550-4356||남구청/051-607-4355||북구청/051-309-4371||해운대구청/051-749-4355||사하구청/051-220-5664||금정구청/051-519-4364||강서구청/051-970-4394||연제구청/051-665-4364||수영구청/051-610-4351||사상구청/051-310-4364||기장군청/051-709-4654";
        let shown = sixteen.replace("||", ", ").replace('/', " ");
        assert_eq!(contacts(sixteen), shown);
        // One contact that is longer by itself stays whole.
        let long = format!("{}/02-120", "가".repeat(RAW_TEXT_MAX_CHARS));
        assert!(contacts(&long).ends_with("02-120"));
    }

    /// An intake that closes at midnight ends on the day before, as the
    /// deadline field says (청년내일저축계좌: 5월 20일 마감).
    #[test]
    fn a_period_that_closes_at_midnight_ends_the_day_before() {
        let mut p = gijang();
        for (start, end, shown) in [
            (
                Some("2026-05-03T15:00:00Z"),
                "2026-05-20T15:00:00Z",
                "2026.05.04 ~ 2026.05.20",
            ),
            (None, "2023-12-31T15:00:00Z", "~ 2023.12.31"),
            (None, "2026-10-16T09:30:00Z", "~ 2026.10.16"),
        ] {
            p.application_start_at = start.map(|at| at.parse().unwrap());
            p.application_end_at = Some(end.parse().unwrap());
            let d = derived(&p);
            assert_eq!(line(&d, "신청 기간").unwrap().value.as_deref(), Some(shown));
        }
    }

    #[test]
    fn contacts_read_as_text_without_the_forms_empty_parts() {
        for (field, shown) in [
            (
                "국가보훈부 보훈상담센터/1577-0606||주소지 관할 보훈지(방)청/1577-0606",
                "국가보훈부 보훈상담센터 1577-0606, 주소지 관할 보훈지(방)청 1577-0606",
            ),
            (
                "여성긴급전화/1366||지자체 담당부서/120",
                "여성긴급전화 1366, 지자체 담당부서 120",
            ),
            ("해당지역 시군구청/-", "해당지역 시군구청"),
            ("해당지역 보건소/해당지역 보건소", "해당지역 보건소"),
            ("-/0", ""),
        ] {
            assert_eq!(contacts(field), shown);
        }
    }

    /// Production 2026-11-05: 보조금24's serviceDetail 신청방법 ("온라인신청 /
    /// 기장군청 홈페이지") named the channel the 온라인 신청 line already gives
    /// from 온라인신청사이트URL; the section said it twice. Production
    /// 2026-12-24: dropping the step dropped the notice's instructions with
    /// it, so only a step a line already shows in full goes.
    #[test]
    fn a_step_naming_only_a_stated_channel_is_not_repeated() {
        let mut p = gijang();
        p.raw_payload.as_mut().unwrap()["detail"]["신청방법"] =
            json!("온라인신청: https://www.gijang.go.kr/");
        let d = derived(&p);
        assert!(line(&d, "온라인 신청").is_some());
        assert!(d.steps.is_empty(), "{:?}", d.steps);
        // The name the notice gives the site is on no line.
        p.raw_payload.as_mut().unwrap()["detail"]["신청방법"] =
            json!("온라인신청: 기장군청 홈페이지");
        assert_eq!(
            derived(&p).steps[0].detail.as_deref(),
            Some("기장군청 홈페이지")
        );
        // A step that says more than a channel stays.
        p.raw_payload.as_mut().unwrap()["detail"]["신청방법"] =
            json!("1. 기장군청 홈페이지 접속\n2. 신청서 작성 후 제출");
        assert_eq!(derived(&p).steps.len(), 2);
    }

    /// Production 2026-12-24: 진주시 학자금 이자, 울산 청년가구 주거비. The
    /// site, the menu path and the warning were nowhere on the page.
    #[test]
    fn what_the_notice_writes_under_a_channel_stays() {
        let mut p = gijang();
        p.application_method = Some("기타 온라인신청||방문신청".into());
        let raw = p.raw_payload.as_mut().unwrap();
        raw["접수기관"] = json!("관할 행정복지센터");
        raw["detail"]["신청방법"] = json!(
            "○ 온라인 신청\r\n - 군청 누리집(www.gijang.go.kr) > 청년 > 면접수당\r\n※ 계좌가 바뀌면 반드시 변경 신청\r\n○ 방문 신청 : 관할 행정복지센터"
        );
        let d = derived(&p);
        let text = d
            .text_lines()
            .into_iter()
            .map(|(t, _)| t)
            .collect::<Vec<_>>()
            .join("\n");
        for words in ["누리집(www.gijang.go.kr)", "면접수당", "반드시 변경 신청"] {
            assert!(text.contains(words), "{words}: {text}");
        }
        // The visit step says only what the 방문 신청 line says.
        assert_eq!(d.steps.len(), 1, "{:?}", d.steps);
        assert_eq!(
            line(&d, "방문 신청").unwrap().value.as_deref(),
            Some("관할 행정복지센터")
        );
    }

    /// Production 2026-12-24: 서울 청년수당 and 국가근로장학금 named their own
    /// site without https, and the page said "온라인 신청 : 정부24".
    #[test]
    fn the_online_line_names_the_sources_site_and_never_a_describing_page() {
        let gov = "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/305000000206";
        let row = |codes: &str, site: &str| {
            program(
                "gov_benefits",
                json!({
                    "application_method": codes,
                    "official_url": gov,
                    "raw_payload": {"detail": {"온라인신청사이트URL": site}}
                }),
            )
        };
        let online = |p: &Program| -> Vec<(Option<String>, Option<String>)> {
            derived(p)
                .lines
                .into_iter()
                .filter(|l| l.label == "온라인 신청")
                .map(|l| (l.value, l.url))
                .collect()
        };
        for (site, name) in [
            ("http://youth.seoul.go.kr", "youth.seoul.go.kr"),
            ("www.kosaf.go.kr", "한국장학재단"),
            ("http://apply.jobaba.net/a?b=1&amp;c=2", "apply.jobaba.net"),
            ("www.청양군청소년재단.com", "청양군청소년재단.com"),
        ] {
            assert_eq!(
                online(&row("기타 온라인신청", site)),
                [(Some(name.to_owned()), None)]
            );
        }
        // No site named: the channel alone.
        assert_eq!(online(&row("기타 온라인신청", "")), [(None, None)]);
        // 보조금24's own code names 정부24, beside another site when it names one.
        let on_gov24 = (Some("정부24".to_owned()), Some(gov.to_owned()));
        assert_eq!(online(&row("정부24온라인신청", "")), vec![on_gov24.clone()]);
        assert_eq!(
            online(&row(
                "정부24온라인신청||기타 온라인신청",
                "http://www.bokjiro.go.kr"
            )),
            [(Some("복지로".to_owned()), None), on_gov24]
        );
    }

    /// Production 2026-12-24: 탐라청년출발패키지 writes 보조금24's code in its
    /// method text, and 진도군 a channel its steps do not name.
    #[test]
    fn the_online_line_reads_the_code_in_the_method_text() {
        let row = |codes: &str, text: &str| {
            derived(&program(
                "gov_benefits",
                json!({
                    "application_method": codes,
                    "raw_payload": {"detail": {"신청방법": text}}
                }),
            ))
        };
        let named = row("직접입력", "정부24 온라인신청");
        assert_eq!(
            line(&named, "온라인 신청").unwrap().value.as_deref(),
            Some("정부24")
        );
        // The code list alone says "online": the bare channel stays.
        let silent = row(
            "기타 온라인신청||방문신청",
            "1. 신청서 작성\n2. 읍면사무소에 방문하여 제출",
        );
        assert_eq!(line(&silent, "온라인 신청").unwrap().value, None);
        // The steps say it: no bare line beside them.
        let told = row(
            "기타 온라인신청",
            "1. 재단 홈페이지에서 온라인 신청\n2. 결과 확인",
        );
        assert!(line(&told, "온라인 신청").is_none());
    }

    /// A named site opens through the checked link of that same site only.
    #[test]
    fn a_named_site_links_through_its_checked_address() {
        let p = gijang();
        let policy = |site: &str| {
            with_resources(
                &p,
                crate::services::application_resources::Resources {
                    site: Some(site.into()),
                    ..Default::default()
                },
            )
        };
        let url = "https://www.gijang.go.kr/index.gijang?menuCd=DOM_1";
        assert_eq!(
            line(&derive(&p, &policy(url)), "온라인 신청")
                .unwrap()
                .url
                .as_deref(),
            Some(url)
        );
        let other = derive(&p, &policy("https://www.example.go.kr/apply"));
        assert_eq!(line(&other, "온라인 신청").unwrap().url, None);
    }

    /// The online line links only a vetted address: a site the notice names
    /// is a name, linked only when it is the destination's site. Upstream
    /// text is capped.
    #[test]
    fn the_online_link_is_the_vetted_destination_only() {
        // 기장군: the named site is not the destination (the 보조금24 page).
        let d = derived(&gijang());
        let online = line(&d, "온라인 신청").unwrap();
        assert_eq!(online.value.as_deref(), Some("gijang.go.kr"));
        assert_eq!(online.url, None);
        // The destination is the named site: linked, to the destination's URL.
        let p = program(
            "youth_center",
            json!({
                "application_method": "온라인 신청",
                "official_url": "https://apply.artloan.kr/form?y=2026",
                "raw_payload": {"aplyUrlAddr": "https://www.artloan.kr/notice", "operInstCdNm": "가".repeat(400)}
            }),
        );
        let d = derived(&p);
        let online = line(&d, "온라인 신청").unwrap();
        assert_eq!(online.value.as_deref(), Some("artloan.kr"));
        assert_eq!(
            online.url.as_deref(),
            Some("https://apply.artloan.kr/form?y=2026")
        );
        assert_eq!(
            d.organization.as_deref().map(|o| o.chars().count()),
            Some(300)
        );
    }

    /// A programme whose only fact is "온라인 신청" (온통청년 2026 창업컨설팅).
    #[test]
    fn only_online_gives_one_bare_line_and_nothing_else() {
        let d = derived(&program(
            "youth_center",
            json!({"application_method": "온라인 신청"}),
        ));
        assert_eq!(
            d.lines,
            [Line {
                label: "온라인 신청",
                value: None,
                url: None,
                source: "application_method"
            }]
        );
        assert!(d.steps.is_empty());
    }

    /// 보조금24 rows with a visit channel and a 접수기관 (관할 세무서 row).
    #[test]
    fn a_visit_line_names_the_office_the_notice_gives() {
        let d = derived(&program(
            "gov_benefits",
            json!({
                "application_method": "방문신청",
                "raw_payload": {"신청기한": "상시신청", "전화문의": "해당지역 지자체(세무서)/관할 세무서", "접수기관": "관할 세무서"}
            }),
        ));
        assert_eq!(
            line(&d, "방문 신청").unwrap().value.as_deref(),
            Some("관할 세무서")
        );
        assert_eq!(
            line(&d, "신청 기간").unwrap().value.as_deref(),
            Some("상시신청")
        );
        assert_eq!(line(&d, "신청 기간").unwrap().source, "신청기한");
    }

    /// 복지로 지자체 (local_welfare) 부산 난임시술비지원사업: "방문, 인터넷", department only.
    #[test]
    fn bokjiro_local_welfare_lists_its_channels_and_department() {
        let d = derived(&program(
            "local_welfare",
            json!({
                "application_method": "방문, 인터넷",
                "official_url": "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000001",
                "raw_payload": {"aplyMtdNm": "방문, 인터넷", "bizChrDeptNm": "부산광역시 시민건강국 건강정책과"}
            }),
        ));
        assert_eq!(
            d.organization.as_deref(),
            Some("부산광역시 시민건강국 건강정책과")
        );
        let labels: Vec<_> = d.lines.iter().map(|l| l.label).collect();
        assert_eq!(labels, ["방문 신청", "온라인 신청"]);
        assert_eq!(
            line(&d, "온라인 신청").unwrap().value.as_deref(),
            Some("복지로")
        );
        assert!(d.steps.is_empty());
    }

    /// 온통청년 부산 전세피해 임차인 주거안정지원금 지원: numbered steps from the notice.
    #[test]
    fn youth_center_text_becomes_the_procedure_and_bare_channels_drop() {
        let d = derived(&program(
            "youth_center",
            json!({
                "application_method": "\r\n① 신청대상자 안내 문자\r\n② 주거안정지원금 신청\r\n③ 적합여부 및 서류 검토\r\n④ 지급결정 통보\r\n⑤ 계좌 입금\r\n",
                "screening_method": "- 지원금 지급대상자로 결정 시, 결정 통보 및 지급 안내 문자 발송",
                "raw_payload": {"aplyUrlAddr": "www.gov.kr "}
            }),
        ));
        assert_eq!(d.steps.len(), 6);
        assert!(d.ordered);
        assert_eq!(d.steps[0].source, "plcyAplyMthdCn");
        assert_eq!(d.steps[5].source, "srngMthdCn");
        assert!(d.lines.iter().all(|l| l.value.is_some()));
    }

    #[test]
    fn no_application_required_has_no_period_line() {
        let d = derived(&program(
            "gov_benefits",
            json!({
                "application_method": "신청불필요",
                "raw_payload": {"신청기한": "별도의 신청절차가 없음"}
            }),
        ));
        assert!(d.lines.is_empty());
    }

    /// 보조금24 serviceDetail 신청방법 (production, 2026-10-31): numbered steps.
    #[test]
    fn gov24_detail_method_text_is_the_procedure() {
        let d = derived(&program(
            "gov_benefits",
            json!({
                "application_method": "방문신청",
                "raw_payload": {"신청방법": "방문신청", "detail": {"신청방법": "1. 소속 장기요양기관으로 신청서류 제출\r\n2. 장기요양기관에서 신청서류 취합 및 지원요건 1차 확인 \r\n3. 구청 신청서류 검토 및 접수 \r\n4. 요건 확인 후 개인별 지급"}}
            }),
        ));
        assert!(d.ordered);
        assert_eq!(d.steps.len(), 4);
        assert_eq!(d.steps[3].title, "요건 확인 후 개인별 지급");
        assert_eq!(d.steps[0].source, "serviceDetail.신청방법");
        // The bare channel line would repeat the steps.
        assert!(line(&d, "방문 신청").is_none());
        // A code-only detail value stays a channel line, never a step.
        let d = derived(&program(
            "gov_benefits",
            json!({"application_method": "방문신청", "raw_payload": {"detail": {"신청방법": "방문 신청"}}}),
        ));
        assert!(d.steps.is_empty());
        assert!(line(&d, "방문 신청").is_some());
    }

    /// 복지로 중앙 공공분양: the stored detail's stage list is the procedure.
    #[test]
    fn national_welfare_detail_becomes_the_procedure() {
        let d = derived(&program(
            "national_welfare",
            json!({
                "raw_payload": {"rprsCtadr": "1600-1004", "jurMnofNm": "국토교통부", "jurOrgNm": "공공주택정책과",
                    "detail": {"applmetList": [
                        {"stage": "결정기관연락처목록", "text": "담당 시/군/구청 또는 한국토지주택공사에서 보장 결정"},
                        {"stage": "신청기관연락처목록", "text": "거주지 읍/면/동 주민센터, 한국토지주택공사에서 ‘서비스 신청’"}
                    ]}}
            }),
        ));
        assert!(d.ordered);
        assert_eq!(
            d.steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(),
            ["서비스 신청", "보장 결정"]
        );
        assert_eq!(d.steps[0].source, "applmetList");
        assert_eq!(d.organization.as_deref(), Some("국토교통부 공공주택정책과"));
        assert_eq!(
            line(&d, "전화 문의").unwrap().value.as_deref(),
            Some("1600-1004")
        );
    }

    #[test]
    fn scholarship_round_links_are_not_an_online_application() {
        let p = program(
            "scholarship",
            json!({
              "title":"연구지원금", "provider_name":"재단법인 한독제석재단", "program_type":"scholarship",
              "official_url":"http://www.handokjeseokfoundation.org",
              "summary":"의학/약학 각 3000만원",
              "raw_payload":{"운영기관명":"재단법인 한독제석재단", "상품명":"연구지원금",
                 "모집시작일":"2026-11-03", "모집종료일":"2026-12-14", "성적기준 상세내용":"해당없음",
                 "선발인원 상세내용":"○ 의학 1명/약학 1명","추천필요여부 상세내용":"○ 학회 추천"}
            }),
        );
        let (info, criteria) = crate::services::program_content::details(&p, None);
        let info = info.unwrap();
        assert!(
            info.contains("선발 인원") && info.contains("학회 추천") && info.contains("3000만원")
        );
        assert_eq!(criteria.unwrap(), "추천 · 학회 추천");
        let d = derived(&p);
        let links = d
            .lines
            .iter()
            .filter(|l| l.source == "reviewed_notice")
            .collect::<Vec<_>>();
        assert_eq!(links.len(), 2);
        assert!(links[0].url.as_ref().unwrap().contains("kams.or.kr"));
        assert!(links[1].url.as_ref().unwrap().contains("psk.or.kr"));
        assert!(!line(&d, "신청 기간")
            .unwrap()
            .value
            .as_ref()
            .unwrap()
            .contains("12.14"));
        let policy = with_resources(&p, Default::default());
        assert!(!policy.can_submit && policy.destination.is_none());
    }

    #[test]
    fn public_detail_only_adds_allowed_fields_and_keeps_source_scopes_separate() {
        let p = program(
            "gov_benefits",
            json!({"summary":"교통비 지원", "raw_payload":{
                "지원내용":"○ 교통비 지원○ 월 3만원", "지원대상":"○ 관내 학생","선정기준":"관내 학생",
                "internal":"not for display", "추천필요여부 상세내용":"not for display"
            }}),
        );
        let (summary, criteria) = crate::services::program_content::details(&p, None);
        assert_eq!(summary.as_deref(), Some("교통비 지원\n월 3만원"));
        assert_eq!(criteria.as_deref(), Some("지원 대상 · 관내 학생"));
        let mut other = p.clone();
        other.source_type = "corporate_official".into();
        assert_eq!(
            crate::services::program_content::details(&other, Some("원문")),
            (p.summary, Some("원문".into()))
        );
    }

    /// Coverage over a production export (one JSON row per line, the
    /// columns `derive` reads). `PROCEDURE_EXPORT=… cargo test -p api --lib
    /// procedure_coverage -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn procedure_coverage() {
        let path = std::env::var("PROCEDURE_EXPORT").expect("PROCEDURE_EXPORT");
        let text = std::fs::read_to_string(path).unwrap();
        let (mut total, mut steps, mut ordered, mut lines) =
            (0usize, [0usize; 5], [0usize; 5], 0usize);
        let mut by_source: std::collections::BTreeMap<String, [usize; 3]> = Default::default();
        for row in text.lines().filter(|l| l.starts_with('{')) {
            let row: Value = serde_json::from_str(row).unwrap();
            let p = program(row["source_type"].as_str().unwrap(), row.clone());
            let d = derived(&p);
            total += 1;
            let n = d.steps.len().min(4);
            steps[n] += 1;
            if d.ordered {
                ordered[n] += 1;
            }
            if !d.lines.is_empty() || !d.steps.is_empty() {
                lines += 1;
            }
            let e = by_source.entry(p.source_type.clone()).or_default();
            e[0] += 1;
            if d.steps.len() >= 2 {
                e[1] += 1;
            }
            if !d.lines.is_empty() || !d.steps.is_empty() {
                e[2] += 1;
            }
        }
        println!("total {total}; 신청 방법 has any line or step: {lines}");
        for n in 0..5 {
            println!(
                "steps {}{}: {} (ordered {})",
                n,
                if n == 4 { "+" } else { "" },
                steps[n],
                ordered[n]
            );
        }
        for (source, [n, two, any]) in by_source {
            println!("{source}: {n} rows, 2+ steps {two}, any content {any}");
        }
    }

    /// `derive` output for the export rows, keyed by id (UI check fixtures).
    #[test]
    #[ignore]
    fn procedure_fixture() {
        let path = std::env::var("PROCEDURE_EXPORT").expect("PROCEDURE_EXPORT");
        let ids = std::env::var("PROCEDURE_IDS").unwrap_or_default();
        let mut out = serde_json::Map::new();
        for row in std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter(|l| l.starts_with('{'))
        {
            let row: Value = serde_json::from_str(row).unwrap();
            let id = row["id"].as_str().unwrap().to_owned();
            if ids.split(',').any(|i| i == id) {
                let p = program(row["source_type"].as_str().unwrap(), row.clone());
                out.insert(id, serde_json::to_value(derived(&p)).unwrap());
            }
        }
        println!("FIXTURE {}", Value::Object(out));
    }
}
