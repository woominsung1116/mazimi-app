//! The order, the named place and the rescue of a catalogue search, the
//! amount sort and the collapsing of copies. Titles, providers and regions
//! are production rows of 2026-12-24.

use super::*;

struct Catalogue {
    pool: sqlx::PgPool,
    base: String,
    /// `program_type` of this test's rows: every list below asks for it.
    kind: String,
}

/// Source, title, provider, regions, districts.
type Row<'a> = (&'a str, &'a str, &'a str, &'a [&'a str], &'a [&'a str]);

impl Catalogue {
    async fn new(rows: &[Row<'_>]) -> Self {
        let pool = PgPoolOptions::new()
            .max_connections(2)
            .connect(&DATABASE_URL)
            .await
            .unwrap();
        let catalogue = Self {
            pool,
            base: start_test_server().await,
            kind: format!("find_{}", Uuid::new_v4().simple()),
        };
        for row in rows {
            catalogue.add(row).await;
        }
        catalogue
    }

    async fn add(&self, (source, title, provider, regions, districts): &Row<'_>) -> Uuid {
        sqlx::query_scalar(
            "INSERT INTO programs (title, source_type, source_id, program_type, program_status,
                                   is_active, provider_name, regions, region_districts)
             VALUES ($1, $2, gen_random_uuid()::text, $3, 'active', true, $4, $5, $6) RETURNING id",
        )
        .bind(title)
        .bind(source)
        .bind(&self.kind)
        .bind(provider)
        .bind(regions)
        .bind(districts)
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn set(&self, title: &str, change: &str) {
        let done = sqlx::query(&format!(
            "UPDATE programs SET {change} WHERE title = $1 AND program_type = $2"
        ))
        .bind(title)
        .bind(&self.kind)
        .execute(&self.pool)
        .await
        .unwrap();
        assert_eq!(done.rows_affected(), 1, "{title}");
    }

    async fn page(&self, query: &[(&str, &str)], token: Option<&str>) -> Value {
        let mut request = Client::new()
            .get(format!("{}/api/v1/programs", self.base))
            .query(&[("program_type", self.kind.as_str())])
            .query(query);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 200, "{query:?}");
        response.json().await.unwrap()
    }

    /// Titles as the installed app searches: always with `sort=deadline`.
    async fn search(&self, q: &str, region: Option<&str>) -> Vec<String> {
        let mut query = vec![("q", q)];
        query.extend(region.map(|region| ("region", region)));
        self.search_with(&query).await
    }

    async fn search_with(&self, query: &[(&str, &str)]) -> Vec<String> {
        let mut query = query.to_vec();
        query.push(("sort", "deadline"));
        let body = self.page(&query, None).await;
        let titles = titles(&body);
        assert_eq!(body["total"], titles.len(), "{query:?}");
        titles
    }

    async fn clean(self) {
        sqlx::query("DELETE FROM programs WHERE program_type = $1")
            .bind(&self.kind)
            .execute(&self.pool)
            .await
            .unwrap();
        self.pool.close().await;
    }
}

fn titles(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["title"].as_str().unwrap().to_owned())
        .collect()
}

/// S3: the match decides, whatever `sort` the app sends; then open intakes
/// before the ones that have not begun.
#[tokio::test]
async fn a_search_is_ordered_by_how_well_a_row_matches() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[
        (
            "manual",
            "충남도립대 등록금 장학금 지급",
            "교무학생처",
            &["chungnam"],
            &[],
        ),
        (
            "manual",
            "우수학생 국가장학금 지원",
            "과학기술정보통신부",
            &[],
            &[],
        ),
        ("manual", "국가장학금(Ⅰ, Ⅱ유형)", "교육부", &[], &[]),
        (
            "manual",
            "이공계 우수학생 국가장학금 지원",
            "과학기술정보통신부",
            &[],
            &[],
        ),
    ])
    .await;
    // The one that closes first only mentions the words.
    c.set(
        "충남도립대 등록금 장학금 지급",
        "summary = '국가장학금을 뺀 등록금', deadline_at = now() + interval '1 day'",
    )
    .await;
    c.set("우수학생 국가장학금 지원", "program_status = 'always_open'")
        .await;
    let found = c.search("국가장학금", None).await;
    let spaced = c.search("국가 장학금", None).await;
    c.clean().await;
    assert_eq!(found[0], "국가장학금(Ⅰ, Ⅱ유형)");
    assert_eq!(found[3], "충남도립대 등록금 장학금 지급");
    assert_eq!(spaced, found);
}

