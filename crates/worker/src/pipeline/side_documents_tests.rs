//! 보조금24 구비서류 lives in the serviceDetail row (`gov_benefits::DETAIL_KEY`),
//! side data outside the change hash. It must reach
//! `programs.submission_documents` on a changed and on an unchanged record,
//! never blank a stored text when the detail read failed, and never make a
//! record "changed" (no renormalization, no `updated_at`, no AI re-queue
//! beyond the column trigger, no ingestion change count).
use super::*;
use crate::sources::gov_benefits::DETAIL_KEY;
use serde_json::{json, Value};

async fn test_pool() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .expect("isolated test database is required")
}

fn list_row(source_id: &str, title: &str) -> Value {
    json!({"서비스ID": source_id, "서비스명": title, "신청기한": "상시신청", "조회수": 1})
}

fn with_detail(mut payload: Value, documents: Option<&str>) -> Value {
    let mut detail = serde_json::Map::new();
    detail.insert("접수기관명".into(), json!("행정복지센터"));
    if let Some(text) = documents {
        detail.insert("구비서류".into(), json!(text));
    }
    payload[DETAIL_KEY] = Value::Object(detail);
    payload
}

#[test]
fn the_normalizer_reads_documents_from_the_detail_row() {
    let list = list_row("SVC1", "청년 월세 지원");
    let norm = normalize_gov_benefits(&with_detail(
        list.clone(),
        Some("  ○ 신분증\n○ 통장사본 \n"),
    ));
    assert_eq!(
        norm.submission_documents.as_deref(),
        Some("○ 신분증\n○ 통장사본")
    );
    assert!(!norm.keep_stored_submission_documents);
    // A detail row without the text, or with a blank one: not read, the
    // stored text is kept (a one-run upstream gap never blanks it).
    for documents in [None, Some("  ")] {
        let norm = normalize_gov_benefits(&with_detail(list.clone(), documents));
        assert_eq!(norm.submission_documents, None);
        assert!(norm.keep_stored_submission_documents);
    }
    // No detail row (the detail read failed): keep what is stored.
    let norm = normalize_gov_benefits(&list);
    assert_eq!(norm.submission_documents, None);
    assert!(norm.keep_stored_submission_documents);
    // A top-level 구비서류 (never sent by serviceList) is not read.
    let mut top = list;
    top["구비서류"] = json!("신분증");
    assert_eq!(normalize_gov_benefits(&top).submission_documents, None);
}

struct Fixture {
    pool: PgPool,
    source_id: String,
    runs: Vec<Uuid>,
}

/// What a sync left on the row.
#[derive(Debug, PartialEq)]
struct Row {
    documents: Option<String>,
    updated_at: chrono::DateTime<Utc>,
    /// The row version: equal before and after means nothing was written.
    xmin: String,
    title: String,
}

impl Fixture {
    async fn new() -> Self {
        Self {
            pool: test_pool().await,
            source_id: format!("side-docs-{}", Uuid::new_v4().simple()),
            runs: Vec::new(),
        }
    }

    /// One fresh fetch; returns the outcome and the ingestion_items status.
    async fn fetch(&mut self, payload: Value) -> (ProcessOutcome, String) {
        let run = Uuid::new_v4();
        sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,'gov_benefits','running',now(),'ingestion')")
            .bind(run).execute(&self.pool).await.unwrap();
        self.runs.push(run);
        let record = RawRecord {
            source_id: self.source_id.clone(),
            content_hash: crate::sources::content_hash(&payload),
            payload,
        };
        let outcome = process_record(
            &self.pool,
            "gov_benefits",
            run,
            &record,
            &DedupCaches::default(),
            &HashSet::new(),
            RecordOrigin::FreshFetch,
        )
        .await
        .unwrap();
        let status = sqlx::query_scalar(
            "SELECT status FROM ingestion_items WHERE run_id=$1 AND source_id=$2",
        )
        .bind(run)
        .bind(&self.source_id)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        (outcome, status)
    }

    async fn row(&self) -> Row {
        let (documents, updated_at, xmin, title) = sqlx::query_as::<_, (Option<String>, chrono::DateTime<Utc>, String, String)>(
            "SELECT submission_documents, updated_at, xmin::text, title FROM programs WHERE source_type='gov_benefits' AND source_id=$1",
        )
        .bind(&self.source_id)
        .fetch_one(&self.pool)
        .await
        .unwrap();
        Row {
            documents,
            updated_at,
            xmin,
            title,
        }
    }

    async fn cleanup(self) {
        let pool = &self.pool;
        sqlx::query("DELETE FROM ingestion_items WHERE run_id=ANY($1)")
            .bind(&self.runs)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM ingestion_runs WHERE id=ANY($1)")
            .bind(&self.runs)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE source_type='gov_benefits' AND source_id=$1")
            .bind(&self.source_id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query(
            "DELETE FROM source_snapshots WHERE source_name='gov_benefits' AND source_id=$1",
        )
        .bind(&self.source_id)
        .execute(pool)
        .await
        .unwrap();
        pool.close().await;
    }
}

