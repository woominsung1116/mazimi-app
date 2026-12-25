//! What a programme gives, for ranking only: the kind of its provision and,
//! when the notice states it plainly, a monthly equivalent of the money one
//! applicant receives.
//!
//! The kind comes from the sources' own codes. The amount is read from the
//! support text and kept with the words it was read from. When the text could
//! mean anything else (an income limit, a loan, a firm's subsidy, an hourly
//! rate) there is no amount: a row without one ranks by its kind, which is
//! better than ranking by a wrong number.
//!
//! None of this is an eligibility fact or a published amount. It never feeds
//! `programs.benefit_amount_*` and no response carries it.

use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::ops::Range;
use std::sync::LazyLock;

/// Bump on any change to the reading below; every row is then read again.
pub const RULES_VERSION: &str = "benefit_signal_v5";

/// The version stored with each row: [`RULES_VERSION`] with a digest of the
/// code tables and word lists.
pub fn rules_version() -> &'static str {
    static VERSION: LazyLock<String> = LazyLock::new(|| {
        let mut hasher = Sha256::new();
        let codes = CODES.iter().map(|(code, kind)| (*code, kind.as_str()));
        let words = [
            NOT_RECEIVED,
            NOT_RECEIVED_AFTER,
            GIVING,
            ORGANISATIONS,
            NOT_PERSONAL,
            RAW_KEYS,
            INTEREST,
            LENT,
            CHANGES,
        ];
        for word in codes
            .flat_map(|(code, kind)| [code, kind])
            .chain(words.into_iter().flatten().copied())
        {
            hasher.update(word.as_bytes());
            hasher.update([0x1f]);
        }
        format!(
            "{RULES_VERSION}_{}",
            &format!("{:x}", hasher.finalize())[..12]
        )
    });
    &VERSION
}

/// What the applicant gets, least direct first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// The administration's own work: a committee, a portal, a facility's
    /// upkeep. Nobody applies.
    Administration,
    /// Information, a visit, a public space, volunteering, or a form that
    /// changes a benefit already held.
    Information,
    /// The source does not say.
    Unknown,
    Loan,
    /// Training, counselling, care, matching.
    Service,
    /// Money, a voucher, goods, a waiver, treatment or a home.
    Direct,
}

impl Kind {
    pub const ALL: [Kind; 6] = [
        Kind::Administration,
        Kind::Information,
        Kind::Unknown,
        Kind::Loan,
        Kind::Service,
        Kind::Direct,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Administration => "administration",
            Kind::Information => "information",
            Kind::Unknown => "unknown",
            Kind::Loan => "loan",
            Kind::Service => "service",
            Kind::Direct => "direct",
        }
    }

    pub fn parse(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == code)
    }
}

/// The raw keys read here, all of them text.
pub const RAW_KEYS: &[&str] = &[
    // The programme's name: 보조금24, 온통청년, 복지로
    "서비스명",
    "plcyNm",
    "servNm",
    // 보조금24
    "지원유형",
    "사용자구분",
    "지원대상",
    "지원내용",
    // 온통청년
    "plcyPvsnMthdCd",
    "lclsfNm",
    "plcyAplyMthdCn",
    "aplyUrlAddr",
    "sbmsnDcmntCn",
    "plcySprtCn",
    // 복지로
    "srvPvsnNm",
    // 한국장학재단
    "상품구분",
    "지원내역 상세내용",
];

/// Each text is read up to this many characters.
pub const FIELD_CHARS: usize = 4000;

/// Every provision code the sources use: 보조금24 `지원유형`, 온통청년
/// `plcyPvsnMthdCd`, 복지로 `srvPvsnNm`, 한국장학재단 `상품구분`. A code not
/// listed reads as unknown.
const CODES: &[(&str, Kind)] = &[
    ("현금", Kind::Direct),
    ("현금(감면)", Kind::Direct),
    ("현금(장학금)", Kind::Direct),
    ("현금(보험)", Kind::Direct),
    ("현금(융자)", Kind::Loan),
    ("현물", Kind::Direct),
    ("이용권", Kind::Direct),
    ("의료지원", Kind::Direct),
    ("서비스(의료)", Kind::Direct),
    ("서비스(돌봄)", Kind::Service),
    ("서비스(일자리)", Kind::Service),
    ("기타(교육)", Kind::Service),
    ("기타(상담)", Kind::Service),
    ("상담/법률지원", Kind::Service),
    ("기술지원", Kind::Service),
    ("문화/여가지원", Kind::Service),
    ("시설이용", Kind::Information),
    ("민원", Kind::Information),
    ("봉사/기부", Kind::Information),
    // 인프라 구축, 프로그램, 직접대출, 공공기관, 민간위탁, 보조금, 대출보증,
    // 공적보험, 조세지출, 바우처, 정보제공.
    ("0042001", Kind::Information),
    ("0042002", Kind::Service),
    ("0042003", Kind::Loan),
    ("0042004", Kind::Service),
    ("0042005", Kind::Service),
    ("0042006", Kind::Direct),
    ("0042007", Kind::Loan),
    ("0042008", Kind::Direct),
    ("0042009", Kind::Direct),
    ("0042010", Kind::Direct),
    ("0042011", Kind::Information),
    ("현금지급", Kind::Direct),
    ("현물지급", Kind::Direct),
    ("전자바우처(바우처)", Kind::Direct),
    ("실물바우처", Kind::Direct),
    ("지역화폐", Kind::Direct),
    ("감면", Kind::Direct),
    ("현금대여(융자)", Kind::Loan),
    ("현물대여", Kind::Service),
    ("프로그램/서비스(서비스)", Kind::Service),
    ("시설입소", Kind::Service),
    ("자원봉사", Kind::Information),
    ("장학금", Kind::Direct),
    ("학자금", Kind::Loan),
];

