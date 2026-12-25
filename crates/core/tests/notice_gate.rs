//! The last look at a finished form. Every form here is written by hand, as
//! people would read it, so nothing depends on how notices are sorted.
use mazimi_core::notice_gate::{keeps_old, Reason};

fn gate(source: &'static str, lines: &[&str]) -> Option<Reason> {
    let lines: Vec<String> = lines.iter().map(|line| line.to_string()).collect();
    keeps_old(&[("지원 대상", source)], &lines).map(|(reason, _)| reason)
}

#[test]
fn an_eligible_group_does_not_stand_among_the_excluded_alone() {
    let source = "○ 보성군에 주소를 둔 국가보훈대상자\n - 참전명예수당 지급대상자 제외";
    let lost = "제외 대상\n· 보성군에 주소를 둔 국가보훈대상자\n  - 참전명예수당 지급대상자 제외";
    assert_eq!(gate(source, &[lost]), Some(Reason::OnlyExcluded));
    let shown = "지원 대상: 보성군에 주소를 둔 국가보훈대상자";
    assert_eq!(gate(source, &[shown, lost]), None);

    // The name alone reads as if the group were left out.
    let source = "○ 대상자 : 수급자 또는 차상위계층\n - 차상위계층: 차상위장애인, 차상위자활\n  ※ 행려환자는 지원 불가";
    let named = [
        "지원 대상\n· 대상자 : 수급자 또는 차상위계층\n  - 차상위계층: 차상위장애인, 차상위자활",
        "제외 대상\n· 차상위계층\n  ※ 행려환자는 지원 불가",
    ];
    assert_eq!(gate(source, &named), Some(Reason::OnlyExcluded));

    // Whom the notice also lets in, over a line that leaves somebody out.
    let source = "○ 혼인신고 1년이 지난 부부\n - (연령제한 없음, 사실혼 부부 지원 가능)\n - 임신 기록이 있을 시 지원 대상 제외";
    let married = "지원 대상: 혼인신고 1년이 지난 부부";
    let over =
        "제외 대상\n· 연령제한 없음, 사실혼 부부 지원 가능\n  - 임신 기록이 있을 시 지원 대상 제외";
    assert_eq!(gate(source, &[married, over]), Some(Reason::OnlyExcluded));
    // Under an exclusion the same words are its exception.
    let source = "○ 관내 청년\n○ 재직자 제외\n - 휴직 중이면 지원 가능";
    let exception = [
        "지원 대상: 관내 청년",
        "제외 대상\n· 재직자 제외\n  - 휴직 중이면 지원 가능",
    ];
    assert_eq!(gate(source, &exception), None);

    // Under the notice's own title, which the form does not repeat.
    let source = "○ 관내 청년\n○ 지원제외\n - 공무원\n - 타 사업 수혜자";
    let titled = [
        "지원 대상: 관내 청년",
        "제외 대상\n· 공무원\n· 타 사업 수혜자",
    ];
    assert_eq!(gate(source, &titled), None);
}

#[test]
fn who_may_apply_is_shown_as_such() {
    let source = "○ 발달장애인 및 그 가족\n○ 제외대상\n - 유사한 서비스를 받고 있는 자";
    let out = "제외 대상: 유사한 서비스를 받고 있는 자";
    let hidden = [out, "공고의 추가 조건: 발달장애인 및 그 가족"];
    assert_eq!(gate(source, &hidden), Some(Reason::NobodyEligible));
    assert_eq!(
        gate(source, &["지원 대상: 발달장애인 및 그 가족", out]),
        None
    );
    assert_eq!(
        gate(source, &["필수 조건: 발달장애인 및 그 가족", out]),
        None
    );
}

#[test]
fn a_sentence_with_both_sides_is_not_an_exclusion() {
    let source = "중소기업기본법에 따른 중소기업으로 공공기관 및 공공시설은 제외";
    let whole = format!("제외 대상: {source}");
    assert_eq!(gate(source, &[&whole]), Some(Reason::BothSides));
    let whole = format!("지원 대상: {source}");
    assert_eq!(gate(source, &[&whole]), None);

    // The halves stand side by side, also in brackets.
    for source in [
        "다두 사육농가 우선 지원, 암소 매입농가 제외(번식우 농가에 한함)",
        "(초혼자에 한함, 외국인은 참여 불가)",
    ] {
        let line = format!("제외 대상: {source}");
        assert_eq!(gate(source, &[&line]), Some(Reason::BothSides), "{source}");
    }
    let source = "공무원 제외, 재직자 제외(휴직자에 한함)";
    assert_eq!(
        gate(
            source,
            &["제외 대상: 공무원 제외, 재직자 제외(휴직자에 한함)"]
        ),
        None
    );
}

