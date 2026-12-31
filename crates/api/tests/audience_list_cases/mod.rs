//! One gate and one order for every surface that lists programmes
//! (`services::standing`): a row for a group the person answered they are
//! not in is in no list to browse and in no count, a search still finds it
//! last, and what the person saved never disappears.
use super::*;

async fn pool() -> sqlx::PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect(&DATABASE_URL)
        .await
        .unwrap()
}

/// How a GET route treats programmes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lists {
    /// Browses the catalogue: goes through the shared gate.
    Gated,
    /// The recommendation decision itself, the gate's source.
    Decides,
    /// Shows what the person keeps or names: never hides a row.
    Keeps,
    /// Lists no programme, or only for administrators.
    No,
}

/// Every public GET route of the API. A new one fails this test until
/// somebody decides here how it treats programmes; one that is `Gated` must
/// also be in the matrix below.
const ROUTES: &[(&str, Lists)] = &[
    ("/api/v1/programs", Lists::Gated),
    ("/api/v1/programs/corporate-categories", Lists::Gated),
    ("/api/v1/campus/programs", Lists::Gated),
    ("/api/v1/brands", Lists::Gated),
    ("/api/v1/brands/{id}", Lists::Gated),
    ("/api/v1/recommendations", Lists::Decides),
    ("/api/v1/recommendations/status", Lists::Decides),
    ("/api/v1/assistant/bundles", Lists::Decides),
    ("/api/v1/programs/{id}", Lists::Keeps),
    ("/api/v1/programs/{id}/assistant", Lists::Keeps),
    ("/api/v1/programs/{id}/progress", Lists::Keeps),
    ("/api/v1/programs/{id}/preparation", Lists::Keeps),
    (
        "/api/v1/programs/{id}/application-resources/{resource_id}/form-template",
        Lists::Keeps,
    ),
    (
        "/api/v1/programs/{id}/application-resources/{resource_id}/form-pdf",
        Lists::Keeps,
    ),
    ("/api/v1/dashboard", Lists::Keeps),
    ("/api/v1/alerts", Lists::Keeps),
    ("/api/v1/alerts/preferences/{program_id}", Lists::Keeps),
    ("/api/v1/my/saved", Lists::Keeps),
    ("/api/v1/my/applications", Lists::Keeps),
    ("/api/v1/my/applications/{program_id}", Lists::Keeps),
    ("/api/v1/my/application-journeys/{id}", Lists::Keeps),
    ("/api/v1/assistant/briefing", Lists::Keeps),
    ("/api/v1/assistant/conversations", Lists::Keeps),
    ("/api/v1/assistant/conversations/{id}", Lists::Keeps),
    ("/api/v1/assistant/runs/{id}", Lists::Keeps),
    ("/api/v1/assistant/runs/{id}/events", Lists::Keeps),
    ("/api/v1/auth/kakao/start", Lists::No),
    ("/api/v1/auth/kakao/callback", Lists::No),
    ("/api/v1/auth/google/start", Lists::No),
    ("/api/v1/auth/google/callback", Lists::No),
    ("/api/v1/auth/providers", Lists::No),
    ("/api/v1/auth/me", Lists::No),
    ("/api/v1/campus/universities", Lists::No),
    ("/health", Lists::No),
    ("/api/v1/health", Lists::No),
    ("/ready", Lists::No),
    ("/api/v1/ready", Lists::No),
    ("/api/v1/assistant/agent", Lists::No),
    ("/api/v1/assistant/agent/proactive", Lists::No),
    ("/api/v1/profile", Lists::No),
    ("/api/v1/profile/{user_id}", Lists::No),
    ("/api/v1/profile-options", Lists::No),
    ("/api/v1/brands/{id}/favorite", Lists::No),
    ("/api/v1/surveys/{surface}", Lists::No),
    ("/api/v1/alerts/notification-preferences", Lists::No),
    ("/api/v1/my/campus-verification", Lists::No),
    ("/api/v1/my/ai-training-consent", Lists::No),
    ("/api/v1/my/terms-consent", Lists::No),
    ("/api/v1/my/document-items", Lists::No),
    ("/api/v1/payments/status", Lists::No),
];

/// The GET routes `lib.rs` registers, `/admin/` left out.
fn registered() -> Vec<String> {
    let source = include_str!("../../src/lib.rs");
    source
        .split(".route(")
        .skip(1)
        .filter_map(|call| {
            // The call ends where its parentheses close.
            let mut depth = 1;
            let end = call.find(|c| {
                depth += i32::from(c == '(') - i32::from(c == ')');
                depth == 0
            })?;
            let path = call[..end].split('"').nth(1)?;
            let get = call[..end]
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|word| word == "get");
            (get && !path.contains("/admin/")).then(|| path.to_owned())
        })
        .collect()
}

#[test]
fn every_list_route_has_decided_how_it_treats_programmes() {
    let registered = registered();
    assert!(registered.len() > 30, "the reading of lib.rs is broken");
    for path in &registered {
        assert!(
            ROUTES.iter().any(|(known, _)| known == path),
            "{path} is a new GET route: list it here, and gate it with \
             services::standing if it lists programmes to browse"
        );
    }
    for (path, _) in ROUTES {
        assert!(registered.iter().any(|r| r == path), "{path} is gone");
    }
}

struct Row<'a> {
    title: &'a str,
    target: &'a str,
    ages: (Option<i32>, Option<i32>),
    verdict: &'a str,
}

/// An open, undated row with the target text of its source, linked to
/// `brand` as a corporate offer of the same words would be.
async fn insert(pool: &sqlx::PgPool, tag: &str, brand: Uuid, row: Row<'_>) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,regions,min_age,max_age,raw_payload,provider_kind,browse_category,is_active)
         VALUES($1,'corporate_benefit','gov_benefits',$1::text,$2,'active',ARRAY[]::text[],$3,$4,$5,'corporate','food',true)",
    )
    .bind(id)
    .bind(format!("{} {tag}", row.title))
    .bind(row.ages.0)
    .bind(row.ages.1)
    .bind(json!({"지원대상": row.target, "사용자구분": "개인"}))
    .execute(pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO program_youth_fit(program_id,verdict,target,rule,classifier_version,input_hash,reviewed_verdict,reviewed_target,reviewed_by,reviewed_at) VALUES($1,$2,NULLIF($3,''),'S2','youth_fit_v1',repeat('a',64),$2,NULLIF($3,''),'test',now())")
        .bind(id)
        .bind(row.verdict)
        .bind(match row.verdict { "disability_only" => "disability", "veteran_only" => "veteran", "child_only" => "child", "off_target" => "elder", _ => "" })
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO program_brands(program_id,brand_id,relationship_type,is_primary) VALUES($1,$2,'redeemable_at',true)")
        .bind(id)
        .bind(brand)
        .execute(pool)
        .await
        .unwrap();
    id
}

