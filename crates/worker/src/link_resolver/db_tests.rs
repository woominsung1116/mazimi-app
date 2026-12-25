//! Repository tests on a throwaway database (`TEST_DATABASE_URL`).
use super::classify::{Observation, PageFacts};
use super::repository::{self, ApplySummary};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

async fn pool() -> PgPool {
    let url = std::env::var("TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(3)
        .connect(&url)
        .await
        .expect("isolated test database is required");
    sqlx::migrate!("../../infra/migrations")
        .run(&pool)
        .await
        .expect("migrations apply");
    pool
}

async fn programme(
    pool: &PgPool,
    source: &str,
    title: &str,
    official: Option<&str>,
    raw: Value,
) -> (Uuid, String) {
    let id = Uuid::new_v4();
    let source_id = format!("link-test-{}", id.simple());
    sqlx::query(
        "INSERT INTO programs(id,program_type,source_type,source_id,title,program_status,is_active,official_url,raw_payload)
         VALUES($1,'policy',$2,$3,$4,'active',true,$5,$6)",
    )
    .bind(id)
    .bind(source)
    .bind(&source_id)
    .bind(title)
    .bind(official)
    .bind(raw)
    .execute(pool)
    .await
    .unwrap();
    (id, source_id)
}

async fn snapshot(pool: &PgPool, source_id: &str, raw: Value) {
    sqlx::query(
        "INSERT INTO source_snapshots(id,source_name,source_id,content_hash,raw_payload,fetched_at,normalizer_version)
         VALUES($1,'gov_benefits',$2,'h',$3,now(),0)
         ON CONFLICT(source_name,source_id) DO UPDATE SET raw_payload=excluded.raw_payload",
    )
    .bind(Uuid::new_v4())
    .bind(source_id)
    .bind(raw)
    .execute(pool)
    .await
    .unwrap();
}

async fn rows(
    pool: &PgPool,
    program: Uuid,
) -> Vec<(String, String, String, Option<String>, Option<String>)> {
    sqlx::query_as(
        "SELECT field, url, check_status, kind, sub FROM program_link_candidates WHERE program_id=$1 ORDER BY field_rank, url",
    )
    .bind(program)
    .fetch_all(pool)
    .await
    .unwrap()
}

/// (state, selected url, selected kind, notice url)
async fn selection(
    pool: &PgPool,
    program: Uuid,
) -> (String, Option<String>, Option<String>, Option<String>) {
    sqlx::query_as(
        "SELECT s.state, c.url, c.kind, n.url FROM program_link_selections s
         LEFT JOIN program_link_candidates c ON c.id=s.selected_id
         LEFT JOIN program_link_candidates n ON n.id=s.notice_id WHERE s.program_id=$1",
    )
    .bind(program)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// An application form: six fields, no password.
fn form(final_url: &str, title: &str) -> Observation {
    Observation::Fetched {
        status: 200,
        final_url: final_url.into(),
        page: Some(PageFacts {
            title: title.into(),
            forms: 1,
            inputs: 6,
            ..PageFacts::default()
        }),
    }
}

fn page(final_url: &str, title: &str, links: &[(&str, &str)]) -> Observation {
    Observation::Fetched {
        status: 200,
        final_url: final_url.into(),
        page: Some(PageFacts {
            title: title.into(),
            apply_links: links
                .iter()
                .map(|(t, h)| (t.to_string(), h.to_string()))
                .collect(),
            ..PageFacts::default()
        }),
    }
}

fn gone(url: &str) -> Observation {
    Observation::Fetched {
        status: 404,
        final_url: url.into(),
        page: None,
    }
}

async fn apply(pool: &PgPool, url: &str, obs: &Observation) {
    repository::apply(pool, url, obs, &mut ApplySummary::default())
        .await
        .unwrap();
}

async fn cleanup(pool: &PgPool, ids: &[Uuid], source_ids: &[String]) {
    sqlx::query("DELETE FROM programs WHERE id=ANY($1)")
        .bind(ids)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM source_snapshots WHERE source_name='gov_benefits' AND source_id=ANY($1)",
    )
    .bind(source_ids)
    .execute(pool)
    .await
    .unwrap();
}

#[tokio::test]
async fn sync_keeps_every_candidate_and_waits_for_their_checks() {
    let pool = pool().await;
    let n = Uuid::new_v4().simple().to_string();
    let notice = format!("https://www.t{n}.go.kr/board/view.do?idx=1");
    let raw = json!({
        "aplyUrlAddr": "https://forms.gle/closed1", "refUrlAddr1": notice, "plcyNo": "20261019005400214010",
        "plcyAplyMthdCn": "구글폼(https://docs.google.com/forms/d/e/x/viewform) 접수",
    });
    let (id, sid) = programme(
        &pool,
        "youth_center",
        "링크 테스트 청년 지원",
        Some(&notice),
        raw,
    )
    .await;
    let summary = repository::sync_only(&pool, Some(&[id]), 10, &[])
        .await
        .unwrap();
    assert_eq!((summary.examined, summary.changed), (1, 1));
    let stored = rows(&pool, id).await;
    let status: Vec<(&str, &str)> = stored
        .iter()
        .map(|r| (r.0.as_str(), r.2.as_str()))
        .collect();
    assert_eq!(
        status,
        vec![
            ("aplyUrlAddr", "unchecked"),
            ("refUrlAddr1", "unchecked"),
            // A form service from free text is never shown or fetched.
            ("plcyAplyMthdCn_text", "skipped"),
            ("youthcenter_detail", "skipped"),
        ]
    );
    // Not all links checked: the API keeps today's link.
    assert_eq!(selection(&pool, id).await.0, "pending");
    apply(&pool, &notice, &page(&notice, "청년 지원 공고", &[])).await;
    assert_eq!(selection(&pool, id).await.0, "pending");
    // The audit's closed Google form, by rule: a hard failure, never shown.
    let closed = Observation::Fetched {
        status: 200,
        final_url: "https://docs.google.com/forms/d/e/1FAIpQL/closedform".into(),
        page: None,
    };
    apply(&pool, "https://forms.gle/closed1", &closed).await;
    let (state, url, kind, _) = selection(&pool, id).await;
    assert_eq!(
        (state.as_str(), url.as_deref(), kind.as_deref()),
        ("selected", Some(notice.as_str()), Some("notice"))
    );
    // Unchanged inputs: nothing re-derived.
    let again = repository::sync_only(&pool, Some(&[id]), 10, &[])
        .await
        .unwrap();
    assert_eq!((again.examined, again.changed), (1, 0));
    cleanup(&pool, &[id], &[sid]).await;
}

#[tokio::test]
async fn confirmed_dead_links_hand_over_and_come_back_after_two_passes() {
    let pool = pool().await;
    let n = Uuid::new_v4().simple().to_string();
    let online = format!("https://apply.t{n}.go.kr/aply/reqst.do?id=1");
    let portal = format!("https://www.gov.kr/portal/rcvfvrSvc/dtlEx/{n}");
    let raw = json!({"서비스ID": n, "상세조회URL": portal, "조회수": 1});
    let (id, sid) = programme(
        &pool,
        "gov_benefits",
        "링크 테스트 보조금",
        Some(&portal),
        raw.clone(),
    )
    .await;
    let mut with_detail = raw.clone();
    with_detail["detail"] = json!({"온라인신청사이트URL": online, "접수기관명": "주민센터"});
    snapshot(&pool, &sid, with_detail).await;
    repository::sync_only(&pool, Some(&[id]), 10, &[])
        .await
        .unwrap();
    apply(&pool, &online, &form(&online, "온라인 신청")).await;
    assert_eq!(selection(&pool, id).await.2.as_deref(), Some("application"));
    // One hard failure keeps the selected link until it is confirmed.
    apply(&pool, &online, &gone(&online)).await;
    assert_eq!(
        selection(&pool, id).await.1.as_deref(),
        Some(online.as_str())
    );
    // A second failure within a day confirms nothing.
    apply(&pool, &online, &gone(&online)).await;
    assert_eq!(
        selection(&pool, id).await.1.as_deref(),
        Some(online.as_str())
    );
    sqlx::query(
        "UPDATE program_link_candidates SET first_fail_at=now()-interval '25 hours' WHERE url=$1",
    )
    .bind(&online)
    .execute(&pool)
    .await
    .unwrap();
    apply(&pool, &online, &gone(&online)).await;
    let (_, url, kind, _) = selection(&pool, id).await;
    assert_eq!(
        (url.as_deref(), kind.as_deref()),
        (Some(portal.as_str()), Some("information"))
    );
    apply(&pool, &online, &form(&online, "온라인 신청")).await;
    assert_eq!(
        selection(&pool, id).await.1.as_deref(),
        Some(portal.as_str())
    );
    apply(&pool, &online, &form(&online, "온라인 신청")).await;
    assert_eq!(
        selection(&pool, id).await.1.as_deref(),
        Some(online.as_str())
    );
    // A failed detail read keeps the detail's candidate.
    snapshot(&pool, &sid, raw).await;
    repository::sync_only(&pool, Some(&[id]), 10, &[])
        .await
        .unwrap();
    assert!(rows(&pool, id).await.iter().any(|r| r.1 == online));
    assert_eq!(
        selection(&pool, id).await.1.as_deref(),
        Some(online.as_str())
    );
    cleanup(&pool, &[id], &[sid]).await;
}

#[tokio::test]
async fn an_application_link_on_the_notice_page_is_promoted_after_its_own_check() {
    let pool = pool().await;
    let n = Uuid::new_v4().simple().to_string();
    let notice = format!("https://www.h{n}.go.kr/bbs/view.do?idx=7");
    let target = format!("https://www.h{n}.go.kr/youth/aplyReqst.do?id=7");
    let raw = json!({"refUrlAddr1": notice});
    let (id, sid) = programme(
        &pool,
        "youth_center",
        "링크 테스트 청년 공간",
        Some(&notice),
        raw,
    )
    .await;
    repository::sync_only(&pool, Some(&[id]), 10, &[])
        .await
        .unwrap();
    let links = [
        ("온라인 신청하기", "/youth/aplyReqst.do?id=7"),
        ("민원 신청", "/minwon/apply.do"),
    ];
    apply(
        &pool,
        &notice,
        &page(&notice, "청년 공간 이용 공고", &links),
    )
    .await;
    let stored = rows(&pool, id).await;
    let hop = stored
        .iter()
        .find(|r| r.0 == super::candidates::ONE_HOP_FIELD)
        .expect("one-hop candidate");
    assert_eq!(
        (hop.1.as_str(), hop.2.as_str()),
        (target.as_str(), "unchecked")
    );
    assert_eq!(
        stored
            .iter()
            .filter(|r| r.0 == super::candidates::ONE_HOP_FIELD)
            .count(),
        1
    );
    // An unchecked one-hop link does not hold the selection back.
    let (state, url, _, _) = selection(&pool, id).await;
    assert_eq!(
        (state.as_str(), url.as_deref()),
        ("selected", Some(notice.as_str()))
    );
    apply(&pool, &target, &form(&target, "청년 공간 이용 신청")).await;
    let (_, url, kind, notice_url) = selection(&pool, id).await;
    assert_eq!(
        (url.as_deref(), kind.as_deref(), notice_url.as_deref()),
        (
            Some(target.as_str()),
            Some("application"),
            Some(notice.as_str())
        )
    );
    // The page drops the link: the candidate goes with it.
    apply(&pool, &notice, &page(&notice, "청년 공간 이용 공고", &[])).await;
    assert!(!rows(&pool, id)
        .await
        .iter()
        .any(|r| r.0 == super::candidates::ONE_HOP_FIELD));
    assert_eq!(
        selection(&pool, id).await.1.as_deref(),
        Some(notice.as_str())
    );
    cleanup(&pool, &[id], &[sid]).await;
}

#[tokio::test]
async fn resolver_tables_are_service_only() {
    let pool = pool().await;
    for table in [
        "program_link_candidates",
        "program_link_selections",
        "link_check_hosts",
        "link_resolver_metrics",
    ] {
        let (rls, forced): (bool, bool) = sqlx::query_as(
            "SELECT relrowsecurity, relforcerowsecurity FROM pg_class WHERE oid=$1::regclass",
        )
        .bind(table)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(rls && forced, "{table}");
        let policies: Vec<String> =
            sqlx::query_scalar("SELECT policyname::text FROM pg_policies WHERE tablename=$1")
                .bind(table)
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(policies, vec![format!("{table}_all_service")], "{table}");
    }
}

#[tokio::test]
async fn daily_metrics_mark_a_drop_in_application_and_notice_links_degraded() {
    let pool = pool().await;
    let first = super::metrics::record(&pool).await.unwrap();
    let sources = first["sources"].as_array().unwrap().clone();
    let Some(source) = sources
        .first()
        .and_then(|s| s["source_type"].as_str())
        .map(str::to_string)
    else {
        return;
    };
    // Yesterday every programme of the source had an application link.
    sqlx::query(
        "INSERT INTO link_resolver_metrics(day,source_type,programmes,application,notice,information,portal,failing,no_link,pending,candidates,broken_candidates)
         VALUES((now() AT TIME ZONE 'Asia/Seoul')::date - 1,$1,10,10,0,0,0,0,0,0,0,0)
         ON CONFLICT(day,source_type) DO UPDATE SET programmes=10,application=10,notice=0",
    )
    .bind(&source)
    .execute(&pool)
    .await
    .unwrap();
    let details = super::metrics::record(&pool).await.unwrap();
    assert_eq!(details["degraded"], true, "{details}");
    assert!(details["reason"].as_str().unwrap().contains(&source));
    sqlx::query("DELETE FROM link_resolver_metrics WHERE day=(now() AT TIME ZONE 'Asia/Seoul')::date - 1 AND source_type=$1")
        .bind(&source)
        .execute(&pool)
        .await
        .unwrap();
}

/// A national 복지로 programme with its snapshot detail (related homepages).
async fn welfare_programme(
    pool: &PgPool,
    serv: &str,
    title: &str,
    homepages: &[&str],
) -> (Uuid, String, String) {
    let bokjiro = format!("https://www.bokjiro.go.kr/ssis-tbu/twataa/wlfareInfo/moveTWAT52011M.do?wlfareInfoId={serv}&wlfareInfoReldBztpCd=01");
    let raw = json!({"servId": serv, "servDtlLink": bokjiro});
    let (id, sid) = programme(pool, "national_welfare", title, Some(&bokjiro), raw.clone()).await;
    let mut with_detail = raw;
    with_detail["detail"] = json!({"applmetList": [], "inqplHmpgReldList": homepages});
    sqlx::query(
        "INSERT INTO source_snapshots(id,source_name,source_id,content_hash,raw_payload,fetched_at,normalizer_version)
         VALUES($1,'national_welfare',$2,'h',$3,now(),0)",
    )
    .bind(Uuid::new_v4())
    .bind(&sid)
    .bind(with_detail)
    .execute(pool)
    .await
    .unwrap();
    repository::sync_only(pool, Some(&[id]), 10, &[])
        .await
        .unwrap();
    (id, sid, bokjiro)
}

async fn drop_welfare_snapshots(pool: &PgPool, source_ids: &[String]) {
    sqlx::query(
        "DELETE FROM source_snapshots WHERE source_name='national_welfare' AND source_id=ANY($1)",
    )
    .bind(source_ids)
    .execute(pool)
    .await
    .unwrap();
}

/// A related homepage that names the programme goes deeper than the 복지로
/// page; a programme without a servDtlLink still reaches its 복지로 page.
#[tokio::test]
async fn welfare_detail_homepages_go_deeper_than_the_bokjiro_page() {
    let pool = pool().await;
    let n = Uuid::new_v4().simple().to_string();
    let serv = format!("WLF{}", &n[..10]);
    let notice = format!("https://www.t{n}.go.kr/youth/rent/view.do?idx=7");
    let root = format!("https://www.r{n}.go.kr/");
    let (id, sid, _) =
        welfare_programme(&pool, &serv, "링크 테스트 청년 월세", &[&notice, &root]).await;
    let fields: Vec<String> = rows(&pool, id).await.into_iter().map(|r| r.0).collect();
    assert_eq!(
        fields,
        vec![
            "servDtlLink".to_string(),
            super::candidates::HOMEPAGE_FIELD.into(),
            super::candidates::HOMEPAGE_FIELD.into(),
        ]
    );
    apply(&pool, &notice, &page(&notice, "청년 월세 지원 안내", &[])).await;
    apply(&pool, &root, &page(&root, "기관 홈", &[])).await;
    let (state, url, kind, _) = selection(&pool, id).await;
    assert_eq!(
        (state.as_str(), url.as_deref(), kind.as_deref()),
        ("selected", Some(notice.as_str()), Some("notice"))
    );

    // No servDtlLink in the list record: the 복지로 page is built from servId.
    let (bare, bare_sid) = programme(
        &pool,
        "local_welfare",
        "링크 테스트 지역 복지",
        None,
        json!({"servId": serv}),
    )
    .await;
    repository::sync_only(&pool, Some(&[bare]), 10, &[])
        .await
        .unwrap();
    let (state, url, kind, _) = selection(&pool, bare).await;
    assert_eq!(state, "selected");
    assert_eq!(kind.as_deref(), Some("information"));
    assert!(url
        .unwrap()
        .ends_with(&format!("wlfareInfoId={serv}&wlfareInfoReldBztpCd=02")));
    drop_welfare_snapshots(&pool, std::slice::from_ref(&sid)).await;
    cleanup(&pool, &[id, bare], &[sid, bare_sid]).await;
}

/// An agency's general page (deep path, title not naming the programme),
/// alone or shared by two programmes, never replaces their 복지로 pages.
#[tokio::test]
async fn an_unnamed_or_shared_related_homepage_keeps_the_bokjiro_page() {
    let pool = pool().await;
    let n = Uuid::new_v4().simple().to_string();
    let general = format!("https://www.h{n}.go.kr/hws/portal/cont/selectContRentalView.do");
    let (a, a_sid, a_page) = welfare_programme(
        &pool,
        &format!("WLF{}", &n[..10]),
        "링크 테스트 청년 월세",
        &[&general],
    )
    .await;
    apply(&pool, &general, &page(&general, "임대주택 안내", &[])).await;
    let (state, url, kind, _) = selection(&pool, a).await;
    assert_eq!(
        (state.as_str(), url.as_deref(), kind.as_deref()),
        ("selected", Some(a_page.as_str()), Some("information"))
    );
    // A second, differently titled programme lists the same page: both
    // keep their own 복지로 page, even when the page names one of them.
    let (b, b_sid, b_page) = welfare_programme(
        &pool,
        &format!("WLF{}", &n[10..20]),
        "링크 테스트 전세 보증",
        &[&general],
    )
    .await;
    apply(&pool, &general, &page(&general, "청년 월세 안내", &[])).await;
    repository::reselect(&pool, a).await.unwrap();
    assert_eq!(
        selection(&pool, a).await.1.as_deref(),
        Some(a_page.as_str())
    );
    assert_eq!(
        selection(&pool, b).await.1.as_deref(),
        Some(b_page.as_str())
    );
    drop_welfare_snapshots(&pool, &[a_sid.clone(), b_sid.clone()]).await;
    cleanup(&pool, &[a, b], &[a_sid, b_sid]).await;
}

/// A refusal served as an ordinary page: no link passes on it, results from
/// before it stay, and the whole site waits, across runs.
#[tokio::test]
async fn a_refusal_page_pauses_the_site_and_is_nobodys_pass() {
    use crate::sources::site_pause::{self, Answer, Verdict};
    let pool = pool().await;
    let host = format!("www.r{}.go.kr", Uuid::new_v4().simple());
    let url = |n: u8| format!("https://{host}/notice/view.do?no={n}");
    let mut programmes = Vec::new();
    for n in 1..=4 {
        let raw = json!({"refUrlAddr1": url(n)});
        programmes.push(programme(&pool, "youth_center", "링크 테스트 청년 월세", None, raw).await);
    }
    let ids: Vec<Uuid> = programmes.iter().map(|p| p.0).collect();
    repository::sync_only(&pool, Some(&ids), 10, &[])
        .await
        .unwrap();
    let due = |pool: PgPool, host: String| async move {
        repository::claim(&pool, 100_000)
            .await
            .unwrap()
            .into_iter()
            .filter(|(_, h)| *h == host)
            .count()
    };
    assert_eq!(due(pool.clone(), host.clone()).await, 4);
    let read = |n: u8, html: &'static str| {
        let (pool, url) = (pool.clone(), reqwest::Url::parse(&url(n)).unwrap());
        async move { site_pause::read(&pool, &url, &Answer::new(&url, html)).await }
    };
    let link = |n: usize| {
        let (pool, id) = (pool.clone(), ids[n - 1]);
        async move {
            sqlx::query_as::<_, (String, Option<String>, bool, bool)>(
                "SELECT check_status,last_failure_code,last_pass_at IS NOT NULL,next_check_at>now() FROM program_link_candidates WHERE program_id=$1",
            )
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };
    let code = |code: &str| Observation::Error { code: code.into() };
    const WALL: &str =
        "<body>서비스 접속이 차단되었습니다. 현재 단말에서는 접속이 불가능합니다.</body>";
    // Two links passed before the site began to refuse.
    for n in [2, 4] {
        apply(&pool, &url(n), &page(&url(n), "청년 월세", &[])).await;
    }
    for n in [1, 2] {
        assert!(matches!(read(n, WALL).await, Verdict::Refused(_)));
        apply(&pool, &url(n), &code("refused_page")).await;
        sqlx::query("DELETE FROM link_check_hosts WHERE origin='https://'||$1")
            .bind(&host)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM operational_events WHERE event_type='site_refuses_visitor' AND subject_id='https://'||$1")
            .bind(&host)
            .execute(&pool)
            .await
            .unwrap();
    }
    assert!(matches!(read(3, WALL).await, Verdict::Refused(_)));
    apply(&pool, &url(3), &code("refused_page")).await;
    let failed = (
        "soft_fail".to_string(),
        Some("unreachable:refused_page".to_string()),
        false,
        true,
    );
    let ok = ("ok".to_string(), None, true, true);
    assert_eq!(link(1).await, failed);
    assert_eq!(link(2).await, ok);
    assert_eq!(link(3).await, failed);
    assert_eq!(link(4).await, ok);
    // A review that allows no request is no result of the link either.
    apply(&pool, &url(4), &code("not_approved")).await;
    assert_eq!(link(4).await, ("ok".into(), None, true, true));

    // Nothing of the site is due, and a check of it sends nothing.
    sqlx::query("UPDATE program_link_candidates SET next_check_at=now() WHERE program_id=ANY($1)")
        .bind(&ids)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(due(pool.clone(), host.clone()).await, 0);
    let pacer = super::check::Pacer::default();
    assert_eq!(
        super::check::check(&pool, &url(3), "test", &pacer).await,
        code("site_paused")
    );
    assert_eq!(
        super::check_due(&pool, &url(3), "test", &pacer, &mut ApplySummary::default()).await,
        super::Due::Paused
    );
    let days = |pool: PgPool, origin: String| async move {
        sqlx::query_scalar::<_, i32>(
            "SELECT round(extract(epoch FROM paused_until-now())/86400)::int FROM link_check_hosts WHERE origin=$1",
        )
        .bind(origin)
        .fetch_one(&pool)
        .await
        .unwrap()
    };
    let origin = format!("https://{host}");
    assert_eq!(days(pool.clone(), origin.clone()).await, 1);
    // The operator sees it, until the site answers again.
    let event = |pool: PgPool, origin: String| async move {
        sqlx::query_as::<_, (String, i64)>(
            "SELECT status,occurrence_count::bigint FROM operational_events
             WHERE event_type='site_refuses_visitor' AND subject_id=$1",
        )
        .bind(origin)
        .fetch_all(&pool)
        .await
        .unwrap()
    };
    assert_eq!(
        event(pool.clone(), origin.clone()).await,
        [("open".to_string(), 1)]
    );

    // The pause is over and the site still refuses: at once, and for longer.
    let over = "UPDATE link_check_hosts SET paused_until=now()-interval '1 minute' WHERE origin=$1";
    sqlx::query(over)
        .bind(&origin)
        .execute(&pool)
        .await
        .unwrap();
    assert!(due(pool.clone(), host.clone()).await > 0);
    assert!(matches!(read(1, WALL).await, Verdict::Refused(_)));
    assert_eq!(days(pool.clone(), origin.clone()).await, 2);

    // An ordinary answer ends it; the next pause is a day again.
    sqlx::query(over)
        .bind(&origin)
        .execute(&pool)
        .await
        .unwrap();
    const NOTICE: &str = "<body>청년 월세 지원 공고와 신청 방법 안내입니다. 감사합니다.</body>";
    assert!(matches!(read(3, NOTICE).await, Verdict::Page));
    assert_eq!(
        event(pool.clone(), origin.clone()).await,
        [("resolved".to_string(), 2)]
    );
    let site = reqwest::Url::parse(&url(1)).unwrap();
    site_pause::pause(&pool, &site, "http_403", None).await;
    assert_eq!(days(pool.clone(), origin.clone()).await, 1);
    // A refusal by status says nothing about the page read before it.
    sqlx::query(over)
        .bind(&origin)
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(read(3, NOTICE).await, Verdict::Page));
    let sids: Vec<String> = programmes.into_iter().map(|p| p.1).collect();
    cleanup(&pool, &ids, &sids).await;
}