/// Money one applicant receives, as the ranking compares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Amount {
    /// Won a month: a one-off or yearly sum spread over twelve months.
    pub monthly: i32,
    /// The clause it was read from, verbatim.
    pub quote: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signal {
    pub kind: Kind,
    pub amount: Option<Amount>,
}

/// The signal of one programme. `summary` is read only for the sources whose
/// payload carries no support text.
pub fn read(source_type: &str, summary: Option<&str>, raw: &Value) -> Signal {
    let kind = kind(source_type, raw);
    let applicants = text(raw, "사용자구분");
    let personal = applicants.is_empty()
        || applicants
            .split("||")
            .any(|who| matches!(who.trim(), "개인" | "가구"));
    // The notice is for organisations or buildings too: a sum is one
    // person's only where its clause says so.
    let shared = applicants
        .split("||")
        .any(|who| matches!(who.trim(), "소상공인" | "법인/시설/단체"))
        || NOT_A_PERSON.is_match(text(raw, "지원대상"));
    // What an insurance pays depends on an accident.
    let insured = text(raw, "지원유형") == "현금(보험)" || text(raw, "plcyPvsnMthdCd") == "0042008";
    let support = match source_type {
        "gov_benefits" => text(raw, "지원내용"),
        "youth_center" => text(raw, "plcySprtCn"),
        "scholarship" => text(raw, "지원내역 상세내용"),
        "local_welfare" | "national_welfare" => summary.unwrap_or(""),
        _ => "",
    };
    let amount =
        if personal && !insured && matches!(kind, Kind::Direct | Kind::Service | Kind::Unknown) {
            amount(support, shared)
        } else {
            None
        };
    Signal { kind, amount }
}

fn text<'a>(raw: &'a Value, key: &str) -> &'a str {
    raw.get(key).and_then(Value::as_str).unwrap_or("").trim()
}

/// Named as paying the interest of a loan someone else makes. The sources
/// code most of these as cash and some as the loan itself.
const INTEREST: &[&str] = &["이자", "이차보전"];
/// The programme lends too.
const LENT: &[&str] = &["융자", "무이자"];

fn pays_interest(name: &str) -> bool {
    has(name, INTEREST) && !has(name, LENT)
}

/// A form for somebody who already holds the benefit: "변경신청",
/// "(연장 신청)", "(변경·중지·연장 등)".
const CHANGES: &[&str] = &["변경", "중지", "연장"];

fn changes_a_benefit(name: &str) -> bool {
    let name = squash(name);
    let form = |inside: &str| {
        let words: Vec<&str> = inside.split(['·', ',', '/']).collect();
        words.iter().all(|word| {
            let word = word.trim_end_matches('등').trim_end_matches("신청");
            CHANGES.contains(&word)
        })
    };
    CHANGES
        .iter()
        .any(|word| word != &"연장" && name.contains(&format!("{word}신청")))
        || name
            .split(['(', '['])
            .skip(1)
            .filter_map(|rest| rest.split([')', ']']).next())
            .any(form)
}

/// The programme's name in its own payload.
fn name(raw: &Value) -> &str {
    ["서비스명", "plcyNm", "servNm"]
        .iter()
        .map(|key| text(raw, key))
        .find(|name| !name.is_empty())
        .unwrap_or("")
}

fn kind(source_type: &str, raw: &Value) -> Kind {
    let name = name(raw);
    if changes_a_benefit(name) {
        return Kind::Information;
    }
    let (codes, separator) = match source_type {
        "gov_benefits" => (text(raw, "지원유형"), "||"),
        "youth_center" => (text(raw, "plcyPvsnMthdCd"), ","),
        "local_welfare" | "national_welfare" => (text(raw, "srvPvsnNm"), ","),
        "scholarship" => (text(raw, "상품구분"), ","),
        _ => return Kind::Unknown,
    };
    // A programme that gives several things is ranked by the most direct.
    let mut coded = codes
        .split(separator)
        .filter_map(|code| CODES.iter().find(|(c, _)| *c == code.trim()))
        .map(|(_, kind)| *kind)
        .max()
        .unwrap_or(Kind::Unknown);
    if coded == Kind::Loan && pays_interest(name) {
        coded = Kind::Direct;
    }
    if source_type != "youth_center" {
        return coded;
    }
    // 온통청년 files the administration's plans beside benefits, and codes
    // public housing as infrastructure.
    let area = text(raw, "lclsfNm");
    if area.contains("주거") && codes == "0042001" {
        return Kind::Direct;
    }
    let participation = area.starts_with("참여");
    let applies = ["plcyAplyMthdCn", "aplyUrlAddr", "sbmsnDcmntCn"]
        .iter()
        .any(|key| !matches!(text(raw, key), "" | "-" | "없음" | "해당없음" | "해당 없음"));
    match coded {
        // Neither a direct provision nor any way to apply for one.
        Kind::Information if !applies => Kind::Administration,
        Kind::Unknown | Kind::Service if !applies && participation => Kind::Administration,
        Kind::Unknown if participation => Kind::Information,
        coded => coded,
    }
}

