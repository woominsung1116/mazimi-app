//! Restrict same-catalogue searches by source evidence before ranking.
//! A match establishes the scope of a programme, never individual eligibility.
//! An individual application needs distinct evidence of an active entry.
mod criteria;
use super::super::{application_policy, application_resources};
use mazimi_core::{
    agent::SearchAudience,
    models::{Program, RecommendationItem},
};
use regex::Regex;
use sqlx::PgConnection;
use std::{collections::HashMap, sync::LazyLock};
use uuid::Uuid;

#[derive(Clone, Default, Debug, sqlx::FromRow)]
pub(super) struct Evidence {
    id: Uuid,
    years: String,
    types: String,
    target: String,
    qualifiers: String,
    excluded: String,
    referral: String,
    method: String,
    personal_audience: bool,
    period: String,
    school_codes: String,
    restricted_district: bool,
    has_window: bool,
    #[sqlx(default)]
    reviewed_entry: bool,
}

pub(super) async fn evidence(
    conn: &mut PgConnection,
    ids: &[Uuid],
    direct: Option<mazimi_core::structural::StructuralProfile<'_>>,
) -> Result<HashMap<Uuid, Evidence>, sqlx::Error> {
    // Keep the short eligibility fields apart. In particular a supporting
    // document, application manual or related link is not an audience.
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut rows: HashMap<_, _> = sqlx::query_as::<_, Evidence>(
        "SELECT id, coalesce(raw_payload->>'학년구분','') years,
          coalesce(raw_payload->>'대학구분','') types,
          left(concat_ws('|',raw_payload->>'지원대상',raw_payload#>>'{detail,지원대상}',
               raw_payload#>>'{detail,tgtrDtlCn}',
               raw_payload->>'addAplyQlfcCndCn',raw_payload->>'특정자격 상세내용',eligibility_condition),4096) target,
          left(coalesce(raw_payload->>'ptcpPrpTrgtCn',''),2048) excluded,
          left(concat_ws('|',raw_payload->>'자격제한 상세내용',raw_payload->>'지역거주여부 상세내용'),2048) qualifiers,
          coalesce(raw_payload->>'추천필요여부 상세내용','') referral,
          left(concat_ws('|',application_method,raw_payload#>>'{detail,신청방법}',raw_payload->>'신청방법',raw_payload->>'plcyAplyMthdCn'),2048) method,
          coalesce(cardinality(applicant_types)=0 OR 'individual'=ANY(applicant_types),true) personal_audience,
          left(coalesce(raw_payload->>'신청기한',''),1024) period,
          coalesce(raw_payload->>'schoolCd','') school_codes,
          coalesce(cardinality(region_districts)>0,false) restricted_district,
          coalesce(application_start_at<=now() AND least(application_end_at,deadline_at)>now(),false) has_window
          FROM programs WHERE id=ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .map(|r| (r.id, r))
    .collect();
    if let Some(location) = direct {
        // Shortlist, then use the existing intake fingerprint, expiry and
        // destination policy. A catalogue URL alone does not qualify.
        let programs = sqlx::query_as::<_, Program>(
            "SELECT p.* FROM current_programs p WHERE p.id=ANY($1)
            AND EXISTS(SELECT 1 FROM program_application_resources r WHERE r.program_id=p.id
            AND r.status='verified' AND r.kind='application' AND r.valid_until>now())",
        )
        .bind(ids)
        .fetch_all(&mut *conn)
        .await?;
        for p in programs {
            let resources = application_resources::load(conn, &p).await?;
            if let Some(row) = rows.get_mut(&p.id) {
                if let Some(round) = mazimi_core::scholarship::for_program(&p) {
                    row.method.clone_from(&round.method);
                }
                // Respect a verified matching district and withhold direct
                // intake for a missing or ambiguous district. A location
                // changed in chat never carries the saved district with it.
                let (check, matched) = mazimi_core::structural::district_check(&p, &location);
                row.restricted_district = check.is_some() && matched.is_none();
                let policy = application_policy::with_resources(&p, resources);
                row.reviewed_entry = policy.reviewed_application().is_some()
                    && policy.field_workflow.accepts_online();
            }
        }
    }
    Ok(rows)
}

fn compact(value: &str) -> String {
    value
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '·' | 'ㆍ' | '•'))
        .collect()
}
fn any(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

// An institutional applicant and an individual nominated by a school
// have different paths. Neither is direct personal intake.
static ENTITY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:연구단|연구팀|기관|학교|대학|법인|단체)(?:\(팀\))?",
        r"(?:단위|명의|장명의|이|가|에서일괄)(?:로|에서)?(?:직접|일괄)?(?:온라인)?(?:신청|접수|지원|제출)",
        r"|(?:개인|본인|직접)(?:별)?(?:온라인)?(?:신청|접수|지원)(?:은|는|이|가)?(?:불가|금지|불가능|안됨|할수없)"
    )).unwrap()
});
static NOMINATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:학교|기관|대학|교수|학과|학회)(?:장)?(?:의)?(?:추천서?|선발)(?:필수|필요|을통해|자에한|만|을거쳐)",
        r"|(?:참여|소속)(?:대학|학교)|교내|추천필요|추천필수|기관추천|학과사무실"
    )).unwrap()
});
static PERSONAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?:개인|학생|대상자|신청자|본인)(?:별|이|가|본인)?(?:직접)?",
        r"(?:온라인|홈페이지에서)?(?:신청|접수|지원)"
    ))
    .unwrap()
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Route {
    Direct,
    School,
    Field,
    Restricted,
    Conditional,
    Unconfirmed,
    District,
}
impl Route {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Direct => "개인 접수 경로 확인 · 자격 확인 필요",
            Self::School => "소속 대학의 참여 여부와 교내 마감 확인",
            Self::Field => "대상 전공·과정과 모집 기간 확인",
            Self::Restricted => "특정 대상 한정 · 상세 요건과 접수 기간 확인",
            Self::Conditional => "기관 선발·추천 절차와 마감 확인",
            Self::Unconfirmed => "상세 자격과 현재 접수 여부 확인",
            Self::District => "시·군·구 거주 요건과 접수 기간 확인",
        }
    }
}

