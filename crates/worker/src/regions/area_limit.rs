//! Whether the local wording of a national body's notice says who may apply.
//!
//! An area word is evidence of a limit unless its place in the notice gives
//! it another job: it ranks applicants, it is one of several ways in, it names
//! the office that takes the application, or it belongs to a law or to a
//! word that only looks local. What none of these explains stays a limit to
//! check, so an unread notice is never told as nationwide.

use super::{has_local_scope_hint, has_vicinity_wording, residence_patterns};
use crate::eligibility_text::{items, names_people, Item};
use regex::{Captures, Regex};
use std::sync::LazyLock;

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("static pattern"));
    };
}

// 대출신청, 수출신용장, 출신국에서, 한일대학생, 수목원전문가: no 출신, 일대 or 원전.
// The provider 한국농어촌공사 is no 농어촌, a 주변시세 is a price.
re!(
    LOOKALIKE,
    r"[대수]출신[청용](?:[^년]|$)|출신국에|일대학|원전문|농어촌공사|주변\s*시세"
);
// The framework act that defines 농업인, also cited without quotation marks.
re!(
    LAW,
    r"['‘「｢『][^'‘’「」｢｣『』\n]{1,80}(?:[^방]법|법률)\s*['’」｣』]|농어업\s*[·･ㆍ․‧]\s*농어촌\s*및\s*식품산업\s*기본법"
);
// "「접경지역 지원 특별법」에 따른 지역": the cited law's area is the limit.
re!(AREA_OF_LAW, r"^[^\n]{0,40}(?:지역|주민|[어산농]촌)");

// "주소지에 관계없이", "거주지 무관", "지역 제한 없음".
re!(
    ANY_ADDRESS,
    r"(?:주소지?|거주지?|소재지|지역)(?:에|와|과|의)?\s*(?:(?:관계|상관|구분|구애|제한)\s*없[이음]|무관|불문)"
);
// "주소지 관할 보훈청에 … 제출", "사업장 소재지 관할 공단 지사로 청구".
re!(
    OFFICE,
    r"(?:주소지|거주지|소재지)\s*(?:를\s*)?(?:관할|인근|기준|읍|면|동|시|군|구)[^.\n]{0,60}?(?:에|에서|으로|로)\s([^.\n]{0,80}?)(?:접수|제출|신청|청구|문의|예약|방문)"
);
// Someone who does or has done something there ("1년 이상 영농하는 자가"),
// between the place and the application: no office.
re!(
    DONE_THERE,
    r"[0-9]\s*(?:년|개월|일)|이상|계속|(?:하는|하고|하며|있는|[가-힣]한|[가-힣]된)\s"
);
// Words that put someone or something in the place; 거주지 alone does not.
re!(HELD_THERE, r"거주(?:[^지]|$)|주민등록");
re!(KEPT_THERE, r"등록\s*[된한]|두고|둔\s");
// "지자체별로 사업비 지원", "지역별 중소벤처기업청": who hands it out, unless
// what differs by area is who may have it.
re!(PER_AREA, r"(?:지역|지자체|지방자치단체)\s*별로?");
re!(
    CRITERIA,
    r"기준|자격|요건|대상|조건|상이|다르|다름|다를|따라|따름|별도"
);
// What may not be drawn twice names other benefits, not areas: "농어촌
// 양육수당 … 중복 불가". Only the benefit's own name goes.
re!(DOUBLE, r"중복[^.\n]{0,12}(?:불가|방지|금지|제외|제한)");
re!(
    BENEFIT_NAME,
    r"[가-힣]+\s+[가-힣]*(?:수당|급여|보조금|지원금|장학금|바우처|연금)"
);

