//! Channel-specific assistance. A catalogue detail is navigation to information
//! only. It cannot upgrade a notice to an application, grant permissions or
//! change a saved checklist.
use super::{application_policy::ApplicationPolicy, application_procedure, program_content};
use mazimi_core::{display_text, models::Program};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Serialize)]
pub struct Assistance {
    pub mode: &'static str,
    pub channels: Vec<&'static str>,
    pub period: Option<String>,
    pub office: Option<String>,
    pub inquiry: Option<String>,
    pub instructions: Vec<String>,
    pub method_hints: Vec<&'static str>,
    pub record: Option<Record>,
}

#[derive(Debug, Serialize)]
pub struct Record {
    pub site: &'static str,
    pub id: String,
    pub fingerprint: String,
}

fn record_match(p: &Program, value: &str) -> Option<(&'static str, String)> {
    let key = p.source_id.as_deref()?;
    let url = reqwest::Url::parse(value).ok()?;
    if url.as_str() != value
        || url.fragment().is_some()
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.scheme() != "https"
    {
        return None;
    }
    let source = p.source_type.as_str();
    if matches!(source, "national_welfare" | "local_welfare") {
        let id = key.strip_prefix(source)?.strip_prefix('_')?;
        let code = if source == "local_welfare" {
            "02"
        } else {
            "01"
        };
        let digits = id.strip_prefix("WLF")?;
        if digits.len()!=8 || !digits.bytes().all(|b| b.is_ascii_digit()) ||
            value != format!("https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId={id}&wlfareInfoReldBztpCd={code}") {
            return None;
        }
        return Some((
            if code == "01" {
                "bokjiro_national"
            } else {
                "bokjiro_local"
            },
            id.to_owned(),
        ));
    }
    if !program_content::same_record(source, key, value) || key.len() > 48 {
        return None;
    }
    if url.host_str() == Some("plus.gov.kr") {
        let mut keys = std::collections::HashSet::new();
        if !url.query_pairs().all(|(k, _)| keys.insert(k)) || value.contains('%') {
            return None;
        }
    }
    match source {
        "gov_benefits" => Some(("gov24", key.to_owned())),
        "youth_center" => Some(("youth", key.to_owned())),
        _ => None,
    }
}

pub fn record(p: &Program, policy: &ApplicationPolicy, revision: &str) -> Option<Record> {
    let d = policy.notice_destination.as_ref()?;
    if !policy.can_prepare
        || d.evidence != "link_resolver"
        || d.kind != "information"
        || policy.can_submit
        || policy.can_autofill
        || restricted(p)
    {
        return None;
    }
    let (site, id) = record_match(p, &d.url)?;
    let bytes = serde_json::to_vec(&(p.id, revision, site, &id, &d.url)).ok()?;
    Some(Record {
        site,
        id,
        fingerprint: format!("{:x}", Sha256::digest(bytes)),
    })
}

fn restricted(p: &Program) -> bool {
    matches!(
        p.program_type.as_str(),
        "financial_product" | "loan" | "finance" | "financial" | "savings"
    ) || p.source_type == "fss_financial"
        || p.benefit_category.as_deref() == Some("finance")
}

fn usable(value: &str) -> bool {
    let compact = value.split_whitespace().collect::<String>();
    !matches!(
        compact.as_str(),
        "" | "없음" | "-" | "해당없음" | "직접입력" | "기타" | "null" | "해당사항없음" | "미정"
    ) && !value.contains("://")
        && !value.contains("www.")
        && !value.contains('@')
        && !value.contains(['<', '>'])
}