/// Before a sum: what the applicant earns, owns, owes or pays, what the
/// programme costs as a whole, or a price.
const NOT_RECEIVED: &[&str] = &[
    "소득",
    "재산",
    "자산",
    "매출",
    "급여액",
    "총급여",
    "보증금",
    "임대주택비용",
    "가액",
    "분양가",
    "대출",
    "융자",
    "보증한도",
    "금리",
    "예산",
    "사업비",
    "총액",
    "규모",
    "납입",
    "저축",
    "적립",
    "적금",
    "만기",
    "부담",
    "자담",
    "수강료",
    "이용료",
    "이용요금",
    "회비",
    "입장료",
    "참가비",
    "단가",
    "과세표준",
    "초과",
    "시간당",
    "시급",
    "일당",
    "하루",
    "회당",
    "건당",
    "포당",
    "매당",
    "두당",
    "마리당",
    "kg당",
    "톤당",
    "식당",
    "구매한도",
    "구매시",
    "선물",
    "과태료",
];
/// Right after a sum: a limit or a payment by the applicant.
const NOT_RECEIVED_AFTER: &[&str] = &[
    "이하",
    "이상",
    "미만",
    "초과",
    "납입",
    "저축",
    "적립",
    "입금",
    "충전",
    "추가",
    "가산",
    "까지할인",
    "공제",
    "이용료",
    "부담",
    "대출",
    "융자",
    "보증금",
];
/// The clause, or the one that heads it, says the sum is given.
const GIVING: &[&str] = &[
    "지원",
    "지급",
    "장려금",
    "수당",
    "장학",
    "축하금",
    "위로금",
    "바우처",
    "상품권",
    "포인트",
    "환급",
    "감면",
    "보조",
    "격려금",
    "제공",
];
/// Someone other than the applicant receives it.
const ORGANISATIONS: &[&str] = &[
    "기업",
    "사업주",
    "업체",
    "사업장",
    "법인",
    "단체",
    "기관",
    "시설",
    "농가",
    "팀당",
    "농협",
    "어촌계",
    "조합",
    "마을",
    "대학에",
    "학교에",
    "동아리",
    "모임",
    "멘토",
];
/// Capital for a business, an employer's subsidy, a price list or a worked
/// example, whoever else the clause names.
const NOT_PERSONAL: &[&str] = &[
    "창업",
    "사업화",
    "점포",
    "사무실",
    "사업주",
    "개소",
    "농기계",
    "농업기계",
    "기본요금",
    "예시",
    "사고",
    "상해",
    "후유장해",
    "대출금액",
];

macro_rules! pattern {
    ($name:ident, $re:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($re).unwrap());
    };
}

