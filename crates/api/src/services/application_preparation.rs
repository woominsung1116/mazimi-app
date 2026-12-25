//! Shared versioned workflow used by HTTP handlers and the benefit assistant.
use super::{application_assistance, application_policy};
use axum::{http::StatusCode, Json};
use mazimi_core::{models::Program, source_policy::canonicalize_public_https_url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

pub type Error = (StatusCode, Json<Value>);
#[derive(Debug, Serialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub detail: String,
    pub kind: &'static str,
    /// The titles a paper is listed under. Not hashed into the revision and
    /// not sent.
    #[serde(skip)]
    pub groups: Vec<String>,
}
/// An HTTPS link quoted in the notice's application-method text. It is a
/// pointer the user may open, never proof of a working form or submit authority.
#[derive(Serialize)]
pub struct OfficialLink {
    pub url: String,
    pub evidence: String,
}
#[derive(Serialize)]
pub struct Plan {
    pub revision: String,
    pub title: String,
    pub policy: application_policy::ApplicationPolicy,
    pub tasks: Vec<Task>,
    pub completed_tasks: Vec<String>,
    pub progress_reset: bool,
    pub selected_channel: Option<String>,
    pub official_links: Vec<OfficialLink>,
    /// On-device page guidance only after the user selects the online channel.
    /// Never authorizes a model handoff or changes the preparation revision.
    pub page_guidance: bool,
    /// Proposed next step only. No permission to send data or submit.
    pub form_route: FormRoute,
    pub assistance: application_assistance::Assistance,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachment_hints: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub browser_step: Option<BrowserStep>,
    pub schedule_note: Option<&'static str>,
}
/// Resolve capabilities from the current intake and the user's channel before
/// choosing a device tool. A notice or an online keyword alone cannot open a form.
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FormRoute {
    Unavailable,
    Review,
    File,
    Web,
    Choice,
    Guided,
}

pub(super) fn form_route(
    policy: &application_policy::ApplicationPolicy,
    page_guidance: bool,
    channel: Option<&str>,
    reset: bool,
) -> FormRoute {
    if !policy.can_prepare || policy.workflow.no_application_required {
        return FormRoute::Unavailable;
    }
    if reset {
        return FormRoute::Review;
    }
    // These templates have already passed select_at (round, hash and expiry).
    let file = !policy.resources.templates.is_empty();
    let web = page_guidance
        && !policy.can_submit
        && matches!(channel, None | Some("online"))
        && policy.workflow.channels.iter().any(|c| c.id == "online")
        && policy.destination.as_ref().is_some_and(|d| {
            let Some(host) = d.origin.strip_prefix("https://") else {
                return false;
            };
            host == "gov.kr"
                || host.ends_with(".go.kr")
                || host.ends_with(".gov.kr")
                || (d.evidence == "reviewed_application"
                    && (host.ends_with(".ac.kr") || host.ends_with(".or.kr")))
        });
    match (file, web) {
        (true, true) => FormRoute::Choice,
        (true, false) => FormRoute::File,
        (false, true) => FormRoute::Web,
        (false, false) => FormRoute::Guided,
    }
}

/// The chat receives a display origin and a fingerprint, never a URL for
/// the model to open. The device requests the current plan again on tap.
/// This describes a proposed navigation, not a grant or a login result.
#[derive(Debug, Serialize)]
pub struct BrowserStep {
    origin: String,
    fingerprint: String,
    site: &'static str,
    can_submit: bool,
}

fn browser_step(
    id: Uuid,
    revision: &str,
    policy: &application_policy::ApplicationPolicy,
    page_guidance: bool,
) -> Option<BrowserStep> {
    let d = policy.destination.as_ref()?;
    if !page_guidance
        || policy.can_submit
        || !policy.workflow.channels.iter().any(|c| c.id == "online")
        || d.evidence != "link_resolver"
    {
        return None;
    }
    // Only public application pages with a separately checked, same-origin
    // login screen. Never infer a login URL or a return URL from the page.
    let site = match d.url.as_str() {
        "https://gg24.gg.go.kr/svcreqst/selectSvcReqst.do?svc_seq=850" => "gg24",
        "https://www.gg.go.kr/ggcare/hmpg/srap/appl/srapInfoForm.do" => "ggcare",
        "https://www.naju.go.kr/najuyouth/policy/index?mode=apply&idx=3" => "naju_suit",
        "https://www.naju.go.kr/najuyouth/policy/index?mode=apply&idx=4" => "naju_photo",
        _ => return None,
    };
    let material = serde_json::to_vec(&(id, revision, &d.origin, &d.url, d.kind, site)).ok()?;
    Some(BrowserStep {
        origin: d.origin.clone(),
        fingerprint: format!("{:x}", Sha256::digest(material)),
        site,
        can_submit: false,
    })
}