#[tokio::test]
async fn documents_follow_the_detail_row_without_a_content_change() {
    let mut fx = Fixture::new().await;
    let list = list_row(&fx.source_id, "청년 월세 지원");

    // A row stored by the earlier mapping: no detail, no documents.
    assert_eq!(fx.fetch(list.clone()).await.1, "upserted");
    let before = fx.row().await;
    assert_eq!(before.documents, None);

    // The next run carries the detail row: the text is filled in, and the
    // record is still unchanged (same hash, no renormalization, no
    // updated_at).
    let (outcome, status) = fx
        .fetch(with_detail(list.clone(), Some("○ 신분증\n○ 통장사본")))
        .await;
    assert_eq!(
        (outcome, status.as_str()),
        (ProcessOutcome::Unchanged, "unchanged")
    );
    let filled = fx.row().await;
    assert_eq!(filled.documents.as_deref(), Some("○ 신분증\n○ 통장사본"));
    assert_eq!(filled.updated_at, before.updated_at);

    // Idempotent: the same text again writes nothing.
    fx.fetch(with_detail(list.clone(), Some("○ 신분증\n○ 통장사본")))
        .await;
    assert_eq!(fx.row().await, filled);

    // A run whose detail read failed keeps the stored text, unchanged or not.
    let (outcome, _) = fx.fetch(list.clone()).await;
    assert_eq!(outcome, ProcessOutcome::Unchanged);
    assert_eq!(fx.row().await, filled);
    let edited = list_row(&fx.source_id, "청년 월세 지원 (2차)");
    let (outcome, status) = fx.fetch(edited.clone()).await;
    assert_eq!(
        (outcome, status.as_str()),
        (ProcessOutcome::Changed, "upserted")
    );
    let row = fx.row().await;
    assert_eq!(row.title, "청년 월세 지원 (2차)");
    assert_eq!(row.documents.as_deref(), Some("○ 신분증\n○ 통장사본"));

    // A changed record with its detail row takes the new text; a detail row
    // without the text (an upstream gap) keeps it, changed record or not.
    let renamed = list_row(&fx.source_id, "청년 월세 지원 (3차)");
    fx.fetch(with_detail(renamed.clone(), Some("해당없음")))
        .await;
    assert_eq!(fx.row().await.documents.as_deref(), Some("해당없음"));
    let (outcome, _) = fx.fetch(with_detail(renamed, None)).await;
    assert_eq!(outcome, ProcessOutcome::Unchanged);
    assert_eq!(fx.row().await.documents.as_deref(), Some("해당없음"));
    let (outcome, _) = fx
        .fetch(with_detail(
            list_row(&fx.source_id, "청년 월세 지원 (4차)"),
            None,
        ))
        .await;
    assert_eq!(outcome, ProcessOutcome::Changed);
    assert_eq!(fx.row().await.documents.as_deref(), Some("해당없음"));
    fx.cleanup().await;
}