#[test]
fn groups_are_not_joint_requirements() {
    let source = "○ 자격기준\n - 만 60세 이상인 자\n - 지체 및 뇌병변 등록 장애인\n - 상이등급 판정을 받은 자";
    let joint =
        "필수 조건\n· 만 60세 이상인 자\n· 지체 및 뇌병변 등록 장애인\n· 상이등급 판정을 받은 자";
    assert_eq!(gate(source, &[joint]), Some(Reason::Alternatives));
    let all = "필수 조건\n· 다음을 모두 충족하는 자\n  - 만 60세 이상인 자\n  - 관내 거주자";
    assert_eq!(gate("", &[all]), None);

    // The title that made them alternatives is gone.
    let source = "○ 다음 중 어느 하나\n - 소득 60% 이하\n - 재산 1억원 이하";
    let bare = "필수 조건\n· 소득 60% 이하\n· 재산 1억원 이하";
    assert_eq!(gate(source, &[bare]), Some(Reason::Alternatives));
    let kept = "필수 조건\n· 다음 중 어느 하나\n  - 소득 60% 이하\n  - 재산 1억원 이하";
    assert_eq!(gate(source, &[kept]), None);
}

#[test]
fn what_is_also_accepted_is_no_requirement() {
    let source = "관내 거주하는 95세 이상 어르신\n - 장기입원자 인정";
    let target = "지원 대상: 관내 거주하는 95세 이상 어르신";
    let asked = [target, "필수 조건: 장기입원자 인정"];
    assert_eq!(gate(source, &asked), Some(Reason::Admission));
    let limited = [target, "필수 조건: 재학생만 인정"];
    assert_eq!(gate(source, &limited), None);
}

#[test]
fn what_gets_nothing_is_not_eligible() {
    let source = "○ 관내 어업인\n○ 전부미지급\n - 거짓으로 직불금을 신청한 경우";
    let paid = "지원 대상\n· 관내 어업인\n· 거짓으로 직불금을 신청한 경우";
    assert_eq!(gate(source, &[paid]), Some(Reason::Unpaid));
    let said = "지원 대상\n· 관내 어업인\n· 휴학생은 신청 불가";
    assert_eq!(gate(source, &[said]), Some(Reason::Unpaid));
    let right = [
        "지원 대상: 관내 어업인",
        "제외 대상\n· 전부미지급\n  - 거짓으로 직불금을 신청한 경우",
    ];
    assert_eq!(gate(source, &right), None);
}

