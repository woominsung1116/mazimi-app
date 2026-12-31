//! Sorts the pieces of a notice into the slots of [`crate::notice_format`]
//! without a model, by the evidence the notice itself gives, strongest first:
//! the heading over a piece, the piece's own name and how its sentence ends,
//! the piece it is under, and the source field it is from. A piece without
//! evidence keeps to the field's own slot or claims nothing
//! ([`Slot::Other`]); it is never guessed into a requirement or an exclusion.
use crate::{
    notice_format::{
        self, above, headings, main_clause, names_excluded, unbracketed, words, Slot, Sorted,
    },
    notice_pieces::Piece,
};
use regex::Regex;
use std::sync::LazyLock;

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}
re!(EXCEPTION, r"^\(?(단|다만),");
// The name a piece gives itself: "(소득기준) …", "주택기준 : …".
re!(
    NAMED,
    r"^(?:[(\[<]([^()\[\]<>]{1,24})[)\]>]\s*:?|([^:(),.]{1,24}?)(?:\([^()]*\))?\s*:)\s*"
);
re!(LEAD_IN, r"(다음|아래)과? ?(와 )?같(습니다|음|다)$");
re!(LIST_OF, r"(다음|아래)");
re!(ALL_OF, r"모두|각 ?호의? 요건");
// What a name or heading says.
re!(
    NAME_EXCLUDED,
    r"제외|불가|금지|(참여|지원|신청|자격) ?제한|제한 ?(사유|대상)|배제|결격"
);
re!(NAME_PREFERRED, r"우선|우대|가점|가산");
re!(
    NAME_OTHER,
    r"(내용|금액|한도|기간|시기|일정|방법|절차|서류|심사|평가|규모|횟수|내역|유의|주의|문의|비고)(사항|처|기준|결과)?$|^지급 ?(기준|액)"
);
re!(
    NAME_REQUIRED,
    r"소득|재산|자산|성적|학점|연령|나이|거주|주소|학력|취업|응시|무주택|세대주|신용|기준$"
);
re!(NAME_CONDITION, r"(요건|조건)$");
re!(NAME_TARGET, r"대상자?$|자격$|자격 ?요건$");
// How a statement ends.
re!(
    EXCLUDED,
    r"(?x)(불가(능)?(합니다|함)?|(신청|참여|지원|수혜|수급|지급|대출|가입|이용|선정)(은|이|을|를)?\ ?(제한(됩니다|됨|함)?|하지\ ?(않습니다|않음|아니함))|대상에?서?\ ?제외|제외(됩니다|됨|함|한다|합니다)?|제외\ ?대상자?(임|입니다|이다)?|제외될\ 수\ 있(음|습니다|다)|(지원|신청|참여)?\ ?대상(이|은)?\ ?아(님|닙니다|니다)|(지원|신청|참여)\ ?대상에\ 해당하지\ ?않(음|습니다|는다)|해당(되|하)지\ ?않(음|습니다|는다)|수\ ?없(음|습니다|다)|제외(하여|해)야\ ?(함|한다|합니다)|금지)$"
);
re!(
    EXCLUDED_NAME,
    r"(신청|참여|지원|이용|선정) ?(제외|불가|제한) ?(대상자?|사유)( 및 .{0,12})?(입니다|임|이다)?$"
);
re!(
    PREFERRED,
    r"(우대|가점|가산점|우선(순위)?)( ?(등|합산|적용|부여|선발|선정|지원|제공|배정|있음|입주|권고))*(합니다|함)?$"
);
re!(
    ADMITTED,
    r"((신청|참여|지원|가입|이용|대출)(이|은)? ?가능|포함)(합니다|함)?$"
);
// Two ends of an age: whom a notice is for, hardly whom it leaves out.
re!(
    AGES,
    r"\d+ ?세? ?(이상|부터|[~∼-]).{0,12}\d+ ?세 ?(이하|미만|까지)?"
);
re!(RANK, r"^\(?[1-9] ?순위");
re!(
    OTHER,
    r"(?x)((확인|참고|참조|문의|상이)(\ ?(필요|요망))?|별도\ ?공지|(선정|선발|결정|공급|지급|심사|평가|산정|운영|진행)(합니다|함|한다|예정)|결정|지정|기준을\ ?정합니다|심사|평가|지급|상향|감면|제공|규정|지침에\ 따름)$"
);
re!(
    DEFINES,
    r"^[「“‘\x22'][^」”’\x22']+[」”’\x22'] ?(이란|란) |^\S+( \S+){0,3} = "
);
re!(
    SERVES,
    r"대상으로 ?(하는 )?(사업 ?)?(추진|진행|운영|실시|시행|지원|제공|모집|선정|함|합니다|한다)|(대상으로|학생을|청년을|사람을|자를|가구를|기업을|창업자를|인을|명을).{0,12}(합니다|지원|제공)|(에게|가정에|가구에) .{0,24}(지급|지원|제공)(합니다|함)?$"
);
re!(
    REQUIRED,
    r"(이상|이하|미만|이내|초과|충족|만족|필수|필요(함)?|한함|한정|여야 ?함|야 ?함|일 것|있을 것|할 것|거주|재직|재학|무주택|미소유|미가입|여부|실시|확보|인정|단축|[~∼-] ?\d+ ?세)( ?(중|등))?$"
);
re!(
    PERSON,
    r"(자|인|생|청년|소년|년층|영유아|계층|소득층|인력|연구원|창업가|가구|가정|부부|가족|세대|세대주|민|기업|업체|단체|사업장|사업주|근로자|노동자|아동|장병|여성|대학|대학교|학교|동아리|팀|회원|사람|분|산모|임산부|임신부|부모|본인|군인|교직원|부사관|환자|유공자|유족|권리자|학생|농가|구성원|수급권자|예술인|어르신|노인|시설)( ?\d+\S*)?( ?(대상|누구나|포함|중심|전체|전원))?( ?등)?[”’\x22'」]*$"
);
// "…인 사람으로서," goes on in the pieces under it.
re!(GOES_ON, r"(사람|자|인|원|생|가구|세대)(으)?로(서)?,?$");
re!(CASE, r"(다음|아래).*해당하는 (경우|자|사람)$");
re!(CLAUSE, r"(은|는|한|된|인|둔|할) (자|사람)$");
// Says whom it lets in, whatever it stands under.
// "제외대상자 …": the line opens with the name of the excluded.
re!(
    OPENS_EXCLUDED,
    r"^(지원|신청|참여|선정)? ?(제외|불가) ?대상자?([^가-힣]|$)"
);
// A whole sentence, as against the name of a case or of a person.
re!(STATES, r"(니다|한다|된다|함|됨|있음|가능|지원|지급|바람)$");
re!(
    DENIES,
    r"제외|불가|제한|금지|않|아니|없|못|취소|중단|환수|불인정"
);
re!(
    LIMITS,
    r"(에|만) ?(한함|한정|한해)(함|합니다)?$|만 ?해당(함|합니다)?$"
);
// A line that points at the lines after it.
re!(
    POINTS,
    r"아래(의|에|와| )|다음(의|에|과| )|(^| )각 ?(호|목)|(^| )하기(의| )"
);
re!(
    NOT_POINTING,
    r"다음 ?(연도|해|년|달|날|학기|월|주)|(조|항)(의\d+)? ?각 ?(호|목)"
);
re!(
    EXCLUDED_LABEL,
    r"(?x)^(?:(지원|신청|참여|참가|이용|선정|선발|가입|대출|보증|사업|자격|수혜|수급|입주|대상|융자|지급|모집|중복|이중|서비스|기타|제공|보상)\s?)*
      (제외|불가|제한|결격|배제)\s?(대상자?|자격?|사유|기준|요건|조건|업종|항목|기업|업체|가구|경우|사항|범위|시설|주택|사업|및|또는|불가|제외|제한|등|[·,/ㆍ∙]|\s)*$
      | 대상에서\ (제외|배제)되는\ (자|분|사람|경우|대상자?|기업|업체|가구|농가)$"
);
// "아래 업종을 제외한 기업": the list may be of either.
re!(
    ALL_BUT,
    r"제외(한|하고|된) |(이외|외)(의|에) |해당(하|되)지 ?(아니|않)"
);
// "제외 선박 - …": the first word says it, whatever the sentence ends with.
re!(STARTS_OUT, r"^\W*(지원|신청|참여|선정)? ?(제외|불가)[ -]");
re!(
    ENDS_WITHIN,
    r"제외((합니다|됩니다|함|됨|한다|된다)[.\s]|\.)|제한(됩니다|됨|된다)$|자격 ?제한$|(지원|지급)(되|하)지 ?않|대상(이|은)? ?아(님|닙니다)"
);
re!(BOTH_WAYS, r"(가능|수 ?있)[가-힣]{0,4}(,|며|나|지만|되) ?");
// "적용 제외자란?" explains a word of the notice.
re!(ASKS, r"(이란|란|나요|인가요|까)\?");
// Next to an exclusion, those who had it already are more of the excluded.
re!(HELPED, r"수혜자?( 등)?$");
re!(
    RECKONED,
    r"(조사|산정|합산|심사|산출|계산|적용|기간|[가-힣]자 수)(에서|은|는|시)? ?제외"
);
// "아래의 경우 할인 제외" speaks of what is paid, not of who may apply.
re!(
    CHARGED,
    r"(할인|감면|면제|징수|부과|요금|이용료|수수료)(에서|은|는|시)? ?(대상)?(에서)? ?(제외|불가)"
);
// What a condition is about, where a name says it.
re!(
    ASPECT,
    r"대상|조건|자격|요건|기준|소득|재산|연령|나이|거주|주소|기간|학력|취업"
);
// Titles over groups that each get their part of one benefit.
// "취업성공수당" is a part of the benefit, "취업 여부" an aspect.
re!(
    ENDS_ASPECT,
    r"(대상|조건|자격|요건|기준|소득|재산|연령|나이|거주|거주지|주소|주소지|기간|기한|학력|취업|성적|수준|상태|여부|사항|형태)\s*$"
);
re!(WAIVES, r"(면제|감면|할인|경감)$");
// "(신규지원 시 예외대상)": outside the rule, but on which side?
re!(EXEMPTED, r"예외 ?대상");
// "면허 종류(필수)" is the title of a list, wherever its depth put it.
re!(MARKED, r"^[^:]{2,16}\((필수|선택)\)$");
// "만 65세 이상" beside other groups is one of the groups.
re!(BARE_AGE, r"^만? ?\d+ ?세 ?(이상|이하|미만)$");
// It opens a list, and none follows it.
re!(
    ANY_OF,
    r"^(다음 ?)?(각 ?호 ?)?(중 ?)?어느 하나에 해당(하는|되는) (자|사람|경우)$"
);
re!(
    WHATEVER,
    r"(상관|관계) ?없이 .{0,16}(지원|가능)(합니다|함)?$"
);
re!(
    PREFERRED_LABEL,
    r"^[^%]{0,16}(우선 ?(순위|선발|선정|지원|공급|배정|입주|신청|대상)|우대 ?(사항|조건|대상|요건)|우대|가산점|가점)( ?(대상자?|기준|요건|조건|사항|순위|고려대상|선정기준|지원기준|부여|별 선정비율))*$"
);
re!(
    LET_IN,
    r"(인정|포함|((신청|참여|지원|가입|이용|선정) ?)?가능)(함|됨|합니다|됩니다)?$"
);
re!(ALSO, r"(도|라도|예외적?으로|예외)( .{0,14})?$");
// "부모가 외국인이어도 아동이 한국 국적이면 요건 충족"
re!(EVEN_IF, r"(어|여|아|더라|이라)도 .*(충족|인정|포함|가능)$");
re!(ONLY, r"만 |한하여|한해|하여야|되어야|있어야|반드시|모두");
re!(BOTH_SIDES, r"(으로서?|로서|이며|이고|이되),? ");
// "문제발생 등으로", and "…지급받는 자로서 …인 자는 제외", which is one person.
re!(NO_GROUP, r"(등|[는은인한된] 자)$");
// What happens to those who break the rules.
re!(
    UNPAID,
    r"(미지급|부지급|(지급|지원|수급) ?(정지|중지|중단)|환수)( ?(조치|대상))?(함|됨|한다|합니다|됩니다)?$"
);
re!(
    UNPAID_CASE,
    r"^\S{0,4} ?(미지급|부지급|(지급|지원|수급) ?(정지|중지|중단)|환수)"
);
re!(REFUSES, r"(제외|불가|제한|금지|배제)$");
re!(HANDED_IN, r"(제출|첨부|지참)(함|하여야 함|해야 함)?$");
re!(BARE_RANK, r"^[(\[<]?[1-9] ?순위[)\]>]?\s*:?$");
// Where a reader is sent, whatever it stands under.
re!(REFERS, r"(확인|참고|참조|문의) ?(하|해|바|요|필|부|$|\.)");
// Said of the excluded this would be odd; said of applicants it is usual.
re!(
    MEETS,
    r"(이하|이내|충족|만족|갖춘|가능|거주하는|인정하는)( ?(자|사람|가구|기업|청년))?$"
);
re!(STARTS_LIST, r"^(다음|아래)");
re!(GLOSSED, r"[가-힣]\*");
re!(
    INCOME,
    r"소득|재산|자산|매출|보험료|중위|분위|구간|만 ?원|억"
);
re!(
    NOT_INCOME_ONLY,
    r"세|주택|거주|청년|가입|자$|사람$|가구$|가정$"
);
// A name that lists people and so may be read either way in a field of
// exclusions: the source often repeats there who may apply.
re!(AT_SCHOOL, r"^[^,/]*(재학생|대학생)( 및 휴학생)?$");
re!(
    AMOUNT,
    r"^(최대|최초|1인당|월|연|총)? ?.{0,14}(회|원|%|개월|일)(만|까지)? ?(지급|지원|한도)$"
);