/// Texts of the source rows 2d9213dc (제대군인) and 802f269e (one of many
/// groups is old people), and a 다문화 row.
#[tokio::test]
async fn an_answer_takes_the_rows_of_other_groups_out_of_every_list_and_count() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let first = base.clone();
    let pool = pool().await;
    let tag = format!("gate{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let row = |title, target, ages, verdict| Row {
        title,
        target,
        ages,
        verdict,
    };
    let general = insert(
        &pool,
        &tag,
        brand,
        row("주거비 지원", "무주택 세대구성원", (None, None), "fit"),
    )
    .await;
    let mine = insert(
        &pool,
        &tag,
        brand,
        row(
            "전입 정착금",
            "19세 이상 34세 이하",
            (Some(19), Some(34)),
            "fit",
        ),
    )
    .await;
    let older = insert(
        &pool,
        &tag,
        brand,
        row(
            "재도약 상담",
            "50세 이상 64세 이하",
            (Some(50), Some(64)),
            "fit",
        ),
    )
    .await;
    let discharged = insert(&pool, &tag, brand, row(
        "제대군인 주택우선공급",
        "○ 국가보훈부에 등록된 10년 이상 장기복무 제대군인중 신청일 현재 「주택공급에 관한 규칙」에 따른 무주택세대구성원",
        (Some(18), None),
        "fit",
    ))
    .await;
    let disability = insert(
        &pool,
        &tag,
        brand,
        row(
            "보조기기 지원",
            "등록장애인",
            (None, None),
            "disability_only",
        ),
    )
    .await;
    let veteran = insert(
        &pool,
        &tag,
        brand,
        row("명예수당", "국가유공자", (None, None), "veteran_only"),
    )
    .await;
    let multicultural = insert(
        &pool,
        &tag,
        brand,
        row("다문화가족 정착 지원", "다문화가족", (None, None), "fit"),
    )
    .await;
    // Not for old people only, and it states no age: nobody is certainly out.
    let mixed = insert(&pool, &tag, brand, row(
        "상수도요금 감면",
        "○ 가구원 모두가 65세 이상인 세대\n\n○ 장애의 정도가 심한 장애인이 거주하는 세대\n\n○ 사회복지법인\n\n○ 18세 미만 3자녀 이상 세대\n\n○ 기초생활수급자",
        (None, None),
        "fit",
    ))
    .await;
    let child = insert(
        &pool,
        &tag,
        brand,
        row("아동수당", "8세 미만의 아동", (None, None), "child_only"),
    )
    .await;
    let everything = 9;

    let (user, token, _) = create_test_user(&base).await;
    let client = Client::new();
    let get = |url: String, token: Option<String>| {
        let client = client.clone();
        async move {
            let request = client.get(url);
            let request = match token {
                Some(token) => request.bearer_auth(token),
                None => request,
            };
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()
        }
    };
    let ids = |body: &Value| -> Vec<Uuid> {
        body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().parse().unwrap())
            .collect()
    };
    let answer = |column: &'static str, value: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query("UPDATE user_profiles SET military_status = NULL, has_disability_answer = NULL, veteran_family_answer = NULL, is_multicultural_family_answer = NULL, birth_year = $2 WHERE user_id = $1")
                .bind(user)
                .bind(chrono::Datelike::year(&Utc::now()) - 26)
                .execute(&pool)
                .await
                .unwrap();
            if !column.is_empty() {
                sqlx::query(&format!(
                    "UPDATE user_profiles SET {column} = {value} WHERE user_id = $1"
                ))
                .bind(user)
                .execute(&pool)
                .await
                .unwrap();
            }
        }
    };

    let brand_list = format!("{base}/api/v1/programs?brand_id={brand}&per_page=100");
    for (column, no, yes, reserved) in [
        ("military_status", "'none'", "'discharged'", discharged),
        ("has_disability_answer", "false", "true", disability),
        ("veteran_family_answer", "false", "true", veteran),
        (
            "is_multicultural_family_answer",
            "false",
            "true",
            multicultural,
        ),
    ] {
        for value in ["", no, yes] {
            answer(if value.is_empty() { "" } else { column }, value).await;
            // Its own server: the requests of one are limited per address.
            let base = start_test_server().await;
            let brand_list = brand_list.replace(&first, &base);
            let out = value == no;
            let shown = everything - usize::from(out);
            let case = format!("{column}={value}");
            // Every sort, and the pages of one put together.
            for sort in ["", "&sort=deadline", "&sort=benefit_desc"] {
                let list = get(format!("{brand_list}{sort}"), Some(token.clone())).await;
                let listed = ids(&list);
                assert_eq!(list["total"], shown, "{case}{sort}: {list}");
                assert_eq!(listed.contains(&reserved), !out, "{case}{sort}");
                let at = |id: Uuid| listed.iter().position(|row| *row == id).unwrap();
                // Its list names a household with a disabled person: met by
                // who says so, else one more row to check.
                assert_eq!(
                    at(mixed) < at(general),
                    case == "has_disability_answer=true",
                    "{case}{sort}"
                );
                // The met age band, the row for everybody, the open rows,
                // the failed one.
                assert!(at(mine) < at(general), "{case}{sort}");
                assert_eq!(at(older), shown - 1, "{case}{sort}");
                if value.is_empty() {
                    assert_eq!((at(mine), at(general)), (0, 1), "{case}{sort}");
                }
                let mut paged = Vec::new();
                for page in 1..=5 {
                    let part = get(
                        format!(
                            "{base}/api/v1/programs?brand_id={brand}&per_page=2&page={page}{sort}"
                        ),
                        Some(token.clone()),
                    )
                    .await;
                    assert_eq!(part["total"], shown, "{case}{sort} page {page}");
                    paged.extend(ids(&part));
                }
                assert_eq!(paged, listed, "{case}{sort}");
            }
            // A declared group leads the rows left to check.
            if value == yes && column != "military_status" {
                let listed = ids(&get(brand_list.clone(), Some(token.clone())).await);
                assert!(
                    listed.iter().position(|id| *id == reserved)
                        < listed.iter().position(|id| *id == general),
                    "{case}: {listed:?}"
                );
            }
            // The counts beside the lists.
            let chips = get(
                format!("{base}/api/v1/programs/corporate-categories?brand_id={brand}"),
                Some(token.clone()),
            )
            .await;
            assert_eq!(chips["total"], shown, "{case}: {chips}");
            let detail = get(format!("{base}/api/v1/brands/{brand}"), Some(token.clone())).await;
            assert_eq!(detail["benefit_count"], shown, "{case}: {detail}");
            let brands = get(
                format!("{base}/api/v1/brands?q={tag}&has_benefits=true"),
                Some(token.clone()),
            )
            .await;
            assert_eq!(
                brands["items"][0]["benefit_count"], shown,
                "{case}: {brands}"
            );
            // A search finds it, last.
            let found = ids(&get(
                format!("{base}/api/v1/programs?q={tag}&per_page=100"),
                Some(token.clone()),
            )
            .await);
            assert_eq!(found.len(), everything, "{case}");
            if out {
                assert_eq!(found.last(), Some(&reserved), "{case}");
            }
        }
    }

    // A child is an answer too: with one, the benefit for a child stands
    // before what is left to check.
    answer("children_count", "1").await;
    let base = start_test_server().await;
    let listed = ids(&get(brand_list.replace(&first, &base), Some(token.clone())).await);
    let at = |id: Uuid| listed.iter().position(|row| *row == id).unwrap();
    for open in [disability, veteran, multicultural, mixed] {
        assert!(at(child) < at(open), "{listed:?}");
    }
    answer("children_count", "NULL").await;

    // What the person saved stays, whatever they answer.
    let base = start_test_server().await;
    let brand_list = brand_list.replace(&first, &base);
    answer("military_status", "'none'").await;
    sqlx::query("INSERT INTO user_bookmarks(user_id,program_id) VALUES($1,$2)")
        .bind(user)
        .bind(discharged)
        .execute(&pool)
        .await
        .unwrap();
    let saved = get(format!("{base}/api/v1/my/saved"), Some(token.clone())).await;
    assert!(
        saved.to_string().contains(&discharged.to_string()),
        "{saved}"
    );
    get(
        format!("{base}/api/v1/programs/{discharged}"),
        Some(token.clone()),
    )
    .await;

    // A profile without a birth year has no list, but its answers count.
    sqlx::query("UPDATE user_profiles SET birth_year = NULL WHERE user_id = $1")
        .bind(user)
        .execute(&pool)
        .await
        .unwrap();
    let list = ids(&get(brand_list.clone(), Some(token.clone())).await);
    assert!(
        !list.contains(&discharged) && list.contains(&disability),
        "{list:?}"
    );

    // A guest answered nothing: every row but the one for children (as before
    // this gate), the reserved ones last.
    let guest = ids(&get(brand_list.clone(), None).await);
    assert_eq!(guest.len(), everything - 1);
    assert!(!guest.contains(&child));
    let first_reserved = guest
        .iter()
        .position(|id| [discharged, disability, veteran, multicultural, mixed].contains(id))
        .unwrap();
    assert_eq!(first_reserved, 3, "{guest:?}");

    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// 기초연금 (65 and over), a row for old people without an age, one for
