//! 마이홈포털 공공임대주택 모집공고 (국토교통부, 공공데이터포털 15108420).
//!
//! API: https://apis.data.go.kr/1613000/HWSPR02/rsdtRcritNtcList (JSON)
//! Terms: 이용허락범위 제한 없음, 자동승인, 개발계정 1,000 calls/day.
//! Env: `MYHOME_NOTICES_ENABLED` (off unless true). The key is the
//! 공공데이터포털 account key (one per account, valid for every API the account
//! applied for): `MYHOME_NOTICE_API_KEY`, else `GOV_BENEFITS_API_KEY`.
//!
//! The provider lists one row per (공고, 주택 일련번호, 시군구): a 매입임대
//! notice covering eleven 구 comes as eleven rows. One notice is one
//! programme: rows are grouped by `pblancId` and kept whole, sorted, so the
//! record hash does not depend on the provider's row order. The house's
//! location is where the housing is, not a residence condition: income,
//! asset and 무주택 conditions are not in the API, so nothing about
//! eligibility is stated here and the programme stays 확인 필요 until a
//! condition review says otherwise.

use anyhow::{Context, Result};
use chrono::{DateTime, Datelike, FixedOffset, Months, NaiveDate, Utc};
use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use tracing::{info, warn};

use super::{
    content_hash, effective_page_size, ensure_complete, http, DataSource, PartOutcome, PartScope,
    PartState, RawRecord, SourceFetch, Superseded, Unsettled, SHORT_READ,
};
use std::future::Future;
use std::time::Duration;

pub const SOURCE: &str = "myhome_notice";
const BASE_URL: &str = "https://apis.data.go.kr/1613000/HWSPR02/rsdtRcritNtcList";
const PAGE_SIZE: u32 = 100;
const MAX_PAGES: u32 = 200;
/// Notices announced in this many months before the current one are read.
/// A notice older than that is long past its window and already closed by
/// its dates before it leaves the listing.
const LOOKBACK_MONTHS: u32 = 12;
/// Source-id prefix of every programme of this source.
const ID_PREFIX: &str = "myhome_";
/// Supply types for groups young adults are not in (영구임대: 수급자, 국가유공자,
/// 고령자 and similar). Listed by the provider's own 공급유형 name.
const EXCLUDED_SUPPLY_TYPES: &[&str] = &["영구임대"];
/// Pause between page requests.
const PAGE_DELAY: Duration = Duration::from_millis(300);

pub struct MyHomeNoticeSource {
    client: Client,
    api_key: String,
}

impl MyHomeNoticeSource {
    pub fn new(api_key: String) -> Self {
        Self {
            client: http::key_in_query_client(Some(http::public_api_user_agent())),
            api_key,
        }
    }

    /// `Ok(None)` unless `MYHOME_NOTICES_ENABLED` is true. Enabled without a
    /// key is invalid configuration: an error the daily job records, not a
    /// silent skip.
    pub fn from_env() -> Result<Option<Self>> {
        Ok(configured_key(
            std::env::var("MYHOME_NOTICES_ENABLED").ok().as_deref(),
            std::env::var("MYHOME_NOTICE_API_KEY").ok(),
            std::env::var("GOV_BENEFITS_API_KEY").ok(),
        )?
        .map(Self::new))
    }

    async fn fetch_page_text(&self, page: u32, begin: &str, end: &str) -> Result<String> {
        let response = http::send(
            self.client.get(BASE_URL).query(&[
                ("serviceKey", self.api_key.as_str()),
                ("pageNo", &page.to_string()),
                ("numOfRows", &PAGE_SIZE.to_string()),
                ("yearMtBegin", begin),
                ("yearMtEnd", end),
            ]),
            SOURCE,
        )
        .await?;
        http::text(response, SOURCE).await
    }
}

impl DataSource for MyHomeNoticeSource {
    fn name(&self) -> &'static str {
        SOURCE
    }

    async fn fetch_all(&self) -> Result<SourceFetch> {
        let (begin, end) = month_window(kst_today(Utc::now()));
        fetch_with(|page| self.fetch_page_text(page, &begin, &end), PAGE_DELAY).await
    }
}

/// Reads every page through `page_text` (the response body of one page) and
/// groups the rows into records. Any page that fails, a gateway refusal
/// included, fails the whole fetch: no partial catalogue reaches the
/// pipeline, so nothing is reconciled from it.
pub(crate) async fn fetch_with<F, Fut>(mut page_text: F, delay: Duration) -> Result<SourceFetch>
where
    F: FnMut(u32) -> Fut,
    Fut: Future<Output = Result<String>>,
{
    let mut rows = Vec::new();
    let mut page = 1u32;
    let mut total = None;
    loop {
        info!(source = SOURCE, page, "fetching page");
        let text = page_text(page).await?;
        let resp = parse_page(&text)
            .with_context(|| format!("{SOURCE}: response unreadable at page {page}"))?;
        total = resp.total.or(total);
        let fetched = resp.rows.len();
        rows.extend(resp.rows);
        if fetched == 0 {
            break;
        }
        let page_size = effective_page_size(resp.page_size, fetched, PAGE_SIZE);
        if (fetched as u64) < page_size || total.is_some_and(|t| u64::from(page) * page_size >= t) {
            break;
        }
        anyhow::ensure!(page < MAX_PAGES, "{SOURCE}: pagination limit exceeded");
        page += 1;
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
    }
    let complete = ensure_complete(SOURCE, rows.len(), total);
    let fetch = group_notices(rows, complete);
    info!(
        source = SOURCE,
        notices = fetch.records.len(),
        rows = fetch.upstream_seen,
        complete,
        "fetch complete"
    );
    Ok(fetch)
}