/// A sorted piece and whether the notice's own words decided its slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub slot: Slot,
    pub sure: bool,
}

fn name_of(text: &str) -> (Option<&str>, &str) {
    match NAMED.captures(text) {
        Some(found) if found[0].len() < text.len() => {
            let name = found.get(1).or(found.get(2)).map(|m| m.as_str().trim());
            (name, &text[found[0].len()..])
        }
        _ => (None, text),
    }
}

/// Whether two lines give the same measure of two things: the last word of
/// what they are called is one.
fn same_measure(one: &str, other: &str) -> bool {
    let measure = |text: &str| {
        let (thing, measure) = name_of(text).0?.rsplit_once(' ')?;
        (!thing.is_empty()).then(|| measure.to_owned())
    };
    measure(one).is_some_and(|of| measure(other) == Some(of))
}

/// Whether a line takes somebody out and leaves it to the lines after it to
/// say whom.
fn opens_exclusions(text: &str) -> bool {
    let bare = unbracketed(text);
    if EXCLUDED_LABEL.is_match(&bare) {
        return true;
    }
    // "다음의 경우 제외: 외국인, …" names them itself.
    let points = POINTS
        .find(&bare)
        .filter(|_| !NOT_POINTING.is_match(&bare))
        .is_some_and(|found| !bare[found.end()..].contains(": "));
    points && !ALL_BUT.is_match(&bare) && (names_excluded(&bare) || EXCLUDED.is_match(&bare))
}