#[test]
fn members_of_one_list_are_not_split_between_eligible_and_required() {
    let source = "○ 성실납세자\n○ 장애인\n○ 다둥이 행복카드 소지차량 중 2자녀이상";
    let split = [
        "지원 대상\n· 성실납세자\n· 장애인",
        "필수 조건: 다둥이 행복카드 소지차량 중 2자녀이상",
    ];
    assert_eq!(gate(source, &split), Some(Reason::Split));
    let whole = "지원 대상\n· 성실납세자\n· 장애인\n· 다둥이 행복카드 소지차량 중 2자녀이상";
    assert_eq!(gate(source, &[whole]), None);

    // One line in each slot is a split list as well.
    let source = "○ 면접준비비용: 18세~45세 미취업 청년\n○ 취업성공수당: 18세~45세 취업성공 청년";
    let parts = [
        "지원 대상: 면접준비비용: 18세~45세 미취업 청년",
        "필수 조건: 취업성공수당: 18세~45세 취업성공 청년",
    ];
    assert_eq!(gate(source, &parts), Some(Reason::Split));

    // Two titles in quotation marks.
    let source = "○ 「ICCA 기준」 50명 이상 참가\n○ 「UIA 기준」 250명 이상 참가하는 회의";
    let quoted = [
        "지원 대상: 「ICCA 기준」 50명 이상 참가",
        "필수 조건: 「UIA 기준」 250명 이상 참가하는 회의",
    ];
    assert_eq!(gate(source, &quoted), Some(Reason::Split));

    // The same part under both, from two fields of the source.
    let lines = [
        "지원 대상\n· 기업: 5인 이상 기업\n· 취업애로청년: 4개월 이상 실업상태",
        "필수 조건\n· 취업애로청년: 4개월 이상 실업상태 등",
    ]
    .map(str::to_owned);
    let fields = [
        (
            "지원 대상",
            "○ 기업: 5인 이상 기업\n○ 취업애로청년: 4개월 이상 실업상태",
        ),
        ("선정 기준", "○ 취업애로청년: 4개월 이상 실업상태 등"),
    ];
    let reason = keeps_old(&fields, &lines).map(|(reason, _)| reason);
    assert_eq!(reason, Some(Reason::Split));

    // "…대상" names a group, not what is asked of everybody.
    let source = "○ 성인병 검진 대상: 만40세 이상\n○ 전립선암 검진 대상: 50세 이상 남성";
    let exams = [
        "지원 대상: 전립선암 검진 대상: 50세 이상 남성",
        "필수 조건: 성인병 검진 대상: 만40세 이상",
    ];
    assert_eq!(gate(source, &exams), Some(Reason::Split));

    // Names in brackets under one heading may all be kinds of it.
    let source = "○ 건강취약계층\n - (연령기준) 65세 이상 노인\n - (사회적특성) 독거노인";
    let kinds = [
        "지원 대상\n· 건강취약계층\n  - 사회적특성: 독거노인",
        "필수 조건: 연령기준: 65세 이상 노인",
    ];
    assert_eq!(gate(source, &kinds), Some(Reason::Split));
    let together =
        "지원 대상\n· 건강취약계층\n  - 연령기준: 65세 이상 노인\n  - 사회적특성: 독거노인";
    assert_eq!(gate(source, &[together]), None);
    // Without a heading they are conditions beside a group.
    let source = "○ (대상 질환) 인공관절 치환술 환자\n○ (연령) 만 60세 이상";
    let beside = [
        "지원 대상: 대상 질환: 인공관절 치환술 환자",
        "필수 조건: 연령: 만 60세 이상",
    ];
    assert_eq!(gate(source, &beside), None);

    // A line that names a condition holds for the whole list.
    let source = "○ 성실납세자\n○ 장애인\n○ 소득기준 : 중위소득 100% 이하";
    let named = [
        "지원 대상\n· 성실납세자\n· 장애인",
        "필수 조건: 소득기준 : 중위소득 100% 이하",
    ];
    assert_eq!(gate(source, &named), None);
    // Not where one line of the list is enough.
    let source = "○ 선정기준(1가지 이상 해당하는 자)\n - 의료급여 수급권자\n - 다문화가정\n - 보습제 소득기준: 중위소득 100% 이하 가정";
    let one = [
        "지원 대상\n· 선정기준(1가지 이상 해당하는 자)\n  - 의료급여 수급권자\n  - 다문화가정",
        "필수 조건\n· 선정기준(1가지 이상 해당하는 자)\n  - 보습제 소득기준: 중위소득 100% 이하 가정",
    ];
    assert_eq!(gate(source, &one), Some(Reason::Split));
    // One group with its conditions, one of them named.
    let source = "○ 무주택 청년 세대주\n○ 주택기준 : 보증금 2억원 이하\n○ 임대차계약을 체결한 자";
    let joint = [
        "지원 대상: 무주택 청년 세대주",
        "필수 조건\n· 주택기준 : 보증금 2억원 이하\n· 임대차계약을 체결한 자",
    ];
    assert_eq!(gate(source, &joint), None);
    // A list that asks for all of its lines may be split.
    let source = "○ 다음을 모두 충족하는 자\n - 관내 청년\n - 무주택자\n - 중위소득 100% 이하";
    let all = [
        "지원 대상\n· 다음을 모두 충족하는 자\n  - 관내 청년\n  - 무주택자",
        "필수 조건\n· 다음을 모두 충족하는 자\n  - 중위소득 100% 이하",
    ];
    assert_eq!(gate(source, &all), None);
}

#[test]
fn several_cases_are_not_joint_requirements() {
    let source = "○ 세부 요건\n - 3일 이상 입원한 경우\n - 감염병으로 격리 중인 경우";
    let joint = "필수 조건\n· 3일 이상 입원한 경우\n· 감염병으로 격리 중인 경우";
    assert_eq!(gate(source, &[joint]), Some(Reason::Cases));
    // Brackets of one measure.
    let source = "○ 대상 세분화\n - 만 6~12세\n - 만 13~18세";
    let brackets = "필수 조건\n· 만 6~12세\n· 만 13~18세";
    assert_eq!(gate(source, &[brackets]), Some(Reason::Cases));
    let source = "○ 모두 충족\n - 3일 이상 입원한 경우\n - 관내에 거주하는 경우";
    let all = "필수 조건\n· 모두 충족\n  - 3일 이상 입원한 경우\n  - 관내에 거주하는 경우";
    assert_eq!(gate(source, &[all]), None);
}