/// The Korean calendar day of `now`.
fn kst_today(now: DateTime<Utc>) -> NaiveDate {
    now.with_timezone(&FixedOffset::east_opt(9 * 3_600).expect("KST offset"))
        .date_naive()
}

/// The key to use, `None` when the source is off. Enabled ("1", "true",
/// "yes") without a key is an error naming the variables, never their values.
fn configured_key(
    enabled: Option<&str>,
    own: Option<String>,
    account: Option<String>,
) -> Result<Option<String>> {
    let on = enabled
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);
    if !on {
        return Ok(None);
    }
    match pick_key(own, account) {
        Some(key) => Ok(Some(key)),
        None => anyhow::bail!(
            "MYHOME_NOTICES_ENABLED is set but neither MYHOME_NOTICE_API_KEY nor GOV_BENEFITS_API_KEY is"
        ),
    }
}

/// `MYHOME_NOTICE_API_KEY`, else the account key `GOV_BENEFITS_API_KEY`.
#[cfg(test)]
fn api_key_from_env() -> Option<String> {
    pick_key(
        std::env::var("MYHOME_NOTICE_API_KEY").ok(),
        std::env::var("GOV_BENEFITS_API_KEY").ok(),
    )
}

/// The first non-blank key, trimmed.
fn pick_key(own: Option<String>, account: Option<String>) -> Option<String> {
    [own, account]
        .into_iter()
        .flatten()
        .map(|key| key.trim().to_string())
        .find(|key| !key.is_empty())
}

/// `yearMtBegin`/`yearMtEnd` (YYYYMM) covering [`LOOKBACK_MONTHS`] before
/// the month of `today` through that month.
fn month_window(today: NaiveDate) -> (String, String) {
    let first = today.with_day(1).unwrap_or(today);
    let begin = first
        .checked_sub_months(Months::new(LOOKBACK_MONTHS))
        .unwrap_or(first);
    (
        begin.format("%Y%m").to_string(),
        first.format("%Y%m").to_string(),
    )
}

#[derive(Debug, Default)]
struct Page {
    rows: Vec<Map<String, Value>>,
    total: Option<u64>,
    page_size: Option<u64>,
}

/// One response page. The gateway and the provider answer errors in their own
/// envelopes (`resultCode` other than `00`, or a non-JSON gateway body); both
/// fail the page with a fixed message, never the provider's text.
fn parse_page(text: &str) -> Result<Page> {
    let value: Value = serde_json::from_str(text).context("not JSON")?;
    // The data.go.kr gateway's own refusal (key not registered for this API,
    // quota spent): only its reason code is kept.
    if let Some(reason) = value.pointer("/OpenAPI_ServiceResponse/cmmMsgHeader/returnReasonCode") {
        anyhow::bail!(
            "gateway refused the request (reason {})",
            scalar_text(reason)
        );
    }
    let root = value.get("response").unwrap_or(&value);
    let code = root
        .pointer("/header/resultCode")
        .map(scalar_text)
        .context("no resultCode")?;
    anyhow::ensure!(code == "00", "provider rejected the request (code {code})");
    let body = root.get("body").context("no body")?;
    // `item` holds the rows; some gateways nest it under `items`. One row
    // can come as an object, no rows as "" or nothing.
    let item = body
        .get("item")
        .or_else(|| body.pointer("/items/item"))
        .or_else(|| body.get("items"));
    let rows = match item {
        Some(Value::Array(list)) => list.iter().filter_map(|v| v.as_object().cloned()).collect(),
        Some(Value::Object(map)) if !map.contains_key("item") => vec![map.clone()],
        _ => Vec::new(),
    };
    Ok(Page {
        rows,
        total: body.get("totalCount").and_then(number),
        page_size: body.get("numOfRows").and_then(number),
    })
}