pub(super) fn award(item: &RecommendationItem) -> bool {
    let title = compact(&item.title);
    // Source type alone also covers loans and accident compensation.
    let named = any(
        &title,
        &[
            "장학",
            "학비지원",
            "등록금지원",
            "교육비지원",
            "학업장려금",
            "연구장려금",
            "생활장려금",
        ],
    );
    let coded = item.program_type == "scholarship"
        && any(
            &compact(item.summary_display.as_deref().unwrap_or_default()),
            &["장학금", "생활장려금", "등록금지원"],
        );
    (named || coded) && !any(&title, &["대출", "대부", "융자", "상환", "이자지원"])
}

/// None excludes a row only for this query, never grants eligibility.
pub(super) fn assess(
    scope: SearchAudience,
    item: &RecommendationItem,
    summary: Option<&str>,
    fact: &Evidence,
    enrollment: Option<&str>,
    today: chrono::NaiveDate,
) -> Option<Route> {
    let title = compact(&item.title);
    let award = award(item);
    if scope.awards_only && !award {
        return None;
    }
    if !criteria::matches_study(
        scope,
        enrollment,
        award,
        &title,
        summary.unwrap_or_default(),
        fact,
    ) {
        return None;
    }
    let route = application_route(
        scope.direct_only,
        &title,
        item.application_method.as_deref(),
        fact,
        today,
    )?;
    // The structural evaluator distinguishes residence from place of use,
    // administrative aliases and approved exceptions. A source boundary
    // can also be unknown even when the profile has answered every question.
    if item.district_scope_pending
        || item
            .remaining_checks
            .iter()
            .any(|check| check.question_id.as_deref() == Some("city_code"))
    {
        return (!scope.direct_only).then_some(Route::District);
    }
    Some(route)
}

