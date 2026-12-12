//! How useful a programme is to a general viewer, as one number: the
//! tie-break of the catalogue sorts and one term of the recommendation
//! ranking.
//!
//! Design. A list sorted by deadline or amount alone puts whatever happens to
//! close first on top, however few people it is for. This module orders such
//! ties by signals the catalogue already stores; it reads no programme text
//! and has no word list:
//! - Reach: the view count the source itself publishes with the record
//!   ([`VIEW_COUNT_KEYS`]), as the row's percentile among the current rows of
//!   its own source and scope (nationwide, or one sido), so a source with
//!   larger counts or a sido with more viewers does not outrank the others.
//!   Stored in `program_reach` by [`refresh_reach`] in steps of
//!   [`REACH_STEP`], so the daily drift of the counts rarely changes a
//!   stored value (and with it the recommendation cache's generation). A
//!   row of several sidos, and one with too few peers ([`MIN_PEERS`]), has
//!   no percentile and sits in the middle.
//! - Field: the stored field category ([`crate::categories::FIELDS`]); the
//!   fields every young adult deals with (housing, work, study, money) count
//!   above the catch-all ones ([`FIELD_POINTS`]).
//!
//! [`score`] is their sum, 0–100, the same for every viewer; [`score_sql`]
//! is the same formula over stored columns (tested equal). Whether a row is
//! reserved for a group this viewer has not declared is the viewer's side of
//! the order and is not part of the score: the recommendation list reads it
//! from the row's remaining checks, the catalogue list from the stored
//! youth_fit tier.
//!
//! Ordering only: nothing here hides a programme, decides eligibility or
//! changes a card's status. Benefit amounts and our own saves and views are
//! not inputs: the amount is already a term of the ranking score
//! ([`crate::rule_engine::RankWeights::benefit`]) and of the amount sort, and
//! our own counts are too few to rank by.

/// Points of the most viewed row of its source and scope.
pub const REACH_MAX: i32 = 60;

/// Points of a row whose source publishes no view count: the middle.
pub const REACH_UNKNOWN: i32 = REACH_MAX / 2;

/// Points of each field category. Every code of
/// [`crate::categories::FIELDS`] is listed (tested).
pub const FIELD_POINTS: [(&str, i32); 6] = [
    ("housing", 40),
    ("employment", 40),
    ("education", 40),
    ("finance", 40),
    ("living", 25),
    ("welfare", 10),
];

/// Points of a row with no stored field.
pub const FIELD_UNKNOWN: i32 = 20;

/// The highest [`score`].
pub const MAX_SCORE: i32 = 100;

/// The usefulness of a row, 0–[`MAX_SCORE`]. `reach`: its stored percentile
/// (0–100), `None` when its source publishes no count. `field`: its stored
/// field category.
pub fn score(reach: Option<i16>, field: Option<&str>) -> i32 {
    let reach = reach.map_or(REACH_UNKNOWN, |percentile| {
        i32::from(percentile.clamp(0, 100)) * REACH_MAX / 100
    });
    let field = field
        .and_then(|code| FIELD_POINTS.iter().find(|(c, _)| *c == code))
        .map_or(FIELD_UNKNOWN, |(_, points)| *points);
    reach + field
}

/// [`score`] in SQL over a percentile expression (0–100 or NULL, as
/// `program_reach.percentile` is constrained) and a field expression.
pub fn score_sql(reach_expr: &str, field_expr: &str) -> String {
    let fields: String = FIELD_POINTS
        .iter()
        .map(|(code, points)| format!("WHEN '{code}' THEN {points} "))
        .collect();
    format!(
        "(COALESCE(({reach_expr})::int * {REACH_MAX} / 100, {REACH_UNKNOWN}) \
          + CASE {field_expr} {fields}ELSE {FIELD_UNKNOWN} END)"
    )
}

/// The stored reach percentile of the programme `id_expr` (NULL = none),
/// as a scalar subquery: for a query that reads one column per row.
pub fn reach_sql(id_expr: &str) -> String {
    format!("(SELECT reach.percentile FROM program_reach reach WHERE reach.program_id = {id_expr})")
}

/// The join that puts the stored reach of each row of `alias` at
/// `reach.percentile`, for a list ordered by [`joined_score_sql`].
pub fn reach_join_sql(alias: &str) -> String {
    format!("LEFT JOIN program_reach reach ON reach.program_id = {alias}.id")
}

/// [`score_sql`] of the row `alias` of `current_programs` (or `programs`)
/// in a query that carries [`reach_join_sql`].
pub fn joined_score_sql(alias: &str) -> String {
    score_sql("reach.percentile", &crate::categories::field_sql(alias))
}

/// The raw-payload key of each source's own view count.
pub const VIEW_COUNT_KEYS: [(&str, &str); 4] = [
    ("youth_center", "inqCnt"),
    ("gov_benefits", "조회수"),
    ("local_welfare", "inqNum"),
    ("national_welfare", "inqNum"),
];

/// A source and scope with fewer counted rows than this has no percentile:
/// a rank among a handful of rows says nothing.
pub const MIN_PEERS: i64 = 20;