/// children: the person's age and their answer about children decide.
#[tokio::test]
async fn rows_for_the_old_and_for_children_follow_the_persons_age() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("ages{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut rows = Vec::new();
    for (title, target, min, verdict) in [
        ("기초연금", "만 65세 이상", Some(65), "off_target"),
        (
            "저소득 노인 건강보험료 지원",
            "관내 노인",
            None,
            "off_target",
        ),
        ("아동수당", "8세 미만의 아동", None, "child_only"),
    ] {
        let row = Row {
            title,
            target,
            ages: (min, None),
            verdict,
        };
        rows.push(insert(&pool, &tag, brand, row).await);
    }
    let (pension, elder, child) = (rows[0], rows[1], rows[2]);
    let (user, token, _) = create_test_user(&base).await;
    for (age, children, want) in [
        (16, None, vec![]),
        (16, Some(0), vec![]),
        (22, None, vec![]),
        (22, Some(1), vec![child]),
        (45, None, vec![child]),
        (45, Some(0), vec![]),
        (62, Some(0), vec![elder]),
        (70, Some(0), vec![pension, elder]),
    ] {
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = NULL, children_count = $3 WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - age)
        .bind(children)
        .execute(&pool)
        .await
        .unwrap();
        let body: Value = Client::new()
            .get(format!("{base}/api/v1/programs?brand_id={brand}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let listed: Vec<Uuid> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().parse().unwrap())
            .collect();
        assert_eq!(listed, want, "age {age}, children {children:?}: {body}");
        assert_eq!(body["total"], want.len());
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// 4d3c2048: 65 is one way in and an illness of old age below it another. The
/// list shows the row to everybody, to who is 65 among the rows that fit
/// their age, to others after the rows that leave nothing to ask.
#[tokio::test]
async fn an_age_beside_another_way_in_hides_the_row_from_nobody() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("ways{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let care = Row {
        title: "노인장기요양보험(장기요양인정)",
        target:
            "만 65세 이상 노인 또는 만 65세 미만자 중 치매ㆍ뇌혈관성 질환 등 노인성 질병이 있는 자",
        ages: (None, None),
        verdict: "off_target",
    };
    let care = insert(&pool, &tag, brand, care).await;
    sqlx::query("UPDATE programs SET normalized_payload = $2 WHERE id = $1")
        .bind(care)
        .bind(
            json!({"eligibility_text": {"age": {"coded": null, "other_routes": true,
            "stated": [{"min": 65, "max": null}], "quote": "만 65세 이상 노인"}}}),
        )
        .execute(&pool)
        .await
        .unwrap();
    let fares = Row {
        title: "교통비 지원",
        target: "",
        ages: (Some(19), None),
        verdict: "fit",
    };
    let fares = insert(&pool, &tag, brand, fares).await;
    let (user, token, _) = create_test_user(&base).await;
    for (age, want) in [
        (30, vec![fares, care]),
        (45, vec![fares, care]),
        (62, vec![fares, care]),
        (75, vec![care, fares]),
    ] {
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = NULL WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - age)
        .execute(&pool)
        .await
        .unwrap();
        let get = |path: String| {
            let request = Client::new()
                .get(format!("{base}/api/v1/{path}"))
                .bearer_auth(&token);
            async move { request.send().await.unwrap().json::<Value>().await.unwrap() }
        };
        let body = get(format!("programs?brand_id={brand}&sort=deadline")).await;
        let listed: Vec<Uuid> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().parse().unwrap())
            .collect();
        assert_eq!(listed, want, "age {age}: {body}");
        let status = get(format!("recommendations/status?ids={care}")).await;
        assert_eq!(
            status["items"][0]["condition_status"]["status"], "partial",
            "age {age}: {status}"
        );
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// 6fef8ae2: 만 19~39세 beside newlyweds of any age. Whoever misses the age and
/// is no newlywed finds it after what is only open; the first of its place by
/// its deadline, it stands there by nothing else.
#[tokio::test]
async fn a_row_of_several_ways_stands_low_for_who_misses_its_ages() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("ways{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut rows = Vec::new();
    for (title, target) in [
        (
            "신혼부부 및 청년 전세자금 대출이자 지원",
            "신혼부부 및 청년으로 아래 조건에 부합하는 자\n - 청년\n  · 만19세 이상 만39세 이하\n - 신혼부부\n  · 혼인신고일 기준 7년 이내\n - 국가유공자",
        ),
        ("장애인 이용료 할인", "등록장애인"),
    ] {
        let row = Row {
            title,
            target,
            ages: (None, None),
            verdict: "fit",
        };
        rows.push(insert(&pool, &tag, brand, row).await);
    }
    let (rent, disabled) = (rows[0], rows[1]);
    let (user, token, _) = create_test_user(&base).await;
    let told: &[&str] = &["newlywed", "veteran"];
    for (ways, age, marital, newlywed, veteran, first) in [
        (told, 30, Some("unmarried"), None, Some(false), true),
        (told, 45, Some("married"), Some(true), Some(false), true),
        (told, 45, Some("married"), None, Some(false), true),
        (told, 45, Some("married"), Some(false), Some(false), false),
        (told, 66, Some("unmarried"), None, Some(false), false),
        // Not answered: either way may be theirs.
        (told, 66, None, None, Some(false), true),
        (told, 66, Some("unmarried"), None, None, true),
        (told, 66, Some("unmarried"), None, Some(true), true),
        // The text lets in somebody who could not be told.
        (&[], 66, Some("unmarried"), None, Some(false), true),
    ] {
        sqlx::query(
            "UPDATE programs SET application_end_at = now() + interval '9 days', deadline_at = now() + interval '9 days', normalized_payload = $2 WHERE id = $1",
        )
        .bind(rent)
        .bind(json!({"eligibility_text": {"age": {"coded": null, "other_routes": true, "ways": ways,
            "stated": [{"min": 19, "max": 39}], "quote": "만19세 이상 만39세 이하"}}}))
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = NULL, marital_status = $3, newlywed = $4, veteran_family = COALESCE($5, false), veteran_family_answer = $5 WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - age)
        .bind(marital)
        .bind(newlywed)
        .bind(veteran)
        .execute(&pool)
        .await
        .unwrap();
        let body: Value = Client::new()
            .get(format!(
                "{base}/api/v1/programs?brand_id={brand}&sort=deadline"
            ))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let at = |id: Uuid| {
            let items = body["items"].as_array().unwrap();
            items
                .iter()
                .position(|item| item["id"] == *id.to_string())
                .unwrap_or_else(|| panic!("{age} {marital:?} hides {id}: {body}"))
        };
        assert_eq!(
            at(rent) < at(disabled),
            first,
            "{ways:?} {age} {marital:?} {newlywed:?} {veteran:?}"
        );
        // Home puts what is only let in by another way after everything else.
        let home: Value = Client::new()
            .get(format!(
                "{base}/api/v1/recommendations?scope=all&limit=500&brand_id={brand}"
            ))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let checks = home["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["program_id"] == *rent.to_string())
            .map(|item| item["remaining_checks"].to_string())
            .unwrap_or_else(|| panic!("{age} {marital:?}: {home}"));
        assert_eq!(checks.contains("code_exception"), !first, "{checks}");
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// What the text names and the member answered decides the place, coded or
/// not: 국가장학금 for a student, 신혼부부 and 한부모 rows by the family answers,
/// a row for recipients by the income, 아동수당 for a parent. Before or after
/// a row that every adult meets; none of them leaves the list.
#[tokio::test]
async fn a_group_the_text_names_is_placed_by_the_members_answer() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("named{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut rows = Vec::new();
    for (title, target, ages, verdict) in [
        ("교통비 지원", "", (Some(19), None), "fit"),
        (
            "국가장학금(Ⅰ, Ⅱ유형)",
            "국내 대학의 학자금 지원 9구간 이하 대학생 중 최소한의 성적 기준을 충족하는 경우에 지원합니다.",
            (None, None),
            "fit",
        ),
        (
            "신혼부부 주택(매입,전세)자금 대출이자 지원",
            "최근 7년 이내에 혼인신고를 한 무주택 또는 1주택 신혼부부",
            (Some(18), Some(44)),
            "fit",
        ),
        (
            "한부모가족 임대주택 특별공급",
            "한부모가족지원법상 지원 대상 한부모가족",
            (Some(18), None),
            "fit",
        ),
        (
            "학점은행제 학습자등록 수수료 면제",
            "기초생활수급자",
            (Some(19), Some(40)),
            "fit",
        ),
        ("아동수당", "만 8세 미만 모든 아동", (None, None), "child_only"),
        (
            "한부모가족 아동양육비 지원",
            "○ 아동 양육비 : 지원 대상자로 결정된 저소득 한부모 가구의 18세 미만의 아동",
            (Some(18), None),
            "fit",
        ),
        (
            "어르신 목욕 및 이·미용비 지원사업",
            "○ 문경시 관내 거주 70세 이상 노인(노인의료복지시설 입소자 제외)",
            (Some(70), None),
            "fit",
        ),
        (
            "한부모가족복지시설 퇴소자 자립정착금 지원",
            "",
            (None, None),
            "fit",
        ),
        (
            "고졸 후학습자 장학사업(희망사다리Ⅱ유형)",
            "(재직요건) 산업체 재직기간이 2년 이상이며, 현재 재단이 인정하는 기업체에 재직 중인 자",
            (None, None),
            "fit",
        ),
    ] {
        let row = Row {
            title,
            target,
            ages,
            verdict,
        };
        rows.push(insert(&pool, &tag, brand, row).await);
    }
    let [fares, award, newlywed, single, recipients, child, support, elderly, home, both] =
        rows[..]
    else {
        unreachable!()
    };
    sqlx::query("UPDATE programs SET normalized_payload = '{\"income_median_bands\": [\"0-50\"]}' WHERE id = ANY($1)")
        .bind(vec![recipients, elderly])
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO program_reach(program_id,percentile) VALUES($1,100) ON CONFLICT (program_id) DO UPDATE SET percentile = 100")
        .bind(child)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO program_benefit_signals(program_id,kind,rules_version,input_hash) VALUES($1,'direct','test',repeat('a',64)) ON CONFLICT (program_id) DO UPDATE SET kind = 'direct'")
        .bind(child)
        .execute(&pool)
        .await
        .unwrap();
    let code = json!({"all": [{"op": "in", "field": "target_group", "origin": "source_codes",
        "value": ["single_parent_or_grandparent"], "weight": 20, "severity": "label"}]});
    sqlx::query("INSERT INTO eligibility_rules(program_id,rule_json,hard_filter_json,created_by) VALUES($1,$2,$2,'ingestion:source_codes')")
        .bind(support)
        .bind(code)
        .execute(&pool)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&base).await;
    // (enrollment, married, newlywed, children, income), the row, before 교통비?
    type Answers = (
        Option<&'static str>,
        Option<&'static str>,
        Option<bool>,
        Option<i32>,
        Option<&'static str>,
    );
    let cases: [(Answers, Uuid, bool); 14] = [
        ((Some("enrolled"), None, None, None, None), award, true),
        ((None, None, None, None, None), award, false),
        (
            (None, Some("married"), Some(true), None, None),
            newlywed,
            true,
        ),
        (
            (None, Some("married"), Some(false), Some(3), None),
            newlywed,
            false,
        ),
        ((None, None, None, None, None), newlywed, false),
        ((None, Some("unmarried"), None, Some(1), None), single, true),
        (
            (None, Some("married"), Some(false), Some(2), None),
            single,
            false,
        ),
        ((None, None, None, None, Some("le50")), recipients, true),
        ((None, None, None, None, Some("le100")), recipients, false),
        ((None, None, None, None, None), recipients, false),
        (
            (None, Some("married"), Some(false), Some(2), None),
            child,
            true,
        ),
        (
            (None, Some("unmarried"), None, Some(1), None),
            support,
            true,
        ),
        ((None, Some("married"), None, Some(1), None), support, false),
        ((None, None, None, Some(1), None), support, false),
    ];
    // The same at another age, or with a job.
    let nobody = (None, None, None, None, None);
    let parent = (None, Some("unmarried"), None, Some(1), None);
    let student = (Some("enrolled"), None, None, None, None);
    let more: [(i32, Option<&str>, Answers, Uuid, bool); 6] = [
        (65, None, parent, child, false),
        (72, None, nobody, elderly, true),
        (33, None, parent, home, false),
        (33, Some("employed"), nobody, both, false),
        (33, None, student, both, false),
        (33, Some("employed"), student, both, false),
    ];
    let cases = cases
        .into_iter()
        .map(|(answers, row, before)| (30, None, answers, row, before))
        .chain(more);
    for (age, work, answers, row, before) in cases {
        let (enrollment, marital, wed, children, income) = answers;
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = NULL, enrollment_status = $3, \
                 marital_status = $4, newlywed = $5, children_count = $6, income_median_band = $7, \
                 employment_status = $8 \
             WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - age)
        .bind(enrollment)
        .bind(marital)
        .bind(wed)
        .bind(children)
        .bind(income)
        .bind(work)
        .execute(&pool)
        .await
        .unwrap();
        let body: Value = Client::new()
            .get(format!(
                "{base}/api/v1/programs?brand_id={brand}&sort=deadline"
            ))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let at = |id: Uuid| {
            let id = id.to_string();
            let items = body["items"].as_array().unwrap();
            items.iter().position(|item| item["id"] == *id)
        };
        let (at_row, at_fares) = (at(row), at(fares));
        assert!(at_row.is_some(), "{answers:?} hides {row}: {body}");
        assert_eq!(
            at_row < at_fares,
            before,
            "{age} {work:?} {answers:?}: {body}"
        );
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// A nationwide programme whose own source names everybody (K-패스,
/// 내일배움카드) stands among the first rows of a member who meets it, though
/// it never closes; one whose source says no more than "해당사항없음"
/// (건설노동자 단체보험), or leaves the member's own circumstance out, keeps
/// its place after the dated rows. The other rows keep their order.
#[tokio::test]
async fn a_programme_for_nearly_everybody_is_mixed_in_near_the_top() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("most{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let everybody = json!({"JA0322": "Y", "JA0410": "Y", "JA0326": "Y", "JA0327": "Y",
                           "JA0319": "Y", "JA0320": "Y"});
    let no_students = json!({"JA0322": "Y", "JA0410": "Y", "JA0326": "Y", "JA0327": "Y"});
    let nothing_said = json!({"JA0322": "Y", "JA0410": "Y"});
    let mut rows = Vec::new();
    for (title, flags, max_age, closes_in) in [
        ("교통비 환급", Some(&everybody), None, None),
        ("직업훈련 카드", Some(&no_students), Some(75), None),
        ("단체보험 가입 지원", Some(&nothing_said), Some(64), None),
        ("노후 상담", Some(&everybody), None, None),
        ("생활비 대출", Some(&everybody), None, None),
        ("근로 장려금", Some(&everybody), None, None),
        ("청년 월세 지원", None, Some(39), Some(3)),
        ("청년 면접 수당", None, Some(39), Some(4)),
        ("청년 이사비 지원", None, Some(39), Some(5)),
        ("청년 응시료 지원", None, Some(39), Some(6)),
    ] {
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,summary,program_status,is_active, \
                 regions,min_age,max_age,deadline_at,raw_payload) \
             VALUES('policy','gov_benefits',$1,$2,$2,'active',true,'{}',19,$3,now() + $4 * interval '1 day', \
                 jsonb_build_object('사용자구분','개인','supportConditions',$5::jsonb,'지원대상',$6::text)) RETURNING id",
        )
        .bind(format!("{tag}-{title}"))
        .bind(format!("{title} {tag}"))
        .bind(max_age)
        .bind(closes_in)
        .bind(flags)
        .bind(match title {
            "근로 장려금" => "근로소득, 사업소득 또는 종교인소득이 있는 가구",
            _ => "",
        })
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO program_reach(program_id,percentile) VALUES($1,$2) ON CONFLICT (program_id) DO UPDATE SET percentile = $2")
            .bind(id)
            .bind(if title == "직업훈련 카드" { 90_i16 } else { 100 })
            .execute(&pool)
            .await
            .unwrap();
        // The training card is a service with an allowance, the advice has none.
        let (kind, monthly) = match title {
            "노후 상담" => ("service", None),
            "생활비 대출" => ("loan", Some(100_000)),
            "직업훈련 카드" => ("service", Some(50_000)),
            "근로 장려금" => ("direct", Some(137_500)),
            _ => ("direct", None),
        };
        sqlx::query("INSERT INTO program_benefit_signals(program_id,kind,monthly_amount,amount_quote,rules_version,input_hash) VALUES($1,$2,$3,CASE WHEN $3 IS NULL THEN NULL ELSE '월' END,'test',repeat('a',64)) ON CONFLICT (program_id) DO UPDATE SET kind = $2, monthly_amount = $3")
            .bind(id)
            .bind(kind)
            .bind(monthly)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO program_brands(program_id,brand_id,relationship_type,is_primary) VALUES($1,$2,'redeemable_at',true)")
            .bind(id)
            .bind(brand)
            .execute(&pool)
            .await
            .unwrap();
        rows.push(id);
    }
    let [fares, training, insurance, advice, loan, credit, rent, interview, moving, test_fee] =
        rows[..]
    else {
        unreachable!()
    };
    let (user, token, _) = create_test_user(&base).await;
    for (enrollment, employment, sort, want) in [
        (
            "graduated",
            "unemployed",
            "deadline",
            vec![rent, fares, interview, training, moving, test_fee],
        ),
        // Who earns may have the credit that asks for earnings.
        (
            "graduated",
            "employed",
            "deadline",
            vec![rent, credit, interview, fares, moving, training, test_fee],
        ),
        (
            "enrolled",
            "unemployed",
            "deadline",
            vec![rent, fares, interview, moving, test_fee],
        ),
        // Nothing is mixed into "마감 임박".
        (
            "graduated",
            "employed",
            "deadline&closing_within=7",
            vec![rent, interview, moving, test_fee],
        ),
    ] {
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = NULL, enrollment_status = $3, employment_status = $4 WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - 27)
        .bind(enrollment)
        .bind(employment)
        .execute(&pool)
        .await
        .unwrap();
        let body: Value = Client::new()
            .get(format!(
                "{base}/api/v1/programs?brand_id={brand}&sort={sort}"
            ))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let listed: Vec<Uuid> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().parse().unwrap())
            .collect();
        assert_eq!(
            listed[..want.len()],
            want,
            "{enrollment}, {employment}, {sort}: {body}"
        );
        // Advice, a loan and what everybody is not said to get keep their
        // ordinary place, and are listed.
        let mixed = !sort.contains("closing_within");
        for (name, row) in [("advice", advice), ("loan", loan), ("insurance", insurance)] {
            assert_eq!(listed[want.len()..].contains(&row), mixed, "{name}, {sort}");
        }
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// The source's word that a business or an institution applies puts a row
/// among the certain failures only with a text that names nobody the member
/// could be: 1fd812f3, a3a0b5b5, 0c438fa1, 3b07e832.
#[tokio::test]
async fn a_row_of_businesses_that_takes_founders_is_no_certain_failure() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("firm{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut rows = Vec::new();
    // The last one fails by its age, a certain failure to compare with. Dates
    // put every other row after it unless its place does not.
    for (title, target, max_age, closes_in) in [
        ("예비창업패키지", "예비창업자", None, 30),
        (
            "기업 지원센터",
            "○ 1인 또는 5인 미만의 공동사업자",
            None,
            31,
        ),
        (
            "스포츠 액셀러레이팅",
            "창업 7년 미만 기업\n* 예비창업자 지원 불가",
            None,
            32,
        ),
        ("아동센터 냉난방비", "목포시 지역아동센터", None, 33),
        ("입학 축하금", "신입생", Some(20), 2),
    ] {
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,regions,max_age,deadline_at,raw_payload) \
             VALUES('policy','gov_benefits',$1,$2,'active',true,'{}',$3,now() + $4 * interval '1 day', \
                 jsonb_build_object('사용자구분',$5::text,'지원대상',$6::text)) RETURNING id",
        )
        .bind(format!("{tag}-{title}"))
        .bind(format!("{title} {tag}"))
        .bind(max_age)
        .bind(closes_in)
        .bind(if max_age.is_some() { "개인" } else { "법인/시설/단체" })
        .bind(target)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO program_brands(program_id,brand_id,relationship_type,is_primary) VALUES($1,$2,'redeemable_at',true)")
            .bind(id)
            .bind(brand)
            .execute(&pool)
            .await
            .unwrap();
        rows.push(id);
    }
    let [founders, sole, firms, centre, failing] = rows[..] else {
        unreachable!()
    };
    let (user, token, _) = create_test_user(&base).await;
    let mut seen = Vec::new();
    for employment in [Some("unemployed"), None, Some("self_employed")] {
        sqlx::query("UPDATE user_profiles SET birth_year = $2, birth_date = NULL, employment_status = $3 WHERE user_id = $1")
            .bind(user)
            .bind(chrono::Datelike::year(&Utc::now()) - 27)
            .bind(employment)
            .execute(&pool)
            .await
            .unwrap();
        let body: Value = Client::new()
            .get(format!(
                "{base}/api/v1/programs?brand_id={brand}&sort=deadline"
            ))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let listed: Vec<Uuid> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().parse().unwrap())
            .collect();
        seen.push((employment, listed));
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
    for ((employment, listed), want) in seen.into_iter().zip([
        vec![founders, failing, sole, firms, centre],
        vec![founders, sole, firms, failing, centre],
        vec![founders, sole, firms, failing, centre],
    ]) {
        assert_eq!(listed, want, "{employment:?}");
    }
}

