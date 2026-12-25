//! A programme's required documents: the one source the detail page, the
//! preparation checklist, the vault match and the 비서's documents answer
//! read (QA 2026-10-31 B1: the 비서 quoted one passage of five documents).
//!
//! - Reviewed `program_documents` rows when the programme has any
//!   (`source: curated`);
//! - otherwise the notice's own documents field split into items
//!   ([`mazimi_core::documents::split`], `source: official_text`), with its
//!   `※` notes;
//! - when that field holds no more than "해당없음" or "-", the documents the
//!   row's own application text lists ([`mazimi_core::documents::in_application`]);
//! - [`RequiredDocuments::none_required`]: no items, and two places of the
//!   notice agree that nothing is to be submitted. The field alone is often
//!   an unfilled box, so then the documents are unknown.
//!
//! Papers officials look up and lines saying that nothing is needed are not
//! items; the notice's words about them are [`RequiredDocuments::statements`].
//! The notice's documents text is kept as [`RequiredDocuments::text`]: the
//! evidence a documents answer quotes.
use mazimi_core::documents::{self, Role};
use mazimi_core::models::Program;
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct RequiredDocument {
    pub id: Uuid,
    pub document_name: String,
    pub description: Option<String>,
    /// `Some(false)`: the notice marks it optional ("(선택)"); `None`: not
    /// stated. A paper only some applicants submit says so by its `role`:
    /// installed apps leave `Some(false)` out of the papers to prepare.
    pub is_required: Option<bool>,
    pub sort_order: Option<i32>,
    /// `curated` (a reviewed `program_documents` row) or `official_text`
    /// (split from the notice's own documents field) or `application_text`
    /// (listed in its application text).
    pub source: &'static str,
    pub role: Role,
    /// The group title the paper is listed under, when it qualifies it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub qualifier: Option<String>,
    /// The group title as written, for the checklist: a title that stood as
    /// a paper of its own before its papers were listed.
    #[serde(skip)]
    pub group: Option<String>,
}

impl RequiredDocument {
    /// Every applicant submits it.
    pub fn required(&self) -> bool {
        self.to_prepare() && self.role != Role::Conditional
    }

    /// A paper this applicant may have to hand in: every one but those the
    /// notice marks optional. A conditional paper's name says for whom.
    pub fn to_prepare(&self) -> bool {
        self.is_required != Some(false)
    }
}

#[derive(Debug, Clone, Default)]
pub struct RequiredDocuments {
    pub items: Vec<RequiredDocument>,
    /// `※` notes of the documents text the list was split from.
    pub notes: Vec<String>,
    /// What the notice says about papers that are not items: those officials
    /// look up, lines saying nothing is needed, and the application line a
    /// list was read from.
    pub statements: Vec<String>,
    /// No items, and the notice states that nothing is to be submitted.
    pub none_required: bool,
    /// The notice's own documents text, as written; `None` when blank or no more than
    /// an unconfirmed "해당없음".
    pub text: Option<String>,
}

impl RequiredDocuments {
    /// Every line shown under the list: the `※` notes, then the statements.
    pub fn all_notes(&self) -> Vec<String> {
        self.notes.iter().chain(&self.statements).cloned().collect()
    }
}

/// The text is the channel code itself ("신청불필요"), not a description.
fn application_code_only(program: &Program, application: &str) -> bool {
    program.application_method.as_deref().map(str::trim) == Some(application)
        && mazimi_core::application_workflow::enumerated_only(application)
}

/// A line that is no paper to submit, with the lines written under it: they
/// say what is needed after all.
fn with_lines(item: &documents::DocumentItem) -> String {
    let lines: Vec<&str> = item
        .description
        .iter()
        .flat_map(|d| d.lines())
        .skip(usize::from(item.group.is_some()))
        .collect();
    if lines.is_empty() {
        item.name.clone()
    } else {
        format!("{} ({})", item.name, lines.join(", "))
    }
}