#[test]
fn a_line_of_one_group_is_not_shown_without_it() {
    let source = "○ 등록장애인\n○ 노인\n - 65세 이상";
    let lost = ["지원 대상\n· 등록장애인\n· 노인", "필수 조건: 65세 이상"];
    assert_eq!(gate(source, &lost), Some(Reason::Orphan));
    let kept = [
        "지원 대상\n· 등록장애인\n· 노인",
        "필수 조건\n· 노인\n  - 65세 이상",
    ];
    assert_eq!(gate(source, &kept), None);
    // The last label claims nothing about who may apply, so there it is a
    // lost group only.
    let source = "○ 인공와우 수술자\n○ 노인\n - 인공와우: 청각을 제공하는 전자장치";
    let explained = [
        "지원 대상\n· 인공와우 수술자\n· 노인",
        "공고의 추가 조건: 인공와우: 청각을 제공하는 전자장치",
    ];
    assert_eq!(gate(source, &explained), Some(Reason::LostParent));
    // With one group there is nothing to mix up.
    let source = "○ 노인\n - 65세 이상";
    assert_eq!(
        gate(source, &["지원 대상: 노인", "필수 조건: 65세 이상"]),
        None
    );
}

#[test]
fn an_unclear_title_excludes_nobody() {
    let source = "○ 관내 청년\n○ 참여 제한요건 : 34세 이하인 자";
    let out = [
        "지원 대상: 관내 청년",
        "제외 대상: 참여 제한요건 : 34세 이하인 자",
    ];
    assert_eq!(gate(source, &out), Some(Reason::UnclearTitle));
    let source = "○ 관내 청년\n○ 참여 제한\n - 만 65세 이상인 자";
    let meets = [
        "지원 대상: 관내 청년",
        "제외 대상\n· 참여 제한\n  - 만 65세 이상인 자",
    ];
    assert_eq!(gate(source, &meets), Some(Reason::UnclearTitle));
    let source = "○ 관내 청년\n○ 참여 제한 : 34세 초과자";
    let clear = ["지원 대상: 관내 청년", "제외 대상: 참여 제한 : 34세 초과자"];
    assert_eq!(gate(source, &clear), None);
}

#[test]
fn a_limit_on_income_says_that_it_is_one() {
    let income = |body: &'static str| {
        let line = format!("필수 조건: {body}");
        keeps_old(&[("소득 기준", body)], &[line]).map(|(reason, _)| reason)
    };
    let amounts = "청년 5천만원, 신혼부부 7.5천만원 이하";
    assert_eq!(income(amounts), Some(Reason::NoMeasure));
    assert_eq!(income("연소득 5천만원 이하"), None);
    assert_eq!(income("기초생활수급자, 차상위계층"), None);
    // The other fields do not hide a name that was there.
    let line = format!("필수 조건: {amounts}");
    assert_eq!(gate(amounts, &[&line]), None);
}

#[test]
fn money_already_received_is_not_asked_for() {
    let shown = |title: &str, line: &str, label: &str| {
        let source: &'static str = format!("○ 관내 사업주\n○ {title}\n - {line}").leak();
        gate(
            source,
            &["지원 대상: 관내 사업주", &format!("{label}: {line}")],
        )
    };
    let limits = [
        "신청제한",
        "지원 제외 사항",
        "선정기준(지원제한)",
        "중복지원 불가 :",
    ];
    let received = [
        "유사한 사업에서 장려금을 받은 경우(차액 지급)",
        "타 기관의 월세 지원을 받고 있는 가구",
        "같은 목적의 수당을 이미 지급받은 사람",
    ];
    for title in limits {
        for line in received {
            for label in ["필수 조건", "지원 대상"] {
                let reason = shown(title, line, label);
                assert_eq!(reason, Some(Reason::Received), "{title} / {line}");
            }
            assert_ne!(shown(title, line, "제외 대상"), Some(Reason::Received));
        }
    }
    // Asked for under any other heading, even one that mentions a limit.
    let asked = "기초생활수급자로 생계급여를 받는 가구";
    for title in [
        "선정기준",
        "소득요건",
        "연령 제한 없음",
        "지원 대상(외국인 제외)",
    ] {
        assert_ne!(
            shown(title, asked, "필수 조건"),
            Some(Reason::Received),
            "{title}"
        );
    }
    // Under limits, what must not have been received is asked for.
    for line in ["유사한 지원을 받은 적이 없는 자", "고용보험 가입 필수"] {
        assert_ne!(
            shown("신청제한", line, "필수 조건"),
            Some(Reason::Received),
            "{line}"
        );
    }
    // A field may be the heading.
    let body = "다른 장학금을 받고 있는 학생";
    let line = [format!("필수 조건: {body}")];
    let reason = keeps_old(&[("참여 제한", body)], &line).map(|(reason, _)| reason);
    assert_eq!(reason, Some(Reason::Received));
}