/// S4: a place in the query is the region asked for, not the profile's; a
/// word that only looks like a place stays a word.
/// The text a search reads is stored; it follows every write to the row.
#[tokio::test]
async fn a_search_reads_the_row_as_it_is_now() {
    let catalogue =
        Catalogue::new(&[("gov_benefits", "K-패스 교통비 지원", "국토교통부", &[], &[])]).await;
    let found = |q: &'static str| {
        let catalogue = &catalogue;
        async move { catalogue.search(q, None).await }
    };
    for q in ["k패스", "국토교통부", "패스교통비"] {
        assert_eq!(found(q).await, ["K-패스 교통비 지원"], "{q}");
    }
    catalogue
        .set(
            "K-패스 교통비 지원",
            "title = '강아지 등록비', provider_name = '양천구', summary = '반려동물 내장칩'",
        )
        .await;
    for q in ["강아지", "양천구 등록비", "내장칩"] {
        assert_eq!(found(q).await, ["강아지 등록비"], "{q}");
    }
    assert!(found("국토교통부").await.is_empty());
    let texts = |pool: sqlx::PgPool, kind: String| async move {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM program_search_text WHERE body LIKE '%내장칩%'
             AND (program_id IN (SELECT id FROM programs WHERE program_type = $1)
                  OR NOT EXISTS (SELECT 1 FROM programs p WHERE p.id = program_id))",
        )
        .bind(kind)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    assert_eq!(
        texts(catalogue.pool.clone(), catalogue.kind.clone()).await,
        1
    );
    sqlx::query("DELETE FROM programs WHERE program_type = $1")
        .bind(&catalogue.kind)
        .execute(&catalogue.pool)
        .await
        .unwrap();
    assert_eq!(
        texts(catalogue.pool.clone(), catalogue.kind.clone()).await,
        0
    );
    catalogue.clean().await;
}

#[tokio::test]
async fn a_place_in_the_query_takes_the_place_of_the_profile_region() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[
        (
            "manual",
            "청년 월세 지원 사업",
            "부산광역시 인구청년정책",
            &["busan"],
            &[],
        ),
        (
            "manual",
            "2026 청년 월세 지원",
            "서울특별시 주택실",
            &["seoul"],
            &[],
        ),
        ("manual", "주거안정 월세대출", "국토교통부", &[], &[]),
        (
            "manual",
            "청년 월세 지원",
            "경기도 수원시 문화청년",
            &["gyeonggi"],
            &["41111", "41113", "41115", "41117"],
        ),
        (
            "manual",
            "청년월세 지원",
            "경기도 도시주택실",
            &["gyeonggi"],
            &[],
        ),
        (
            "manual",
            "고령 운전자 면허 반납 지원",
            "서울특별시",
            &["seoul"],
            &[],
        ),
        (
            "manual",
            "고령 농업인 보행기 지원",
            "경상북도 고령군",
            &["gyeongbuk"],
            &["47830"],
        ),
    ])
    .await;
    let busan = c.search("부산 월세", Some("seoul")).await;
    let district = c.search("수원시 월세", Some("seoul")).await;
    let seoul = c.search("월세", Some("seoul")).await;
    let place_only = c.search("부산", Some("seoul")).await;
    let word = c.search("고령 운전자", Some("seoul")).await;
    let county = c.search("고령군 보행기", Some("seoul")).await;
    c.clean().await;
    assert_eq!(busan, ["청년 월세 지원 사업", "주거안정 월세대출"]);
    // The named city, its province, the country.
    assert_eq!(
        district,
        ["청년 월세 지원", "청년월세 지원", "주거안정 월세대출"]
    );
    assert_eq!(
        seoul.len(),
        2,
        "without a place the profile decides: {seoul:?}"
    );
    assert_eq!(place_only, ["청년 월세 지원 사업"]);
    assert_eq!(word, ["고령 운전자 면허 반납 지원"]);
    assert_eq!(county, ["고령 농업인 보행기 지원"]);
}

