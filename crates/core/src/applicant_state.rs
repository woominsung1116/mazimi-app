//! What a row says its applicant is doing now: studying, holding a job,
//! looking for one, running a business. The sources code this for few rows;
//! most name it in the title or in the sentence on who the row is for.
//!
//! A text that names one state and nobody else is a condition: the answer
//! that contradicts it fails the row. A text that also names others
//! (entrants, graduates, parents) or a title alone leaves it to check. A
//! state listed beside one that anybody may be in (대학생, 청년, 신혼부부) is
//! no condition at all.

use crate::audience::squash;
use crate::rule_engine::RuleVerdict;
use regex::Regex;
use std::sync::LazyLock;

/// How much a row asks for one state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    #[default]
    No,
    /// Named, but maybe not the only way in.
    Named,
    /// The only state the text names.
    Only,
}

/// The states one row asks for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct States {
    pub student: Need,
    pub worker: Need,
    pub jobless: Need,
    pub business: Need,
    /// Asks for income from work or a business ("근로소득, 사업소득 또는
    /// 종교인소득이 있는 가구").
    pub earnings: bool,
}

/// The words of one state.
struct Words {
    /// Names somebody in the state, in the sentence on who the row is for.
    named: Regex,
    /// Names them in a title.
    title: Regex,
    /// Without one of these a text may mean another state (재학 at a primary
    /// school).
    needed: Regex,
    /// Anybody else, or a detail that leaves the state open.
    others: Regex,
    /// A list item that stands beside the state and does not need it.
    beside: Regex,
}

impl Words {
    fn new([named, title, needed, others, beside]: [&str; 5]) -> Self {
        let regex = |pattern: &str| Regex::new(pattern).expect("static pattern compiles");
        Self {
            named: regex(named),
            title: regex(title),
            needed: regex(needed),
            others: regex(others),
            beside: regex(beside),
        }
    }

    fn read(&self, title: &str, target: &str) -> Need {
        static FORM: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new("※?기관확인필요|해당없음|주민등록|고등교육법|취업(?:역량|연계|지원)")
                .expect("static pattern compiles")
        });
        static EXCLUDED: LazyLock<Regex> =
            LazyLock::new(|| Regex::new("[^\n.]*제외[^\n.]*").expect("static pattern compiles"));
        let whole = FORM.replace_all(target, "");
        let lead: String = EXCLUDED
            .replace_all(&whole, "")
            .split('\n')
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
            .chars()
            .take(120)
            .collect();
        let named = self.named.is_match(&lead);
        let titled = self.title.is_match(title);
        if !named && !titled {
            return Need::No;
        }
        let needed = [title, &lead, target]
            .iter()
            .any(|text| self.needed.is_match(text));
        if named && needed && !self.others.is_match(&whole) {
            return Need::Only;
        }
        let beside = lead
            .split([',', '·', 'ㆍ', '・', '○', '-', '/', '\n'])
            .flat_map(|item| item.split("또는"))
            .flat_map(|item| item.split("혹은"))
            .flat_map(|item| item.split('및'))
            .any(|item| {
                self.beside.is_match(item)
                    && !self.named.is_match(item)
                    && !item.contains("자녀")
                    && !item.contains("학교")
            });
        if !titled && beside {
            Need::No
        } else {
            Need::Named
        }
    }
}