/// Whether a line leaves the rest to the lines after it. "제28조 각 호" is a
/// place in a law.
fn points_on(bare: &str) -> bool {
    POINTS.is_match(&NOT_POINTING.replace_all(bare, ""))
}

/// Whether a title or line is about who comes first and leaves it to the
/// lines under it to say whom. "우대금리" and "교육복지우선지원 사업" hold the word
/// only, and "소득 100% 이하에 우선 공급" has said whom itself.
fn puts_first(text: &str) -> bool {
    let bare = unbracketed(text);
    let said = LEAD_IN.replace(bare.trim_end_matches(['.', ':', ' ']), "");
    let said = said.trim().trim_end_matches(['은', '는']);
    RANK.is_match(text) || PREFERRED_LABEL.is_match(said)
}

/// Whether what a line says of its own people holds for the lines under it:
/// only if it opens a list, or is itself in one.
fn hands_down(
    pieces: &[Piece],
    over: &[Vec<usize>],
    at: usize,
    slot: Slot,
    from_above: bool,
) -> bool {
    let titled = |opens: fn(&str) -> bool| over[at].iter().any(|up| opens(&pieces[*up].text));
    let text = &pieces[at].text;
    match slot {
        Slot::Excluded => {
            from_above
                || field_slot(pieces[at].field) == Some(Slot::Excluded)
                || titled(leaves_out)
                || announces_excluded(text)
        }
        Slot::Preferred => {
            from_above
                || titled(puts_first)
                || puts_first(text)
                || name_of(text).0.is_some_and(puts_first)
        }
        _ => false,
    }
}

/// Whether a title takes applicants out of this benefit. "소득 확인 불가 시",
/// "징수 제외 대상" and "다른 법의 지원 제외자로 …인 가구" hold the word only.
fn leaves_out(text: &str) -> bool {
    let bare = unbracketed(text);
    let said = LEAD_IN.replace(bare.trim_end_matches(['.', ':', ' ']), "");
    let said = said.trim().trim_end_matches(['은', '는']);
    if RECKONED.is_match(said) || CHARGED.is_match(said) {
        return false;
    }
    EXCLUDED_LABEL.is_match(said)
        || EXCLUDED_NAME.is_match(said)
        || (points_on(&bare) && (EXCLUDED.is_match(said) || REFUSES.is_match(said)))
}

/// Whether an excluding line leaves it to the lines under it to say whom. One
/// that names them itself is finished, and what follows is another matter.
fn announces_excluded(text: &str) -> bool {
    leaves_out(text) || name_of(text).0.is_some_and(leaves_out)
}

fn lists_all_but(text: &str) -> bool {
    let bare = unbracketed(text);
    ALL_BUT.is_match(&bare) && points_on(&bare)
}

/// Whether a bracket stays open or closes one that was never opened. The mark
/// of a list, "2)", is none.
fn cut_inside_brackets(text: &str) -> bool {
    let mut open = 0usize;
    let mut word = 0usize;
    for c in text.chars() {
        match c {
            '(' => open += 1,
            ')' if open > 0 => open -= 1,
            ')' if word > 3 => return true,
            _ => {}
        }
        word = if c.is_alphanumeric() { word + 1 } else { 0 };
    }
    open > 0
}

/// "현역, 보충역 *직업군인 제외", "아파트 가능/ 무허가 건물 제외": what stands
/// before the exclusion is not excluded.
fn says_first_who(text: &str) -> bool {
    let text = text.replace(".*", " *");
    let mut parts = text
        .split('/')
        .flat_map(|part| part.split(" *"))
        .flat_map(|part| part.split(':'))
        .filter(|part| part.chars().filter(|c| c.is_alphanumeric()).count() > 1);
    parts.next().is_some_and(|first| !DENIES.is_match(first)) && parts.next().is_some()
}

/// What a heading says about the pieces under it.
fn heading_slot(text: &str) -> Option<Slot> {
    if opens_exclusions(text) {
        return Some(Slot::Excluded);
    }
    let text = unbracketed(text);
    let text = LEAD_IN.replace(text.trim_end_matches(['.', ':', ' ']), "");
    let text = text
        .trim()
        .trim_end_matches(['은', '는'])
        .trim_matches(['(', ')', '<', '>', '[', ']', ' ']);
    named_slot(text)
}

fn named_slot(name: &str) -> Option<Slot> {
    if NAME_EXCLUDED.is_match(name) && !name.contains("제한 없") && !name.contains("제한없") {
        Some(Slot::Excluded)
    } else if NAME_PREFERRED.is_match(name) || RANK.is_match(name) {
        Some(Slot::Preferred)
    } else if NAME_CONDITION.is_match(name) {
        Some(Slot::Required)
    } else if NAME_TARGET.is_match(name) {
        Some(Slot::Target)
    } else if NAME_OTHER.is_match(name) {
        Some(Slot::Other)
    } else if NAME_REQUIRED.is_match(name) {
        Some(Slot::Required)
    } else {
        None
    }
}

fn names_target(text: &str) -> bool {
    name_of(text).0.and_then(named_slot) == Some(Slot::Target)
}

