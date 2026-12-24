//! The consistency gate: a field of a record held against the rest of the
//! same record when the record is normalised.
//!
//! A contradiction refuses nobody. The field becomes unknown, which the app
//! shows as something to check in the notice, and the source's value is kept
//! beside what contradicts it ([`Finding`], `normalized_payload.gate`). A
//! check whose precision was not confirmed on every row it would change only
//! records its finding ([`Finding::review_only`]).
//!
//! Nothing here is a list that must grow with new notices: the checks compare
//! official codes with each other, or a code with the shape of the text.
use crate::regions::{Scope, NOTE_NATIONAL_AREA_CONDITION, UNKNOWN};
use serde_json::Value;

/// One contradiction inside a record.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Finding {
    /// Which check found it; stable, the batch report groups by it.
    pub check: &'static str,
    /// The source's own value.
    pub source: String,
    /// What the record says against it.
    pub against: String,
    /// The stored value is still the source's.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub review_only: bool,
}

impl Finding {
    fn applied(check: &'static str, source: impl Into<String>, against: impl Into<String>) -> Self {
        Self {
            check,
            source: source.into(),
            against: against.into(),
            review_only: false,
        }
    }

    fn review(check: &'static str, source: impl Into<String>, against: impl Into<String>) -> Self {
        Self {
            review_only: true,
            ..Self::applied(check, source, against)
        }
    }
}

pub const DISTRICT_AGAINST_OPERATOR: &str = "district_against_operator";
pub const REGION_AGAINST_OPERATOR: &str = "region_against_operator";
pub const LOCAL_WITH_NATIONWIDE_LIST: &str = "local_with_nationwide_list";
pub const NATIONWIDE_WITH_GAPS: &str = "nationwide_with_gaps";

/// The sidos a complete `zipCd` list resolves to.
const ALL_SIDOS: usize = 17;
/// A list missing at most this many sidos is a nationwide one with gaps.
const FEW_MISSING: usize = 3;
const CAPITAL_AREA: [&str; 3] = ["seoul", "incheon", "gyeonggi"];

fn government(payload: &Value, field: &str) -> Option<&'static str> {
    crate::agency_codes::government_of(payload[field].as_str()?)
}

/// The sidos of a government label; empty when it does not resolve.
fn sidos(government: &str) -> Vec<String> {
    let mut found = crate::regions::province_label(government, None);
    found.retain(|region| region != UNKNOWN);
    found
}

/// The place of an 온통청년 record (`zipCd`) held against the institution
/// that runs it (`sprvsnInstCd`).
///
/// - Coded for districts that leave out the operator's own: the district is
///   unknown, the sido stays. Neither town's people are refused.
/// - A nationwide list on a programme one sido both runs and registered, or
///   a nationwide list that misses a few sidos with no word about them: the
///   area is left to check for everyone.
pub fn youth_place(payload: &Value, scope: &mut Scope) -> Vec<Finding> {
    if scope.note.is_some() || scope.regions.is_empty() || scope.regions == [UNKNOWN] {
        return Vec::new();
    }
    let operator = government(payload, "sprvsnInstCd");
    let coded = payload["zipCd"].as_str().unwrap_or("").trim();
    let missing: Vec<&str> = crate::regions::SIDO_PREFIXES
        .iter()
        .map(|(_, region)| *region)
        .filter(|region| !scope.regions.iter().any(|r| r == region))
        .collect();
    let area_unknown = |scope: &mut Scope| {
        *scope = Scope {
            note: Some(NOTE_NATIONAL_AREA_CONDITION),
            ..Scope::default()
        }
    };

    if scope.regions.len() == ALL_SIDOS {
        let registrar = government(payload, "rgtrInstCd").map(sidos);
        return match (operator, registrar) {
            (Some(operator), Some(registrar))
                if !registrar.is_empty() && sidos(operator) == registrar =>
            {
                area_unknown(scope);
                vec![Finding::applied(
                    LOCAL_WITH_NATIONWIDE_LIST,
                    "전국",
                    operator,
                )]
            }
            _ => Vec::new(),
        };
    }

    if missing.len() <= FEW_MISSING {
        // A sido that leaves itself out (고향올래: for people elsewhere) and a
        // programme for everywhere but the capital area mean what they code.
        let own = operator.map(sidos).unwrap_or_default();
        let meant = own.iter().any(|region| missing.contains(&region.as_str()))
            || CAPITAL_AREA.iter().all(|region| missing.contains(region))
            || names_missing_area(payload, &missing);
        if meant {
            return Vec::new();
        }
        let against = format!("missing {}", missing.join(","));
        area_unknown(scope);
        return vec![Finding::applied(NATIONWIDE_WITH_GAPS, "전국", against)];
    }

    let Some(operator) = operator else {
        return Vec::new();
    };
    if !sidos(operator).iter().any(|r| scope.regions.contains(r)) {
        return vec![Finding::review(REGION_AGAINST_OPERATOR, coded, operator)];
    }
    let Some(own) = crate::regions::provider_districts(operator) else {
        return Vec::new();
    };
    match &scope.districts {
        Some(districts) if !districts.is_empty() && !own.iter().any(|c| districts.contains(c)) => {
            scope.districts = None;
            vec![Finding::applied(DISTRICT_AGAINST_OPERATOR, coded, operator)]
        }
        _ => Vec::new(),
    }
}