const MAX_OFFICIAL_LINKS: usize = 3;

/// Extract up to three distinct HTTPS links from the application-method text.
/// Only public hosts without credentials pass; the line is kept as evidence.
/// A link is stored as written (fragments may be SPA routes, query bytes may
/// be EUC-KR) and compared by canonical key, so `?b=1&a=2#x` and `?a=2&b=1`
/// are one link. Canonicalization is validation and dedupe only.
fn official_links(method: Option<&str>) -> Vec<OfficialLink> {
    let mut links: Vec<OfficialLink> = vec![];
    let mut seen: Vec<String> = vec![];
    for line in method.unwrap_or("").lines().take(400) {
        for (start, _) in line.match_indices("https://") {
            if links.len() >= MAX_OFFICIAL_LINKS {
                return links;
            }
            let value: String = line[start..]
                .chars()
                .take_while(|c| {
                    !c.is_whitespace() && !['<', '>', '"', '\'', '（', '）'].contains(c)
                })
                .take(2049)
                .collect();
            let value = value.trim_end_matches([')', ']', '}', ',', ';', '.']);
            if value.len() > 2048 {
                continue;
            }
            let Ok(canonical) = canonicalize_public_https_url(value) else {
                continue;
            };
            if seen.contains(&canonical.canonical_url) {
                continue;
            }
            seen.push(canonical.canonical_url);
            links.push(OfficialLink {
                url: value.to_owned(),
                evidence: line.trim().chars().take(600).collect(),
            });
        }
    }
    links
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavePreparation {
    revision: String,
    completed_tasks: Vec<String>,
    selected_channel: Option<String>,
}

impl SavePreparation {
    pub(crate) fn new(
        revision: String,
        completed_tasks: Vec<String>,
        selected_channel: Option<String>,
    ) -> Self {
        Self {
            revision,
            completed_tasks,
            selected_channel,
        }
    }
}

const OFFICIAL_PROCESS: &str = "공식 신청처의 본인인증·동의·최종 제출 절차를 확인해 주세요.";

/// The detail page's 신청 방법 as the procedure task's text.
fn procedure_detail(
    program: &Program,
    policy: &application_policy::ApplicationPolicy,
) -> Option<String> {
    let lines: Vec<String> = super::application_procedure::derive(program, policy)
        .text_lines()
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

pub(crate) async fn build(pool: &PgPool, id: Uuid) -> Result<Plan, Error> {
    let mut connection = pool
        .acquire()
        .await
        .map_err(crate::errors::internal_error)?;
    build_on(&mut connection, id).await
}

pub(crate) async fn build_on(connection: &mut sqlx::PgConnection, id: Uuid) -> Result<Plan, Error> {
    // Same availability rule as the assistant, compare and recommendations:
    // a checklist is not offered for an upcoming or closed intake.
    let mut p = sqlx::query_as::<_, Program>(&format!(
        "SELECT * FROM current_programs WHERE id = $1 AND {}",
        mazimi_core::currently_available_sql("", "now()")
    ))
    .bind(id)
    .fetch_optional(&mut *connection)
    .await
    .map_err(crate::errors::internal_error)?
    .ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(json!({"error":"현재 이용 가능한 혜택을 찾을 수 없습니다."})),
        )
    })?;
    // The one source of required documents (the detail page's list); an
    // item marked (선택) is not a task.
    let documents = super::required_documents::load(&mut *connection, &p)
        .await
        .map_err(crate::errors::internal_error)?;
    let (resources, identity, mut attachment_hints) =
        super::application_resources::load_with_identity(connection, &p)
            .await
            .map_err(crate::errors::internal_error)?;
    super::program_content::apply_guide(&mut p);
    let policy = application_policy::with_resources(&p, resources);
    // The same policy as if no verification had expired: the revision hashes
    // identity, so expiry and re-approval of the same entry keep progress.
    let stable = application_policy::with_resources(&p, identity);
    let official_links = official_links(p.application_method.as_deref());
    let mut tasks = vec![Task {
        id: "eligibility".into(),
        title: if policy.workflow.no_application_required {
            "이용 대상 확인".into()
        } else {
            "신청 조건 확인".into()
        },
        detail: p
            .normalized_payload
            .as_ref()
            .and_then(|v| v.get("conditions"))
            .and_then(Value::as_str)
            .unwrap_or("공식 공고의 대상·소득·중복 수혜 조건을 확인해 주세요.")
            .into(),
        kind: "eligibility",
        groups: vec![],
    }];
    if policy.workflow.no_application_required {
        tasks.push(Task { id:"access_conditions".into(),title:"혜택 이용 조건 확인".into(),detail:"별도 신청이 필요하지 않다는 안내를 확인하고, 실제 이용 대상과 이용 절차를 확인해 주세요.".into(),kind:"information_check",groups:vec![]});
    } else {
        // A conditional paper stays: its name says for whom.
        let papers: Vec<_> = documents.items.iter().filter(|d| d.to_prepare()).collect();
        for doc in &papers {
            let id = format!("document:{}", doc.document_name);
            // A paper several titles ask for is prepared once: one task that
            // says for which.
            if let Some(task) = tasks.iter_mut().find(|t| t.id == id) {
                if let Some(more) = doc.description.as_ref().filter(|d| **d != task.detail) {
                    task.detail = format!("{}\n{more}", task.detail);
                }
                task.groups.extend(doc.group.clone());
                continue;
            }
            tasks.push(Task {
                id,
                title: doc.document_name.clone(),
                detail: doc
                    .description
                    .clone()
                    .unwrap_or_else(|| "공고에 요구된 발급일과 제출 형식을 확인해 주세요.".into()),
                kind: "document",
                groups: doc.group.iter().cloned().collect(),
            });
        }
        if papers.is_empty() {
            // The notice states nothing is to be submitted: a check, not an
            // unknown list (no 서류 보관함 link).
            let none = documents.none_required;
            tasks.push(Task{id:"documents:confirm".into(),title:"제출 서류 확인".into(),
            detail:if none {
                "공고상 별도 제출 서류 없음".into()
            } else {
                documents.text.clone().unwrap_or_else(||"확인된 서류 목록이 아직 없어요. 공식 신청처에서 제출 대상과 서류를 확인해 주세요.".into())
            },kind:if none {"information_check"} else {"documents_unknown"},groups:vec![]});
        }
        tasks.push(Task{id:"information".into(),title:"신청 정보 준비".into(),detail:"저장된 프로필을 확인하고, 실명·생년월일·상세 주소는 공식 신청서에 정확히 입력해 주세요.".into(),kind:"information",groups:vec![]});
        tasks.push(Task {
            id: "official_process".into(),
            title: "공식 신청 절차 확인".into(),
            detail: p
                .application_method
                .clone()
                .filter(|s| !s.trim().is_empty() && s.trim() != "직접입력")
                .unwrap_or_else(|| OFFICIAL_PROCESS.into()),
            kind: "handoff",
            groups: vec![],
        });
        if matches!(
            p.program_type.as_str(),
            "loan" | "finance" | "savings" | "financial" | "financial_product"
        ) || p.source_type == "fss_financial"
        {
            tasks.push(Task{id:"financial_terms".into(),title:"금융 상품 조건 확인".into(),detail:"금리·상환·수수료와 약정 내용을 확인해 주세요. 심사 동의와 계약 체결은 금융기관에서 직접 진행해요.".into(),kind:"user_confirmation",groups:vec![]});
        }
    }
    // Every identity input of what the user prepares is hashed; a change asks
    // the user to look again ([`Saved::carry`] keeps what was ticked). Version 7: resources and destinations are
    // identity only (entry id/url/access, template bytes, destination url),
    // taken from `identity_at`, so verification expiry, re-approval of the
    // same entry and label/explanation wording do not reset a checklist.
    // The source's own dates: what the intake makes of them is no change.
    let dates = p.source_dates();
    let revision = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&json!({
                "version": 7,
                "resources": stable.resources.revision_material(),
                "official_links": official_links,
                "workflow": stable.field_workflow,
                "destination": stable.destination.as_ref().map(|d| &d.url),
                "notice": stable.notice_destination.as_ref().map(|d| &d.url),
                "deadline": dates.deadline,
                "valid_until": dates.valid_until,
                "start": dates.start,
                "end": mazimi_core::scholarship::for_program(&p)
                    .map_or(dates.end, |round| round.limit(dates.end)),
                "tasks": tasks,
            }))
            .unwrap()
        )
    );
    // Shown, not hashed: the procedure names the verified site, which goes
    // when its verification expires, and that must not reset progress.
    if let Some(task) = tasks.iter_mut().find(|t| t.id == "official_process") {
        task.detail = procedure_detail(&p, &policy).unwrap_or_else(|| OFFICIAL_PROCESS.into());
    }
    let selected_channel =
        (policy.workflow.channels.len() == 1).then(|| policy.workflow.channels[0].id.to_owned());
    let page_guidance = if let Some(d) = policy.destination.as_ref().filter(|d| {
        policy.can_prepare
            && !policy.workflow.no_application_required
            && matches!(d.kind, "application" | "login_required")
            && !d.url.contains("&amp;")
    }) {
        match d.evidence {
            "reviewed_application" => policy.reviewed_application().is_some(),
            "link_resolver" => sqlx::query_scalar::<_,bool>(
                "SELECT EXISTS (SELECT 1 FROM program_link_selections s
                 JOIN program_link_candidates a ON a.id=s.selected_id AND a.program_id=s.program_id
                 WHERE s.program_id=$1 AND s.state='selected' AND a.url=$2 AND a.kind='application'
                 AND a.check_status='ok' AND NOT a.free_text AND NOT a.demoted AND a.origin<>'rejected')"
            ).bind(id).bind(&d.url).fetch_one(&mut *connection).await.map_err(crate::errors::internal_error)?,
            _ => false,
        }
    } else {
        false
    };
    // Only the same catalogue record the resolver selected, and only
    // while its evidence is intact. A skipped catalogue page is never
    // evidence that an application is open or its forms can be filled.
    let mut record = application_assistance::record(&p, &policy, &revision);
    if let (Some(_), Some(d)) = (&record, &policy.notice_destination) {
        let allowed=sqlx::query_scalar::<_,bool>(
            "SELECT EXISTS (SELECT 1 FROM program_link_selections s
             JOIN program_link_candidates n ON n.id=s.notice_id AND n.program_id=s.program_id
             WHERE s.program_id=$1 AND s.state='selected' AND n.url=$2 AND n.kind='information'
             AND n.check_status IN ('ok','skipped') AND NOT n.free_text AND NOT n.demoted AND n.origin<>'rejected')"
        ).bind(id).bind(&d.url).fetch_one(&mut *connection).await.map_err(crate::errors::internal_error)?;
        if !allowed {
            record = None;
        }
    }
    let assistance = application_assistance::derive(&p, &policy, record);
    if assistance.record.is_none()
        || matches!(
            assistance.mode,
            "automatic" | "redeem" | "referral" | "restricted" | "unavailable"
        )
        || !policy.resources.templates.is_empty()
    {
        attachment_hints.clear();
    }
    Ok(Plan {
        assistance,
        attachment_hints,
        form_route: form_route(&policy, page_guidance, selected_channel.as_deref(), false),
        browser_step: browser_step(id, &revision, &policy, page_guidance),
        page_guidance,
        // The screen prints this note and not the policy's reason.
        schedule_note: super::program_content::schedule_note(&p)
            .or_else(|| (!policy.can_prepare).then_some(policy.reason)),
        revision,
        title: p.title.clone(),
        policy,
        tasks,
        completed_tasks: vec![],
        progress_reset: false,
        selected_channel,
        official_links,
    })
}