pub fn derive(p: &Program, policy: &ApplicationPolicy, record: Option<Record>) -> Assistance {
    let proc = application_procedure::derive(p, policy);
    let line = |label: &str| {
        proc.lines
            .iter()
            .find(|l| l.label == label)
            .and_then(|l| l.value.as_ref())
            .filter(|s| usable(s))
            .cloned()
    };
    // Only the source's method field opens a channel here; one that is read
    // from the notice's text stays a hint to confirm.
    let channels: Vec<_> = policy
        .field_workflow
        .channels
        .iter()
        .filter_map(|c| (!matches!(c.id, "unknown" | "not_required")).then_some(c.id))
        .collect();
    let method = p
        .raw_payload
        .as_ref()
        .filter(|_| p.source_type == "gov_benefits")
        .and_then(|v| v.pointer("/detail/신청방법"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .or(p.application_method.as_deref())
        .filter(|s| s.len() <= 12000);
    let compact = method
        .unwrap_or_default()
        .split_whitespace()
        .collect::<String>();
    let referral = [
        "개인신청불가",
        "개별신청불가",
        "학교장추천필수",
        "개인접수불가",
        "기관추천필수",
        "학교추천필수",
    ]
    .iter()
    .any(|s| compact.contains(s));
    // A second field can help explain a placeholder. It never overrides a
    // stored channel or activates any web, submission or application tool.
    let method_hints = if channels.is_empty()
        && !policy.workflow.no_application_required
        && !referral
        && policy.can_prepare
        && !restricted(p)
        && p.source_type == "gov_benefits"
    {
        super::application_workflow::classify(method)
            .channels
            .into_iter()
            .filter_map(|c| {
                let text = c.evidence.split_whitespace().collect::<String>();
                let words: &[&str] = match c.id {
                    "visit" => &["방문신청", "방문접수", "방문제출", "현장접수"],
                    "phone" => &["전화신청", "전화접수", "유선신청"],
                    "email" => &["이메일신청", "이메일접수", "전자우편신청", "이메일제출"],
                    "postal" => &["우편신청", "우편접수", "우편제출"],
                    "online" => &["인터넷신청", "온라인신청", "온라인접수", "홈페이지에서신청"],
                    "fax" => &["팩스신청", "팩스접수", "팩스제출"],
                    _ => &[],
                };
                words.iter().any(|s| text.contains(s)).then_some(c.id)
            })
            .collect()
    } else {
        vec![]
    };
    let mode = if !policy.can_prepare {
        "unavailable"
    } else if restricted(p) {
        "restricted"
    } else if referral {
        "referral"
    } else if policy.workflow.no_application_required {
        "automatic"
    } else if matches!(
        p.program_type.as_str(),
        "corporate_benefit" | "campus_benefit"
    ) && channels.is_empty()
    {
        "redeem"
    } else if channels.len() > 1 {
        "choose"
    } else {
        channels.first().copied().unwrap_or("confirm")
    };
    let mut instructions = Vec::<String>::new();
    // Reuse the detail page's public, segmented procedure. Do not include
    // screening or infer eligibility from applicant or contact text.
    for step in proc
        .steps
        .iter()
        .filter(|s| !matches!(s.source, "screening_method" | "srngMthdCn"))
    {
        let text = match &step.detail {
            Some(detail) => format!("{} · {}", step.title, detail),
            None => step.title.clone(),
        };
        if usable(&text) && !instructions.contains(&text) {
            instructions.push(text);
        }
        if instructions.len() == 3 {
            break;
        }
    }
    if instructions.is_empty() {
        for text in display_text::normalize(method.filter(|s| s.len() <= 12000)).lines {
            if usable(&text)
                && !super::application_workflow::enumerated_only(&text)
                && !instructions.contains(&text)
            {
                instructions.push(text);
            }
            if instructions.len() == 3 {
                break;
            }
        }
    }
    for text in &mut instructions {
        if let Some((end, _)) = text.char_indices().nth(220) {
            text.truncate(end);
            text.push('…');
        }
    }
    Assistance {
        mode,
        channels,
        period: line("신청 기간"),
        office: line("방문 신청"),
        inquiry: line("전화 문의"),
        instructions,
        method_hints,
        record,
    }
}

/// Projection for scripts/ai/application_inventory.sql. Never resolve or visit
/// any site here. If reviewed resources exist, flag that row for a live plan
/// check instead of claiming the static projection proved the current route.
pub fn inventory(row: serde_json::Value) -> Result<serde_json::Value, serde_json::Error> {
    use super::application_destination::{LinkState, SelectedLink};
    use super::{application_policy, application_preparation, application_resources};
    use serde_json::{json, Value};
    let mut p: Program = serde_json::from_value(row["program"].clone())?;
    program_content::apply_guide(&mut p);
    let link = |v: &Value| {
        Some(SelectedLink {
            url: v["url"].as_str()?.to_owned(),
            kind: v["kind"].as_str()?.to_owned(),
            access: v["access"].as_str().unwrap_or("direct").to_owned(),
        })
    };
    let link = match row["state"].as_str() {
        Some("none") => LinkState::Resolved {
            selected: None,
            notice: None,
        },
        Some("selected") if row["selected"].is_object() => LinkState::Resolved {
            selected: link(&row["selected"]),
            notice: link(&row["notice"]),
        },
        _ => LinkState::Pending,
    };
    let resources = application_resources::Resources {
        link,
        ..Default::default()
    };
    let policy = application_policy::with_resources(&p, resources);
    let navigation = if row["notice_ok"] == true {
        record(&p, &policy, "inventory")
    } else {
        None
    };
    let a = derive(&p, &policy, navigation);
    let page = row["application_ok"] == true
        && policy.destination.as_ref().is_some_and(|d| {
            matches!(d.kind, "application" | "login_required")
                && d.evidence == "link_resolver"
                && !d.url.contains("&amp;")
        });
    let form = application_preparation::form_route(&policy, page, None, false);
    Ok(
        json!({"id":p.id,"title":p.title,"source":p.source_type,"type":p.program_type,
         "provider":p.provider_name,"mode":a.mode,"channels":a.channels,
         "restricted":restricted(&p),"can_prepare":policy.can_prepare,
         "record":a.record.map(|r|r.site),"hints":a.method_hints,"steps":a.instructions.len(),
         "inquiry":a.inquiry.is_some(),"office":a.office.is_some(),"period":a.period.is_some(),
         "form":form,"review_live":row["verified"]!=0,"candidates":row["candidates"],
         "notice_status":if row["notice"].is_null() {"missing"} else if row["notice_ok"]==true {"listed"} else {"recheck"}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::application_policy;
    use serde_json::json;
    fn p(source: &str, id: &str) -> Program {
        serde_json::from_value(json!({"id":uuid::Uuid::nil(),"source_type":source,"source_id":id,"program_type":"benefit","title":"지원","program_status":"active","is_active":true,"created_at":chrono::Utc::now(),"updated_at":chrono::Utc::now(),"application_method":"직접입력","official_url":"https://www.example.org/notice"})).unwrap()
    }
    #[test]
    fn records_are_bound_to_one_source_program_and_path() {
        for (source,id,addr) in [
            ("gov_benefits","S123","https://plus.gov.kr/portal/benefitV2/benefitTotalSrvcList/benefitSrvcDtl?svcSeq=123&bnefType=all&svcId=S123"),
            ("gov_benefits","S123","https://www.gov.kr/portal/rcvfvrSvc/dtlEx/S123"),
            ("youth_center","123","https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/123"),
            ("national_welfare","national_welfare_WLF00000001","https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000001&wlfareInfoReldBztpCd=01"),
            ("local_welfare","local_welfare_WLF00000001","https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000001&wlfareInfoReldBztpCd=02")
        ] {
            let program=p(source,id);
            assert!(record_match(&program,addr).is_some());
            for value in [format!("{addr}#x"),format!("{addr}1"),format!("{addr}&svcSeq=333"),format!("{addr}&next=x"),addr.replace("https://","https://someone@"),addr.replace(".kr/",".kr.invalid/")] {
                assert!(record_match(&program,&value).is_none(),"{value}");
            }
            assert!(record_match(&p(source,"unsafe"),addr).is_none());
        }
    }
    #[test]
    fn public_hints_never_supply_a_channel_or_enable_submission() {
        let mut program = p("gov_benefits", "S123");
        for (method, expected, hints) in [
            (
                "우편 접수 또는 이메일 제출",
                "confirm",
                vec!["email", "postal"],
            ),
            ("방문신청 불가", "confirm", vec![]),
            ("개인 신청 불가. 학교장 추천 필수", "referral", vec![]),
            ("전화 문의", "confirm", vec![]),
            ("온라인 신청", "confirm", vec!["online"]),
        ] {
            program.raw_payload = Some(json!({"detail":{"신청방법":method}}));
            let policy = application_policy::with_resources(&program, Default::default());
            let help = derive(&program, &policy, None);
            assert_eq!(expected, help.mode);
            assert_eq!(help.method_hints, hints);
            assert!(help.channels.is_empty());
            assert!(!policy.can_autofill && !policy.can_submit);
        }
    }

    /// 9772a02a: "O 온라인신청" was shown for its mark alone. The card says the
    /// channel by its title, and keeps the period and whom to ask.
    #[test]
    fn a_step_that_only_names_the_channel_leaves_a_card_that_says_something() {
        let mut program = p("gov_benefits", "S123");
        program.application_method = Some("기타 온라인신청".into());
        program.raw_payload = Some(json!({
            "신청방법": "기타 온라인신청", "신청기한": "가입한 날부터 3년 이내",
            "전화문의": "퇴직연금 고객센터 1661-0075",
            "serviceDetail": {
                "신청방법": "O 온라인신청\r\n - 푸른씨앗 : https://pension.example.org",
            },
        }));
        let policy = application_policy::with_resources(&program, Default::default());
        let help = derive(&program, &policy, None);
        assert_eq!((help.mode, &help.channels[..]), ("online", &["online"][..]));
        assert!(help.period.is_some() && help.inquiry.is_some());
        assert!(help.instructions.is_empty(), "{:?}", help.instructions);
    }
}