impl States {
    pub fn read(title: &str, target: &str) -> Self {
        static WORDS: LazyLock<[Words; 3]> = LazyLock::new(|| {
            [
                [
                    "대학(?:교|원|\\(원\\))?(?:생|재학)|재학생|재학중|재학하는|휴학생",
                    "대학(?:원|\\(원\\))?생|재학생|휴학생|장학|등록금|학자금",
                    "대학|휴학|석사|박사|등록금|학자금|고등교육법",
                    "입학|신입생|편입|합격|졸업|수료|진학|자녀|부모|부또는모|보호자|가구|가정|취업|구직\
                     |청년|근로자|재직|노동자|직장인|[시도군구국]민|일반인|누구나|교직원|교원|교사\
                     |강사|전문가|종사자|유공자|예술인|아동|청소년|고교|고등|중학|초등|초.?중|중.?고\
                     |학교밖|단체|창업|연구원|[0-9]세|성인|군인|장병|농업|어업|지망생|어르신|학점은행",
                    "누구나|청년|직장인|근로자|취업준비생|미취업|일반인|[시도군구]민|주민|성인|신혼|고령자",
                ],
                [
                    "재직중|재직하[는고]|재직자|근무중|근무하[는고]",
                    "재직자|재직청년|근로자|직장인|노동자|장기근속|계약학과",
                    "",
                    "구직|미취업|실업|실직|퇴직|이직|퇴사|산재|재해|취업|채용|학생|재학|창업|자영업\
                     |소상공인|프리랜서|예술인|특수|누구나|자녀|유족|가구|가정|배우자|사업주|사업장\
                     |경력|했던|이력|[시도군구]민|거주하|거주자|부모|군인|농업|농가|기관|단체|회원",
                    "구직|미취업|실업|실직|프리랜서|자영업|[시도군구]민|주민|청년|누구나|학생",
                ],
                [
                    "미취업|실업자|실직자|무직|구직자|구직중|취업준비생|실업상태|구직청년",
                    "미취업|실업자|실직자|실업급여|구직자|구직청년|취업준비|취준",
                    "미취업|실업|실직|무직",
                    "재직|근로자|취업초기|이직|창업|재학|학생|단시간|저임금|취업한|취업후|채용한|기업\
                     |사업주|소상공인|자영업|가구|가정|고용보험|취업자|예정|누구나|아르바이트|저소득\
                     |취약|미취업[가-힣]{0,4}등|어르신|노인|청소년|이탈|쉼터",
                    "재직|근로자|직장인|[시도군구]민|주민|누구나|창업|학생|저소득|취약|수급|차상위",
                ],
            ]
            .map(Words::new)
        });
        static BUSINESS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
            [
                "소상공인|자영업자|사업자|창업기업|벤처기업|스타트업|중소기업|기업(?:지원|육성|보증|인증|세제)",
                "근로자|노동자|재직|취업|인턴|면접|구직|일자리|근속|교육|체험|훈련|복지|장학|학자금|예비|사업자등록",
            ]
            .map(|pattern| Regex::new(pattern).expect("static pattern compiles"))
        });
        static EARNINGS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new("(?:근로|사업)소득[^\n.]{0,20}이있는").expect("static pattern compiles")
        });
        let title = squash(title);
        let target: String = target
            .chars()
            .filter(|c| *c == '\n' || !c.is_whitespace())
            .collect();
        let [student, worker, jobless] = &*WORDS;
        let [business, person] = &*BUSINESS;
        Self {
            student: student.read(&title, &target),
            worker: worker.read(&title, &target),
            jobless: jobless.read(&title, &target),
            business: if business.is_match(&title) && !person.is_match(&title) {
                Need::Named
            } else {
                Need::No
            },
            earnings: EARNINGS.is_match(&target),
        }
    }

    /// Whether the row asks for earnings and the answers name none: looking
    /// for work, or studying without a job beside it.
    pub fn lacks_earnings(&self, enrollment: Option<&str>, employment: Option<&str>) -> bool {
        self.earnings
            && match employment {
                Some("unemployed" | "preparing") => true,
                Some("employed" | "new_hire" | "self_employed") => false,
                _ => matches!(
                    enrollment,
                    Some("enrolled" | "on_leave" | "research_student")
                ),
            }
    }

    /// What the answers say of the states a row asks for: `Fail` when one
    /// contradicts the only state it names, `Unknown` when one contradicts a
    /// state it names among others, `None` when they contradict nothing.
    pub fn verdict(
        &self,
        enrollment: Option<&str>,
        employment: Option<&str>,
    ) -> Option<RuleVerdict> {
        let no_student = matches!(
            enrollment.and_then(crate::canonical_enrollment_status),
            Some("graduated" | crate::NOT_STUDENT)
        );
        // (the need, contradicted, surely contradicted)
        let looking = matches!(employment, Some("unemployed" | "preparing"));
        let hired = matches!(employment, Some("employed" | "new_hire"));
        let own_business = employment == Some("self_employed");
        [
            (self.student, no_student, no_student),
            (self.worker, employment.is_some() && !hired, looking),
            (self.jobless, hired || own_business, hired),
            (self.business, employment.is_some() && !own_business, false),
        ]
        .into_iter()
        .filter(|(need, against, _)| *against && *need != Need::No)
        .map(|(need, _, surely)| {
            if need == Need::Only && surely {
                RuleVerdict::Fail
            } else {
                RuleVerdict::Unknown
            }
        })
        .max_by_key(|verdict| *verdict == RuleVerdict::Fail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 8c988e07; 43b0b534 names earners and asks for no earnings.
    #[test]
    fn earnings_asked_for_are_missing_without_work() {
        let credit = States::read(
            "근로·자녀장려금",
            "○ 신청요건을 모두 충족하는 근로소득, 사업소득 또는 종교인소득이 있는 가구로써",
        );
        assert!(credit.lacks_earnings(None, Some("unemployed")));
        assert!(credit.lacks_earnings(Some("enrolled"), None));
        assert!(!credit.lacks_earnings(Some("enrolled"), Some("employed")));
        assert!(!credit.lacks_earnings(None, None));
        let hospital = States::read(
            "충청남도 입원 생활비 지원",
            "국민건강보험 지역가입 자격의 자 - (근로소득자) 입원",
        );
        assert!(!hospital.lacks_earnings(None, Some("unemployed")));
    }

    /// Real rows, by the first characters of their ids.
    #[test]
    fn a_text_that_names_one_state_is_a_condition() {
        let graduate = |title, target| States::read(title, target).verdict(Some("graduated"), None);
        for (want, title, target) in [
            // f5829f75, 32e000bf, 4a65a190, caa4c3a6
            (Some(RuleVerdict::Fail), "국가장학금(Ⅰ, Ⅱ유형)", "대한민국 국적을 소지한 국내 대학의 학자금 지원 9구간 이하 대학생 중 최소한의 성적 및 이수학점 기준을 충족하는 경우에 지원합니다."),
            (Some(RuleVerdict::Fail), "전문기술인재장학금", "고등교육법 제2조 제4호에 해당하는 전문대학, 사업 참여대학 재학생 중 취업 역량 개발 노력과 성취가 우수한 학생을 대상으로 지원합니다."),
            (Some(RuleVerdict::Fail), "대학생 전공교재비 지원", "○ 생계,의료급여 수급자 중 대학 재학생"),
            (Some(RuleVerdict::Fail), "푸른등대 기부장학금 지원", "○ 대한민국 국적 소유자\n○ 국내 4년제(대학원생 포함) 및 전문대학교 재학생 등"),
            // 515c75c9, e7511fb7: entrants, graduates of the year. A title alone.
            (Some(RuleVerdict::Unknown), "대학생 근로장학금 지원", "대한민국 국적을 소지한 사업 참여대학의 재학생을 대상으로 합니다. (입학예정자 포함)"),
            (Some(RuleVerdict::Unknown), "이공계 우수학생 국가장학금", ""),
            // 3e3be70d: the parent is the member.
            (Some(RuleVerdict::Unknown), "새마을지도자 자녀 장학금", "새마을 봉사경력 2년 이상 지도자의 대학생 자녀"),
            // baa45bfc, cfa1494c, 8647e6d8: one group beside others.
            (None, "행복주택 공급", "대학생, 청년(19~39세 등), (예비)신혼부부, 한부모가족, 고령자(65세 이상)를 대상으로 지원합니다."),
            (None, "서초구 마음건강검진 및 상담지원사업", "○ 만19세이상 서초구민\n○ 서초구 직장인(서울시민)\n○ 서울구 관내 대학생"),
            (None, "국민내일배움카드", "○ 국민 누구나\n○ 지원제외 대상\n① 공무원, 사립학교 교직원\n② 졸업까지 수업연한이 2년이 초과하여 남은 대학생"),
        ] {
            assert_eq!(graduate(title, target), want, "{title}");
            let same = States::read(title, target);
            assert_eq!(same.verdict(Some("not_student"), None), want, "{title}");
            assert_eq!(same.verdict(Some("enrolled"), None), None, "{title}");
            assert_eq!(same.verdict(None, None), None, "{title}");
        }
        let job = |title, target, answer| States::read(title, target).verdict(None, Some(answer));
        // fdd35f7f, 879ef0bd; 01624fe8 asks for a degree course too.
        let work = "관내 중소·중견기업에 주30시간 이상 근무하고, 3개월 이상 근무중인 만 19세~39세 미혼 청년";
        assert_eq!(
            job("청년근로자 사랑채움 사업", work, "unemployed"),
            Some(RuleVerdict::Fail)
        );
        assert_eq!(
            job("청년근로자 사랑채움 사업", work, "other"),
            Some(RuleVerdict::Unknown)
        );
        assert_eq!(job("청년근로자 사랑채움 사업", work, "employed"), None);
        // 5256fe4b: whoever was dismissed.
        assert_eq!(
            job(
                "도산 대지급금 지급",
                "도산사업장의 퇴직근로자",
                "unemployed"
            ),
            None
        );
        // d130372c, 0be408fc-like
        let young = "중랑구 거주 19~39세 미취업 청년(1988년∼2008년생)";
        let exam = "중랑 미취업 청년 자격증 응시료 지원";
        assert_eq!(job(exam, young, "employed"), Some(RuleVerdict::Fail));
        assert_eq!(
            job(exam, young, "self_employed"),
            Some(RuleVerdict::Unknown)
        );
        assert_eq!(job(exam, young, "unemployed"), None);
        // 687e5601, 2ae3db93, 4596e785
        assert_eq!(
            job("신산업 분야 창업기업 세제 지원", "", "employed"),
            Some(RuleVerdict::Unknown)
        );
        assert_eq!(
            job("신산업 분야 창업기업 세제 지원", "", "self_employed"),
            None
        );
        assert_eq!(
            job(
                "글로벌 광고인재 육성",
                "○ 대학생, 취업준비생, 재직자 등",
                "unemployed"
            ),
            None
        );
    }
}