re!(
    RANKING,
    r"우선\s*순위|우대|가점|가산점|우선\s*(?:선발|선정)"
);
// "검진대상자 우선순위" heads a ranking, "지원대상 *우선순위는 별도확인" does not.
re!(
    RANKING_HEAD,
    r"(?:우선\s*순위|우대|가점|가산점|우선\s*(?:선발|선정))(?:\s*(?:대상자?|기준|사항))?[^가-힣]*$"
);
re!(
    BOTH,
    r"(?:기준|자격|요건|조건|대상자?)\s*(?:및|와|과|·|ㆍ|･|,|/)"
);
re!(LABEL, r"^(?:[\(\[<]([^\)\]>]{1,20})[\)\]>]|([^:]{1,30}):)");
re!(ONE_OF, r"중\s*(?:어느\s*)?(?:하나|1개|한\s*가지|한\s*개)");
re!(
    CLAUSE_END,
    r"[.;()]|으로서|로서|이며|하며|하고|이고|뿐만|\s중(?:에서)?\s"
);
// "… 우대", "관내 거주자 우선 선발", "가격 차등".
re!(
    EXTRA,
    r"(?:우대|가점|가산점|우선(?:\s*(?:선발|선정|지원|배정))?)[^가-힣]*$|(?:가격|요금)\s*차등"
);
// "단, 고용위기지역 소재 기업은 1인 이상도 가능": an exception to the rule before
// it, which holds without the area.
re!(
    RELAXED,
    r"^[^가-힣]*(?:단|다만)\s*,.*도\s*(?:지원\s*|신청\s*)?가능"
);
// "관내 거주자로 한부모 우대", "관내 거주 청년은 …": the area is a condition of
// the preference, or of everything.
re!(CONDITION, r"[가-힣](?:으?로|은|는|이|가|중)\s");
// An entry of a list that is the people of the area and nothing else.
re!(RESIDENTS, r"(?:주민|거주자)(?:\s*등)?[^가-힣]*$");
// Other words for a kind of area, read only before a notice is released.
re!(
    REMOTE,
    r"(?:^|[^가-힣])(?:의료\s*|교육\s*|문화\s*)?(?:(?:소외|취약|낙후|벽|오|격오)지|(?:소외|취약|낙후)\s*지역|도서\s*산간|도내(?:[^가-힣]|$))"
);
/// Two or three entries may also be a condition and a preference: "관내 거주
/// 청년, 장애인 우대".
const LISTED: usize = 4;

// A line of the support text that says whom the support is for.
re!(
    FOR_WHOM,
    r"거주|주소|주민|소재|대상|자격|에게|한하|한정|한해"
);
// A particle that ends a noun phrase, and one that may follow it.
re!(PHRASE_END, r"(?:과|와|에서|의|을|를|은|는|에)[^가-힣]*$");
re!(PARTICLE, r"(?:에게|에|을|를|의|은|는|이|으?로)?[^가-힣]*$");
// Who gets support besides people: "관내 농업법인", "농어촌 학교", "저소득계층".
re!(
    BODY,
    r"(?:기업|업체|사업장|법인|조합|단체|학교|대학|마을|상인|점포|어가|임가|계층|소년)$"
);
// "인근 구난업체를 활용": a firm that does the work gets nothing.
re!(OBJECT, r"[을를][^가-힣]*$");
// "주소 : 부산 해운대구 …": where an office is.
re!(ADDRESS_LINE, r"^[^가-힣]*(?:주소|위치|장소)\s*[:：]");
/// The words of "관내 저소득 한부모 가정" before the last.
const PHRASE: usize = 6;

/// Whether the area words of a notice limit who may apply. `who` are the
/// eligibility texts; of `what`, the support text, only the lines that say
/// whom the support is for are read.
pub(super) fn limits_applicants(title: &str, who: &[&str], what: &str) -> bool {
    if has_vicinity_wording(&plain(title)) {
        return true;
    }
    let who: Vec<String> = who.iter().map(|text| plain(text)).collect();
    let who: Vec<Vec<Item>> = who.iter().map(|text| items(text)).collect();
    // A preference is one only beside something it is preferred to.
    let beside = who.iter().map(Vec::len).sum::<usize>() > 1;
    if who
        .iter()
        .any(|items| names_an_area(&left_over(items, beside)))
    {
        return true;
    }
    let what: String = plain(what)
        .lines()
        .filter(|line| !ADDRESS_LINE.is_match(line))
        .filter(|line| FOR_WHOM.is_match(line) || people_of_an_area(line) || REMOTE.is_match(line))
        .flat_map(|line| [line, "\n"])
        .collect();
    names_an_area(&left_over(&items(&what), true))
}

fn names_an_area(text: &str) -> bool {
    has_local_scope_hint(text) || REMOTE.is_match(text)
}

/// Whether a line speaks of the people of an area: "관내 벼 재배 농가에 육묘
/// 지원", not "관내 가맹점에서 사용".
///
/// Firms, corporations, schools and villages count as people do.
fn people_of_an_area(line: &str) -> bool {
    let words: Vec<&str> = line.split_whitespace().collect();
    (0..words.len()).any(|at| {
        let who = PARTICLE.replace(words[at], "");
        (names_people(&who) || BODY.is_match(&who) && !OBJECT.is_match(words[at])) && {
            let from = (at.saturating_sub(PHRASE)..at)
                .rev()
                .find(|before| PHRASE_END.is_match(words[*before]))
                .map_or(at.saturating_sub(PHRASE), |end| end + 1);
            has_local_scope_hint(&words[from..=at].join(" "))
        }
    })
}

