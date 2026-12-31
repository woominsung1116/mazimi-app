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
    /// The only state the text names, with those about to enter it
    /// ("재학생 (입학예정자 포함)").
    AndEntrants,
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
    /// Its workers may have left the job or not been paid for it
    /// ("체불근로자", "퇴직자"): having none now is no answer against it.
    pub former_workers: bool,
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

/// The beginning of a text on who a row is for, without whom it leaves out.
fn lead(target: &str) -> String {
    static EXCLUDED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("[^\n.]*제외[^\n.]*").expect("static pattern compiles"));
    EXCLUDED
        .replace_all(target, "")
        .split('\n')
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
        .chars()
        .take(120)
        .collect()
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
        static ENTRANTS: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"\(?(?:입학예정자?|신입생)(?:도|를|을)?포함\)?")
                .expect("static pattern compiles")
        });
        let whole = FORM.replace_all(target, "");
        let lead = lead(&whole);
        let named = self.named.is_match(&lead);
        let titled = self.title.is_match(title);
        if !named && !titled {
            return Need::No;
        }
        let needed = [title, &lead, target]
            .iter()
            .any(|text| self.needed.is_match(text));
        if named && needed {
            if !self.others.is_match(&whole) {
                return Need::Only;
            }
            if !self.others.is_match(&ENTRANTS.replace_all(&whole, "")) {
                return Need::AndEntrants;
            }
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
                    "재직중|재직하[는고]|재직자|근무중|근무하[는고]|기업체?(?:실무자|현장교사)",
                    "재직자|재직청년|(?:^|[^미])취업청년|근로자|직장인|노동자|장기근속|근속장려|계약학과",
                    "",
                    "구직|미취업|실업|실직|퇴직|이직|퇴사|산재|재해|취업|채용|학생|재학|창업|자영업\
                     |소상공인|프리랜서|예술인|특수|누구나|자녀|유족|가구|가정|배우자|사업주|사업장\
                     |경력|했던|이력|현장교사|[시도군구]민|거주하|거주자|부모|군인|농업|농가|기관|단체|회원",
                    "구직|미취업|실업|실직|프리랜서|자영업|[시도군구]민|주민|청년|누구나|학생",
                ],
                [
                    "미취업|실업자|실직자|무직|구직자|구직중|취업준비생|실업상태|구직청년\
                     |구직활동(?:비|수당)",
                    "미취업|실업자|실직자|실업급여|구직자|구직청년|취업준비|취준|구직활동(?:비|수당)",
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
        // A job as a labelled condition ("(재직요건) … 재직중인 자"), but not one
        // that somebody may still be hired into or that their own work meets.
        static JOB_REQUIRED: LazyLock<[Regex; 2]> = LazyLock::new(|| {
            ["재직요건", "취업|채용|자영업|프리랜서"]
                .map(|pattern| Regex::new(pattern).expect("static pattern compiles"))
        });
        static LEFT_WORK: LazyLock<Regex> = LazyLock::new(|| {
            // "퇴직하지 않은" and "퇴직하기 전" are about who still works.
            Regex::new("체불(?:임금피해)?근로자|퇴직(?:근로)?자|퇴직(?:한|하(?:고|였|여|거나|면))")
                .expect("static pattern compiles")
        });
        let title = squash(title);
        let target: String = target
            .chars()
            .filter(|c| *c == '\n' || !c.is_whitespace())
            .collect();
        let [job_required, other_work] = &*JOB_REQUIRED;
        let [student, worker, jobless] = &*WORDS;
        let [business, person] = &*BUSINESS;
        let worker = match worker.read(&title, &target) {
            _ if job_required.is_match(&target) && !other_work.is_match(&target) => Need::Only,
            need => need,
        };
        // Paying a student loan back for people in work names no student.
        let repaid = worker != Need::No && title.contains("학자금") && title.contains("상환");
        Self {
            student: student.read(if repaid { "" } else { &title }, &target),
            worker,
            jobless: jobless.read(&title, &target),
            // Who plans a business has no answer that says so.
            business: if business.is_match(&title)
                && !person.is_match(&title)
                && !names_founder(&target)
            {
                Need::Named
            } else {
                Need::No
            },
            earnings: EARNINGS.is_match(&target),
            former_workers: worker == Need::Named
                && (LEFT_WORK.is_match(&title) || LEFT_WORK.is_match(&lead(&target))),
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

    /// Whether the row asks for a state the answers say nothing of.
    pub fn unanswered(&self, enrollment: Option<&str>, employment: Option<&str>) -> bool {
        self.work_unanswered(employment) || enrollment.is_none() && self.student != Need::No
    }

    /// Whether the row asks for a work state the answers say nothing of.
    pub fn work_unanswered(&self, employment: Option<&str>) -> bool {
        employment.is_none()
            && [self.worker, self.jobless, self.business]
                .iter()
                .any(|need| *need != Need::No)
    }

    /// Whether all that the answers say against the row is that they have no
    /// job, and it is for people who may have lost it.
    pub fn only_lacks_a_former_job(
        &self,
        enrollment: Option<&str>,
        employment: Option<&str>,
    ) -> bool {
        self.former_workers
            && matches!(employment, Some("unemployed" | "preparing"))
            && Self {
                worker: Need::No,
                ..*self
            }
            .verdict(enrollment, employment)
            .is_none()
    }

    /// Whether whoever studies at a university now meets the row and nobody
    /// else does.
    pub fn for_students(&self) -> bool {
        matches!(self.student, Need::Only | Need::AndEntrants)
            && self.worker == Need::No
            && self.jobless == Need::No
    }

    /// The profile field whose answer confirms the only state the text names:
    /// what fails the row for whoever is not in it is met by whoever is. A
    /// job never is: each row that asks for one says where or as what
    /// ("관내 중소기업에 근무", "보육교직원"), and no answer does.
    /// `student`: at a university now.
    pub fn confirmed(&self, student: bool, employment: Option<&str>) -> Option<&'static str> {
        let jobless = matches!(employment, Some("unemployed" | "preparing"));
        if self.worker != Need::No {
            None
        } else if matches!(self.student, Need::Only | Need::AndEntrants)
            && student
            && self.jobless == Need::No
        {
            Some("enrollment_status")
        } else if self.jobless == Need::Only && jobless && (self.student == Need::No || student) {
            Some("employment_status")
        } else {
            None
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

/// A family a title names as the one a row is for, which the profile asks
/// about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Newlywed,
    SingleParent,
    /// Who lives in or leaves a home for single parents: not every one does.
    SingleParentHome,
}

pub(crate) const NEWLYWED: &str = "신혼(?:부부|가구|가정)";
pub(crate) const SINGLE_PARENT: &str = "한부모";

impl Family {
    /// Whether a title names newlyweds alone, who are about to marry among
    /// them ("신혼(예비)부부"): [`Self::read`] without that word.
    pub fn names_newlyweds(title: &str) -> bool {
        Self::read(&title.replace("예비", "")) == Some(Self::Newlywed)
    }

    /// The family of a title that names nobody beside it ("신혼부부 및 청년").
    /// What stands in brackets says of what or where ("(매입,전세)"), unless
    /// it names another group ("(조손가정수당)").
    pub fn read(title: &str) -> Option<Self> {
        static WORDS: LazyLock<[Regex; 6]> = LazyLock::new(|| {
            [
                r"\([^)]*\)|\[[^\]]*\]",
                NEWLYWED,
                SINGLE_PARENT,
                "[·ㆍ・,/&]|및|등(?:주택|의|을|에)|또는|청년(?:과|신혼부부청년)|부부청년",
                "다자녀|출산|신생아|임신|임산부|임부|미혼|맞벌이|다문화|조손|노인|장애|취약계층",
                "시설|퇴소|입소",
            ]
            .map(|pattern| Regex::new(pattern).expect("static pattern compiles"))
        });
        let [brackets, newlywed, single_parent, others, group, home] = &*WORDS;
        // Who is about to marry has no answer that says so.
        if title.contains("예비") {
            return None;
        }
        let whole = squash(title);
        let title = squash(&brackets.replace_all(title, ""));
        if others.is_match(&title) || group.is_match(&whole) {
            return None;
        }
        match (newlywed.is_match(&title), single_parent.is_match(&title)) {
            (true, false) => Some(Self::Newlywed),
            (false, true) if home.is_match(&title) => Some(Self::SingleParentHome),
            (false, true) => Some(Self::SingleParent),
            _ => None,
        }
    }

    /// Whether the answers put somebody in it. A "no" is about today: who is
    /// not married may be about to.
    pub fn verdict(
        self,
        marital: Option<&str>,
        newlywed: Option<bool>,
        children: Option<i32>,
    ) -> RuleVerdict {
        match (self, marital) {
            (Self::Newlywed, Some("unmarried"))
            | (Self::SingleParent | Self::SingleParentHome, Some("married")) => RuleVerdict::Fail,
            (Self::Newlywed, Some("married")) => match newlywed {
                Some(true) => RuleVerdict::Pass,
                Some(false) => RuleVerdict::Fail,
                None => RuleVerdict::Unknown,
            },
            (_, Some("unmarried")) => match children {
                Some(0) => RuleVerdict::Fail,
                Some(_) if self == Self::SingleParent => RuleVerdict::Pass,
                _ => RuleVerdict::Unknown,
            },
            _ => RuleVerdict::Unknown,
        }
    }

    /// The field a source's own code for the family is read by.
    pub fn field(self) -> &'static str {
        match self {
            Self::Newlywed => "newlywed",
            Self::SingleParent | Self::SingleParentHome => "target_group",
        }
    }
}

/// The words for somebody who plans a business.
static FOUNDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        "창업(?:을)?(?:희망|준비|예정|하려는|하고자)|예비[^가-힣]{0,2}(?:창업(?:자|가|기업)?|1인)\
         |등록할예정",
    )
    .expect("static pattern compiles")
});

