//! The batch side of the consistency gate ([`crate::gate`]): one operational
//! event for each source, check and registrar, with the rows under it.
//!
//! One wrong habit of one registrar shows as many rows ("서산 rows coded for
//! 태안", "인천 enters 34–99"), so the unit a person reviews is the registrar,
//! never the row. An entry is made of
//! - the findings of one check, when there are [`BATCH`] or more of them or
//!   the check only reviews ([`crate::gate::Finding::review_only`]);
//! - an age band [`BATCH`] or more rows of one registrar share and hardly
//!   anyone else uses;
//! - a town [`BATCH`] or more titles name while no row is coded for it.
//!
//! A person's answer lasts until the rows or their values change: an event
//! with the same digest is not opened again.

use crate::gate::Finding;
use anyhow::Result;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use uuid::Uuid;

/// Rows of one registrar that make a pattern.
const BATCH: usize = 4;
/// The share of all rows with a value that one registrar must hold for the
/// value to be its own habit. In the catalogue of 2026-12-24 this leaves three
/// registrars; a band several share (19–45) stays out.
const OWN_SHARE: f64 = 0.8;
/// The registrar of the one event a mostly right check opens.
const ALL_REGISTRARS: &str = "전체 등록기관";
const PREFIX: &str = "data_gate:";
/// Programmes and examples an event lists.
const LISTED: usize = 50;
const EXAMPLES: usize = 5;

#[derive(Debug, Clone, sqlx::FromRow)]
struct Row {
    id: Uuid,
    source: String,
    title: String,
    registrar_code: Option<String>,
    registrar_name: Option<String>,
    age: Option<String>,
    zip: Option<String>,
    gate: Option<sqlx::types::Json<Vec<Finding>>>,
}

impl Row {
    fn registrar(&self) -> String {
        self.registrar_code
            .as_deref()
            .and_then(crate::agency_codes::government_of)
            .or(self.registrar_name.as_deref())
            .unwrap_or("unknown")
            .trim()
            .to_owned()
    }
}

/// What one event is about: source, check, registrar.
type Key = (String, String, String);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entry {
    /// Each row with the source's value and what it is held against.
    rows: BTreeSet<(Uuid, String, String)>,
}

impl Entry {
    fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        for (id, source, against) in &self.rows {
            for part in [&id.to_string(), source, against] {
                hasher.update(part.as_bytes());
                hasher.update([0x1f]);
            }
        }
        format!("{:x}", hasher.finalize())
    }

    fn details(&self, (source, check, registrar): &Key) -> Value {
        let examples: BTreeSet<(&str, &str)> = self
            .rows
            .iter()
            .map(|(_, source, against)| (source.as_str(), against.as_str()))
            .collect();
        json!({
            "digest": self.digest(),
            "source": source,
            "check": check,
            "registrar": registrar,
            "rows": self.rows.len(),
            "programmes": self.rows.iter().take(LISTED).map(|(id, ..)| id).collect::<Vec<_>>(),
            "examples": examples.into_iter().take(EXAMPLES)
                .map(|(source, against)| json!({"source": source, "against": against}))
                .collect::<Vec<_>>(),
        })
    }
}

fn fingerprint((source, check, registrar): &Key) -> String {
    let digest = format!("{:x}", Sha256::digest(registrar.as_bytes()));
    format!("{PREFIX}{source}:{check}:{}", &digest[..16])
}

