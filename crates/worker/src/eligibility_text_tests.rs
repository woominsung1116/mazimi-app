//! Every text here is from a production row (its id in the comment).
use super::*;

fn band(min: impl Into<Option<i32>>, max: impl Into<Option<i32>>) -> AgeBand {
    AgeBand {
        min: min.into(),
        max: max.into(),
    }
}

fn regions(codes: &[&str]) -> Vec<String> {
    codes.iter().map(|c| (*c).to_owned()).collect()
}

fn ages(text: &str, coded: AgeBand) -> Option<(Vec<AgeBand>, AgeBand)> {
    let (facts, served) = read(&[text], &["지원"], coded, &[]);
    facts.and_then(|f| f.age).map(|a| (a.stated, served))
}

#[test]
fn a_stated_band_that_differs_from_the_code_is_kept_beside_it() {
    for (text, coded, stated, served) in [
        // bcaaa2bd
        (
            "고흥군 소재 고등학교를 졸업한 만 30세 이하인 자",
            band(None, 20),
            band(None, 30),
            band(None, 30),
        ),
        // 9ca1fba3
        (
            "학교, 직장 등의 소재지가 당진인 만 18~39세 청년",
            band(18, 34),
            band(18, 39),
            band(18, 39),
        ),
        // cf70e979: outside the code at the other end
        (
            "- (청년) 신청일 기준 만18세~39세이하로 연소득 5천만원 이하",
            band(34, 99),
            band(18, 39),
            band(18, None),
        ),
        // 27baf87c: narrower; the code stays the band served
        (
            "ㅇ (대상) 19세 이상 34세 이하의 근로능력이 있으며",
            band(19, 39),
            band(19, 34),
            band(19, 39),
        ),
        // 69d88918
        (
            "만 20세 이상~만 50세 미만, 승계 후 영농경력 3년 이상",
            band(20, 39),
            band(20, 49),
            band(20, 49),
        ),
    ] {
        assert_eq!(ages(text, coded), Some((vec![stated], served)), "{text}");
    }
}

#[test]
fn several_bands_are_several_bands() {
    // 7982d3c2: the young band is missing from the code
    assert_eq!(
        ages("○ 6~23세 및 65세 이상 화성시민", band(65, None)),
        Some((vec![band(6, 23), band(65, None)], band(None, None)))
    );
    // de8df90f, 3c9de758: the code holds the inner bounds
    for text in [
        "- 만24세 이하 및 만65세 이상 내국인 등",
        "○ 만24세 이하 및 만 65세 이상 내국인(단, 외국인은 만18세이하 및 만65세 이상)",
    ] {
        let (facts, served) = read(&[text], &["무료 관람"], band(24, 65), &[]);
        let age = facts.and_then(|f| f.age).expect(text);
        assert_eq!(age.coded, None, "{text}");
        assert!(age.stated.contains(&band(None, 24)) && age.stated.contains(&band(65, None)));
        assert_eq!(served, band(None, None), "{text}");
    }
}

#[test]
fn an_agreeing_or_unrelated_age_changes_nothing() {
    for (text, coded) in [
        ("공고일 기준 만 19세 이상 39세 이하 청년", band(19, 39)),
        ("39세 이하 청년으로 예비 또는 창업 1년 이내", band(18, 39)), // 706d656d
        (
            "- 다자녀가구 : 만18세 이하인 자녀가 2명 이상인 가구",
            band(18, None),
        ), // 04667824
        ("부 또는 모와 만 19세 미만 자녀 2명 이상", band(18, None)),  // 61183b72
        (
            "(단, 만25세미만 단독세대주인 경우 60㎡ 이하 주택)",
            band(19, 34),
        ), // e0f51663
        ("(기간) 1.5~2년 지원", band(19, 34)),
        (
            "군 복무 기간별로 1~3세까지 청년연령 상한을 연장하여 인정",
            band(18, 40),
        ), // 2e918b39
        ("5세미만 영유아", band(18, 44)), // 23146cd8
        // d45f4bbd: under 65 only with an illness of old age
        (
            "65세 이상 노인 또는 65세 미만의 자로서 노인성 질병을 가진 자",
            band(65, None),
        ),
        ("만 19세 이상 청년", band(None, None)),
    ] {
        assert_eq!(ages(text, coded), None, "{text}");
    }
}

fn extension(text: &str) -> Option<(i32, Option<i32>)> {
    service_extension(&[text]).map(|e| (e.years, e.max_age))
}

#[test]
fn a_raised_age_limit_is_read_in_every_wording() {
    for (text, expected) in [
        // 5fd70a6e
        (
            "만 19세 이상 ~ 만 34세 이하인 자(병역기간 최대 6년 인정)",
            (6, None),
        ),
        // d9e9c568
        (
            "가입일 기준 만 19~34세(병역이행기간 최대 6년 추가 인정)",
            (6, None),
        ),
        // 3241d548
        (
            "21세~24세 청년 ※ 의무복무 제대군인은 최대 3년 이내 지원연령 가산",
            (3, None),
        ),
        // f9963037
        (
            "의무복무 제대군인은 복무기간에 따라 최대 42세까지 신청 가능",
            (6, Some(42)),
        ),
        // 62723982
        (
            "군필자의 경우 의무복무기간에 따라 참여 제한 연령을 연동하여(최고 만 39세) 적용",
            (6, Some(39)),
        ),
        // e1086af3
        ("19~39세 - 단, 병역기간은 나이 산정에서 제외(최대 24개월)", (2, None)),
        // 03163bd8
        ("군 경력자는 복무기간에 비례하여 참여 제한 연령을 연동하여 적용(최고 만 39세로 한정)", (6, Some(39))),
        // 8981412e
        ("*제대군인 의무복무기간에 따른 지원할수 있는 기간 연장시\n(복무기간 2년 이상) 1989.1.1. 이후\n\n(1~2년 미만) 1990.1.1. 이후\n\n(1년 미만) 1991.1.1. 이후 출생자", (6, None)),
        // 2e918b39
        (
            "병역 이행자에 대해 군 복무 기간별로 1~3세까지 청년연령 상한을 연장하여 인정",
            (3, None),
        ),
        ("만 19세~39세(군복무기간 최대 24개월 연장)", (2, None)),
        (
            "제대군인 지원법에 따라 군 복무자는 신청가능 연령 연장",
            (6, None),
        ),
    ] {
        assert_eq!(extension(text), Some(expected), "{text}");
    }
}

