//! Link candidates of one programme, in the source's preference order
//! (design 5.3), with the origin each one may vouch for (design 5.4).
use mazimi_core::{
    application_resources::public_url,
    source_policy::{
        has_punycode_label, is_shared_hosting, official_site_covers, registrable_domain,
    },
};
use regex::Regex;
use reqwest::Url;
use serde_json::Value;
use std::sync::LazyLock;

/// A field the link was read from. `field_rank` orders fields of one
/// source; lower wins between links of the same kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub field: &'static str,
    pub field_rank: i16,
    pub url: String,
    pub origin: Origin,
    /// Read from free text (a method or deadline sentence), not a URL field.
    pub free_text: bool,
}

/// Why a host may be shown for this programme. Only `PublicSector`,
/// `Allowlist` and `FormHost` are vetted for an application label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The source named this URL in one of the programme's URL fields, or
    /// free text points inside such a host's site.
    Agency,
    /// A government, university or research-institute domain.
    PublicSector,
    /// An approved source domain or a listed public institution.
    Allowlist,
    /// A form service, read from the field that names the application form.
    FormHost,
    /// None of the above: never shown.
    Rejected,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agency => "agency",
            Self::PublicSector => "public_sector",
            Self::Allowlist => "allowlist",
            Self::FormHost => "form_host",
            Self::Rejected => "rejected",
        }
    }
    pub fn parse(value: &str) -> Self {
        match value {
            "agency" => Self::Agency,
            "public_sector" => Self::PublicSector,
            "allowlist" => Self::Allowlist,
            "form_host" => Self::FormHost,
            _ => Self::Rejected,
        }
    }
}

/// Field the resolver adds itself: an application link found on the
/// selected notice page (design 5.8).
pub const ONE_HOP_FIELD: &str = "notice_apply_link";
pub const ONE_HOP_RANK: i16 = 90;

/// Fields that name the application form; only these may point at a form
/// service (Google Forms, 네이버 폼 ...).
const FORM_FIELDS: &[&str] = &[
    "aplyUrlAddr",
    "온라인신청사이트URL",
    APPLY_URL_HTTPS,
    ONLINE_SITE_HTTPS,
];
/// The https form of an application site the source wrote as `http://` or
/// without a scheme. The source did not name this address, so it is shown
/// only once a check has loaded it (`resolve::shown`).
const APPLY_URL_HTTPS: &str = "aplyUrlAddr_https";
const ONLINE_SITE_HTTPS: &str = "온라인신청사이트URL_https";

/// The candidate is an address the resolver built from an http one.
pub fn is_https_form(field: &str) -> bool {
    matches!(field, APPLY_URL_HTTPS | ONLINE_SITE_HTTPS)
}
const FORM_SERVICES: &[&str] = &[
    "docs.google.com",
    "forms.gle",
    "form.naver.com",
    "naver.me",
    "forms.office.com",
    "tally.so",
    "typeform.com",
    "smore.im",
];
const PUBLIC_SECTOR_SUFFIXES: &[&str] = &[".go.kr", ".ac.kr", ".re.kr", ".mil.kr"];

static TEXT_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(?:https?://|www\.)[^\s"'<>()\[\]가-힣,]+"#).expect("valid")
});
static BARE_HOST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^www\.|^[a-z0-9-]+(\.[a-z0-9-]+)+(/|$)").expect("valid"));
/// A servlet session in the path (`;jsessionid=...`): the checker's session,
/// never a user's.
static SESSION_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i);jsessionid=[^?#/]*").expect("valid"));
/// `.../tuition.dopg=x&y=z`: the `?` before the first parameter is missing.
static MISSING_QUERY_MARK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(https://[^/?#]+/[^?#]*?\.(?:do|jsp|php|aspx?|html?))([A-Za-z_][A-Za-z0-9_]*=[^?#]*)$")
        .expect("valid")
});

