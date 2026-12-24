//! The free-text conditions of a youth-centre notice, sorted by what each
//! line says: who may apply, an income limit, an exclusion or a bonus. The
//! notice's words are never cut or rewritten; a line whose kind its own text
//! does not show stays under a neutral label.
use mazimi_core::{
    display_text::{self, OutlineItem},
    education,
    models::Program,
};
use regex::Regex;
use std::sync::LazyLock;

/// What a line says, in the order the groups are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Stated {
    Eligible,
    Income,
    Excluded,
    /// Its own text does not show the kind.
    Other,
    /// Prefers someone and requires nothing.
    Bonus,
}

impl Stated {
    fn label(self) -> &'static str {
        match self {
            Self::Eligible => "필수 조건",
            Self::Income => "소득 기준",
            Self::Excluded => "제외 대상",
            Self::Other => "공고의 추가 조건",
            Self::Bonus => "우대·가산점",
        }
    }
}

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}
// The notice's own tag of a line: "(연령 기준) …", "소득요건 : …".
re!(
    TAG,
    r"^(?:[(\[<]([^)\]>]{1,20})[)\]>]\s*:?|([^:(),]{1,20}?)\s*:)\s*"
);
re!(PARENTHESES, r"\([^()]*\)|\[[^\[\]]*\]");
// A bare heading ("신청인 요건", "소득기준") names the lines under it.
re!(HEADING, r"^(\S+ )?\S*(요건|조건|자격|기준)$");
re!(TAG_BONUS, r"우대|가점|가산점|우선");
re!(TAG_EXCLUDED, r"제외|참여 ?제한|금지|불가");
re!(TAG_INCOME, r"소득|재산|자산|매출");
re!(
    TAG_ELIGIBLE,
    r"^(지원|사업|신청|가입|교육|참여)? ?대상자?$|자격|(요|조)건$|연\s*령|나이|거주|주\s*소|학력|취업 ?(상태|여부)|혼인"
);
re!(
    TAG_OTHER,
    r"주체|주관|기관|시기|기간|일정|한도|내용|분야|산업|주택$"
);
// The line only points to another text.
re!(REFERENCE, r"(확인|참고|참조|문의|상이)( ?(필요|요망))?$");
// Opens a list of who may apply.
re!(
    LEAD_IN,
    r"(아래|다음).{0,30}(해당|충족|만족|갖춘)\S*\s*(자|사람|분|경우)"
);
re!(
    INCOME_WORD,
    r"소득|재산|자산|매출|보험료|급여|수급|차상위|중위|\d ?%|만 ?원|억"
);
// A bare bound: in the exclusion field it may be either side of the line.
re!(BOUND, r"(이상|이하|미만|이내|가입|무주택)$");
// Names an age band, or people at a school, and nothing beside them.
re!(AGES, r"(\d+)세?\s*~\s*(?:만\s*)?(\d+)세");
re!(AT_SCHOOL, r"^[^,/]*(재학생|대학생)( 및 휴학생)?$");
// Says who may apply, even in the exclusion field.
re!(
    ADMITS,
    r"^\((사업|지원|신청) ?대상\)|(신청|참여|지원) ?가능$"
);
// How the main clause ends.
re!(
    BONUS,
    r"(우대|가점|가산점|우선(순위)?)( ?(등|합산|적용|부여|선발|선정|지원|제공|있음|입주|권고))*$"
);
re!(
    EXCLUDED,
    r"((신청|참여|지원|수혜|수급|대출|가입|이용) ?(불가(능)?|제한)|제외(됩니다|됨|함|될 수 있음)?|금지)$"
);
re!(EXCLUDED_LIST, r"등은 (\S+ ){0,3}제외\S*( 수 있음)?$");
re!(
    INCOME,
    r"(소득|재산|자산|매출액).*(이하|미만|이상|충족|있음)( 등)?$"
);
re!(NOT_ONLY_INCOME, r"세|주택|거주|청년|가입");
re!(
    PERSON,
    r"(자|인|생|청년|소년|년층|영유아|계층|인력|연구원|창업가|가구|가정|부부|가족|세대|세대주|주민|시민|도민|구민|국민|기업|업체|단체|사업장|사업주|근로자|노동자|아동|장병|여성|대학|대학교|고등학교|동아리|팀|회원|사람|분|임산부|임신부|부모|본인|군인|교직원|부사관|환자)( ?\d+\S*)?( ?(대상|누구나|포함|중심))?( ?등)?$"
);
re!(
    THRESHOLD,
    r"(이상|이하|미만|이내|이내 신청|\d세|충족|해당|필수|한함|여야 ?함|필요함|일 것|있을 것|(거주|재직)( 중)?|면제|경우|경력|(신청|참여|지원|가입) ?가능)( ?등)?$"
);

