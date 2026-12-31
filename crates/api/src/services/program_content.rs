//! Display-only supplement to the brief list summary. Only documented public
//! fields are allowed. None of this text establishes personal eligibility.
use super::{application_destination, stated_conditions};
use chrono::{DateTime, Datelike, Utc};
use mazimi_core::{
    display_text,
    intake::{self, stated_period, Evidence, Intake, Phase},
    intake_rounds,
    models::Program,
    notice_format, notice_gate, notice_pieces, notice_rules, scholarship, seoul_date,
    stated_window::{self, After, StatedWindow},
};
use std::sync::LazyLock;

fn past_year_only(text: &str, current_year: i32) -> bool {
    matches!(
        stated_window::read(text),
        StatedWindow::Dated { year, after, .. } if year < current_year && after != After::Lasting
    )
}

fn add(lines: &mut Vec<String>, label: &str, value: Option<&str>) {
    let Some(value) = value.filter(|s| s.len() <= 24000) else {
        return;
    };
    for item in display_text::normalize(Some(value)).lines {
        let suffix = format!(" · {item}");
        if display_text::says_nothing(&item)
            || lines
                .iter()
                .any(|line| line == &item || line.ends_with(&suffix))
        {
            continue;
        }
        lines.push(if label.is_empty() {
            item
        } else {
            format!("{label} · {item}")
        });
    }
}

pub fn old_schedule(p: &Program, year: i32) -> bool {
    stated_period(p).is_some_and(|text| past_year_only(text, year))
}

/// Whether nothing is known of the row's intake this year but that last
/// year's was closed, by a badge or by a reviewed round that has lapsed.
fn reopened(p: &Program, now: DateTime<Utc>) -> bool {
    let stated = intake::window(p);
    let today = seoul_date(now);
    let badge = matches!(stated, StatedWindow::Closed { until: Some(until), .. } if until <= today);
    let lapsed = || {
        let round = intake_rounds::lapsed(p, now).map(|round| seoul_date(round.closes_at));
        round.is_some_and(|closed| {
            closed.year() < today.year()
                && intake::last_intake(stated, p.application_start_at, p.application_end_at)
                    .is_none_or(|start| start <= closed)
        })
    };
    p.effective_deadline().is_none()
        && p.intake_at(now).phase == Phase::Unknown
        && (badge || lapsed())
}

pub fn schedule_note(p: &Program) -> Option<&'static str> {
    schedule_note_at(p, Utc::now())
}

fn schedule_note_at(p: &Program, now: DateTime<Utc>) -> Option<&'static str> {
    if p.program_type == "corporate_benefit" {
        return None;
    }
    if let Some(round) = Evidence::of(p).round(now) {
        return Some(&round.period);
    }
    if old_schedule(p, mazimi_core::seoul_year(now)) || reopened(p, now) {
        return Some(
            "이전 연도 신청 일정만 확인돼요. 올해 모집 여부와 기한을 운영 기관에 확인하세요.",
        );
    }
    if let Some(round) = scholarship::for_program(p) {
        return Some(&round.period);
    }
    static INDICATOR: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"추천|\s내부\s*마감|기관별|학교별|별도\s*마감").unwrap()
    });
    let raw = p.raw_payload.as_ref().unwrap_or(&serde_json::Value::Null);
    let cues = [
        p.application_method.as_deref(),
        raw["추천필요여부 상세내용"].as_str(),
        raw["detail"]["신청방법"].as_str(),
        raw["신청기한"].as_str(),
        raw["aplyYmd"].as_str(),
    ];
    INDICATOR.is_match(&cues.into_iter().flatten().collect::<Vec<_>>().join(" "))
        .then_some("학교나 기관의 추천을 거쳐야 한다면 공고 마감 전에 내부 접수가 끝날 수 있어요. 담당 부서에 먼저 확인하세요.")
}

/// Whether the row may be recommended and prepared for at `now`: published
/// and taking applications as far as its intake says. A yearly season that is
/// out stays, ranked down.
pub fn can_recommend(p: &Program, now: DateTime<Utc>) -> bool {
    can_recommend_in(p, &p.intake_at(now), now)
}

/// [`can_recommend`] with the row's intake already read (the catalogue
/// snapshot keeps each row's schedule).
pub(crate) fn can_recommend_in(p: &Program, intake: &Intake, now: DateTime<Utc>) -> bool {
    if p.program_type == "corporate_benefit" {
        return p.is_currently_available(now) && !mazimi_core::is_flash_sale(&p.title);
    }
    p.is_active
        && p.program_status != "review_required"
        && (intake.may_be_open() || intake.phase == Phase::OffSeason)
}

