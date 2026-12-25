//! The splitter, the checks and the lines against notices a person sorted:
//! 30 public notices of every source with conditions, December 2026.
use mazimi_core::{
    notice_format::{self, Slot, Sorted},
    notice_pieces::split_fields,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Labelled {
    no: u32,
    source_type: String,
    raw_fields: Vec<(String, String)>,
    pieces: Vec<LabelledPiece>,
    expected: Vec<Sorted>,
    expected_lines: Vec<String>,
}

#[derive(Deserialize)]
struct LabelledPiece {
    depth: u8,
    number: String,
    field: String,
    note: bool,
    text: String,
}

fn labelled() -> Vec<Labelled> {
    include_str!("fixtures/notice_format_labels.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The name [`split_fields`] is given for a raw field.
fn field(key: &str) -> &'static str {
    match key {
        "지원대상" | "tgtrDtlCn" => "지원 대상",
        "선정기준" | "slctCritCn" => "선정 기준",
        "addAplyQlfcCndCn" => "추가 자격",
        "ptcpPrpTrgtCn" => "참여 제한",
        "earnEtcCn" => "소득 기준",
        "특정자격 상세내용" => "특정자격",
        "추천필요여부 상세내용" => "추천필요여부",
        "자격제한 상세내용" => "자격제한",
        "성적기준 상세내용" => "성적기준",
        "소득기준 상세내용" => "소득기준",
        "지역거주여부 상세내용" => "지역거주여부",
        "조건" => "조건",
        other => panic!("{other}"),
    }
}

fn pieces(notice: &Labelled) -> Vec<mazimi_core::notice_pieces::Piece> {
    let fields = notice.raw_fields.iter();
    split_fields(fields.map(|(key, text)| (field(key), text.as_str())))
}

#[test]
fn every_labelled_notice_is_cut_as_the_labels_number_it() {
    let mut wrong = Vec::new();
    for notice in labelled() {
        let cut: Vec<_> = pieces(&notice)
            .into_iter()
            .map(|p| (p.field.to_owned(), p.number, p.depth, p.note, p.text))
            .collect();
        let expected: Vec<_> = notice
            .pieces
            .into_iter()
            .map(|p| (p.field, p.number, p.depth, p.note, p.text))
            .collect();
        if cut != expected {
            let at = cut.iter().zip(&expected).position(|(a, b)| a != b);
            wrong.push(format!(
                "{} {}: {} / {} pieces, first difference {:?}\n  {:?}\n  {:?}",
                notice.no,
                notice.source_type,
                cut.len(),
                expected.len(),
                at,
                at.map(|at| &cut[at]),
                at.map(|at| &expected[at]),
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A person's sorting passes the checks as it is: they stop a wrong answer,
/// never a right one.
#[test]
fn the_checks_change_nothing_a_person_sorted() {
    let mut changed = Vec::new();
    for notice in labelled() {
        let pieces = pieces(&notice);
        match notice_format::check(&pieces, notice.expected.clone()) {
            Ok(sorted) => {
                for (is, want) in sorted.iter().zip(&notice.expected) {
                    if is != want {
                        let text = &pieces[is.n - 1].text;
                        changed.push(format!("{} {want:?} {text}", notice.no));
                    }
                }
            }
            Err(reason) => changed.push(format!("{} refused: {reason}", notice.no)),
        }
    }
    assert!(changed.is_empty(), "{}", changed.join("\n"));
}

/// The lines without the list marks and depths a person cannot disagree on.
#[test]
fn a_persons_sorting_reads_as_expected() {
    let labels = Slot::ALL.map(Slot::label);
    let plain = |line: &str| {
        line.trim_start()
            .trim_start_matches(['·', '-', '※', ' '])
            .to_owned()
    };
    let mut wrong = Vec::new();
    for notice in labelled() {
        let shown: Vec<String> = notice_format::render(&pieces(&notice), &notice.expected)
            .iter()
            .flat_map(|entry| {
                let single = labels.iter().find_map(|label| {
                    let text = entry.strip_prefix(label)?.strip_prefix(": ")?;
                    Some(vec![label.to_string(), text.to_owned()])
                });
                single.unwrap_or_else(|| entry.lines().map(plain).collect())
            })
            .collect();
        let expected: Vec<String> = notice.expected_lines.iter().map(|l| plain(l)).collect();
        if shown != expected {
            wrong.push(format!(
                "{}\n{}\n--- expected\n{}",
                notice.no,
                shown.join("\n"),
                expected.join("\n")
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}