fn kind(text: &str) -> Stated {
    let tag = TAG.captures(text);
    let body = tag.as_ref().map_or(text, |t| &text[t[0].len()..]);
    let name = tag
        .as_ref()
        .and_then(|t| t.get(1).or(t.get(2)))
        .map(|m| m.as_str().trim())
        .or_else(|| HEADING.is_match(text).then_some(text));
    let main = PARENTHESES.replace_all(body, "");
    let main = main.trim_end_matches(['.', '*', ' ']);
    // One clause: with more to it, its end does not speak for the rest.
    let clause = name.is_none() && !main.contains([',', '/', ';', ':', '.']);
    let tagged = |pattern: &Regex| name.is_some_and(|name| pattern.is_match(name));
    if tagged(&TAG_BONUS) || (clause && BONUS.is_match(main)) {
        Stated::Bonus
    } else if tagged(&TAG_EXCLUDED)
        || (clause && EXCLUDED.is_match(main))
        || EXCLUDED_LIST.is_match(main)
    {
        Stated::Excluded
    } else if tagged(&TAG_OTHER) || REFERENCE.is_match(main) {
        Stated::Other
    } else if tagged(&TAG_INCOME)
        || (name.is_none()
            && INCOME.is_match(main)
            && !main.contains('/')
            && !NOT_ONLY_INCOME.is_match(main))
    {
        Stated::Income
    } else if tagged(&TAG_ELIGIBLE)
        || LEAD_IN.is_match(body)
        || PERSON.is_match(main)
        || (name.is_none() && THRESHOLD.is_match(main))
    {
        Stated::Eligible
    } else {
        Stated::Other
    }
}

/// Whether a line under another takes something away: one of its clauses
/// does and no other states a condition of its own.
fn takes_away(item: &OutlineItem) -> bool {
    let main = PARENTHESES.replace_all(&item.text, "");
    // "A / B 제외", "A는 가능. B는 불가": the line says both.
    if main.contains('/') || main.trim_end_matches(['.', ' ']).contains(". ") {
        return false;
    }
    let ends = |clause: &str| {
        let clause = clause.trim_end_matches(['.', '*', ' ']);
        EXCLUDED.is_match(clause.strip_suffix(" 단").unwrap_or(clause))
    };
    let clauses: Vec<&str> = main.split(',').map(str::trim).collect();
    clauses.iter().position(|c| ends(c)).is_some_and(|at| {
        let states = |c: &&str| !ends(c) && kind(c) != Stated::Other;
        // Before it a remark may list whom it leaves out ("A, 단체 등 제외").
        !clauses[at..].iter().any(states) && (item.note || !clauses[..at].iter().any(states))
    })
}

/// Whether a line names the very people the row's own codes require.
fn restates_a_code(p: &Program, text: &str) -> bool {
    let main = PARENTHESES.replace_all(text, "");
    let ages = AGES.captures(&main).is_some_and(|band| {
        let age = |n: usize| band[n].parse::<i32>().ok();
        age(1) == p.min_age && age(2) == p.max_age
    });
    let raw = p.raw_payload.as_ref();
    let schools = raw.and_then(|raw| raw.get("schoolCd")?.as_str());
    let stage = match main.contains("고등학교") {
        true => "hs_enrolled",
        false => "univ_enrolled",
    };
    ages || (AT_SCHOOL.is_match(main.trim())
        && schools.is_some_and(|codes| {
            let mut codes = codes.split(',').map(str::trim);
            codes.any(|code| education::school_stage(code) == Some(stage))
        }))
}

/// Characters of a line that can be a title.
const TITLE: usize = 30;

/// One line of a group, with the notice's own number and depth.
struct Line {
    item: OutlineItem,
    sub: bool,
}

/// The notice's conditions by kind.
pub(crate) struct Groups(Vec<(Stated, Vec<Line>)>);