/// Apply only verified changes to the current in-memory record. Run after
/// loading signed evidence, before building a response or a checklist.
pub(crate) fn apply_guide(p: &mut Program) {
    if p.source_type != "scholarship" || p.program_type != "scholarship" {
        return;
    }
    if let Some(round) = scholarship::for_program(p) {
        p.application_end_at = round.limit(p.application_end_at);
        p.application_method = Some(round.method.clone());
    }
    if p.screening_method.is_none() {
        p.screening_method = p.raw_payload.as_ref().and_then(scholarship::screening);
    }
    if p.summary
        .as_deref()
        .is_some_and(|s| scholarship::suspect_amount(p, s))
    {
        let valid = display_text::normalize(p.summary.as_deref())
            .lines
            .into_iter()
            .filter(|line| !scholarship::suspect_amount(p, line))
            .collect::<Vec<_>>();
        p.summary = (!valid.is_empty()).then(|| valid.join("\n"));
        p.benefit_amount_once = None;
        p.benefit_amount_monthly = None;
        p.benefit_amount_semester = None;
    }
}

/// The source texts clients print as they come (the notice's papers when no
/// list could be read, the way to apply, the screening), without the symbols
/// of a list. Run last: evidence, papers and channels are read from the stored
/// text.
pub(crate) fn show_source_texts(p: &mut Program) {
    // The clients split these two into items themselves, numbers off.
    for text in [&mut p.submission_documents, &mut p.screening_method] {
        *text = display_text::normalize(text.as_deref()).display;
    }
    // This one they print whole.
    p.application_method = p
        .application_method
        .as_deref()
        .map(super::application_procedure::unmarked)
        .filter(|text| !text.trim().is_empty());
}

/// The second value is the condition list, kept out of the award amount.
/// Do not mutate the stored summary or the fingerprint of any application.
pub fn details(p: &Program, conditions: Option<&str>) -> (Option<String>, Option<String>) {
    let original = || (p.summary.clone(), conditions.map(str::to_string));
    if p.program_type == "corporate_benefit" {
        return original();
    }
    let Some(raw) = p.raw_payload.as_ref() else {
        return original();
    };
    let mut info = display_text::normalize(p.summary.as_deref()).lines;
    let mut criteria = display_text::normalize(conditions).lines;
    let field = |key: &str| raw.get(key).and_then(|v| v.as_str());
    match p.source_type.as_str() {
        "gov_benefits" => {
            add(&mut info, "", field("지원내용"));
            add(&mut criteria, "지원 대상", field("지원대상"));
            add(&mut criteria, "선정 기준", field("선정기준"));
        }
        "youth_center" => {
            add(&mut info, "", field("plcySprtCn"));
            criteria.extend(stated_conditions::of(p).entries());
        }
        "local_welfare" if p.summary.as_deref().map(str::trim) == Some(p.title.trim()) => {
            for (label, key) in [
                ("지원 방식", "srvPvsnNm"),
                ("지원 주기", "sprtCycNm"),
                ("신청 방법", "aplyMtdNm"),
                ("담당 부서", "bizChrDeptNm"),
            ] {
                add(&mut info, label, field(key));
            }
        }
        "national_welfare" => {
            add(
                &mut criteria,
                "지원 대상",
                raw["detail"]["tgtrDtlCn"].as_str(),
            );
            add(
                &mut criteria,
                "선정 기준",
                raw["detail"]["slctCritCn"].as_str(),
            );
        }
        "scholarship" if p.program_type == "scholarship" => {
            if let Some(r) = scholarship::for_program(p) {
                for note in &r.notes {
                    add(&mut info, "", Some(note));
                }
            }
            add(&mut info, "선발 인원", field("선발인원 상세내용"));
            for (label, key) in [
                ("지원 대상", "특정자격 상세내용"),
                ("추천", "추천필요여부 상세내용"),
                ("자격 제한", "자격제한 상세내용"),
                ("성적", "성적기준 상세내용"),
                ("소득", "소득기준 상세내용"),
                ("거주 요건", "지역거주여부 상세내용"),
            ] {
                add(&mut criteria, label, field(key));
            }
        }
        _ => return original(),
    }
    info.retain(|s| s.trim() != p.title.trim() && !scholarship::suspect_amount(p, s));
    if info.is_empty() {
        if p.source_type == "gov_benefits" {
            add(&mut info, "지원 대상", field("지원대상"));
        }
        add(&mut info, "신청 방법", p.application_method.as_deref());
        add(
            &mut info,
            "운영 기관",
            field("sprvsnInstCdNm").or(p.provider_name.as_deref()),
        );
    }
    if let Some(note) = schedule_note(p) {
        if scholarship::for_program(p).is_none() {
            info.insert(0, note.into());
        }
    }
    let join = |v: Vec<String>| (!v.is_empty()).then(|| v.join("\n"));
    (join(info), join(criteria))
}

/// The conditions of a notice as people read them: every notice in the one
/// format of docs/mazimi-notice-format.md, its statements sorted by the
/// notice's own words. A notice the rules cannot sort, or whose lines
/// [`notice_gate`] finds misleading, keeps [`source_lines`].
pub fn condition_lines(p: &Program, conditions: Option<&str>) -> Vec<String> {
    let lines = source_lines(p, conditions);
    if lines.is_empty() {
        return lines;
    }
    let pieces = notice_pieces::split(p);
    notice_rules::sorting(&pieces)
        .and_then(|sorted| notice_format::lines(&pieces, &sorted))
        .filter(|sorted| notice_gate::keeps_old(&notice_pieces::texts(p), sorted).is_none())
        .unwrap_or(lines)
}

