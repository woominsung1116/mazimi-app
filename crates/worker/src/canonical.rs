//! Which row of a cross-source duplicate stays listed, and what follows it.
//!
//! One service is often published by two sources (온통청년 and 보조금24,
//! 복지로 and either). `pipeline` finds the pair; this module is the one
//! place that decides which row is kept ([`pick_winner`]) and moves the
//! users' data of the retired row to it ([`merge_user_data`]). The retired
//! row stays in `programs` (`retirement_reason = 'duplicate'`,
//! `duplicate_of`), so it returns when the pair breaks and old links to it
//! resolve to the kept row (the API follows `duplicate_of`).
//!
//! Limits, by decision:
//! - Title-based merging is off (`pipeline::TITLE_MERGE_ENABLED`): an
//!   온통청년 ↔ 보조금24 pair groups only on a 서비스ID link, and a 복지로
//!   copy retired by title moves no user data. What follows describes the
//!   pairs that do group.
//! - 온통청년 ↔ 보조금24 is checked from both sources' runs and follows
//!   [`pick_winner`]. A 복지로 (national_welfare, local_welfare) copy is
//!   checked from the 복지로 run only and is always the one retired, behind
//!   the end of the other row's chain (`program_duplicate_root`).
//! - User data follows the row that stays listed. When an 온통청년 ↔
//!   보조금24 winner leaves the listing (closed, under review, window over),
//!   the row retired behind it returns and the winner's users' data moves
//!   to it the same way ([`merge_user_data`]), if the two are still the
//!   same service. When a pair breaks with the winner still listed, the
//!   returned row starts with none. A 복지로 copy that returns starts with
//!   none as well: its users' data stays on the row it was retired behind.

use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use std::cmp::Ordering;
use uuid::Uuid;

/// Fixed order of the last tie-break: the source whose copy carries the
/// most structured data first. A source not listed ranks after these.
pub const SOURCE_ORDER: &[&str] = &[
    "gov_benefits",
    "youth_center",
    "national_welfare",
    "local_welfare",
];

/// What decides which copy of one service is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanonicalFacts {
    pub id: Uuid,
    pub source_type: String,
    /// Users can see the row, a duplicate retirement aside: active (or
    /// retired as a duplicate), not closed or under review, its window open.
    /// A pair is grouped only while both rows are; see [`pick_winner`].
    pub visible: bool,
    /// The row has eligibility conditions as rules (`eligibility_rules`),
    /// so the list can decide it instead of asking the user to check.
    pub structured_conditions: bool,
    /// The row has a direct application link (a verified apply-link scan or
    /// a selected application link).
    pub direct_apply_link: bool,
    /// When the source was last verified.
    pub verified_at: Option<DateTime<Utc>>,
}

fn source_rank(source: &str) -> usize {
    SOURCE_ORDER
        .iter()
        .position(|s| *s == source)
        .unwrap_or(SOURCE_ORDER.len())
}

/// Whether the pair is grouped at all: only two rows users could both see
/// are one service shown twice. A closed or expired copy is left alone, so
/// a pair never alternates while one side is out of its window.
pub fn both_visible(a: &CanonicalFacts, b: &CanonicalFacts) -> bool {
    a.visible && b.visible
}

/// The id of the copy to keep. Visibility first, then structured
/// eligibility conditions, then a direct application link, decide whenever
/// they differ. Otherwise a pair
/// already settled (`settled`: the row the other is retired behind) stays
/// as it is, so a re-verification never moves users back and forth; only a
/// pair seen for the first time is decided by [`preferred`]'s tie-breaks.
pub fn pick_winner(a: &CanonicalFacts, b: &CanonicalFacts, settled: Option<Uuid>) -> Uuid {
    let decisive = b
        .visible
        .cmp(&a.visible)
        .then(b.structured_conditions.cmp(&a.structured_conditions))
        .then(b.direct_apply_link.cmp(&a.direct_apply_link));
    match (decisive, settled) {
        (Ordering::Equal, Some(id)) if id == a.id || id == b.id => id,
        _ if preferred(a, b).is_lt() => a.id,
        _ => b.id,
    }
}

/// `Less` when `a` is the copy to keep. In order: visibility, structured eligibility
/// conditions, a direct application link, the fresher `source_verified_at`
/// (a verified one before none), then [`SOURCE_ORDER`], then the id so the
/// answer never depends on which side asks.
pub fn preferred(a: &CanonicalFacts, b: &CanonicalFacts) -> Ordering {
    b.visible
        .cmp(&a.visible)
        .then(b.structured_conditions.cmp(&a.structured_conditions))
        .then(b.direct_apply_link.cmp(&a.direct_apply_link))
        .then(b.verified_at.cmp(&a.verified_at))
        .then(source_rank(&a.source_type).cmp(&source_rank(&b.source_type)))
        .then(a.id.cmp(&b.id))
}