// "월 20만원", "1억 2천만원", "10~30만원", "150,000원", "50천원".
pattern!(
    MONEY,
    r"(?:(?P<low>[0-9][0-9,]*(?:\.[0-9]+)?)\s*(?P<lowunit>억|천만|백만|십만|만|천)?\s*원?\s*[~∼～〜-]\s*)?(?P<n>[0-9][0-9,]*(?:\.[0-9]+)?)\s*(?P<unit>억|천만|백만|십만|만|천|백)?\s*(?:(?P<n2>[0-9][0-9,]*)\s*(?P<unit2>천만|백만|만|천)?\s*)?원"
);
pattern!(CLAUSE, r"[\r\n○◦●■□▶※❍◌ㆍ∙•▪◈☞]|\s-\s|\s\*\s?|[다요음]\.\s");
// A named person receives, whoever else the clause mentions.
pattern!(
    PERSON,
    r"(?:청년|근로자|학생|참여자|참가자|본인|개인|신청자|대상자|입주자|재직자|취업자|부모|가구|세대|수급자)(?:들)?\s*(?:에게|에|당|별)|1\s*인|인당|명당|개인별"
);
// "채용 시 1인당 월 70만원", "기업에 월 60만원 (청년 1인당)": the firm receives.
pattern!(
    TO_ORGANISATION,
    r"(?:기업|업체|사업장|기관|시설|단체|법인)(?:들)?(?:에게|에\s*(?:월|연|최대|인당|1인당|지원|지급|[0-9]))|채용\s*(?:시|하는|한\s*(?:기업|업체))"
);
// An item of the 지원대상 that is itself an organisation or a building
// ("북한이탈주민 고용사업체", "생산자단체 또는 개인", "법인 및 단체: …"), not one
// in a sentence ("특수법인 및 법정협회 등이 주관하는 대회") and not a person of one ("중소기업 재직자", "아동복지시설 퇴소 아동").
pattern!(
    NOT_A_PERSON,
    r"(?m)(?:기업|업체|사업장|사업주|법인|단체|건축물|건물)\s*(?:(?:및|또는)\s+[^\s:：]+\s*)?(?:$|[:：])"
);
// The sums are a building's: "단독주택(최대 1,200만원)", "1동당 700만원".
pattern!(
    OF_A_BUILDING,
    r"(?:주택|건축물|건물|시설물)\s*\(\s*(?:최대\s*)?[0-9][0-9,.]*\s*[천백십만억]*\s*원\s*[),]|[0-9]\s*동\s*당"
);
pattern!(RENT, r"월세[^0-9]{0,8}$");
// One payment, said right after the sum or right before it. "생애 1회" says
// how often one may apply, "2회" and "1회차" are instalments.
pattern!(
    ONCE_AFTER,
    r"^[^0-9]{0,12}(?:(?:^|[^0-9애])1회(?:[^0-9차당]|$)|일시금|일시불|일시지급)"
);
pattern!(
    ONCE_BEFORE,
    r"(?:(?:^|[^0-9애])1회(?:에한해|한)?|일시금|일시불)(?:최대|[:(])*$"
);
// "1,080만원 : 30만원 x 36개월": the sum of its months.
pattern!(
    MONTHS_OF_SUM,
    r"^[:(=]*(?:월)?[0-9][0-9,.]*[천백십만]*원?[x×*]([0-9]{1,2})개?월"
);
// The period word before the sum, with no other number between them.
// "월남참전" is no month.
pattern!(
    PERIOD_BEFORE,
    r"(?:(?P<day>매일|(?:^|[^0-9매])1?일|매주|[^0-9가-힣]주)(?:최대|최고|평균|약|[:(])*|(?P<month>매월|매달|월별)[^0-9]{0,14}|(?P<monthly>(?:^|[^0-9개])월)(?:[^남0-9][^0-9]{0,7})?|(?P<semester>학기당|매학기|학기별|학기)[^0-9]{0,8}|(?P<quarter>분기당|분기별|매분기|분기)[^0-9]{0,8}|(?P<year>연간|매년|(?:^|[^0-9]|1)년간|해마다|(?:^|[^0-9가-힣]|1|당|대|내|에|로)[연년])[^0-9월]{0,8})$"
);
pattern!(
    PERIOD_AFTER,
    r"^(?:씩)?[/(]?(?:(?P<month>매월|매달|월)(?:[^0-9]|$)|(?P<semester>학기)|(?P<quarter>분기)|(?P<year>연|년|매년))"
);
pattern!(
    PER_UNIT,
    r"^/\s*(?:1?인|명|세대|가구|월|년|연|학기|분기|회|1회|1인|1가구|1세대)"
);
pattern!(
    MONTHS,
    r"([0-9]{1,2})\s*개월\s*(?:이내|이상|이전|이후|전|후|마다|미만|경과|차|령)?"
);
pattern!(UNIT_PRICE, r"[0-9][^0-9/]{1,3}/$");
// "300천원*12개월", not the footnote mark of "100만원*, 6개월".
pattern!(TIMES, r"^[x×*]\s*[0-9]");
pattern!(
    DAY_RATE,
    r"^(?:내외|이내|한도)?\s*[/(]\s*(?:1?일|1?개소|시간|1?식)(?:[/)\s]|당|$)"
);
pattern!(GROUPED, r"^[0-9]{1,3}(?:,[0-9]{3})+(?:\.[0-9]+)?$");
pattern!(
    YEARS_LONG,
    r"(?:^|[^0-9])([2-9])년\s*(?:간|분할|에\s*걸쳐|동안)"
);
// "본인부담금 : …" lists what the applicant pays, "월 구매한도" what they may buy.
pattern!(
    CHARGES,
    r"(?:부담금|이용료|이용요금|기본요금|수강료|회비)\s*[:：]|(?:구매|보유|충전|선물받기)\s*한도"
);

fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