/// The text without the words that only look local and without cited laws.
fn plain(text: &str) -> String {
    let patterns = residence_patterns();
    let text = LAW.replace_all(text, |c: &Captures| {
        let law = c.get(0).expect("group 0");
        if AREA_OF_LAW.is_match(&text[law.end()..]) {
            law.as_str().to_owned()
        } else {
            " ".to_owned()
        }
    });
    let text = LOOKALIKE.replace_all(&text, " ");
    let text = patterns.contest.replace_all(&text, " ");
    patterns.neutral.replace_all(&text, " ").into_owned()
}

/// The lines whose area words may be a limit, without the parts that are not.
fn left_over(items: &[Item], beside: bool) -> String {
    let lines: Vec<String> = items
        .iter()
        .map(|item| without_other_uses(item.text, beside))
        .collect();
    let local: Vec<bool> = lines
        .iter()
        .map(|line| has_local_scope_hint(line))
        .collect();
    // Under a ranking or "one of these", an entry without an area lets people
    // from anywhere in.
    let one_way_in = |at: usize| {
        std::iter::successors(items[at].parent, |at| items[*at].parent).any(|head| {
            let text = items[head].text;
            (ranks_only(text) || ONE_OF.is_match(text))
                && (0..items.len()).any(|other| {
                    items[other].parent == Some(head) && !items[other].note && !local[other]
                })
        })
    };
    (0..items.len())
        .filter(|at| !(local[*at] && one_way_in(*at)))
        .flat_map(|at| [lines[at].as_str(), "\n"])
        .collect()
}

/// Whether a heading heads a ranking, and not the conditions as well: "선정기준
/// 및 우선순위" does both.
fn ranks_only(head: &str) -> bool {
    RANKING_HEAD.is_match(head) && !BOTH.is_match(head)
}

/// One line without the area words that rank applicants, name an office, or
/// say that the address does not matter.
fn without_other_uses(line: &str, beside: bool) -> String {
    let line = residence_patterns().household.replace_all(line, " ");
    let line = ANY_ADDRESS.replace_all(&line, " ");
    let held = HELD_THERE.is_match(&line);
    let line = if held {
        line
    } else {
        let line = if DOUBLE.is_match(&line) {
            BENEFIT_NAME.replace_all(&line, " ").into_owned()
        } else {
            line.into_owned()
        };
        OFFICE
            .replace_all(&line, |c: &Captures| {
                let office = c.get(0).expect("group 0");
                if KEPT_THERE.is_match(&line[office.start()..]) || DONE_THERE.is_match(&c[1]) {
                    office.as_str().to_owned()
                } else {
                    " ".to_owned()
                }
            })
            .into_owned()
            .into()
    };
    let line = PER_AREA.replace_all(&line, |c: &Captures| {
        let word = c.get(0).expect("group 0");
        if CRITERIA.is_match(&line[word.end()..]) {
            word.as_str().to_owned()
        } else {
            " ".to_owned()
        }
    });
    if !beside {
        return line.into_owned();
    }
    let label = LABEL
        .captures(&line)
        .and_then(|c| c.get(1).or_else(|| c.get(2)));
    if label.is_some_and(|label| RANKING.is_match(label.as_str())) {
        return String::new();
    }
    if RELAXED.is_match(&line) {
        return String::new();
    }
    CLAUSE_END
        .split(&line)
        .filter(|clause| !(EXTRA.is_match(clause) && only_ranks(clause)))
        .flat_map(|clause| [clause, " "])
        .collect()
}