/// Whether a text (no spaces) names somebody who plans a business.
fn names_founder(text: &str) -> bool {
    FOUNDER.is_match(text)
        || crate::youth_fit::PRE_FOUNDER_WORDS
            .iter()
            .any(|word| text.contains(word))
}

/// Whom a row names, where its source says that a business or an institution
/// applies. The source says so of rows for would-be founders, patients or
/// artists too, so it closes a row only with a text that agrees.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Named {
    /// Somebody who applies for themselves or before they have a business, or
    /// no text to read it from.
    #[default]
    Person,
    /// Businesses, which somebody self-employed may run.
    Owner,
    /// Institutions, facilities and public bodies alone.
    Institution,
}

impl Named {
    pub fn read(title: &str, summary: &str, target: &str) -> Self {
        static PATTERNS: LazyLock<[Regex; 6]> = LazyLock::new(|| {
            [
                // Who is left out is not who is named.
                "[^\n.○※,(]*(?:제외|불가|아닌)[^\n.○※,)]*",
                // Whom a business hires, and the count of its staff.
                "고용|채용|사업주|종업원|상시",
                "(?:청년|청소년|학생|[초중고]교생|근로자|노동자|종사자|예술인|농업인|농민|농가\
                 |어업인|임업인|주민|시민|도민|군민|구민|국민|일반인|소비자|노인|어르신|장애인\
                 |아동|어린이|유아|여성|임산부|환자|유족|유공자|수급자|구직자|실업자|취업자|퇴직자\
                 |졸업자|졸업생|교사|교원|군인|장병|가구|가정|가족|이민자|피해자|채무자|완료자\
                 |확정자|종결자|미변제자|신청자|희망자|참여자|수료자|취약계층|차상위계층|개인)\
                 (?:등)?(?:$|[^가-힣]|및|과|와|또는|으로|중|이거나|이면|을대상|를대상|에게|대상)\
                 |누구나",
                "[는은한된인할](?:자|사람|분)(?:$|[^가-힣]|로서|으로서)",
                "기업|사업자|사업장|업소|업체|법인|단체|기관|시설|소상공인|센터|학교|대학|조합\
                 |협회|병원|지자체|자치단체|어린이집|유치원|위원회|대표|영업|경영|운영|설치|부동산\
                 |공사|시공|제조|생산자",
                "소상공인|자영업|1인|개인사업|개인기업|기업|사업자|사업주|업소|업체|대표|창업자\
                 |경영자|상인",
            ]
            .map(|pattern| Regex::new(pattern).expect("static pattern compiles"))
        });
        let [left_out, staff, person, someone, institution, owner] = &*PATTERNS;
        let [title, summary, target] = [title, summary, target].map(|text| {
            let text: String = text
                .chars()
                .filter(|c| *c == '\n' || !c.is_whitespace())
                .collect();
            left_out.replace_all(&text, "").into_owned()
        });
        let read = target.chars().any(char::is_alphanumeric);
        let names_person = target
            .split(['\n', '○', '※', '•', '▸'])
            .filter(|line| !staff.is_match(line))
            .any(|line| {
                person.is_match(line) || someone.is_match(line) && !institution.is_match(line)
            });
        if !read
            || names_person
            || [&title, &summary, &target]
                .into_iter()
                .any(|text| names_founder(text))
        {
            Self::Person
        } else if owner.is_match(&target) || owner.is_match(&title) {
            Self::Owner
        } else {
            Self::Institution
        }
    }