/// A name that is a 광역시 and the member's own city is their city.
#[tokio::test]
async fn a_shared_place_name_is_read_from_the_members_own_district() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[
        (
            "manual",
            "청년 월세 한시 특별지원",
            "전남광주통합특별시",
            &["gwangju"],
            &[],
        ),
        (
            "manual",
            "광주시 청년 월세 지원",
            "경기도 광주시",
            &["gyeonggi"],
            &["41610"],
        ),
    ])
    .await;
    let query = |district| {
        [
            ("q", "광주 월세"),
            ("region", "gyeonggi"),
            ("district", district),
        ]
    };
    let own = c.search_with(&query("41610")).await;
    let other = c.search_with(&query("41110")).await;
    c.clean().await;
    // The other one carries the name in its text, so it stays, after.
    assert_eq!(own, ["광주시 청년 월세 지원", "청년 월세 한시 특별지원"]);
    assert_eq!(other[0], "청년 월세 한시 특별지원", "{other:?}");
}

/// S7: the everyday name, the support text and a slip find the programme;
/// none of them adds a row to a search that finds something itself.
#[tokio::test]
async fn a_search_without_a_match_is_rescued_and_never_diluted() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[
        (
            "national_welfare",
            "통합문화이용권",
            "문화체육관광부",
            &[],
            &[],
        ),
        (
            "manual",
            "공연티켓할인(문화누리카드)",
            "(재)인천문화재단",
            &["incheon"],
            &[],
        ),
        (
            "youth_center",
            "영도 청년 자격증 응시료 지원",
            "부산광역시 영도구",
            &["busan"],
            &["26200"],
        ),
        ("manual", "국가장학금(Ⅰ, Ⅱ유형)", "교육부", &[], &[]),
        (
            "manual",
            "부산 대중교통비 지원",
            "부산광역시",
            &["busan"],
            &[],
        ),
    ])
    .await;
    let alias = "문화누리카드";
    let id = format!("test-{}", c.kind);
    c.set("통합문화이용권", &format!("source_id = '{id}'"))
        .await;
    sqlx::query("INSERT INTO program_search_aliases (source_type, source_id, alias, evidence) VALUES ('national_welfare', $1, $2, 'test')")
        .bind(&id).bind(alias).execute(&c.pool).await.unwrap();
    c.set(
        "영도 청년 자격증 응시료 지원",
        "raw_payload = jsonb_build_object('plcySprtCn', '토익, 토플 등 어학시험 응시료 실비')",
    )
    .await;
    let named = c.search(alias, None).await;
    let support = c.search("토익 응시료", None).await;
    let own = c.search("응시료", None).await;
    let slip = c.search("국가장항금", None).await;
    let exact = c.search("국가장학금", None).await;
    let school = c.search("부산대", None).await;
    let nothing = c.search("스타벅스", None).await;
    // Another word, and two unknown ones: no slip of one.
    let other = c.search("비행기", None).await;
    let two = c.search("국가장항금 스타벅스", None).await;
    let beside = c.search("국가장항금 교육부", None).await;
    sqlx::query("DELETE FROM program_search_aliases WHERE source_id = $1")
        .bind(&id)
        .execute(&c.pool)
        .await
        .unwrap();
    c.clean().await;
    assert_eq!(named, ["통합문화이용권", "공연티켓할인(문화누리카드)"]);
    assert_eq!(support, ["영도 청년 자격증 응시료 지원"]);
    assert_eq!(own, support);
    assert_eq!(slip, ["국가장학금(Ⅰ, Ⅱ유형)"]);
    assert_eq!(exact, slip);
    assert_eq!(school, Vec::<String>::new(), "부산대 is not 부산 대중교통");
    assert_eq!(nothing, Vec::<String>::new());
    assert_eq!(other, nothing);
    assert_eq!(two, nothing);
    assert_eq!(beside, slip);
}