#[test]
fn a_line_does_not_stand_twice_in_one_block() {
    let source = "○ 장애인\n - 감면내역: 50% 감면\n○ 다자녀 가정\n - 감면내역: 50% 감면";
    let target = "지원 대상\n· 장애인\n· 다자녀 가정";
    let lost = "공고의 추가 조건\n· 감면내역: 50% 감면\n· 감면내역: 50% 감면";
    assert_eq!(gate(source, &[target, lost]), Some(Reason::Repeated));
    // Under its group each of them says for whom.
    let kept =
        "공고의 추가 조건\n· 장애인\n  - 감면내역: 50% 감면\n· 다자녀 가정\n  - 감면내역: 50% 감면";
    assert_eq!(gate(source, &[target, kept]), None);
    // A group may stand in two blocks, with what each says of it.
    let source = "○ 장애인\n - 등록증 소지자\n - 시설 입소자 제외";
    let two = [
        "지원 대상\n· 장애인\n  - 등록증 소지자",
        "제외 대상\n· 장애인\n  - 시설 입소자 제외",
    ];
    assert_eq!(gate(source, &two), None);
}

#[test]
fn a_line_keeps_what_it_is_under() {
    // "경제요건 미평가" holds for one of the two groups.
    let source = "○ 치과 환자\n - 의료급여 수급자\n○ 기타 환자\n - 경제요건 미평가";
    let target = "지원 대상\n· 치과 환자\n  - 의료급여 수급자\n· 기타 환자";
    let lost = [target, "공고의 추가 조건: 경제요건 미평가"];
    assert_eq!(gate(source, &lost), Some(Reason::LostParent));
    let kept = [target, "공고의 추가 조건\n· 기타 환자\n  - 경제요건 미평가"];
    assert_eq!(gate(source, &kept), None);

    // With one group there is nothing to mix up, and a section title says no
    // more than the label.
    let source = "○ 관내 청년\n - 저소득층 우선 선발\n○ 신청제외\n - 공무원";
    let one = [
        "지원 대상: 관내 청년",
        "제외 대상: 공무원",
        "우선 선발·가산점: 저소득층 우선 선발",
    ];
    assert_eq!(gate(source, &one), None);
    // But not under another label than its own.
    let other = [
        "지원 대상: 관내 청년",
        "우선 선발·가산점: 저소득층 우선 선발",
        "공고의 추가 조건: 공무원",
    ];
    assert_eq!(gate(source, &other), Some(Reason::LostParent));

    // The list of a limit, and the explanation of a word in one.
    let list = "○ 관내 상점\n○ 신청제외\n - 체납자\n - 군이 정한 제외업종*\n  · 어업, 발전업";
    let shown = [
        "지원 대상: 관내 상점",
        "제외 대상\n· 체납자\n· 군이 정한 제외업종*",
        "공고의 추가 조건: 어업, 발전업",
    ];
    assert_eq!(gate(list, &shown), Some(Reason::LostParent));
    // A limit is lost even where it stands alone.
    let alone = "○ 신청제외\n - 군이 정한 제외업종*\n  · 어업, 발전업";
    let shown = [
        "제외 대상: 군이 정한 제외업종*",
        "공고의 추가 조건: 어업, 발전업",
    ];
    assert_eq!(gate(alone, &shown), Some(Reason::LostParent));
    let word = "○ 난청 환자\n○ 신청제외\n - 체납자\n - 인공와우* 재료 중복 신청 불가\n  · 소리를 듣게 하는 장치";
    let shown = [
        "지원 대상: 난청 환자",
        "제외 대상\n· 체납자\n· 인공와우* 재료 중복 신청 불가",
        "공고의 추가 조건: 소리를 듣게 하는 장치",
    ];
    assert_eq!(gate(word, &shown), None);
}