/// Rows grouped into one record per notice. Rows of an excluded supply type
/// are dropped, and a notice left with no rows is listed but not kept
/// (`filtered_out`). A notice that a listed 정정공고 replaces
/// (`beforePblancId`) is `superseded`. A row without its notice id is set
/// aside.
fn group_notices(rows: Vec<Map<String, Value>>, complete: bool) -> SourceFetch {
    let seen = rows.len();
    let mut set_aside = 0usize;
    let mut by_notice: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for row in rows {
        match row
            .get("pblancId")
            .map(scalar_text)
            .filter(|s| !s.is_empty())
        {
            Some(id) => by_notice.entry(id).or_default().push(Value::Object(row)),
            None => set_aside += 1,
        }
    }
    // Replaced id → the notice naming it as `beforePblancId` (the smallest,
    // when several do).
    let mut named_by: BTreeMap<String, String> = BTreeMap::new();
    for (id, rows) in &by_notice {
        for old in rows.iter().filter_map(|row| text(row, "beforePblancId")) {
            if &old != id {
                named_by.entry(old).or_insert_with(|| id.clone());
            }
        }
    }
    let replaced_by: BTreeMap<String, String> = named_by
        .keys()
        .filter_map(|id| final_replacement(id, &named_by).map(|by| (id.clone(), by)))
        .collect();

    let mut records = Vec::new();
    let mut filtered_out = Vec::new();
    let mut superseded = Vec::new();
    for (id, mut rows) in by_notice {
        let source_id = format!("{ID_PREFIX}{id}");
        if let Some(by) = replaced_by.get(&id) {
            superseded.push(Superseded {
                source_id,
                by: format!("{ID_PREFIX}{by}"),
            });
            continue;
        }
        rows.retain(|row| {
            !text(row, "suplyTyNm").is_some_and(|t| EXCLUDED_SUPPLY_TYPES.contains(&t.as_str()))
        });
        if rows.is_empty() {
            filtered_out.push(source_id);
            continue;
        }
        // Site order (주택 일련번호, 시도, 시군구), the hash breaking ties.
        rows.sort_by_cached_key(|row| {
            (
                row.get("houseSn").and_then(number).unwrap_or(0),
                text(row, "brtcNm"),
                text(row, "signguNm"),
                content_hash(row),
            )
        });
        rows.dedup();
        let payload = json!({ "pblancId": id, "rows": rows });
        records.push(RawRecord {
            source_id,
            content_hash: content_hash(&payload),
            payload,
        });
    }

    let state = if complete {
        PartState::Settled
    } else {
        PartState::Unsettled(Unsettled {
            code: SHORT_READ,
            detail: "the page loop did not reach the provider's total".into(),
        })
    };
    SourceFetch {
        parts: vec![PartOutcome {
            scope: PartScope::Whole,
            state,
            seen,
            kept: records.len(),
            set_aside,
        }],
        upstream_seen: seen,
        records,
        filtered_out,
        set_aside_ids: Vec::new(),
        superseded,
    }
}

/// The notice a chain of corrections from `id` ends at (A ← B ← C: C), or
/// `None` when the chain runs into a cycle: then no notice of it has a final
/// replacement and every one is kept.
fn final_replacement(id: &str, named_by: &BTreeMap<String, String>) -> Option<String> {
    let mut visited = BTreeSet::from([id.to_string()]);
    let mut current = named_by.get(id)?;
    while let Some(next) = named_by.get(current) {
        if !visited.insert(current.clone()) {
            return None;
        }
        current = next;
    }
    (!visited.contains(current)).then(|| current.clone())
}

/// The fetch a recorded response page makes, without the network.
#[cfg(test)]
pub(crate) fn fetch_from_page(text: &str) -> Result<SourceFetch> {
    let page = parse_page(text)?;
    let complete = ensure_complete(SOURCE, page.rows.len(), page.total);
    Ok(group_notices(page.rows, complete))
}

/// A JSON scalar as trimmed text (`"21394"` and `21394` alike).
fn scalar_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// A count or amount: a number or numeric string. The provider fills a field
/// it has no value for with 0 or "", so neither is a value.
fn number(value: &Value) -> Option<u64> {
    let n = match value {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().replace(',', "").parse().ok(),
        _ => None,
    }?;
    (n > 0).then_some(n)
}

fn text(row: &Value, key: &str) -> Option<String> {
    row.get(key).map(scalar_text).filter(|s| !s.is_empty())
}

fn date(row: &Value, key: &str) -> Option<NaiveDate> {
    let raw = text(row, key)?;
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if digits.len() != 8 {
        return None;
    }
    NaiveDate::parse_from_str(&digits, "%Y%m%d").ok()
}

// ── Normalization ────────────────────────────────────────────────────────────

/// The housing facts of a notice (`normalized_payload.housing`). Only what
/// the provider states: 입주 예정일 and income, asset and 무주택 conditions
/// are not in the API and are read from the notice itself.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HousingNotice {
    pub notice_id: String,
    /// 공급유형 (행복주택, 국민임대, 매입임대, 전세임대, 통합공공임대 …): the
    /// scheme a policy programme of the same name describes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheme: Option<String>,
    /// 주택유형 (아파트, 다가구주택 …).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub house_type: Option<String>,
    /// 일반공고, 정정공고 …
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice_kind: Option<String>,
    /// The notice this one corrects (`beforePblancId`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces_notice_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub announced_on: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub winners_on: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact: Option<String>,
    /// Units offered across all sites, when stated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supply_count: Option<u64>,
    /// 대표 임대보증금 and 월 임대료 (원): the value every site that states
    /// one agrees on, else none. A representative figure, never a range
    /// bound: the specification names the fields 최소 임대보증금 and 최소 월
    /// 임대료, but what they cover (unit types, rounds) is unconfirmed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub representative_deposit_won: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub representative_monthly_rent_won: Option<u64>,
    pub sites: Vec<HousingSite>,
}

/// One listed site (주택 일련번호 × 시군구) of a notice.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HousingSite {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complex_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sido: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub district: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub households: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supply_count: Option<u64>,
    /// The site's `rentGtn` and `mtRntchrg` as stated (원); see
    /// [`HousingNotice::representative_deposit_won`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deposit_won: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monthly_rent_won: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub heating: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail_url: Option<String>,
}

fn rows_of(p: &Value) -> Vec<&Value> {
    p["rows"]
        .as_array()
        .map(|rows| rows.iter().filter(|r| r.is_object()).collect())
        .unwrap_or_default()
}