fn is_form_service(host: &str) -> bool {
    FORM_SERVICES
        .iter()
        .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

pub(crate) fn is_public_sector(host: &str) -> bool {
    PUBLIC_SECTOR_SUFFIXES.iter().any(|s| host.ends_with(s))
}

/// `url` with the missing `?` put back; any other link unchanged.
pub(crate) fn restore_query_mark(url: &str) -> String {
    MISSING_QUERY_MARK.replace(url, "$1?$2").into_owned()
}

/// The audit's `norm`, then the repair rules, then the navigation rule:
/// `None` unless the result is a public, credential-free HTTPS URL.
pub fn normalize(raw: &str) -> Option<String> {
    let mut value = raw
        .trim()
        .trim_end_matches(['.', ',', ';', ')'])
        .to_string();
    if value.is_empty() {
        return None;
    }
    if BARE_HOST.is_match(&value) && !value.contains("://") {
        value = format!("http://{value}");
    }
    if !value.to_ascii_lowercase().starts_with("https://") {
        // http:// links are not offered: the client opens HTTPS only.
        return None;
    }
    value.replace_range(..8, "https://");
    value = SESSION_PATH.replace_all(&value, "").into_owned();
    value = restore_query_mark(&value);
    if is_admin_console(&value) || !public_url(&value) {
        return None;
    }
    Some(value)
}

/// `http://host/path` or `host/path` as https; `None` for a link that is
/// https already, or no public address.
fn https_form(raw: &str) -> Option<String> {
    let value = raw.trim();
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return None;
    }
    let rest = if lower.starts_with("http://") {
        &value["http://".len()..]
    } else if BARE_HOST.is_match(value) {
        value
    } else {
        return None;
    };
    // 정부24 refuses automated visitors and every record already carries its
    // own 정부24 page: no address there is made up to be checked.
    normalize(&format!("https://{rest}")).filter(|url| {
        registrable_domain(&super::classify::host_of(url)).as_deref() != Some("gov.kr")
    })
}

/// Back-office pages a registrar pasted instead of the public page.
fn is_admin_console(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        let host = u.host_str().unwrap_or("").trim_start_matches("www.");
        host == "youthcenter.go.kr" && u.path().contains("manageYthPlcy")
    })
}

fn text_urls(text: &str) -> Vec<&str> {
    TEXT_URL.find_iter(text).map(|m| m.as_str()).collect()
}

fn text_of<'a>(raw: &'a Value, key: &str) -> Option<&'a str> {
    raw.get(key).and_then(Value::as_str)
}

/// URLs taken from one free-text field, and candidates per programme.
const MAX_TEXT_URLS: usize = 5;
const MAX_CANDIDATES: usize = 32;
/// Ranks of one field: `field index * FIELD_RANK_STEP + position`, so a
/// field missing from one read never shifts the others' ranks.
pub const FIELD_RANK_STEP: i16 = 10;