/// Checks every address of a site twice, all of them passed links before, and
/// returns their states.
async fn passed_links_after_checks(paths: &[&str], site: crate::sources::site_access_tests::Site) {
    let pool = pool().await;
    let urls: Vec<String> = paths.iter().map(|p| site.url(p)).collect();
    let mut programmes = Vec::new();
    for url in &urls {
        let raw = json!({"refUrlAddr1": url});
        programmes.push(programme(&pool, "youth_center", "링크 테스트 청년 월세", None, raw).await);
    }
    let (ids, sids): (Vec<Uuid>, Vec<String>) = programmes.into_iter().unzip();
    repository::sync_only(&pool, Some(&ids), 10, &[])
        .await
        .unwrap();
    for url in &urls {
        apply(&pool, url, &page(url, "청년 월세", &[])).await;
    }
    let pacer = super::check::Pacer::default();
    for url in urls.iter().chain(&urls) {
        let mut results = ApplySummary::default();
        let due = super::check_due(&pool, url, "test", &pacer, &mut results).await;
        assert_eq!(due, super::Due::Checked, "{url}");
        assert_eq!(
            results.soft + results.hard + results.blocked,
            0,
            "{url} {results:?}"
        );
    }
    let states: Vec<(String, Option<String>, bool)> = sqlx::query_as(
        "SELECT check_status,last_failure_code,last_pass_at IS NOT NULL FROM program_link_candidates WHERE program_id=ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(states, vec![("ok".to_string(), None, true); urls.len()]);
    assert!(!site.paused().await);
    cleanup(&pool, &ids, &sids).await;
    site.remove().await;
}

/// Two programmes link to one house portal, with and without the last slash;
/// three to old addresses that all end at one list. Both sites answer: every
/// link stays "ok" and no site is paused.
#[tokio::test]
async fn links_that_end_at_one_page_stay_ok() {
    use crate::sources::site_access_tests::Site;
    for body in [
        "<body>신혼부부 주거지원 안내 화면입니다. 메뉴를 골라 주세요.</body>".to_string(),
        "<body><div id=\"wrap\">Loading...</div><script src=/main.js></script></body>".to_string(),
        format!("<body>{}</body>", "주거 지원 안내 ".repeat(300)),
    ] {
        let site = Site::moved(&pool().await, "/s/house", "/s/house/main.ulsan", &body).await;
        passed_links_after_checks(&["/s/house", "/s/house/"], site).await;
        let site = Site::moved(
            &pool().await,
            "/info/selecSystInfo.do",
            "/info/selecPolicyList.do",
            &body,
        )
        .await;
        let paths = [1, 2, 3].map(|n| format!("/info/selecSystInfo.do?systId=SI0000{n}"));
        passed_links_after_checks(&paths.each_ref().map(String::as_str), site).await;
    }
}

/// The host's day is used up: no request, no result, and the link is due
/// again within the hour or so.
#[tokio::test]
async fn a_link_on_a_busy_host_is_only_postponed() {
    let pool = pool().await;
    let host = format!("www.b{}.go.kr", Uuid::new_v4().simple());
    let url = format!("https://{host}/notice/1");
    let (id, source_id) = programme(
        &pool,
        "youth_center",
        "링크 테스트 청년 월세",
        None,
        json!({"refUrlAddr1": url}),
    )
    .await;
    repository::sync_only(&pool, Some(&[id]), 10, &[])
        .await
        .unwrap();
    let domain =
        crate::sources::source_access::tests::approved_domain(&pool, &host, "/notice").await;
    sqlx::query("UPDATE benefit_source_domains SET requests_count=max_pages_per_day,requests_day=(now() AT TIME ZONE 'Asia/Seoul')::date WHERE id=$1")
        .bind(domain)
        .execute(&pool)
        .await
        .unwrap();
    let mut results = ApplySummary::default();
    let pacer = super::check::Pacer::default();
    assert_eq!(
        super::check_due(&pool, &url, "test", &pacer, &mut results).await,
        super::Due::Deferred
    );
    let (status, code, minutes): (String, Option<String>, i32) = sqlx::query_as(
        "SELECT check_status,last_failure_code,(extract(epoch FROM next_check_at-now())/60)::int
         FROM program_link_candidates WHERE program_id=$1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((status.as_str(), code), ("unchecked", None));
    assert!((50..=70).contains(&minutes), "{minutes}");
    cleanup(&pool, &[id], &[source_id]).await;
    crate::sources::source_access::tests::remove(&pool, domain).await;
}