/// S5: the amounts read from the text order the list and are not served.
#[tokio::test]
async fn the_amount_sort_reads_the_amount_of_the_text() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[
        ("manual", "청년일자리도약장려금", "고용노동부", &[], &[]),
        ("manual", "청년 면접수당", "경기도", &[], &[]),
        ("manual", "청년 월세 지원", "국토교통부", &[], &[]),
    ])
    .await;
    for (title, amount) in [("청년 면접수당", 25_000), ("청년 월세 지원", 200_000)] {
        sqlx::query(
            "INSERT INTO program_benefit_signals (program_id, kind, monthly_amount, amount_quote, rules_version, input_hash)
             SELECT id, 'direct', $2, 'quote', 'test', 'test' FROM programs WHERE title = $1 AND program_type = $3",
        )
        .bind(title)
        .bind(amount)
        .bind(&c.kind)
        .execute(&c.pool)
        .await
        .unwrap();
    }
    let body = c.page(&[("sort", "benefit_desc")], None).await;
    c.clean().await;
    assert_eq!(
        titles(&body),
        ["청년 월세 지원", "청년 면접수당", "청년일자리도약장려금"]
    );
    assert_eq!(body["items"][0]["benefit_amount_monthly"], Value::Null);
}

/// S9: two sources' rows of one programme are one row of the list, on every
/// page and in the total: the open one, the member's own if they saved one.
#[tokio::test]
async fn copies_of_one_programme_are_one_row_before_paging() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[
        ("manual", "청년내일저축계좌", "보건복지부", &[], &[]),
        (
            "manual",
            "국민취업지원제도",
            "제주특별자치도",
            &["jeju"],
            &[],
        ),
    ])
    .await;
    let row = |source| (source, "국민취업지원제도", "고용노동부", &[][..], &[][..]);
    let first = c.add(&row("gov_benefits")).await;
    let second = c.add(&row("youth_center")).await;
    let mut connection = c.pool.acquire().await.unwrap();
    mazimi_core::copies::refresh(&mut connection).await.unwrap();
    drop(connection);
    let (user, token, _) = create_test_user(&c.base).await;
    let mut pages = Vec::new();
    for page in ["1", "2", "3"] {
        let body = c
            .page(&[("per_page", "1"), ("page", page)], Some(&token))
            .await;
        assert_eq!(body["total"], 3);
        assert_eq!(body["has_next"], page != "3");
        pages.extend(ids(&body));
    }
    let listed = pages.iter().find(|id| [first, second].contains(id));
    let hidden = if listed == Some(&first) {
        second
    } else {
        first
    };
    let both = pages.contains(&first) && pages.contains(&second);
    sqlx::query("INSERT INTO user_bookmarks(user_id, program_id) VALUES($1, $2)")
        .bind(user)
        .bind(hidden)
        .execute(&c.pool)
        .await
        .unwrap();
    let own = ids(&c.page(&[("q", "국민취업지원제도")], Some(&token)).await);
    let guest = ids(&c.page(&[("q", "국민취업지원제도")], None).await);
    c.clean().await;
    assert!(listed.is_some() && !both, "{pages:?}");
    assert_eq!(own.len(), 2);
    assert!(own.contains(&hidden), "the saved copy is the one listed");
    assert!(!guest.contains(&hidden));
}