struct Builder {
    found: Vec<(&'static str, String, bool, i16)>,
    fields: i16,
}

impl Builder {
    fn next_base(&mut self) -> i16 {
        self.fields += 1;
        (self.fields - 1) * FIELD_RANK_STEP
    }
    fn field(&mut self, field: &'static str, value: Option<&str>) {
        let base = self.next_base();
        if let Some(url) = value.and_then(normalize) {
            self.found.push((field, url, false, base));
        }
    }
    /// A field that names the application site: its address, or the https
    /// form of an http one, in the same rank slot. 보조금24 escapes the `&`
    /// between query parameters.
    fn site(&mut self, field: &'static str, https_field: &'static str, value: Option<&str>) {
        let value = value.map(|v| v.replace("&amp;", "&"));
        let base = self.next_base();
        let Some(value) = value.as_deref() else {
            return;
        };
        if let Some(url) = normalize(value) {
            self.found.push((field, url, false, base));
        } else if let Some(url) = https_form(value) {
            self.found.push((https_field, url, false, base));
        }
    }
    /// Keeps the rank slot of a field that is not in this read.
    fn skip(&mut self) {
        self.next_base();
    }
    fn text(&mut self, field: &'static str, value: Option<&str>) {
        let base = self.next_base();
        let urls = value.map(text_urls).unwrap_or_default();
        let found = urls.into_iter().filter_map(normalize).take(MAX_TEXT_URLS);
        for (k, url) in found.enumerate() {
            self.found.push((field, url, true, base + k as i16));
        }
    }
}

/// A portal detail page built from the record's own id, one row per
/// platform. Each pattern is the page the platform itself links for that id
/// (the source's own URL field carries the same shape where it is filled:
/// 온통청년 `ythPlcyDetail/{plcyNo}`, 정부24 `상세조회URL`, 복지로
/// `servDtlLink` with 01 = 중앙부처 and 02 = 지자체), so a record whose URL
/// field is empty or not HTTPS still reaches its own page, never a homepage.
struct PlatformDetail {
    source_type: &'static str,
    field: &'static str,
    id_key: &'static str,
    prefix: &'static str,
    suffix: &'static str,
}

const PLATFORM_DETAILS: &[PlatformDetail] = &[
    PlatformDetail {
        source_type: "youth_center",
        field: "youthcenter_detail",
        id_key: "plcyNo",
        prefix: "https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/",
        suffix: "",
    },
    PlatformDetail {
        source_type: "gov_benefits",
        field: "gov24_detail",
        id_key: "서비스ID",
        prefix: "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/",
        suffix: "",
    },
    PlatformDetail {
        source_type: "national_welfare",
        field: "bokjiro_detail",
        id_key: "servId",
        prefix:
            "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=",
        suffix: "&wlfareInfoReldBztpCd=01",
    },
    PlatformDetail {
        source_type: "local_welfare",
        field: "bokjiro_detail",
        id_key: "servId",
        prefix:
            "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=",
        suffix: "&wlfareInfoReldBztpCd=02",
    },
];
/// Ids are short alphanumerics (`WLF00000024`, `000000465790`,
/// `20261019005400214010`); anything else builds no URL.
const MAX_ID_LEN: usize = 40;

/// The platform detail URL of one record and its id, if its source has one.
pub fn platform_detail(source_type: &str, raw: &Value) -> Option<(&'static str, String, String)> {
    let row = PLATFORM_DETAILS
        .iter()
        .find(|p| p.source_type == source_type)?;
    let id = text_of(raw, row.id_key)?.trim();
    (!id.is_empty() && id.len() <= MAX_ID_LEN && id.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| {
            (
                row.field,
                format!("{}{id}{}", row.prefix, row.suffix),
                id.to_string(),
            )
        })
}

/// Field of the 복지로 detail's related homepages.
pub const HOMEPAGE_FIELD: &str = "inqplHmpgReldList";

impl Builder {
    /// Adds the record's platform page unless a source field already links
    /// that platform's page of the same id (in whatever URL shape).
    fn platform_detail(&mut self, source_type: &str, raw: &Value) {
        let built = platform_detail(source_type, raw).filter(|(_, url, id)| {
            let kind = super::classify::portal_kind(url);
            !self.found.iter().any(|(_, found, free, _)| {
                !free && super::classify::portal_kind(found) == kind && found.contains(id.as_str())
            })
        });
        match built {
            Some((field, url, _)) => self.field(field, Some(&url)),
            None => self.skip(),
        }
    }
}

/// Output of [`extract`].
#[derive(Debug, Default)]
pub struct Extracted {
    pub candidates: Vec<Candidate>,
    /// Fields whose input was missing from this read (a failed detail call):
    /// their stored candidates are kept, not removed.
    pub unknown_fields: Vec<&'static str>,
}

/// Candidates of one programme. `detail` is the gov24 `serviceDetail` row
/// or the kept 복지로 (중앙부처) detail (`None` when it was not read);
/// `approved` lists approved source domains.
pub fn extract(
    source_type: &str,
    official_url: Option<&str>,
    raw: &Value,
    detail: Option<&Value>,
    approved: &[String],
) -> Extracted {
    let mut b = Builder {
        found: Vec::new(),
        fields: 0,
    };
    let mut unknown_fields = Vec::new();
    match source_type {
        "youth_center" => {
            b.site("aplyUrlAddr", APPLY_URL_HTTPS, text_of(raw, "aplyUrlAddr"));
            b.field("refUrlAddr1", text_of(raw, "refUrlAddr1"));
            b.field("refUrlAddr2", text_of(raw, "refUrlAddr2"));
            b.text("plcyAplyMthdCn_text", text_of(raw, "plcyAplyMthdCn"));
            b.text("etcMttrCn_text", text_of(raw, "etcMttrCn"));
            b.platform_detail(source_type, raw);
        }
        "gov_benefits" => {
            match detail {
                Some(row) => b.site(
                    "온라인신청사이트URL",
                    ONLINE_SITE_HTTPS,
                    text_of(row, "온라인신청사이트URL"),
                ),
                None => {
                    b.skip();
                    unknown_fields.extend(["온라인신청사이트URL", ONLINE_SITE_HTTPS])
                }
            }
            b.text("접수기관_text", text_of(raw, "접수기관"));
            b.text("신청기한_text", text_of(raw, "신청기한"));
            b.field("상세조회URL", text_of(raw, "상세조회URL"));
        }
        "local_welfare" | "national_welfare" => b.field("servDtlLink", text_of(raw, "servDtlLink")),
        "scholarship" => b.field("홈페이지 주소", text_of(raw, "홈페이지 주소")),
        _ => {}
    }
    b.field("official_url", official_url);
    // Added after every field that existed before them, so the ranks of the
    // older fields (and the stored input hash of programmes that gain
    // nothing) stay as they were.
    match source_type {
        "gov_benefits" | "local_welfare" | "national_welfare" => {
            b.platform_detail(source_type, raw)
        }
        _ => {}
    }
    if source_type == "national_welfare" {
        // The 복지로 detail's related homepages: the agency's own site.
        // `None`: the detail was not read; its stored candidates are kept.
        let base = b.next_base();
        match detail {
            Some(row) => {
                let urls = row
                    .get(crate::sources::national_welfare::HOMEPAGES_KEY)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter_map(normalize)
                    .take(MAX_TEXT_URLS);
                for (k, url) in urls.enumerate() {
                    b.found.push((HOMEPAGE_FIELD, url, false, base + k as i16));
                }
            }
            None => unknown_fields.push(HOMEPAGE_FIELD),
        }
    }

    // Hosts the source itself named for this programme.
    let agency: Vec<String> = b
        .found
        .iter()
        .filter(|(_, _, free, _)| !free)
        .map(|(_, url, _, _)| super::classify::host_of(url))
        .filter(|h| !is_shared_hosting(h) && !is_form_service(h))
        .collect();
    let mut candidates: Vec<Candidate> = Vec::new();
    for (field, url, free_text, rank) in b.found {
        if candidates.iter().any(|c| c.url == url) {
            continue;
        }
        if candidates.len() == MAX_CANDIDATES {
            break;
        }
        let host = super::classify::host_of(&url);
        let origin = origin_of(&host, field, free_text, &agency, approved);
        candidates.push(Candidate {
            field,
            field_rank: rank,
            url,
            origin,
            free_text,
        });
    }
    Extracted {
        candidates,
        unknown_fields,
    }
}

/// Design 5.4 origin rule.
pub fn origin_of(
    host: &str,
    field: &str,
    free_text: bool,
    agency: &[String],
    approved: &[String],
) -> Origin {
    if is_form_service(host) {
        return if FORM_FIELDS.contains(&field) {
            Origin::FormHost
        } else {
            Origin::Rejected
        };
    }
    let covered = |domain: &String| official_site_covers(domain, host);
    if is_public_sector(host) && !has_punycode_label(host) {
        return Origin::PublicSector;
    }
    let listed = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    // Public institutions on commercial or organisation domains that notices
    // send applicants to: one table in `mazimi_core`.
    if approved.iter().any(|d| listed(d))
        || mazimi_core::application_resources::PUBLIC_INSTITUTION_HOSTS
            .iter()
            .any(|d| listed(d))
    {
        return Origin::Allowlist;
    }
    // A URL field is the source's own statement, a city's blog post
    // included; an unvetted host is shown at most as a notice
    // (`resolve::shown`).
    if !free_text || agency.iter().any(covered) {
        return Origin::Agency;
    }
    Origin::Rejected
}

/// An application link found on a notice page: same site as the page, a
/// public HTTPS URL, not the page itself and not a homepage.
pub fn one_hop_target(page_url: &str, href: &str) -> Option<String> {
    // An unrendered template (`${item.id}`, `{{id}}`) is not a link.
    if href.contains("${") || href.contains("{{") || href.to_ascii_lowercase().contains("%7b") {
        return None;
    }
    let base = Url::parse(page_url).ok()?;
    let target = base.join(href.trim()).ok()?;
    // A link on a fetched page can carry the checker's own session or CSRF
    // token; such a URL is never shown to anyone.
    let session_key = target.query_pairs().any(|(k, _)| {
        let k = k.to_ascii_lowercase();
        ["token", "csrf", "sess", "ticket", "auth"]
            .iter()
            .any(|w| k.contains(w))
            || k.starts_with("saml")
            || matches!(k.as_str(), "sid" | "nonce" | "state" | "code")
    });
    if session_key || target.path().contains("(S(") || target.path().contains("(A(") {
        return None;
    }
    let value = target.to_string();
    let (page_host, host) = (base.host_str()?, target.host_str().unwrap_or(""));
    // An IDN host vouches only for itself (homographs).
    let same_site = if has_punycode_label(page_host) || has_punycode_label(host) {
        page_host == host
    } else {
        registrable_domain(page_host)
            .is_some_and(|d| registrable_domain(host).as_deref() == Some(&d))
    };
    (same_site
        && target.as_str() != base.as_str()
        && !is_shared_hosting(target.host_str().unwrap_or(""))
        && !super::classify::is_generic(&value))
    .then(|| normalize(&value))
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn urls(e: &Extracted) -> Vec<(&str, &str, Origin)> {
        e.candidates
            .iter()
            .map(|c| (c.field, c.url.as_str(), c.origin))
            .collect()
    }

    #[test]
    fn youth_center_keeps_every_field_in_preference_order() {
        let raw = json!({
            "aplyUrlAddr": "", "refUrlAddr1": "https://www.wonju.go.kr/www/selectBbsNttView.do?nttNo=1",
            "refUrlAddr2": "www.wonju.go.kr", "plcyNo": "20261019005400214010",
            "plcyAplyMthdCn": "온라인 접수(https://apply.wonju.go.kr/youth/aply.do?id=3).",
        });
        let e = extract(
            "youth_center",
            Some("https://www.wonju.go.kr/www/selectBbsNttView.do?nttNo=1"),
            &raw,
            None,
            &[],
        );
        assert_eq!(
            urls(&e),
            vec![
                ("refUrlAddr1", "https://www.wonju.go.kr/www/selectBbsNttView.do?nttNo=1", Origin::PublicSector),
                ("plcyAplyMthdCn_text", "https://apply.wonju.go.kr/youth/aply.do?id=3", Origin::PublicSector),
                ("youthcenter_detail", "https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/20261019005400214010", Origin::PublicSector),
            ]
        );
        assert!(e.candidates[1].free_text);
        assert!(e.candidates[0].field_rank < e.candidates[1].field_rank);
    }

    #[test]
    fn gov24_detail_comes_first_and_a_missing_detail_is_unknown_not_empty() {
        let raw = json!({"상세조회URL": "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/1", "접수기관": "주민센터"});
        let detail = json!({"온라인신청사이트URL": "https://www.bokjiro.go.kr/ssis-tbu/apply/1"});
        let e = extract("gov_benefits", None, &raw, Some(&detail), &[]);
        assert_eq!(e.candidates[0].field, "온라인신청사이트URL");
        assert_eq!(e.candidates[1].field, "상세조회URL");
        let e = extract("gov_benefits", None, &raw, None, &[]);
        assert_eq!(
            e.unknown_fields,
            vec!["온라인신청사이트URL", "온라인신청사이트URL_https"]
        );
        assert_eq!(e.candidates.len(), 1);
    }

    /// Production 2026-12-24: 서울 청년수당 names http://youth.seoul.go.kr.
    #[test]
    fn an_http_application_site_is_a_candidate_in_its_https_form() {
        let raw = json!({"상세조회URL": "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/1"});
        for (written, field, url) in [
            (
                "http://youth.seoul.go.kr",
                ONLINE_SITE_HTTPS,
                "https://youth.seoul.go.kr",
            ),
            (
                "www.kosaf.go.kr/a",
                ONLINE_SITE_HTTPS,
                "https://www.kosaf.go.kr/a",
            ),
            (
                "https://www.gijang.go.kr/i.do?a=1&amp;b=2",
                "온라인신청사이트URL",
                "https://www.gijang.go.kr/i.do?a=1&b=2",
            ),
        ] {
            let detail = json!({"온라인신청사이트URL": written});
            let e = extract("gov_benefits", None, &raw, Some(&detail), &[]);
            assert_eq!(
                (e.candidates[0].field, e.candidates[0].url.as_str()),
                (field, url)
            );
            assert_eq!(e.candidates[0].field_rank, 0);
            assert_eq!(e.candidates[1].field, "상세조회URL");
        }
        for nothing in ["전화문의", "http://www.gov.kr", "http://27.101.50.23/", ""] {
            let detail = json!({"온라인신청사이트URL": nothing});
            let e = extract("gov_benefits", None, &raw, Some(&detail), &[]);
            assert_eq!(e.candidates.len(), 1, "{nothing}");
        }
    }

    /// One table of platform detail pages: built from the record's own id
    /// when no source field links that page, never from a malformed id, and
    /// ranked after every older field so their ranks do not move.
    #[test]
    fn platform_detail_pages_are_built_from_the_record_id_only_when_missing() {
        // 정부24: no 상세조회URL in this read.
        let e = extract(
            "gov_benefits",
            None,
            &json!({"서비스ID": "000000465790"}),
            Some(&json!({})),
            &[],
        );
        assert_eq!(
            urls(&e),
            vec![(
                "gov24_detail",
                "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/000000465790",
                // gov.kr is not under .go.kr: the same origin as 상세조회URL.
                Origin::Agency
            )]
        );
        // The source's own detail link of the same id wins; nothing is added.
        let raw = json!({"서비스ID": "000000465790", "상세조회URL": "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/000000465790?x=1"});
        let e = extract("gov_benefits", None, &raw, Some(&json!({})), &[]);
        assert_eq!(e.candidates.len(), 1);
        assert_eq!(e.candidates[0].field, "상세조회URL");
        // 복지로: 01 = 중앙부처, 02 = 지자체; an http servDtlLink is not offered.
        let e = extract(
            "national_welfare",
            None,
            &json!({"servId": "WLF00000024", "servDtlLink": "http://www.bokjiro.go.kr/x"}),
            Some(&json!({})),
            &[],
        );
        assert_eq!(
            urls(&e),
            vec![(
                "bokjiro_detail",
                "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000024&wlfareInfoReldBztpCd=01",
                Origin::PublicSector
            )]
        );
        let local = json!({"servId": "WLF00004882"});
        assert!(
            extract("local_welfare", None, &local, None, &[]).candidates[0]
                .url
                .ends_with("wlfareInfoId=WLF00004882&wlfareInfoReldBztpCd=02")
        );
        let linked = json!({"servId": "WLF00004882", "servDtlLink": "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00004882"});
        let e = extract("local_welfare", None, &linked, None, &[]);
        assert_eq!(e.candidates.len(), 1);
        assert_eq!(e.candidates[0].field, "servDtlLink");
        // A malformed id builds nothing.
        for id in ["", "WLF/../1", "a b", "WLF00004882&x=1", &"9".repeat(41)] {
            let e = extract("local_welfare", None, &json!({ "servId": id }), None, &[]);
            assert!(e.candidates.is_empty(), "{id}");
        }
        // Older fields keep their ranks: official_url still ranks before the
        // built page.
        let raw = json!({"servId": "WLF00004882"});
        let e = extract(
            "local_welfare",
            Some("https://www.busan.go.kr/welfare/1"),
            &raw,
            None,
            &[],
        );
        assert_eq!(e.candidates[0].field, "official_url");
        assert_eq!(e.candidates[0].field_rank, FIELD_RANK_STEP);
        assert_eq!(e.candidates[1].field, "bokjiro_detail");
    }

    /// The built 복지로 page is the very URL 복지로 serves for the record: the
    /// two pages fetched from 복지로 (tests/fixtures/apply_links) carry the id
    /// and business code the URL names, and a production local record's
    /// servDtlLink (apps/mobile/scripts/apply-steps-fixture.json) is the same
    /// string. No fixture holds a real 정부24 서비스ID beside its 상세조회URL.
    #[test]
    fn built_bokjiro_pages_equal_the_links_bokjiro_itself_serves() {
        for (source, id, code, html) in [
            (
                "national_welfare",
                "WLF00000078",
                "01",
                include_str!("../../tests/fixtures/apply_links/bokjiro_national_online.html"),
            ),
            (
                "local_welfare",
                "WLF00006018",
                "02",
                include_str!("../../tests/fixtures/apply_links/bokjiro_local_offline.html"),
            ),
        ] {
            assert!(html.contains(&format!(
                r#"\"wlfareInfoId\":\"{id}\",\"wlfareInfoReldBztpCd\":\"{code}\""#
            )));
            let (_, url, _) = platform_detail(source, &json!({ "servId": id })).unwrap();
            assert_eq!(url, format!("https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId={id}&wlfareInfoReldBztpCd={code}"));
        }
        let served = "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00002785&wlfareInfoReldBztpCd=02";
        let raw = json!({"servId": "WLF00002785", "servDtlLink": served});
        assert_eq!(platform_detail("local_welfare", &raw).unwrap().1, served);
        // Same URL: one candidate, the source's own field.
        let e = extract("local_welfare", Some(served), &raw, None, &[]);
        assert_eq!(
            urls(&e),
            vec![("servDtlLink", served, Origin::PublicSector)]
        );
    }

    /// The 복지로 (중앙부처) detail's related homepages become candidates;
    /// an unread detail keeps the stored ones (unknown, not empty).
    #[test]
    fn welfare_related_homepages_are_candidates_and_an_unread_detail_is_unknown() {
        let raw = json!({"servId": "WLF00000024", "servDtlLink": "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000024&wlfareInfoReldBztpCd=01"});
        let detail = json!({"inqplHmpgReldList": ["https://idolbom.go.kr/", "http://www.old.go.kr/", "https://www.myhome.go.kr/hws/portal/cont/selectContRentalView.do"]});
        let e = extract("national_welfare", None, &raw, Some(&detail), &[]);
        let fields: Vec<_> = e
            .candidates
            .iter()
            .map(|c| (c.field, c.url.as_str()))
            .collect();
        assert_eq!(
            fields,
            vec![
                ("servDtlLink", "https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId=WLF00000024&wlfareInfoReldBztpCd=01"),
                (HOMEPAGE_FIELD, "https://idolbom.go.kr/"),
                (HOMEPAGE_FIELD, "https://www.myhome.go.kr/hws/portal/cont/selectContRentalView.do"),
            ]
        );
        assert!(e.candidates.iter().all(|c| !c.free_text));
        assert!(e.unknown_fields.is_empty());
        let e = extract("national_welfare", None, &raw, None, &[]);
        assert_eq!(e.unknown_fields, vec![HOMEPAGE_FIELD]);
        // Other sources never read a homepage list.
        let e = extract("local_welfare", None, &raw, Some(&detail), &[]);
        assert!(e.candidates.iter().all(|c| c.field != HOMEPAGE_FIELD));
    }

    /// The audit's malformed kosaf URLs and the 온통청년 admin console, by rule.
    #[test]
    fn repair_and_rejection_rules() {
        assert_eq!(
            normalize(
                "https://www.kosaf.go.kr/ko/tuition.dopg=tuition04_11_01&naviParam=HD01020601"
            )
            .as_deref(),
            Some("https://www.kosaf.go.kr/ko/tuition.do?pg=tuition04_11_01&naviParam=HD01020601")
        );
        assert_eq!(
            normalize("https://www.kosaf.go.kr/ko/tuition.do?pg=tuition19").as_deref(),
            Some("https://www.kosaf.go.kr/ko/tuition.do?pg=tuition19")
        );
        assert_eq!(
            normalize("https://www.example.go.kr/a/view.do"),
            Some("https://www.example.go.kr/a/view.do".into())
        );
        assert!(normalize("https://www.youthcenter.go.kr/manageYthPlcy/ythPlcyManageMain/ythPlcyManageRegistry/ypmRegistryStep01").is_none());
        for bad in [
            "http://www.gijang.go.kr/",
            "www.kosaf.go.kr",
            "javascript:alert(1)",
            "https://u:p@x.go.kr/a",
            "https://127.0.0.1/a",
            "",
        ] {
            assert!(normalize(bad).is_none(), "{bad}");
        }
        assert_eq!(
            normalize(" https://www.x.go.kr/apply). ").as_deref(),
            Some("https://www.x.go.kr/apply")
        );
        assert_eq!(
            normalize(
                "https://www.atfis.or.kr/home/intern/application.do;jsessionid=FC63A0953?act=agree"
            )
            .as_deref(),
            Some("https://www.atfis.or.kr/home/intern/application.do?act=agree")
        );
    }

    #[test]
    fn origin_rule_limits_form_services_and_free_text() {
        let agency = vec![
            "www.wonju.go.kr".to_string(),
            "www.youth-wonju.or.kr".to_string(),
        ];
        assert_eq!(
            origin_of("forms.gle", "aplyUrlAddr", false, &agency, &[]),
            Origin::FormHost
        );
        assert_eq!(
            origin_of("docs.google.com", "refUrlAddr1", false, &agency, &[]),
            Origin::Rejected
        );
        assert_eq!(
            origin_of("docs.google.com", "plcyAplyMthdCn_text", true, &agency, &[]),
            Origin::Rejected
        );
        assert_eq!(
            origin_of(
                "apply.youth-wonju.or.kr",
                "plcyAplyMthdCn_text",
                true,
                &agency,
                &[]
            ),
            Origin::Agency
        );
        assert_eq!(
            origin_of(
                "www.work24.go.kr",
                "plcyAplyMthdCn_text",
                true,
                &agency,
                &[]
            ),
            Origin::PublicSector
        );
        assert_eq!(
            origin_of(
                "apply.jobaba.net",
                "plcyAplyMthdCn_text",
                true,
                &agency,
                &[]
            ),
            Origin::Allowlist
        );
        assert_eq!(
            origin_of(
                "shop.example.com",
                "plcyAplyMthdCn_text",
                true,
                &agency,
                &[]
            ),
            Origin::Rejected
        );
        assert_eq!(
            origin_of("blog.naver.com", "refUrlAddr1", false, &agency, &[]),
            Origin::Agency
        );
        assert_eq!(
            origin_of("blog.naver.com", "plcyAplyMthdCn_text", true, &agency, &[]),
            Origin::Rejected
        );
        assert_eq!(
            origin_of("www.kupc.or.kr", "refUrlAddr1", false, &agency, &[]),
            Origin::Agency
        );
        assert_eq!(
            origin_of(
                "blog.naver.com",
                "plcyAplyMthdCn_text",
                true,
                &agency,
                &["blog.naver.com".into()]
            ),
            Origin::Allowlist
        );
    }

    #[test]
    fn one_hop_targets_stay_on_the_notice_site() {
        let page = "https://www.wonju.go.kr/www/selectBbsNttView.do?nttNo=1";
        assert_eq!(
            one_hop_target(page, "/youth/aplyReqst.do?id=3").as_deref(),
            Some("https://www.wonju.go.kr/youth/aplyReqst.do?id=3")
        );
        assert_eq!(
            one_hop_target(page, "https://apply.wonju.go.kr/form/3").as_deref(),
            Some("https://apply.wonju.go.kr/form/3")
        );
        let idn = "https://www.xn--hc0by27bu6atul3dc6t.kr/main/rentSubsidy";
        assert!(one_hop_target(idn, "/main/rentSubsidy/service").is_some());
        assert!(one_hop_target(idn, "https://other.xn--hc0by27bu6atul3dc6t.kr/a").is_none());
        for href in [
            "https://forms.gle/x",
            "https://evil.example/apply",
            "javascript:void(0)",
            "/",
            "/main.do",
            page,
            "/pbanc/view/${item.no}",
            "/pbanc/view/$%7Bitem.no%7D",
        ] {
            assert!(one_hop_target(page, href).is_none(), "{href}");
        }
    }

    #[test]
    fn review_follow_ups_on_origins_ranks_and_session_links() {
        let agency = vec!["www.wonju.go.kr".to_string()];
        assert_eq!(
            origin_of("www.wonju.go.kr", "refUrlAddr1", false, &agency, &[]),
            Origin::PublicSector
        );
        assert_eq!(
            origin_of(
                "apply.wonju.go.kr",
                "plcyAplyMthdCn_text",
                true,
                &agency,
                &[]
            ),
            Origin::PublicSector
        );
        assert_eq!(
            origin_of("www.kupc.or.kr", "refUrlAddr1", false, &agency, &[]),
            Origin::Agency
        );
        assert_eq!(
            normalize("HTTPS://www.x.go.kr/a").as_deref(),
            Some("https://www.x.go.kr/a")
        );
        // A missing detail keeps the other fields' ranks.
        let raw = json!({"상세조회URL": "https://www.gov.kr/portal/rcvfvrSvc/dtlEx/1"});
        let with = extract("gov_benefits", None, &raw, Some(&json!({})), &[]);
        let without = extract("gov_benefits", None, &raw, None, &[]);
        assert_eq!(
            with.candidates[0].field_rank,
            without.candidates[0].field_rank
        );
        // Free text gives at most five URLs.
        let text: String = (0..9)
            .map(|i| format!(" https://www.x.go.kr/a{i} "))
            .collect();
        let e = extract(
            "youth_center",
            None,
            &json!({"plcyAplyMthdCn": text}),
            None,
            &[],
        );
        assert_eq!(e.candidates.iter().filter(|c| c.free_text).count(), 5);
        let page = "https://www.wonju.go.kr/www/selectBbsNttView.do?nttNo=1";
        for href in [
            "/apply?_token=1",
            "/apply?__RequestVerificationToken=1",
            "/apply?ticket=ST-1",
            "/(S(abc))/apply",
            "/apply?PHPSESSID=1",
        ] {
            assert!(one_hop_target(page, href).is_none(), "{href}");
        }
    }
}