/// The documents of one notice, from its documents field and its own
/// application text. Ids are stable: derived from the programme and the item.
fn official(program: &Program, application: Option<&str>) -> RequiredDocuments {
    use sha2::{Digest, Sha256};
    let field = program
        .submission_documents
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty());
    let unfilled = documents::states_none(field);
    let application = application.unwrap_or_default();
    let (list, source) = if unfilled {
        (documents::in_application(application), "application_text")
    } else {
        (documents::split(field), "official_text")
    };
    let list = list.unwrap_or_default();
    let mut statements: Vec<String> = Vec::new();
    let mut looked_up: Vec<(Option<String>, Vec<String>)> = Vec::new();
    let mut items = Vec::new();
    // "온라인 신청: 서류 없음" speaks for one channel, not for the notice.
    let general = |line: &str| {
        line.split_once([':', '：'])
            .is_none_or(|(label, _)| label.contains("서류"))
    };
    let nothing_needed = list
        .items
        .iter()
        .any(|i| i.role == Role::NotNeeded && general(&i.name))
        && list
            .items
            .iter()
            .all(|i| matches!(i.role, Role::NotNeeded | Role::OfficialCheck));
    let submitted: String = list
        .items
        .iter()
        .filter(|i| matches!(i.role, Role::Applicant | Role::Conditional))
        .map(|i| format!("{}\n{}\n", i.name, i.description.as_deref().unwrap_or("")))
        .collect();
    let entries = list
        .items
        .into_iter()
        .enumerate()
        .flat_map(|(index, item)| {
            documents::official_papers(item)
                .into_iter()
                .map(move |item| (index, item))
        });
    for (index, mut item) in entries {
        // Officials can look it up, and the application text still asks for
        // it (online and on a visit, or without consent).
        if item.role == Role::OfficialCheck
            && documents::names_paper(application, &item.name)
            && !documents::names_paper(&submitted, &item.name)
        {
            item.role = Role::Conditional;
        }
        let qualifier = item.qualifier().map(str::to_owned);
        match item.role {
            // A bare "해당없음" says what it is about only with its title.
            Role::NotNeeded if documents::states_none(Some(&item.name)) => {
                statements.extend(item.group.map(|g| format!("{g}: {}", item.name)))
            }
            Role::NotNeeded => statements.push(with_lines(&item)),
            Role::OfficialCheck if documents::states_none(Some(&item.name)) => {}
            Role::OfficialCheck => {
                let name = with_lines(&item);
                match looked_up.iter_mut().find(|(g, _)| *g == item.group) {
                    Some((_, names)) => names.push(name),
                    None => looked_up.push((item.group, vec![name])),
                }
            }
            Role::Applicant | Role::Conditional => {
                let digest = Sha256::digest(format!("{}\0{index}\0{}", program.id, item.name));
                let mut bytes = [0u8; 16];
                bytes.copy_from_slice(&digest[..16]);
                items.push(RequiredDocument {
                    id: uuid::Builder::from_sha1_bytes(bytes).into_uuid(),
                    document_name: item.name,
                    description: item.description,
                    is_required: item.is_required,
                    sort_order: Some(items.len() as i32 + 1),
                    source,
                    role: item.role,
                    qualifier,
                    group: item.group,
                });
            }
        }
    }
    statements.extend(looked_up.into_iter().map(|(group, names)| {
        let names = names.join(", ");
        match group {
            Some(group) => format!("{}: {names}", group.trim_end_matches(':').trim_end()),
            None => names,
        }
    }));
    let mut notes = list.notes;
    if source == "application_text" {
        statements.append(&mut notes);
    }
    // "해당없음" counts only with a second place that agrees: the application
    // text denies documents, or the notice takes no application at all (its
    // channel code, and its text when it has one).
    let confirmed = documents::denies(application)
        || (!documents::mentions_documents(application)
            && (application.is_empty()
                || documents::states_none(Some(application))
                || documents::needs_no_application(application)
                || application_code_only(program, application))
            && mazimi_core::application_workflow::classify(program.application_method.as_deref())
                .no_application_required);
    let none_required = nothing_needed || (unfilled && items.is_empty() && confirmed);
    RequiredDocuments {
        none_required,
        items,
        notes,
        statements,
        // As the source wrote it, spaces and all: the checklist's revision
        // hashes it, and a trimmed copy would reset saved progress.
        text: program
            .submission_documents
            .clone()
            .filter(|_| field.is_some() && (!unfilled || none_required)),
    }
}

/// The programme's required documents (module docs).
pub async fn load(
    connection: &mut sqlx::PgConnection,
    program: &Program,
) -> Result<RequiredDocuments, sqlx::Error> {
    let curated: Vec<RequiredDocument> =
        sqlx::query_as::<_, (Uuid, String, Option<String>, Option<bool>, Option<i32>)>(
            "SELECT id, document_name, description, is_required, sort_order
             FROM program_documents WHERE program_id = $1
             ORDER BY sort_order ASC, document_name ASC",
        )
        .bind(program.id)
        .fetch_all(&mut *connection)
        .await?
        .into_iter()
        .map(
            |(id, document_name, description, is_required, sort_order)| RequiredDocument {
                id,
                document_name,
                description,
                is_required,
                sort_order,
                source: "curated",
                role: Role::Applicant,
                qualifier: None,
                group: None,
            },
        )
        .collect();
    let application = super::application_procedure::method_text(program).map(|(text, _)| text);
    let stated = official(program, application);
    Ok(if curated.is_empty() {
        stated
    } else {
        RequiredDocuments {
            items: curated,
            text: stated.text,
            ..Default::default()
        }
    })
}