/// The items of the condition list [`details`] returns, in the order of the
/// source. A youth-centre item is a list of its own under one label, so it
/// keeps its line breaks.
fn source_lines(p: &Program, conditions: Option<&str>) -> Vec<String> {
    if p.source_type == "youth_center" {
        return stated_conditions::of(p).entries();
    }
    display_text::normalize(conditions).lines
}

/// The condition lines the detail page shows for `p`.
pub(crate) fn stated_lines(p: &Program) -> Vec<String> {
    let coded = p.normalized_payload.as_ref();
    let conditions = coded.and_then(|v| v["conditions"].as_str());
    condition_lines(p, details(p, conditions).1.as_deref())
}

/// Whether the notice writes out conditions nobody compared with a profile:
/// any line [`details`] has as one, a bonus aside. How the notice is sorted
/// for reading never adds or removes a check.
pub(crate) fn states_conditions(p: &Program) -> bool {
    if p.source_type == "youth_center" {
        return stated_conditions::of(p).requires();
    }
    let coded = p.normalized_payload.as_ref();
    let conditions = coded.and_then(|v| v["conditions"].as_str());
    !source_lines(p, details(p, conditions).1.as_deref()).is_empty()
}

/// The source notice for display, never a reviewed intake or an
/// instruction to submit. Multiple field-specific notices need a choice.
pub(crate) fn display_notice(p: &Program) -> Option<String> {
    if let Some(round) = scholarship::for_program(p) {
        return match round.notices.as_slice() {
            [one] => application_destination::resolve(Some(&one.url)).map(|d| d.url),
            [] => p.official_url.clone(),
            _ => None,
        };
    }
    exact_notice(p).or_else(|| p.official_url.clone())
}

/// Older retained youth-centre records may contain a language-specific
/// landing page. Only the typed, exact record URL may replace such a page.
pub(crate) fn exact_notice(p: &Program) -> Option<String> {
    if p.source_type != "youth_center"
        || !mazimi_core::application_resources::is_generic_portal(p.official_url.as_deref()?)
    {
        return None;
    }
    let id = p.source_id.as_deref()?;
    if id.len() != 20 || !id.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let url =
        format!("https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/{id}");
    same_record(&p.source_type, id, &url).then_some(url)
}

