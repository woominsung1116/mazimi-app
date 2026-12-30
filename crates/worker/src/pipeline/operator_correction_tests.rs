//! The nightly collection over a row an operator corrected. The console's
//! side is in crates/api/tests/operator_correction_cases.
use super::*;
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

async fn fetch(pool: &PgPool, source_id: &str, payload: &Value) {
    let run = Uuid::new_v4();
    sqlx::query("INSERT INTO ingestion_runs(id,source_name,status,started_at,run_kind) VALUES($1,'gov_benefits','running',now(),'ingestion')")
        .bind(run).execute(pool).await.unwrap();
    let record = RawRecord {
        source_id: source_id.into(),
        content_hash: crate::sources::content_hash(payload),
        payload: payload.clone(),
    };
    process_record(
        pool,
        "gov_benefits",
        run,
        &record,
        &DedupCaches::default(),
        &HashSet::new(),
        RecordOrigin::FreshFetch,
    )
    .await
    .unwrap();
    for table in ["ingestion_items WHERE run_id", "ingestion_runs WHERE id"] {
        sqlx::query(&format!("DELETE FROM {table} = $1"))
            .bind(run)
            .execute(pool)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_collection_keeps_corrections_and_derives_the_status_from_them() {
    let pool = test_pool().await;
    let source_id = format!("corrected-{}", Uuid::new_v4().simple());
    let payload = |title: &str, period: &str| {
        json!({
            "서비스ID": source_id, "서비스명": title, "소관기관명": "서울특별시",
            "소관기관유형": "광역시도", "신청기한": period,
        })
    };
    let past = "2025. 5. 6. ~ 2025. 5. 19.";
    fetch(&pool, &source_id, &payload("원본 제목", past)).await;
    let row = || async {
        sqlx::query_as::<
            _,
            (
                Uuid,
                String,
                String,
                Option<DateTime<Utc>>,
                Option<Vec<String>>,
            ),
        >(
            "SELECT id, title, program_status, application_end_at, regions FROM programs
             WHERE source_type = 'gov_benefits' AND source_id = $1",
        )
        .bind(&source_id)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let (id, _, status, end, _) = row().await;
    assert_eq!((status.as_str(), end.is_some()), ("closed", true));
    // The operator: another name, no end date, Busan.
    sqlx::query(
        "INSERT INTO program_ai_field_overrides
             (program_id, field, origin, operator_value, source_value)
         SELECT id, field, 'operator', value, to_jsonb(p)->field
           FROM programs p, (VALUES ('title', '\"고친 제목\"'::jsonb),
                ('application_end_at', 'null'), ('regions', '[\"busan\"]')) v(field, value)
          WHERE id = $1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    // Another part of the notice changes, then the name itself.
    let mut other = payload("원본 제목", past);
    other["지원대상"] = json!("청년");
    for payload in [other, payload("새 원본 제목", past)] {
        fetch(&pool, &source_id, &payload).await;
        assert_eq!(
            row().await,
            (
                id,
                "고친 제목".into(),
                "active".into(),
                None,
                Some(vec!["busan".into()])
            )
        );
    }
    let waiting: Vec<(String, Value)> = sqlx::query_as(
        "SELECT field, source_now FROM program_ai_field_overrides
          WHERE program_id = $1 AND source_now IS NOT NULL",
    )
    .bind(id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(waiting, [("title".to_string(), json!("새 원본 제목"))]);
    sqlx::query("DELETE FROM programs WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM source_snapshots WHERE source_name = 'gov_benefits' AND source_id = $1",
    )
    .bind(&source_id)
    .execute(&pool)
    .await
    .unwrap();
}

/// An operator emptied the age of one group before the reading found it
/// itself. The correction stays, also when the source changes other parts.
#[tokio::test]
async fn an_emptied_age_of_one_group_stays_the_operators() {
    let pool = test_pool().await;
    let source_id = format!("one-group-{}", Uuid::new_v4().simple());
    let payload = |target: &str| {
        json!({
            "서비스ID": source_id, "서비스명": "체육시설 이용요금 감면", "소관기관명": "서울특별시",
            "소관기관유형": "광역시도", "지원대상": target,
            "supportConditions": {"JA0110": 65, "JA0111": 120},
        })
    };
    let listed = "○ 장애인\n○ 국가유공자\n○ 경로우대를 받는 65세 이상의 노인";
    let row = || async {
        sqlx::query_as::<_, (Uuid, Option<i32>, Value, Option<Value>)>(
            "SELECT id, min_age, normalized_payload->'min_age',
                    normalized_payload->'eligibility_text'->'age'
               FROM programs WHERE source_type = 'gov_benefits' AND source_id = $1",
        )
        .bind(&source_id)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    fetch(&pool, &source_id, &payload("65세 이상")).await;
    let (id, min, ..) = row().await;
    assert_eq!(min, Some(65));
    sqlx::query(
        "INSERT INTO program_ai_field_overrides
             (program_id, field, origin, operator_value, source_value)
         VALUES ($1, 'min_age', 'operator', 'null', '65')",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    for target in [listed.to_owned(), format!("{listed}\n○ 다자녀가정")] {
        fetch(&pool, &source_id, &payload(&target)).await;
        let (_, min, says, stated) = row().await;
        assert_eq!((min, says, stated), (None, json!(65), None), "{target}");
        let kept: Vec<(String, Option<Value>)> = sqlx::query_as(
            "SELECT origin, source_now FROM program_ai_field_overrides WHERE program_id = $1",
        )
        .bind(id)
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(kept, [("operator".to_string(), None)], "{target}");
    }
    sqlx::query("DELETE FROM programs WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM source_snapshots WHERE source_name = 'gov_benefits' AND source_id = $1",
    )
    .bind(&source_id)
    .execute(&pool)
    .await
    .unwrap();
}

/// The eight rows an operator corrects before the replay, with the ages the
/// release before stored: `null` stays theirs over the replay, a collection
/// of the same text and of another, and a reading by that release.
#[tokio::test]
async fn corrected_ages_stay_the_operators_whoever_reads_the_row() {
    let pool = test_pool().await;
    let rows: Vec<Value> =
        serde_json::from_str(include_str!("../../tests/fixtures/corrected_ages.json")).unwrap();
    assert_eq!(rows.len(), 8);
    for row in rows {
        let name = row["id"].as_str().unwrap();
        let source_id = format!("corrected-{name}-{}", Uuid::new_v4().simple());
        let payload = |more: &str| {
            json!({
                "서비스ID": source_id, "서비스명": row["title"], "소관기관명": "서울특별시",
                "소관기관유형": "광역시도", "선정기준": row["criteria"],
                "지원대상": format!("{}{more}", row["target"].as_str().unwrap()),
                "supportConditions": {"JA0110": row["coded"][0], "JA0111": row["coded"][1]},
            })
        };
        let as_before = || async {
            sqlx::query(
                "UPDATE programs SET min_age = ($2->>0)::int, max_age = ($2->>1)::int,
                        normalized_payload = normalized_payload
                            || jsonb_build_object('min_age', $2->0, 'max_age', $2->1)
                  WHERE source_type = 'gov_benefits' AND source_id = $1",
            )
            .bind(&source_id)
            .bind(&row["stored"])
            .execute(&pool)
            .await
            .unwrap();
        };
        let kept = |when: &'static str| {
            let (pool, source_id, stored) = (&pool, &source_id, &row["stored"]);
            async move {
                let served: (Option<i32>, Option<i32>) = sqlx::query_as(
                    "SELECT min_age, max_age FROM programs
                      WHERE source_type = 'gov_benefits' AND source_id = $1",
                )
                .bind(source_id)
                .fetch_one(pool)
                .await
                .unwrap();
                assert_eq!(served, (None, None), "{name} {when}");
                let corrections: Vec<(String, String, Option<Value>)> = sqlx::query_as(
                    "SELECT o.field, o.origin, o.source_now
                       FROM program_ai_field_overrides o JOIN programs p ON p.id = o.program_id
                      WHERE p.source_type = 'gov_benefits' AND p.source_id = $1 ORDER BY 1 DESC",
                )
                .bind(source_id)
                .fetch_all(pool)
                .await
                .unwrap();
                let expected: Vec<(String, String, Option<Value>)> = ["min_age", "max_age"]
                    .iter()
                    .enumerate()
                    .filter(|(end, _)| !stored[*end].is_null())
                    .map(|(_, field)| (field.to_string(), "operator".to_string(), None))
                    .collect();
                assert_eq!(corrections, expected, "{name} {when}");
            }
        };
        fetch(&pool, &source_id, &payload("")).await;
        as_before().await;
        sqlx::query(
            "INSERT INTO program_ai_field_overrides
                 (program_id, field, origin, operator_value, source_value)
             SELECT id, e.field, 'operator', 'null', e.value
               FROM programs, jsonb_each(jsonb_build_object('min_age', $2->0, 'max_age', $2->1))
                    AS e(field, value)
              WHERE source_type = 'gov_benefits' AND source_id = $1 AND e.value <> 'null'",
        )
        .bind(&source_id)
        .bind(&row["stored"])
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE programs SET min_age = NULL, max_age = NULL
              WHERE source_type = 'gov_benefits' AND source_id = $1",
        )
        .bind(&source_id)
        .execute(&pool)
        .await
        .unwrap();
        kept("corrected").await;
        // The replay: the same record, stored by an older reading.
        sqlx::query(
            "UPDATE source_snapshots SET normalizer_version = 0
              WHERE source_name = 'gov_benefits' AND source_id = $1",
        )
        .bind(&source_id)
        .execute(&pool)
        .await
        .unwrap();
        fetch(&pool, &source_id, &payload("")).await;
        kept("replayed").await;
        fetch(&pool, &source_id, &payload("")).await;
        kept("collected again").await;
        fetch(&pool, &source_id, &payload("\n○ 문의: 담당 부서")).await;
        kept("with another text").await;
        as_before().await;
        kept("read by the release before").await;
        fetch(&pool, &source_id, &payload("")).await;
        kept("and by this one").await;
        for query in [
            "DELETE FROM programs WHERE source_type = 'gov_benefits' AND source_id = $1",
            "DELETE FROM source_snapshots WHERE source_name = 'gov_benefits' AND source_id = $1",
        ] {
            sqlx::query(query)
                .bind(&source_id)
                .execute(&pool)
                .await
                .unwrap();
        }
    }
}

/// The next round over an end that is past by now: the row takes the new
/// window and its status, not the status of the corrected one.
#[tokio::test]
async fn a_next_round_replaces_a_corrected_end_it_starts_after() {
    let pool = test_pool().await;
    let source_id = format!("next-round-{}", Uuid::new_v4().simple());
    let payload = |period: &str| {
        json!({
            "서비스ID": source_id, "서비스명": "해마다 여는 지원", "소관기관명": "서울특별시",
            "소관기관유형": "광역시도", "신청기한": period,
        })
    };
    fetch(&pool, &source_id, &payload("2025. 5. 6. ~ 2025. 5. 19.")).await;
    sqlx::query(
        "INSERT INTO program_ai_field_overrides
             (program_id, field, origin, operator_value, source_value, timestamp_value)
         SELECT id, 'application_end_at', 'operator', '\"2025-05-31T14:59:59Z\"',
                to_jsonb(application_end_at), '2025-05-31T14:59:59Z'
           FROM programs WHERE source_type = 'gov_benefits' AND source_id = $1",
    )
    .bind(&source_id)
    .execute(&pool)
    .await
    .unwrap();
    fetch(&pool, &source_id, &payload("2025. 6. 6. ~ 2098. 5. 19.")).await;
    let (id, status, end, origin): (Uuid, String, DateTime<Utc>, String) = sqlx::query_as(
        "SELECT p.id, p.program_status, p.application_end_at, o.origin
           FROM programs p JOIN program_ai_field_overrides o ON o.program_id = p.id
          WHERE p.source_type = 'gov_benefits' AND p.source_id = $1",
    )
    .bind(&source_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (status.as_str(), end.to_rfc3339().as_str(), origin.as_str()),
        ("active", "2098-05-19T14:59:59+00:00", "set_aside")
    );
    for sql in [
        "DELETE FROM source_snapshots WHERE source_name = 'gov_benefits'
            AND source_id = (SELECT source_id FROM programs WHERE id = $1)",
        "DELETE FROM programs WHERE id = $1",
    ] {
        sqlx::query(sql).bind(id).execute(&pool).await.unwrap();
    }
}

/// `program_sido` in SQL reads a district code as the matching does.
#[tokio::test]
async fn the_sido_of_a_district_code_is_the_same_in_sql() {
    let codes: Vec<String> = (10..100).map(|sido| format!("{sido}110")).collect();
    let sql: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT program_sido(c) FROM unnest($1::text[]) WITH ORDINALITY u(c, n) ORDER BY n",
    )
    .bind(&codes)
    .fetch_all(&test_pool().await)
    .await
    .unwrap();
    for (code, sql) in codes.iter().zip(sql) {
        assert_eq!(
            sql.as_deref(),
            mazimi_core::structural::district_region(code),
            "{code}"
        );
    }
}