/// Whether the notice speaks of the area its list leaves out.
fn names_missing_area(payload: &Value, missing: &[&str]) -> bool {
    let short = |region: &str| {
        crate::regions::SIDO_PREFIXES
            .iter()
            .find(|(_, r)| *r == region)
            .map(|(name, _)| *name)
    };
    let names: Vec<&str> = missing.iter().filter_map(|r| short(r)).collect();
    ["plcyNm", "addAplyQlfcCndCn", "ptcpPrpTrgtCn", "plcyExplnCn", "plcySprtCn"]
        .iter()
        .filter_map(|field| payload[*field].as_str())
        .any(|text| text.contains("수도권") || names.iter().any(|name| text.contains(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::youth_scope;
    use serde_json::json;

    fn place(payload: Value) -> (Scope, Vec<Finding>) {
        let mut scope = youth_scope(&payload);
        let found = youth_place(&payload, &mut scope);
        (scope, found)
    }

    /// One district code of each sido, except those in `without`.
    fn list(without: &[&str]) -> String {
        crate::district_codes::DISTRICTS
            .iter()
            .filter(|(code, ..)| {
                let scope = youth_scope(&json!({"zipCd": code}));
                !scope.regions.iter().any(|r| without.contains(&r.as_str()))
            })
            .map(|(code, ..)| *code)
            .collect::<Vec<_>>()
            .join(",")
    }

    #[test]
    fn a_district_that_is_not_the_operators_is_unknown() {
        // 서산시 건강증진과, coded 태안군.
        let row = json!({"zipCd": "44825", "sprvsnInstCd": "4530135", "sprvsnInstCdNm": "건강증진과"});
        let (scope, found) = place(row);
        assert_eq!(scope.regions, ["chungnam"]);
        assert_eq!(scope.districts, None, "neither town is refused");
        assert_eq!(found[0].check, DISTRICT_AGAINST_OPERATOR);
        assert_eq!((found[0].source.as_str(), found[0].against.as_str()), ("44825", "충청남도 서산시"));
        assert!(!found[0].review_only);
    }

    #[test]
    fn a_district_the_operator_confirms_or_covers_is_kept() {
        for (zip, operator) in [
            ("44825", "4620000"),       // 태안군 itself
            ("44210", "4530135"),       // 서산시
            ("44210", "6440000"),       // 충청남도, for one of its towns
            ("44210,44825", "4530135"), // a list that holds the operator's
            ("44210", "1613000"),       // a ministry
            ("44210", ""),
        ] {
            let coded = youth_scope(&json!({"zipCd": zip}));
            let row = json!({"zipCd": zip, "sprvsnInstCd": operator});
            assert_eq!(place(row), (coded, vec![]), "{zip} {operator}");
        }
    }

    #[test]
    fn a_sidos_own_programme_with_a_nationwide_list_leaves_the_area_to_check() {
        let all = list(&[]);
        let (scope, found) =
            place(json!({"zipCd": all, "sprvsnInstCd": "6470000", "rgtrInstCd": "6471689"}));
        assert!(scope.regions.is_empty());
        assert_eq!(scope.note, Some(NOTE_NATIONAL_AREA_CONDITION));
        assert_eq!(found[0].check, LOCAL_WITH_NATIONWIDE_LIST);
        // A ministry's programme a sido registered is nationwide.
        let ministry = json!({"zipCd": all, "sprvsnInstCd": "1352000", "rgtrInstCd": "6471689"});
        assert_eq!(place(ministry.clone()), (youth_scope(&ministry), vec![]));
    }

    #[test]
    fn a_nationwide_list_with_an_unexplained_gap_refuses_nobody() {
        let gap = list(&["daejeon"]);
        let (scope, found) = place(json!({"zipCd": gap, "sprvsnInstCd": "1613000"}));
        assert!(scope.regions.is_empty() && scope.note == Some(NOTE_NATIONAL_AREA_CONDITION));
        assert_eq!(found[0].check, NATIONWIDE_WITH_GAPS);
        // A part of the capital area is no "outside the capital area".
        let part = json!({"zipCd": list(&["incheon"]), "sprvsnInstCd": "1613000"});
        assert_eq!(place(part).1[0].check, NATIONWIDE_WITH_GAPS);
        // Meant: said in the text, the sido that runs it, outside the capital.
        for row in [
            json!({"zipCd": gap, "sprvsnInstCd": "1613000", "plcySprtCn": "대전 제외 전국"}),
            json!({"zipCd": gap, "sprvsnInstCd": "6300000"}),
            json!({"zipCd": list(&CAPITAL_AREA), "sprvsnInstCd": "1613000"}),
        ] {
            assert!(place(row).1.is_empty());
        }
    }
}