/// The item names of [`load`] for several programmes in one query (the
/// 신청 이력 list).
pub async fn names(
    connection: &mut sqlx::PgConnection,
    programs: &[&Program],
) -> Result<std::collections::HashMap<Uuid, Vec<String>>, sqlx::Error> {
    let ids: Vec<Uuid> = programs.iter().map(|p| p.id).collect();
    let mut curated: std::collections::HashMap<Uuid, Vec<String>> =
        std::collections::HashMap::new();
    for (program_id, name) in sqlx::query_as::<_, (Uuid, String)>(
        "SELECT program_id, document_name FROM program_documents
         WHERE program_id = ANY($1)
         ORDER BY program_id, sort_order ASC, document_name ASC",
    )
    .bind(&ids)
    .fetch_all(&mut *connection)
    .await?
    {
        curated.entry(program_id).or_default().push(name);
    }
    // List rows carry no raw payload: the application text of the rows whose
    // documents field is empty of content is read here.
    let unfilled: Vec<Uuid> = programs
        .iter()
        .filter(|p| documents::states_none(p.submission_documents.as_deref()))
        .map(|p| p.id)
        .collect();
    let applications: std::collections::HashMap<Uuid, Option<String>> = sqlx::query_as(
        "SELECT id, CASE WHEN source_type = 'gov_benefits'
                    THEN COALESCE(NULLIF(btrim(raw_payload #>> '{detail,신청방법}'), ''), application_method)
                    ELSE application_method END
         FROM programs WHERE id = ANY($1)",
    )
    .bind(&unfilled)
    .fetch_all(&mut *connection)
    .await?
    .into_iter()
    .collect();
    Ok(programs
        .iter()
        .map(|program| {
            let names = curated.remove(&program.id).unwrap_or_else(|| {
                let application = applications.get(&program.id).cloned().flatten();
                official(program, application.as_deref())
                    .items
                    .into_iter()
                    .map(|item| item.document_name)
                    .collect()
            });
            (program.id, names)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stated(field: &str, method: &str, detail: &str) -> RequiredDocuments {
        let program = super::super::application_procedure::tests::program(
            "gov_benefits",
            serde_json::json!({
                "application_method": method,
                "submission_documents": field,
                "raw_payload": {"detail": {"신청방법": detail}},
            }),
        );
        let text = super::super::application_procedure::method_text(&program).map(|(t, _)| t);
        official(&program, text)
    }

    fn names(documents: &RequiredDocuments, required: bool) -> Vec<&str> {
        documents
            .items
            .iter()
            .filter(|i| i.required() == required)
            .map(|i| i.document_name.as_str())
            .collect()
    }

    #[test]
    fn a_lone_none_is_unknown_until_the_application_text_agrees() {
        // The application text lists papers: they are the list.
        let d = stated(
            "해당없음",
            "방문신청",
            "○ 방문 신청\r\n - 구비서류 : 신분증, 신청서, 재학증명서(해당자)",
        );
        assert!(!d.none_required);
        assert_eq!(names(&d, true), ["신분증", "신청서"]);
        assert_eq!(names(&d, false), ["재학증명서(해당자)"]);
        assert!(d.items.iter().all(|i| i.source == "application_text"));
        assert_eq!(
            d.all_notes(),
            ["구비서류 : 신분증, 신청서, 재학증명서(해당자)"]
        );
        // It names papers without a list, or says nothing: unknown.
        for detail in ["○ 신청서를 작성하여 방문 제출", "○ 방문 신청"] {
            let d = stated("해당없음", "방문신청", detail);
            assert!(!d.none_required && d.items.is_empty(), "{detail}");
            assert_eq!(d.text, None, "{detail}");
        }
        // A second statement, or no application at all: none.
        for (method, detail) in [
            ("방문신청", "○ 방문 신청\r\n - 구비서류 : 없음"),
            (
                "신청불필요",
                "해당 서비스는 신청없이 자동적으로 제공됩니다.",
            ),
        ] {
            assert!(stated("해당없음", method, detail).none_required, "{detail}");
        }
        assert!(!stated("", "신청불필요", "").none_required);
        // The code says nobody applies, the text describes an application.
        assert!(!stated("해당없음", "신청불필요", "○ 온라인 신청 : 전북시민대학").none_required);
        // Nothing from the applicant, the rest looked up by officials.
        let d = stated(
            "○ 신청인 제출서류\n- 별도 구비서류 없음\n○ 공무원 확인가능 서류(신청인 미제출 서류)\n- 장애인증명서",
            "방문신청",
            "방문 신청",
        );
        assert!(d.none_required && d.items.is_empty());
        // 무인항공이용 공동방제: online needs nothing, a visit needs an ID.
        let d = stated(
            "1. 온라인 신청: 별도 구비서류 없음\n2. 방문신청\n○ 필수 : 신분증",
            "방문신청",
            "방문 신청",
        );
        assert!(!d.none_required, "{:?}", d.statements);
    }

    #[test]
    fn only_what_the_applicant_submits_is_listed() {
        let d = stated(
            "○ 신청인 제출서류\n- 신분증\n- 신청서\n- 온라인신청:별도구비서류없음\n○ 공무원 확인가능 서류(신청인 미제출 서류)\n- 주민등록등본\n- 가족관계증명서",
            "방문신청",
            "방문 신청",
        );
        assert_eq!(names(&d, true), ["신분증", "신청서"]);
        assert_eq!(names(&d, false), Vec::<&str>::new());
        assert_eq!(
            d.statements,
            [
                "온라인신청:별도구비서류없음",
                "공무원 확인가능 서류(신청인 미제출 서류): 주민등록등본, 가족관계증명서"
            ]
        );
        assert!(!d.none_required);
    }

    #[test]
    fn a_paper_an_applicant_may_need_stays_to_prepare() {
        let d = stated(
            "1. 신청서\n2. 위임장(대리인 신청 시)\n3. [선택] 가점사항 증빙서류(해당 시)",
            "방문신청",
            "방문 신청",
        );
        let prepare: Vec<&str> = d
            .items
            .iter()
            .filter(|i| i.to_prepare())
            .map(|i| i.document_name.as_str())
            .collect();
        assert_eq!(prepare, ["신청서", "위임장(대리인 신청 시)"]);
        assert_eq!(names(&d, true), ["신청서"]);
    }

    /// The papers officials look up keep their names in the note, also when
    /// they stand under an unread title (2ea4849f, c680d47c, a36ee66a).
    #[test]
    fn official_checks_name_their_papers() {
        for (text, note) in [
            (
                "○ 신청인이 제출해야 하는 서류\n  - 신청서 1부\n\n○ 공무원이 확인해야 하는 서류.(필요한 경우, 별도 서류)\n - 소득 증빙자료(건강보험료 납부확인서)\n - 출생증명서(출생신고 전)",
                "공무원이 확인해야 하는 서류.(필요한 경우, 별도 서류): 소득 증빙자료(건강보험료 납부확인서), 출생증명서(출생신고 전)",
            ),
            (
                "○신청인 제출서류 \n서비스신청서\n개인정보제공동의서 \n\n○공무원 확인가능 서류 \n생계의료 수급자 증명서 \n가족관계증명서",
                "공무원 확인가능 서류: 생계의료 수급자 증명서, 가족관계증명서",
            ),
            (
                "○ 신청인 제출서류: 진료비영수증, 통장사본\n\n○ 공무원 확인가능 서류(신청인 미제출 서류)\n - 주민등록 등본(행정정보공동이용 동의자)",
                "공무원 확인가능 서류(신청인 미제출 서류): 주민등록 등본(행정정보공동이용 동의자)",
            ),
        ] {
            assert_eq!(stated(text, "방문신청", "방문 신청").statements, [note]);
        }
        // 814e5ccc: what follows "해당없음" is still said.
        let d = stated(
            "- 온라인 신청: 신분증\n- 대리 신청: 해당없음\n_현장 확인: 증빙서류를 직접 제출해야 합니다.",
            "방문신청",
            "방문 신청",
        );
        assert_eq!(
            d.statements,
            ["대리 신청: 해당없음 (_현장 확인: 증빙서류를 직접 제출해야 합니다.)"]
        );
    }

    /// Papers under an official-check title that the row asks for elsewhere,
    /// or waives only with consent, stay to prepare: f1562b4d, faa7dc26,
    /// a36ee66a, 5b3778ac.
    #[test]
    fn an_official_check_the_row_asks_for_elsewhere_stays_to_prepare() {
        let conditional = |field: &str, detail: &str| -> Vec<String> {
            stated(field, "방문신청", detail)
                .items
                .into_iter()
                .filter(|i| i.role == Role::Conditional && i.to_prepare() && !i.required())
                .map(|i| i.document_name)
                .collect()
        };
        assert_eq!(
            conditional(
                "1.신청인 제출서류\n- 신청서\n- 진료영수증\n\n2. 공무원 확인가능 서류\n- 통장사본",
                "○ 방문 신청\n - 진단서 제출시 진료비 계산서 영수증 및 통장사본 함께 제출"
            ),
            ["통장사본"]
        );
        assert_eq!(
            conditional(
                "○ 신청인 제출 서류\n- 공통: 신분증\n- 분만비: 출생증명서\n○ 공무원 확인가능 서류(신청인 미제출 서류)\n- 주민등록등본\n※ 행정정보공동이용 사전 동의 필요",
                "○ 방문 신청\n - 구비서류\n · 공통 : 신분증, 혼인관계증명서(상세), 등본\n · 분만비 : 출생증명서"
            ),
            ["주민등록등본"]
        );
        assert_eq!(
            conditional(
                "○ 신청인 제출서류: 진료비영수증, 통장사본\n\n○ 공무원 확인가능 서류(신청인 미제출 서류)\n - 주민등록 등본(행정정보공동이용 동의자)",
                "○ 방문 신청\n - 구비서류 : 신청서, 주민등록등본, 통장사본,"
            ),
            ["주민등록 등본(행정정보공동이용 동의자)"]
        );
        assert_eq!(
            conditional(
                "* 신청인제출서류\n -진료비 영수증\n* 공무원 확인 가능 서류(신청인 미제출 서류)\n -주민등록등본 1부\n -보호자 통장사본\n※ 행정정보의 공동이용을 통한 확인에 동의 할 경우 제출생략가능한 서류",
                "보건소 방문신청"
            ),
            ["주민등록등본 1부", "보호자 통장사본"]
        );
        // 648b7c4b: nothing else in the row asks the applicant for them.
        assert!(conditional(
            "○ 신청인 제출서류\n - 신분증\n - 장애인증명서\n○ 공무원 확인가능 서류\n - 시술의뢰서\n - 진료기록부\n※ 사전 동의 필요",
            "○ 방문 신청\n - 보건소 : 방문신청 또는 전화"
        )
        .is_empty());
        // Said not to be needed, or already the applicant's: no second entry.
        let field =
            "○ 신청인 제출서류: 신청서, 통장사본\n○ 공무원 확인 서류: 통장사본, 주민등록등본";
        assert!(conditional(
            field,
            "구비서류 : 신청서, 통장사본\n주민등록등본 제출 불필요"
        )
        .is_empty());
    }

    /// One JSON line per row of a catalogue export, for a before/after
    /// comparison: `DOCUMENTS_EXPORT` (rows as `to_jsonb(programs)`) and
    /// `DOCUMENTS_OUT`.
    #[test]
    #[ignore = "needs DOCUMENTS_EXPORT and DOCUMENTS_OUT"]
    fn documents_coverage() {
        use std::io::{BufRead, Write};
        let export = std::fs::File::open(std::env::var("DOCUMENTS_EXPORT").unwrap()).unwrap();
        let mut out = std::fs::File::create(std::env::var("DOCUMENTS_OUT").unwrap()).unwrap();
        for line in std::io::BufReader::new(export).lines() {
            let mut row: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
            let raw = row["raw_payload"].take();
            let mut program: Program = serde_json::from_value(row).unwrap();
            program.raw_payload = Some(raw);
            let policy =
                crate::services::application_policy::with_resources(&program, Default::default());
            let procedure = super::super::application_procedure::derive(&program, &policy);
            let method = super::super::application_procedure::method_text(&program).map(|(t, _)| t);
            let field = program.submission_documents.as_deref();
            let listed = documents::split(field).unwrap_or_default().items;
            let now = official(&program, method);
            let line = serde_json::json!({
                "id": program.id, "source": program.source_type, "title": program.title,
                "field": field, "method": method,
                "listed": listed.iter().map(|i| &i.name).collect::<Vec<_>>(),
                "states_none": documents::states_none(field),
                "items": now.items, "statements": now.statements, "notes": now.notes,
                "none": now.none_required, "text": now.text,
                "procedure": procedure.text_lines().iter().map(|(t, _)| t).collect::<Vec<_>>(),
                "steps": procedure.steps,
            });
            writeln!(out, "{line}").unwrap();
        }
    }
}