/// The first non-empty value of `key` over the rows (fields every row of a
/// notice repeats).
fn first_text(rows: &[&Value], key: &str) -> Option<String> {
    rows.iter().find_map(|row| text(row, key))
}

/// A public https URL in the API's own canonical form (the rule
/// `safe_official_url` serves links by); anything else is no link.
fn https_url(url: Option<String>) -> Option<String> {
    mazimi_core::source_policy::canonicalize_public_https_url(&url?)
        .ok()
        .map(|url| url.canonical_url)
}

/// The one value every stated entry has, else `None`.
fn agreed(values: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    let stated: BTreeSet<u64> = values.flatten().collect();
    (stated.len() == 1).then(|| *stated.first().expect("one value"))
}

pub fn housing_notice(p: &Value) -> HousingNotice {
    let rows = rows_of(p);
    let sites: Vec<HousingSite> = rows
        .iter()
        .map(|row| HousingSite {
            complex_name: text(row, "hsmpNm"),
            sido: text(row, "brtcNm"),
            district: text(row, "signguNm"),
            address: text(row, "fullAdres"),
            households: row.get("totHshldCo").and_then(number),
            supply_count: row
                .get("sumSuplyCo")
                .and_then(number)
                .or_else(|| row.get("suplyHoCo").and_then(number)),
            deposit_won: row.get("rentGtn").and_then(number),
            monthly_rent_won: row.get("mtRntchrg").and_then(number),
            heating: text(row, "heatMthdNm"),
            detail_url: https_url(text(row, "pcUrl")),
        })
        .collect();
    let counts: Vec<u64> = sites.iter().filter_map(|s| s.supply_count).collect();
    HousingNotice {
        notice_id: p["pblancId"].as_str().unwrap_or_default().to_string(),
        scheme: first_text(&rows, "suplyTyNm"),
        house_type: first_text(&rows, "houseTyNm"),
        notice_kind: first_text(&rows, "sttusNm"),
        replaces_notice_id: first_text(&rows, "beforePblancId"),
        announced_on: rows.iter().find_map(|r| date(r, "rcritPblancDe")),
        winners_on: rows.iter().find_map(|r| date(r, "przwnerPresnatnDe")),
        contact: first_text(&rows, "refrnc"),
        // A count missing from any site leaves the total unknown.
        supply_count: (!counts.is_empty() && counts.len() == sites.len())
            .then(|| counts.iter().sum()),
        representative_deposit_won: agreed(sites.iter().map(|s| s.deposit_won)),
        representative_monthly_rent_won: agreed(sites.iter().map(|s| s.monthly_rent_won)),
        sites,
    }
}

/// Where the housing is: the sido of every site, with their 시·군·구 when
/// every site names one that resolves. A site without a resolvable sido
/// makes the whole location unknown.
fn supply_scope(rows: &[&Value]) -> crate::regions::Scope {
    use crate::regions::{provider_districts, province_label, Scope, UNKNOWN};
    let mut regions = BTreeSet::new();
    let mut districts = BTreeSet::new();
    let mut every_district = !rows.is_empty();
    for row in rows {
        let sido = text(row, "brtcNm").unwrap_or_default();
        let district = text(row, "signguNm");
        let sido_regions = if sido.is_empty() {
            vec![UNKNOWN.to_string()]
        } else {
            province_label(&sido, district.as_deref())
        };
        if sido_regions.iter().any(|r| r == UNKNOWN) {
            return Scope {
                regions: vec![UNKNOWN.into()],
                districts: None,
                note: Some(crate::regions::NOTE_HOUSING_SUPPLY_LOCATION),
            };
        }
        regions.extend(sido_regions);
        match district.and_then(|d| provider_districts(&format!("{sido} {d}"))) {
            Some(codes) => districts.extend(codes),
            None => every_district = false,
        }
    }
    Scope {
        regions: regions.into_iter().collect(),
        districts: (every_district && !districts.is_empty())
            .then(|| districts.into_iter().collect()),
        note: Some(crate::regions::NOTE_HOUSING_SUPPLY_LOCATION),
    }
}

/// National suppliers of public housing.
const NATIONAL_SUPPLIERS: &[&str] = &["LH", "한국토지주택공사", "HUG", "주택도시보증공사"];
/// Abbreviations local housing corporations list themselves under.
const LOCAL_SUPPLIER_ABBREVIATIONS: &[&str] = &["SH", "GH", "iH", "IH"];
/// Name endings of local public corporations (지방공기업법 지방공사):
/// 서울주택도시공사, 부산도시공사, 대구도시개발공사, 경북개발공사 ….
const LOCAL_SUPPLIER_ENDINGS: &[&str] = &["도시공사", "개발공사"];

/// `government` for a national supplier, `municipality` for a local public
/// corporation, `None` (logged) for a supplier neither list names.
fn supplier_kind(name: &str) -> Option<&'static str> {
    let name = name.trim();
    if NATIONAL_SUPPLIERS.contains(&name) {
        Some("government")
    } else if LOCAL_SUPPLIER_ABBREVIATIONS.contains(&name)
        || LOCAL_SUPPLIER_ENDINGS.iter().any(|end| name.ends_with(end))
    {
        Some("municipality")
    } else {
        warn!(
            source = SOURCE,
            supplier = name,
            "unknown housing supplier; provider kind left unset"
        );
        None
    }
}

