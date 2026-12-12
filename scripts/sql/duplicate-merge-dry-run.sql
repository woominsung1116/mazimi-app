-- Read-only dry run of the 온통청년 ↔ 보조금24 duplicate merge
-- (migration 20261212100002, worker `settle_service_pair`).
--
-- One SELECT, nothing written. It lists the pairs the next youth_center /
-- gov_benefits runs would group, the row that would stay, the row that would
-- be retired, and per table how many of the retired row's user rows would
-- move to the kept row and how many would collide (the user already has a
-- row on the kept one: one stays, the other is archived in
-- program_merge_archive). Run it in the Supabase SQL editor or with
-- `psql -X -f`; to be sure nothing can write, run it inside
-- `BEGIN TRANSACTION READ ONLY; … ROLLBACK;`.
--
-- MERGING IS OFF in this release (worker SERVICE_PAIR_MERGE_ENABLED = false):
-- no 온통청년 ↔ 보조금24 pair is grouped, no row is retired and no user row
-- moves. Every pair listed below, `merges` included, is what the worker
-- would do with merging turned on; it is kept to review that before turning
-- it on.
--
-- Title matching is off in the worker (TITLE_MERGE_ENABLED = false): only
-- identity pairs (the application link names the 서비스ID) group. A pair
-- found only through a reference link is listed with match = 'cited' and
-- merges nothing (kept/retired and user_rows are what would happen with
-- title merging on). Title-only pairs are not listed (`levels` keeps
-- link rows). The title rules below are kept for turning it back on.
--
-- The worker's own matcher is authoritative; this SQL mirrors it:
--   * identity: the 온통청년 application link (aplyUrlAddr) names the
--     보조금24 서비스ID (gov.kr …/dtlEx/{id} or ?svcId={id}); cited: a
--     reference link (refUrlAddr1/2) names it and a jurisdiction prefix or
--     the same title key agrees (listed, merges nothing); a record linking
--     two services, or a 서비스ID linked by two 온통청년 rows, is neither;
--   * otherwise the same title key, one jurisdiction a prefix of the other,
--     and one exact scope (nationwide, or the same 시·군·구 list);
--   * the same resolved regions on both, none unknown; two candidates at the
--     same level match nothing. An identity match found from either side
--     groups the pair; a title match must be the only one from both sides
--     (two 온통청년 rows of one name and scope against one 보조금24 row, or
--     the mirror, group nothing);
--   * both rows visible (not closed or under review, window open): a pair
--     with a hidden side is left alone.
-- Not covered: 복지로 (national_welfare, local_welfare) copies retired behind
-- an 온통청년 or 보조금24 row; this lists the 온통청년 ↔ 보조금24 pairs only.
-- Not mirrored: the worker also drops 보조금24 rows that are out of the
-- individual-applicant scope before matching, so this list can hold a few
-- pairs the worker skips, never fewer.
--
-- Runs before or after the deploy that adds behavior_events and
-- withheld_program_sources: a missing table reads as empty (behavior_events
-- shows null).
--
-- kept: structured conditions (eligibility_rules), then a direct application
-- link, decide; otherwise a pair already settled stays as it is; a new pair
-- goes to the fresher source_verified_at, then 보조금24, then the lower id.
WITH
-- Sources withheld from the listing (none when the table does not exist).
withheld AS (
    SELECT x.source_type
      FROM xmltable('/table/row' PASSING query_to_xml(
               CASE WHEN to_regclass('public.withheld_program_sources') IS NULL
                    THEN 'SELECT NULL::text AS source_type WHERE false'
                    ELSE 'SELECT source_type FROM withheld_program_sources' END,
               false, false, '')
             COLUMNS source_type text) x
),
-- Row visibility as the worker reads it (`canonical::load_facts`).
rows AS (
    SELECT p.id, p.source_type, p.title, p.provider_name, p.raw_payload,
           p.regions, p.region_districts, p.source_verified_at, p.normalized_payload,
           p.is_active, p.retirement_reason,
           EXISTS (SELECT 1 FROM eligibility_rules r WHERE r.program_id = p.id) AS structured,
           EXISTS (SELECT 1 FROM program_apply_link_scans s
                    WHERE s.program_id = p.id AND s.outcome = 'verified')
             OR EXISTS (SELECT 1 FROM program_link_selections l
                         WHERE l.program_id = p.id AND l.state = 'selected'
                           AND l.selected_id IS NOT NULL) AS direct_link,
           -- cross_source_title_key: no parentheses, no 4-digit year (+년),
           -- no spaces or . - / : ~ , then one trailing generic word.
           regexp_replace(
               regexp_replace(
                   regexp_replace(
                       regexp_replace(p.title, '\([^)]*\)', '', 'g'),
                       '(^|[^0-9])[0-9]{4}(?![0-9])년?', '\1', 'g'),
                   '[[:space:].\-/:~,]', '', 'g'),
               '^(.{3,}?)(사업|안내|서비스|제도)$', '\1') AS title_key
      FROM programs p
     WHERE p.source_type IN ('youth_center', 'gov_benefits')
       AND p.source_id IS NOT NULL
       AND (p.is_active OR p.retirement_reason = 'duplicate')
       AND p.program_status NOT IN ('closed', 'review_required')
       AND (LEAST(p.benefit_valid_until, p.deadline_at, p.application_end_at) IS NULL
            OR LEAST(p.benefit_valid_until, p.deadline_at, p.application_end_at) > now())
       AND NOT EXISTS (SELECT 1 FROM withheld w WHERE w.source_type = p.source_type)
),
-- 서비스IDs an 온통청년 payload links to, per link field.
links AS (
    SELECT p.id, f.field,
           COALESCE((regexp_match(f.url, '^https?://([a-z0-9-]+\.)*gov\.kr/(?:[^?#]*/)?dtlEx/([A-Za-z0-9-]{6,40})(?:[/?#]|$)', 'i'))[2],
                    (regexp_match(f.url, '^https?://([a-z0-9-]+\.)*gov\.kr/[^#]*[?&]svcId=([A-Za-z0-9-]{6,40})(?:[&#]|$)', 'i'))[2]) AS sid
      FROM programs p
     CROSS JOIN LATERAL (VALUES ('aplyUrlAddr', p.raw_payload->>'aplyUrlAddr'),
                                ('refUrlAddr1', p.raw_payload->>'refUrlAddr1'),
                                ('refUrlAddr2', p.raw_payload->>'refUrlAddr2')) f(field, url)
     WHERE p.source_type = 'youth_center'
       AND p.retirement_reason IS DISTINCT FROM 'source_removed'
),
bundled AS (
    SELECT sid FROM (SELECT DISTINCT id, sid FROM links WHERE sid IS NOT NULL) d
     GROUP BY sid HAVING count(*) >= 2
),
-- The one 서비스ID a youth row may be a copy of, and whether it is the
-- application link (identity) or only cited.
youth_sid AS (
    SELECT id, min(sid) AS sid,
           bool_or(field = 'aplyUrlAddr') AS applies
      FROM links WHERE sid IS NOT NULL
     GROUP BY id
    HAVING count(DISTINCT sid) = 1
),
youth AS (
    SELECT r.*, s.sid, COALESCE(s.applies, false) AS applies,
           array_remove(ARRAY[
               NULLIF(regexp_replace(COALESCE(r.provider_name, ''), '\s', '', 'g'), ''),
               NULLIF(regexp_replace(COALESCE(r.raw_payload->>'rgtrHghrkInstCdNm', ''), '\s', '', 'g'), '')
           ], NULL) AS juris
      FROM rows r
      LEFT JOIN youth_sid s ON s.id = r.id AND s.sid NOT IN (SELECT sid FROM bundled)
     WHERE r.source_type = 'youth_center'
),
gov AS (
    SELECT r.*, trim(r.raw_payload->>'서비스ID') AS sid,
           array_remove(ARRAY[NULLIF(regexp_replace(COALESCE(r.provider_name, ''), '\s', '', 'g'), '')], NULL) AS juris
      FROM rows r
     WHERE r.source_type = 'gov_benefits'
),
candidates AS (
    SELECT y.id AS youth_id, g.id AS gov_id,
           -- by_id: the application link (identity); by_ref: a reference
           -- link with the names agreeing (cited, merges nothing).
           COALESCE(y.sid = g.sid AND y.applies, false) AS by_id,
           COALESCE(y.sid = g.sid AND NOT y.applies AND (prefix OR same_title), false) AS by_ref,
           (same_title AND prefix
            AND (cardinality(COALESCE(y.regions, '{}')) = 0
                 OR (y.region_districts IS NOT NULL
                     AND (SELECT array_agg(DISTINCT d ORDER BY d) FROM unnest(y.region_districts) d)
                       = (SELECT array_agg(DISTINCT d ORDER BY d) FROM unnest(g.region_districts) d)))) AS by_title
      FROM youth y
      JOIN gov g
        ON (SELECT array_agg(DISTINCT x ORDER BY x) FROM unnest(COALESCE(y.regions, '{}')) x)
           IS NOT DISTINCT FROM
           (SELECT array_agg(DISTINCT x ORDER BY x) FROM unnest(COALESCE(g.regions, '{}')) x)
       AND NOT ('unknown' = ANY (COALESCE(y.regions, '{}')))
     CROSS JOIN LATERAL (SELECT
           EXISTS (SELECT 1 FROM unnest(y.juris) a, unnest(g.juris) b
                    WHERE char_length(a) >= 2 AND char_length(b) >= 2
                      AND (starts_with(a, b) OR starts_with(b, a))) AS prefix,
           (char_length(y.title_key) >= 3 AND y.title_key = g.title_key) AS same_title) m
),
-- A side's match: the one candidate at the first level that has any (a
-- 서비스ID link, identity or cited, else a title match). The worker checks
-- the pair from both sources' runs: a link match either side finds is
-- listed; a title match needs both sides to find only each other.
levels AS (
    SELECT c.*,
           bool_or(by_id OR by_ref) OVER (PARTITION BY youth_id) AS youth_has_id,
           bool_or(by_id OR by_ref) OVER (PARTITION BY gov_id) AS gov_has_id
      FROM candidates c
     WHERE c.by_id OR c.by_ref
),
sides AS (
    SELECT l.*,
           (by_id OR by_ref OR NOT youth_has_id)
             AND count(*) FILTER (WHERE by_id OR by_ref OR NOT youth_has_id) OVER (PARTITION BY youth_id) = 1 AS youth_side,
           (by_id OR by_ref OR NOT gov_has_id)
             AND count(*) FILTER (WHERE by_id OR by_ref OR NOT gov_has_id) OVER (PARTITION BY gov_id) = 1 AS gov_side
      FROM levels l
),
matched AS (
    SELECT * FROM sides
     WHERE ((by_id OR by_ref) AND (youth_side OR gov_side))
        OR (NOT (by_id OR by_ref) AND youth_side AND gov_side)
),
decided AS (
    SELECT m.*, y.title AS youth_title, g.title AS gov_title,
           CASE
             WHEN (y.structured, y.direct_link) <> (g.structured, g.direct_link)
               THEN CASE WHEN (y.structured, y.direct_link) > (g.structured, g.direct_link)
                         THEN y.id ELSE g.id END
             WHEN y.normalized_payload->>'duplicate_of' = g.id::text AND y.retirement_reason = 'duplicate' THEN g.id
             WHEN g.normalized_payload->>'duplicate_of' = y.id::text AND g.retirement_reason = 'duplicate' THEN y.id
             WHEN y.source_verified_at IS DISTINCT FROM g.source_verified_at
               THEN CASE WHEN g.source_verified_at IS NULL
                           OR y.source_verified_at > g.source_verified_at THEN y.id ELSE g.id END
             ELSE g.id
           END AS kept
      FROM matched m
      JOIN youth y ON y.id = m.youth_id
      JOIN gov g ON g.id = m.gov_id
),
pairs AS (
    SELECT d.*, CASE WHEN d.kept = d.youth_id THEN d.gov_id ELSE d.youth_id END AS retired
      FROM decided d
)
SELECT CASE WHEN by_id THEN 'identity' WHEN by_ref THEN 'cited' ELSE 'title' END AS match,
       by_id AS merges,
       kept,
       CASE WHEN kept = youth_id THEN youth_title ELSE gov_title END AS kept_title,
       retired,
       CASE WHEN retired = youth_id THEN youth_title ELSE gov_title END AS retired_title,
       (SELECT retirement_reason IS NOT DISTINCT FROM 'duplicate' FROM programs WHERE id = retired) AS already_retired,
       -- Per table: rows of the retired programme that move, and those that
       -- collide with the same user's row on the kept one (one archived).
       jsonb_build_object(
         'user_bookmarks', jsonb_build_object(
           'move', (SELECT count(*) FROM user_bookmarks l WHERE l.program_id = retired
                     AND NOT EXISTS (SELECT 1 FROM user_bookmarks w WHERE w.program_id = kept AND w.user_id = l.user_id)),
           'archive', (SELECT count(*) FROM user_bookmarks l JOIN user_bookmarks w
                        ON w.program_id = kept AND w.user_id = l.user_id WHERE l.program_id = retired)),
         'alert_subscriptions', jsonb_build_object(
           'move', (SELECT count(*) FROM alert_subscriptions l WHERE l.program_id = retired
                     AND NOT EXISTS (SELECT 1 FROM alert_subscriptions w WHERE w.program_id = kept AND w.user_id = l.user_id)),
           'archive', (SELECT count(*) FROM alert_subscriptions l JOIN alert_subscriptions w
                        ON w.program_id = kept AND w.user_id = l.user_id WHERE l.program_id = retired)),
         'alert_deliveries', jsonb_build_object(
           'move', (SELECT count(*) FROM alert_deliveries l WHERE l.program_id = retired
                     AND NOT EXISTS (SELECT 1 FROM alert_deliveries w WHERE w.program_id = kept AND w.user_id = l.user_id
                                       AND w.alert_type IS NOT DISTINCT FROM l.alert_type
                                       AND w.alert_date IS NOT DISTINCT FROM l.alert_date)),
           'archive', (SELECT count(*) FROM alert_deliveries l JOIN alert_deliveries w
                        ON w.program_id = kept AND w.user_id = l.user_id
                       AND w.alert_type IS NOT DISTINCT FROM l.alert_type
                       AND w.alert_date IS NOT DISTINCT FROM l.alert_date
                     WHERE l.program_id = retired)),
         'user_program_states', jsonb_build_object(
           'move', (SELECT count(*) FROM user_program_states l WHERE l.program_id = retired
                     AND NOT EXISTS (SELECT 1 FROM user_program_states w WHERE w.program_id = kept AND w.user_id = l.user_id)),
           'archive', (SELECT count(*) FROM user_program_states l JOIN user_program_states w
                        ON w.program_id = kept AND w.user_id = l.user_id WHERE l.program_id = retired)),
         'application_preparations', jsonb_build_object(
           'move', (SELECT count(*) FROM application_preparations l WHERE l.program_id = retired
                     AND NOT EXISTS (SELECT 1 FROM application_preparations w WHERE w.program_id = kept AND w.user_id = l.user_id)),
           'archive', (SELECT count(*) FROM application_preparations l JOIN application_preparations w
                        ON w.program_id = kept AND w.user_id = l.user_id WHERE l.program_id = retired)),
         'application_journeys', jsonb_build_object(
           'move', (SELECT count(*) FROM application_journeys l WHERE l.program_id = retired
                     AND NOT EXISTS (SELECT 1 FROM application_journeys w WHERE w.program_id = kept AND w.user_id = l.user_id)),
           'archive', (SELECT count(*) FROM application_journeys l JOIN application_journeys w
                        ON w.program_id = kept AND w.user_id = l.user_id WHERE l.program_id = retired)),
         'application_program_snapshots', jsonb_build_object(
           'move', (SELECT count(*) FROM application_program_snapshots l WHERE l.program_id = retired
                     AND NOT EXISTS (SELECT 1 FROM application_program_snapshots w WHERE w.program_id = kept AND w.user_id = l.user_id)),
           'archive', (SELECT count(*) FROM application_program_snapshots l JOIN application_program_snapshots w
                        ON w.program_id = kept AND w.user_id = l.user_id WHERE l.program_id = retired)),
         'assistant_program_fingerprints', jsonb_build_object(
           'move', (SELECT count(*) FROM assistant_program_fingerprints l WHERE l.program_id = retired
                     AND NOT EXISTS (SELECT 1 FROM assistant_program_fingerprints w WHERE w.program_id = kept AND w.user_id = l.user_id)),
           'archive', (SELECT count(*) FROM assistant_program_fingerprints l JOIN assistant_program_fingerprints w
                        ON w.program_id = kept AND w.user_id = l.user_id WHERE l.program_id = retired)),
         -- Re-pointed as they are (no key on the programme).
         'user_program_state_history', (SELECT count(*) FROM user_program_state_history WHERE program_id = retired),
         'user_document_items', (SELECT count(*) FROM user_document_items WHERE program_id = retired),
         'behavior_events', CASE WHEN to_regclass('public.behavior_events') IS NOT NULL THEN
             (xpath('/row/c/text()', query_to_xml(
                 format('SELECT count(*) AS c FROM behavior_events WHERE program_id = %L', retired),
                 false, true, '')))[1]::text::bigint END,
         -- Finished submissions move; in-progress ones stay on the retired row.
         'application_submissions_finished', (SELECT count(*) FROM application_submissions
                                               WHERE program_id = retired AND state IN ('accepted', 'rejected', 'cancelled', 'expired')),
         'application_submissions_staying', (SELECT count(*) FROM application_submissions
                                              WHERE program_id = retired AND state IN ('queued', 'submitting', 'unknown'))
       ) AS user_rows
  FROM pairs
 ORDER BY match, kept_title;