/// Rows for the young or the old alone, where only the age closes the way:
/// last in the list of whoever it leaves out, for they may look for a
/// relative. An answer hides ("not disabled").
#[tokio::test]
async fn an_age_alone_puts_a_row_last_and_an_answer_hides_it() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("ages{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut rows = Vec::new();
    for (title, source, payload, closes_in) in [
        (
            "청년 월세 지원",
            "local_welfare",
            serde_json::json!({"lifeNmArray": "청년"}),
            1,
        ),
        (
            "노인 식사배달",
            "gov_benefits",
            serde_json::json!({"사용자구분": "개인", "지원대상": "○ 결식이 우려되는 저소득 노인"}),
            2,
        ),
        (
            "장애인 냉난방비",
            "gov_benefits",
            serde_json::json!({"사용자구분": "개인", "지원대상": "○ 등록장애인 중 기초생활수급자"}),
            3,
        ),
        (
            "마음 상담",
            "gov_benefits",
            serde_json::json!({"사용자구분": "개인", "지원대상": "○ 국민 누구나"}),
            30,
        ),
    ] {
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active,regions,deadline_at,raw_payload) \
             VALUES('policy',$1,$2,$3,'active',true,'{}',now() + $4 * interval '1 day',$5) RETURNING id",
        )
        .bind(source)
        .bind(format!("{tag}-{title}"))
        .bind(format!("{title} {tag}"))
        .bind(closes_in)
        .bind(payload)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO program_brands(program_id,brand_id,relationship_type,is_primary) VALUES($1,$2,'redeemable_at',true)")
            .bind(id)
            .bind(brand)
            .execute(&pool)
            .await
            .unwrap();
        rows.push(id);
    }
    let [young, old, _disabled, everybody] = rows[..] else {
        unreachable!()
    };
    let (user, token, _) = create_test_user(&base).await;
    let mut seen = Vec::new();
    for age in [27, 70] {
        sqlx::query("UPDATE user_profiles SET birth_year = $2, birth_date = NULL, has_disability_answer = false WHERE user_id = $1")
            .bind(user)
            .bind(chrono::Datelike::year(&Utc::now()) - age)
            .execute(&pool)
            .await
            .unwrap();
        let body: Value = Client::new()
            .get(format!(
                "{base}/api/v1/programs?brand_id={brand}&sort=deadline"
            ))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let listed: Vec<Uuid> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().parse().unwrap())
            .collect();
        seen.push((age, listed));
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(seen[0].1.last(), Some(&old), "{seen:?}");
    assert_eq!(seen[1].1.last(), Some(&young), "{seen:?}");
    assert!(
        seen.iter()
            .all(|(_, listed)| listed.len() == 3 && listed.contains(&everybody)),
        "{seen:?}"
    );
}