/// Whether the area in a preference is one of the preferred, not a condition
/// they share.
fn only_ranks(clause: &str) -> bool {
    let entries: Vec<&str> = clause.split(',').collect();
    match entries.len() {
        1 => !CONDITION.is_match(clause),
        LISTED.. => entries
            .iter()
            .filter(|entry| names_an_area(entry))
            .all(|entry| RESIDENTS.is_match(entry)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use serde_json::json;

    fn note(kind: &str, title: &str, who: &str, what: &str) -> Option<&'static str> {
        let scope = government_scope(&json!({"소관기관유형": kind, "소관기관명": "보건복지부",
            "서비스명": title, "지원대상": who, "지원내용": what}));
        assert!(scope.regions.is_empty(), "{who} / {what}");
        scope.note
    }

    const OPEN: Option<&str> = Some(NOTE_NATIONAL_AREA_CONDITION);

    /// The wording of real notices that are open to the whole country.
    #[test]
    fn an_area_word_with_another_job_leaves_the_programme_nationwide() {
        for who in [
            // The address does not matter.
            "- 지원대상: 생후 6개월~14세 어린이\n- 지정 의료기관 및 보건소를 이용하면 주소지에 관계없이 전국 어디서나 무료로 접종 가능",
            // A ranking, by its heading, its label and its last word.
            "○ 지원대상 : 만 60세 이상 모든 노령자(저소득층 우선)\n○ 검진대상자 우선순위\n- 안과가 없는 읍･면･동 지역의 만 60세 이상 수급권자\n- 기타 보건소장이 필요하다고 인정하는 노인",
            "○ 만20세 이상인 자로서 정기소득이 없는자\n- (우선순위) 취업취약계층, 관할 지역주민으로 해당 지역 지리를 잘 아는자 등",
            "○ 만 18세 이상 국민\n○ 해당 거주지역주민, 취업취약계층, 취업지원대상자, 여성가장 및 다문화 가정 우대",
            // One of several ways in.
            "○ 고용배려기업(아래 요건 중 1개 항목 이상 해당 시 충족)\n- 최근 1년 이내 장애인 채용\n- 지방소재기업으로 3명 이상 고용증가",
            "○ (기업) 피보험자수가 5인 이상인 기업\n* 단, 청년창업기업, 지역주력산업, 고용위기지역 소재 기업, 특별고용지원업종 등은 1인 이상도 가능",
            // Offices.
            "○ 보훈대상자 자녀\n※ 장학금 신청은 학교소재지 관할 보훈관서에서 접수",
            "○ 농업경영정보를 등록한 농업경영체로써 공급신청서를 작성하여 농지소재지 읍․면․동에 공급을 신청한 자",
            "○ 과몰입 상담이 필요한 청소년 중 거주지 인근 힐링센터에 상담 및 진료 예약한 자",
            "○ 축산농가\n○ 수요 파악 후 예산액 범위 내에서 지자체별로 사업비 지원",
            // Other benefits, laws and words that only look local.
            "○ 만 12세 이하 아동\n○ (영아종일제) 보육료, 양육수당(농어촌 양육수당 포함)을 받는 아동은 정부 지원 중복 불가",
            "- 농업인 :「농어업·농어촌 및 식품산업 기본법」제3조제2호",
            "○ 농업법인 : 농어업·농어촌 및 식품산업기본법에 따라 설립된 영농조합법인",
            "대출신청일 기준 연소득이 2천만 원 이하인 자",
            "○ 한일대학생연수\n- 4년제 대학 4학기 이상 재학생",
            "수목원전문가 교육을 수료한 자",
        ] {
            assert_eq!(note("중앙행정기관", "", who, ""), None, "{who}");
        }
        for (who, what) in [
            (
                "청소년 관련업 종사자",
                "- 교육장소는 '국립중앙청소년수련원'으로 충남 천안에 위치하여 있음",
            ),
            ("소상공인", "※ 취급은행: 국민, 부산, 경남, 광주, 전북, 제주"),
            (
                "퇴직근로자",
                "- 사업장 소재지 관할 근로복지공단 지역본부 또는 지사로 대지급금 지급 청구",
            ),
            ("국가대표 선수 중 경기단체의 추천을 받은 자", "생활지원금"),
            (
                "국민 모두 가능",
                "지역주민/협력업체/일반인 등 가격차등 객실 제공",
            ),
        ] {
            assert_eq!(
                note("공공기관", "", who, what),
                Some(NOTE_NATIONAL_PUBLIC_INSTITUTION),
                "{who} / {what}"
            );
        }
    }

    /// A ministry's support text is read for a limit, not for a place: the
    /// addresses of its offices close nothing.
    #[test]
    fn a_ministrys_support_text_may_hold_the_limit() {
        let who = "○ 상담이 필요한 청소년 중 거주지 인근 센터에 상담을 예약한 자";
        for (what, expected) in [
            ("○ 센터 현황\n· 주소 : 부산 해운대구 센텀동로 41", None),
            ("인근 구난업체를 활용하여 견인", None),
            ("산사태취약지역 현장점검", None),
            ("관내에 주민등록을 두고 거주하고 있는 청소년", OPEN),
            ("관내 소재 대학에 재학 중인 학생에게 지급", OPEN),
        ] {
            assert_eq!(note("중앙행정기관", "", who, what), expected, "{what}");
        }
    }

    /// The same words where they limit who may apply, or may.
    #[test]
    fn an_area_that_limits_who_may_apply_stays_to_check() {
        for who in [
            "○ 연령 : 18세 이상 40세 미만\n○ 거주지 : 해당 시군구에 실제 거주",
            // The heading only mentions a ranking.
            "사업유형별 지원대상(순위별) *우선순위는 별도확인 필요\n1. 일반 매입임대주택\n○ 입주대상 : 해당 사업대상지역에 주민등록이 등재된 무주택세대구성원\n2. 청년\n○ 입주대상 : 무주택자 청년",
            // Every entry of the ranking or of the ways in is local.
            "○ 우선순위\n- 관내 거주 수급자\n- 관내 거주 차상위계층",
            // A note is no entry that lets others in.
            "○ 우선순위\n※ 예산 소진 시 마감\n- 관내 거주 수급자",
            "○ 다음 중 어느 하나에 해당하는 자\n- 농어촌 거주 청년\n- 도서지역 거주 청년",
            // A condition beside a preference.
            "○ 청년\n○ 관내 거주 청년, 장애인 우대",
            "○ 청년\n○ 관내 거주자로서 장애인 우대",
            "○ 청년\n○ 관내 거주자 중 다자녀 우대",
            "농촌지역 소재 우선지원대상기업",
            "관내 거주자 우선",
            // An office where the applicant must live or be registered.
            "○ 주소지 시·군에서 신청일 현재 1년 이상 거주한 자",
            "○ 거주지 관할 시군구에 6개월이상 연속등록된 자동차로 폐차를 신청한 자",
            // The limit beside words about other benefits.
            "지원 대상은 관내 원예작물 재배농가이며 제외대상(중복수혜 불가)은 다른 사업 지원 농가입니다",
            "관내 거주 청년(타 사업 중복 불가)",
            // The address does not matter for one thing, the area does.
            "○ 농촌지역에 거주하는 청년\n○ 주소지에 관계없이 온라인 신청",
            // A cited law whose area is the limit.
            "「접경지역 지원 특별법」에 따른 지역의 청년",
            "각 지자체별 지원 기준에 맞는 대학생",
            // A word about other benefits takes only itself away.
            "관내 원예농가(중복수혜 불가)",
            "관내 중소기업으로 타 사업과 중복지원 불가",
            "농어촌 소재 기업(타 사업 중복지원 제외)",
            // The area is a condition of what follows it.
            "○ 청년\n○ 관내 거주 청년은 재학생도 신청 가능",
            "○ 농업인\n○ 농촌지역 거주자는 귀농인도 지원 가능",
            "○ 청년\n○ 관내 거주자로 한부모, 장애인, 다자녀, 수급자 우대",
            "○ 청년\n○ 관내 거주 청년, 한부모, 장애인, 다자녀 우대\n○ 신청은 온라인",
            // Work or business at the address, not an office.
            "○ 농업인\n○ 주소지 시군에 1년 이상 계속 영농하는 자가 신청",
            "○ 소재지 관할 시군에서 1년 이상 영업한 업체가 신청",
            // One heading for the conditions and the ranking.
            "○ 신청자격\n○ 선정기준 및 우선순위\n- 관내 1년 이상 거주자\n- 소득이 낮은 자",
            // Other words for an area beside one that is explained.
            "○ 소외지역 독거노인 등 취약계층\n○ 주소지에 관계없이 신청",
            "지방대출신청년",
        ] {
            assert_eq!(note("중앙행정기관", "", who, ""), OPEN, "{who}");
        }
        for what in [
            "농어촌 청소년에게 장학금 지급",
            "○ 관내 저소득 한부모가족 명절 위문금 지급",
            "○ 관내 벼 재배 농가에 육묘장 지원",
            "○ 신청자격 : 관내 벼 재배 고령농업인",
            "○ 인구감소지역 거주자 30% 추가",
            "관내 농업법인, 영농회, 작목반에 드론 구입비 지원",
            "관내 중소기업에 인건비 지원",
            "농어촌 학교에 도서 지원",
            "비수도권 기업 보증료 감면",
            "관내 취약계층 유소년, 청소년의 스포츠 참여 확대",
            "관내 저소득계층 건강보험료 지원",
        ] {
            assert_eq!(note("공공기관", "", "저소득층", what), OPEN, "{what}");
        }
        assert_eq!(note("공공기관", "농어촌 장학금", "대학생", "장학금"), OPEN);
    }
}