/// The step stored percentiles are rounded to (0, 10, … 100).
pub const REACH_STEP: i32 = 10;

/// What one [`refresh_reach`] wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReachRefresh {
    /// Rows inserted or whose percentile changed.
    pub written: i64,
    /// Rows removed: the programme is no longer current or lost its count.
    pub removed: i64,
}

/// Recompute `program_reach` over the current catalogue in one statement:
/// each counted row's percentile among the rows of its source and scope,
/// rounded to [`REACH_STEP`]. The scope is the whole country for a
/// nationwide row and the sido for a row of one sido; a row of several
/// sidos, or of an unresolved region, has none. Only rows whose stored
/// value changed are written. Reads `current_programs`
/// and writes the side table only, so it never holds a lock on a programme
/// row.
pub async fn refresh_reach(conn: &mut sqlx::PgConnection) -> sqlx::Result<ReachRefresh> {
    let count_keys: String = VIEW_COUNT_KEYS
        .iter()
        .map(|(source, key)| format!("WHEN '{source}' THEN raw_payload->>'{key}' "))
        .collect();
    let sql = format!(
        "WITH read AS (
             SELECT id, source_type,
                    CASE WHEN regions IS NULL OR cardinality(regions) = 0
                              OR cardinality(regions) >= {sidos} THEN ''
                         WHEN cardinality(regions) = 1 AND regions[1] <> 'unknown'
                              THEN regions[1]
                    END AS scope,
                    btrim(CASE source_type {count_keys}END) AS raw_count
             FROM current_programs
         ), counted AS (
             SELECT id, source_type, scope, raw_count::bigint AS views
             FROM read WHERE scope IS NOT NULL AND raw_count ~ '^[0-9]{{1,15}}$'
         ), ranked AS (
             SELECT id,
                    (round({steps} * percent_rank() OVER (
                        PARTITION BY source_type, scope ORDER BY views))
                     * {REACH_STEP})::smallint AS percentile,
                    count(*) OVER (PARTITION BY source_type, scope) AS peers
             FROM counted
         ), kept AS (
             SELECT id, percentile FROM ranked WHERE peers >= {MIN_PEERS}
         ), written AS (
             INSERT INTO program_reach (program_id, percentile)
             SELECT id, percentile FROM kept
             ON CONFLICT (program_id) DO UPDATE
                 SET percentile = EXCLUDED.percentile, computed_at = now()
                 WHERE program_reach.percentile IS DISTINCT FROM EXCLUDED.percentile
             RETURNING 1
         ), removed AS (
             DELETE FROM program_reach gone
             WHERE NOT EXISTS (SELECT 1 FROM kept WHERE kept.id = gone.program_id)
             RETURNING 1
         )
         SELECT (SELECT count(*) FROM written), (SELECT count(*) FROM removed)",
        sidos = crate::structural::SIDO_COUNT,
        steps = 100 / REACH_STEP,
    );
    let (written, removed): (i64, i64) = sqlx::query_as(&sql).fetch_one(conn).await?;
    Ok(ReachRefresh { written, removed })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_field_category_has_points_and_the_score_stays_in_range() {
        for (code, _) in crate::categories::FIELDS {
            assert!(
                FIELD_POINTS.iter().any(|(c, _)| *c == code),
                "{code} has no usefulness points"
            );
        }
        assert_eq!(FIELD_POINTS.len(), crate::categories::FIELDS.len());
        let top = FIELD_POINTS.iter().map(|(_, p)| *p).max().unwrap();
        assert_eq!(REACH_MAX + top, MAX_SCORE);
        assert_eq!(score(Some(100), Some("housing")), MAX_SCORE);
        assert_eq!(score(Some(0), Some("welfare")), 10);
        assert_eq!(score(None, None), REACH_UNKNOWN + FIELD_UNKNOWN);
        // Out-of-range input never leaves the range.
        assert_eq!(score(Some(900), Some("housing")), MAX_SCORE);
        assert_eq!(score(Some(-5), Some("x")), FIELD_UNKNOWN);
    }

    /// A widely viewed everyday benefit is above a little viewed welfare row
    /// whatever else ties; a row with no count sits in the middle.
    #[test]
    fn reach_and_field_order_the_rows() {
        let rent = score(Some(92), Some("housing"));
        let crisis = score(Some(45), Some("welfare"));
        let uncounted = score(None, Some("welfare"));
        assert!(rent > crisis + 40, "{rent} vs {crisis}");
        assert!(score(Some(80), Some("welfare")) > uncounted);
        assert!(uncounted > score(Some(10), Some("welfare")));
    }

    #[test]
    fn the_sql_formula_names_every_field_and_reads_the_side_table() {
        let sql = joined_score_sql("programs");
        for (code, points) in FIELD_POINTS {
            assert!(
                sql.contains(&format!("WHEN '{code}' THEN {points}")),
                "{sql}"
            );
        }
        assert!(sql.contains("reach.percentile"));
        assert!(reach_join_sql("programs").contains("program_reach reach"));
        assert!(sql.contains("programs.field_category"));
    }
}