/// A view-counter edit must refresh the retained record and one audit
/// entry, without touching the programme or skipping a real edit.
#[tokio::test]
async fn government_batch_only_refreshes_unchanged_intact_rows() {
    let mut fx = Fixture::new().await;
    let list = list_row(&fx.source_id, "청년 지원");
    let mut payload = with_detail(list.clone(), Some("  신분증  "));
    fx.fetch(payload.clone()).await;
    let before = fx.row().await;
    payload["조회수"] = json!(731);
    let id = fx.source_id.clone();
    let record = |body: Value| RawRecord {
        source_id: id.clone(),
        payload: body,
        content_hash: "caller-supplied hash ignored".into(),
    };
    let run = Uuid::new_v4();
    sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,'gov_benefits','running',now(),'ingestion')")
        .bind(run).execute(&fx.pool).await.unwrap();
    fx.runs.push(run);
    let changed = list_row(&id, "실제 변경");
    let edited = with_detail(list.clone(), Some("성적증명서"));
    let records = [record(payload.clone()), record(list_row("new", "추가"))];
    let done = unchanged_government::refresh(&fx.pool, run, &[&records[0], &records[1]]).await;
    assert_eq!(done, HashSet::from([id.clone()]));
    assert_eq!(before, fx.row().await);
    let audit: (String, i32) = sqlx::query_as("SELECT i.status,(s.raw_payload->>'조회수')::int FROM ingestion_items i JOIN source_snapshots s ON s.source_name='gov_benefits' AND s.source_id=i.source_id WHERE i.run_id=$1").bind(run).fetch_one(&fx.pool).await.unwrap();
    assert_eq!(audit, ("unchanged".into(), 731));
    for body in [list, edited, with_detail(changed, Some("신분증"))] {
        assert!(
            unchanged_government::refresh(&fx.pool, run, &[&record(body)])
                .await
                .is_empty()
        );
    }
    sqlx::query("UPDATE programs SET submission_documents=NULL WHERE source_type='gov_benefits' AND source_id=$1").bind(&id).execute(&fx.pool).await.unwrap();
    assert!(unchanged_government::refresh(&fx.pool, run, &[&records[0]])
        .await
        .is_empty());
    fx.fetch(payload.clone()).await;
    sqlx::query("UPDATE source_snapshots SET normalizer_version=0 WHERE source_name='gov_benefits' AND source_id=$1").bind(&id).execute(&fx.pool).await.unwrap();
    assert!(unchanged_government::refresh(&fx.pool, run, &[&records[0]])
        .await
        .is_empty());
    fx.cleanup().await;
}

#[tokio::test]
async fn an_older_normalizer_version_never_takes_the_batch_path() {
    for (title, kind, old, new) in [
        (
            "지역 대학 장학금",
            "현금(장학금)",
            "scholarship",
            "scholarship",
        ),
        (
            "제대군인 대부지원",
            "현금(융자)",
            "scholarship",
            "financial_product",
        ),
        ("평생교육이용권", "이용권", "scholarship", "benefit"),
    ] {
        let mut fx = Fixture::new().await;
        let mut body = list_row(&fx.source_id, title);
        body["지원대상"] = json!("학자금 대출자");
        body["지원유형"] = json!(kind);
        fx.fetch(body.clone()).await;
        sqlx::query(
            "UPDATE source_snapshots SET normalizer_version=10
                     WHERE source_name='gov_benefits' AND source_id=$1",
        )
        .bind(&fx.source_id)
        .execute(&fx.pool)
        .await
        .unwrap();
        sqlx::query("UPDATE programs SET normalizer_version=10,program_type=$2,benefit_category=$2,
                     normalized_payload=normalized_payload||jsonb_build_object('program_type',$2::text,'benefit_category',$2::text)
                     WHERE source_type='gov_benefits' AND source_id=$1")
            .bind(&fx.source_id).bind(old).execute(&fx.pool).await.unwrap();
        let run = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind)
                     VALUES($1,'gov_benefits','running',now(),'ingestion')",
        )
        .bind(run)
        .execute(&fx.pool)
        .await
        .unwrap();
        fx.runs.push(run);
        body["조회수"] = json!(22);
        let record = RawRecord {
            source_id: fx.source_id.clone(),
            payload: body.clone(),
            content_hash: String::new(),
        };
        let done = unchanged_government::refresh(&fx.pool, run, &[&record]).await;
        assert!(done.is_empty(), "{title}");
        assert_eq!(fx.fetch(body).await.0, ProcessOutcome::Renormalized);
        let row: (i32, i32, String, String, String) = sqlx::query_as(
            "SELECT s.normalizer_version,p.normalizer_version,p.program_type,p.benefit_category,
                    p.normalized_payload->>'program_type'
             FROM source_snapshots s JOIN programs p ON p.source_id=s.source_id AND p.source_type=s.source_name
             WHERE s.source_name='gov_benefits' AND s.source_id=$1")
            .bind(&fx.source_id).fetch_one(&fx.pool).await.unwrap();
        let version = normalizer_version("gov_benefits");
        assert_eq!(row, (version, version, new.into(), new.into(), new.into()));
        fx.cleanup().await;
    }
}