/// "경상남도 창녕군", "서울특별시 도봉구 외 10곳".
fn location_label(sites: &[HousingSite]) -> Option<String> {
    let mut places: Vec<String> = Vec::new();
    for site in sites {
        let place = [site.sido.as_deref(), site.district.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ");
        if !place.is_empty() && !places.contains(&place) {
            places.push(place);
        }
    }
    let first = places.first()?.clone();
    Some(match places.len() {
        1 => first,
        n => format!("{first} 외 {}곳", n - 1),
    })
}

/// Whole won as Korean text: 12,900,000 → "1,290만 원", 150,000,000 →
/// "1억 5,000만 원", 65,460 → "65,460원".
fn won(amount: u64) -> String {
    fn grouped(n: u64) -> String {
        let digits = n.to_string();
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    }
    if amount < 10_000 || !amount.is_multiple_of(10_000) {
        return format!("{}원", grouped(amount));
    }
    let man = amount / 10_000;
    match (man / 10_000, man % 10_000) {
        (0, rest) => format!("{}만 원", grouped(rest)),
        (eok, 0) => format!("{}억 원", grouped(eok)),
        (eok, rest) => format!("{}억 {}만 원", grouped(eok), grouped(rest)),
    }
}

fn summary(h: &HousingNotice) -> Option<String> {
    let mut parts: Vec<String> = [h.scheme.clone(), h.house_type.clone()]
        .into_iter()
        .flatten()
        .collect();
    parts.extend(location_label(&h.sites));
    if let Some(count) = h.supply_count {
        parts.push(format!("{count}호 공급"));
    }
    if let Some(deposit) = h.representative_deposit_won {
        parts.push(format!("대표 보증금 {}", won(deposit)));
    }
    if let Some(rent) = h.representative_monthly_rent_won {
        parts.push(format!("대표 월 임대료 {}", won(rent)));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub fn normalize_myhome_notice(p: &Value) -> crate::pipeline::NormalizedProgram {
    let rows = rows_of(p);
    let housing = housing_notice(p);
    let scope = supply_scope(&rows);
    let title = first_text(&rows, "pblancNm")
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|| "Unknown".into());
    let provider_name = first_text(&rows, "suplyInsttNm");
    let provider_kind = provider_name.as_deref().and_then(supplier_kind);
    let official_url =
        https_url(first_text(&rows, "url")).or_else(|| https_url(first_text(&rows, "pcUrl")));
    // The window runs from the earliest site's start to the latest site's end.
    let start = rows.iter().filter_map(|r| date(r, "beginDe")).min();
    let end = rows.iter().filter_map(|r| date(r, "endDe")).max();
    crate::pipeline::NormalizedProgram {
        program_type: "housing".into(),
        title,
        summary: summary(&housing),
        provider_name,
        benefit_category: Some("housing".into()),
        provider_kind: provider_kind.map(Into::into),
        official_url,
        application_start_at: start.map(crate::pipeline::kst_start_of_day),
        application_end_at: end.map(crate::pipeline::kst_end_of_day),
        regions: scope.regions,
        region_districts: scope.districts,
        scope_note: scope.note,
        housing: Some(housing),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = include_str!("../../tests/fixtures/myhome_notice_page.json");

    fn fixture_fetch() -> SourceFetch {
        fetch_from_page(PAGE).unwrap()
    }

    fn record<'a>(fetch: &'a SourceFetch, id: &str) -> &'a RawRecord {
        fetch
            .records
            .iter()
            .find(|r| r.source_id == format!("myhome_{id}"))
            .unwrap_or_else(|| panic!("no record {id}"))
    }

    #[test]
    fn rows_group_into_one_record_per_notice() {
        let fetch = fixture_fetch();
        assert_eq!(fetch.upstream_seen, 10);
        assert!(fetch.whole_settled());
        let ids: Vec<&str> = fetch.records.iter().map(|r| r.source_id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "myhome_21370",
                "myhome_21394",
                "myhome_21401",
                "myhome_21410"
            ]
        );
        assert_eq!(
            record(&fetch, "21394").payload["rows"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        // 21402 is 영구임대 only. 21393 is replaced by the listed 정정공고
        // 21401: retired by the pipeline, not reported as filtered out.
        assert_eq!(fetch.filtered_out, ["myhome_21402"]);
        assert_eq!(
            fetch.superseded,
            [crate::sources::Superseded {
                source_id: "myhome_21393".into(),
                by: "myhome_21401".into()
            }]
        );
        assert_eq!(fetch.parts[0].set_aside, 1);
        assert_eq!(fetch.parts[0].kept, 4);
    }

    fn notice_row(id: &str, before: &str) -> Map<String, Value> {
        json!({"pblancId": id, "beforePblancId": before, "pblancNm": "공고",
               "suplyTyNm": "행복주택", "brtcNm": "서울특별시"})
        .as_object()
        .unwrap()
        .clone()
    }

    /// A ← B ← C: both A and B are replaced by C, the notice that is kept.
    #[test]
    fn chained_corrections_resolve_to_the_final_notice() {
        let fetch = group_notices(
            vec![
                notice_row("1", ""),
                notice_row("2", "1"),
                notice_row("3", "2"),
            ],
            true,
        );
        let ids: Vec<&str> = fetch.records.iter().map(|r| r.source_id.as_str()).collect();
        assert_eq!(ids, ["myhome_3"]);
        let superseded = |old: &str, by: &str| Superseded {
            source_id: old.into(),
            by: by.into(),
        };
        assert_eq!(
            fetch.superseded,
            [
                superseded("myhome_1", "myhome_3"),
                superseded("myhome_2", "myhome_3")
            ]
        );
    }

    /// Notices naming each other (A ← B ← A) have no final notice: neither
    /// replaces the other and both are kept.
    #[test]
    fn a_correction_cycle_keeps_every_notice() {
        let fetch = group_notices(
            vec![
                notice_row("1", "2"),
                notice_row("2", "1"),
                notice_row("3", ""),
            ],
            true,
        );
        let ids: Vec<&str> = fetch.records.iter().map(|r| r.source_id.as_str()).collect();
        assert_eq!(ids, ["myhome_1", "myhome_2", "myhome_3"]);
        assert!(fetch.superseded.is_empty());
    }

    /// One 영구임대 site of a mixed notice drops that site, not the notice.
    #[test]
    fn a_mixed_notice_keeps_its_other_sites() {
        let fetch = fixture_fetch();
        let rows = record(&fetch, "21410").payload["rows"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["suplyTyNm"], "국민임대");
        let norm = normalize_myhome_notice(&record(&fetch, "21410").payload);
        assert_eq!(norm.housing.unwrap().supply_count, Some(40));
    }

    #[test]
    fn supplier_kind_comes_from_a_known_list_only() {
        let kind = |name: &str| {
            normalize_myhome_notice(&json!({"pblancId": "1", "rows": [
                {"pblancNm": "공고", "brtcNm": "서울특별시", "suplyInsttNm": name}
            ]}))
            .provider_kind
        };
        assert_eq!(kind("LH").as_deref(), Some("government"));
        assert_eq!(kind("주택도시보증공사").as_deref(), Some("government"));
        assert_eq!(kind("SH").as_deref(), Some("municipality"));
        assert_eq!(kind("부산도시공사").as_deref(), Some("municipality"));
        assert_eq!(kind("경북개발공사").as_deref(), Some("municipality"));
        assert_eq!(kind("어느 민간 시행사"), None);
    }

    #[test]
    fn official_url_is_a_public_https_url() {
        let url = |url: &str, pc: &str| {
            normalize_myhome_notice(&json!({"pblancId": "1", "rows": [
                {"pblancNm": "공고", "brtcNm": "서울특별시", "url": url, "pcUrl": pc}
            ]}))
            .official_url
        };
        let pc =
            "https://www.myhome.go.kr/hws/portal/sch/selectRsdtRcritNtcDetailView.do?pblancId=1";
        assert_eq!(url("http://apply.lh.or.kr/x", pc).as_deref(), Some(pc));
        assert_eq!(
            url("javascript:alert(1)", "http://www.myhome.go.kr/x"),
            None
        );
        assert_eq!(
            url("https://apply.lh.or.kr/a?panId=9", pc).as_deref(),
            Some("https://apply.lh.or.kr/a?panId=9")
        );
    }

    #[test]
    fn record_hash_does_not_depend_on_row_order() {
        let page = parse_page(PAGE).unwrap();
        let mut reversed = page.rows.clone();
        reversed.reverse();
        let a = group_notices(page.rows, true);
        let b = group_notices(reversed, true);
        for (x, y) in a.records.iter().zip(&b.records) {
            assert_eq!(x.source_id, y.source_id);
            assert_eq!(x.content_hash, y.content_hash);
        }
    }

    #[test]
    fn happy_housing_notice_normalizes_with_housing_payload() {
        let fetch = fixture_fetch();
        let norm = normalize_myhome_notice(&record(&fetch, "21401").payload);
        assert_eq!(norm.program_type, "housing");
        assert_eq!(norm.provider_kind.as_deref(), Some("government"));
        assert_eq!(norm.regions, ["gyeongnam"]);
        assert_eq!(
            norm.region_districts.as_deref(),
            Some(&["48740".to_string()][..])
        );
        assert_eq!(
            norm.scope_note,
            Some(crate::regions::NOTE_HOUSING_SUPPLY_LOCATION)
        );
        assert!(norm
            .official_url
            .as_deref()
            .unwrap()
            .starts_with("https://apply.lh.or.kr/"));
        // 2026-10-19 00:00 KST .. 2026-10-21 23:59:59 KST
        assert_eq!(
            norm.application_start_at.unwrap().to_rfc3339(),
            "2026-10-18T15:00:00+00:00"
        );
        assert_eq!(
            norm.application_end_at.unwrap().to_rfc3339(),
            "2026-10-21T14:59:59+00:00"
        );
        let h = norm.housing.as_ref().unwrap();
        assert_eq!(h.scheme.as_deref(), Some("행복주택"));
        assert_eq!(h.replaces_notice_id.as_deref(), Some("21393"));
        assert_eq!(h.supply_count, Some(100));
        assert_eq!(h.representative_deposit_won, Some(12_900_000));
        assert_eq!(h.representative_monthly_rent_won, Some(65_460));
        assert_eq!(h.sites[0].deposit_won, Some(12_900_000));
        assert_eq!(h.winners_on, NaiveDate::from_ymd_opt(2027, 1, 14));
        assert_eq!(
            h.sites[0].address.as_deref(),
            Some("경상남도 창녕군 영산면 영산계성로 61")
        );
        assert_eq!(
            norm.summary.as_deref(),
            Some("행복주택 · 아파트 · 경상남도 창녕군 · 100호 공급 · 대표 보증금 1,290만 원 · 대표 월 임대료 65,460원")
        );
        // No eligibility is stated from this source.
        assert_eq!((norm.min_age, norm.max_age), (None, None));
        assert!(norm.target_groups.is_none() && norm.income_median_bands.is_none());
        assert!(norm.source_rule_conditions.is_empty());
    }

    #[test]
    fn multi_district_notice_keeps_every_district_and_unknown_money() {
        let fetch = fixture_fetch();
        let norm = normalize_myhome_notice(&record(&fetch, "21394").payload);
        assert_eq!(norm.regions, ["gangwon"]);
        let districts = norm.region_districts.unwrap();
        // 강릉시 and 춘천시, each with its retired 42xxx code.
        for code in ["51150", "51110", "42150", "42110"] {
            assert!(
                districts.iter().any(|d| d == code),
                "{code} in {districts:?}"
            );
        }
        let h = norm.housing.unwrap();
        assert_eq!(h.supply_count, Some(51));
        // 0 means "not stated".
        assert_eq!(
            (
                h.representative_deposit_won,
                h.representative_monthly_rent_won
            ),
            (None, None)
        );
        assert_eq!(
            norm.summary.as_deref(),
            Some("매입임대 · 다가구주택 · 강원특별자치도 강릉시 외 1곳 · 51호 공급")
        );
    }

    #[test]
    fn a_site_without_a_district_keeps_the_sido_only() {
        let payload = json!({"pblancId": "9", "rows": [
            {"pblancNm": "공고", "brtcNm": "서울특별시", "signguNm": "도봉구"},
            {"pblancNm": "공고", "brtcNm": "부산광역시", "signguNm": ""}
        ]});
        let norm = normalize_myhome_notice(&payload);
        assert_eq!(norm.regions, ["busan", "seoul"]);
        assert!(norm.region_districts.is_none());
    }

    #[test]
    fn a_site_without_a_sido_is_unknown_location() {
        let payload = json!({"pblancId": "9", "rows": [{"pblancNm": "공고", "brtcNm": ""}]});
        let norm = normalize_myhome_notice(&payload);
        assert_eq!(norm.regions, [crate::regions::UNKNOWN]);
        assert!(norm.region_districts.is_none());
    }

    #[test]
    fn provider_errors_fail_the_page() {
        for body in [
            r#"{"response":{"header":{"resultCode":"03","resultMsg":"NODATA_ERROR"}}}"#,
            r#"{"response":{"body":{}}}"#,
            "<OpenAPI_ServiceResponse><cmmMsgHeader><returnReasonCode>30</returnReasonCode></cmmMsgHeader></OpenAPI_ServiceResponse>",
        ] {
            assert!(parse_page(body).is_err(), "{body}");
        }
        // Real gateway answer (2026-12-12) for a key without this API's 활용신청.
        let refused = parse_page(include_str!(
            "../../tests/fixtures/myhome_notice_key_not_registered.json"
        ))
        .unwrap_err();
        assert_eq!(
            refused.to_string(),
            "gateway refused the request (reason 30)"
        );
        let empty = parse_page(
            r#"{"response":{"header":{"resultCode":"00"},"body":{"totalCount":"0","item":""}}}"#,
        )
        .unwrap();
        assert!(empty.rows.is_empty());
        assert_eq!(empty.total, None);
        let nested = parse_page(
            r#"{"response":{"header":{"resultCode":"00"},"body":{"totalCount":1,"items":{"item":{"pblancId":"1"}}}}}"#,
        )
        .unwrap();
        assert_eq!(nested.rows.len(), 1);
    }

    #[test]
    fn month_window_covers_the_lookback() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 12).unwrap();
        assert_eq!(month_window(today), ("202512".into(), "202612".into()));
    }

    #[test]
    fn won_formats_korean_amounts() {
        assert_eq!(won(12_900_000), "1,290만 원");
        assert_eq!(won(65_460), "65,460원");
        assert_eq!(won(150_000_000), "1억 5,000만 원");
        assert_eq!(won(200_000_000), "2억 원");
        assert_eq!(won(5_000), "5,000원");
    }

    #[test]
    fn own_key_wins_and_the_account_key_is_the_fallback() {
        let own = || Some("own".to_string());
        let account = || Some(" account ".to_string());
        assert_eq!(pick_key(own(), account()).as_deref(), Some("own"));
        assert_eq!(pick_key(None, account()).as_deref(), Some("account"));
        assert_eq!(
            pick_key(Some("  ".into()), account()).as_deref(),
            Some("account")
        );
        assert_eq!(pick_key(None, Some(String::new())), None);
    }

    /// Sites that state different figures have no representative one; the
    /// summary never presents a figure as a lower bound.
    #[test]
    fn differing_site_figures_have_no_representative_value() {
        let payload = json!({"pblancId": "1", "rows": [
            {"pblancNm": "공고", "brtcNm": "서울특별시", "rentGtn": 10_000_000, "mtRntchrg": 100_000},
            {"pblancNm": "공고", "brtcNm": "서울특별시", "rentGtn": 20_000_000, "mtRntchrg": 0}
        ]});
        let norm = normalize_myhome_notice(&payload);
        let h = norm.housing.unwrap();
        assert_eq!(h.representative_deposit_won, None);
        assert_eq!(h.representative_monthly_rent_won, Some(100_000));
        let summary = norm.summary.unwrap();
        assert!(
            !summary.contains("부터") && !summary.contains("보증금"),
            "{summary}"
        );
    }

    #[test]
    fn enabled_without_a_key_is_a_configuration_error() {
        let key = |on: Option<&str>, own: Option<&str>, account: Option<&str>| {
            configured_key(on, own.map(Into::into), account.map(Into::into))
        };
        assert_eq!(key(None, Some("k"), None).unwrap(), None);
        assert_eq!(key(Some("false"), Some("k"), None).unwrap(), None);
        assert_eq!(
            key(Some("true"), None, Some("acct")).unwrap().as_deref(),
            Some("acct")
        );
        let error = key(Some("true"), None, Some(" ")).unwrap_err().to_string();
        assert!(error.contains("MYHOME_NOTICE_API_KEY") && error.contains("GOV_BENEFITS_API_KEY"));
    }

    #[test]
    fn the_month_window_follows_the_korean_date() {
        // 2026-11-30 16:00 UTC is 2026-12-01 01:00 in Korea.
        let now = DateTime::parse_from_rfc3339("2026-11-30T16:00:00Z")
            .unwrap()
            .to_utc();
        assert_eq!(
            month_window(kst_today(now)),
            ("202512".into(), "202612".into())
        );
    }

    // ── fetch_with: the page loop, with scripted page bodies ──────────────

    fn page_body(ids: std::ops::Range<u32>, total: Option<u64>, num_of_rows: u32) -> String {
        let items: Vec<Value> = ids
            .map(|i| json!({"pblancId": format!("{i}"), "pblancNm": "공고", "suplyTyNm": "행복주택", "brtcNm": "서울특별시"}))
            .collect();
        let mut body = json!({"numOfRows": num_of_rows, "item": items});
        if let Some(total) = total {
            body["totalCount"] = json!(total);
        }
        json!({"response": {"header": {"resultCode": "00"}, "body": body}}).to_string()
    }

    async fn scripted(pages: impl Fn(u32) -> Result<String>) -> (Result<SourceFetch>, Vec<u32>) {
        let calls = std::cell::RefCell::new(Vec::new());
        let fetch = fetch_with(
            |page| {
                calls.borrow_mut().push(page);
                std::future::ready(pages(page))
            },
            Duration::ZERO,
        )
        .await;
        (fetch, calls.into_inner())
    }

    #[tokio::test]
    async fn two_pages_are_read_to_the_total() {
        let (fetch, calls) = scripted(|page| {
            Ok(match page {
                1 => page_body(0..100, Some(150), 100),
                _ => page_body(100..150, Some(150), 100),
            })
        })
        .await;
        let fetch = fetch.unwrap();
        assert_eq!(calls, [1, 2]);
        assert_eq!((fetch.upstream_seen, fetch.records.len()), (150, 150));
        assert!(fetch.whole_settled());
    }

    #[tokio::test]
    async fn a_provider_page_size_below_the_request_is_followed() {
        let (fetch, calls) = scripted(|page| {
            let start = (page - 1) * 10;
            Ok(page_body(start..(start + 10).min(25), Some(25), 10))
        })
        .await;
        assert_eq!(calls, [1, 2, 3]);
        assert_eq!(fetch.unwrap().upstream_seen, 25);
    }

    #[tokio::test]
    async fn endless_full_pages_stop_with_an_error_at_the_page_limit() {
        let (fetch, calls) = scripted(|page| {
            let start = page * 1000;
            Ok(page_body(start..start + 100, None, 100))
        })
        .await;
        assert!(fetch.unwrap_err().to_string().contains("pagination limit"));
        assert_eq!(calls.len(), MAX_PAGES as usize);
    }

    /// A gateway refusal on a later page fails the whole fetch: no partial
    /// catalogue reaches the pipeline (no reconciliation; see the daily test
    /// `a_refused_page_leaves_stored_notices_alone`).
    #[tokio::test]
    async fn a_refusal_mid_run_fails_the_fetch() {
        let (fetch, calls) = scripted(|page| {
            Ok(match page {
                1 => page_body(0..100, Some(300), 100),
                _ => include_str!("../../tests/fixtures/myhome_notice_key_not_registered.json")
                    .to_string(),
            })
        })
        .await;
        assert_eq!(calls, [1, 2]);
        let error = format!("{:#}", fetch.unwrap_err());
        assert!(
            error.contains("gateway refused the request (reason 30)"),
            "{error}"
        );
    }

    /// Live call (needs MYHOME_NOTICE_API_KEY or GOV_BENEFITS_API_KEY):
    /// `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn live_fetch_first_page() {
        let source = MyHomeNoticeSource::new(api_key_from_env().expect("a data.go.kr key"));
        let (begin, end) = month_window(kst_today(Utc::now()));
        let page = parse_page(&source.fetch_page_text(1, &begin, &end).await.unwrap()).unwrap();
        assert!(!page.rows.is_empty());
        assert!(page.rows[0].contains_key("pblancId"));
    }
}