/// [`CanonicalFacts`] of a stored row; `None` when there is no such row.
pub async fn load_facts(conn: &mut PgConnection, id: Uuid) -> sqlx::Result<Option<CanonicalFacts>> {
    type Row = (String, bool, bool, bool, Option<DateTime<Utc>>);
    let row: Option<Row> = sqlx::query_as(
        "SELECT p.source_type,
                COALESCE((p.is_active OR p.retirement_reason = 'duplicate')
                  AND p.program_status NOT IN ('closed', 'review_required')
                  AND (LEAST(p.benefit_valid_until, p.deadline_at, p.application_end_at) IS NULL
                       OR LEAST(p.benefit_valid_until, p.deadline_at, p.application_end_at) > now()),
                  false),
                EXISTS (SELECT 1 FROM eligibility_rules r WHERE r.program_id = p.id),
                EXISTS (SELECT 1 FROM program_apply_link_scans s
                         WHERE s.program_id = p.id AND s.outcome = 'verified')
                  OR EXISTS (SELECT 1 FROM program_link_selections l
                              WHERE l.program_id = p.id AND l.state = 'selected'
                                AND l.selected_id IS NOT NULL),
                p.source_verified_at
         FROM programs p WHERE p.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(
        |(source_type, visible, structured_conditions, direct_apply_link, verified_at)| {
            CanonicalFacts {
                id,
                source_type,
                visible,
                structured_conditions,
                direct_apply_link,
                verified_at,
            }
        },
    ))
}

