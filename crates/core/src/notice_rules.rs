//! Sorts the pieces of a notice into the slots of [`crate::notice_format`]
//! without a model, by the evidence the notice itself gives, strongest first:
//! the heading over a piece, the piece's own name and how its sentence ends,
//! the piece it is under, and the source field it is from. A piece without
//! evidence keeps to the field's own slot or claims nothing
//! ([`Slot::Other`]); it is never guessed into a requirement or an exclusion.
use crate::{
    notice_format::{self, above, headings, main_clause, Slot, Sorted},
    notice_pieces::Piece,
};
use regex::Regex;
use std::sync::LazyLock;

macro_rules! re {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pattern).unwrap());
    };
}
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
    r"(?x)(불가(능)?(합니다|함)?|(신청|참여|지원|수혜|수급|지급|대출|가입|이용|선정)(은|이|을|를)?\ ?(제한(됩니다|됨|함)?|하지\ ?(않습니다|않음|아니함))|대상에?서?\ ?제외|제외(됩니다|됨|함|한다|합니다)?|제외\ ?대상자?(임|입니다|이다)?|수\ ?없(음|습니다|다)|제외(하여|해)야\ ?(함|한다|합니다)|금지)$"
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
    r"(대상으로|학생을|청년을|사람을|자를|가구를|기업을|창업자를|인을|명을).{0,12}(합니다|지원|제공)|(에게|가정에|가구에) .{0,24}(지급|지원|제공)(합니다|함)?$"
);
re!(
    REQUIRED,
    r"(이상|이하|미만|이내|초과|충족|만족|필수|필요(함)?|한함|한정|여야 ?함|야 ?함|일 것|있을 것|할 것|거주|재직|재학|무주택|미소유|미가입|면제|여부|실시|확보|인정|단축|[~∼-] ?\d+ ?세)( ?(중|등))?$"
);
re!(
    PERSON,
    r"(자|인|생|청년|소년|년층|영유아|계층|인력|연구원|창업가|가구|가정|부부|가족|세대|세대주|주민|시민|도민|구민|국민|기업|업체|단체|사업장|사업주|근로자|노동자|아동|장병|여성|대학|대학교|학교|동아리|팀|회원|사람|분|산모|임산부|임신부|부모|본인|군인|교직원|부사관|환자|유공자|유족|권리자|학생|농가|구성원|수급권자|예술인|어르신|노인|시설)( ?\d+\S*)?( ?(대상|누구나|포함|중심|전체|전원))?( ?등)?[”’\x22'」]*$"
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
re!(LIMITS, r"(에|만) ?(한함|한정|한해)(함|합니다)?$");
re!(NAMES_ORDER, r"선정|선발|우선|순위");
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

/// What a heading says about the pieces under it.
fn heading_slot(text: &str) -> Option<Slot> {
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
    let by_name = name.and_then(named_slot);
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

/// The slot of the list of ranks `at` is in, if it is in one. Ranks prefer
/// somebody only where the notice says who may apply at all and calls the
/// ranks an order of selection; else together they are who may apply.
fn rank_slot(pieces: &[Piece], over: &[Vec<usize>], placed: &[Placed], at: usize) -> Option<Slot> {
    let mut rank = at;
    while !RANK.is_match(&pieces[rank].text) {
        rank = above(pieces, rank)?;
    }
    let ordered = over[rank]
        .iter()
        .any(|heading| NAMES_ORDER.is_match(&pieces[*heading].text));
    let anybody = placed[..rank]
        .iter()
        .zip(pieces)
        .any(|(place, piece)| place.slot == Slot::Target && !RANK.is_match(&piece.text));
    Some(if ordered && anybody {
        Slot::Preferred
    } else {
        Slot::Target
    })
}

/// The slot of every piece.
pub fn sort(pieces: &[Piece]) -> Vec<Placed> {
    let mut placed: Vec<Placed> = (0..pieces.len())
        .map(|at| Placed {
            slot: if is_heading(pieces, at) {
                Slot::Heading
            } else {
                Slot::Other
            },
            sure: true,
        })
        .collect();
    let over = headings(pieces, &|at| placed[at].slot == Slot::Heading);
    for at in 0..pieces.len() {
        if placed[at].slot == Slot::Heading {
            continue;
        }
        let piece = &pieces[at];
        let own = own_slot(&piece.text);
        let main = main_clause(&piece.text);
        // The innermost heading that says something.
        let said = over[at]
            .iter()
            .rev()
            .find_map(|heading| Some((*heading, heading_slot(&pieces[*heading].text)?)));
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
                (Slot::Excluded | Slot::Preferred, _) if strong.is_none() => Some(above),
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
            Some(Slot::Required) if slot == Some(Slot::Target) && CLAUSE.is_match(&main) => {
                Some(Slot::Required)
            }
            _ => slot,
        };
        placed[at] = Placed {
            slot: slot.unwrap_or(Slot::Other),
            sure: ranked.is_some()
                || said.is_some()
                || own.is_some()
                || (field == Some(Slot::Excluded) && slot == field),
        };
    }
    placed
}

/// [`sort`] as a sorting that passed the same checks as a model's.
pub fn sorting(pieces: &[Piece]) -> Option<Vec<Sorted>> {
    let sorted = sort(pieces)
        .into_iter()
        .enumerate()
        .map(|(at, placed)| Sorted {
            n: at + 1,
            slot: placed.slot,
        })
        .collect();
    notice_format::check(pieces, sorted).ok()
}