    /// Whether an item of the sentence on who the row is for is a business one
    /// person runs, of whatever trade: "소상공인, 예비창업자, 중소기업". A firm
    /// of one trade or size ("수출 중소기업") leaves that to check.
    pub fn names_owner(target: &str) -> bool {
        static OWNER: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(
                "^[^가-힣0-9]*(?:소상공인|자영업자|개인사업자|1인(?:창조)?기업)[^가-힣]*$\
                 |상시근로자없이사업을영위하는자",
            )
            .expect("static pattern compiles")
        });
        target
            .split(['\n', ',', '·', '○', '※'])
            .flat_map(|item| item.split('및'))
            .any(|item| {
                let item: String = item.chars().filter(|c| !c.is_whitespace()).collect();
                OWNER.is_match(&item)
            })
    }

    /// Whether the answer about work leaves nobody the row names whom the
    /// user could be.
    pub fn excludes(self, employment: Option<&str>) -> bool {
        match self {
            Self::Person => false,
            Self::Owner => employment.is_some_and(|work| work != "self_employed"),
            Self::Institution => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// f5829f75, d2294062, 5128231a, 257d45c8, fa82287d, 5d7c2cee, 288b1fc0,
    /// 52c6c22f, 9f24ca91, 10dfdcf6, a3915c7e, d0fed97a.
    #[test]
    fn a_state_or_family_named_alone_is_confirmed_or_denied_by_the_answers() {
        let award = States::read(
            "국가장학금(Ⅰ, Ⅱ유형)",
            "대한민국 국적을 소지한 국내 대학의 학자금 지원 9구간 이하 대학생 중 최소한의 성적 및 \
             이수학점 기준을 충족하는 경우에 지원합니다.",
        );
        assert_eq!(award.confirmed(true, None), Some("enrollment_status"));
        assert_eq!(award.confirmed(false, Some("employed")), None);
        // 515c75c9: whoever studies there meets it, entrants or not. A row for
        // entrants alone is another matter.
        let work = States::read(
            "대학생 근로장학금 지원",
            "대한민국 국적을 소지한 사업 참여대학의 재학생을 대상으로 합니다. (입학예정자 포함)",
        );
        assert_eq!(work.confirmed(true, None), Some("enrollment_status"));
        assert_eq!(work.confirmed(false, None), None);
        let entrants = States::read("입학 장학금", "대학생 중 신입생");
        assert_eq!(entrants.confirmed(true, None), None);
        // Students beside others: being one of them confirms nothing alone.
        let homes = States::read("행복주택 공급", "대학생, 청년(19~39세 등), 고령자");
        assert_eq!(homes.confirmed(true, None), None);
        // A job says nothing of where or as what.
        for (title, target) in [
            (
                "청년근로자 사랑채움",
                "○ 경북도내 중소,중견기업에 근무 중인 19세 ~ 39세 미혼 청년",
            ),
            (
                "보육교직원 여름휴가비 지원",
                "○ 지원대상: 7월 10일 현재 근무하고 있는 보육교직원",
            ),
        ] {
            let staff = States::read(title, target);
            assert_eq!(staff.worker, Need::Only, "{title}");
            assert_eq!(staff.confirmed(false, Some("employed")), None, "{title}");
        }
        let looking = States::read("청년 면접정장 대여", "미취업 청년");
        assert_eq!(
            looking.confirmed(false, Some("unemployed")),
            Some("employment_status")
        );
        // Who needs both a job and a place at a university.
        let both = States::read(
            "고졸 후학습자 장학생 지원",
            "(재직요건) 선발학기 심사개시일 기준 산업체 재직기간이 2년 이상이며, 현재 재단이 인정하는 \
             기업체에 재직 중인 자",
        );
        assert_eq!(both.confirmed(false, Some("employed")), None);
        assert_eq!(both.confirmed(true, None), None);
        assert_eq!(both.confirmed(true, Some("employed")), None);

        for (title, want) in [
            (
                "신혼부부 주택(매입,전세)자금 대출이자 지원",
                Some(Family::Newlywed),
            ),
            (
                "경상북도 신혼부부 임차보증금 이자지원",
                Some(Family::Newlywed),
            ),
            ("한부모가족 아동양육비 지원", Some(Family::SingleParent)),
            ("한부모가족 임대주택 특별공급", Some(Family::SingleParent)),
            (
                "한부모가족 복지시설 퇴소자 자립 지원",
                Some(Family::SingleParentHome),
            ),
            ("저소득 한부모가족 자립지원(조손가정수당)", None),
            ("전북특별자치도 신혼부부 및 청년 임대보증금 지원사업", None),
            (
                "완주군 청년·신혼부부·다자녀가구 주택전세자금 대출이자 지원사업",
                None,
            ),
            ("익산시 신혼부부 청년 주택구입 대출이자 지원사업", None),
            ("예비신혼부부 무료검사 및 영양제 지원", None),
            (
                "거제시 신혼부부·미혼모부 주택 전세자금 대출이자 지원 사업",
                None,
            ),
            ("청년 월세 지원", None),
        ] {
            assert_eq!(Family::read(title), want, "{title}");
        }
        use RuleVerdict::{Fail, Pass, Unknown};
        for (family, marital, newlywed, children, want) in [
            (Family::Newlywed, Some("married"), Some(true), None, Pass),
            (
                Family::Newlywed,
                Some("married"),
                Some(false),
                Some(3),
                Fail,
            ),
            (Family::Newlywed, Some("married"), None, None, Unknown),
            (Family::Newlywed, Some("unmarried"), None, None, Fail),
            (Family::Newlywed, None, None, None, Unknown),
            (Family::SingleParent, Some("married"), None, Some(2), Fail),
            (Family::SingleParent, Some("unmarried"), None, Some(1), Pass),
            (Family::SingleParent, Some("unmarried"), None, Some(0), Fail),
            (Family::SingleParent, Some("unmarried"), None, None, Unknown),
            (Family::SingleParent, None, None, Some(1), Unknown),
            (
                Family::SingleParentHome,
                Some("unmarried"),
                None,
                Some(1),
                Unknown,
            ),
            (
                Family::SingleParentHome,
                Some("married"),
                None,
                Some(1),
                Fail,
            ),
        ] {
            assert_eq!(family.verdict(marital, newlywed, children), want);
        }
    }

    /// Rows whose source says that a business or an institution applies.
    #[test]
    fn a_row_of_businesses_excludes_only_whom_its_text_leaves_out() {
        let read = |title, target| Named::read(title, "", target);
        for (title, target) in [
            // 1fd812f3, 27e5d135, a3a0b5b5, 53c37439, 84bdac04, a8de6ad8
            ("예비창업패키지", "예비창업자"),
            ("창업존 운영", "예비창업자 및 창업 7년 이내 기업"),
            (
                "1인 창조기업 지원센터",
                "○ 상시근로자 없이 사업을 영위하는 자\n - (예비) 1인 창조기업",
            ),
            (
                "채무조정완료자 보증",
                "○ 채무조정완료자\n - 파산·면책확정자",
            ),
            ("소비자 집단분쟁조정", "○ 소비자\n○ 사업자\n○ 한국소비자원"),
            (
                "재창업 재기지원 보증",
                "○ 채무조정 신청자로서 사업자등록을 하였거나 등록할 예정인 자",
            ),
            // d3bafdbf, e2edd86f, 4d38ed41
            (
                "치매검진비 지원",
                "○ 치매 의심증상이 뚜렷한 자\n○ 연령기준을 충족한 자",
            ),
            ("인천예술인 상담창구", "- 피해가 발생한 예술인 및 단체"),
            ("수능이후 고3학생 프로그램 지원", "고성군 관내 고3학생"),
            // The bracket leaves out, not the line it stands in.
            ("혁신인재 육성", "○ 예비창업자가 있는 대학(개인 신청 불가)"),
            // Nothing to read.
            ("상권 지원", ""),
        ] {
            assert_eq!(read(title, target), Named::Person, "{title}");
        }
        for (title, target) in [
            // 0c438fa1, 07660569, cced103e, 71980f63
            (
                "스포츠 액셀러레이팅 프로그램 지원(창업투자지원)",
                "창업 7년 미만 기업 중 역량 강화를 희망하는 기업\n* 예비창업자 지원 불가",
            ),
            (
                "중장년 채용장려금 지원",
                "○ 신중년 구직자를 고용하여 5개월 간 고용유지한 도내 중소, 중견 기업",
            ),
            ("창업도약패키지", "창업 3년 초과 7년 이내 기업"),
            ("장애인기업 MAS 컨설팅 및 등록 지원", "○ 장애인기업"),
        ] {
            assert_eq!(read(title, target), Named::Owner, "{title}");
        }
        // 3b07e832, 7415605c
        for (title, target) in [
            ("지역아동센터 냉난방비 지원", "목포시 지역아동센터"),
            (
                "노인복지시설 지방세 감면",
                "○ 노인복지법에 따른 노인복지시설",
            ),
        ] {
            assert_eq!(read(title, target), Named::Institution, "{title}");
        }
        assert!(Named::Owner.excludes(Some("unemployed")));
        assert!(!Named::Owner.excludes(Some("self_employed")));
        assert!(!Named::Owner.excludes(None));
    }

    /// a3a0b5b5, 8f64d5b4, 1a6b850a.
    #[test]
    fn a_planned_business_contradicts_no_answer_and_is_no_running_one() {
        let centre = "○ 상시근로자 없이 사업을 영위하는 자\n - (예비) 1인 창조기업";
        let clinic = "○ 1357중소기업통합콜센터\n - 소상공인, 예비창업자, 중소기업, 벤처기업";
        for (title, target, owner) in [
            ("1인 창조기업 지원센터", centre, true),
            ("소상공인 원스톱기업애로종합지원", clinic, true),
            ("스타트업 온라인 법률지원", "○ 예비 창업자", false),
        ] {
            for work in ["unemployed", "employed", "self_employed"] {
                let states = States::read(title, target);
                assert_eq!(states.verdict(None, Some(work)), None, "{title} {work}");
            }
            assert_eq!(Named::names_owner(target), owner, "{title}");
        }
        // 0e6edd40, 5c7841f9-like, d216a26f
        for target in [
            "중소기업",
            "○ LPG충전사업자, 도시가스사업자",
            "법에 따라 설립된 소상공인연합회",
        ] {
            assert!(!Named::names_owner(target), "{target}");
        }
    }

    /// 23d10fb8, 001ddd80.
    #[test]
    fn a_loan_repaid_for_people_in_work_is_no_benefit_for_students() {
        let read = |title, target, enrollment, work| {
            States::read(title, target).verdict(Some(enrollment), Some(work))
        };
        let hired = "지역 중소기업 취업청년 학자금대출 상환지원 사업";
        let text = "지역 중소기업에 취업한 청년의 학자금 대출 상환금 지원을 통해 경제적 부담 경감";
        assert_eq!(read(hired, text, "graduated", "employed"), None);
        assert_eq!(
            read(hired, text, "graduated", "unemployed"),
            Some(RuleVerdict::Unknown)
        );
        let student = "세종시 거주 1년 이상 대학생";
        assert!(read("학자금 원금상환 지원", student, "graduated", "employed").is_some());
        assert_eq!(States::read("미취업청년 응시료", "").worker, Need::No);
    }

    /// 98289b30, bce8f146, 170fb2ac; 88d83606 needs an accident nobody told
    /// of, 72cadc92 insures who works now.
    #[test]
    fn who_left_a_job_or_was_not_paid_for_it_needs_none_now() {
        for (title, target, open) in [
            (
                "체불근로자 대지급금 지급",
                "다음 각 호의 요건을 갖춘 근로자\n○ 도산대지급금 <퇴직자>",
                true,
            ),
            ("간이 대지급금 지급", "도산사업장 외 사업장 재직, 퇴직근로자", true),
            (
                "건설근로자 퇴직공제금 지급",
                "1. 퇴직공제 적립일수 252일 이상인 건설근로자가 건설업에서 퇴직하거나 만 60세에 이른 경우",
                true,
            ),
            ("산재근로자 생활안정자금 융자", "○ 다음에 해당하는 자", false),
            ("근로자 휴가 지원", "퇴직하지 않은 근로자", false),
            ("근로자 휴가 지원", "퇴직하기 전의 근로자", false),
            ("근로자 휴가 지원", "임금 체불이 없는 사업장의 근로자", false),
            ("플랫폼 배달노동자 산재보험 지원", "", false),
            ("근로자 휴가 지원", "중소기업 근로자\n(퇴직자 제외)", false),
        ] {
            let states = States::read(title, target);
            let lacks = |work| states.only_lacks_a_former_job(None, Some(work));
            let against = states.verdict(None, Some("unemployed")).is_some();
            assert_eq!(!against || lacks("unemployed"), open, "{title}");
            assert!(!lacks("employed") && !lacks("self_employed"), "{title}");
            assert_eq!(states.verdict(None, Some("employed")), None, "{title}");
        }
    }

    /// 01624fe8, df87879c, 08dac48c; 18209b5f pays whoever is hired later.
    #[test]
    fn a_job_a_text_requires_is_a_condition() {
        let read = |title, target, work| States::read(title, target).verdict(None, Some(work));
        let degree = "- (최종학력) 고등학교 졸업자\n- (재직요건) 산업체 재직기간이 2년 이상이며, 현재 지원대상 기업에 재직중인 자\n- (성적) 직전 학기 성적이 100점 만점에 70점 이상일 경우 (전문학사 취득 전 재직경력이 2년 이상)";
        let title = "고졸 후학습자 장학금 (희망사다리Ⅱ유형)";
        assert_eq!(read(title, degree, "unemployed"), Some(RuleVerdict::Fail));
        assert_eq!(
            read(title, degree, "self_employed"),
            Some(RuleVerdict::Unknown)
        );
        assert_eq!(read(title, degree, "employed"), None);
        let trade = "□ 교육대상 : 수출입 등 무역 관련 기업 실무자";
        let title = "FTA 전문인력 양성을 위한 교육 제공";
        assert_eq!(read(title, trade, "preparing"), Some(RuleVerdict::Fail));
        assert_eq!(read(title, trade, "employed"), None);
        let teacher = "직업계고 현장실습생을 지도한 기업현장교사를 대상으로 지원합니다.";
        assert_eq!(
            read("현장실습 기업현장교육 지원", teacher, "unemployed"),
            Some(RuleVerdict::Unknown)
        );
        // ad4690fb
        let own = "근로자, 1인 자영업자 중 요건 해당자 (재직요건) 소속 사업장에 3개월 이상 근로";
        assert_eq!(read("생활안정자금(융자)", own, "self_employed"), None);
        let hired = "(3) 재직요건 : 중소·중견 기업에 취업(재직)이 확인된 자";
        assert_eq!(read("고교 취업연계 장려금 지원", hired, "unemployed"), None);
    }

    /// 777675c7, 38030969, f49b943e; an offer for several groups is no such row.
    #[test]
    fn who_is_about_to_marry_is_named_with_newlyweds() {
        for (title, want) in [
            ("신혼(예비)부부 건강검진비 지원", true),
            ("예비 신혼 부부를 위한 건강검진", true),
            ("신혼부부 임차보증금 지원사업", true),
            ("청년·신혼부부 매입임대주택", false),
            ("예비 창업자 지원", false),
        ] {
            assert_eq!(Family::names_newlyweds(title), want, "{title}");
        }
    }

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