/// Move every per-user row of `loser` to `winner` (SQL
/// `merge_program_user_data`, migration 20261209960002): nothing is
/// dropped without an archived copy; idempotent.
pub async fn merge_user_data(
    conn: &mut PgConnection,
    loser: Uuid,
    winner: Uuid,
) -> sqlx::Result<()> {
    sqlx::query("SELECT merge_program_user_data($1, $2)")
        .bind(loser)
        .bind(winner)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn facts(
        source: &str,
        structured: bool,
        link: bool,
        verified_day: Option<u32>,
    ) -> CanonicalFacts {
        CanonicalFacts {
            id: Uuid::new_v4(),
            source_type: source.into(),
            visible: true,
            structured_conditions: structured,
            direct_apply_link: link,
            verified_at: verified_day.map(|d| Utc.with_ymd_and_hms(2026, 12, d, 0, 0, 0).unwrap()),
        }
    }

    #[test]
    fn the_kept_copy_is_decided_in_one_order_from_either_side() {
        let mut hidden = facts("gov_benefits", true, true, Some(9));
        hidden.visible = false;
        let shown = facts("youth_center", false, false, None);
        assert_eq!(
            preferred(&shown, &hidden),
            Ordering::Less,
            "visibility first"
        );
        assert_eq!(pick_winner(&hidden, &shown, Some(hidden.id)), shown.id);
        assert!(
            !both_visible(&hidden, &shown),
            "a hidden copy is not grouped"
        );
        let cases = [
            // Structured conditions first, whatever the rest says.
            (
                facts("youth_center", true, false, None),
                facts("gov_benefits", false, true, Some(9)),
            ),
            // Then a direct application link.
            (
                facts("national_welfare", false, true, None),
                facts("gov_benefits", false, false, Some(9)),
            ),
            // Then the fresher verification; a verified one before none.
            (
                facts("youth_center", true, true, Some(9)),
                facts("gov_benefits", true, true, Some(1)),
            ),
            (
                facts("youth_center", true, true, Some(1)),
                facts("gov_benefits", true, true, None),
            ),
            // Then the fixed source order.
            (
                facts("gov_benefits", true, true, Some(5)),
                facts("youth_center", true, true, Some(5)),
            ),
            (
                facts("youth_center", false, false, None),
                facts("local_welfare", false, false, None),
            ),
            (
                facts("local_welfare", false, false, None),
                facts("scholarship", false, false, None),
            ),
        ];
        for (keep, other) in &cases {
            assert_eq!(
                preferred(keep, other),
                Ordering::Less,
                "{keep:?} over {other:?}"
            );
            assert_eq!(preferred(other, keep), Ordering::Greater, "symmetric");
        }
        // Identical facts: the id decides, the same way from both sides.
        let a = facts("gov_benefits", true, true, Some(5));
        let mut b = a.clone();
        b.id = Uuid::new_v4();
        assert_eq!(preferred(&a, &b), preferred(&b, &a).reverse());
        assert_ne!(preferred(&a, &b), Ordering::Equal);
    }

    /// A settled pair keeps its winner when only freshness, source order or
    /// id would say otherwise; structured conditions or a link still move it.
    #[test]
    fn a_reverification_of_the_loser_does_not_flip_a_settled_pair() {
        let kept = facts("gov_benefits", true, true, Some(1));
        let mut loser = facts("youth_center", true, true, Some(2));
        // Never settled: the fresher one wins.
        assert_eq!(pick_winner(&kept, &loser, None), loser.id);
        // Settled behind `kept`: the loser re-verified later stays behind.
        assert_eq!(pick_winner(&kept, &loser, Some(kept.id)), kept.id);
        assert_eq!(
            pick_winner(&loser, &kept, Some(kept.id)),
            kept.id,
            "from either side"
        );
        loser.verified_at = Some(Utc.with_ymd_and_hms(2026, 12, 31, 0, 0, 0).unwrap());
        assert_eq!(pick_winner(&loser, &kept, Some(kept.id)), kept.id);
        // A decisive difference moves it.
        let mut bare = kept.clone();
        bare.direct_apply_link = false;
        assert_eq!(pick_winner(&bare, &loser, Some(bare.id)), loser.id);
        // A settled id that is neither row is ignored.
        assert_eq!(pick_winner(&kept, &loser, Some(Uuid::new_v4())), loser.id);
    }

    async fn test_pool() -> sqlx::PgPool {
        let url = std::env::var("TEST_DATABASE_URL")
            .unwrap_or_else(|_| "postgres://wello:wello@localhost:5432/wello".into());
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await
            .expect("isolated test database is required")
    }

    /// Round 4 L1: an inactive row with no retirement reason (an operator
    /// hold) reads as hidden, not as an undecodable NULL.
    #[tokio::test]
    async fn an_inactive_row_without_a_reason_is_hidden() {
        let pool = test_pool().await;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active) \
             VALUES('policy','manual',$1,'held row','active',false) RETURNING id",
        )
        .bind(Uuid::new_v4().to_string())
        .fetch_one(&pool)
        .await
        .unwrap();
        let mut conn = pool.acquire().await.unwrap();
        let facts = load_facts(&mut conn, id).await.unwrap().unwrap();
        drop(conn);
        assert!(!facts.visible);
        sqlx::query("DELETE FROM programs WHERE id = $1")
            .bind(id)
            .execute(&pool)
            .await
            .unwrap();
    }

    /// Every per-user table: a row only on the loser moves; a row on both
    /// keeps one by the table's rule and archives the other; nothing is lost
    /// and a second call changes nothing.
    async fn one_row(pool: &sqlx::PgPool, sql: &str, loser: Uuid, winner: Uuid) -> String {
        sqlx::query_scalar(sql)
            .bind(loser)
            .bind(winner)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn every_users_row_follows_the_winner_and_conflicts_keep_one() {
        let pool = test_pool().await;
        let mut programs = Vec::new();
        for title in ["merge loser", "merge winner"] {
            let id: Uuid = sqlx::query_scalar(
                "INSERT INTO programs(program_type,source_type,source_id,title,program_status,is_active) \
                 VALUES('policy','manual',$1,$2,'active',true) RETURNING id",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(title)
            .fetch_one(&pool)
            .await
            .unwrap();
            programs.push(id);
        }
        let (loser, winner) = (programs[0], programs[1]);
        let mut users = Vec::new();
        for _ in 0..2 {
            users.push(
                sqlx::query_scalar::<_, Uuid>("INSERT INTO users DEFAULT VALUES RETURNING id")
                    .fetch_one(&pool)
                    .await
                    .unwrap(),
            );
        }
        let (both, only) = (users[0], users[1]);
        let run = |sql: &str| {
            let pool = pool.clone();
            let sql = sql.to_owned();
            async move {
                sqlx::query(&sql)
                    .bind(loser)
                    .bind(winner)
                    .bind(both)
                    .bind(only)
                    .execute(&pool)
                    .await
                    .unwrap();
            }
        };
        // `both` has a row on each copy of every keyed table.
        run("INSERT INTO user_bookmarks(user_id,program_id,created_at) VALUES($3,$1,now()-interval '9 days'),($3,$2,now()),($4,$1,now())").await;
        run("INSERT INTO alert_subscriptions(user_id,program_id,enabled,updated_at) VALUES($3,$1,true,now()-interval '1 day'),($3,$2,false,now()),($4,$1,true,now())").await;
        run("INSERT INTO alert_deliveries(user_id,program_id,alert_type,alert_date) VALUES($3,$1,'d3','2026-12-01'),($3,$2,'d3','2026-12-01'),($3,$1,'d1','2026-12-03')").await;
        run("INSERT INTO user_program_states(user_id,program_id,state,updated_at) VALUES($3,$1,'applied',now()-interval '5 days'),($3,$2,'interested',now()),($4,$1,'planning',now())").await;
        run("INSERT INTO application_preparations(user_id,program_id,plan_revision,updated_at) VALUES($3,$1,'loser-plan',now()),($3,$2,'winner-plan',now()-interval '1 day')").await;
        run("INSERT INTO application_journeys(user_id,program_id,plan_revision,channel,snapshot,updated_at) VALUES($3,$1,'r','online','{}',now()-interval '1 day'),($3,$2,'r','visit','{}',now())").await;
        run("INSERT INTO assistant_program_fingerprints(user_id,program_id,fingerprint,observed_at) VALUES($3,$1,'{\"v\":\"loser\"}',now()),($3,$2,'{\"v\":\"winner\"}',now()-interval '1 day')").await;
        run("INSERT INTO assistant_proactive_deliveries(user_id,kind,program_id,dedupe_key,kst_date) VALUES($3,'change_impact',$1,'merge-test','2026-12-09')").await;
        run("INSERT INTO user_program_state_history(user_id,program_id,state) VALUES($3,$1,'applied'),($4,$1,'planning')").await;
        run(
            "INSERT INTO user_document_items(user_id,program_id,name) VALUES($3,$1,'주민등록등본')",
        )
        .await;
        run("INSERT INTO assistant_conversations(user_id,context_program_id) VALUES($3,$1)").await;
        // The submitted snapshot stays although the winner's is newer.
        run("UPDATE application_program_snapshots SET submitted = true, captured_at = now()-interval '30 days' WHERE user_id=$3 AND program_id=$1 AND $2::uuid IS NOT NULL AND $4::uuid IS NOT NULL").await;
        // Submissions: a finished one moves, one in progress stays.
        run("INSERT INTO application_connectors(id,program_id,provider_name,authority_reference,authorized_until,privacy_notice,schema,schema_hash,token_hash) \
             VALUES($2,$1,'p','r',now()+interval '1 day','n','{}','h','t') ON CONFLICT DO NOTHING").await;
        run("INSERT INTO application_submissions(id,user_id,program_id,connector_id,request_hash,schema_hash,plan_revision,state,consent_snapshot,program_snapshot) \
             VALUES(gen_random_uuid(),$3,$1,$2,'a','h','r','rejected','{}','{}'),(gen_random_uuid(),$3,$1,$2,'b','h','r','queued','{}','{}') \
             , (gen_random_uuid(),$4,$1,$2,'c','h','r','cancelled','{}','{}')").await;
        let before: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM application_program_snapshots WHERE program_id IN ($1,$2)",
        )
        .bind(loser)
        .bind(winner)
        .fetch_one(&pool)
        .await
        .unwrap();

        let events_before: i64 =
            sqlx::query_scalar("SELECT count(*) FROM behavior_events WHERE program_id IN ($1,$2)")
                .bind(loser)
                .bind(winner)
                .fetch_one(&pool)
                .await
                .unwrap();

        let mut tx = pool.begin().await.unwrap();
        merge_user_data(&mut tx, loser, winner).await.unwrap();
        merge_user_data(&mut tx, loser, winner).await.unwrap();
        // The flag ends with the merge: a later removal in the transaction
        // is recorded.
        let flag: Option<String> =
            sqlx::query_scalar("SELECT current_setting('mazimi.merging', true)")
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(flag.as_deref(), Some("off"));
        tx.commit().await.unwrap();

        // Behavior events name the kept programme, and the merge's own
        // bookmark removal is no unsave.
        let events = one_row(
            &pool,
            "SELECT concat_ws(',', \
               (SELECT count(*) FROM behavior_events WHERE program_id=$1), \
               (SELECT count(*) FROM behavior_events WHERE program_id=$2), \
               (SELECT count(*) FROM behavior_events WHERE program_id IN ($1,$2) AND event_type='unsave'))",
            loser,
            winner,
        )
        .await;
        assert_eq!(events, format!("0,{events_before},0"));
        let submissions = one_row(
            &pool,
            "SELECT concat_ws('|', \
               (SELECT string_agg(state, ',' ORDER BY state) FROM application_submissions WHERE program_id=$1), \
               (SELECT string_agg(state, ',' ORDER BY state) FROM application_submissions WHERE program_id=$2))",
            loser,
            winner,
        )
        .await;
        assert_eq!(
            submissions, "queued|cancelled,rejected",
            "only finished ones move"
        );

        let one = |sql: &'static str| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, String>(sql)
                    .bind(loser)
                    .bind(winner)
                    .bind(both)
                    .bind(only)
                    .fetch_one(&pool)
                    .await
                    .unwrap()
            }
        };
        let left = one(
            "SELECT concat_ws(',', \
               (SELECT count(*) FROM user_bookmarks WHERE program_id=$1), \
               (SELECT count(*) FROM alert_subscriptions WHERE program_id=$1), \
               (SELECT count(*) FROM alert_deliveries WHERE program_id=$1), \
               (SELECT count(*) FROM user_program_states WHERE program_id=$1), \
               (SELECT count(*) FROM application_preparations WHERE program_id=$1), \
               (SELECT count(*) FROM application_journeys WHERE program_id=$1), \
               (SELECT count(*) FROM application_program_snapshots WHERE program_id=$1), \
               (SELECT count(*) FROM assistant_program_fingerprints WHERE program_id=$1), \
               (SELECT count(*) FROM assistant_proactive_deliveries WHERE program_id=$1), \
               (SELECT count(*) FROM user_program_state_history WHERE program_id=$1), \
               (SELECT count(*) FROM user_document_items WHERE program_id=$1), \
               (SELECT count(*) FROM assistant_conversations WHERE context_program_id=$1)) \
             || CASE WHEN $2::uuid IS NULL OR $3::uuid IS NULL OR $4::uuid IS NULL THEN '' ELSE '' END",
        )
        .await;
        assert_eq!(
            left, "0,0,0,0,0,0,0,0,0,0,0,0",
            "nothing stays on the loser"
        );
        let kept = one(
            "SELECT concat_ws('|', \
               (SELECT (created_at < now()-interval '1 day')::text FROM user_bookmarks WHERE user_id=$3 AND program_id=$2), \
               (SELECT enabled::text FROM alert_subscriptions WHERE user_id=$3 AND program_id=$2), \
               (SELECT string_agg(alert_type, ',' ORDER BY alert_type) FROM alert_deliveries WHERE user_id=$3 AND program_id=$2), \
               (SELECT state FROM user_program_states WHERE user_id=$3 AND program_id=$2), \
               (SELECT plan_revision FROM application_preparations WHERE user_id=$3 AND program_id=$2), \
               (SELECT channel FROM application_journeys WHERE user_id=$3 AND program_id=$2), \
               (SELECT fingerprint->>'v' FROM assistant_program_fingerprints WHERE user_id=$3 AND program_id=$2), \
               (SELECT count(*)::text FROM user_bookmarks WHERE user_id=$4 AND program_id=$2), \
               (SELECT state FROM user_program_states WHERE user_id=$4 AND program_id=$2), \
               (SELECT enabled::text FROM alert_subscriptions WHERE user_id=$4 AND program_id=$2), \
               (SELECT submitted::text FROM application_program_snapshots WHERE user_id=$3 AND program_id=$2)) \
             || CASE WHEN $1::uuid IS NULL THEN '' ELSE '' END",
        )
        .await;
        assert_eq!(
            kept, "true|true|d1,d3|applied|loser-plan|visit|loser|1|planning|true|true",
            "earliest bookmark, alert on if either, one d3 alert, the most advanced state, \
             else the latest; a user with only the loser keeps everything"
        );
        // Every removed row is archived, and the totals add up.
        let archived: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM program_merge_archive WHERE loser_program_id=$1 AND winner_program_id=$2",
        )
        .bind(loser)
        .bind(winner)
        .fetch_one(&pool)
        .await
        .unwrap();
        // bookmark, subscription (the removed one, and the kept one as it was
        // before it was switched on), d3 delivery, state, preparation,
        // journey, fingerprint, and one snapshot per user with a state on both.
        assert_eq!(archived, 9);
        let after: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM application_program_snapshots WHERE program_id IN ($1,$2)",
        )
        .bind(loser)
        .bind(winner)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(before - after, 1, "one snapshot collision, archived");

        sqlx::query("DELETE FROM users WHERE id = ANY($1)")
            .bind(&users)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM application_connectors WHERE id = $1")
            .bind(winner)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("DELETE FROM programs WHERE id = ANY($1)")
            .bind(&programs)
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
    }
}