/// A row an older version stored may differ in any one field a later one
/// reads: it is normalised again, however alike the rest is.
#[tokio::test]
async fn an_old_row_that_differs_in_one_field_is_normalised_again() {
    for change in [
        "max_age = 99, normalized_payload = normalized_payload || '{\"max_age\": 99}'",
        "program_status = 'upcoming', normalized_payload = normalized_payload || '{\"program_status\": \"upcoming\"}'",
        "regions = ARRAY['busan']",
    ] {
        let mut fx = Fixture::new().await;
        let mut body = list_row(&fx.source_id, "생활 지원");
        body["지원대상"] = json!("만 19세 이상 34세 이하 청년");
        fx.fetch(body.clone()).await;
        let row = "SELECT max_age, program_status, regions, normalizer_version FROM programs
                   WHERE source_type='gov_benefits' AND source_id=$1";
        type Fields = (Option<i32>, String, Vec<String>, i32);
        let current: Fields = sqlx::query_as(row)
            .bind(&fx.source_id)
            .fetch_one(&fx.pool)
            .await
            .unwrap();
        for sql in [
            "UPDATE source_snapshots SET normalizer_version=12
             WHERE source_name='gov_benefits' AND source_id=$1"
                .to_owned(),
            format!(
                "UPDATE programs SET normalizer_version=12, {change}
                 WHERE source_type='gov_benefits' AND source_id=$1"
            ),
        ] {
            sqlx::query(&sql)
                .bind(&fx.source_id)
                .execute(&fx.pool)
                .await
                .unwrap();
        }
        let run = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind)
             VALUES($1,'gov_benefits','running',now(),'ingestion')",
        )
        .bind(run)
        .execute(&fx.pool)
        .await
        .unwrap();
        fx.runs.push(run);
        let record = RawRecord {
            source_id: fx.source_id.clone(),
            payload: body.clone(),
            content_hash: String::new(),
        };
        let batched = unchanged_government::refresh(&fx.pool, run, &[&record]).await;
        let (outcome, _) = fx.fetch(body).await;
        let after: Fields = sqlx::query_as(row)
            .bind(&fx.source_id)
            .fetch_one(&fx.pool)
            .await
            .unwrap();
        fx.cleanup().await;
        assert!(batched.is_empty(), "{change}");
        assert_eq!(outcome, ProcessOutcome::Renormalized, "{change}");
        assert_eq!(after, current, "{change}");
    }
}

/// A v12 row whose type, regions and status already agree and whose ages
/// alone differ (고교졸업생 사회진출 성장사다리, coded up to 20, text up to 30)
/// is not stamped current by the batch: the full path rewrites it.
#[tokio::test]
async fn a_v12_row_that_differs_only_in_age_takes_the_full_path() {
    let mut fx = Fixture::new().await;
    let mut body = list_row(&fx.source_id, "고교졸업생 사회진출 성장사다리 지원");
    body["지원대상"] = json!("만 30세 이하");
    body["supportConditions"] = json!({"JA0111": 20});
    fx.fetch(body.clone()).await;
    sqlx::query(
        "UPDATE source_snapshots SET normalizer_version=12
         WHERE source_name='gov_benefits' AND source_id=$1",
    )
    .bind(&fx.source_id)
    .execute(&fx.pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE programs SET normalizer_version=12, max_age=20,
                normalized_payload=(normalized_payload - 'eligibility_text')
                    || jsonb_build_object('max_age', 20)
         WHERE source_type='gov_benefits' AND source_id=$1",
    )
    .bind(&fx.source_id)
    .execute(&fx.pool)
    .await
    .unwrap();
    let run = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind)
         VALUES($1,'gov_benefits','running',now(),'ingestion')",
    )
    .bind(run)
    .execute(&fx.pool)
    .await
    .unwrap();
    fx.runs.push(run);
    let record = RawRecord {
        source_id: fx.source_id.clone(),
        payload: body.clone(),
        content_hash: String::new(),
    };
    let done = unchanged_government::refresh(&fx.pool, run, &[&record]).await;
    assert!(done.is_empty());
    assert_eq!(fx.fetch(body).await.0, ProcessOutcome::Renormalized);
    let row: (i32, Option<i32>, bool) = sqlx::query_as(
        "SELECT normalizer_version, max_age::int, normalized_payload ? 'eligibility_text'
         FROM programs WHERE source_type='gov_benefits' AND source_id=$1",
    )
    .bind(&fx.source_id)
    .fetch_one(&fx.pool)
    .await
    .unwrap();
    assert_eq!(row, (normalizer_version("gov_benefits"), Some(30), true));
    fx.cleanup().await;
}

