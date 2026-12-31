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
    let (facts, served) = read(&[text], &[text], &["지원"], Some(coded), &[]);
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
        let (facts, served) = read(&[text], &[text], &["무료 관람"], Some(band(24, 65)), &[]);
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

#[test]
fn an_age_among_those_left_out_is_no_stated_age() {
    // The code as 보조금24's gate leaves it: below the age left out.
    for (text, max) in [
        // 8647e6d8
        ("○ 국민 누구나\n○ 지원 제외 대상\n ④ 대규모기업 근로자(만 45세 미만)\n ⑥ 만 75세 이상자 등", 74),
        // b344cc9f
        ("제외 대상 : 생후6개월 ~ 14세(2012.1.1.~2026.8.31.출생), 65세 이상(1961.1.1. 이전 출생)은 국가예방접종지원 대상", 64),
        ("※ 제외대상\n - 공무원\n  * 만 45세 미만 군인", 80),
    ] {
        assert_eq!(ages(text, band(15, max)), None, "{text}");
    }
    // The list has ended, or the words only sound like one.
    for text in [
        "○ 제외 대상\n - 공무원\n○ 만 19세 ~ 39세",
        "○ 지원대상(공무원 제외)\n - 만 19세 ~ 39세",
    ] {
        let stated = ages(text, band(15, 80)).map(|(stated, _)| stated);
        assert_eq!(stated, Some(vec![band(19, 39)]), "{text}");
    }
}

/// Where it is open what people are left out of, those of that age check it
/// and nobody else does.
#[test]
fn an_exclusion_open_in_meaning_is_a_check_for_its_age_only() {
    for text in [
        "○ 구직자\n○ 소득심사 제외 대상\n - 만 75세 이상자",
        "○ 구직자\n○ 본인부담 제외 대상 : 만 75세 이상자",
        "○ 1유형 : 청년\n※ 제외대상\n - 만 75세 이상자\n○ 2유형 : 국민 누구나",
        "○ 지원 제외 대상\n - 만 75세 이상자(재직자는 가능)",
        "○ 지원 제외 대상\n - 만 75세 이상자\n  * 단, 재직자는 가능",
    ] {
        for code in [band(15, 75), band(15, None)] {
            let expected = Some((vec![band(15, 74)], code));
            assert_eq!(ages(text, code), expected, "{text}");
        }
        assert_eq!(ages(text, band(15, 74)), None, "{text}");
    }
    // Other ages below such words may be real ones: read, as without them.
    let text = "○ (휴학생 제외) : 만 19~39세";
    let expected = Some((vec![band(19, 39)], band(19, 39)));
    assert_eq!(ages(text, band(19, 34)), expected);
}