/// What a piece says about itself.
fn own_slot(text: &str) -> Option<Slot> {
    let (name, body) = name_of(text);
    // "… 연구자 · 연간 결제": terms strung together, whom it is for first.
    let body = body.split_once(" · ").map_or(body, |(first, _)| first);
    let mut main = main_clause(body);
    if main.is_empty() {
        // "(타 수당 대상자의 경우, 지원 불가)"
        main = main_clause(notice_format::title(body));
    }
    let by_name = name.map(words).as_deref().and_then(named_slot);
    if by_name.is_some_and(|slot| slot != Slot::Target) && !RANK.is_match(text) {
        return by_name;
    }
    if RANK.is_match(text) {
        return None;
    }
    if EXCLUDED.is_match(&main) || EXCLUDED_NAME.is_match(&main) || OPENS_EXCLUDED.is_match(text) {
        Some(Slot::Excluded)
    } else if PREFERRED.is_match(&main) {
        Some(Slot::Preferred)
    } else if SERVES.is_match(&main) {
        Some(Slot::Target)
    } else if OTHER.is_match(&main) || DEFINES.is_match(body) || AMOUNT.is_match(&main) {
        Some(Slot::Other)
    } else if INCOME.is_match(&main) && REQUIRED.is_match(&main) && !NOT_INCOME_ONLY.is_match(&main)
    {
        Some(Slot::Required)
    } else if PERSON.is_match(&main) || GOES_ON.is_match(&main) || CASE.is_match(&main) {
        Some(Slot::Target)
    } else if REQUIRED.is_match(&main) {
        Some(Slot::Required)
    } else if ADMITTED.is_match(&main) {
        Some(Slot::Target)
    } else {
        by_name
    }
}

/// "희귀난치성질환자 : 월 20시간 이내", "국가유공자와 그 가족".
fn names_people(text: &str) -> bool {
    let (name, body) = name_of(text);
    PERSON.is_match(&main_clause(name.unwrap_or(body)))
}

/// Whether a line is one group of people, by itself or as one part of a benefit
/// with its people. "연령기준 : …인 자" is one side of everybody.
fn names_a_group(text: &str) -> bool {
    let (name, body) = name_of(text);
    match name {
        Some(name) if is_aspect(name) => false,
        Some(_) => names_people(text) || PERSON.is_match(&main_clause(body)),
        None => names_people(text),
    }
}

/// "소득기준", "주 소 지", but not "저소득층", which is a group.
fn is_aspect(name: &str) -> bool {
    ASPECT.is_match(&name.replace(' ', "")) && !PERSON.is_match(name)
}

/// The slot the source gives a whole field, if any.
fn field_slot(field: &str) -> Option<Slot> {
    Some(match field {
        "지원 대상" | "특정자격" => Slot::Target,
        "참여 제한" | "자격제한" => Slot::Excluded,
        "소득 기준" | "추천필요여부" | "성적기준" | "소득기준" | "지역거주여부" => {
            Slot::Required
        }
        _ => return None,
    })
}

/// Whether a piece only names or introduces what follows it.
fn is_heading(pieces: &[Piece], at: usize) -> bool {
    let piece = &pieces[at];
    let Some(next) = pieces.get(at + 1).filter(|next| next.field == piece.field) else {
        return false;
    };
    let text = piece.text.trim();
    let deeper = next.depth > piece.depth;
    if BARE_RANK.is_match(text) || (opens_exclusions(text) && name_of(text).0.is_none()) {
        return true;
    }
    let (_, body) = name_of(text);
    if LEAD_IN.is_match(text.trim_end_matches(['.', ' ']))
        || text.ends_with(':')
        // "1회차 : 다음 각 호 요건 모두 충족"
        || (deeper && STARTS_LIST.is_match(body) && ALL_OF.is_match(body))
    {
        return true;
    }
    let inside = notice_format::title(text);
    if inside != text {
        // "(타 수당 대상자의 경우, 지원 불가)" is a statement in brackets.
        let states = inside.chars().count() > 12
            && EXCLUDED.is_match(&main_clause(inside))
            && !EXCLUDED_NAME.is_match(&main_clause(inside));
        return !next.note && !states;
    }
    if next.note || text.chars().count() > 30 || body != text {
        return false;
    }
    let main = main_clause(text);
    if notice_format::says_no_more_than_a_label(text) || EXCLUDED_NAME.is_match(&main) {
        return true;
    }
    let names = named_slot(&main).is_some() && NAME_NOUN.is_match(&main);
    let brief = text.chars().count() <= 12 && !PERSON.is_match(&main);
    deeper && (names || brief || own_slot(text).is_none())
}
re!(
    NAME_NOUN,
    r"(대상자?|자격|요건|조건|기준|사유|내용|방법|절차|한도|서류|우선순위|순위)$"
);

/// The pieces of the list `at` is in, itself among them.
fn beside(pieces: &[Piece], over: &[Vec<usize>], at: usize) -> Vec<usize> {
    let up = above(pieces, at);
    (0..pieces.len())
        .filter(|k| {
            pieces[*k].field == pieces[at].field
                && pieces[*k].depth == pieces[at].depth
                && over[*k] == over[at]
                && above(pieces, *k) == up
        })
        .collect()
}

/// "장기입원자 인정", "휴학생도 신청 가능": who is let in as well.
fn lets_in_also(main: &str) -> bool {
    let still = EVEN_IF.is_match(main) && !ONLY.is_match(main);
    still
        || LET_IN.find(main).is_some_and(|found| {
            let who = main[..found.start()].trim_end();
            !ONLY.is_match(main)
                && (ALSO.is_match(who) || PERSON.is_match(who.trim_end_matches(['은', '는'])))
        })
}

/// "…중소기업으로 공공기관은 제외": who may apply, and who not, in one sentence.
fn says_both(text: &str) -> bool {
    BOTH_SIDES.find_iter(text).any(|found| {
        let (first, rest) = (&text[..found.start()], &text[found.end()..]);
        PERSON.is_match(first)
            && !NO_GROUP.is_match(first)
            && !DENIES.is_match(first)
            && rest.contains(['은', '는'])
            && EXCLUDED.is_match(&main_clause(rest))
    })
}

fn over_a_list(pieces: &[Piece], at: usize) -> bool {
    pieces.get(at + 1).is_some_and(|next| {
        next.field == pieces[at].field && next.depth > pieces[at].depth && !next.note
    })
}

/// The rank whose list `at` is in, or the rank it is.
fn rank_of(pieces: &[Piece], over: &[Vec<usize>], at: usize) -> Option<usize> {
    let is_rank = |at: &usize| RANK.is_match(&pieces[*at].text);
    std::iter::successors(Some(at), |at| above(pieces, *at))
        .find(is_rank)
        .or_else(|| over[at].iter().copied().rev().find(is_rank))
}

/// The slot of a list of ranks. Ranks order the applicants where the
/// conditions, not only the title, name whom the notice or the programme is
/// for; else they are who may apply.
fn rank_slot(pieces: &[Piece], over: &[Vec<usize>], placed: &[Placed], at: usize) -> Option<Slot> {
    let rank = rank_of(pieces, over, at)?;
    let named = (0..pieces.len())
        .filter(|k| rank_of(pieces, over, *k).is_none())
        .any(|k| {
            let text = &pieces[k].text;
            match placed[k].slot {
                Slot::Heading => {
                    let (name, body) = name_of(text);
                    name.is_some() && k < rank && PERSON.is_match(&main_clause(body))
                }
                slot if k < rank => slot == Slot::Target,
                _ => names_target(text),
            }
        });
    Some(if named { Slot::Preferred } else { Slot::Target })
}

/// The slot of every piece.
pub fn sort(pieces: &[Piece]) -> Vec<Placed> {
    let mut whom = vec![false; pieces.len()];
    loop {
        let placed = sort_knowing(pieces, &whom);
        let only_left_out = left_out_alone(pieces, &placed);
        if only_left_out.is_empty() {
            return placed;
        }
        for at in only_left_out {
            whom[at] = true;
        }
    }
}