/// f09941c8, 29666d3a, a35a0e9b and 957992c2: "no children", "not a student"
/// or an age over fifty leaves a row out of the recommendations only when its
/// text names nobody else; it is to check there, never met.
#[tokio::test]
async fn an_answer_leaves_out_no_row_whose_text_names_another_applicant() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("other{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    // The title, the text, the source, the payload, the verdict, listed?
    let youth = json!({"lifeNmArray": "청년"});
    let students = json!({"audience_scope": "higher_education"});
    let mut rows = Vec::new();
    for (title, text, source, payload, verdict, listed) in [
        (
            "기초진료비 지원",
            "○ 울진군의료원을 방문하는  6세 미만 아동 및 장애인 등록된 자",
            "gov_benefits",
            None,
            "child_only",
            true,
        ),
        (
            "가정위탁아동양육보조금 지원",
            "○ 보호대상아동(요보호아동)을 보호. 양육하기를 희망하는 가정에 위탁.양육함으로써",
            "gov_benefits",
            None,
            "child_only",
            true,
        ),
        (
            "아동수당",
            "만 8세 미만 모든 아동",
            "gov_benefits",
            None,
            "child_only",
            false,
        ),
        (
            "JetBrains 학생·교사용 무료 라이선스",
            "인증된 학생과 교사는 개인·비상업 용도로 이용할 수 있습니다.",
            "manual",
            Some(&students),
            "fit",
            true,
        ),
        (
            "대학생 무료 라이선스",
            "인증된 대학생은 무료로 이용할 수 있습니다.",
            "manual",
            Some(&students),
            "fit",
            false,
        ),
        (
            "제천시 청년창업 특례보증 지원사업",
            "소기업, 소상공인의 재정적 부담 경감을 통한 유능한 지역인재 확보",
            "local_welfare",
            Some(&youth),
            "fit",
            true,
        ),
        (
            "청년 월세 지원사업",
            "청년의 주거비 부담 완화",
            "local_welfare",
            Some(&youth),
            "fit",
            false,
        ),
    ] {
        let row = Row {
            title,
            target: text,
            ages: (None, None),
            verdict,
        };
        let id = insert(&pool, &tag, brand, row).await;
        if let Some(payload) = payload {
            sqlx::query(
                "UPDATE programs SET source_type = $2, summary = $3, raw_payload = $4, \
                     normalized_payload = $4 WHERE id = $1",
            )
            .bind(id)
            .bind(source)
            .bind(text)
            .bind(payload)
            .execute(&pool)
            .await
            .unwrap();
        }
        rows.push((id, title, listed));
    }
    let (user, token, _) = create_test_user(&base).await;
    sqlx::query(
        "UPDATE user_profiles SET birth_year = $2, birth_date = NULL, children_count = 0, \
             has_disability_answer = true, enrollment_status = 'not_student' WHERE user_id = $1",
    )
    .bind(user)
    .bind(chrono::Datelike::year(&Utc::now()) - 57)
    .execute(&pool)
    .await
    .unwrap();
    let body: Value = Client::new()
        .get(format!(
            "{base}/api/v1/recommendations?scope=all&limit=500&brand_id={brand}"
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let items = body["items"].as_array().unwrap();
    for (id, title, listed) in rows {
        let item = items
            .iter()
            .find(|item| item["program_id"] == *id.to_string());
        assert_eq!(item.is_some(), listed, "{title}: {body}");
        if let Some(item) = item {
            assert_eq!(item["eligibility_status"], "unknown", "{title}: {item}");
        }
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// A nationwide row of a public source, open without a date.
struct Aid<'a> {
    source: &'a str,
    title: &'a str,
    raw: Value,
    min_age: Option<i32>,
    reach: i16,
    verdict: &'a str,
    recipients: bool,
    kind: &'a str,
}

async fn insert_aid(pool: &sqlx::PgPool, tag: &str, brand: Uuid, aid: Aid<'_>) -> Uuid {
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO programs(program_type,source_type,source_id,title,summary,program_status,is_active, \
             regions,min_age,raw_payload,normalized_payload) \
         VALUES('policy',$1,$2,$3,$3,'active',true,'{}',$4,$5,$6) RETURNING id",
    )
    .bind(aid.source)
    .bind(format!("{tag}-{}", aid.title))
    .bind(format!("{} {tag}", aid.title))
    .bind(aid.min_age)
    .bind(aid.raw)
    .bind(aid.recipients.then(|| json!({"income_median_bands": ["0-50"]})))
    .fetch_one(pool)
    .await
    .unwrap();
    for sql in [
        "INSERT INTO program_reach(program_id,percentile) VALUES($1,$2::text::smallint) ON CONFLICT (program_id) DO UPDATE SET percentile = $2::text::smallint",
        "INSERT INTO program_youth_fit(program_id,verdict,target,rule,classifier_version,input_hash,reviewed_verdict,reviewed_target,reviewed_by,reviewed_at) VALUES($1,$2,CASE WHEN $2 = 'child_only' THEN 'child' END,'S2','youth_fit_v1',repeat('a',64),$2,CASE WHEN $2 = 'child_only' THEN 'child' END,'test',now()) ON CONFLICT (program_id) DO NOTHING",
        "INSERT INTO program_benefit_signals(program_id,kind,rules_version,input_hash) VALUES($1,$2,'test',repeat('a',64)) ON CONFLICT (program_id) DO UPDATE SET kind = $2",
        "INSERT INTO program_brands(program_id,brand_id,relationship_type,is_primary) VALUES($1,$2::uuid,'redeemable_at',true)",
    ] {
        let value = match sql {
            _ if sql.contains("program_reach") => aid.reach.to_string(),
            _ if sql.contains("youth_fit") => aid.verdict.to_owned(),
            _ if sql.contains("signals") => aid.kind.to_owned(),
            _ => brand.to_string(),
        };
        sqlx::query(sql).bind(id).bind(value).execute(pool).await.unwrap();
    }
    id
}

/// Whoever answers little still finds what most people use: a nationwide row
/// that states no age and names nobody in particular (긴급복지) stands with the
/// rows for every adult. One for a group (a voucher for recipients who are old
/// or have a small child, a row for small children, one tagged 저소득) stands
/// there only for whoever said they are one of it. A row the title and the tag
/// give to the young is theirs like one that codes the age.
#[tokio::test]
async fn a_widely_used_row_stands_with_the_rows_for_every_adult() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("wide{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let person = |target: &str| json!({"지원대상": target, "사용자구분": "개인"});
    let staged = |stages: &str| json!({"lifeNmArray": stages, "lifeArray": stages});
    let low = |stages: &str| json!({"lifeNmArray": stages, "lifeArray": stages, "trgterIndvdlNmArray": "저소득", "trgterIndvdlArray": "저소득"});
    let mut rows = Vec::new();
    for (source, title, raw, min_age, reach, verdict, recipients) in [
        ("gov_benefits", "소비자 피해구제", person(""), Some(19), 60, "fit", false),
        ("national_welfare", "긴급복지 생계지원", staged(""), None, 100, "fit", false),
        ("national_welfare", "물품 대여", staged(""), None, 50, "fit", false),
        (
            "gov_benefits",
            "에너지바우처",
            person("○ (소득기준) 생계급여 수급자\r\n○ (세대원 특성기준)\r\n - 노인 (65세 이상)\r\n - 영유아 (7세 이하)\r\n - 중증질환자"),
            None,
            100,
            "fit",
            true,
        ),
        ("national_welfare", "첫만남이용권", staged("영유아,임신 · 출산"), None, 100, "fit", false),
        ("gov_benefits", "아동수당", json!({"지원대상": "8세 미만의 아동", "사용자구분": "개인", "서비스분야": "보호·돌봄"}), None, 100, "child_only", false),
        ("national_welfare", "청년 월세 지원", staged("청년"), None, 50, "fit", false),
        ("national_welfare", "아이돌봄서비스", staged("영유아,아동,청소년"), None, 100, "fit", false),
        ("national_welfare", "유아학비 지원", staged("영유아"), None, 100, "fit", false),
        ("national_welfare", "자활성공지원금", low("청년,중장년,노년"), None, 100, "fit", false),
        ("national_welfare", "청소년특별지원", staged("아동,청소년,청년"), None, 100, "fit", false),
        ("gov_benefits", "난청검사", json!({"지원대상": "", "사용자구분": "개인", "supportConditions": {"JA0110": 0, "JA0111": 12}}), None, 100, "fit", false),
    ] {
        let aid = Aid {
            source,
            title,
            raw,
            min_age,
            reach,
            verdict,
            recipients,
            kind: if title == "아이돌봄서비스" { "service" } else { "direct" },
        };
        rows.push(insert_aid(&pool, &tag, brand, aid).await);
    }
    let [adults, crisis, little, voucher, birth, child, rent, care, nursery, low, youth, hearing] =
        rows[..]
    else {
        unreachable!()
    };
    // Its copy in the other source is for the smallest alone.
    sqlx::query("INSERT INTO programs (title,source_type,program_type,program_status,is_active,retirement_reason,raw_payload,normalized_payload) VALUES ($1,'national_welfare','policy','active',false,'duplicate',$2,jsonb_build_object('duplicate_of',$3::text))")
        .bind(format!("난청검사 {tag}"))
        .bind(staged("영유아"))
        .bind(hearing)
        .execute(&pool)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&base).await;
    // age, children, income, the row, before the row for every adult?
    let single = Some("unmarried");
    for (age, children, marital, income, row, before) in [
        (30, None, None, None, crisis, true),
        (72, None, None, None, crisis, true),
        (30, None, None, None, little, false),
        (72, None, None, None, voucher, true),
        (72, None, None, Some("unknown"), voucher, true),
        (72, None, None, Some("le50"), voucher, true),
        (72, None, None, Some("le100"), voucher, false),
        (30, None, None, None, voucher, false),
        (30, Some(1), None, None, voucher, true),
        (30, Some(1), None, Some("le100"), voucher, false),
        (58, Some(1), None, None, voucher, false),
        (30, None, None, None, birth, false),
        (38, Some(2), None, None, birth, true),
        (72, None, None, None, birth, false),
        (24, None, None, None, child, false),
        (38, None, None, None, child, false),
        (38, Some(0), None, None, child, false),
        (38, Some(1), None, None, child, true),
        (24, None, None, None, rent, true),
        (37, None, None, None, rent, false),
        (72, None, None, None, rent, false),
        // For a child: only for whoever said they have one, at an age at which
        // it likely is as young as the row asks.
        (38, None, None, None, care, false),
        (38, Some(1), None, None, care, true),
        (38, None, None, Some("le100"), care, false),
        (49, Some(1), None, None, birth, false),
        (38, Some(1), None, None, hearing, true),
        (49, Some(1), None, None, hearing, false),
        (46, Some(1), None, None, hearing, true),
        (47, Some(1), None, None, hearing, false),
        (46, Some(1), None, None, birth, true),
        (47, Some(1), None, None, birth, false),
        (38, Some(1), None, Some("le100"), care, true),
        (38, Some(1), None, None, birth, true),
        // Whoever is unmarried and named no child has likely none.
        (35, None, single, None, birth, false),
        (33, Some(0), single, None, birth, false),
        (35, None, single, None, child, false),
        // Beside the welfare rows only for whoever has a child.
        (38, None, None, None, nursery, false),
        (38, Some(1), None, None, nursery, true),
        // Marked for low incomes: only for whoever stated one.
        (45, None, None, None, low, false),
        (45, None, None, Some("le50"), low, true),
        (45, None, None, Some("gt180"), low, false),
        (45, None, None, Some("gt180"), crisis, true),
        // An income without anybody the voucher names.
        (45, None, None, Some("le50"), voucher, false),
        // 청년 beside 청소년 alone are the youngest of them.
        (22, None, None, None, youth, true),
        (30, None, None, None, youth, false),
        (45, Some(0), None, None, youth, false),
    ] {
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = CASE WHEN $6 THEN make_date($2, 1, 1) END, children_count = $3, income_median_band = $4, marital_status = $5 WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - age)
        .bind(children)
        .bind(income)
        .bind(marital)
        // Right at the edge the year alone leaves two ages open.
        .bind(matches!(age, 46 | 47))
        .execute(&pool)
        .await
        .unwrap();
        let body: Value = Client::new()
            .get(format!(
                "{base}/api/v1/programs?brand_id={brand}&sort=deadline"
            ))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let at = |id: Uuid| {
            let id = id.to_string();
            let items = body["items"].as_array().unwrap();
            items.iter().position(|item| item["id"] == *id)
        };
        // A row for children is left out for whoever has none.
        let is_before = at(row).is_some_and(|row| row < at(adults).unwrap());
        let title = rows.iter().position(|id| *id == row).unwrap();
        assert_eq!(
            is_before, before,
            "{age}, {children:?}, {marital:?}, {income:?}, row {title}: {body}"
        );
        // The income they stated is the one it is for: before what is for all.
        if (age, row) == (72, voucher) && income == Some("le50") {
            assert_eq!(at(row), Some(0), "{body}");
        }
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// No answer that speaks against a row leaves it lifted for the age, the tag
/// or the child it is for, in the lists or on the first screen; one not given
/// leaves it where its text puts it. Only the text puts a row behind for it.
#[tokio::test]
async fn an_answer_against_a_row_comes_before_what_lifts_it() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("against{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let staged = |stages: &str| json!({"lifeNmArray": stages, "lifeArray": stages});
    let mut rows = Vec::new();
    for (source, title, raw, min_age, reach) in [
        (
            "gov_benefits",
            "소비자 피해구제",
            json!({"지원대상": "", "사용자구분": "개인"}),
            Some(19),
            60,
        ),
        (
            "gov_benefits",
            "청년 문화 강좌",
            json!({"지원대상": "", "사용자구분": "개인"}),
            None,
            60,
        ),
        (
            "national_welfare",
            "청년 노동자 지원사업",
            staged("청년"),
            None,
            50,
        ),
        (
            "gov_benefits",
            "육아휴직급여",
            json!({"지원대상": "", "사용자구분": "개인"}),
            Some(19),
            100,
        ),
        (
            "national_welfare",
            "한부모가족 양육비 지원",
            staged("영유아,아동"),
            None,
            100,
        ),
        // f872b168: coded for people in work alone, and for those who lost it.
        (
            "gov_benefits",
            "심리안정지원",
            json!({"지원대상": "실직자 또는 산업재해 트라우마를 겪은 자", "사용자구분": "개인"}),
            Some(19),
            100,
        ),
    ] {
        let aid = Aid {
            source,
            title,
            raw,
            min_age,
            reach,
            verdict: "fit",
            recipients: false,
            kind: "direct",
        };
        rows.push(insert_aid(&pool, &tag, brand, aid).await);
    }
    let [adults, young, worker, leave, alone, lost] = rows[..] else {
        unreachable!()
    };
    sqlx::query("UPDATE programs SET normalized_payload = $2 WHERE id = $1")
        .bind(lost)
        .bind(json!({"target_groups": ["worker"]}))
        .execute(&pool)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&base).await;
    // enrolment, work, marital status, children, the row, before the other row
    // for its age?
    for (enrollment, work, marital, children, row, before) in [
        (
            Some("graduated"),
            Some("unemployed"),
            None,
            None,
            worker,
            false,
        ),
        (Some("enrolled"), Some("student"), None, None, worker, false),
        (Some("on_leave"), Some("student"), None, None, worker, false),
        (Some("on_leave"), None, None, None, worker, false),
        (
            Some("graduated"),
            Some("employed"),
            None,
            None,
            worker,
            true,
        ),
        (Some("on_leave"), Some("employed"), None, None, worker, true),
        (None, None, None, None, worker, false),
        // A code or a title alone puts no row behind.
        (None, None, None, Some(0), leave, true),
        (None, Some("unemployed"), None, None, lost, true),
        (None, Some("employed"), None, None, lost, false),
        (None, None, None, None, lost, true),
        (None, None, None, Some(1), leave, true),
        (None, None, Some("married"), Some(1), alone, false),
        (None, None, Some("unmarried"), Some(1), alone, true),
    ] {
        // The first screen shows the young what is for the young.
        let (age, other) = if row == worker {
            (26, young)
        } else {
            (42, adults)
        };
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = NULL, enrollment_status = $3, employment_status = $4, marital_status = $5, children_count = $6 WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - age)
        .bind(enrollment)
        .bind(work)
        .bind(marital)
        .bind(children)
        .execute(&pool)
        .await
        .unwrap();
        for (path, id) in [
            (format!("programs?brand_id={brand}&sort=deadline"), "id"),
            (
                "recommendations?scope=youth&limit=200".to_owned(),
                "program_id",
            ),
        ] {
            let body: Value = Client::new()
                .get(format!("{base}/api/v1/{path}"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let items = body["items"]
                .as_array()
                .or(body["recommendations"].as_array())
                .unwrap_or_else(|| panic!("{body}"));
            let at = |row: Uuid| items.iter().position(|item| item[id] == *row.to_string());
            let other = at(other).unwrap_or_else(|| panic!("{path}"));
            assert_eq!(
                at(row).is_some_and(|row| row < other),
                // A work state nobody told of leaves the first screen its score.
                before || row == worker && work.is_none() && id == "program_id",
                "{enrollment:?}, {work:?}, {marital:?}, {children:?}, {path}: {:?}",
                rows.iter().map(|id| at(*id)).collect::<Vec<_>>()
            );
        }
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// An income far above a row's limit, or a marriage of long ago for a row for
/// newlyweds, refuses nobody and lifts nothing on the first screen: the row
/// stands where its score puts it, as in the lists its age still does.
#[tokio::test]
async fn an_answer_far_from_a_row_lifts_it_on_no_first_screen() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("far{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut rows = Vec::new();
    for (title, min_age, reach) in [
        ("조기재취업 수당", 19, 100),
        ("생활 연금", 65, 10),
        ("신혼(예비)부부 검진비", 65, 10),
    ] {
        let aid = Aid {
            source: "gov_benefits",
            title,
            raw: json!({"지원대상": "", "사용자구분": "개인"}),
            min_age: Some(min_age),
            reach,
            verdict: "fit",
            recipients: false,
            kind: "direct",
        };
        rows.push(insert_aid(&pool, &tag, brand, aid).await);
    }
    let [other, pension, couple] = rows[..] else {
        unreachable!()
    };
    sqlx::query("UPDATE programs SET normalized_payload = $2 WHERE id = $1")
        .bind(pension)
        .bind(json!({"income_median_bands": ["0-50", "51-75"]}))
        .execute(&pool)
        .await
        .unwrap();
    // By its score alone the other row is first.
    sqlx::query("UPDATE programs SET deadline_at = now() + interval '20 days' WHERE id = $1")
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&base).await;
    for (band, newlywed, row, lifted) in [
        (Some("le100"), None, pension, true),
        (Some("le150"), None, pension, true),
        (None, None, pension, true),
        (Some("le180"), None, pension, false),
        (Some("gt180"), None, pension, false),
        (None, Some(true), couple, true),
        (None, Some(false), couple, false),
    ] {
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = NULL, income_median_band = $3, marital_status = 'married', newlywed = $4 WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - 67)
        .bind(band)
        .bind(newlywed)
        .execute(&pool)
        .await
        .unwrap();
        for (path, id, before) in [
            (
                format!("programs?brand_id={brand}&sort=deadline"),
                "id",
                true,
            ),
            (
                "recommendations?scope=youth&limit=200".to_owned(),
                "program_id",
                lifted,
            ),
        ] {
            let body: Value = Client::new()
                .get(format!("{base}/api/v1/{path}"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let items = body["items"]
                .as_array()
                .or(body["recommendations"].as_array())
                .unwrap_or_else(|| panic!("{body}"));
            let at = |row: Uuid| {
                let found = items.iter().position(|item| item[id] == *row.to_string());
                found.unwrap_or_else(|| panic!("not refused: {path}, {band:?}, {newlywed:?}"))
            };
            assert_eq!(
                at(row) < at(other),
                before,
                "{band:?}, {newlywed:?}, {path}"
            );
        }
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// Silence on work or income keeps a row that most use at the place its score
/// gives it on the first screen (국민취업지원제도, 에너지바우처); an answer
/// against it does not, and in the lists the row that fits an answer is first.
#[tokio::test]
async fn silence_keeps_what_most_use_on_the_first_screen() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("silent{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut rows = Vec::new();
    for (title, target, min_age, reach, recipients) in [
        ("생활 수당", "", Some(65), 10, false),
        ("실업자 지원제도", "실업자", None, 100, false),
        ("난방 이용권", "", None, 100, true),
    ] {
        let aid = Aid {
            source: "gov_benefits",
            title,
            raw: json!({"지원대상": target, "사용자구분": "개인"}),
            min_age,
            reach,
            verdict: "fit",
            recipients,
            kind: "direct",
        };
        rows.push(insert_aid(&pool, &tag, brand, aid).await);
    }
    let [aged, jobless, heating] = rows[..] else {
        unreachable!()
    };
    // By their score alone both are before the first.
    sqlx::query("UPDATE programs SET deadline_at = now() + interval '20 days' WHERE id = ANY($1)")
        .bind(vec![jobless, heating])
        .execute(&pool)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&base).await;
    for (work, band, row, kept) in [
        (None, None, jobless, true),
        (Some("employed"), None, jobless, false),
        (None, None, heating, true),
        (None, Some("unknown"), heating, true),
        (None, Some("le150"), heating, false),
    ] {
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = NULL, employment_status = $3, income_median_band = $4 WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - 67)
        .bind(work)
        .bind(band)
        .execute(&pool)
        .await
        .unwrap();
        for (path, id, before) in [
            (
                format!("programs?brand_id={brand}&sort=deadline"),
                "id",
                false,
            ),
            (
                "recommendations?scope=youth&limit=200".to_owned(),
                "program_id",
                kept,
            ),
        ] {
            let body: Value = Client::new()
                .get(format!("{base}/api/v1/{path}"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let items = body["items"]
                .as_array()
                .or(body["recommendations"].as_array())
                .unwrap_or_else(|| panic!("{body}"));
            let at = |row: Uuid| items.iter().position(|item| item[id] == *row.to_string());
            let aged = at(aged).unwrap_or_else(|| panic!("{path}"));
            assert_eq!(
                at(row).is_some_and(|row| row < aged),
                before,
                "{work:?}, {band:?}, {path}: {:?}",
                rows.iter().map(|id| at(*id)).collect::<Vec<_>>()
            );
        }
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}

/// The recommendations of the first screen have the parts of the lists to
/// browse: what fits the person's own answers, the rest after. Inside a part a
/// day it closes on is one point among others there, so a pension without one
/// is not behind a small row that has one.
#[tokio::test]
async fn the_recommendations_stand_in_the_order_of_the_lists() {
    let _guard = PROGRAM_CATALOG_TEST_LOCK.lock().await;
    let base = start_test_server().await;
    let pool = pool().await;
    let tag = format!("home{}", &Uuid::new_v4().simple().to_string()[..10]);
    let brand: Uuid = sqlx::query_scalar(
        "INSERT INTO brands(name,normalized_name,source_type,source_id,is_active) VALUES($1,$1,'manual',$1,true) RETURNING id",
    )
    .bind(&tag)
    .fetch_one(&pool)
    .await
    .unwrap();
    let mut rows = Vec::new();
    for (title, min_age, reach) in [
        ("조기재취업 수당", 19, 100),
        ("경로 철도 할인", 65, 60),
        ("경로 검진", 65, 40),
        ("경로 응시료", 65, 10),
        ("경로 연금", 65, 100),
    ] {
        let aid = Aid {
            source: "gov_benefits",
            title,
            raw: json!({"지원대상": "", "사용자구분": "개인"}),
            min_age: Some(min_age),
            reach,
            verdict: "fit",
            recipients: false,
            kind: "direct",
        };
        rows.push(insert_aid(&pool, &tag, brand, aid).await);
    }
    let [early, train, checkup, test_fee, pension] = rows[..] else {
        unreachable!()
    };
    sqlx::query("UPDATE programs SET deadline_at = now() + interval '20 days' WHERE id = $1")
        .bind(test_fee)
        .execute(&pool)
        .await
        .unwrap();
    let (user, token, _) = create_test_user(&base).await;
    for (age, in_lists, at_home) in [
        (
            72,
            vec![test_fee, pension, train, checkup, early],
            vec![pension, train, test_fee, checkup, early],
        ),
        (45, vec![early], vec![early]),
    ] {
        sqlx::query(
            "UPDATE user_profiles SET birth_year = $2, birth_date = NULL WHERE user_id = $1",
        )
        .bind(user)
        .bind(chrono::Datelike::year(&Utc::now()) - age)
        .execute(&pool)
        .await
        .unwrap();
        for (path, id, want) in [
            (
                format!("programs?brand_id={brand}&sort=deadline"),
                "id",
                in_lists,
            ),
            (
                "recommendations?scope=youth&limit=200".to_owned(),
                "program_id",
                at_home,
            ),
        ] {
            let body: Value = Client::new()
                .get(format!("{base}/api/v1/{path}"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let items = body["items"]
                .as_array()
                .or(body["recommendations"].as_array());
            let listed: Vec<Uuid> = items
                .unwrap_or_else(|| panic!("{body}"))
                .iter()
                .map(|item| item[id].as_str().unwrap().parse().unwrap())
                .filter(|id| rows.contains(id))
                .take(want.len())
                .collect();
            assert_eq!(listed, want, "{age}, {path}");
        }
    }
    sqlx::query("DELETE FROM programs WHERE title LIKE '%' || $1")
        .bind(&tag)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM brands WHERE id = $1")
        .bind(brand)
        .execute(&pool)
        .await
        .unwrap();
}
