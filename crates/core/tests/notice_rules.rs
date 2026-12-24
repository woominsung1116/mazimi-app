//! The rules alone against the approved form of 12 public notices and against
//! 30 notices a person sorted, December 2026.
use mazimi_core::{
    notice_format::{self, Slot},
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

/// One line differs on purpose from what was approved: in the third notice the
/// sentence after "⁎" lets somebody back in, so it is a ※ remark of its own.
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
        let shown = show(&cut(&raw)).unwrap();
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

#[test]
fn a_field_of_exclusions_does_not_exclude_whom_it_admits() {
    for text in [
        "제천시에 거주하는 19세 이상 45세 이하 청년",
        "대학교 재학생 및 휴학생",
        "재학생도 참여 가능",
    ] {
        let lines = split_fields([("추가 자격", "관내 청년"), ("참여 제한", text)].into_iter());
        let lines = show(&lines).unwrap().join("\n");
        assert_eq!(
            lines,
            format!("지원 대상: 관내 청년\n공고의 추가 조건: {text}")
        );
    }
    let lines = split_fields([("추가 자격", "관내 청년"), ("참여 제한", "휴학생")].into_iter());
    assert_eq!(
        show(&lines).unwrap().join("\n"),
        "지원 대상: 관내 청년\n제외 대상: 휴학생"
    );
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
    let text = "(제외 대상)\n- 외국국적자\n- 자세한 요건은 누리집에서 확인 바랍니다\n- 전입한 사람에게 지원";
    assert_eq!(
        shown("지원 대상", &format!("관내 청년\n{text}")),
        "지원 대상: 관내 청년\n제외 대상: 외국국적자\n공고의 추가 조건\n· 자세한 요건은 누리집에서 확인 바랍니다\n· 전입한 사람에게 지원"
    );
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