/// The titles that say whom the notice is for and have only exclusions or
/// preferences under them: "관내 국가보훈대상자", then "수당 수급자 제외". As
/// titles they would be read among the excluded alone.
fn left_out_alone(pieces: &[Piece], placed: &[Placed]) -> Vec<usize> {
    let heading = |at: usize| placed[at].slot == Slot::Heading;
    let over = headings(pieces, &heading);
    let aside = |slot: Slot| matches!(slot, Slot::Excluded | Slot::Preferred);
    (0..pieces.len())
        .filter(|at| heading(*at) && says_whom(&pieces[*at].text))
        .filter(|at| field_slot(pieces[*at].field) != Some(Slot::Excluded))
        .filter(|at| {
            !over[*at]
                .iter()
                .any(|up| heading_slot(&pieces[*up].text).is_some_and(aside))
        })
        .filter(|at| {
            let mut under = (at + 1..pieces.len())
                .filter(|k| over[*k].contains(at) && !heading(*k))
                .map(|k| placed[k].slot)
                .peekable();
            let mut some = false;
            under.peek().is_some()
                && under.all(|slot| {
                    some |= aside(slot);
                    slot != Slot::Target
                })
                && some
        })
        .collect()
}

/// Whether a title speaks of people or cases, and not of a topic only.
fn says_whom(text: &str) -> bool {
    let people = PERSON.is_match(&main_clause(text));
    let open = match heading_slot(text) {
        None | Some(Slot::Target) => people || text.chars().count() > 12,
        Some(Slot::Required) => people,
        _ => false,
    };
    open && !names_excluded(text)
        && !NAME_PREFERRED.is_match(text)
        && !notice_format::says_no_more_than_a_label(text)
}

/// [`sort`], where the titles marked in `whom` are no titles.
fn sort_knowing(pieces: &[Piece], whom: &[bool]) -> Vec<Placed> {
    let mut placed: Vec<Placed> = (0..pieces.len())
        .map(|at| Placed {
            slot: if is_heading(pieces, at) && !whom[at] {
                Slot::Heading
            } else {
                Slot::Other
            },
            sure: true,
        })
        .collect();
    let over = headings(pieces, &|at| placed[at].slot == Slot::Heading);
    let excluding: Vec<bool> = pieces
        .iter()
        .map(|piece| heading_slot(&piece.text) == Some(Slot::Excluded))
        .collect();
    let mut hands = vec![false; pieces.len()];
    for at in 0..pieces.len() {
        if placed[at].slot == Slot::Heading {
            continue;
        }
        let piece = &pieces[at];
        let main = main_clause(&piece.text);
        // "주차요금 감면(50%)" over its groups goes where they go.
        let own = match WAIVES.is_match(&main) && over_a_list(pieces, at) {
            true => Some(Slot::Target),
            false => own_slot(&piece.text),
        };
        // The innermost heading that says something.
        let said = over[at]
            .iter()
            .rev()
            .find_map(|heading| Some((*heading, heading_slot(&pieces[*heading].text)?)));
        // "1) 소득 요건" within a list of the excluded says what excludes them.
        let said = said.map(|(heading, slot)| {
            let outer = over[at].iter().find(|heading| excluding[**heading]);
            match outer {
                Some(outer) if matches!(slot, Slot::Required | Slot::Other) => {
                    (*outer, Slot::Excluded)
                }
                _ => (heading, slot),
            }
        });
        let up = above(pieces, at)
            .filter(|up| !(*up..at).any(|k| placed[k].slot == Slot::Heading))
            // A remark at the edge is about the piece before it.
            .or_else(|| {
                let before = at.checked_sub(1)?;
                (piece.note
                    && pieces[before].field == piece.field
                    && placed[before].slot != Slot::Heading)
                    .then_some(before)
            });
        // A line in between that excludes or prefers is nearer than the heading.
        let said = said
            .filter(|(heading, _)| {
                !up.is_some_and(|up| {
                    up > *heading && matches!(placed[up].slot, Slot::Excluded | Slot::Preferred)
                })
            })
            .map(|(_, slot)| slot);
        let field = field_slot(piece.field);
        let ranked = rank_slot(pieces, &over, &placed, at);
        // The piece before it in the same list.
        let sibling = (0..at)
            .rev()
            .take_while(|k| {
                pieces[*k].field == piece.field
                    && pieces[*k].depth >= piece.depth
                    && placed[*k].slot != Slot::Heading
            })
            .find(|k| pieces[*k].depth == piece.depth && !pieces[*k].note);
        let strong = own.filter(|slot| matches!(slot, Slot::Excluded | Slot::Preferred));
        // "* …" explains the word marked "*" in the line it is under.
        let gloss =
            piece.note && own.is_none() && up.is_some_and(|up| GLOSSED.is_match(&pieces[up].text));
        // Under exclusions, but by its own words none.
        let admits = LIMITS.is_match(&main)
            || SERVES.is_match(&main)
            || (STATES.is_match(&main)
                && !DENIES.is_match(&main)
                && !(piece.note && ADMITTED.is_match(&main)));
        let slot = if let (Some(ranked), None) = (ranked, strong) {
            Some(ranked)
        } else if gloss {
            Some(Slot::Other)
        } else if let Some(said) = said {
            match said {
                Slot::Excluded if admits => Some(Slot::Other),
                Slot::Excluded if strong == Some(Slot::Preferred) => Some(Slot::Preferred),
                Slot::Preferred if strong == Some(Slot::Excluded) => Some(Slot::Excluded),
                Slot::Excluded | Slot::Preferred | Slot::Other => Some(said),
                Slot::Required => strong.or(own.filter(|o| *o == Slot::Other)).or(Some(said)),
                said => own.or(Some(said)),
            }
        } else if let Some(up) = up {
            let above = placed[up].slot;
            let over_it = &pieces[up].text;
            let together = (ALL_OF.is_match(over_it) && LIST_OF.is_match(over_it))
                || GOES_ON.is_match(&main_clause(over_it));
            match (above, own) {
                (Slot::Excluded, _) if admits => own.filter(|own| *own == Slot::Required),
                (Slot::Excluded | Slot::Preferred, _) if strong.is_none() => {
                    // "단, …은 가능" is a remark to the exclusion it follows.
                    let remark =
                        above == Slot::Excluded && (EXCEPTION.is_match(&piece.text) || piece.note);
                    if hands[up] || remark {
                        Some(above)
                    } else {
                        own
                    }
                }
                (_, Some(Slot::Excluded | Slot::Preferred)) => strong,
                (Slot::Other, _) if piece.note => Some(Slot::Other),
                (Slot::Target, Some(Slot::Target) | None) if together => Some(Slot::Required),
                (Slot::Target, Some(Slot::Target)) if piece.note && CLAUSE.is_match(&main) => {
                    Some(Slot::Required)
                }
                (Slot::Required, Some(Slot::Target)) => Some(Slot::Required),
                (_, Some(own)) => Some(own),
                (above, None) => Some(above),
            }
        } else {
            match (field, own) {
                (Some(Slot::Excluded), Some(Slot::Preferred)) => own,
                // The source's field of exclusions often says again who may
                // apply; a sentence that lets somebody in is no exclusion.
                (Some(Slot::Excluded), _) if names_target(&piece.text) => Some(Slot::Target),
                (Some(Slot::Excluded), _) if ADMITTED.is_match(&main) => None,
                (Some(Slot::Excluded), _)
                    if AT_SCHOOL.is_match(&main)
                        || (AGES.is_match(&main) && PERSON.is_match(&main))
                        || own == Some(Slot::Required) =>
                {
                    None
                }
                (Some(Slot::Excluded), _) => field,
                // The field asks for one thing only.
                (Some(Slot::Required), Some(Slot::Target)) => field,
                (_, own) => own.or(field),
            }
        };
        // A list that has gone from who to what they must meet stays there.
        let slot = match sibling.map(|k| placed[k].slot) {
            // "총자산 가액 : …", then "자동차 가액 : …".
            Some(Slot::Required)
                if slot.is_none()
                    && sibling.is_some_and(|k| same_measure(&pieces[k].text, &piece.text)) =>
            {
                Some(Slot::Required)
            }
            Some(Slot::Required) if slot == Some(Slot::Target) && CLAUSE.is_match(&main) => {
                Some(Slot::Required)
            }
            _ => slot,
        };
        let slot = match slot {
            _ if whom[at] => Some(Slot::Target),
            // "장기입원자 인정", "…도 신청 가능": let in, not asked for.
            Some(Slot::Required)
                if lets_in_also(&main)
                    && !(piece.note && up.is_some_and(|up| placed[up].slot == Slot::Required)) =>
            {
                Some(Slot::Target)
            }
            slot => slot,
        };
        placed[at] = Placed {
            slot: slot.unwrap_or(Slot::Other),
            sure: ranked.is_some()
                || said.is_some()
                || own.is_some()
                || (field == Some(Slot::Excluded) && slot == field),
        };
        let from_above = up.is_some_and(|up| hands[up] && placed[up].slot == placed[at].slot);
        hands[at] = hands_down(pieces, &over, at, placed[at].slot, from_above);
    }
    // "자격기준" over groups of people, or "치료비 : …자" beside "장례비 : …유족":
    // any one of them may apply, unless the notice asks for all.
    for at in 0..pieces.len() {
        let asked = |up: &usize| ALL_OF.is_match(&pieces[*up].text);
        let up = above(pieces, at);
        if over[at].iter().any(asked) || up.as_ref().is_some_and(asked) {
            continue;
        }
        let one_of = |k: &usize| !pieces[*k].note && names_a_group(&pieces[*k].text);
        let list: Vec<usize> = beside(pieces, &over, at)
            .into_iter()
            .filter(one_of)
            .collect();
        let of = |slot: Slot| list.iter().filter(|k| placed[**k].slot == slot).count();
        if of(Slot::Required) > 1 || (up.is_some() && of(Slot::Target) > 0) {
            for k in list {
                if placed[k].slot == Slot::Required {
                    placed[k].slot = Slot::Target;
                }
            }
        }
    }
    keep_lists_whole(pieces, &over, &mut placed);
    // "아래 요건을 모두 충족하는 자": who, and what they must meet, are one list,
    // and the line that opens it goes with it. The deepest list comes first.
    let heading: Vec<bool> = placed.iter().map(|p| p.slot == Slot::Heading).collect();
    for at in (0..pieces.len()).rev() {
        let list = announced(pieces, &over, &|k| heading[k], at);
        if list.iter().any(|k| placed[*k].slot == Slot::Target) {
            for k in list.into_iter().chain([at]) {
                if placed[k].slot == Slot::Required {
                    placed[k].slot = Slot::Target;
                }
            }
        }
    }
    placed
}

