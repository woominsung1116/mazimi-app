//! The agent's special-case budget (integrated review L2): the number of
//! regexes and word lists in `src/agent` may only fall. A new list needs a
//! structural reason (a closed grammatical class, tool names) and raises
//! the budget in the same change, where review sees it.

const REGEX_BUDGET: usize = 7;
/// 183 lists, then gate steps 3 and 4 (`AUTHORITY_WORDS` replaced
/// `WEAK_MARKER_WORDS`; the role nouns are read from it):
/// - closed classes: `MARKER_TAILS` (particles, copulas, suffixes),
///   `OTHERS_ORDER_ENDINGS`, `USER_ASK_ENDINGS`, `STATUS_CHANGE_TAILS`
///   (endings), `DOCUMENT_JOINERS` (particles, conjunctions), `MORE_OF`
///   (더, 또, 다른);
/// - open words, kept until the understanding model reads them
///   (docs/mazimi-ai-agent-gate-plan.md): `JOB_PROGRAM_WORDS`,
///   `SIMILAR`, `TEXT_TO_WRITE`, `WRITE_TEXT_VERBS`, `OFFICIAL_CLOSED`,
///   `NOT_CLOSED_CHECK`, `STATUS_CHANGE_VERBS`.
///
/// +2 for the external information card (금융 콘텐츠 운영 E안,
/// `agent/external.rs`): `PRODUCT_WORDS` (deposit, savings, loan, bank and
/// rate nouns) and `SAVING_WORDS` (savings goals). They decide only whether
/// the approved 금융감독원 card goes under an answer, never routing, tools
/// or the answer; whether the answer is about one benefit is structural.
/// Open words, kept until the understanding model reads them.
const WORD_LIST_BUDGET: usize = 198;

fn sources(dir: &std::path::Path, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(std::fs::read_to_string(&path).unwrap());
        }
    }
}

#[test]
fn special_cases_stay_within_budget() {
    let mut files = Vec::new();
    sources(
        std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src/agent")),
        &mut files,
    );
    let regexes: usize = files.iter().map(|f| f.matches("Regex::new").count()).sum();
    let lists: usize = files
        .iter()
        .flat_map(|f| f.lines())
        .filter(|l| {
            let l = l.trim_start();
            l.starts_with("const ") && l.contains(": &[&str]") && l.contains('=')
        })
        .count();
    assert!(
        regexes <= REGEX_BUDGET,
        "Regex::new {regexes} > {REGEX_BUDGET}"
    );
    assert!(
        lists <= WORD_LIST_BUDGET,
        "word lists {lists} > {WORD_LIST_BUDGET}"
    );
}