/// The letters and digits of a task name: spacing and punctuation differ
/// between two readings of one notice.
fn letters(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// A stored checklist, whatever list it was ticked on.
#[derive(sqlx::FromRow)]
struct Saved {
    plan_revision: String,
    completed_tasks: Vec<String>,
    selected_channel: Option<String>,
}

impl Saved {
    async fn load(
        connection: &mut sqlx::PgConnection,
        user_id: Uuid,
        id: Uuid,
    ) -> Result<Option<Self>, Error> {
        sqlx::query_as(
            "SELECT plan_revision,completed_tasks,selected_channel FROM application_preparations
             WHERE user_id=$1 AND program_id=$2",
        )
        .bind(user_id)
        .bind(id)
        .fetch_optional(connection)
        .await
        .map_err(crate::errors::internal_error)
    }

    /// The ticks as tasks of the current list, and the ticks no current task
    /// answers to. A tick belongs to the task of its id, or else to the
    /// document of the same name but for spacing and punctuation, or else to
    /// the documents listed under the title it names: such a title was one
    /// task, with those documents in its text.
    fn carry(&self, tasks: &[Task]) -> (Vec<String>, Vec<String>) {
        let (mut done, mut unmatched) = (Vec::new(), Vec::new());
        for tick in &self.completed_tasks {
            let name = tick.strip_prefix("document:").map(letters);
            let name = name.as_deref().filter(|name| !name.is_empty());
            let matching = |test: &dyn Fn(&Task) -> bool| -> Vec<String> {
                let found = tasks.iter().filter(|t| test(t));
                found.map(|t| t.id.clone()).collect()
            };
            let mut found = matching(&|t| t.id == *tick);
            if let Some(name) = name {
                if found.is_empty() {
                    found = matching(&|t| t.kind == "document" && letters(&t.title) == name);
                }
                if found.is_empty() {
                    // "본인 신청: 공통" is the title "공통" inside another.
                    found = matching(&|t| {
                        t.groups.iter().any(|group| {
                            letters(group) == name
                                || group
                                    .rsplit_once(": ")
                                    .is_some_and(|(_, last)| letters(last) == name)
                        })
                    });
                }
            }
            if found.is_empty() {
                unmatched.push(tick.clone());
            }
            done.append(&mut found);
        }
        done.sort();
        done.dedup();
        (done, unmatched)
    }

    fn channel(&self, policy: &application_policy::ApplicationPolicy) -> Option<String> {
        self.selected_channel
            .clone()
            .filter(|saved| policy.workflow.channels.iter().any(|c| c.id == saved))
    }
}

/// The most ticks one row holds (CHECK of `application_preparations`).
const MAX_STORED_TICKS: usize = 100;

pub(crate) async fn load_on(
    connection: &mut sqlx::PgConnection,
    user_id: Uuid,
    id: Uuid,
) -> Result<Plan, Error> {
    let mut plan = build_on(connection, id).await?;
    if let Some(saved) = Saved::load(connection, user_id, id).await? {
        // Another list than the one ticked: the ticks stay, and the user is
        // asked to look again.
        plan.progress_reset = saved.plan_revision != plan.revision;
        plan.completed_tasks = saved.carry(&plan.tasks).0;
        plan.selected_channel = saved.channel(&plan.policy).or(plan.selected_channel);
    }
    plan.form_route = form_route(
        &plan.policy,
        plan.page_guidance,
        plan.selected_channel.as_deref(),
        plan.progress_reset,
    );
    Ok(plan)
}
pub(crate) async fn save(
    pool: &PgPool,
    user_id: Uuid,
    id: Uuid,
    input: SavePreparation,
) -> Result<Plan, Error> {
    let mut connection = pool
        .acquire()
        .await
        .map_err(crate::errors::internal_error)?;
    save_on(&mut connection, user_id, id, input).await
}

/// [`save`] on the caller's connection, so a confirmed agent action writes
/// in the same transaction that marks its confirmation executed.
pub(crate) async fn save_on(
    connection: &mut sqlx::PgConnection,
    user_id: Uuid,
    id: Uuid,
    input: SavePreparation,
) -> Result<Plan, Error> {
    let mut plan = build_on(connection, id).await?;
    if input.revision != plan.revision {
        return Err((
            StatusCode::CONFLICT,
            Json(json!({"error":"공고 또는 준비 항목이 변경됐어요. 새 목록을 확인해 주세요."})),
        ));
    }
    if input.completed_tasks.len() > plan.tasks.len()
        || input
            .completed_tasks
            .iter()
            .any(|key| !plan.tasks.iter().any(|task| task.id == *key))
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(json!({"error":"유효하지 않은 준비 항목입니다."})),
        ));
    }
    let saved = Saved::load(connection, user_id, id).await?;
    if let Some(selected) = &input.selected_channel {
        if !plan
            .policy
            .workflow
            .channels
            .iter()
            .any(|c| c.id == selected)
        {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(json!({"error":"공고에 안내된 접수 방식을 선택해 주세요."})),
            ));
        }
        plan.selected_channel = Some(selected.clone());
    } else {
        let saved = saved.as_ref().and_then(|s| s.channel(&plan.policy));
        plan.selected_channel = saved.or(plan.selected_channel);
    }
    let mut completed = input.completed_tasks;
    completed.sort();
    completed.dedup();
    // A tick no task answers to was never on the screen, so the user did not
    // take it back: it stays stored, for a list that has the task again.
    let mut stored = completed.clone();
    if let Some(saved) = &saved {
        stored.extend(saved.carry(&plan.tasks).1);
        stored.truncate(MAX_STORED_TICKS);
    }
    sqlx::query("INSERT INTO application_preparations(user_id,program_id,plan_revision,completed_tasks,selected_channel) VALUES($1,$2,$3,$4,$5)
         ON CONFLICT(user_id,program_id) DO UPDATE SET plan_revision=$3,completed_tasks=$4,selected_channel=$5,updated_at=now()")
        .bind(user_id).bind(id).bind(&plan.revision).bind(&stored).bind(&plan.selected_channel).execute(&mut *connection).await.map_err(crate::errors::internal_error)?;
    plan.completed_tasks = completed;
    plan.form_route = form_route(
        &plan.policy,
        plan.page_guidance,
        plan.selected_channel.as_deref(),
        false,
    );
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::{official_links, Saved, Task};

    fn paper(name: &str, group: Option<&str>) -> Task {
        Task {
            id: format!("document:{name}"),
            title: name.into(),
            detail: String::new(),
            kind: "document",
            groups: group.map(Into::into).into_iter().collect(),
        }
    }

    #[test]
    fn ticks_move_to_the_task_they_mean_and_the_rest_is_kept() {
        let tasks = [
            paper("신청서 1부", Some("공통")),
            paper("통장사본", Some("공통")),
            paper("위임장", Some("방문 신청: 대리인")),
            paper("신분증 (사본)", None),
        ];
        let carry = |ticks: &[&str]| {
            Saved {
                plan_revision: "before".into(),
                completed_tasks: ticks.iter().map(|t| format!("document:{t}")).collect(),
                selected_channel: None,
            }
            .carry(&tasks)
        };
        let ids = |names: &[&str]| -> Vec<String> {
            names.iter().map(|n| format!("document:{n}")).collect()
        };
        // The same task; one title for its papers; a title inside another.
        assert_eq!(carry(&["통장사본"]), (ids(&["통장사본"]), vec![]));
        assert_eq!(
            carry(&["공통:"]),
            (ids(&["신청서 1부", "통장사본"]), vec![])
        );
        assert_eq!(carry(&["대리인"]), (ids(&["위임장"]), vec![]));
        // Spacing and punctuation do not make another paper; a word does.
        assert_eq!(carry(&["신분증(사본)"]), (ids(&["신분증 (사본)"]), vec![]));
        assert_eq!(carry(&["신분증"]), (vec![], ids(&["신분증"])));
        // A name without letters means nothing.
        assert_eq!(carry(&["-"]), (vec![], ids(&["-"])));
    }

    #[test]
    fn official_links_keep_at_most_three_safe_https_urls_with_evidence() {
        let method = "신청 https://provider.example.org/form?id=4#section 접수\n\
                      https://127.0.0.1/secret https://user:pass@example.org/form http://provider.example.org\n\
                      https://provider.example.org/form?id=4#section\n\
                      https://provider.example.org/form?utm_source=mail&id=4 https://provider.example.org/form/?id=4\n\
                      안내 https://a.example.org/, https://b.example.org/guide). https://c.example.org/x https://d.example.org/y";
        let links = official_links(Some(method));
        assert_eq!(links.len(), 3);
        // Stored as written (code review M5); the tracking and trailing-slash
        // variants are the same link by canonical key.
        assert_eq!(
            links[0].url,
            "https://provider.example.org/form?id=4#section"
        );
        assert!(links[0].evidence.starts_with("신청 https://"));
        assert_eq!(links[1].url, "https://a.example.org/");
        assert_eq!(links[2].url, "https://b.example.org/guide");
        let encoded = official_links(Some(
            "접수 https://www.x.go.kr/board/view.do?keyword=%C3%BB%B3%E2&no=3 https://apply.x.or.kr/#/apply/12",
        ));
        assert_eq!(
            encoded.iter().map(|l| l.url.as_str()).collect::<Vec<_>>(),
            [
                "https://www.x.go.kr/board/view.do?keyword=%C3%BB%B3%E2&no=3",
                "https://apply.x.or.kr/#/apply/12"
            ]
        );
        assert!(official_links(None).is_empty());
        assert!(official_links(Some("javascript:alert(1) https://localhost/x")).is_empty());
    }
}