/// Lines beside one another are one list and stay together under whom the
/// benefit is for: as a requirement, one of them would be asked of all the
/// others. They part only where every requirement names its aspect
/// ("소득기준 : …"), where the notice asks for all of them, or where one group
/// stands with its conditions, one of them named. What is under one of several
/// groups stays under it.
fn keep_lists_whole(pieces: &[Piece], over: &[Vec<usize>], placed: &mut [Placed]) {
    for at in 0..pieces.len() {
        if placed[at].slot != Slot::Required || pieces[at].note {
            continue;
        }
        let ups = || std::iter::successors(above(pieces, at), |up| above(pieces, *up));
        let asked = |up: usize| ALL_OF.is_match(&pieces[up].text);
        if over[at].iter().any(|up| asked(*up)) || ups().any(asked) {
            continue;
        }
        let list: Vec<usize> = beside(pieces, over, at)
            .into_iter()
            .filter(|k| !pieces[*k].note)
            .collect();
        let is = |k: usize, slot: Slot| placed[k].slot == slot && !pieces[k].note;
        let aspect = |k: usize| {
            name_of(&pieces[k].text)
                .0
                .is_some_and(|name| ENDS_ASPECT.is_match(&unbracketed(name)))
        };
        let groups = list.iter().filter(|k| is(**k, Slot::Target)).count();
        let mut asks = list.iter().filter(|k| is(**k, Slot::Required));
        let parts = match groups {
            0 => true,
            1 => asks.any(|k| aspect(*k)),
            _ => asks.all(|k| aspect(*k)),
        };
        let of_one_group = above(pieces, at).is_some_and(|up| {
            is(up, Slot::Target)
                && beside(pieces, over, up)
                    .into_iter()
                    .any(|k| k != up && is(k, Slot::Target))
        });
        if parts && !of_one_group {
            continue;
        }
        for k in list {
            if placed[k].slot == Slot::Required {
                placed[k].slot = Slot::Target;
            }
        }
    }
}

/// The lines, without the titles among them, of the list that line `at`
/// announces: "아래의 …", "다음 각 호 …", or a title that asks for all or any.
fn announced(
    pieces: &[Piece],
    over: &[Vec<usize>],
    heading: &dyn Fn(usize) -> bool,
    at: usize,
) -> Vec<usize> {
    let bare = unbracketed(&pieces[at].text);
    let announces =
        (heading(at) && notice_format::says_how_many(&pieces[at].text)) || points_on(&bare);
    (at + 1..pieces.len())
        .take_while(|k| announces && pieces[*k].field == pieces[at].field)
        .filter(|k| match heading(at) {
            true => over[*k].contains(&at),
            false => above(pieces, *k) == Some(at),
        })
        .filter(|k| !heading(*k))
        .collect()
}

