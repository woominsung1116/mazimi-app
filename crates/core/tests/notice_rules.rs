//! The rules alone against the approved form of 12 public notices and against
//! 30 notices a person sorted, December 2026.
use mazimi_core::{
    notice_format::{self, Slot},
    notice_gate::keeps_old,
    notice_pieces::{fields, split_fields, Piece},
    notice_rules,
};
use serde_json::Value;

fn jsonl(text: &str) -> Vec<Value> {
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn cut(raw: &[(&'static str, &str)]) -> Vec<Piece> {
    split_fields(raw.iter().copied())
}

fn show(pieces: &[Piece]) -> Option<Vec<String>> {
    notice_format::lines(pieces, &notice_rules::sorting(pieces)?)
}

/// (slot, depth, text) of every line. The approved lines and ours differ in
/// the list mark of deeper rows and in how a slot with one row is written.
fn rows(entries: &[String]) -> Vec<(String, usize, String)> {
    let mut rows = Vec::new();
    let mut slot = String::new();
    for line in entries.iter().flat_map(|entry| entry.lines()) {
        let label = Slot::ALL.iter().find_map(|slot| {
            let rest = line.strip_prefix(slot.label())?;
            (rest.is_empty() || rest.starts_with(": ")).then_some((slot.label(), rest))
        });
        if let Some((label, rest)) = label {
            slot = label.to_owned();
            if let Some(only) = rest.strip_prefix(": ") {
                rows.push((slot.clone(), 0, only.to_owned()));
            }
            continue;
        }
        let depth = line.chars().take_while(|c| *c == ' ').count() / 2;
        let note = line.trim_start().starts_with('※');
        let text = line.trim_start().trim_start_matches(['·', '-', '※', ' ']);
        let text = if note {
            format!("※ {text}")
        } else {
            text.to_owned()
        };
        rows.push((slot.clone(), depth, text));
    }
    rows
}

/// Three notices differ on purpose from what was approved: in the third the
/// sentence after "⁎" lets somebody back in, so it is a ※ remark of its own; a
/// heading that says all conditions must be met is kept; and terms of payment
/// are not whom a benefit is for.
#[test]
fn the_approved_examples_come_out_as_approved() {
    let mut wrong = Vec::new();
    for notice in jsonl(include_str!("fixtures/notice_rules_targets.jsonl")) {
        let text = |key: &str| notice[key].as_str().unwrap_or_default();
        let raw = fields(
            text("source_type"),
            text("program_type"),
            notice["conditions"].as_str(),
            Some(&notice["raw"]),
        );
        let shown = show(&cut(&raw)).unwrap_or_default();
        let target: Vec<String> = serde_json::from_value(notice["target"].clone()).unwrap();
        let (is, want) = (rows(&shown), rows(&target));
        if is != want {
            let differ = |a: &[(String, usize, String)], b: &[(String, usize, String)]| {
                a.iter()
                    .filter(|row| !b.contains(row))
                    .map(|row| format!("{row:?}"))
                    .collect::<Vec<_>>()
                    .join("\n    ")
            };
            wrong.push(format!(
                "{}\n  shown only\n    {}\n  approved only\n    {}",
                text("title"),
                differ(&is, &want),
                differ(&want, &is)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Whom a notice is for and what they must meet are one answer to "may I
/// apply?"; an exclusion or a preference shown as that, or the reverse, would
/// mislead.
#[test]
fn the_rules_agree_with_a_person_and_never_turn_a_statement_around() {
    let (mut all, mut right, mut severe) = (0, 0, Vec::new());
    for notice in jsonl(include_str!("fixtures/notice_format_labels.jsonl")) {
        let pieces: Vec<Piece> = notice["pieces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| Piece {
                field: Box::leak(p["field"].as_str().unwrap().to_owned().into_boxed_str()),
                number: p["number"].as_str().unwrap().into(),
                text: p["text"].as_str().unwrap().into(),
                depth: u8::try_from(p["depth"].as_u64().unwrap()).unwrap(),
                note: p["note"].as_bool().unwrap(),
            })
            .collect();
        let expected: Vec<notice_format::Sorted> =
            serde_json::from_value(notice["expected"].clone()).unwrap();
        let Some(sorted) = notice_rules::sorting(&pieces) else {
            continue;
        };
        let kind = |slot: Slot| match slot {
            Slot::Required => Slot::Target,
            slot => slot,
        };
        let decides = |slot| matches!(slot, Slot::Target | Slot::Excluded | Slot::Preferred);
        for (is, want) in sorted.iter().zip(&expected) {
            if want.slot == Slot::Heading {
                continue;
            }
            all += 1;
            let (is, wanted) = (kind(is.slot), kind(want.slot));
            right += usize::from(is == wanted);
            if is != wanted && decides(is) && decides(wanted) {
                severe.push(format!(
                    "{} {:?} {}",
                    notice["no"],
                    is,
                    pieces[want.n - 1].text
                ));
            }
        }
    }
    assert!(severe.is_empty(), "{}", severe.join("\n"));
    assert!(right * 100 >= all * 95, "{right} of {all}");
}

fn shown(field: &'static str, text: &str) -> String {
    show(&cut(&[(field, text)])).map_or_else(String::new, |lines| lines.join("\n"))
}

#[test]
fn a_bracketed_title_on_its_own_line_heads_what_follows() {
    let text = "○ 신청 자격\n - 45일 이상 사업자등록증을 유지한 자\n <지원제외자>\n - 외국국적자\n○ 문의: 구청";
    assert_eq!(
        shown("지원 대상", text),
        "지원 대상: 45일 이상 사업자등록증을 유지한 자\n제외 대상: 외국국적자\n공고의 추가 조건\n· 문의: 구청"
    );
    let text = "관내 청년\n〔안마사업 참여 제외 대상〕\n- 직장 가입자";
    assert_eq!(
        shown("지원 대상", text),
        "지원 대상: 관내 청년\n제외 대상\n· 안마사업 참여 제외 대상\n  - 직장 가입자"
    );
    // The same title in the middle of a line.
    let text = "관내 농업인 [지원제외] 농업경영체를 등록하지 않은 자";
    assert_eq!(
        shown("지원 대상", text),
        "지원 대상: 관내 농업인\n제외 대상: [지원제외] 농업경영체를 등록하지 않은 자"
    );
}

#[test]
fn a_list_under_a_sentence_that_excludes_is_excluded() {
    let text = "○ 관내 청년\n○ 다음 각 호에 해당하는 경우 선정에서 제외하여야 한다.\n - 교부를 제한받은 경우\n - 중복수급에 해당되는 경우";
    assert_eq!(
        shown("선정 기준", text),
        "지원 대상: 관내 청년\n제외 대상\n· 다음 각 호에 해당하는 경우 선정에서 제외하여야 한다.\n  - 교부를 제한받은 경우\n  - 중복수급에 해당되는 경우"
    );
}

/// The source's field of exclusions often says again who may apply.
#[test]
fn a_field_of_exclusions_that_admits_is_not_sorted_against_its_name() {
    let both = |text| {
        show(&split_fields(
            [("추가 자격", "관내 청년"), ("참여 제한", text)].into_iter(),
        ))
        .map(|lines| lines.join("\n"))
    };
    for text in [
        "제천시에 거주하는 19세 이상 45세 이하 청년",
        "대학교 재학생 및 휴학생",
    ] {
        assert_eq!(both(text), None);
    }
    for (text, slot) in [
        ("재학생도 참여 가능", "공고의 추가 조건"),
        ("휴학생", "제외 대상"),
    ] {
        assert_eq!(
            both(text),
            Some(format!("지원 대상: 관내 청년\n{slot}: {text}"))
        );
    }
}

#[test]
fn a_sentence_that_lets_somebody_in_is_not_alone_under_exclusions() {
    let text = "○ 관내 청년\n○ 취업 중인 사람은 신청 불가\n ※ 다만, 단기근로자는 신청 가능";
    assert_eq!(
        shown("지원 대상", text),
        "지원 대상: 관내 청년\n제외 대상\n· 취업 중인 사람은 신청 불가\n  ※ 다만, 단기근로자는 신청 가능"
    );
}

#[test]
fn a_requirement_with_an_exclusion_in_brackets_stays_whole() {
    let text = "관내 고등학교 학생(교육급여 대상자 제외)";
    assert_eq!(shown("지원 대상", text), format!("지원 대상: {text}"));
}

#[test]
fn ranks_prefer_only_where_the_notice_says_so() {
    let ranks = "- 1순위: 기초생활수급자\n- 2순위: 차상위계층";
    // Together they are everybody who may apply.
    assert!(shown("지원 대상", ranks).starts_with("지원 대상\n"));
    assert!(shown("지원 대상", &format!("(신청 자격)\n{ranks}")).starts_with("지원 대상\n"));
    let text = format!("관내 청년\n(우선선발 순위)\n{ranks}");
    assert!(shown("지원 대상", &text).contains("우선 선발·가산점\n"));
}

#[test]
fn a_sentence_inherits_no_exclusion_its_words_do_not_state() {
    let text = "(제외 대상)\n- 외국국적자\n- 자세한 요건은 누리집에서 확인 바랍니다";
    assert_eq!(
        shown("지원 대상", &format!("관내 청년\n{text}")),
        "지원 대상: 관내 청년\n제외 대상: 외국국적자\n공고의 추가 조건: 자세한 요건은 누리집에서 확인 바랍니다"
    );
    let mixed = format!("관내 청년\n{text}\n- 전입한 사람에게 지원");
    assert_eq!(sorted("지원 대상", &mixed), None);
    for text in [
        "제외대상자 「의료급여법」에 따라 의료급여를 받는 자",
        "실제 거주하지 아니하는 경우에는 제외 대상임",
        "다른 직접지불금과 중복 지급할 수 없음",
        "(타 수당 지원 대상자의 경우, 지원 불가)",
    ] {
        assert!(
            shown("지원 대상", &format!("관내 청년\n{text}")).contains("제외 대상: "),
            "{text}"
        );
    }
}

/// Sorted lines of a notice of one field, `None` where it keeps its old form.
fn sorted(field: &'static str, text: &str) -> Option<String> {
    show(&cut(&[(field, text)])).map(|lines| lines.join("\n"))
}

/// A line that introduces a list and the list go together, or the notice is
/// not sorted at all.
#[test]
fn a_list_of_the_excluded_stays_under_the_line_that_opens_it() {
    for (text, lines) in [
        (
            "○ 관내 청년\n○ 단, 아래에 해당하는 자는 제외\n- 체납 사실이 있는 사람\n- 외국인",
            "지원 대상: 관내 청년\n제외 대상\n· 단, 아래에 해당하는 자는 제외\n  - 체납 사실이 있는 사람\n  - 외국인",
        ),
        (
            "만 18세 이상 실업자\n다음에 해당하는 경우에는 참여할 수 없습니다.\n대학 재학생\n근무 태도가 불량한 자",
            "지원 대상: 만 18세 이상 실업자\n제외 대상\n· 다음에 해당하는 경우에는 참여할 수 없습니다.\n  - 대학 재학생\n  - 근무 태도가 불량한 자",
        ),
    ] {
        assert_eq!(sorted("지원 대상", text).as_deref(), Some(lines));
    }
    for text in [
        // Where the list ends is not said.
        "○ 관내 채무자\n○ 아래에 해당하는 경우, 지원이 제한됩니다.\n○ 재산을 숨긴 채무자\n○ 연체일수에 따라 지원이 이뤄집니다.\n○ 연체기간 90일 이상",
        // The list may be of those left out or of those let in.
        "아래 업종을 제외한 관내 기업\n- 미용 진료비 대행업\n- 유흥업",
        // Titles that say no slot of their own stand among the items.
        "지원대상\n관내 피해자\n제외대상·항목\n미용 진료비\n이미 지원받은 비용\n유의사항\n피해 사실을 확인한 후 결정함",
    ] {
        let lines = sorted("지원 대상", text).unwrap_or_default();
        for excluded in ["재산을 숨긴", "미용 진료비"] {
            let (eligible, _) = lines.split_once("제외 대상").unwrap_or((&lines, ""));
            assert!(!eligible.contains(excluded), "{lines}");
        }
    }
}

/// "제외 대상", its list, a line that breaks in, and the list again.
#[test]
fn a_list_that_goes_on_after_a_line_that_broke_in_is_not_sorted() {
    let piece = |(depth, text): (u8, &str)| Piece {
        field: "지원 대상",
        number: String::new(),
        text: text.into(),
        depth,
        note: false,
    };
    let mut pieces: Vec<Piece> = [
        (0, "관내 장애인"),
        (0, "제외 대상"),
        (2, "외국인"),
        (0, "공동생활가정, 단기거주시설"),
        (2, "주간이용시설 이용자"),
    ]
    .map(piece)
    .to_vec();
    assert_eq!(show(&pieces), None);
    pieces.truncate(3);
    assert!(show(&pieces).is_some());
}

#[test]
fn whom_a_notice_is_for_is_never_shown_as_excluded() {
    for (field, text) in [
        (
            "지원 대상",
            "구직급여 수급자, 다만 재산이 6억원을 초과하는 분은 제외함",
        ),
        (
            "지원 대상",
            "버섯재배 농가를 대상으로 추진하며 미참여 농가는 제외됩니다.",
        ),
        (
            "지원 대상",
            "기초생활수급자 중 장애인 (단, 65세 이상은 제외됨)",
        ),
        ("참여 제한", "특성화고등학교 재학생을 대상으로 사업추진"),
        (
            "지원 대상",
            "신청요건: 법적절차(보증금지급명령, 손해배상)를 이행한 자",
        ),
        (
            "지원 대상",
            "조건을 모두 충족하는 근로자(외국인 제외)\n- 18세 이상인 자\n- 3개월 이상 근무한 자",
        ),
        ("추가 자격", "대출금지급방식\n- 임대인계좌에 입금함을 원칙"),
    ] {
        let lines = sorted(field, text).unwrap_or_default();
        assert!(!lines.contains("제외 대상"), "{lines}");
    }
    // What the notice takes back is no admission.
    assert_eq!(
        sorted(
            "지원 대상",
            "관내 주민\n외국인은 제외, 다만 영주권자는 신청 가능"
        )
        .as_deref(),
        Some("지원 대상: 관내 주민\n제외 대상: 외국인은 제외, 다만 영주권자는 신청 가능")
    );
}

#[test]
fn endings_that_take_somebody_out_are_no_requirement() {
    for text in [
        "전입 후 세대주 변경은 해당되지 않음",
        "다른 사업에서 지원받은 경우 지원이 제외될 수 있습니다.",
        "세대 합가는 지원대상 아님",
    ] {
        assert_eq!(
            sorted("지원 대상", &format!("관내 주민\n{text}")),
            Some(format!("지원 대상: 관내 주민\n제외 대상: {text}"))
        );
    }
}

/// Ranks order the applicants once the text names whom a programme is for.
#[test]
fn ranks_are_a_preference_unless_they_alone_say_who_may_apply() {
    let programmes = "○ 행복주택\n- 입주대상: 무주택 세대구성원\n- 1순위: 관내 거주자\n- 2순위: 인근 거주자\n○ 매입임대\n- 입주대상: 무주택 청년\n- 1순위: 수급자\n- 2순위: 차상위계층";
    let lines = sorted("지원 대상", programmes).unwrap();
    let (_, preferred) = lines.split_once("우선 선발·가산점").unwrap();
    assert_eq!(preferred.matches("순위").count(), 4, "{lines}");
    let only = sorted("지원 대상", "1순위: 수급자\n2순위: 차상위계층").unwrap();
    assert!(only.starts_with("지원 대상\n"), "{only}");
}

#[test]
fn a_heading_that_says_all_or_any_is_kept() {
    for heading in [
        "다음 조건을 모두 만족하는 사람",
        "아래 요건 중 어느 하나에 해당하는 자",
    ] {
        let text = format!("{heading}\n- 관내에 주소를 둔 자\n- 재산 2억원 이하");
        let lines = sorted("추가 자격", &text).unwrap();
        assert!(lines.contains(heading), "{lines}");
    }
}

#[test]
fn terms_of_payment_are_not_whom_a_benefit_is_for() {
    let raw = fields(
        "corporate_official",
        "benefit",
        Some("대학에 소속된 학생, 교직원 · 연간 결제 · 세금이 추가될 수 있음"),
        None,
    );
    assert_eq!(
        show(&cut(&raw)).unwrap(),
        [
            "지원 대상: 대학에 소속된 학생, 교직원",
            "공고의 추가 조건\n· 연간 결제\n· 세금이 추가될 수 있음"
        ]
    );
}

/// Notices that say something both ways, or whose structure was lost, keep
/// the order they were written in.
#[test]
fn what_could_be_read_either_way_is_not_sorted() {
    for text in [
        // A title among the excluded that is about the applicants.
        "관내 고등학생\n○ 제외대상\n - 원격대학\n  · 공무원\n   * 선발기준\n  · 우등장학생은 성적이 20% 이내인 학생",
        // Who is not excluded, over a list of who is.
        "아래 제외대상에 해당하지 아니하는 자\n- 직장 가입자\n- 사업자",
        // Another law's exclusion is the very group this notice is for.
        "보험을 적용받지 못하는 근로자\n보험법 적용 제외자란?\n- 월 60시간 미만인 근로자",
        "24시간 보육 아동\n야간 보육료는 주간에 이용하지 않는 아동이 이용하는 경우에만 지원을 받을 수 있으며 취학아동은 지원이 불가합니다.",
        "관내 어선\n제외 선박-원양어선, 여객선 등 어선이 아닌 선박",
        "관내 기업\n다음 업종에는 융자 지원을 제외합니다.- 유흥 업종, 불건전 업종",
        // Who may, and then who may not.
        "입영하는 청년\n- 현역(兵), 보충역(공중보건의 등) *직업 군인 제외",
        "이사하는 청년\n- 아파트, 고시원, 오피스텔 가능/ 불법 건축물 제외",
        "명절격려금 : 차상위장애인연금 대상자 / 기초수급자 제외",
        "저시력 학생\n- 타 지원사업 중복지원 불가\n- 교육복지사업으로 안경지원 수혜자 등",
        "운영하려는 사업주를 대상으로 합니다.* 단 재활시설은 제외",
        // Refused by the last words, whatever stands before them.
        "입소를 원하는 노인\n유의 사항\n- 감염성 질환자는 입소가 제한됩니다.",
        "관내 근로자\n유의 사항\n- 자영업자는 연장급여가 지원되지 않음",
        "상이자\n- 하이브리드자동차는 지원대상이 아님을 유의",
        "관내 청년\n유의 사항\n- 고교·대학 재학생은 신청자격 제한",
        "신혼부부\n유의 사항\n- 이전에 축하금이나 장려금을 받은 경우 재지원 불가",
        // Out of the survey, not of the benefit.
        "유공자\n- 단, 의료급여수급권자는 생활수준조사 제외",
        // Papers to hand in exclude nobody.
        "무주택 청년\n제외대상 : 주택 소유자\n- 임대차계약서와 함께 증빙내역 제출",
        // A sentence cut in two inside its brackets.
        "장애인 (단, 독거노인은 제외됨\n- 생일축하 사업과 중복)",
    ] {
        let lines = sorted("지원 대상", text);
        assert_eq!(lines, None, "{text}");
    }
    let text = "관내 가게\n※ 가맹사업자*, 법인사업자는 제외";
    assert!(sorted("지원 대상", text).unwrap().contains("제외 대상: "));
    let text = "관내 학생\n* 단, 외국 학교에 재학한 자는 제외";
    assert!(sorted("지원 대상", text).unwrap().contains("제외 대상: "));
}

/// "모두 충족" over half of the list is another condition than the notice's.
#[test]
fn an_announced_list_is_not_divided() {
    let divided = "○ 아래 요건을 모두 충족하는 자\n - 관내 거주 청년\n - 소득이 중위소득 150% 이하일 것\n - 월 10만원 지급";
    assert_eq!(sorted("지원 대상", divided), None);
    let one = "○ 아래 요건을 모두 충족하는 자\n - 관내 거주 청년\n - 재산 2억원 이하일 것\n - 공무원은 제외";
    let lines = sorted("지원 대상", one).unwrap();
    assert!(lines.contains("제외 대상: 공무원은 제외"), "{lines}");
    assert!(!lines.contains("필수 조건"), "{lines}");
    let whole = "○ 아래 중 어느 하나에 해당하는 자\n - 관내 거주 청년\n - 한부모가족";
    assert!(sorted("지원 대상", whole).unwrap().contains("어느 하나"));
}

/// "면제한다" holds the letters of 제한, and exempts.
#[test]
fn whom_a_fee_is_waived_for_is_not_excluded() {
    let text = "다음 각 호의 어느 하나에 해당하는 경우에는 관람료의 전액을 면제한다.\n- 6세 미만의 영유아\n- 등록된 국가유공자";
    let lines = sorted("지원 대상", text).unwrap();
    assert!(!lines.contains("제외 대상"), "{lines}");
}

/// "대상에서 제외되는 자" is a title, and those under it may not apply.
#[test]
fn a_title_in_the_words_of_a_sentence_still_excludes_its_list() {
    let text = "은퇴 전문인력\n- 건강 상태가 양호한 사람\n- 접수 및 선발 대상에서 제외되는 자\n  · 범죄경력자(미수 포함)\n  · 유해업소 종사자";
    if let Some(lines) = sorted("지원 대상", text) {
        let excluded = lines.split("제외 대상\n").nth(1).unwrap_or_default();
        assert!(excluded.contains("범죄경력자"), "{lines}");
        assert!(excluded.contains("유해업소"), "{lines}");
    }
}

/// An exclusion that names its people is finished: the next, deeper line is
/// about somebody else. And a title may hold 제외 without excluding anybody.
#[test]
fn an_exclusion_reaches_only_the_list_it_announces() {
    for (text, eligible) in [
        ("성실상환자\n○ 연체 중인 자는 제외\n - 6회차 이상 성실상환한 자", "6회차 이상"),
        ("장애인을 고용한 사업체\n○ 사업주는 상시근로자 수에서 제외\n - 표준사업장으로서 50인 이상인 사업주", "표준사업장"),
        ("관내 거주* 현역병\n - 제외대상 : 간부후보생\n  * 1년 이상 주민등록을 두고 거주한 입영자", "1년 이상"),
        ("○ 위기가구 중 「긴급복지지원법」상 지원 제외자로 아래 기준 이내 가구\n - 생계유지가 어려운 가구", "생계유지"),
        ("○ 징수 제외 대상\n - 농수산물 출하 차량\n○ 감면 대상\n - 장애인", "출하 차량"),
        ("체육관 이용자\n○ 아래의 경우 할인 제외\n - 단체로 이용하는 청소년", "단체로"),
        ("농업법인\n○ 단, 기본규정 제28조 각 호의 경영체는 지원이 제한\n - 공동경영체 : 1개 읍면 이상으로 구성된 생산자 단체", "공동경영체"),
        ("등록장애인\n○ 소득 확인 불가 시\n - 건강보험료 조회", "건강보험료"),
        ("수강생\n - (배드민턴 종목은 할인 제외, 환불 시 할인 미적용)\n○ 가임기 여성 할인(10%)\n - 55세 이하 여성", "여성 할인"),
    ] {
        if let Some(lines) = sorted("지원 대상", text) {
            let excluded = lines.split("제외 대상").nth(1).unwrap_or_default();
            assert!(!excluded.contains(eligible), "{lines}");
        }
    }
    assert_eq!(sorted("참여 제한", "18세는 관내 졸업 예정자만 해당"), None);
    let list = "관내 청년\n○ 지원제외\n - 공무원\n - 사업자";
    assert!(sorted("지원 대상", list)
        .unwrap()
        .contains("제외 대상\n· 공무원"));
}

#[test]
fn groups_with_their_part_of_one_benefit_share_a_slot() {
    let text = "○ 주차 요금 면제(100%)\n - 성실 납세자\n - 모범근로자\n○ 주차 요금 감면(50%)\n - 등록된 장애인\n - 독립유공자";
    if let Some(lines) = sorted("지원 대상", text) {
        assert!(
            !lines.contains("필수 조건") && !lines.contains("추가 조건"),
            "{lines}"
        );
    }
    for parts in [
        "참전수당 : 참전유공자 본인\n의료비 : 독립유공자 및 그 배우자\n예우수당 : 65세 이상",
        "65세 이상의 노인 : 100% 할인\n관내 거주자 : 50% 할인",
        "국가유공자\n장애인\n임산부\n65세 이상(시민)",
        "출산가정 중 기준중위소득 100% 이하\n아래에 해당되는 경우, 소득수준 상관없이 지원\n - 쌍생아 출산가정, 장애인 산모",
    ] {
        if let Some(lines) = sorted("지원 대상", parts) {
            assert!(!lines.contains("필수 조건"), "{lines}");
        }
    }
}

#[test]
fn a_preference_reaches_only_the_list_it_announces() {
    for (text, eligible) in [
        ("신청자격\n○ 아래 중 하나에 해당하는 사람 중 차상위계층 우선 선발\n - 노인 : 65세 이상 성인\n - 장애인 : 등록장애인", "등록장애인"),
        ("○ 경로우대 : 70세 이상\n - 병역명문가 : 병역명문가증\n - 다자녀 : 신분증", "다자녀"),
        ("○ 교육복지우선지원 사업\n - 기초생활수급자 학생", "기초생활수급자"),
    ] {
        if let Some(lines) = sorted("지원 대상", text) {
            let first = lines.split("우선 선발·가산점").nth(1).unwrap_or_default();
            assert!(!first.contains(eligible), "{lines}");
        }
    }
    let list = "관내 청년\n○ 우선선발 대상\n - 장애인\n - 국가유공자";
    let lines = sorted("지원 대상", list).expect("a list with a title");
    assert!(lines.contains("우선 선발·가산점\n"), "{lines}");
}

/// The part of the shown lines that is under `label`.
fn part<'a>(lines: &'a str, label: &str) -> &'a str {
    let labels = [
        "지원 대상",
        "필수 조건",
        "제외 대상",
        "우선 선발·가산점",
        "공고의 추가 조건",
    ];
    let Some(from) = lines
        .match_indices(label)
        .map(|(at, _)| at)
        .find(|at| *at == 0 || lines[..*at].ends_with('\n'))
    else {
        return "";
    };
    let rest = &lines[from..];
    let end = labels
        .iter()
        .filter_map(|next| rest.find(&format!("\n{next}")))
        .min();
    &rest[..end.unwrap_or(rest.len())]
}

#[test]
fn who_may_apply_is_not_read_among_the_excluded_alone() {
    for text in [
        "○ 보성군에 주소를 둔 국가보훈대상자\n - 참전명예수당 지급대상자 제외",
        "○ 관내 어린이집 시설 현원 기준에 따른 차등 지원\n - (제외) 공공기관 운영비 지원 시설",
        "○ 15세~64세 주소지상 청양군민\n - 예방접종 금기자 제외",
        "○ 유치원에 다니는 3~5세 특수교육대상 유아\n - 지원 제외 대상\n  · 초등학교 입학연기 아동",
    ] {
        let lines = shown("지원 대상", text);
        let who = text.lines().next().unwrap().trim_start_matches("○ ");
        assert!(part(&lines, "지원 대상").contains(who), "{lines}");
        assert!(!part(&lines, "제외 대상").is_empty(), "{lines}");
    }
    let both = "중소기업기본법에 따른 중소기업으로 공공기관 및 공공시설은 제외";
    assert_eq!(sorted("지원 대상", both), None);
}

#[test]
fn groups_and_the_let_in_are_no_requirements() {
    let text = "○ 소득기준 : 기준중위소득 140% 이하\n○ 자격기준\n - 만 60세 이상인 자\n - 지체 및 뇌병변 등록 장애인\n - 상이등급 판정을 받은 자";
    let lines = shown("지원 대상", text);
    assert!(part(&lines, "지원 대상").contains("등록 장애인"), "{lines}");
    assert!(!part(&lines, "필수 조건").contains("장애인"), "{lines}");
    let text = "관내 거주하는 95세 이상 어르신\n - 사망, 전출 제외\n - 장기입원자 인정";
    if let Some(lines) = sorted("지원 대상", text) {
        assert!(!part(&lines, "필수 조건").contains("장기입원자"), "{lines}");
    }
    let text = "○ 대한민국 국적을 보유한 아동\n - 부모가 외국인이어도 아동이 한국 국적이면 요건 충족\n - 난민 인정 아동 포함";
    assert!(!shown("지원 대상", text).contains("필수 조건"));
    let text = "○ 자산형성지원사업\n - 희망저축계좌 : 소득인정액이 기준 중위소득 40% 이하인 수급가구\n - 청년내일저축계좌 : 소득인정액이 기준 중위소득 50% 이하인 차상위 가구";
    assert!(!shown("지원 대상", text).contains("필수 조건"));
    let text = "○ 보호를 받은 자로서 다음 사항 중 어느 하나에 해당하는 경우\n - 만기 보호종료된 자\n - 조기 보호종료된 자";
    assert!(!shown("지원 대상", text).contains("필수 조건"));
    let listed = "○ 취약계층 범위\n - 국민기초생활보장 수급자\n - 한부모가족\n - 특수교육대상자\n - 소득인정액이 기준중위소득 60% 이하";
    let lines = shown("지원 대상", listed);
    assert!(part(&lines, "지원 대상").contains("60% 이하"), "{lines}");
    assert!(!lines.contains("필수 조건"), "{lines}");
    let unpaid = "○ 관내 어업인\n○ 전부미지급\n - 거짓으로 직불금을 신청한 경우";
    assert_eq!(sorted("지원 대상", unpaid), None);
}

/// Lines beside one another stay together, however the list is written.
/// 39a217d7: a limit on a car is of the same measure as the limit on all that
/// a family owns, whose mark it shares.
#[test]
fn limits_of_one_measure_stay_together() {
    let text = "○ 무주택세대구성원\n○ 자산기준 : 국토교통부장관이 정함\n - 영구임대주택\n  〮 총자산 가액 : 24,100만원\n  〮 자동차 가액 : 3,708만원\n\n - 국민임대주택\n  〮 총자산 가액 : 34,500만원\n  〮 자동차 가액 : 3,708만원";
    let lines = shown("선정 기준", text);
    let kept: Vec<String> = show(&cut(&[("선정 기준", text)])).unwrap();
    assert_eq!(keeps_old(&[("선정 기준", text)], &kept), None, "{lines}");
    let assets = "· 자산기준 : 국토교통부장관이 정함\n  - 영구임대주택\n    - 총자산 가액 : 24,100만원\n    - 자동차 가액 : 3,708만원\n  - 국민임대주택\n    - 총자산 가액 : 34,500만원\n    - 자동차 가액 : 3,708만원";
    assert!(lines.contains(assets), "{lines}");
}

/// 1c402de6: the title over whom it is for says no more than the label, and
/// what it pays does not stand among them.
#[test]
fn a_title_the_label_repeats_goes_and_its_lines_stay_under_the_label() {
    let text = "ㅁ참여대상\n- 학생 : 운영대학 재학생(만 39세 이하)\n- 기업 : 업력 3년 이상 중소기업\nㅁ지원내용: 3~4개월 직무체험, 월 2,156,880원 내 지급\n*  대학 : 운영비\n* 기업 : 멘토수당, 채용인센티브";
    let lines = shown("지원 대상", text);
    let whom = part(&lines, "지원 대상");
    assert!(
        whom.contains("학생 :") && whom.contains("기업 : 업력"),
        "{lines}"
    );
    assert!(
        !whom.contains("운영비") && !whom.contains("멘토수당"),
        "{lines}"
    );
}

#[test]
fn a_list_is_not_divided_between_eligible_and_required() {
    let lists = [
        "○ 성실납세자\n○ 장애인\n○ 다둥이 행복카드 소지차량 중 2자녀이상",
        "1. 의료급여 수급권자\n2. 장애인\n3. 만 6세 이상 만 19세 미만",
        "- 면접준비비용: 서천군 거주 미취업 청년\n- 취업성공수당: 서천군에 1년 이상 거주",
        "○ 등록장애인\n○ 노인\n - 65세 이상\n○ 기초생활수급자",
    ];
    for list in lists {
        let shown = shown("지원 대상", list);
        assert!(shown.starts_with("지원 대상"), "{list}: {shown}");
        assert!(!shown.contains("필수 조건"), "{list}: {shown}");
    }
    // A named aspect, a list that asks for all, one group with a named condition.
    let apart = [
        "○ 성실납세자\n○ 장애인\n○ 소득기준 : 중위소득 100% 이하",
        "○ 무주택 청년 세대주\n○ 주택기준 : 보증금 2억원 이하\n○ 임차보증금 5% 이상을 지불한 자",
    ];
    for list in apart {
        assert!(shown("지원 대상", list).contains("필수 조건"), "{list}");
    }
}
