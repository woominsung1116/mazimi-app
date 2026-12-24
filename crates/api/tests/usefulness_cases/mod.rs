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
            "INSERT INTO programs (title, source_type, source_id, program_type, program_status, is_active, raw_payload, deadline_at, provider_kind)
             VALUES ($1, 'youth_center', $2, $3, 'active', true, jsonb_build_object('inqCnt', $4::text),
                     now() + make_interval(days => $5), $6)",
        )
        .bind(format!("{token} {name}"))
        .bind(format!("{tag}-{name}"))
        .bind(program_type)
        .bind(views)
        .bind(days)
        // What the lists below ask for: a search would order by its match.
        .bind(&token)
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
         WHERE p.source_id LIKE $1 || '-%' AND p.title LIKE $2 || ' %' ORDER BY r.percentile, p.title",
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
        score = mazimi_core::usefulness::score_sql(
            &mazimi_core::usefulness::reach_sql("programs.id"),
            "programs.field_category"
        ),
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
                &[
                    ("provider_kind", token.as_str()),
                    ("sort", sort),
                    ("per_page", "50"),
                ],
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
    // The page window and the final row lookup must agree on order. A
    // page past the end still reports the total, as does a two-row page.
    for (sort, expected) in [
        ("deadline", &seen.0),
        ("benefit_desc", &seen.1),
        ("deadline_asc", &seen.2),
    ] {
        let mut names = Vec::new();
        for page in ["1", "2", "3"] {
            let result: Value = Client::new()
                .get(format!("{base}/api/v1/programs"))
                .query(&[
                    ("provider_kind", token.as_str()),
                    ("sort", sort),
                    ("per_page", "2"),
                    ("page", page),
                ])
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(result["total"], 4);
            assert_eq!(result["has_next"], page == "1");
            let items = result["items"].as_array().unwrap();
            assert_eq!(items.len(), if page == "3" { 0 } else { 2 });
            for item in items {
                names.push(
                    item["title"]
                        .as_str()
                        .unwrap()
                        .rsplit(' ')
                        .next()
                        .unwrap()
                        .to_owned(),
                );
            }
        }
        assert_eq!(&names, expected, "{sort}");
    }
    let empty: Value = Client::new()
        .get(format!("{base}/api/v1/programs"))
        .query(&[
            ("q", format!("{token}-missing")),
            ("sort", "relevance".to_string()),
        ])
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["has_next"], false);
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
    // Stored in steps of ten.
    let stored: Vec<(&str, i16)> = percentiles
        .iter()
        .map(|(title, percentile)| (title.rsplit(' ').next().unwrap(), *percentile))
        .collect();
    assert_eq!(
        stored,
        [
            ("crisis", 0),
            ("next-week", 90),
            ("rent", 100),
            ("rolling", 100)
        ]
    );
    assert_eq!(seen.0, ["rent", "crisis", "next-week", "rolling"]);
    assert_eq!(seen.1, ["rent", "rolling", "next-week", "crisis"]);
    // The plain deadline order is unchanged.
    assert_eq!(seen.2, ["crisis", "rent", "next-week", "rolling"]);
}

/// A regional row is ranked among the counted rows of its own source and
/// sido: a sido whose rows are little viewed still has a most viewed row,
/// whatever another sido's counts are. A sido with too few counted rows, and
/// a row of several sidos, has no percentile (the score's middle).
#[tokio::test]
async fn a_regional_row_is_ranked_within_its_own_sido() {
    let _catalog_guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let pool = pool().await;
    let tag = Uuid::new_v4().simple().to_string()[..10].to_owned();
    // (sido, rows, view-count unit).
    let (quiet, busy, small) = ("jeju".to_owned(), "ulsan".to_owned(), "sejong".to_owned());
    for (region, rows, unit) in [(&quiet, 25, 1), (&busy, 25, 100_000), (&small, 5, 1_000)] {
        sqlx::query(
            "INSERT INTO programs (title, source_type, source_id, program_type, program_status, is_active, regions, region_districts, raw_payload)
             SELECT $2 || ' ' || n, 'youth_center', $1 || '-' || $2 || '-' || n, 'policy', 'active', true,
                    ARRAY[$2], '{}', jsonb_build_object('inqCnt', (n * $4)::text)
             FROM generate_series(1, $3) n",
        )
        .bind(&tag)
        .bind(region)
        .bind(rows)
        .bind(unit)
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO programs (title, source_type, source_id, program_type, program_status, is_active, regions, region_districts, raw_payload)
         VALUES ('two sidos', 'youth_center', $1 || '-two', 'policy', 'active', true, ARRAY[$2, $3], '{}',
                 jsonb_build_object('inqCnt', '999999999'))",
    )
    .bind(&tag)
    .bind(&quiet)
    .bind(&busy)
    .execute(&pool)
    .await
    .unwrap();
    let mut connection = pool.acquire().await.unwrap();
    mazimi_core::usefulness::refresh_reach(&mut connection)
        .await
        .unwrap();
    // (sido, rows with a percentile, lowest, highest).
    let ranked: Vec<(String, i64, Option<i16>, Option<i16>)> = sqlx::query_as(
        "SELECT p.regions[1], count(r.program_id), min(r.percentile), max(r.percentile)
         FROM programs p LEFT JOIN program_reach r ON r.program_id = p.id
         WHERE p.source_id LIKE $1 || '-%' AND cardinality(p.regions) = 1
         GROUP BY 1 ORDER BY 1",
    )
    .bind(&tag)
    .fetch_all(&mut *connection)
    .await
    .unwrap();
    let off_step: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM program_reach r JOIN programs p ON p.id = r.program_id
         WHERE p.source_id LIKE $1 || '-%' AND r.percentile % $2 <> 0",
    )
    .bind(&tag)
    .bind(mazimi_core::usefulness::REACH_STEP)
    .fetch_one(&mut *connection)
    .await
    .unwrap();
    let two_sidos: Option<i16> = sqlx::query_scalar(&format!(
        "SELECT {} FROM programs WHERE source_id = $1 || '-two'",
        mazimi_core::usefulness::reach_sql("programs.id")
    ))
    .bind(&tag)
    .fetch_one(&mut *connection)
    .await
    .unwrap();
    drop(connection);
    sqlx::query("DELETE FROM programs WHERE source_id LIKE $1 || '-%'")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    assert_eq!(
        ranked,
        [
            (quiet, 25, Some(0), Some(100)),
            (small, 0, None, None),
            (busy, 25, Some(0), Some(100)),
        ]
    );
    assert_eq!(off_step, 0);
    assert_eq!(two_sidos, None);
}