impl Groups {
    fn push(&mut self, kind: Stated, line: Line) {
        match self.0.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, lines)) => lines.push(line),
            None => self.0.push((kind, vec![line])),
        }
    }

    fn texts(&self) -> Vec<String> {
        let lines = self.0.iter().flat_map(|(_, lines)| lines);
        lines.map(|line| line.item.text.clone()).collect()
    }

    /// Whether something is left for the person to check: a bonus is not.
    pub(crate) fn requires(&self) -> bool {
        self.0.iter().any(|(kind, _)| *kind != Stated::Bonus)
    }

    /// One text per kind, its label first: "우대·가산점: …" for a single
    /// line, a list under the label for more.
    pub(crate) fn entries(&self) -> Vec<String> {
        let entry = |(kind, lines): &(Stated, Vec<Line>)| match lines.as_slice() {
            [only] if !TAG.is_match(&only.item.text) => {
                format!("{}: {}", kind.label(), only.item.text)
            }
            lines => std::iter::once(kind.label().to_owned())
                .chain(lines.iter().map(|Line { item, sub }| {
                    let mark = match (item.note, item.number.as_str()) {
                        (true, _) => "※",
                        (_, "") if *sub => "-",
                        (_, "") => "·",
                        (_, number) => number,
                    };
                    let indent = if *sub { "  " } else { "" };
                    format!("{indent}{mark} {}", item.text)
                }))
                .collect::<Vec<_>>()
                .join("\n"),
        };
        self.0.iter().map(entry).collect()
    }
}

/// A line that states nothing, or only that there is no such condition
/// ("(소득 기준) 제한없음").
fn says_nothing(text: &str) -> bool {
    let body = TAG.replace(text, "");
    let text = if body.is_empty() { text } else { &body };
    let text: String = text.chars().filter(|c| c.is_alphanumeric()).collect();
    matches!(
        text.as_str(),
        "" | "해당없음"
            | "해당사항없음"
            | "없음"
            | "제한없음"
            | "무관"
            | "소득무관"
            | "폐지"
            | "미정"
            | "기타"
            | "null"
            | "기관확인필요"
            | "홈페이지참고"
            | "첨부파일참고"
            | "자세한사항은홈페이지참고"
            | "자세한사항은첨부파일또는홈페이지참고"
    )
}

