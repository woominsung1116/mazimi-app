//! The last look at a finished form. Every form here is written by hand, as
//! people would read it, so nothing depends on how notices are sorted.
use mazimi_core::notice_gate::{keeps_old, Reason};

fn gate(source: &str, lines: &[&str]) -> Option<Reason> {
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