#[test]
fn an_upper_bound_coded_as_the_lower_one_is_the_texts() {
    // cf046214, d767fa89
    for (text, n) in [
        ("○ 65세 이하로서 전입한 자", 65),
        ("○ 만18세 이하 진단자", 18),
    ] {
        let expected = Some((vec![band(None, n)], band(None, n)));
        assert_eq!(ages(text, band(n, None)), expected, "{text}");
    }
    // 6dd3dad1: a whole band in the code, one group in the text.
    let text = "18세 이하의 미혼모산모";
    assert_eq!(
        ages(text, band(18, 60)),
        Some((vec![band(18, 18)], band(18, 60)))
    );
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
        &["19세 이상(병역기간 최대 6년 인정)"],
        &[],
        Some(band(19, None)),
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

/// Audit inspection F1: several bands hide the ages between them only when
/// the text admits people by age alone.
#[test]
fn groups_beside_the_bands_are_other_routes() {
    for (text, coded, other) in [
        // de8df90f
        ("  - 만24세 이하 및 만65세 이상 내국인 등\n  - 장애인 및 국가유공자 등\n  - 다자녀를(막내가 만 13세 이하이고 2인 이상) 둔 부모 등", band(24, 65), true),
        // 3c9de758
        ("○ 만24세 이하 및 만 65세 이상 내국인(단, 외국인은 만18세이하 및 만65세 이상)\n\n○ 국ㆍ공립기관에서 정양 중에 있는 상이군경\n\n○ 한복을 착용한 자", band(24, 65), true),
        // f3cbce2c: beside the bands on their own line
        ("○ 인플루엔자 예방접종지원사업(어린이, 임신부, 어르신)\n  - 대 상 자: 65세 이상 어르신, 임신부, 14세 이하 어린이 가을-겨울 1회 접종지원", band(65, None), true),
        // 7982d3c2: ages alone
        ("○ 6~23세 및 65세 이상 화성시민", band(65, None), false),
    ] {
        let age = read(&[text], &[text], &["지원"], Some(coded), &[]).0.and_then(|f| f.age).expect(text);
        assert_eq!(age.other_routes, other, "{text}");
    }
}

/// Audit inspection F3: people a list names beside the residents.
#[test]
fn people_listed_beside_residents_have_a_route() {
    use Relation::*;
    for (text, own, region, expected) in [
        // e2096a8d
        ("공고일 기준 의왕시에 주민등록이 되어있는 대학 재학생 및 관내 소재 대학 재학생", "경기도 의왕시", "gyeonggi", vec![Student]),
        // 1142b1f5: the area holds for the entries after it
        ("○ 신청일 기준 당진시 거주자 및 당진소재 재학생, 재직자\n○ 고등학교 3학년 대여 가능", "충청남도 당진시", "chungnam", vec![Worker, Student]),
        // c7457989: a bullet each
        ("- 아산시에 주소를 둔 18~39세 청년\n- 아산시 관내 대학(교) 재학생 및 졸업생", "충청남도 아산시", "chungnam", vec![Student]),
        // 22925373
        ("경기도 소재 대학생 및 재직자의 경우 타지역 거주자도 신청가능", "경기도", "gyeonggi", vec![Worker, Student]),
        // c03aa614: the address is asked of students elsewhere
        ("○  대전시 소재 대학교에 다니는 대학생(대학원생)\n○  대전시외 소재 대학교에 다니는 대학생(대학원생)의 경우 본인 또는 직계존속(부모 등)이 1년 이상 대전시에 거주하는 경우", "대전광역시", "daejeon", vec![Student]),
        // 84eedcfb
        ("ㅇ (목적) 청년 금융자립지원\nㅇ (대상) 도내 대학생 및 주민등록자", "경상북도", "gyeongbuk", vec![Student]),
        // df8a3664: past an entry no adult is in
        ("관내 고등학생 및 대학생", "경상남도 거창군", "gyeongnam", vec![Student]),
        // 67ddfd34
        ("김포시에 주소 및 거소를 둔 사람, 관내 기업체 및 공공기관의 종사자", "경기도 김포시", "gyeonggi", vec![Worker]),
        // 8627e513
        ("서울시 영등포 거주 19세 이상 대상자(영등포구 소재 직장인 포함)", "서울특별시 영등포구", "seoul", vec![Worker]),
        // a506cc09: 한부모 is a family, not a parent's address
        ("「한부모가족지원법」에 의한 지원대상자 중 성북구 주민 또는 성북구 소재 교육시설에 재학 중인 학생", "서울특별시 성북구", "seoul", vec![Student]),
        // 1cdc0ae9
        ("❍ 지원대상 : 신청일 기준 청년 구직자로서, 본인이 남구 주민이거나 남구 소재 대학교에 재(휴)학 중인 청년", "[남구] 증명사진 무료 지원", "gwangju", vec![Student]),
    ] {
        assert_eq!(routes(text, &[own], region), expected, "{text}");
    }
}

#[test]
fn a_list_that_binds_everyone_to_the_address_has_no_route() {
    for (text, own, region) in [
        // e957fb02: a comma between conditions
        ("※ 신청자격 : 금천구 1년이상 거주, 관내 학교 재학, 학교장(동장) 추천자 등", "서울특별시 금천구", "seoul"),
        // 45696bf9: 본인 goes on with the same sentence
        ("- 울산시 소재 대학에 신입학 한 학생으로 공고일 현재 본인 또는 보호자 주민등록상 울산 거주자\n- 각 대학교 만학도 전형 또는 만 25세 이상으로 입학하신 신입생", "울산연구원", "ulsan"),
        // 661021a7: an ordinance's name
        ("○  보령시 근로자종합복지관 운영 조례 제5조(이용자의 범위 및 우선순위) 에 따른 근로자 및 일반인", "보령시시설관리공단", "chungnam"),
        // 93c499bf
        ("(시흥시 거주 및 시흥시 기업 재직에 한정)", "재단법인경기도일자리재단", "gyeonggi"),
        // 74d8fc8d: the address is the condition's name
        ("○ 거주지 : 영종구, 미추홀구, 연수구에 거주하고 있는 관내 고등학생, 관내외 대학교 정규학기 재학생", "인천인재평생교육진흥원", "incheon"),
        ("의왕시에 거주하고 관내 대학에 재학 중인 학생", "경기도 의왕시", "gyeonggi"),
        // 694d829f, cfa0a8e5, 582920fa, b1a47749, 40db2d4a: the parents live there too
        ("○ 본인 및 부모가 공고일 현재 보성군에 1년이상 주소를 두고 실제 거주하고 있는 초,중,고,대학생중 초중등교육법 및 고등교육법에 따른 재학생, 관내 소재 학교 재학생", "전남광주통합특별시 보성군", "jeonnam"),
        // 53090e82: the same, in the bullet above
        ("○ 대학생 본인 또는 직계존속이 경상북도 내에 1년 이상 거주자(주민등록상)\n\n○ 경북 또는 대구 소재 대학의 재학생(휴학생) 또는 졸업생(졸업 후 2년 이내 미취업자)", "경상북도", "gyeongbuk"),
        // c576a50e: the area is the person's
        ("도내 미혼청년인 중소(견)기업 근로자·농업인·소상공인", "충청북도 기획조정실", "chungbuk"),
        // d6cc279b, 646ac43c: schools among organisations
        ("○ 대 상: 관내 기업/기관/단체/학교/대학/도서관 및 개인사업자", "인천광역시 미추홀구", "incheon"),
        ("○ 경기도 내 시·군, 대학, 전통시장 등으로부터 영업장소 사용허가 또는 계약을 완료하고 해당기관으로부터 푸드트레일러 임대지원 추천을 받은 자", "재단법인경기도시장상권진흥원", "gyeonggi"),
        // e7c99e52, dadbd06c: below university
        ("ㅇ (대상) 도내 특성화고 재학생 및 고교졸업생(휴학생, 제대군인 등)", "경상북도", "gyeongbuk"),
        ("○ 도내 유·초·중·고등학생 및 학령기의 학교밖 청소년 중 정신건강의학과 전문의에 의해 검사 및 치료가 필요한 학생", "제주특별자치도교육청", "jeju"),
        ("의왕시에 거주하며 관내 기업에 재직하는 청년", "경기도 의왕시", "gyeonggi"),
        ("아래 요건을 모두 충족하는 자\n - 의왕시 거주자\n - 관내 대학 재학생", "경기도 의왕시", "gyeonggi"),
    ] {
        assert_eq!(routes(text, &[own], region), vec![], "{text}");
    }
}

/// Audit inspection F5 (281e521a).
#[test]
fn residents_listed_beside_students_lift_the_school_code() {
    assert!(!states_education(&["ㅇ (대상) SW중심대학 재학생 및 도민"]));
    assert!(states_education(&["ㅇ (대상) 도내 주민인 대학 재학생"]));
}

/// A text that lets in everybody else, wherever it says so, names no list of
/// people an answer can close.
#[test]
fn a_text_that_admits_everybody_else_tells_no_ways() {
    let young = [band(18, 39)];
    let list = "- 청년 : 만 18세~39세\n- 신혼부부 : 혼인신고일 7년 이내";
    assert_eq!(other_ways(&[list], &young), vec![OtherWay::Newlywed]);
    for more in [
        // cf70e979
        "◉ 소득기준\n - (청년) 연소득 5천만원 이하\n - (청년 외) 연소득 6천만원 이하\n - (신혼부부) 연소득 7천5백만원 이하",
        // b5c4db1d
        "- 청년* 임차인 : 납부한 보증료\n- 청년* 외 임차인 : 납부한 보증료의 90%",
        // 716e967a
        "- 신혼부부: 혼인신고일 7년 이내, 보증료 할인 받은 경우 등 연령 무관",
        "- 장애인\n- 그 밖에 시장이 필요하다고 인정하는 사람",
    ] {
        assert_eq!(other_ways(&[list, more], &young), vec![], "{more}");
    }
}

/// Whoever a text lets in outside the list that was read: in a remark, a
/// line of its own, under or beside an entry, or by "등".
#[test]
fn whoever_the_rest_of_a_text_lets_in_leaves_the_ways_untold() {
    use mazimi_core::eligibility_text::OtherWay::Newlywed;
    let young = [band(18, 39)];
    let list = "- 청년 : 만 18세~39세\n- 신혼부부 : 혼인신고일 7년 이내";
    let below = |line: &str| format!("- 신혼부부\n  ㆍ{line}\n- 청년\n  ㆍ만 18세~39세");
    let told = |texts: &[&str]| other_ways(texts, &young);
    for more in [
        "※ 자립준비청년과 보호종료아동도 신청 가능",
        "* 산업단지 근로자는 연령과 상관없이 신청 가능",
        "북한이탈주민도 신청할 수 있습니다",
        "○ 그 외 시장이 인정하는 사람도 지원",
        "※ 북한이탈주민은 별도 접수",
        "○ 산업단지 근로자",
        "○ 관내 기업",
        "관내 기업",
        "○ 무주택 세대주",
        "○ 농업에 종사하며 거주하는 자",
        "※ 저소득층 별도 모집",
        "※ 임신 중인 경우 지원",
        "※ 외국인의 경우 등록증 제출",
        "※ 연령 초과자라도 심사 후 선정",
        "※ 40세 이상은 별도 문의",
        "※ 임차인이면 됨",
        "※ 신생아 출산 시 지원",
    ] {
        assert_eq!(told(&[&format!("{list}\n{more}")]), vec![], "{more}");
        assert_eq!(told(&[&format!("{list}\n\n{more}")]), vec![], "{more}");
        assert_eq!(told(&[list, more]), vec![], "{more}");
    }
    assert_eq!(told(&[list, "북한이탈주민도 가능"]), vec![]);
    for line in [
        "또는 6세 이하 자녀가 있는 가구",
        "6세 이하 자녀가 있는 가구",
        "혼인신고일 7년 이내 또는 임신 중인 가구",
        "(한부모가족 포함)",
        "유족 포함",
        "출산예정자 포함",
        "유자녀 가구",
        "자녀가 있는 가구",
        "임신 중인 경우",
        "40세 이상은 별도 문의",
        "6세 이하 자녀를 둔 부모",
        "임신 중인 경우 지원",
        "신생아를 출산한 가구",
        "자녀를 양육하는 세대",
        "임신한 사람",
        "출산을 앞둔 산모",
        "혼인신고일 기준 7년 이내 등",
    ] {
        assert_eq!(told(&[&below(line)]), vec![], "{line}");
    }
    for text in [
        "- 청년 : 만 18세~39세\n- 신혼부부(한부모가족 포함) : 혼인신고일 7년 이내",
        "- 청년 : 만 18세~39세\n- 신혼부부 : 혼인신고일 7년 이내(유족 포함)",
        "- 청년 : 만 18세~39세\n- 신혼부부 : 혼인신고일 7년 이내 또는 6세 이하 자녀가 있는 가구",
        "신혼부부, 만 18세~39세 청년 등",
        "만 18세~39세 청년, 신혼부부 등",
        // Numbered lines after a list of "-" are more entries.
        "- 신혼부부\n- 청년 : 만 18세~39세\n 1) 자녀를 둔 세대\n 2) 무주택 세대",
    ] {
        assert_eq!(told(&[text]), vec![], "{text}");
    }
    // What lets in nobody.
    for more in ["※ 예산 소진 시 조기 마감", "○ 기준 중위소득 180% 이하"] {
        let text = format!("{list}\n{more}");
        assert_eq!(told(&[&text]), vec![Newlywed], "{more}");
    }
    // Conditions of the entry, and those about to be of the same group.
    assert_eq!(told(&["신혼부부, 만 18세~39세 청년"]), vec![Newlywed]);
    for line in [
        "혼인신고일 기준 7년 이내",
        "부부 모두 무주택자이며 본인 및 배우자 소유의 주택이 없는 자",
        "신청일 기준 3개월 이내 혼인 예정 또는 혼인신고일 기준 7년 이내의 부부",
        "예비신혼부부 포함",
        "혼인 예정자 포함",
    ] {
        assert_eq!(told(&[&below(line)]), vec![Newlywed], "{line}");
    }
    let beside = "- 청년 : 만 18세~39세\n- 신혼부부(예비신혼부부 포함) : 혼인신고일 7년 이내";
    assert_eq!(told(&[beside]), vec![Newlywed]);
}

/// A child in the care of an entry about families is that entry's condition.
#[test]
fn a_child_is_the_condition_of_a_family_and_of_nobody_else() {
    use mazimi_core::eligibility_text::OtherWay::{Newlywed, SingleParent};
    let young = [band(18, 39)];
    let told = |name: &str| {
        let text = format!("- {name}\n  ㆍ자녀를 양육하는 가구\n- 청년\n  ㆍ만 18세~39세");
        other_ways(&[&text], &young)
    };
    assert_eq!(told("한부모가족"), vec![SingleParent]);
    assert_eq!(told("신혼부부"), vec![]);
    // 56a7cd95
    let home = "- 신혼부부\n  ㆍ본인 소유의 주택이 없는 자\n- 청년\n  ㆍ만 18세~39세";
    assert_eq!(other_ways(&[home], &young), vec![Newlywed]);
}

/// Who is named only in the title or in what is given may come in as well.
#[test]
fn a_group_named_beside_the_applicants_is_another_way() {
    use mazimi_core::eligibility_text::OtherWay::{Disabled, Newlywed};
    let found = [Newlywed];
    for text in ["청년 및 한부모 주거 지원", "신혼부부·장애인에게 지급"] {
        assert!(names_others(&[text], &found), "{text}");
    }
    assert!(!names_others(&["신혼부부·청년에게 지급", ""], &found));
    assert!(!names_others(&["장애인과 신혼부부"], &[Newlywed, Disabled]));
}