#[test]
fn military_words_that_raise_no_age_limit_are_not_an_extension() {
    for text in [
        "만18세 이상 ~ 40세 미만 영농에 종사하고 있는 병역필 또는 면제자", // 4e7df96f
        "병역명문가 및 만 65세 이상 포함",
        "만 19세 이상, 군 복무 기간은 경력에 포함",
        "군복무 중인 자는 신청 제외",
        "제대군인에게 이용료 감면",
        "19~39세 청년. 군 복무 중 거주기간 인정",
    ] {
        assert_eq!(extension(text), None, "{text}");
    }
    // No limit to raise.
    let (facts, _) = read(
        &["19세 이상(병역기간 최대 6년 인정)"],
        &[],
        band(19, None),
        &[],
    );
    assert_eq!(facts, None);
}

fn routes(text: &str, own: &[&str], region: &str) -> Vec<Relation> {
    area_routes(&[text], own, &regions(&[region]))
        .into_iter()
        .map(|r| r.relation)
        .collect()
}

#[test]
fn routes_for_people_who_live_elsewhere() {
    use Relation::*;
    for (text, region, expected) in [
        // b7eadcb0
        ("울산시에 주민등록을 두거나, 관내 기업에 재직중인 청년", "ulsan", vec![Worker]),
        // e4515841
        ("대전광역시에 주소를 두거나, 대전광역시 소재 대학(원) 또는 직장에 재적(재학/휴학 등) ･ 재직하는 만 19 ~ 39세의", "daejeon", vec![Worker, Student]),
        // 558404db
        ("18~39세 사하구 거주‧활동 청년", "busan", vec![Active]),
        // 9ca1fba3
        ("당진시 거주 또는 학교, 직장 등의 소재지가 당진인 만 18~39세 청년", "chungnam", vec![Worker, Student]),
        // c46b3122
        ("광주시에 거주·재학·재직·생활하는 청년", "gyeonggi", vec![Worker, Student, Active]),
        // 6cad4d7f
        ("영종구에 거주하거나 활동하는 청년", "incheon", vec![Active]),
        // 5128231a
        ("대출실행 후 1개월 이내 도내로 전입예정인 신혼부부", "gyeongbuk", vec![FutureResident]),
        // d9f5e985
        ("공고일 기준 광양시 거주(예정) 18~45세 청년", "jeonnam", vec![FutureResident]),
        // dc077bc7: no address asked at all
        ("도내 소재 대학에 재학중인 대학생", "chungnam", vec![Student]),
        // fdd35f7f
        ("관내 중소·중견기업에 주30시간 이상 근무하고, 3개월 이상 근무중인 만 19세~39세 미혼 청년", "gyeongbuk", vec![Worker]),
        // 7681f6c6
        ("15~34세 이하 대구 소재 중소(중견)기업 재직 청년", "daegu", vec![Worker]),
    ] {
        assert_eq!(routes(text, &["지원"], region), expected, "{text}");
    }
}

#[test]
fn an_address_that_is_required_is_no_route() {
    for (text, region) in [
        ("부산시에 거주하는 대학 재학생", "busan"),
        ("관내에 주소를 두고 관내 기업에 재직 중인 청년", "busan"),
        ("거주 및 재학 요건을 모두 충족", "busan"),
        // 930eacc2
        ("주민등록이 영덕군내에 있고, 관내학교 재학중인 학생 또는 대학교 진학생", "gyeongbuk"),
        // cca1f8a3: a parent's address
        ("주민등록을 두고 있거나 직계존속이 1년 이상 천안에 주민등록을 두고 있는 대학 재학생", "chungnam"),
        // f6b76a8b: a past address
        ("영주시에 1년 이상 거주하고 있는 자 또는 본인이 고등학교 재학 기간 동안 주민등록상 영주", "gyeongbuk"),
        // 45622723
        ("주소득자 또는 부소득자의 휴폐업 또는 사업장의 화재 등으로 인하여", "busan"),
        // 1eac7a9e: a school elsewhere
        ("수도권 대학 재학생", "jeonnam"),
        ("서울 소재 대학 재학생", "jeonnam"),
        // 899fbe28
        ("부산 강서구에 거주 중이며 학업성적이 우수하거나 생활태도가 모범적인 대학교 재학생", "busan"),
        // dc2e1784
        ("충남 지역 기업의 업무 현장과 근무 환경 체험", "chungnam"),
        ("전입예정자는 신청 불가", "seoul"),
    ] {
        assert_eq!(routes(text, &["장학금"], region), vec![], "{text}");
    }
    // Nationwide: nothing to be outside of.
    assert!(area_routes(&["거주 또는 직장"], &[], &[]).is_empty());
}
