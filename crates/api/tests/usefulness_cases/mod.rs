//! The catalogue list for one viewer's 시·군·구, and the usefulness
//! tie-break of its deadline and amount sorts (`mazimi_core::usefulness`).

use super::*;

async fn pool() -> sqlx::PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap()
}

async fn titles(base: &str, query: &[(&str, &str)]) -> Vec<String> {
    let response = Client::new()
        .get(format!("{base}/api/v1/programs"))
        .query(query)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body: Value = response.json().await.unwrap();
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["title"].as_str().unwrap().to_owned())
        .collect()
}

/// A 금정구 (26410) viewer filtering to their region sees nationwide rows,
/// rows for all of 부산, rows for 금정구 and rows whose districts are not
/// known; never a 해운대구-only row. Without the district (or with one that
/// is no district of the sido) the list is the sido's, as before.
#[tokio::test]
async fn a_district_viewer_does_not_see_another_districts_rows() {
    let _catalog_guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let category = format!("district_{}", Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO programs (title, source_type, program_type, program_status, is_active, regions, region_districts)
         VALUES ('nationwide', 'manual', $1, 'active', true, NULL, NULL),
                ('busan-wide', 'manual', $1, 'active', true, ARRAY['busan'], '{}'),
                ('geumjeong', 'manual', $1, 'active', true, ARRAY['busan'], ARRAY['26410']),
                ('haeundae', 'manual', $1, 'active', true, ARRAY['busan'], ARRAY['26350']),
                ('haeundae-suyeong', 'manual', $1, 'active', true, ARRAY['busan'], ARRAY['26350', '26500']),
                ('uncollected', 'manual', $1, 'active', true, ARRAY['busan'], NULL),
                ('unresolved', 'manual', $1, 'active', true, ARRAY['busan'], ARRAY['수영구']),
                ('seoul', 'manual', $1, 'active', true, ARRAY['seoul'], ARRAY['11620'])",
    )
    .bind(&category)
    .execute(&pool)
    .await
    .unwrap();
    let list = |district: Option<&'static str>| {
        let base = base.clone();
        let category = category.clone();
        async move {
            let mut query = vec![
                ("program_type", category.as_str()),
                ("region", "busan"),
                ("per_page", "50"),
            ];
            if let Some(district) = district {
                query.push(("district", district));
            }
            let mut found = titles(&base, &query).await;
            found.sort();
            found
        }
    };
    let sido = [
        "busan-wide",
        "geumjeong",
        "haeundae",
        "haeundae-suyeong",
        "nationwide",
        "uncollected",
        "unresolved",
    ];
    let geumjeong = [
        "busan-wide",
        "geumjeong",
        "nationwide",
        "uncollected",
        "unresolved",
    ];
    let seen = (
        list(None).await,
        list(Some("26410")).await,
        list(Some("11620")).await,
        list(Some("금정구")).await,
    );
    sqlx::query("DELETE FROM programs WHERE program_type = $1")
        .bind(&category)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert_eq!(seen.0, sido);
    assert_eq!(seen.1, geumjeong);
    assert_eq!(seen.2, sido, "a district of another sido filters nothing");
    assert_eq!(seen.3, sido, "an unreadable district filters nothing");
}

