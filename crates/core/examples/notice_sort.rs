//! Sorts notices with the rules alone. No database, no model.
//!
//!   notice_sort letters  < labels.jsonl      one letter per piece and notice
//!   notice_sort show     < catalogue.jsonl   the lines people read
//!   notice_sort check    < catalogue.jsonl   properties over every notice
//!
//! A catalogue row is {title, source_type, program_type, conditions, raw}.
use mazimi_core::{
    notice_format::{self, Slot},
    notice_gate,
    notice_pieces::{self, Piece},
    notice_rules,
};
use serde_json::Value;
use std::{collections::BTreeMap, io::BufRead, time::Instant};

fn letters(slots: impl Iterator<Item = Slot>) -> String {
    slots.map(Slot::letter).collect()
}

fn alphanumeric(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let (mut notices, mut sorted_all, mut total, mut unsure) = (0, 0, 0, 0);
    let mut slots: BTreeMap<&str, usize> = BTreeMap::new();
    let mut gated: BTreeMap<notice_gate::Reason, usize> = BTreeMap::new();
    let mut slowest = 0.0f64;
    let mut faults = Vec::new();
    let started = Instant::now();
    for line in std::io::stdin().lock().lines() {
        let row: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let text = |key: &str| row[key].as_str().unwrap_or_default();
        if mode == "letters" {
            let pieces: Vec<Piece> = row["pieces"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| Piece {
                    field: Box::leak(p["field"].as_str().unwrap().to_owned().into_boxed_str()),
                    number: p["number"].as_str().unwrap_or_default().into(),
                    text: p["text"].as_str().unwrap().into(),
                    depth: p["depth"].as_u64().unwrap() as u8,
                    note: p["note"].as_bool().unwrap(),
                })
                .collect();
            let sure = notice_rules::sort(&pieces);
            let checked = notice_rules::sorting(&pieces).map(|s| letters(s.iter().map(|p| p.slot)));
            println!(
                "{}",
                serde_json::json!({
                    "no": row["no"],
                    "letters": checked,
                    "before_checks": letters(sure.iter().map(|p| p.slot)),
                    "unsure": sure.iter().filter(|p| !p.sure).count(),
                })
            );
            continue;
        }
        let fields = notice_pieces::fields(
            text("source_type"),
            text("program_type"),
            row["conditions"].as_str(),
            Some(&row["raw"]),
        );
        let asked = Instant::now();
        let pieces = notice_pieces::split_fields(fields.iter().copied());
        if pieces.is_empty() {
            continue;
        }
        notices += 1;
        let sorted = notice_rules::sorting(&pieces);
        let lines = sorted.as_ref().map(|s| notice_format::render(&pieces, s));
        let gate = lines
            .as_ref()
            .and_then(|lines| notice_gate::keeps_old(&fields, lines));
        slowest = slowest.max(asked.elapsed().as_secs_f64());
        if mode == "show" {
            println!(
                "== {} [{}] {}",
                text("title"),
                text("source_type"),
                text("id")
            );
            for (at, p) in notice_rules::sort(&pieces).iter().enumerate() {
                if std::env::var("PIECES").is_ok() {
                    let piece = &pieces[at];
                    let mark = if p.sure { ' ' } else { '?' };
                    println!(
                        "   {}{mark} {} {} {}",
                        p.slot.letter(),
                        piece.depth,
                        piece.field,
                        piece.text
                    );
                }
            }
            if lines.is_none() {
                let sorted: Vec<_> = notice_rules::sort(&pieces)
                    .iter()
                    .enumerate()
                    .map(|(at, p)| notice_format::Sorted {
                        n: at + 1,
                        slot: p.slot,
                    })
                    .collect();
                if let Some(at) = notice_rules::doubted(&pieces, &sorted) {
                    println!("in doubt: {:?} {}", sorted[at].slot, pieces[at].text);
                }
            }
            if let Some((reason, text)) = gate {
                println!("gate {reason:?}: {text}");
                if std::env::var("GATED").is_err() {
                    println!("(rule-based form of today)\n");
                    continue;
                }
            }
            println!(
                "{}\n",
                lines.map_or("(rule-based form of today)".into(), |l| l.join("\n"))
            );
            continue;
        }
        total += pieces.len();
        unsure += notice_rules::sort(&pieces)
            .iter()
            .filter(|p| !p.sure)
            .count();
        let Some((sorted, lines)) = sorted.zip(lines) else {
            continue;
        };
        if let Some((reason, _)) = gate {
            *gated.entry(reason).or_insert(0) += 1;
            continue;
        }
        sorted_all += 1;
        if notice_rules::sorting(&pieces).as_ref() != Some(&sorted) {
            faults.push(format!("not deterministic: {}", text("id")));
        }
        if let Err(fault) = notice_format::verify(&pieces, &sorted, &lines) {
            faults.push(format!("{fault}: {} {}", text("id"), text("title")));
        }
        // Every word of the source is in some piece, or was said before.
        let kept: String = pieces
            .iter()
            .flat_map(|p| [p.number.as_str(), p.text.as_str()])
            .collect();
        let kept = alphanumeric(&kept);
        for (_, source) in &fields {
            for line in source
                .lines()
                .filter(|l| l.chars().count() > 40 && !l.contains('&'))
            {
                let tail: String = alphanumeric(line).chars().rev().take(12).collect();
                let tail: String = tail.chars().rev().collect();
                if !kept.contains(&tail) {
                    faults.push(format!("words lost: {} …{tail}", text("id")));
                }
            }
        }
        for place in &sorted {
            *slots.entry(place.slot.letter()).or_default() += 1;
        }
    }
    if mode == "check" {
        println!("{notices} notices with conditions, {sorted_all} sorted, {total} pieces, {unsure} without evidence");
        println!("pieces per slot {slots:?}");
        println!("kept in the old form by the gate {gated:?}");
        println!(
            "{:.2} ms per notice, slowest {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.0 / f64::from(notices),
            slowest * 1000.0
        );
        println!("{} faults", faults.len());
        for fault in faults.iter().take(40) {
            println!("  {fault}");
        }
    }
}