fn application_route(
    direct_only: bool,
    title: &str,
    cached_method: Option<&str>,
    fact: &Evidence,
    today: chrono::NaiveDate,
) -> Option<Route> {
    let period = criteria::period(&fact.period, today);
    if !fact.personal_audience || period == criteria::Period::Outside {
        return None;
    }
    let target = compact(&fact.target);
    // A cached recommendation may still carry an earlier method even
    // within a round. Never let a cached personal instruction reopen intake.
    let method = if direct_only {
        compact(&fact.method)
    } else {
        format!(
            "{}|{}",
            compact(cached_method.unwrap_or_default()),
            compact(&fact.method)
        )
    };
    let path = format!("{method}|{target}|{}", compact(&fact.referral));
    if ENTITY.is_match(&path) {
        return None;
    }
    let school = any(
        &path,
        &[
            "대학에서접수",
            "학교에서접수",
            "대학을통",
            "소속대학",
            "학교를통",
            "교내",
            "참여대학",
            "지도교수",
            "학교추천",
            "학교장추천",
            "대학추천",
            "학과추천",
            "학과사무실",
            "대학별",
            "학교별",
        ],
    );
    let group = NOMINATION.is_match(&path)
        || any(
            &path,
            &[
                "연구단",
                "연구팀",
                "기관을통",
                "단체신청",
                "학교단위",
                "기관단위",
            ],
        );
    let variable = period == criteria::Period::Unclear;
    let referral = compact(&fact.referral);
    let independent = referral.is_empty()
        || matches!(
            referral.as_str(),
            "해당없음"
                | "없음"
                | "미필요"
                | "불필요"
                | "추천불필요"
                | "추천서불필요"
                | "N"
                | "-"
        );
    let direct = PERSONAL.is_match(&method)
        && independent
        && fact.reviewed_entry
        && fact.has_window
        && !variable
        && !school
        && !group
        && !fact.restricted_district;
    if direct_only && !direct {
        return None;
    }
    let text = format!("{title}|{target}");
    Some(if direct {
        Route::Direct
    } else if any(&text, &["계열", "전공", "전문대학원", "이공계"]) {
        Route::Field
    } else if school {
        Route::School
    } else if group || !independent {
        Route::Conditional
    } else if variable
        || fact.restricted_district
        || any(&text, &["취약계층", "자녀", "수급자", "대상자", "유가족"])
    {
        Route::Restricted
    } else {
        Route::Unconfirmed
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 복지로's central catalogue names the applicant only in
    /// `detail.tgtrDtlCn`; the assistant reads the same field as the list.
    #[tokio::test]
    async fn a_central_welfare_target_is_read() {
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,raw_payload)
             VALUES ('policy','national_welfare',$1,'국가장학금(Ⅰ, Ⅱ유형)','active',true,
                 '{\"detail\":{\"tgtrDtlCn\":\"국내 대학의 학자금 지원 9구간 이하 대학생\"}}')
             RETURNING id",
        )
        .bind(format!("assistant-target-{}", Uuid::new_v4().simple()))
        .fetch_one(&pool)
        .await
        .unwrap();
        let mut connection = pool.acquire().await.unwrap();
        let facts = evidence(&mut connection, &[id], None).await;
        drop(connection);
        sqlx::query("DELETE FROM programs WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        assert!(facts.unwrap()[&id].target.contains("대학생"));
    }

    #[test]
    fn no_single_signal_can_establish_a_live_personal_route() {
        let today = chrono::NaiveDate::from_ymd_opt(2028, 3, 14).unwrap();
        let route =
            |s: &Evidence| application_route(true, "생활장학금", Some("개인 신청"), s, today);
        for how in [
            "개인별 온라인 접수",
            "학생이 직접 온라인 신청",
            "대상자 본인 신청",
            "신청자가 홈페이지에서 지원",
        ] {
            for mask in 0..16 {
                let fact = Evidence {
                    personal_audience: mask & 1 != 0,
                    reviewed_entry: mask & 2 != 0,
                    has_window: mask & 4 != 0,
                    method: if mask & 8 != 0 {
                        how
                    } else {
                        "온라인 접수"
                    }
                    .into(),
                    ..Default::default()
                };
                assert_eq!(
                    route(&fact),
                    (mask == 15).then_some(Route::Direct),
                    "{mask} {how}"
                );
            }
        }
        let ok = Evidence {
            personal_audience: true,
            reviewed_entry: true,
            has_window: true,
            method: "학생이 직접 신청".into(),
            ..Default::default()
        };
        for (method, target, period, referral) in [
            ("신청자가 직접 접수", "", "대학별 상이", ""),
            ("신청자가 직접 접수", "", "2028년 1월 1일 ~ 2월 12일", ""),
            ("개인 신청 불가", "", "", ""),
            ("기관이 직접 신청", "", "", ""),
            ("대학별 접수 후 학생이 직접 온라인 신청", "", "", ""),
            ("학생 본인 신청", "교내 선발", "", ""),
            ("학생 신청", "", "", "필요"),
            ("본인 신청", "학과장 추천 필수", "", ""),
            ("학생 신청", "연구팀 단위 신청", "", ""),
        ] {
            let fact = Evidence {
                method: method.into(),
                target: target.into(),
                period: period.into(),
                referral: referral.into(),
                ..ok.clone()
            };
            assert_eq!(route(&fact), None, "{fact:?}");
        }
        assert_eq!(
            route(&Evidence {
                restricted_district: true,
                ..ok.clone()
            }),
            None
        );
        assert_eq!(
            route(&Evidence {
                period: "2028.03.01 ~ 2028.03.31".into(),
                ..ok.clone()
            }),
            Some(Route::Direct)
        );
        assert_eq!(
            application_route(
                false,
                "학업장학금",
                None,
                &Evidence {
                    method: "참여 대학별 접수".into(),
                    ..ok
                },
                today
            ),
            Some(Route::School)
        );
    }
}