fn entries(rows: &[Row]) -> BTreeMap<Key, Entry> {
    let mut out: BTreeMap<Key, Entry> = BTreeMap::new();
    let mut review_only: HashSet<Key> = HashSet::new();
    for row in rows {
        for finding in row.gate.iter().flat_map(|gate| &gate.0) {
            let key = (
                row.source.clone(),
                finding.check.to_string(),
                // Mostly true, whoever registers it: one event for them all.
                match finding.check == crate::gate::AGE_WITHOUT_TEXT {
                    true => ALL_REGISTRARS.to_owned(),
                    false => row.registrar(),
                },
            );
            if finding.review_only {
                review_only.insert(key.clone());
            }
            out.entry(key).or_default().rows.insert((
                row.id,
                finding.source.clone(),
                finding.against.clone(),
            ));
        }
    }
    out.retain(|key, entry| entry.rows.len() >= BATCH || review_only.contains(key));

    let mut holders: HashMap<(&str, &str), HashMap<String, Vec<Uuid>>> = HashMap::new();
    for row in rows {
        if let Some(age) = row.age.as_deref() {
            holders
                .entry((&row.source, age))
                .or_default()
                .entry(row.registrar())
                .or_default()
                .push(row.id);
        }
    }
    for ((source, age), by_registrar) in holders {
        let all: usize = by_registrar.values().map(Vec::len).sum();
        for (registrar, ids) in by_registrar {
            if ids.len() >= BATCH && ids.len() as f64 >= OWN_SHARE * all as f64 {
                let against = format!("{} of {all} rows with this band", ids.len());
                out.entry((
                    source.to_owned(),
                    "age_band_of_one_registrar".into(),
                    registrar,
                ))
                .or_default()
                .rows
                .extend(
                    ids.into_iter()
                        .map(|id| (id, age.to_owned(), against.clone())),
                );
            }
        }
    }
    towns_without_rows(rows, &mut out);
    out
}

/// Towns named at the start of a word in the titles of rows coded for one
/// other place of the same sido, while no row is coded for the town.
fn towns_without_rows(rows: &[Row], out: &mut BTreeMap<Key, Entry>) {
    use crate::district_codes::DISTRICTS;
    let coded: Vec<(&Row, crate::regions::Scope)> = rows
        .iter()
        .filter_map(|row| Some((row, row.zip.as_deref()?)))
        .map(|(row, zip)| (row, crate::regions::youth_scope(&json!({"zipCd": zip}))))
        .filter(|(_, scope)| scope.regions.len() == 1)
        .collect();
    let own: HashSet<&str> = coded
        .iter()
        .flat_map(|(_, scope)| scope.districts.iter().flatten())
        .map(String::as_str)
        .collect();
    for (code, sido, town) in DISTRICTS {
        if town.contains(' ') || own.contains(code) {
            continue;
        }
        let stem = town.trim_end_matches(['시', '군', '구']);
        let regions = crate::regions::youth(&json!({"zipCd": code}));
        let named: BTreeSet<_> = coded
            .iter()
            .filter(|(row, scope)| {
                scope.regions == regions
                    && row.title.split(|c: char| !c.is_alphanumeric()).any(|word| {
                        word.starts_with(town)
                            || (stem.chars().count() > 1
                                && word.starts_with(&format!("{stem}청년")))
                    })
            })
            .map(|(row, _)| {
                (
                    row.id,
                    row.zip.clone().unwrap_or_default(),
                    (*town).to_owned(),
                )
            })
            .collect();
        if named.len() >= BATCH {
            let key = (
                "youth_center".to_owned(),
                "town_without_rows".to_owned(),
                format!("{sido} {town}"),
            );
            out.entry(key).or_default().rows.extend(named);
        }
    }
}

async fn load(pool: &PgPool) -> Result<Vec<Row>> {
    Ok(sqlx::query_as(
        "SELECT id, source_type AS source, title,
                raw_payload->>'rgtrInstCd' AS registrar_code,
                COALESCE(raw_payload->>'rgtrInstCdNm', raw_payload->>'소관기관명',
                         raw_payload->>'ctpvNm', provider_name) AS registrar_name,
                NULLIF(CASE source_type
                  WHEN 'youth_center' THEN concat_ws('~', raw_payload->>'sprtTrgtMinAge',
                                                          raw_payload->>'sprtTrgtMaxAge')
                  WHEN 'gov_benefits' THEN concat_ws('~',
                       raw_payload->'supportConditions'->>'JA0110',
                       raw_payload->'supportConditions'->>'JA0111')
                END, '') AS age,
                raw_payload->>'zipCd' AS zip,
                normalized_payload->'gate' AS gate
           FROM programs
          WHERE is_active AND source_type IN ('youth_center', 'gov_benefits', 'local_welfare')",
    )
    .fetch_all(pool)
    .await?)
}