fn ids(body: &Value) -> Vec<Uuid> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().parse().unwrap())
        .collect()
}

/// Of 행복주택's two rows the one that states the whole country stands for the
/// programme, with a region, without one and in a search, whichever row it is.
#[tokio::test]
async fn the_nationwide_copy_stands_for_one_whose_area_is_left_to_check() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[("manual", "부산 행복주택", "부산광역시", &["busan"], &[])]).await;
    let row = |source| (source, "행복주택 공급", "국토교통부", &[][..], &[][..]);
    let copies = [
        c.add(&row("gov_benefits")).await,
        c.add(&row("national_welfare")).await,
    ];
    let mut connection = c.pool.acquire().await.unwrap();
    mazimi_core::copies::refresh(&mut connection).await.unwrap();
    drop(connection);
    let mut wrong = Vec::new();
    for (unsaid, stated) in [(copies[0], copies[1]), (copies[1], copies[0])] {
        sqlx::query(
            "UPDATE programs SET normalized_payload = CASE WHEN id = $1 THEN
                 '{\"scope_note\":\"national_area_condition\"}'::jsonb END WHERE id = ANY($2)",
        )
        .bind(unsaid)
        .bind(copies)
        .execute(&c.pool)
        .await
        .unwrap();
        for query in [
            &[][..],
            &[("region", "busan")],
            &[("q", "행복주택")],
            &[("q", "행복주택"), ("region", "busan")],
        ] {
            let body = c.page(query, None).await;
            let listed = ids(&body);
            let shown = body["items"].as_array().unwrap();
            if !listed.contains(&stated)
                || listed.contains(&unsaid)
                || body["total"] != 2
                || shown
                    .iter()
                    .any(|item| item["regions"] == json!(["unknown"]))
            {
                wrong.push((query.to_vec(), body["total"].clone(), listed));
            }
        }
    }
    c.clean().await;
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A closed row is found by a search only: last, after the rows whose region
/// is open and however well it matches; a closed copy never stands for an
/// open one. No list, chip or order without a search has it.
#[tokio::test]
async fn a_closed_row_is_last_in_a_search_and_in_no_other_list() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[
        ("manual", "청년도약계좌", "금융위원회", &[], &[]),
        (
            "manual",
            "청년도약계좌 연계 상담",
            "부산광역시",
            &["busan"],
            &[],
        ),
        (
            "manual",
            "청년도약계좌 안내",
            "서민금융진흥원",
            &["unknown"],
            &[],
        ),
    ])
    .await;
    let row = |source| {
        (
            source,
            "청년문화예술패스",
            "문화체육관광부",
            &[][..],
            &[][..],
        )
    };
    let open_copy = c.add(&row("gov_benefits")).await;
    let closed_copy = c.add(&row("national_welfare")).await;
    let closed: Uuid = sqlx::query_scalar(
        "SELECT id FROM programs WHERE title = '청년도약계좌' AND program_type = $1",
    )
    .bind(&c.kind)
    .fetch_one(&c.pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE programs SET summary = '모집기간: 2025.5.4. ~ 2025.5.20.' WHERE id = ANY($1)",
    )
    .bind([closed, closed_copy])
    .execute(&c.pool)
    .await
    .unwrap();
    let mut connection = c.pool.acquire().await.unwrap();
    mazimi_core::copies::refresh(&mut connection).await.unwrap();
    drop(connection);
    mazimi_worker::intake::refresh(&c.pool, chrono::Utc::now())
        .await
        .unwrap();
    // The dated round of a copy may close a silent one: here it said nothing.
    sqlx::query("DELETE FROM program_intakes WHERE program_id = $1")
        .bind(open_copy)
        .execute(&c.pool)
        .await
        .unwrap();
    let mut listed = vec![];
    for query in [
        &[][..],
        &[("region", "busan")],
        &[("status", "open")],
        &[("status", "upcoming")],
        &[("closing_within", "31")],
        &[("sort", "deadline")],
        &[("sort", "benefit_desc")],
        &[("q", "청년도약계좌"), ("status", "open")],
    ] {
        listed.push((query, c.page(query, None).await));
    }
    let mut found = vec![];
    for query in [
        &[("q", "청년도약계좌")][..],
        &[("q", "청년도약계좌"), ("region", "busan")],
        &[("q", "청년도약계좌"), ("sort", "deadline")],
    ] {
        found.push(c.page(query, None).await);
    }
    let copies = c.page(&[("q", "청년문화예술패스")], None).await;
    c.clean().await;
    for (query, body) in &listed {
        let ids = ids(body);
        assert!(
            !ids.contains(&closed) && !ids.contains(&closed_copy),
            "{query:?} {body}"
        );
        assert_eq!(body["total"], ids.len(), "{query:?}");
    }
    assert!(ids(&listed[0].1).contains(&open_copy));
    for body in &found {
        assert_eq!(body["total"], 3, "{body}");
        assert_eq!(ids(body)[2], closed, "{body}");
        assert_eq!(body["items"][2]["program_status"], "closed");
    }
    assert_eq!(found[1]["items"][1]["regions"], json!(["unknown"]));
    assert_eq!(ids(&copies), [open_copy]);
    assert_eq!(copies["total"], 1);
}