/// Whether nobody could read a piece the other way round. What a piece says is
/// compared with what the lines it is under say, apart from how it was sorted:
/// where the two disagree, or where a list of the excluded has no clear end,
/// the notice is better left in its own order.
/// Returns the first piece in doubt.
pub fn doubted(pieces: &[Piece], sorted: &[Sorted]) -> Option<usize> {
    let heading = |at: usize| sorted[at].slot == Slot::Heading;
    let over = headings(pieces, &heading);
    let excluding = |at: usize| heading_slot(&pieces[at].text) == Some(Slot::Excluded);
    let in_field = |at: usize| field_slot(pieces[at].field) == Some(Slot::Excluded);
    let left_out =
        |at: usize| in_field(at) || over[at].iter().any(|up| leaves_out(&pieces[*up].text));
    // The lines whose exclusion or preference holds for the lines under them.
    let mut gives = vec![false; pieces.len()];
    for at in 0..pieces.len() {
        let from_above =
            above(pieces, at).is_some_and(|up| gives[up] && sorted[up].slot == sorted[at].slot);
        gives[at] = hands_down(pieces, &over, at, sorted[at].slot, from_above);
    }
    let agrees = |at: usize| {
        let text = &pieces[at].text;
        if EXEMPTED.is_match(text) {
            return false;
        }
        if heading(at) {
            let holds = |k: &usize| over[*k].contains(&at) && !heading(*k);
            if excluding(at) && !leaves_out(text) && !left_out(at) {
                return false;
            }
            if heading_slot(text) == Some(Slot::Preferred)
                && !puts_first(text)
                && !over[at].iter().any(|up| puts_first(&pieces[*up].text))
            {
                return false;
            }
            // Its lines went elsewhere, and the title that explains them is
            // not shown.
            if excluding(at)
                && notice_format::says_no_more_than_a_label(text)
                && (at + 1..pieces.len()).filter(holds).any(|k| {
                    sorted[k].slot != Slot::Excluded
                        && !pieces[k].note
                        && !REFERS.is_match(&pieces[k].text)
                })
            {
                return false;
            }
            let under = (at + 1..pieces.len()).filter(|k| over[*k].contains(&at) && !heading(*k));
            let unclear = lists_all_but(text)
                || cut_inside_brackets(text)
                || (ASKS.is_match(text) && names_excluded(text));
            return !(unclear || notice_format::parted(text, under.map(|k| sorted[k].slot)));
        }
        let main = main_clause(text);
        let own = own_slot(text);
        let parent = above(pieces, at).filter(|up| !(*up..at).any(heading));
        let under = over[at].iter().any(|heading| excluding(*heading))
            || parent.is_some_and(|up| sorted[up].slot == Slot::Excluded);
        let field = in_field(at);
        let takes_out = own == Some(Slot::Excluded) || name_of(text).0.is_some_and(names_excluded);
        let lets_in = ADMITTED.is_match(&main) || SERVES.is_match(&main);
        let clean = unbracketed(text);
        let goes_on = pieces
            .get(at + 1)
            .is_some_and(|next| next.field == pieces[at].field);
        if cut_inside_brackets(text)
            || (goes_on && lists_all_but(text))
            || (ASKS.is_match(text) && names_excluded(text))
        {
            return false;
        }
        // What follows an excluding line that points on, or is a remark to
        // one, is about the excluded.
        let before = at.checked_sub(1).filter(|before| {
            pieces[*before].field == pieces[at].field && sorted[*before].slot == Slot::Excluded
        });
        let already_helped = !heading(at)
            && matches!(sorted[at].slot, Slot::Target | Slot::Required)
            && before.is_some()
            && HELPED.is_match(&main);
        if already_helped {
            return false;
        }
        let under = under
            || before.is_some_and(|before| {
                let bare = unbracketed(&pieces[before].text);
                (pieces[at].note && !lets_in) || points_on(&bare)
            });
        // A finished exclusion says nothing about the lines after it.
        let finished = parent
            .or(before.filter(|_| pieces[at].note))
            .is_some_and(|up| {
                // "* …" explains the line that has the "*".
                let elsewhere = pieces[at].note
                    && !GLOSSED.is_match(&pieces[up].text)
                    && (0..up).any(|k| {
                        pieces[k].field == pieces[at].field && GLOSSED.is_match(&pieces[k].text)
                    });
                sorted[up].slot == Slot::Excluded && (!gives[up] || elsewhere)
            });
        // Nor does a finished preference: "취약계층 우선 선발", then who may apply.
        if parent.is_some_and(|up| sorted[up].slot == Slot::Preferred && !gives[up])
            && own != Some(Slot::Preferred)
            && !pieces[at].note
            && !REFERS.is_match(&main)
        {
            return false;
        }
        let let_back = EXCEPTION.is_match(text) && lets_in;
        if sorted[at].slot == Slot::Excluded && finished && own != Some(Slot::Excluded) && !let_back
        {
            return false;
        }
        // "18세는 졸업 예정자만 해당" in a field of exclusions lets somebody in.
        if sorted[at].slot == Slot::Excluded
            && own != Some(Slot::Excluded)
            && LIMITS.is_match(&main)
        {
            return false;
        }
        // "관내 거주자 : 50% 할인" is a group with its part, and "소득과 상관없이
        // 지원" lets people in. Neither is a requirement.
        let let_in = |k: usize| WHATEVER.is_match(&main_clause(&pieces[k].text));
        if sorted[at].slot == Slot::Required
            && (WAIVES.is_match(&main)
                || let_in(at)
                || parent.is_some_and(let_in)
                || over[at].iter().any(|k| let_in(*k)))
        {
            return false;
        }
        // "전부미지급" over the cases of it: nobody is eligible by them.
        let unpaid = |k: usize| {
            let text = &pieces[k].text;
            let name = name_of(text).0.unwrap_or(text);
            UNPAID.is_match(&main_clause(text)) || (UNPAID_CASE.is_match(name))
        };
        if matches!(sorted[at].slot, Slot::Target | Slot::Required)
            && (unpaid(at) || parent.is_some_and(unpaid) || over[at].iter().any(|k| unpaid(*k)))
        {
            return false;
        }
        if sorted[at].slot == Slot::Excluded && says_both(&clean) {
            return false;
        }
        if MARKED.is_match(text) || (ANY_OF.is_match(text.trim()) && !over_a_list(pieces, at)) {
            return false;
        }
        match sorted[at].slot {
            Slot::Target | Slot::Required => {
                let refuses = under
                    || takes_out
                    || STARTS_OUT.is_match(&clean)
                    || ENDS_WITHIN.is_match(&main)
                    || EXCLUDED.is_match(&main)
                    // "A이나 B 받은 경우 불가": "or", or "but"?
                    || (clean.contains("이나 ") && EXCLUDED.is_match(&clean));
                !refuses && (!field || lets_in || names_target(text))
            }
            Slot::Excluded => {
                let named = name_of(text).0.map(unbracketed);
                let of_people = named.is_none_or(|name| {
                    !names_excluded(&name)
                        || EXCLUDED_LABEL.is_match(&name)
                        || EXCLUDED_NAME.is_match(&name)
                });
                // "관내 청년, 공무원 제외": is the first one in or out?
                let remark = pieces[at].note && parent.is_some();
                let two = !remark
                    && main.split_once(", ").is_some_and(|(first, _)| {
                        PERSON.is_match(first) || REQUIRED.is_match(first)
                    })
                    || BOTH_WAYS.is_match(&clean)
                    || says_first_who(&clean);
                let own_words = takes_out || remark;
                // Left out of a sum or a survey, not of the benefit.
                let reckoned = !under && !field && RECKONED.is_match(&main);
                let papers = HANDED_IN.is_match(&main) && !DENIES.is_match(&main);
                (((under || field) && !lets_in) || (own_words && !two))
                    && of_people
                    && !papers
                    && !reckoned
            }
            // "우대 창업기업 : …" is one kind of the benefit, not who comes first.
            Slot::Preferred => {
                let kind = name_of(text)
                    .0
                    .is_some_and(|name| NAME_PREFERRED.is_match(name) && !puts_first(name));
                !under && (!kind || PREFERRED.is_match(&main))
            }
            // The list of the excluded stays whole; only what sends the
            // reader on or explains a word ("* …") may leave it.
            Slot::Other if under => {
                REFERS.is_match(&main)
                    || (pieces[at].note
                        && parent
                            .or(before)
                            .is_some_and(|up| GLOSSED.is_match(&pieces[up].text)))
            }
            Slot::Other => !field || lets_in || DENIES.is_match(&words(text)),
            Slot::Heading => true,
        }
    };
    // What leaves the list a line announces must say itself that it excludes.
    let whole = |at: usize| {
        let mut list = announced(pieces, &over, &heading, at)
            .into_iter()
            .filter(|k| !pieces[*k].note)
            .map(|k| (sorted[k].slot, own_slot(&pieces[k].text)))
            .filter(|(slot, own)| *slot != Slot::Excluded || *own != Some(Slot::Excluded))
            .map(|(slot, _)| slot);
        let first = list.next();
        // The line that opens a list of people is no requirement beside them.
        let apart = sorted[at].slot == Slot::Required && first == Some(Slot::Target);
        !apart && list.all(|slot| Some(slot) == first)
    };
    // Groups that each get a part of one benefit are one list, and so are the
    // people named one after another where nothing asks for all of them.
    let groups = |at: usize| {
        let waives = WAIVES.is_match(&main_clause(&pieces[at].text));
        let mut list = (at + 1..pieces.len())
            .take_while(|k| pieces[*k].field == pieces[at].field)
            .filter(|k| above(pieces, *k) == Some(at) && !heading(*k) && !pieces[*k].note)
            .filter(|k| sorted[*k].slot != Slot::Excluded)
            .peekable();
        let first = list.peek().map(|k| sorted[*k].slot);
        if waives && over_a_list(pieces, at) {
            return heading(at)
                || (sorted[at].slot == Slot::Target
                    && list.all(|k| Some(sorted[k].slot) == first)
                    && matches!(first, None | Some(Slot::Target)));
        }
        let asks = ALL_OF.is_match(&pieces[at].text);
        let list: Vec<usize> = list.collect();
        let people = |slot: Slot| {
            list.iter()
                .filter(|k| sorted[**k].slot == slot && names_people(&pieces[**k].text))
                .count()
        };
        // "수급자", "한부모가족", "중위소득 60% 이하": one more of them, or asked
        // of them all?
        let stray = people(Slot::Target) > 2
            && list.iter().any(|k| {
                sorted[*k].slot == Slot::Required
                    && !name_of(&pieces[*k].text).0.is_some_and(is_aspect)
            });
        asks || (people(Slot::Required) < 3 && !stray)
    };
    // "의료비 : 유공자", "예우수당 : 65세 이상": parts of one benefit, each with
    // its people. One of them alone is no requirement of the others.
    let named = |at: usize, slot: Slot| {
        sorted[at].slot == slot
            && !heading(at)
            && name_of(&pieces[at].text)
                .0
                .is_some_and(|name| !is_aspect(name))
    };
    let split_off = |at: usize| {
        let list = beside(pieces, &over, at);
        let targets = |is: &dyn Fn(usize) -> bool| list.iter().filter(|k| is(**k)).count();
        targets(&|k| named(k, Slot::Target)) > 1 && named(at, Slot::Required)
            || targets(&|k| sorted[k].slot == Slot::Target) > 2
                && sorted[at].slot == Slot::Required
                && BARE_AGE.is_match(main_clause(&pieces[at].text).trim())
    };
    (0..pieces.len()).find(|at| {
        !agrees(*at)
            || !groups(*at)
            || split_off(*at)
            || !whole(*at)
            || (heading(*at) && excluding(*at) && !ends_clearly(pieces, sorted, &over, *at))
    })
}