fn squash(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn unit(name: Option<&str>) -> f64 {
    match name {
        Some("억") => 1e8,
        Some("천만") => 1e7,
        Some("백만") => 1e6,
        Some("십만") => 1e5,
        Some("만") => 1e4,
        Some("천") => 1e3,
        Some("백") => 1e2,
        _ => 1.0,
    }
}

/// The last `n` characters of `text`.
fn tail(text: &str, n: usize) -> &str {
    let from = text.char_indices().rev().nth(n - 1).map_or(0, |(at, _)| at);
    &text[from..]
}

fn head(text: &str, n: usize) -> &str {
    let to = text.char_indices().nth(n).map_or(text.len(), |(at, _)| at);
    &text[..to]
}

/// The clauses of `text` as ranges of it.
fn clauses(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut from = 0;
    for mark in CLAUSE.find_iter(text) {
        out.push(from..mark.start());
        from = mark.end();
    }
    out.push(from..text.len());
    out.retain(|range| !text[range.clone()].trim().is_empty());
    out
}

/// Largest one-off or yearly sum and monthly sum read as one person's: a
/// larger one is a firm's, a project's or a loan's.
const MAX_YEARLY: f64 = 18_000_000.0;
const MAX_MONTHLY: f64 = 1_500_000.0;
/// 1,000원 is the price of a meal or a ride as often as a discount (천원의
/// 아침밥), and says nothing of the size: a sum counts above it.
const MIN_WON: f64 = 1_000.0;

/// The sum one applicant receives according to the support text: the first
/// sum stated (tiers and instalments follow it). `shared`: the notice is not
/// for persons alone.
fn amount(support: &str, shared: bool) -> Option<Amount> {
    let support = head(support, FIELD_CHARS);
    let clauses = clauses(support);
    clauses.iter().enumerate().find_map(|(at, range)| {
        let clause = &support[range.clone()];
        let heading = at
            .checked_sub(1)
            .map_or("", |i| &support[clauses[i].clone()]);
        // A wrapped line may leave the verb to the next one.
        let next = clauses.get(at + 1).map_or("", |r| &support[r.clone()]);
        let wrapped = has(next, GIVING) && !MONEY.is_match(next);
        if !has(clause, GIVING) && !has(heading, GIVING) && !wrapped {
            return None;
        }
        if has(clause, NOT_PERSONAL)
            || TO_ORGANISATION.is_match(clause)
            || OF_A_BUILDING.is_match(clause)
            || CHARGES.is_match(clause)
        {
            return None;
        }
        if (shared || has(clause, ORGANISATIONS)) && !PERSON.is_match(clause) {
            return None;
        }
        let (monthly, sum) = MONEY
            .captures_iter(clause)
            .find_map(|found| Some((received(clause, &found)?, found.get(0)?.range())))?;
        Some(Amount {
            monthly: monthly.round() as i32,
            quote: quote(clause, sum).to_owned(),
        })
    })
}

/// The clause, or the part of a long one around the sum.
fn quote(clause: &str, sum: Range<usize>) -> &str {
    const SIDE: usize = 120;
    let before = tail(&clause[..sum.start], SIDE);
    let after = head(&clause[sum.end..], SIDE);
    clause[sum.start - before.len()..sum.end + after.len()].trim()
}

/// The monthly equivalent of one sum of `clause`, `None` unless it reads as
/// money given to one person.
fn received(clause: &str, found: &regex::Captures) -> Option<f64> {
    let whole = found.get(0)?;
    let number = |name: &str| -> Option<f64> {
        let digits = found.name(name)?.as_str();
        // "17,0000원" is a typing error of unknown size.
        (!digits.contains(',') || GROUPED.is_match(digits))
            .then(|| digits.replace(',', "").parse().ok())
            .flatten()
    };
    let named = |name: &str| found.name(name).map(|m| m.as_str());
    let high =
        number("n")? * unit(named("unit")) + number("n2").unwrap_or(0.0) * unit(named("unit2"));
    // A range is its lower end, in its own unit or the upper end's.
    let won = number("low")
        .map(|low| low * unit(named("lowunit").or(named("unit"))))
        .filter(|low| *low < high)
        .unwrap_or(high);

    let before = squash(tail(&clause[..whole.start()], 30));
    let near = tail(&before, 14);
    // The payment word is often "대출이자", "월세 부담 완화": the support is
    // for a cost, not the cost.
    if has(near, NOT_RECEIVED) && !near.contains("이자") {
        return None;
    }
    let after = clause[whole.end()..].trim_start();
    // "1매/10,000원" is a price.
    if before.ends_with('=') || UNIT_PRICE.is_match(&before) || DAY_RATE.is_match(after) {
        return None;
    }
    if (after.starts_with('/') && !PER_UNIT.is_match(after))
        || after.starts_with('㎡')
        || TIMES.is_match(after)
    {
        return None;
    }
    let after = squash(head(after, 30));
    // "138,276원(월급여 385만원) 이하": the limit follows the brackets.
    let own = match after.strip_prefix('(').and_then(|a| a.split_once(')')) {
        Some((_, rest)) if has(head(rest, 4), NOT_RECEIVED_AFTER) => return None,
        _ => after.split([',', ')', ';', '/']).next().unwrap_or(""),
    };
    if has(head(own, 20), NOT_RECEIVED_AFTER) {
        return None;
    }

    let period = PERIOD_BEFORE
        .captures(&before)
        .or_else(|| PERIOD_AFTER.captures(&after));
    let is = |name: &str| period.as_ref().is_some_and(|p| p.name(name).is_some());
    if period
        .as_ref()
        .is_some_and(|p| p.iter().skip(1).all(|group| group.is_none()))
        || PERIOD_BEFORE
            .captures(&before)
            .is_some_and(|p| p.name("day").is_some())
    {
        return None;
    }
    // "월세 실비 지원(최대 100만원, 1회)" is one payment: the 월 of a rent is
    // no period then. A sum said to be both monthly and paid once is neither.
    let once = ONCE_AFTER.is_match(&after) || ONCE_BEFORE.is_match(&before);
    let monthly = is("month") || is("monthly");
    let rent = is("monthly") && RENT.is_match(&before);
    if once && monthly && !rent {
        return None;
    }
    let in_months = MONTHS_OF_SUM
        .captures(&after)
        .and_then(|c| c[1].parse::<f64>().ok())
        .filter(|months| *months > 12.0);
    let (monthly, yearly) = if let Some(months) = in_months {
        (won / months, won / months * 12.0)
    } else if monthly && !once {
        // "월 50만원, 3개월": a quarter of a year of it.
        let months = MONTHS
            .captures_iter(clause)
            .filter(|c| c[0].trim_end().ends_with("개월"))
            .filter_map(|c| c[1].parse::<f64>().ok())
            .find(|n| (1.0..12.0).contains(n))
            .filter(|_| !clause.contains("12개월") && !clause.contains("24개월"));
        (won, won * months.unwrap_or(12.0))
    } else if is("semester") {
        (won / 6.0, won * 2.0)
    } else if is("quarter") {
        (won / 3.0, won * 4.0)
    } else {
        let years = YEARS_LONG
            .captures(clause)
            .filter(|_| !is("year"))
            .and_then(|c| c[1].parse::<f64>().ok())
            .unwrap_or(1.0);
        (won / years / 12.0, won / years)
    };
    (won > MIN_WON && monthly <= MAX_MONTHLY && yearly <= MAX_YEARLY).then_some(yearly / 12.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn gov(kinds: &str, code: &str, support: &str) -> Signal {
        read(
            "gov_benefits",
            None,
            &json!({"사용자구분": kinds, "지원유형": code, "지원내용": support}),
        )
    }

    #[test]
    fn the_kind_is_read_from_the_sources_own_codes() {
        for (code, kind) in [
            ("현금(장학금)", Kind::Direct),
            ("기타||현금(감면)", Kind::Direct),
            ("서비스(일자리)", Kind::Service),
            ("현금(융자)", Kind::Loan),
            ("시설이용", Kind::Information),
            ("기타", Kind::Unknown),
            ("새 코드", Kind::Unknown),
        ] {
            assert_eq!(gov("개인", code, "").kind, kind, "{code}");
        }
        let youth = |raw: Value| read("youth_center", None, &raw).kind;
        // 청년통계 기반 강화: information nobody applies for.
        let area = "참여･기반";
        assert_eq!(
            youth(json!({"plcyPvsnMthdCd":"0042011","lclsfNm":area,"plcyAplyMthdCn":"-"})),
            Kind::Administration
        );
        // 청년두드림센터 운영 states how to visit it.
        assert_eq!(
            youth(json!({"plcyPvsnMthdCd":"0042011","lclsfNm":area,"plcyAplyMthdCn":"방문 신청"})),
            Kind::Information
        );
        // 위원회 청년위원 위촉, coded 기타.
        assert_eq!(
            youth(json!({"plcyPvsnMthdCd":"0042013","lclsfNm":area})),
            Kind::Administration
        );
        // 행복주택 is coded 인프라 and carries no application text.
        assert_eq!(
            youth(json!({"plcyPvsnMthdCd":"0042001","lclsfNm":"주거"})),
            Kind::Direct
        );
        // A benefit the source filed without application text stays one.
        assert_eq!(
            youth(json!({"plcyPvsnMthdCd":"0042006","lclsfNm":area})),
            Kind::Direct
        );
        assert_eq!(
            read(
                "national_welfare",
                None,
                &json!({"srvPvsnNm":"프로그램/서비스(서비스), 현금지급"})
            )
            .kind,
            Kind::Direct
        );
    }

    #[test]
    fn paying_a_loans_interest_is_no_loan() {
        // The sources code some interest subsidies as loans and most as cash.
        let gov = |title: &str, support: &str| {
            read(
                "gov_benefits",
                None,
                &json!({"서비스명": title, "사용자구분": "개인",
                    "지원유형": "현금(융자)", "지원내용": support}),
            )
        };
        let paid = gov(
            "청년부부 내 집 마련 대출이자 지원",
            "○ 신청일 직전 1년간 주택 구입 및 전세 대출금 이자의 50% 지원 - 연 최대 1백만원/3년",
        );
        assert_eq!(paid.kind, Kind::Direct);
        // A name that speaks of lending keeps the source's code.
        for lent in [
            "농업융자금 이차보전금 지원",
            "농어촌 출신 대학(원)생 학자금 융자 지원 (무이자)",
            "신혼부부 주택융자 및 대출이자 지원사업",
            "임대보증금 무이자 지원",
            "생활안정자금 대여",
        ] {
            assert_eq!(gov(lent, "").kind, Kind::Loan, "{lent}");
        }
        for (source, raw) in [
            (
                "youth_center",
                json!({"plcyNm": "대학생 등록금 대출이자 지원사업", "plcyPvsnMthdCd": "0042007"}),
            ),
            (
                "local_welfare",
                json!({"servNm": "청년 임차보증금 이자지원사업", "srvPvsnNm": "현금대여(융자), 기타"}),
            ),
        ] {
            assert_eq!(read(source, None, &raw).kind, Kind::Direct, "{source}");
        }
    }

    #[test]
    fn a_form_for_a_benefit_already_held_gives_nothing_new() {
        let gov = |title: &str| {
            read(
                "gov_benefits",
                None,
                &json!({"서비스명": title, "지원유형": "현금", "지원내용": "월 20만원 지원"}),
            )
        };
        for form in [
            "(변경·중지·연장 등 )부산광역시 평생함께 청년모두가 주거비 지원",
            "청년 주택임차보증금 이자 지원사업(연장 신청)",
            "청년월세 지원사업 변경신청(세종시 거주)",
            "청년월세 지원사업 중지신청(세종시 거주)",
        ] {
            let signal = gov(form);
            assert_eq!(
                (signal.kind, signal.amount),
                (Kind::Information, None),
                "{form}"
            );
        }
        for benefit in [
            "시간연장보육시설 지원",
            "공연장 대관료 할인 서비스",
            "국민행복기금 채무상환 유예 및 연장",
            "부산광역시 평생함께 청년모두가 주거비 지원",
        ] {
            assert_eq!(gov(benefit).kind, Kind::Direct, "{benefit}");
        }
    }

    #[test]
    fn only_money_the_applicant_receives_is_an_amount() {
        // Clauses of stored notices.
        for (support, monthly) in [
            (
                "ㅇ (지원내용) 월 최대 20만원 임차료 지원(최대 24개월)",
                Some(200_000),
            ),
            ("매월 50만원의 자립수당 지원", Some(500_000)),
            (
                "- 지원내용 : 월 10만원(가구당 최대 120만원/ 생애1회)",
                Some(100_000),
            ),
            (
                "○ 출생축하금 지급\n- 지원금액 : 출생아당 500,000원(일시금)",
                Some(41_667),
            ),
            ("○ 1인당 30~100만원 장학금 지급", Some(25_000)),
            (
                "- 1인당 연 10만원 한도 내 지원(예산 소진 시까지)",
                Some(8_333),
            ),
            ("세대당 격려금 50천원 지원", Some(4_167)),
            ("구직활동비 월 50만원을 6개월간 지급", Some(250_000)),
            ("학기별 100만원 장학금 지급", Some(166_667)),
            (
                "○ 5년간 300~500만원 한도 내에서 훈련비의 일부 또는 전액을 지원",
                Some(50_000),
            ),
            ("중소기업에 취업한 청년에게 월 30만원 지원", Some(300_000)),
            (
                "주택 구입 대출이자에 대하여 연 최대 480만원 지원",
                Some(400_000),
            ),
            // Limits, prices, loans, firms, budgets, rates.
            ("- 부부 합산 연 소득 1.3억원 이하 가구 지원", None),
            ("총급여 7,500만원 이하 청년 지원", None),
            ("- 대출한도 : 최대 1,440만원 지원", None),
            (
                "매월 50만원 한도 내에서 자유롭게 납입 가능한 정부지원형 적금",
                None,
            ),
            ("청년을 채용한 기업에 월 60만원 지원", None),
            ("□ 융자규모 : 2,000억원 지원", None),
            ("(교내근로) 시간 당 10,320원 근로장학금 지원", None),
            ("지원단가 8,000원/kg 지원", None),
            ("임차보증금 1억원 이하, 월세 50만원 이하 지원", None),
            ("이용료 5,000원 (감면 없음)", None),
            ("상담과 교육 지원", None),
            // A period word further from the sum.
            ("매월 보훈명예수당 10만원 지원", Some(100_000)),
            ("월 임차료비용 10만원 실비지급", Some(100_000)),
            ("월남참전유공자 사망위로금 20만원 지급", Some(16_667)),
            // Charges, top-ups, unit prices, day rates, typing errors,
            // examples, capital for a business.
            (
                "월 20만 원의 손주돌봄 수당 지급(2명 30만 원, 3명 40만 원)",
                Some(200_000),
            ),
            (
                "신혼부부 세대당 6백만원 지급(1년차 100만 원, 2년차 200만 원)",
                Some(500_000),
            ),
            (
                "사업주에 대해서는 훈련비용 1인당 10만원 범위 내에서 지원",
                None,
            ),
            ("청년을 채용한 기업에 1인당 월 60만원 지원", None),
            ("상품권 구매시 월 70만원까지 할인 지원", None),
            (
                "독립경영 1년차 월110만원, 2년차 월100만원 지원",
                Some(1_100_000),
            ),
            ("1년차 월 90만원 지급", Some(900_000)),
            (
                "중소기업에 군민 신규채용 시 1인당 월 70만원씩 12개월 지급",
                None,
            ),
            ("스쿨존 교통사고 부상치료비 1,000만원 한도 지급", None),
            ("월 12만원 이용료로 주거 지원", None),
            ("매월 177만 9,000원 수당 지급", None),
            ("장애수당 매월 7만 5,000원 지급", Some(75_000)),
            ("첫째아 300만원 3년 분할 지급", Some(83_333)),
            ("본인부담금 : 기초수급자 무료, 차상위 2만원 지원", None),
            ("지원금액 : 1식당 10,000원", None),
            ("승용이앙기 3,300만원/대 x 40%=320만원 지원", None),
            ("상품권 선물받기 한도 : 월 50만원", None),
            // A footnote mark, a top-up, a verb on the next line.
            (
                "구직활동 이행시 월 60~100만원*, 6개월 지원\n   *부양가족 1인당 10만원씩 추가",
                Some(300_000),
            ),
            ("(18세이하, 70세 이상)1인당 10만원씩 추가 지원", None),
            (
                "○ 5년간 300~500만원 한도 내에서 훈련과정을 수강하는 경우\n    훈련비의 일부 또는 전액을 지원",
                Some(50_000),
            ),
            ("연 300만원 한도로 40%까지 소득공제 제공", None),
            ("월 구매한도(지류, 모바일): 1인당 총 70만원 이내, 10% 할인 지원", None),
            ("구매 한도 : 1인당 월 70만원, 월 보유한도 150만원 지원", None),
            ("마늘 수매(kg당 2,500원 지원)", None),
            ("6개월 평균 건강보험료 138,276원(월급여 385만원) 이하 지원", None),
            ("건강보험료 월 20,000원 이내 지원", Some(20_000)),
            ("연회비: 10,000원, 장난감 대여 지원", None),
            ("생분해성멀칭제 10,000원㎡ 지원", None),
            ("이용요금 : 월 4만 4천원(고위험 임신부 무료 지원)", None),
            ("6%~15% 인센티브 제공(월 최대 30만원 충전 시 제공)", None),
            ("지원기준 : 1매/10,000원 보조 50%", None),
            ("맞춤형비료 지원 20포(포당 6,000원 정액지원)", None),
            ("보호일수를 산정하여 30,000원(일/인)을 지급", None),
            ("이미용비로 월 17,0000원 지급", None),
            ("예시) 100만원 장비 구입시, 30만원 국고보조", None),
            ("2년 만기예금 960만원+이자 지원", None),
            ("육묘장 2,500만원 내외/1개소 지원", None),
            ("(최초지원) 창업자금 최대 1,000만원 지원", None),
        ] {
            let read = gov("개인", "현금", support).amount;
            assert_eq!(
                read.as_ref().map(|a| a.monthly),
                monthly,
                "{support}: {read:?}"
            );
            if let Some(amount) = read {
                assert!(
                    support.contains(&amount.quote),
                    "not verbatim: {}",
                    amount.quote
                );
            }
        }
    }

    /// Production rows of 2026-12-24 that led the amount sort.
    #[test]
    fn a_sum_that_is_no_persons_or_has_no_clear_period_is_no_amount() {
        let row = |who: &str, target: &str, support: &str| {
            read(
                "gov_benefits",
                None,
                &json!({"사용자구분": who, "지원유형": "현금", "지원대상": target, "지원내용": support}),
            )
            .amount
            .map(|amount| amount.monthly)
        };
        for (who, target, support) in [
            (
                "개인||가구||소상공인||법인/시설/단체",
                "○ 지진안전 시설물 인증을 받고자 하는 민간건축물(건축물 소유주가 민간)(공공 제외)",
                "- 내진성능평가: 3,000만원 한도로 국가 60%(최대 1,800만원 지원), 지자체 30~40% 지원",
            ),
            (
                "개인||법인/시설/단체",
                "자연채 인증 생산자단체 또는 개인",
                "2. 지원내용 : 홈쇼핑 방송 송출료 지원(15백만원 한도)",
            ),
            (
                "개인",
                "ㅇ 북한이탈주민\r\nㅇ 북한이탈주민 고용사업체",
                "법령에 따른 우선구매 지원, 재정지원(3년간, 최대 4천만원), 포상 연계 등",
            ),
            (
                "개인",
                "주소지가 고양시인 전문예술인 및 전문예술단체",
                "○ 지역예술인 및 예술활동 활동비 지원 최대 1,500만원",
            ),
            (
                "개인",
                "",
                "(지원금액) 단독주택(최대1,200만원), 공동주택(최대 공용1,600만원, 전유500만원) 지원",
            ),
            ("가구", "", "(일반가구) 1동당 최대 700만원 지원(소규모 우선지원)"),
            (
                "개인",
                "- 법인 및 단체: 할인 구매 대상 제외",
                "지류형(1천원권·5천원권·1만원권·5만원권)과 모바일형으로 제공",
            ),
            ("개인", "", "월 20만원 지원(일시금)"),
        ] {
            assert_eq!(row(who, target, support), None, "{support}");
        }
        for (target, support, monthly) in [
            // Paid once, whatever the word 월세 says.
            (
                "전세사기피해자",
                "○ 동작구 전세피해임차인 월세 실비 지원(최대 100만원 실비지원, 1회)",
                83_333,
            ),
            ("", "실제 납부하는 월세 최대 20만원까지 지원", 200_000),
            ("", "월 최대 20만원씩 12개월 주거비 지원(생애 1회)", 200_000),
            ("", "첫째아 1,080만원 : 30만원 x 36개월 지원", 300_000),
            // A person of an organisation is a person.
            (
                "중소기업, 비영리법인, 사회복지법인 등에 근무하는 청년",
                "근속장려금 120만원 지급",
                100_000,
            ),
            (
                "아동복지시설 퇴소 아동",
                "자립정착금 1,500만원 지급",
                1_250_000,
            ),
            // An organisation inside a sentence about a person.
            (
                "- 특기장학생 : 공공기관, 특수법인 및 법정협회 등이 주관하는 대회에서 3위 이내에 입상한 자",
                "- 초·중학생 30만원 / 고등학생 60만원 지급",
                50_000,
            ),
            (
                "2. 취창업 정착: 산림·임업 분야 기업 및 단체 취·창업자\r\n※ 3개월 이상 유지 중인 자(또는 단체)에 한함",
                "- (고등학생) 도서문화상품권 30만원 지급",
                25_000,
            ),
            (
                "전문예술인 및 전문예술단체",
                "예술인 1인당 120만원 지원",
                100_000,
            ),
        ] {
            assert_eq!(row("개인", target, support), Some(monthly), "{support}");
        }
        let insured = json!({"plcyPvsnMthdCd": "0042008", "plcySprtCn": "질병으로 사망한 경우 1,000만원 지급"});
        assert_eq!(read("youth_center", None, &insured).amount, None);
    }

    #[test]
    fn a_price_or_a_deposit_is_no_amount() {
        for text in [
            "대학생 대상 아침 식사를 1,000원에 제공",
            "대학생 아침밥 1천원 제공",
            "임대주택 비용 2인 1가구당 1,770만원 지원(임대주택 보증금 지급)",
        ] {
            assert!(gov("개인", "현금", text).amount.is_none(), "{text}");
        }
    }

    #[test]
    fn firms_loans_and_insurance_have_no_amount() {
        let text = "1인당 100만원 지원";
        assert!(gov("개인||소상공인", "현금", text).amount.is_some());
        assert!(gov("소상공인", "현금", text).amount.is_none());
        assert!(gov("개인", "현금(융자)", text).amount.is_none());
        assert!(gov("개인", "현금(보험)", text).amount.is_none());
        assert!(gov("개인", "시설이용", text).amount.is_none());
    }
}