/// 국가장학금 has no date of its own; its reviewed round (until 2027-01-07)
/// is the one date of every surface, also after that round.
#[tokio::test]
async fn a_reviewed_round_is_one_date_on_every_surface() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[]).await;
    let now = chrono::Utc::now();
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO programs (title, source_type, source_id, program_type, program_status,
                               is_active, provider_name, regions, application_method, updated_at)
         VALUES ('국가장학금(Ⅰ, Ⅱ유형)', 'national_welfare', 'national_welfare_WLF00003197', $1,
                 'active', true, '한국장학재단', '{}', '온라인신청', now()) RETURNING id",
    )
    .bind(&c.kind)
    .fetch_one(&c.pool)
    .await
    .unwrap();
    mazimi_worker::intake::refresh(&c.pool, now).await.unwrap();
    let (user, token, _) = create_test_user(&c.base).await;
    sqlx::query("INSERT INTO user_bookmarks(user_id, program_id) VALUES($1, $2)")
        .bind(user)
        .bind(id)
        .execute(&c.pool)
        .await
        .unwrap();
    let get = |path: String| {
        let request = Client::new()
            .get(format!("{}/api/v1/{path}", c.base))
            .bearer_auth(&token);
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 200, "{path}");
            response.json::<Value>().await.unwrap()
        }
    };
    let row: mazimi_core::models::Program = sqlx::query_as("SELECT * FROM programs WHERE id = $1")
        .bind(id)
        .fetch_one(&c.pool)
        .await
        .unwrap();
    let round = row.intake_at(now);
    let found = c.page(&[("q", "국가장학금")], None).await;
    let list = c.page(&[], None).await;
    let detail = get(format!("programs/{id}")).await;
    let saved = get("my/saved".into()).await;
    let assistant = get(format!("programs/{id}/assistant")).await;
    let dashboard = get("dashboard".into()).await;
    let bell = Client::new()
        .post(format!("{}/api/v1/alerts/preferences", c.base))
        .bearer_auth(&token)
        .json(&json!({"program_id": id, "enabled": true}))
        .send()
        .await
        .unwrap()
        .status();
    let preview: Value = Client::new()
        .post(format!(
            "{}/api/v1/recommend/preview?scope=all&limit=500",
            c.base
        ))
        .json(&json!({"birth_year": 2005, "region_code": "busan", "enrollment_status": "enrolled"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user)
        .execute(&c.pool)
        .await
        .unwrap();
    c.clean().await;
    if now
        < "2027-01-07T09:00:00Z"
            .parse::<chrono::DateTime<chrono::Utc>>()
            .unwrap()
    {
        let day = round.closes_at.map(mazimi_core::seoul_date);
        assert_eq!(day.unwrap().to_string(), "2027-01-07");
    }
    let day = json!(round.closes_at.map(mazimi_core::seoul_date));
    let moment = json!(round.closes_at);
    assert_eq!(found["items"][0]["deadline_date"], day, "{found}");
    assert_eq!(found["items"][0]["effective_deadline"], moment, "{found}");
    assert_eq!(detail["deadline_date"], day, "{detail}");
    assert_eq!(detail["effective_deadline"], moment, "{detail}");
    assert_eq!(saved["items"][0]["effective_deadline"], moment, "{saved}");
    assert_eq!(assistant["deadline_at"], moment, "{assistant}");
    let can_alert = mazimi_core::intake::alert_can_fire(round.closes_at, now);
    assert_eq!(bell, if can_alert { 200 } else { 409 });
    let card = preview["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["program_id"] == id.to_string());
    let soon = &dashboard["upcoming_deadlines"][0]["application_end_at"];
    match round.phase {
        mazimi_core::intake::Phase::Closed => {
            assert!(card.is_none() && soon.is_null() && ids(&list).is_empty());
        }
        _ => {
            assert_eq!(list["items"][0]["deadline_date"], day, "{list}");
            assert_eq!(card.unwrap()["deadline"], day, "{card:?}");
            assert_eq!(soon, &moment, "{dashboard}");
        }
    }
}

/// 노후긴급자금 대부지원 stood above the housing rows of a 21-year-old who
/// searched 월세: a row for the old alone is found, after what may be theirs.
/// Its own name still finds it first, and nobody asked a guest their age.
#[tokio::test]
async fn a_search_lists_rows_for_the_old_after_what_a_young_member_may_have() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let (old, other) = ("노후 월세자금 대부", "주거 상담");
    let c = Catalogue::new(&[
        ("manual", old, "부산광역시", &["busan"], &[]),
        ("manual", other, "부산광역시", &["busan"], &[]),
    ])
    .await;
    c.set(other, "summary = '월세 계약을 돕습니다'").await;
    sqlx::query("INSERT INTO program_youth_fit(program_id,verdict,target,rule,classifier_version,input_hash,reviewed_verdict,reviewed_target,reviewed_by,reviewed_at) SELECT id,'off_target','elder','S2','youth_fit_v1',repeat('a',64),'off_target','elder','test',now() FROM programs WHERE title = $1 AND program_type = $2")
        .bind(old)
        .bind(&c.kind)
        .execute(&c.pool)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&c.base).await;
    sqlx::query("UPDATE user_profiles SET birth_year = $2 WHERE user_id = $1")
        .bind(user)
        .bind(chrono::Datelike::year(&chrono::Utc::now()) - 21)
        .execute(&c.pool)
        .await
        .unwrap();
    let member = Some(token.as_str());
    let word = titles(&c.page(&[("q", "월세")], member).await);
    let name = titles(&c.page(&[("q", old)], member).await);
    let guest = titles(&c.page(&[("q", "월세")], None).await);
    c.clean().await;

    assert_eq!(word, [other, old]);
    assert_eq!(name[0], old);
    assert_eq!(guest, [old, other]);
}