#[test]
fn an_exclusion_of_one_entry_is_not_one_of_all() {
    let source = "○ 반값 할인\n - 저공해차 : 스티커 부착 차량\n - 경유 차량 제외\n - 전기차 : 충전 중인 차량";
    let target =
        "지원 대상\n· 반값 할인\n  - 저공해차 : 스티커 부착 차량\n  - 전기차 : 충전 중인 차량";
    let out = "제외 대상\n· 반값 할인\n  - 경유 차량 제외";
    assert_eq!(gate(source, &[target, out]), Some(Reason::Between));
    // After the last entry it is for the whole list, as is a named one.
    let source = "○ 반값 할인\n - 저공해차 : 스티커 부착 차량\n - 전기차 : 충전 중인 차량\n - 경유 차량 제외";
    assert_eq!(gate(source, &[target, out]), None);
    let source = "○ 반값 할인\n - 저공해차 : 스티커 부착 차량\n - 제외 차량 : 경유 차량\n - 전기차 : 충전 중인 차량";
    let out = "제외 대상\n· 반값 할인\n  - 제외 차량 : 경유 차량";
    assert_eq!(gate(source, &[target, out]), None);
    // Conditions of one person have no names of their own.
    let source = "○ 관내 95세 이상 어르신\n○ 사망, 전출 제외\n○ 6개월 이상 거주자";
    let person = [
        "지원 대상\n· 관내 95세 이상 어르신\n· 6개월 이상 거주자",
        "제외 대상: 사망, 전출 제외",
    ];
    assert_eq!(gate(source, &person), None);
}

#[test]
fn a_list_of_the_eligible_is_shown_whole() {
    let source = "○ 등록장애인\n○ 병역 의무를 마친 경우(2026. 1. 1. 이후)\n○ 한부모가족";
    let divided = [
        "지원 대상\n· 등록장애인\n· 한부모가족",
        "공고의 추가 조건: 병역 의무를 마친 경우(2026. 1. 1. 이후)",
    ];
    assert_eq!(gate(source, &divided), Some(Reason::Divided));
    let whole = "지원 대상\n· 등록장애인\n· 병역 의무를 마친 경우(2026. 1. 1. 이후)\n· 한부모가족";
    assert_eq!(gate(source, &[whole]), None);

    // Another section, with lines of its own.
    let source = "○ 등록장애인\n○ 지원내용\n - 수술비 지원";
    let section = [
        "지원 대상: 등록장애인",
        "공고의 추가 조건\n· 지원내용\n  - 수술비 지원",
    ];
    assert_eq!(gate(source, &section), None);

    // A sentence over the groups after it, each with lines of its own.
    let source =
        "○ 다음의 자격을 갖춘 자에게 공급합니다.\n○ 대학생\n - 무주택자\n○ 청년\n - 미혼인 사람";
    let over = [
        "지원 대상\n· 대학생\n  - 무주택자\n· 청년\n  - 미혼인 사람",
        "공고의 추가 조건: 다음의 자격을 갖춘 자에게 공급합니다.",
    ];
    assert_eq!(gate(source, &over), None);
    // Over plain entries it belongs to them.
    let source = "○ 다음에 해당하는 경우 지급\n○ 등록장애인\n○ 한부모가족";
    let plain = [
        "지원 대상\n· 등록장애인\n· 한부모가족",
        "공고의 추가 조건: 다음에 해당하는 경우 지급",
    ];
    assert_eq!(gate(source, &plain), Some(Reason::Divided));

    // One title over all of its cases is no list of groups.
    let source =
        "○ 다음에 해당하고 변호인이 없는 때\n○ 선정 기준표\n - 미성년자\n - 70세 이상인 사람";
    let cases = [
        "지원 대상\n· 선정 기준표\n  - 미성년자\n  - 70세 이상인 사람",
        "공고의 추가 조건: 다음에 해당하고 변호인이 없는 때",
    ];
    assert_eq!(gate(source, &cases), Some(Reason::Divided));
    // The terms of an offer are one running line, not a list.
    let lines = [
        "지원 대상: 대학생".to_owned(),
        "공고의 추가 조건: 연간 결제".to_owned(),
    ];
    let terms = keeps_old(&[("이용 조건", "대학생 · 연간 결제")], &lines);
    assert_eq!(terms.map(|(reason, _)| reason), None);
    let list = keeps_old(&[("지원 대상", "○ 대학생\n○ 연간 결제")], &lines);
    assert_eq!(list.map(|(reason, _)| reason), Some(Reason::Divided));
}