/// 마감 빠른 순 stays about deadlines (this week before next week, rolling
/// rows last) and 지원금 높은 순 about amounts; within a week, and within one
/// amount, the widely viewed everyday benefit is above the little viewed
/// welfare row that happens to close first.
#[tokio::test]
async fn the_sorts_break_ties_by_usefulness() {
    let _catalog_guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = Uuid::new_v4().simple().to_string()[..10].to_owned();
    let token = format!("use{tag}");
    // Enough counted rows of one source and scope for a percentile.
    sqlx::query(
        "INSERT INTO programs (title, source_type, source_id, program_type, program_status, is_active, raw_payload)
         SELECT 'peer ' || n, 'youth_center', $1 || '-peer-' || n, 'policy', 'active', true,
                jsonb_build_object('inqCnt', (n * 10)::text)
         FROM generate_series(1, 30) n",
    )
    .bind(&tag)
    .execute(&pool)
    .await
    .unwrap();
    // (title, program_type, views, days to the deadline; none = rolling).
    let rows: [(&str, &str, i32, Option<i32>); 4] = [
        ("crisis", "welfare", 15, Some(2)),
        ("rent", "financial_product", 100_000, Some(5)),
        ("next-week", "financial_product", 90_000, Some(9)),
        ("rolling", "financial_product", 95_000, None),
    ];
    for (name, program_type, views, days) in rows {
        sqlx::query(
            "INSERT INTO programs (title, source_type, source_id, program_type, program_status, is_active, raw_payload, deadline_at)
             VALUES ($1, 'youth_center', $2, $3, 'active', true, jsonb_build_object('inqCnt', $4::text),
                     now() + make_interval(days => $5))",
        )
        .bind(format!("{token} {name}"))
        .bind(format!("{tag}-{name}"))
        .bind(program_type)
        .bind(views)
        .bind(days)
        .execute(&pool)
        .await
        .unwrap();
    }
    let mut connection = pool.acquire().await.unwrap();
    let first = mazimi_core::usefulness::refresh_reach(&mut connection)
        .await
        .unwrap();
    let again = mazimi_core::usefulness::refresh_reach(&mut connection)
        .await
        .unwrap();
    let percentiles: Vec<(String, i16)> = sqlx::query_as(
        "SELECT p.title, r.percentile FROM programs p JOIN program_reach r ON r.program_id = p.id
         WHERE p.source_id LIKE $1 || '-%' AND p.title LIKE $2 || ' %' ORDER BY r.percentile",
    )
    .bind(&tag)
    .bind(&token)
    .fetch_all(&mut *connection)
    .await
    .unwrap();
    // The SQL formula and the Rust one are one score, a row with no count
    // (the peers' source has one, a manual row has none) included.
    sqlx::query(
        "INSERT INTO programs (title, source_type, source_id, program_type, program_status, is_active)
         VALUES ('uncounted', 'manual', $1 || '-uncounted', 'housing', 'active', true)",
    )
    .bind(&tag)
    .execute(&mut *connection)
    .await
    .unwrap();
    let scored: Vec<(String, Option<i16>, Option<String>, i32)> = sqlx::query_as(&format!(
        "SELECT programs.title, {reach}, programs.field_category, {score}
         FROM programs WHERE programs.source_id LIKE $1 || '-%'",
        reach = mazimi_core::usefulness::reach_sql("programs.id"),
        score = mazimi_core::usefulness::row_score_sql("programs"),
    ))
    .bind(&tag)
    .fetch_all(&mut *connection)
    .await
    .unwrap();
    drop(connection);
    let sorted = |sort: &'static str| {
        let base = base.clone();
        let token = token.clone();
        async move {
            titles(
                &base,
                &[("q", token.as_str()), ("sort", sort), ("per_page", "50")],
            )
            .await
            .into_iter()
            .map(|title| title.rsplit(' ').next().unwrap().to_owned())
            .collect::<Vec<_>>()
        }
    };
    let seen = (
        sorted("deadline").await,
        sorted("benefit_desc").await,
        sorted("deadline_asc").await,
    );
    sqlx::query("DELETE FROM programs WHERE source_id LIKE $1 || '-%'")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert_eq!(scored.len(), 35);
    for (title, reach, field, sql_score) in &scored {
        assert_eq!(
            *sql_score,
            mazimi_core::usefulness::score(*reach, field.as_deref()),
            "{title}: reach {reach:?}, field {field:?}"
        );
    }
    assert!(
        scored
            .iter()
            .any(|(title, reach, ..)| title == "uncounted" && reach.is_none()),
        "a source with no count has no percentile"
    );
    assert!(first.written >= 34, "{first:?}");
    assert_eq!(again.written, 0, "an unchanged catalogue writes nothing");
    let order: Vec<&str> = percentiles
        .iter()
        .map(|(title, _)| title.rsplit(' ').next().unwrap())
        .collect();
    assert_eq!(order, ["crisis", "next-week", "rolling", "rent"]);
    assert_eq!(seen.0, ["rent", "crisis", "next-week", "rolling"]);
    assert_eq!(seen.1, ["rent", "rolling", "next-week", "crisis"]);
    // The plain deadline order is unchanged.
    assert_eq!(seen.2, ["crisis", "rent", "next-week", "rolling"]);
}