/// Opens an event for each entry whose rows changed since it was last
/// recorded, and resolves those with no rows left. Returns the entries.
pub async fn monitor(pool: &PgPool) -> Result<usize> {
    use crate::operations::{self, EventCommand, Severity};
    let entries = entries(&load(pool).await?);
    let known: Vec<(String, Option<String>, String, bool)> = sqlx::query_as(
        "SELECT fingerprint, details->>'digest', status, resolved_by IS NOT NULL
           FROM operational_events WHERE starts_with(fingerprint, $1)",
    )
    .bind(PREFIX)
    .fetch_all(pool)
    .await?;
    let mut current = HashSet::new();
    for (key, entry) in &entries {
        let fingerprint = fingerprint(key);
        let digest = entry.digest();
        let answered = known.iter().any(|(known, stored, status, by_person)| {
            *known == fingerprint
                && stored.as_deref() == Some(&digest)
                && (status != "resolved" || *by_person)
        });
        if !answered {
            operations::record_event(
                pool,
                &EventCommand {
                    fingerprint: &fingerprint,
                    severity: Severity::Info,
                    component: "data_gate",
                    event_type: "source_field_contradicted",
                    subject_type: None,
                    subject_id: None,
                    message: "한 등록기관의 같은 필드가 공고의 다른 내용과 반복해서 어긋납니다. details의 공고를 원문과 대조하세요. 이미 '공고 확인'으로 바뀐 공고는 사용자에게 거절로 보이지 않습니다.",
                    details: entry.details(key),
                },
            )
            .await?;
        }
        current.insert(fingerprint);
    }
    for (fingerprint, _, status, _) in &known {
        if status != "resolved" && !current.contains(fingerprint) {
            operations::resolve_event(pool, fingerprint, None, Some("no row has this finding"))
                .await?;
        }
    }
    tracing::info!(entries = entries.len(), "consistency gate reported");
    Ok(entries.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(title: &str, registrar: &str, age: &str, zip: &str) -> Row {
        Row {
            id: Uuid::new_v4(),
            source: "youth_center".into(),
            title: title.into(),
            registrar_code: Some(registrar.into()),
            registrar_name: Some("청년정책과".into()),
            age: Some(age.into()),
            zip: Some(zip.into()),
            gate: None,
        }
    }

    fn found(mut row: Row, review_only: bool) -> Row {
        row.gate = Some(sqlx::types::Json(vec![Finding {
            check: "district_against_operator".into(),
            source: "44825".into(),
            against: "충청남도 서산시".into(),
            review_only,
        }]));
        row
    }

    fn keys(rows: &[Row]) -> Vec<(String, String, usize)> {
        entries(rows)
            .into_iter()
            .map(|((_, check, registrar), entry)| (check, registrar, entry.rows.len()))
            .collect()
    }

    #[test]
    fn one_registrars_findings_are_one_entry() {
        let one = |n: usize| found(row("t", "6440000", &format!("{n}~39"), "44210"), false);
        let rows: Vec<Row> = (0..4).map(one).collect();
        let district = "district_against_operator".to_owned();
        assert_eq!(keys(&rows), [(district.clone(), "충청남도".into(), 4)]);
        assert!(keys(&rows[..3]).is_empty(), "three rows are no pattern");
        let shadow = found(rows[0].clone(), true);
        assert_eq!(keys(&[shadow]), [(district, "충청남도".into(), 1)]);
    }

    /// 71 registrars of veterans' benefits had one each.
    #[test]
    fn a_mostly_right_check_is_one_entry_for_all_registrars() {
        let rows: Vec<Row> = ["6440000", "6280000", "6470000"]
            .into_iter()
            .map(|registrar| {
                let mut row = found(row("t", registrar, "65~", "44210"), true);
                let gate = &mut row.gate.as_mut().unwrap().0;
                gate[0].check = crate::gate::AGE_WITHOUT_TEXT.into();
                row
            })
            .collect();
        let check = crate::gate::AGE_WITHOUT_TEXT.to_owned();
        assert_eq!(keys(&rows), [(check, ALL_REGISTRARS.to_owned(), 3)]);
    }

    #[test]
    fn a_band_only_one_registrar_uses_is_an_entry() {
        let mut rows: Vec<Row> = (0..4)
            .map(|_| row("t", "6280000", "34~99", "44210"))
            .collect();
        assert_eq!(keys(&rows).len(), 1);
        rows.extend((0..2).map(|_| row("t", "6440000", "34~99", "44210")));
        assert!(keys(&rows).is_empty(), "others use it too");
    }

    #[test]
    fn a_town_in_titles_without_rows_of_its_own_is_an_entry() {
        let named = |n: usize| row("서산청년 월세 지원", "6440000", &format!("{n}~39"), "44825");
        let mut rows: Vec<Row> = (0..4).map(named).collect();
        assert_eq!(
            keys(&rows),
            [("town_without_rows".into(), "충청남도 서산시".into(), 4)]
        );
        rows.push(row("t", "6440000", "9~39", "44210"));
        assert!(keys(&rows).is_empty(), "the town has a row");
    }

    /// The life of one event: opened once, left alone while the rows stay the
    /// same or a person has answered, open again for another row, closed when
    /// the rows are right.
    #[tokio::test]
    async fn an_answered_event_opens_again_only_for_other_rows() {
        let url = std::env::var("TEST_DATABASE_URL")
            .expect("isolated test database required (TEST_DATABASE_URL)");
        let pool = PgPool::connect(&url).await.expect("test database");
        // A registrar of this run's own: other tests share the database.
        let registrar = format!("시험 {}", Uuid::new_v4());
        let key = (
            "youth_center".to_owned(),
            "district_against_operator".to_owned(),
            registrar.clone(),
        );
        let add = |n: usize| {
            let (pool, registrar) = (pool.clone(), registrar.clone());
            async move {
                sqlx::query_scalar::<_, Uuid>(
                    "INSERT INTO programs(program_type,source_type,source_id,title,raw_payload,normalized_payload)
                     VALUES('policy','youth_center',$1,'월세 지원',$2,$3) RETURNING id",
                )
                .bind(Uuid::new_v4().to_string())
                .bind(json!({"rgtrInstCdNm": registrar, "sprtTrgtMinAge": n.to_string(),
                    "sprtTrgtMaxAge": registrar}))
                .bind(json!({"gate": [{"check": "district_against_operator",
                    "source": "44825", "against": "충청남도 서산시"}]}))
                .fetch_one(&pool)
                .await
                .expect("programme")
            }
        };
        let state = || async {
            monitor(&pool).await.expect("report");
            sqlx::query_as::<_, (String, i32)>(
                "SELECT status, occurrence_count FROM operational_events WHERE fingerprint=$1",
            )
            .bind(fingerprint(&key))
            .fetch_optional(&pool)
            .await
            .expect("event")
        };
        let mut ids = Vec::new();
        for n in 0..3 {
            ids.push(add(n).await);
        }
        assert_eq!(state().await, None, "three rows are no pattern");
        ids.push(add(3).await);
        assert_eq!(state().await, Some(("open".into(), 1)));
        assert_eq!(state().await, Some(("open".into(), 1)), "the same rows");

        let person: Uuid = sqlx::query_scalar(
            "INSERT INTO users(auth_provider, auth_provider_id) VALUES('test', $1) RETURNING id",
        )
        .bind(Uuid::new_v4().to_string())
        .fetch_one(&pool)
        .await
        .expect("person");
        crate::operations::resolve_event(&pool, &fingerprint(&key), Some(person), None)
            .await
            .expect("answer");
        assert_eq!(state().await.expect("event").0, "resolved", "answered");
        ids.push(add(4).await);
        assert_eq!(state().await, Some(("open".into(), 2)), "another row");

        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(&ids)
            .execute(&pool)
            .await
            .expect("clean up");
        assert_eq!(state().await.expect("event").0, "resolved", "no row left");
        for sql in [
            "DELETE FROM operational_events WHERE fingerprint=$1",
            "DELETE FROM users WHERE id::text=$1",
        ] {
            let id = if sql.contains("users") {
                person.to_string()
            } else {
                fingerprint(&key)
            };
            sqlx::query(sql)
                .bind(id)
                .execute(&pool)
                .await
                .expect("clean up");
        }
    }

    #[test]
    fn the_same_rows_have_the_same_digest() {
        let rows: Vec<Row> = (0..4)
            .map(|n| found(row("t", "6440000", &n.to_string(), "44210"), false))
            .collect();
        let digest = |rows: &[Row]| entries(rows).into_values().next().unwrap().digest();
        let mut turned = rows.clone();
        turned.reverse();
        assert_eq!(digest(&rows), digest(&turned));
        turned[0].id = Uuid::new_v4();
        assert_ne!(digest(&rows), digest(&turned));
        let key = ("youth_center".into(), "c".into(), "가".repeat(200));
        assert!(fingerprint(&key).len() <= 200);
    }
}