/// v13 closes no row for "신청불필요". Rows of v12 that differ in nothing but
/// the status all take the full path; one opens again, the other stays closed.
#[tokio::test]
async fn v12_rows_that_differ_only_in_status_take_the_full_path() {
    for (deadline, still_closed) in [("신청불필요", false), ("신규신청불가", true)] {
        let mut fx = Fixture::new().await;
        let mut body = list_row(&fx.source_id, "출산 축하 용품 지원");
        body["신청기한"] = json!(deadline);
        fx.fetch(body.clone()).await;
        sqlx::query(
            "UPDATE source_snapshots SET normalizer_version=12
             WHERE source_name='gov_benefits' AND source_id=$1",
        )
        .bind(&fx.source_id)
        .execute(&fx.pool)
        .await
        .unwrap();
        // As v12 stored both.
        sqlx::query(
            "UPDATE programs SET normalizer_version=12, program_status='closed',
                 normalized_payload=normalized_payload||'{\"source_status\":\"closed\"}'
             WHERE source_type='gov_benefits' AND source_id=$1",
        )
        .bind(&fx.source_id)
        .execute(&fx.pool)
        .await
        .unwrap();
        let run = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind)
             VALUES($1,'gov_benefits','running',now(),'ingestion')",
        )
        .bind(run)
        .execute(&fx.pool)
        .await
        .unwrap();
        fx.runs.push(run);
        let record = RawRecord {
            source_id: fx.source_id.clone(),
            payload: body.clone(),
            content_hash: String::new(),
        };
        let done = unchanged_government::refresh(&fx.pool, run, &[&record]).await;
        assert!(done.is_empty(), "{deadline}");
        assert_eq!(fx.fetch(body).await.0, ProcessOutcome::Renormalized);
        let row: (i32, String) = sqlx::query_as(
            "SELECT normalizer_version, program_status FROM programs
             WHERE source_type='gov_benefits' AND source_id=$1",
        )
        .bind(&fx.source_id)
        .fetch_one(&fx.pool)
        .await
        .unwrap();
        fx.cleanup().await;
        let status = if still_closed { "closed" } else { "active" };
        assert_eq!(
            row,
            (normalizer_version("gov_benefits"), status.to_owned()),
            "{deadline}"
        );
    }
}

/// 3c9de758 (4대궁 무료 관람, 2026-12-24): coded 24 to 65 for "24 or under, 65
/// or over", in no region a normaliser knew. With both read again it is
/// listed for every age between and every region, as something to check.
#[tokio::test]
async fn a_row_hidden_by_an_unknown_region_is_shown_once_it_is_resolved() {
    use mazimi_core::structural::{self, StructuralProfile};
    let mut fx = Fixture::new().await;
    let mut body = list_row(&fx.source_id, "4대궁, 종묘 및 조선왕릉 무료 관람");
    for (key, value) in [
        ("소관기관명", json!("국가유산청")),
        ("소관기관유형", json!("중앙행정기관")),
        ("선정기준", json!("지원대상과 동일")),
        ("지원내용", json!("○ 무료 관람")),
        (
            "지원대상",
            json!(
                "○ 만24세 이하 및 만 65세 이상 내국인(단, 외국인은 만18세이하 및 만65세 이상)\r\n\r\n\
                 ○ 한복을 착용한 자\r\n\r\n\
                 ○ 궁능유적본부가 직접 관리하는 국가유산 소재지 기초자치단체 주민"
            ),
        ),
        ("supportConditions", json!({"JA0110": 24, "JA0111": 65})),
    ] {
        body[key] = value;
    }
    fx.fetch(body).await;
    let mut row: mazimi_core::models::Program = sqlx::query_as(
        "SELECT * FROM current_programs WHERE source_type='gov_benefits' AND source_id=$1",
    )
    .bind(&fx.source_id)
    .fetch_one(&fx.pool)
    .await
    .unwrap();
    fx.cleanup().await;
    let seen = |row: &mazimi_core::models::Program| {
        [("busan", 1981), ("seoul", 2004), ("jeju", 1950)].map(|(region, year)| {
            let checks = structural::structural_checks(
                row,
                None,
                &StructuralProfile {
                    region_code: Some(region),
                    birth_year: Some(year),
                    ..Default::default()
                },
            );
            (structural::listable(&checks), structural::combined(&checks))
        })
    };
    use mazimi_core::rule_engine::RuleVerdict::Unknown;
    assert_eq!(seen(&row), [(true, Unknown); 3], "{:?}", row.regions);
    // As it was stored before: the region alone hides it.
    row.regions = Some(vec!["unknown".into()]);
    assert_eq!(seen(&row).map(|(listed, _)| listed), [false; 3]);
}