pub(crate) fn of(p: &Program) -> Groups {
    let field = |key: &str| {
        let text = p.raw_payload.as_ref()?.get(key)?.as_str()?.trim();
        // A text quoted whole is a leftover of the source's export.
        let text = text
            .strip_prefix('"')
            .and_then(|t| t.strip_suffix('"'))
            .unwrap_or(text);
        (text.len() <= 24000).then(|| display_text::outline(text))
    };
    let mut groups = Groups(Vec::new());
    // The field says what its lines are, except the one for anything else.
    for (key, named) in [
        ("addAplyQlfcCndCn", None),
        ("ptcpPrpTrgtCn", Some(Stated::Excluded)),
        ("earnEtcCn", Some(Stated::Income)),
    ] {
        // Some notices write one text in two fields.
        let shown = groups.texts();
        // The kind of the last line at each depth.
        let mut kinds: Vec<Stated> = Vec::new();
        let items = field(key).unwrap_or_default();
        for (at, item) in items.iter().enumerate() {
            if says_nothing(&item.text) || shown.contains(&item.text) {
                continue;
            }
            let own = match (kind(&item.text), named) {
                // Some notices write a preference in the exclusion field.
                (Stated::Bonus, _) => Stated::Bonus,
                (_, Some(Stated::Excluded)) if item.depth == 0 && ADMITS.is_match(&item.text) => {
                    Stated::Eligible
                }
                (_, Some(Stated::Excluded))
                    if item.depth == 0
                        && (BOUND.is_match(&item.text) || restates_a_code(p, &item.text)) =>
                {
                    Stated::Other
                }
                // The income field also holds who may apply.
                (own @ (Stated::Eligible | Stated::Excluded), Some(Stated::Income))
                    if !INCOME_WORD.is_match(&item.text) =>
                {
                    own
                }
                (_, Some(named)) => named,
                // A short title says who may apply when the line under it does.
                (Stated::Other, None) if item.depth == 0 && item.text.chars().count() <= TITLE => {
                    items
                        .get(at + 1)
                        .filter(|next| next.depth > 0 && !next.note)
                        .map(|next| kind(&next.text))
                        .filter(|next| *next == Stated::Eligible)
                        .unwrap_or(Stated::Other)
                }
                (own, None) => own,
            };
            // A line under another belongs to it, unless it takes something
            // away from, or adds something to, who may apply. The lines under
            // it then go with it.
            let depth = item.depth.min(kinds.len());
            let above = depth.checked_sub(1).map(|above| kinds[above]);
            let kind = match above {
                None => own,
                Some(Stated::Eligible) if takes_away(item) => Stated::Excluded,
                Some(Stated::Eligible) if own != Stated::Other => own,
                Some(above) => above,
            };
            if !item.note {
                kinds.truncate(depth);
                kinds.push(kind);
            }
            let sub = above == Some(kind);
            let item = item.clone();
            groups.push(kind, Line { item, sub });
        }
    }
    groups.0.sort_by_key(|(kind, _)| *kind);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::program_content;
    use serde_json::json;

    /// Read every distinct text: `STATED_EXPORT=file.json` (a JSON list of
    /// {x, p, e}) `cargo test -p api --lib stated_dump -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn stated_dump() {
        let rows: Vec<serde_json::Value> = serde_json::from_slice(
            &std::fs::read(std::env::var("STATED_EXPORT").unwrap()).unwrap(),
        )
        .unwrap();
        for row in rows {
            println!("=== {}", of(&program(row)).entries().join("\n"));
        }
    }

    /// The condition text and whether it leaves something to check.
    fn shown(raw: serde_json::Value) -> (String, bool) {
        let p = program(raw);
        let text = program_content::details(&p, None).1.unwrap_or_default();
        (text, program_content::states_conditions(&p))
    }

    fn added(text: &str) -> (String, bool) {
        shown(json!({ "addAplyQlfcCndCn": text }))
    }

    /// Production texts (2026-12-24): the label says what the line is.
    #[test]
    fn each_text_is_named_by_what_it_says() {
        for (text, label, checked) in [
            ("학습지원단의 성격상 교원양성전문대학에 가산점 적용", "우대·가산점", false),
            ("2026년 신규 신청자 우선 선정", "우대·가산점", false),
            ("인천시 거주 청년", "필수 조건", true),
            // A requirement that mentions a bonus in brackets is one.
            (
                "예비청년창업가 및 3년 이내 청년창업기업(북구 청년창업가 우대)",
                "필수 조건",
                true,
            ),
            ("본인 자산 및 부모 자산 요건 있음", "소득 기준", true),
            // More than one clause, or not a condition: no kind is claimed.
            (
                "30세 이상 성인 재직자를 우선 선발하되, 운영기관별 상황에 따라 이직을 위한 구직자 등 선발 가능",
                "공고의 추가 조건",
                true,
            ),
            (
                "가입 후 승인과 동시에 활동 시작(승인일로부터 2년)",
                "공고의 추가 조건",
                true,
            ),
            // An age limit that is extended is not an exclusion.
            (
                "군 경력자는 복무기간에 비례하여 참여 제한 연령을 연동하여 적용(최고 만 39세로 한정)",
                "공고의 추가 조건",
                true,
            ),
        ] {
            assert_eq!(added(text), (format!("{label}: {text}"), checked));
        }
        for nothing in ["제한없음", "해당 없음", "-", "(소득 기준) 제한없음"] {
            assert_eq!(added(nothing), (String::new(), false), "{nothing}");
        }
    }

    /// One text with several kinds is sorted line by line, words untouched.
    #[test]
    fn a_mixed_text_is_sorted_by_line() {
        assert_eq!(
            added(
                "○ (사업 대상) 보호아동 및 자립준비청년\n - (연령 기준) 18세 ~ 29세\n - (소득 기준) 중위소득 100% 이하"
            )
            .0,
            "필수 조건\n· (사업 대상) 보호아동 및 자립준비청년\n  - (연령 기준) 18세 ~ 29세\n\
             소득 기준\n· (소득 기준) 중위소득 100% 이하"
        );
        assert_eq!(
            added(
                "- 남성의 경우 병역을 필하였거나 면제된 자\n- 본 사업과 유사한 장학사업과의 중복지원 불가\n- 대학 졸업 후 인천의료원 간호사로 2년간 의무 근무"
            )
            .0,
            "필수 조건: 남성의 경우 병역을 필하였거나 면제된 자\n\
             제외 대상: 본 사업과 유사한 장학사업과의 중복지원 불가\n\
             공고의 추가 조건: 대학 졸업 후 인천의료원 간호사로 2년간 의무 근무"
        );
    }

    /// What takes something away is no requirement, with a comma or without,
    /// and the list under a line goes where the line goes (production rows
    /// 940b328a, ccbd62bd).
    #[test]
    fn an_exclusion_takes_its_list_along() {
        assert_eq!(
            added(
                "신청자\n□ 신용도 : 아래 요건을 모두 충족하는 자\n  - 신용평가가 일정점수 이상인 경우\n  - 아래의 신용정보가 남아있는 경우 대출 불가능\n    1) 연체, 부도, 관련인 정보\n    2) 신용회복지원등록정보\n  - 그 외, 내규로 대출을 제한하고 있는 경우에는 대출 불가능\n□ 무주택 : 세대원 전원이 무주택인 자"
            )
            .0,
            "필수 조건\n· 신청자\n  - 신용도 : 아래 요건을 모두 충족하는 자\n  - 신용평가가 일정점수 이상인 경우\n  - 무주택 : 세대원 전원이 무주택인 자\n\
             제외 대상\n· 아래의 신용정보가 남아있는 경우 대출 불가능\n  1) 연체, 부도, 관련인 정보\n  2) 신용회복지원등록정보\n· 그 외, 내규로 대출을 제한하고 있는 경우에는 대출 불가능"
        );
        assert_eq!(
            added(
                "무주택 대상자\n ※ 2년 미만 단기 임대차는 제외, 예산 소진 시 지원이 종료될 수 있음,\n ※ 다른 기관, 부서 등에서 지원을 받은 경우 지급 제외\n ※ 현역군인, 상근예비역 등 / 직업군인, 사회복무요원 제외"
            )
            .0,
            "필수 조건\n· 무주택 대상자\n  ※ 현역군인, 상근예비역 등 / 직업군인, 사회복무요원 제외\n\
             제외 대상\n※ 2년 미만 단기 임대차는 제외, 예산 소진 시 지원이 종료될 수 있음,\n※ 다른 기관, 부서 등에서 지원을 받은 경우 지급 제외"
        );
        // A line that also requires something stays.
        let both = "신청자\n - 2년 미만은 제외, 무주택자일 것\n ※ 단기 계약은 제외, 무주택자일 것";
        assert!(!added(both).0.contains("제외 대상"), "{}", added(both).0);
    }

    /// The exclusion and income fields name their lines, unless the line
    /// itself says otherwise.
    #[test]
    fn the_other_fields_follow_the_same_labels() {
        let field = |key: &str, text: &str| shown(json!({ key: text }));
        for (key, text, label, checked) in [
            ("ptcpPrpTrgtCn", "기존 사업 수혜자", "제외 대상", true),
            (
                "ptcpPrpTrgtCn",
                "동구 거주자 우선선정",
                "우대·가산점",
                false,
            ),
            ("earnEtcCn", "부부합산 1.3억 원 이하", "소득 기준", true),
            ("ptcpPrpTrgtCn", "40세 미만", "공고의 추가 조건", true),
            ("earnEtcCn", "가정위탁 보호종료아동", "필수 조건", true),
        ] {
            assert_eq!(field(key, text), (format!("{label}: {text}"), checked));
        }
        // What the row itself codes as required cannot be left out by the
        // same words; without the code the field is believed (production rows
        // c366fff0, 15f66ccb, ae89b350).
        for (code, label) in [("0049005", "공고의 추가 조건"), ("0049010", "제외 대상")]
        {
            let text = "공동캠퍼스 입주대학 재학생";
            let raw = json!({ "ptcpPrpTrgtCn": text, "schoolCd": code });
            assert_eq!(shown(raw).0, format!("{label}: {text}"));
        }
        let mut p = program(json!({ "ptcpPrpTrgtCn": "취업 이력이 없는 만 18세~34세 청년" }));
        assert!(of(&p).entries()[0].starts_with("제외 대상"));
        (p.min_age, p.max_age) = (Some(18), Some(34));
        assert!(of(&p).entries()[0].starts_with("공고의 추가 조건"));
        let twice = json!({ "addAplyQlfcCndCn": "군복무 청년", "ptcpPrpTrgtCn": "군복무 청년" });
        assert_eq!(shown(twice).0, "필수 조건: 군복무 청년");
    }

    fn program(raw: serde_json::Value) -> Program {
        serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::new_v4(), "program_type": "policy", "source_type": "youth_center",
            "title": "예시", "program_status": "active", "is_active": true,
            "created_at": chrono::Utc::now(), "updated_at": chrono::Utc::now(), "raw_payload": raw
        }))
        .unwrap()
    }
}