/// Whether it is plain which lines the excluding line `at` is over.
fn ends_clearly(pieces: &[Piece], sorted: &[Sorted], over: &[Vec<usize>], at: usize) -> bool {
    let depth = pieces[at].depth;
    let Some(first) = pieces.get(at + 1).filter(|_| over[at + 1].contains(&at)) else {
        return true;
    };
    let held = |k: usize| over[k].contains(&at);
    let flat = first.depth <= depth;
    // In a list no deeper than its title, anything that reads like whom the
    // notice is for, or like another title, may be past its end.
    if flat
        && (at + 1..pieces.len()).filter(|k| held(*k)).any(|k| {
            let main = main_clause(&pieces[k].text);
            let label = main.chars().count() <= 12 && !PERSON.is_match(&main);
            sorted[k].slot != Slot::Heading
                && (MEETS.is_match(&main) || (label && named_slot(&main).is_some()))
        })
    {
        return false;
    }
    // "선발기준" within the list is about the applicants, wherever it is set.
    if (at + 1..pieces.len()).filter(|k| held(*k)).any(|k| {
        sorted[k].slot == Slot::Heading
            && heading_slot(&pieces[k].text).is_some_and(|slot| slot != Slot::Excluded)
    }) {
        return false;
    }
    let mut interrupted = false;
    for k in at + 1..pieces.len() {
        if pieces[k].field != pieces[at].field {
            break;
        }
        if held(k) {
            continue;
        }
        if sorted[k].slot == Slot::Heading {
            // Its list began with titles of its own: is this one more of them?
            let titles = sorted[at + 1].slot == Slot::Heading && flat;
            let clear = matches!(
                heading_slot(&pieces[k].text),
                Some(Slot::Target | Slot::Excluded | Slot::Preferred | Slot::Other)
            );
            return !titles || clear || pieces[k].depth < depth;
        }
        // "○ … ○ - … - …": the list goes on after a line that broke in.
        if interrupted
            && pieces[k].depth == first.depth
            && pieces[k].depth > pieces[k - 1].depth + 1
        {
            return false;
        }
        interrupted = true;
    }
    true
}

/// [`sort`] as a sorting that passed the same checks as a model's and that
/// nobody could misread; else the notice keeps the form it had.
pub fn sorting(pieces: &[Piece]) -> Option<Vec<Sorted>> {
    let sorted: Vec<Sorted> = sort(pieces)
        .into_iter()
        .enumerate()
        .map(|(at, placed)| Sorted {
            n: at + 1,
            slot: placed.slot,
        })
        .collect();
    let checked = notice_format::check(pieces, sorted.clone()).ok()?;
    let moved = checked
        .iter()
        .zip(&sorted)
        .any(|(is, was)| is.slot != was.slot && is.slot != Slot::Heading);
    (!moved && doubted(pieces, &checked).is_none()).then_some(checked)
}