/// Match a platform's exact public record. Cross-posts and application
/// forms are not interchangeable with a source-platform detail.
pub(crate) fn same_record(source: &str, id: &str, url: &str) -> bool {
    if id.is_empty()
        || !id.bytes().all(|b| b.is_ascii_alphanumeric())
        || application_destination::resolve(Some(url)).is_none()
    {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    if url.fragment().is_some()
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    match (source, url.host_str().unwrap_or_default()) {
        ("gov_benefits", "plus.gov.kr") => {
            url.path() == "/portal/benefitV2/benefitTotalSrvcList/benefitSrvcDtl"
                && url.query_pairs().all(|(k, v)| match k.as_ref() {
                    "svcId" => v == id,
                    "svcSeq" => !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()),
                    "bnefType" => v == "all",
                    _ => false,
                })
                && url
                    .query_pairs()
                    .filter(|(key, _)| key == "svcId")
                    .map(|(_, v)| v)
                    .eq([id])
        }
        ("gov_benefits", "www.gov.kr") => {
            url.query().is_none() && url.path() == format!("/portal/rcvfvrSvc/dtlEx/{id}")
        }
        ("youth_center", "www.youthcenter.go.kr") => {
            url.query().is_none()
                && url.path() == format!("/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/{id}")
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn title_only_is_replaced_with_public_details_and_unsourced_dates_block_recommendation() {
        let mut p:Program=serde_json::from_value(serde_json::json!({
            "id":uuid::Uuid::new_v4(),"program_type":"benefit","source_type":"gov_benefits",
            "title":"예시 지원","summary":"예시 지원","program_status":"active","is_active":true,
            "created_at":Utc::now(),"updated_at":Utc::now(),
            "raw_payload":{"지원내용":"예시 지원","지원대상":"만 19세 청년","신청기한":"2021년 3~4월","비공개":"임의값"}
        })).unwrap();
        let (info, conditions) = details(&p, None);
        let info = info.unwrap();
        assert!(conditions.unwrap().contains("19세"));
        assert!(
            !info.contains("예시 지원") && !info.contains("임의값") && info.contains("이전 연도")
        );
        assert!(!can_recommend(&p, Utc::now()));
        p.application_end_at = Some(Utc::now() + chrono::Duration::days(3));
        assert!(can_recommend(&p, Utc::now()));
    }

    /// Installed apps print these texts and know no "ㅁ" (1c402de6, 97222f2a);
    /// the way to apply they print with every symbol (0e63ada6, b5c4db1d).
    #[test]
    fn source_texts_are_shown_without_list_symbols() {
        let shown = |field: &str, text: &str| -> Option<String> {
            let mut p: Program = serde_json::from_value(serde_json::json!({
                "id":uuid::Uuid::new_v4(),"program_type":"benefit","source_type":"youth_center",
                "title":"예시 지원","program_status":"active","is_active":true,
                "created_at":Utc::now(),"updated_at":Utc::now(), field:text
            }))
            .unwrap();
            show_source_texts(&mut p);
            serde_json::to_value(&p).unwrap()[field]
                .as_str()
                .map(str::to_owned)
        };
        assert_eq!(
            shown(
                "submission_documents",
                "ㅁ신청방법\r\n대전일자리정보망 (http://www.jobdaejeon.or.kr) 공고에 따른 신청"
            )
            .as_deref(),
            Some("신청방법\n대전일자리정보망 (http://www.jobdaejeon.or.kr) 공고에 따른 신청")
        );
        let stated = concat!(
            "ㅁ 설치*설계장려금 공통서류\r\n",
            " ㅇ장려금 신청공문(법인)\r\n",
            " ㅇ법인(개인)통장 사본(원본대조필)\r\n",
            " ㅇ사업자등록증 사본(개인은 주민등록등본)(원본대조필)\r\n",
            " ㅇ계좌입금 거래약정서  \r\n",
            " ㅇ제3자 정보제공·활용 동의서\r\n",
            "\r\n",
            "ㅁ 설치장려금 구비서류\r\n",
            " ㅇ가스냉방설비 설치장려금 신청서\r\n",
            " ㅇ고효율에너지기자재인증서[한국에너지공단 발행](원본대조필) \r\n",
            " ㅇ 가스냉방설비 구입확인서(세금계산서 또는 구매계약서) 사본(원본대조필)\r\n",
            " ㅇ 건물등기부등본 또는 건축물대장(건물 임시사용 승인서) 사본(원본대조필)\r\n",
            " ㅇ가스냉방설비 설치사진(전경 및 명판)\r\n",
            " ㅇ완성검사증명서 사본(원본대조필)[한국가스안전공사 발행](완성검사 비대상인 경우 도시가스 공급확인서)\r\n",
            " ㅇ장려금 수령동의서(집합건물에 한함)\r\n",
            " ㅇ중소기업·소상공인 확인서(신청일 기준 유효기간 이내)\r\n",
            "\r\n",
            "ㅁ 설계장려금 구비서류\r\n",
            " ㅇ 가스냉방설비 설계장려금 신청서  \r\n",
            " ㅇ 설계수행 실적 증명서류(계약서 또는 용역확인원) 사본(원본대조필)\r\n",
            " ㅇ 가스냉방설비 장비일람표·배관평면도 사본(원본대조필)\r\n",
            " ㅇ 엔지니어링 활동주체증 또는 기술사 사무소, 건축사 사무소 개설등록증 사본(원본대조필)",
        );
        let papers = concat!(
            "설치*설계장려금 공통서류\n",
            "장려금 신청공문(법인)\n",
            "법인(개인)통장 사본(원본대조필)\n",
            "사업자등록증 사본(개인은 주민등록등본)(원본대조필)\n",
            "계좌입금 거래약정서\n",
            "제3자 정보제공·활용 동의서\n",
            "설치장려금 구비서류\n",
            "가스냉방설비 설치장려금 신청서\n",
            "고효율에너지기자재인증서[한국에너지공단 발행](원본대조필)\n",
            "가스냉방설비 구입확인서(세금계산서 또는 구매계약서) 사본(원본대조필)\n",
            "건물등기부등본 또는 건축물대장(건물 임시사용 승인서) 사본(원본대조필)\n",
            "가스냉방설비 설치사진(전경 및 명판)\n",
            "완성검사증명서 사본(원본대조필)[한국가스안전공사 발행](완성검사 비대상인 경우 도시가스 공급확인서)\n",
            "장려금 수령동의서(집합건물에 한함)\n",
            "중소기업·소상공인 확인서(신청일 기준 유효기간 이내)\n",
            "설계장려금 구비서류\n",
            "가스냉방설비 설계장려금 신청서\n",
            "설계수행 실적 증명서류(계약서 또는 용역확인원) 사본(원본대조필)\n",
            "가스냉방설비 장비일람표·배관평면도 사본(원본대조필)\n",
            "엔지니어링 활동주체증 또는 기술사 사무소, 건축사 사무소 개설등록증 사본(원본대조필)",
        );
        assert_eq!(
            shown("submission_documents", stated).as_deref(),
            Some(papers)
        );
        assert_eq!(
            shown("application_method", "○ 이메일 접수: crafts_j@gdc.or.kr\n· 제출 후 접수 확인 전화 필수(062-611-5033)\n· 제출 파일은 모두 PDF로 제출").as_deref(),
            Some("이메일 접수: crafts_j@gdc.or.kr\n제출 후 접수 확인 전화 필수(062-611-5033)\n제출 파일은 모두 PDF로 제출")
        );
        assert_eq!(
            shown("screening_method", "○ 평가일시/장소: 2026. 4. 2.(목) 10:00~ / 진흥원 4층 대회의실(예정)\n· 대면평가(신청자 인터뷰: 발표 5분, 질의응답 10분 이내)\n· 결과발표: 2026. 4. 8.(수) 예정(유선 또는 문자 통보)").as_deref(),
            Some("평가일시/장소: 2026. 4. 2.(목) 10:00~ / 진흥원 4층 대회의실(예정)\n대면평가(신청자 인터뷰: 발표 5분, 질의응답 10분 이내)\n결과발표: 2026. 4. 8.(수) 예정(유선 또는 문자 통보)")
        );
        // Numbers, sites and the parts of a list of channels stay.
        assert_eq!(
            shown("application_method", "- (방문신청) 주소지 관할 동 행정복지센터 \n- (온라인신청) 정부24 (https://www.gov.kr) / HUG 안심전세포털 (https://www.khug.or.kr)").as_deref(),
            Some("(방문신청) 주소지 관할 동 행정복지센터 \n(온라인신청) 정부24 (https://www.gov.kr) / HUG 안심전세포털 (https://www.khug.or.kr)")
        );
        let channels = "기타 온라인신청||방문신청||직접입력";
        assert_eq!(
            shown("application_method", channels).as_deref(),
            Some(channels)
        );
        assert_eq!(shown("application_method", "-"), None);
    }

    /// Every notice in one format; what cannot be sorted stays as it was, and
    /// whether there is something to check is read from the source either way.
    #[test]
    fn conditions_read_in_one_format_and_decide_nothing() {
        let notice = |target: &str| -> Program {
            serde_json::from_value(serde_json::json!({
                "id":uuid::Uuid::new_v4(),"program_type":"benefit","source_type":"gov_benefits",
                "title":"예시 지원","program_status":"active","is_active":true,
                "created_at":Utc::now(),"updated_at":Utc::now(),
                "raw_payload":{"지원대상":target}
            }))
            .unwrap()
        };
        let p = notice("○ 관내 청년\n - 저소득층 우선 선발\n - 재참여자는 신청 불가");
        assert_eq!(
            stated_lines(&p),
            [
                "지원 대상: 관내 청년",
                "제외 대상: 재참여자는 신청 불가",
                "우선 선발·가산점: 저소득층 우선 선발"
            ]
        );
        assert!(states_conditions(&p));
        let p = notice("사업별 지원대상 상이");
        assert_eq!(stated_lines(&p), ["지원 대상 · 사업별 지원대상 상이"]);
        assert!(states_conditions(&p));
        // The gate: "차상위계층" alone under 제외 대상 would mislead.
        let text = "○ 60세 이상 수급자 또는 차상위계층\n - 차상위계층: 차상위장애인, 차상위자활\n  ※ 행려환자는 지원 불가";
        let lines = stated_lines(&notice(text)).join("\n");
        assert!(lines.contains("행려환자는 지원 불가"), "{lines}");
        assert!(!lines.contains("제외 대상"), "{lines}");
        let p = notice("");
        assert!(stated_lines(&p).is_empty() && !states_conditions(&p));
    }

    fn undated(source: &str, id: &str, period: Option<&str>) -> Program {
        serde_json::from_value(serde_json::json!({
            "id":uuid::Uuid::new_v4(),"program_type":"policy","source_type":source,"source_id":id,
            "title":"예시 지원","program_status":"active","is_active":true,
            "created_at":Utc::now(),"updated_at":Utc::now(),
            "raw_payload":{"신청기한":period}
        }))
        .unwrap()
    }

    /// 보조금24's 청년월세 says "2026년 상반기" and stayed on every list in
    /// December.
    #[test]
    fn a_stated_window_that_is_over_leaves_the_recommendations() {
        let now = "2026-12-23T03:00:00Z".parse().unwrap();
        for (period, listed) in [
            ("2026년 상반기", true),
            ("2026. 1. ~ 3.", false),
            ("2025. 1. ~ 3.", false),
            ("2026년 하반기", true),
            ("상시신청", true),
            ("매년 1월", true),
            ("사업별 공고 확인", true),
        ] {
            let program = undated("gov_benefits", "1", Some(period));
            assert_eq!(can_recommend(&program, now), listed, "{period}");
        }
        // The previous-year note is about years, not about this year's half.
        let program = undated("gov_benefits", "1", Some("2026년 상반기"));
        assert!(!old_schedule(&program, 2026) && old_schedule(&program, 2027));
    }

    #[test]
    fn a_reviewed_round_opens_and_closes_a_row_whose_source_says_nothing() {
        let at = |text: &str| text.parse().unwrap();
        let rent = undated("youth_center", "20261030005400214649", None);
        assert!(!can_recommend(&rent, at("2026-12-23T03:00:00Z")));
        assert!(can_recommend(&rent, at("2026-04-10T03:00:00Z")));
        assert!(!can_recommend(&rent, at("2027-02-28T14:59:59Z")));
        assert!(can_recommend(&rent, at("2027-02-28T15:00:00Z")));
        let grant = undated("national_welfare", "national_welfare_WLF00003197", None);
        assert!(can_recommend(&grant, at("2026-12-23T03:00:00Z")));
        assert!(!can_recommend(&grant, at("2027-01-08T03:00:00Z")));
        // A source that says a past period does not close an open round.
        let work = undated("gov_benefits", "GES000000120", Some("2026년 상반기"));
        assert!(can_recommend(&work, at("2026-12-23T03:00:00Z")));
    }

    /// Every reviewed programme has a way back once its round lapses, with
    /// the source text it has today and nobody touching the data.
    #[test]
    fn a_reviewed_programme_returns_when_its_round_lapses() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        for (id, period, back) in [
            ("GES000000120", "사업별 공고 확인", "2027-01-31T15:00:00Z"),
            ("161300000099", "2026년 상반기", "2027-02-28T15:00:00Z"),
            ("B55370100044", "'26.6월 출시", "2026-12-31T15:00:00Z"),
        ] {
            let program = undated("gov_benefits", id, Some(period));
            let back = at(back);
            let before = back - chrono::Duration::seconds(1);
            assert!(!can_recommend(&program, before), "{id}");
            assert!(can_recommend(&program, back), "{id}");
            assert_eq!(program.intake_at(back).phase, Phase::Unknown, "{id}");
        }
    }

    /// The source's own badge closes the row, for the year it was written in.
    #[test]
    fn a_closed_badge_closes_the_row_until_the_next_year() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let now = at("2026-12-23T03:00:00Z");
        let next = at("2027-01-05T03:00:00Z");
        let row = |title: &str, period: &str, written: Option<&str>| {
            let mut p = undated("gov_benefits", "badge", Some(period));
            p.title = title.into();
            if let Some(written) = written {
                p.raw_payload.as_mut().unwrap()["수정일시"] = written.into();
            }
            p
        };
        let edited = Some("20261028105048");
        for (title, period) in [
            ("청년 컬처페이 지원사업 (접수마감)", "상시신청"),
            ("청년 컬처페이 지원사업 (추가모집 접수마감)", "상시신청"),
            ("청년 주거금융지원 - 신청 마감", "상시신청"),
            ("[2026년 마감][연수구] 난임치료 지원사업", "상시신청"),
            ("육아휴직 장려금", "신청마감"),
            ("공제 가입장려금", "상시 신청(2026년 접수 마감)"),
            ("체육인 기회소득", "26년 접수 마감"),
        ] {
            let p = row(title, period, edited);
            assert!(!can_recommend(&p, now), "{title} {period}");
            assert_eq!(p.intake_at(next).phase, Phase::Unknown);
            assert!(can_recommend(&p, next), "{title} {period}");
        }
        for (title, period, written) in [
            // Closed at a time nobody knows, or in an earlier year.
            ("육아휴직 장려금", "신청마감", None),
            ("한의약 사업", "2025년 대상자 모집 마감", edited),
            // Not a closure: what may close, when it closes, another word.
            ("치과의료비", "상시신청, 선착순 마감", edited),
            ("집수리", "매년 2~9월 (예산 마감 시 종료)", edited),
            (
                "교통카드",
                "상시신청(예산에 따라 조기마감될 수 있음)",
                edited,
            ),
            (
                "건강진단",
                "상시 신청 가능하나 예산 소진 시 신청 마감",
                edited,
            ),
            ("보호종료아동 자립수당", "상시신청", edited),
            // A yearly schedule.
            ("입학 축하금", "매해 상반기(2월~6월) 신청접수 마감", edited),
            // Another intake follows, or the dates say it is still on.
            (
                "이자지원",
                "신규계약 : 1월, 7월 -모집완료 / 갱신계약 : 3,5월",
                edited,
            ),
            ("인턴", "상반기 모집완료, 추가모집 추후 공지", edited),
            (
                "바우처",
                "2026. 10. 1. ~ 2026. 12. 31. (1차 접수마감)",
                edited,
            ),
        ] {
            let p = row(title, period, written);
            assert!(can_recommend(&p, now), "{title} {period}");
        }
    }

    /// A reviewed round never hides an intake the source announces for after
    /// it, neither from the list nor from application preparation.
    #[test]
    fn a_source_period_after_the_round_wins_over_it() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let id = "B55370100044";
        let now = at("2026-12-23T03:00:00Z");
        let within = at("2027-01-12T03:00:00Z");
        for (period, on_time, during) in [
            ("'26.6월 출시", Phase::Closed, Phase::Unknown),
            ("2026.10.7.~10.16.", Phase::Closed, Phase::Unknown),
            ("2027.1.11.~1.22.", Phase::Upcoming, Phase::Open),
            // Between two rounds: not closed.
            (
                "2차 2026.10.7.~10.16., 3차 2027.1.11.~1.22.",
                Phase::Open,
                Phase::Open,
            ),
            // One long period around the round is no later intake.
            ("2026.1.1.~2027.12.31.", Phase::Closed, Phase::Open),
        ] {
            let program = undated("gov_benefits", id, Some(period));
            assert_eq!(program.intake_at(now).phase, on_time, "{period}");
            assert_eq!(program.intake_at(within).phase, during, "{period}");
            assert_eq!(
                can_recommend(&program, within),
                during != Phase::Closed,
                "{period}"
            );
            let policy =
                crate::services::application_policy::with_resources(&program, Default::default());
            assert_eq!(
                policy.reason.contains("신청 가능한 기간인지"),
                !can_recommend(&program, Utc::now()),
                "{period}"
            );
        }
        // The same from the row's own dates.
        let mut dated = undated("gov_benefits", id, None);
        dated.application_start_at = Some(at("2026-12-20T00:00:00Z"));
        dated.application_end_at = Some(at("2026-12-30T00:00:00Z"));
        assert!(can_recommend(&dated, now));
        dated.application_start_at = Some(at("2026-01-01T00:00:00Z"));
        assert!(!can_recommend(&dated, now));
    }

    /// Only a dated intake beats a reviewed round, and only a new review
    /// reopens a programme that ended for good.
    #[test]
    fn only_a_later_intake_beats_a_reviewed_round() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let now = at("2026-12-24T03:00:00Z");
        let mut wrong = Vec::new();
        for (period, beats) in [
            ("신청 2026.3.30.~5.29. / 지급기간 2026.7월~12월", false),
            ("신청 2026.3.30.~5.29., 2026.7월~12월 지급", false),
            ("사업기간 2026.7.1.~2027.12.31.", false),
            ("2027년", false),
            ("2027.1.1.~12.31.", false),
            ("2027. 1. ~ 12.", false),
            ("2027.1.11.~1.22.", true),
            ("신청기간: 2027.1.11.~1.22.", true),
            ("2027년 1월", true),
            ("2027. 1. 11.부터", true),
            ("2027. 1. 11. ~ 예산 소진 시까지", true),
        ] {
            let p = undated("gov_benefits", "161300000099", Some(period));
            if Evidence::of(&p).round(now).is_none() != beats {
                wrong.push(period);
            }
        }
        // The same from the row's own dates.
        let mut dated = undated("gov_benefits", "161300000099", None);
        dated.application_start_at = Some(at("2026-12-31T15:00:00Z"));
        dated.application_end_at = Some(at("2027-12-31T14:59:59Z"));
        if Evidence::of(&dated).round(now).is_none() {
            wrong.push("a whole-year row");
        }
        for (period, now) in [
            ("2026년", now),
            ("2026.1.1.~12.31.", now),
            ("2027.1.11.~1.22.", at("2027-01-12T03:00:00Z")),
            ("상시신청", at("2029-05-01T03:00:00Z")),
        ] {
            let p = undated("gov_benefits", "SD0000011848", Some(period));
            if can_recommend(&p, now) {
                wrong.push(period);
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A badge closes the intake it was written about, not one that starts
    /// later, and proves nothing when nobody knows which came first.
    #[test]
    fn a_stored_intake_beats_a_badge_written_before_it() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let now = at("2026-12-24T03:00:00Z");
        let (february, december) = ("2026-02-01T15:00:00Z", "2026-11-30T15:00:00Z");
        let (closed, dated) = ("청년 지원 (접수마감)", "[2026년 마감] 청년 지원");
        let mut wrong = Vec::new();
        for (title, edited, start, end, past) in [
            // The intake starts after the badge.
            (
                closed,
                Some("2026-10-28 10:50:48"),
                Some(december),
                true,
                false,
            ),
            (
                closed,
                Some("2026-10-28 10:50:48"),
                Some(december),
                false,
                false,
            ),
            // The badge closed the intake that was on (동구 컬처페이).
            (
                closed,
                Some("2026-04-07 16:49:09"),
                Some(february),
                true,
                true,
            ),
            (closed, Some("2026-04-07 16:49:09"), None, true, true),
            (closed, Some("2026-04-07 16:49:09"), None, false, true),
            // No edit date to compare with.
            (closed, None, Some(february), true, false),
            (dated, None, Some(february), true, false),
            (dated, None, None, true, false),
            (dated, None, None, false, true),
        ] {
            let mut p = undated("youth_center", "badge", None);
            p.title = title.into();
            p.raw_payload.as_mut().unwrap()["lastMdfcnDt"] = edited.into();
            p.application_start_at = start.map(at);
            p.application_end_at = end.then(|| at("2026-12-31T14:59:59Z"));
            let read = p.intake_at(now).phase;
            if (read == Phase::Closed) != past || can_recommend(&p, now) == past {
                wrong.push(format!("{title} {edited:?} {start:?} {end}: {read:?}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A row that comes back unknown in the cycle after a closed intake says
    /// so, whichever way it was closed.
    #[test]
    fn a_row_in_its_next_cycle_says_only_last_years_dates_are_known() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().unwrap();
        let (before, after) = (at("2026-12-24T03:00:00Z"), at("2027-01-08T03:00:00Z"));
        let row = |source: &str, id: &str, title: &str, period: Option<&str>| {
            let mut p = undated(source, id, period);
            p.title = title.into();
            p.raw_payload.as_mut().unwrap()["수정일시"] = "20261028105048".into();
            p
        };
        let mut wrong = Vec::new();
        for p in [
            // A period.
            row("gov_benefits", "1", "예시", Some("2026. 3. ~ 4.")),
            row("gov_benefits", "1", "예시", Some("2026-07-06 ~")),
            // A reviewed round.
            row("gov_benefits", "B55370100044", "예시", Some("'26.6월 출시")),
            row(
                "national_welfare",
                "national_welfare_WLF00006266",
                "예시",
                None,
            ),
            row("youth_center", "20260406005400212495", "예시", None),
            // 상시 was the text of 당진시's 청년월세 row while its round was shut.
            row("gov_benefits", "B55370100044", "예시", Some("상시신청")),
            // A badge.
            row("gov_benefits", "1", "예시", Some("신청마감")),
            row("gov_benefits", "1", "예시 (접수마감)", Some("상시신청")),
            row("national_welfare", "1", "예시 - 신청 마감", None),
        ] {
            let note = schedule_note_at(&p, after);
            let year_ago = |note: Option<&str>| note.is_some_and(|n| n.starts_with("이전 연도"));
            if !year_ago(note) || year_ago(schedule_note_at(&p, before)) {
                wrong.push(format!("{:?} {} {note:?}", p.source_id, p.title));
            }
        }
        // Not a row whose source states an intake for this year, or none.
        for p in [
            row(
                "gov_benefits",
                "B55370100044",
                "예시",
                Some("2027.1.11.~1.22."),
            ),
            row("gov_benefits", "1", "예시", Some("상시신청")),
            row("gov_benefits", "1", "예시", None),
        ] {
            if let Some(note) = schedule_note_at(&p, after) {
                wrong.push(format!("{:?} {note}", p.source_id));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn date_warning_is_not_a_closure_or_a_claim_about_recurring_intakes() {
        assert!(past_year_only("2025년 대상자 모집 마감", 2026));
        assert!(past_year_only("공고일~2025-11-30", 2026));
        assert!(!past_year_only("2025.12 ~ 2026.02", 2026));
        assert!(!past_year_only("2027년 모집 예정", 2026));
        assert!(!past_year_only("연중 수시", 2026));
    }

    #[test]
    fn only_a_portal_and_an_exact_public_identifier_create_a_source_link() {
        let mut p: Program = serde_json::from_value(serde_json::json!({
            "id":uuid::Uuid::new_v4(),"program_type":"policy","source_type":"youth_center",
            "title":"연구 지원","program_status":"active","is_active":true,
            "official_url":"https://www.example.org/ko/main.do",
            "created_at":Utc::now(),"updated_at":Utc::now(),
        }))
        .unwrap();
        for id in ["", "123", "1234567890123456789/", "123456789012345678901"] {
            p.source_id = Some(id.into());
            assert!(exact_notice(&p).is_none());
        }
        p.source_id = Some("12345678901234567890".into());
        assert!(display_notice(&p)
            .unwrap()
            .ends_with("/ythPlcyDetail/12345678901234567890"));
        p.official_url = Some("https://www.example.org/ko/main.do?notice=3".into());
        assert_eq!(display_notice(&p), p.official_url);
        p.source_type = "manual".into();
        p.official_url = Some("https://www.example.org/".into());
        assert!(exact_notice(&p).is_none());
    }

    #[test]
    fn match_the_entire_portal_id_not_a_prefix_or_redirect() {
        let url =
            "https://plus.gov.kr/portal/benefitV2/benefitTotalSrvcList/benefitSrvcDtl?svcId=120";
        assert!(same_record("gov_benefits", "120", url));
        assert!(!same_record("gov_benefits", "12", url));
        assert!(same_record(
            "gov_benefits",
            "120",
            &format!("{url}&svcSeq=505&bnefType=all")
        ));
        assert!(!same_record(
            "gov_benefits",
            "120",
            &format!("{url}&redirect=https://example.org")
        ));
        assert!(!same_record("gov_benefits", "120", &format!("{url}#wrong")));
        assert!(!same_record(
            "gov_benefits",
            "120",
            &format!("{url}&svcId=9")
        ));
        assert!(!same_record(
            "gov_benefits",
            "120",
            &url.replace("plus.gov.kr", "example.org")
        ));
        assert!(!same_record("youth_center", "120", url));
    }
    #[test]
    fn no_duplicate_items_or_empty_conditions() {
        let mut items = vec!["1인당 50만원".into()];
        add(&mut items, "", Some("○ 1인당 50만원○ 최대 2회"));
        add(
            &mut items,
            "추천",
            Some("○ 해당 없음※ 자세한 사항은 첨부파일 또는 홈페이지 참고"),
        );
        assert_eq!(items, ["1인당 50만원", "최대 2회"]);
    }
}
