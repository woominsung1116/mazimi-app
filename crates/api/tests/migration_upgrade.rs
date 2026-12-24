//! The migrations of 2026-12-24, written on separate branches (some numbers
//! are unused), one by one on the schema of the release before them.

use sqlx::{migrate::Migrator, postgres::PgPoolOptions, Connection, PgConnection};
use std::borrow::Cow;
use uuid::Uuid;

/// The last migration of the release before.
const RELEASED: i64 = 20261223000001;

fn only(keep: impl Fn(i64) -> bool) -> Migrator {
    Migrator {
        migrations: Cow::Owned(
            api::MIGRATOR
                .iter()
                .filter(|m| keep(m.version))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    }
}

#[tokio::test]
async fn the_new_migrations_run_in_order_on_the_released_schema_and_keep_its_rows() {
    let url = std::env::var("TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
    let name = format!("migration_upgrade_{}", Uuid::new_v4().simple());
    let mut server = PgConnection::connect(&url).await.unwrap();
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&mut server)
        .await
        .unwrap();
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&format!("{}/{name}", url.rsplit_once('/').unwrap().0))
        .await
        .unwrap();
    only(|version| version <= RELEASED)
        .run(&pool)
        .await
        .unwrap();
    // Open; ended; a business year.
    sqlx::query(
        "INSERT INTO programs(title,program_type,source_type,source_id,program_status,is_active,
             regions,application_start_at,application_end_at)
         VALUES ('상시','policy','manual','a','active',true,'{}',NULL,NULL),
                ('지난 접수','policy','manual','b','active',true,'{}',now()-interval '9 days',now()-interval '1 hour'),
                ('사업 연도','policy','manual','c','active',true,'{}','2020-01-01 00:00+09','2099-12-31 23:59:59+09')",
    )
    .execute(&pool)
    .await
    .unwrap();
    // Corrected in the console before corrections were stored: `d` after its
    // last collection, `e` before it.
    sqlx::query(
        "WITH corrected AS (
             INSERT INTO programs(title,program_type,source_type,source_id,program_status,is_active,
                 max_age,normalized_at,normalized_payload)
             SELECT '고친 제목','policy','gov_benefits',id,'active',true,34,now()-age,
                    '{\"title\": \"원본 제목\", \"max_age\": 34}'
               FROM (VALUES ('d', interval '2 days'), ('e', interval '0')) v(id, age)
             RETURNING id)
         INSERT INTO admin_access_logs(admin_id,method,path,status,accessed_at)
         SELECT gen_random_uuid(), 'PUT', '/api/v1/admin/programs/' || id, 200, now() - interval '1 day' FROM corrected",
    )
    .execute(&pool)
    .await
    .unwrap();
    let state = || async {
        let rows: Vec<String> =
            sqlx::query_scalar("SELECT to_jsonb(p)::text FROM programs p ORDER BY id")
                .fetch_all(&pool)
                .await
                .unwrap();
        // What the released binaries read.
        let shown: Vec<String> = sqlx::query_scalar(
            "SELECT source_id FROM current_programs WHERE source_id IS NOT NULL ORDER BY source_id",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        (rows, shown)
    };
    let before = state().await;
    let shown = |id: &str| before.1.iter().any(|shown| shown == id);
    assert_eq!(["a", "b", "c"].map(shown), [true, false, true]);
    let new: Vec<i64> = api::MIGRATOR
        .iter()
        .map(|m| m.version)
        .filter(|version| *version > RELEASED)
        .collect();
    assert!(new.contains(&20261224000001) && new.contains(&20261224000005));
    for version in new {
        only(|v| v <= version).run(&pool).await.unwrap();
        assert_eq!(state().await, before, "{version}");
    }
    let corrections: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT p.source_id, o.field, o.operator_value #>> '{}', o.source_value #>> '{}'
           FROM program_ai_field_overrides o JOIN programs p ON p.id = o.program_id",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        corrections,
        [["d", "title", "고친 제목", "원본 제목"]
            .map(String::from)
            .into()]
    );
    // The whole set has nothing left to do and accepts what is applied.
    api::MIGRATOR.run(&pool).await.unwrap();
    pool.close().await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&mut server)
        .await
        .unwrap();
}