/// A 26-year-old in 부산 searches 취업: a benefit they may have stands before
/// one for the 40s and over that matches better, but the benefit whose name
/// they typed stays first. 전체 holds what is announced too, and what closes
/// soon in the saved region is what closes in the saved district.
#[tokio::test]
async fn a_members_search_and_lists_follow_their_conditions() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let c = Catalogue::new(&[
        ("manual", "경력 재취업 지원", "부산광역시", &["busan"], &[]),
        ("manual", "일자리 상담", "부산광역시", &["busan"], &[]),
        (
            "manual",
            "해운대구 정착금",
            "해운대구",
            &["busan"],
            &["26350"],
        ),
        ("manual", "금정구 정착금", "금정구", &["busan"], &["26410"]),
    ])
    .await;
    c.set("경력 재취업 지원", "min_age = 40, max_age = 64")
        .await;
    c.set("일자리 상담", "summary = '취업을 돕습니다'").await;
    let (user, token, _) = create_test_user(&c.base).await;
    sqlx::query("UPDATE user_profiles SET birth_year = $2, city_code = '26410' WHERE user_id = $1")
        .bind(user)
        .bind(chrono::Datelike::year(&chrono::Utc::now()) - 26)
        .execute(&c.pool)
        .await
        .unwrap();
    let of = |body: Value| titles(&body);
    let member = Some(token.as_str());
    let word = of(c.page(&[("q", "취업")], member).await);
    let guest = of(c.page(&[("q", "취업")], None).await);
    let name = of(c.page(&[("q", "경력 재취업 지원")], member).await);
    // A region left open is one thing to check, an age is not theirs.
    c.set("일자리 상담", "regions = '{unknown}'").await;
    let picked_region = [("q", "취업"), ("region", "busan")];
    let unresolved = of(c.page(&picked_region, member).await);

    for title in ["해운대구 정착금", "금정구 정착금"] {
        c.set(title, "deadline_at = now() + interval '3 days'")
            .await;
    }
    let soon = [
        ("region", "busan"),
        ("status", "open"),
        ("closing_within", "7"),
    ];
    let home = of(c.page(&soon, member).await);
    let mut elsewhere = soon.to_vec();
    elsewhere.push(("district", "26350"));
    let picked = of(c.page(&elsewhere, member).await);
    let nobody = c.page(&soon, None).await;

    c.set(
        "일자리 상담",
        "program_status = 'upcoming', application_start_at = now() + interval '9 days'",
    )
    .await;
    let all = c.page(&[], None).await;
    let open = c.page(&[("status", "open")], None).await;
    c.clean().await;

    assert_eq!(word, ["일자리 상담", "경력 재취업 지원"]);
    assert_eq!(unresolved, word);
    assert_eq!(guest, ["경력 재취업 지원", "일자리 상담"]);
    assert_eq!(name[0], "경력 재취업 지원");
    assert_eq!(home, ["금정구 정착금"]);
    assert_eq!(picked, ["해운대구 정착금"]);
    assert_eq!(nobody["total"], 2);
    assert_eq!(all["total"], 4, "{all}");
    assert_eq!(open["total"], 3, "{open}");
}

/// "마감 빠른 순" for a 75-year-old: a benefit for their age, which has no
/// date, stands before one for everybody that closes this week. A guest has
/// no conditions, so there the date decides.
#[tokio::test]
async fn a_row_that_fits_the_member_stands_before_a_dated_general_one() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let (own, general) = ("노인 무릎인공관절 수술 지원", "생활 안정 지원");
    let c = Catalogue::new(&[
        ("manual", own, "보건복지부", &[], &[]),
        ("manual", general, "보건복지부", &[], &[]),
    ])
    .await;
    c.set(own, "min_age = 60").await;
    c.set(general, "deadline_at = now() + interval '3 days'")
        .await;
    let (user, token, _) = create_test_user(&c.base).await;
    sqlx::query("UPDATE user_profiles SET birth_year = $2 WHERE user_id = $1")
        .bind(user)
        .bind(chrono::Datelike::year(&chrono::Utc::now()) - 75)
        .execute(&c.pool)
        .await
        .unwrap();
    let sort = [("sort", "deadline")];
    let member = titles(&c.page(&sort, Some(token.as_str())).await);
    let guest = titles(&c.page(&sort, None).await);
    c.clean().await;

    assert_eq!(member, [own, general]);
    assert_eq!(guest, [general, own]);
}
