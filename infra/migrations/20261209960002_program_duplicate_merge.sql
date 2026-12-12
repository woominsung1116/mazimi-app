-- Cross-source duplicates: user data follows the row that stays listed.
--
-- The worker groups one service published by two sources (온통청년 and
-- 보조금24, 복지로 and either) and retires the losing row (is_active = false,
-- retirement_reason = 'duplicate', normalized_payload.duplicate_of = winner).
-- merge_program_user_data(loser, winner) moves every per-user row of the
-- loser to the winner in the same transaction:
--   * a row with no counterpart on the winner is re-pointed (program_id);
--   * where the user has a row on both, one stays on the winner and the
--     other is archived whole in program_merge_archive by the same statement
--     that removes it (exactly the removed rows are archived):
--       bookmark              the earliest saved;
--       program state         the most advanced (abandoned < interested <
--                             planning < applying < applied < waiting <
--                             received), then the latest;
--       alert subscription    the latest, switched on if either was on
--                             (both rows are archived as they were first);
--       delivered alert       one per (kind, day): never a second alert;
--       programme snapshot    a submitted one first, then the latest;
--       anything else         the latest;
--   * application submissions: finished ones (accepted, rejected,
--     cancelled, expired) move; one still in progress (queued, submitting,
--     unknown) stays on the loser, where its connector run continues, and
--     so does an accepted one where the user already has a live or accepted
--     one on the winner (one per user and programme). Neither is removed;
--   * behavior_events move, so the admin counts name the kept programme;
--     the merge's own bookmark removals record no `unsave`
--     (`mazimi.merging`, read by behavior_bookmark_event).
-- Assistant run logs (assistant_runs, assistant_tool_calls,
-- assistant_confirmations) are history and keep the id they named; the API
-- resolves a retired id to its winner (GET /api/v1/programs/{id}).
-- The two programme rows are locked first (FOR UPDATE). That holds back new
-- rows only in tables whose program_id is a foreign key to programs (the key
-- check takes KEY SHARE, which waits); each table's existing rows of the pair
-- are then locked in a fixed order before they move. A row added meanwhile
-- to a table without that key stays on the loser until the next call. The
-- function is idempotent: a second call finds nothing on the loser, and a
-- loser with no user rows returns after the lock. Locks wait at most 5 s
-- (lock_timeout); on timeout the worker's transaction fails whole and the
-- record is settled again on the next run.
--
-- Owner rule "user data is never deleted": the collision rows removed here
-- are the one reviewed exception. Each is archived whole, in the same
-- statement, before the user's other row takes its place; the archive goes
-- with the account (ON DELETE CASCADE) like the rows it came from. The
-- worker's reviewed-delete gate (storage.rs) lists this function.
--
-- User data follows the row that stays listed. When an 온통청년 ↔ 보조금24
-- winner leaves the listing (closed, under review, window over) and is still
-- the same service, the worker restores the retired row and calls this
-- function the other way (winner → restored row). A 복지로 copy that returns
-- starts with no user rows.
-- When the match breaks with the winner still listed, the moved data stays
-- on the winner and the restored row starts with none.
--
-- program_merge_archive is service-role only (RLS forced).
--
-- Rollback:
--   CREATE OR REPLACE FUNCTION behavior_bookmark_event() as in
--     20261209500001_behavior_events.sql;
--   DROP FUNCTION IF EXISTS program_duplicate_root(uuid);
--   DROP FUNCTION IF EXISTS merge_program_user_data(uuid, uuid);
--   DROP FUNCTION IF EXISTS merge_program_rows(regclass, text, text[], uuid, uuid);
--   DROP TABLE IF EXISTS program_merge_archive;
-- (moved rows stay on the winner; export program_merge_archive first if it
--  holds rows).

CREATE TABLE IF NOT EXISTS program_merge_archive (
    id                BIGSERIAL   PRIMARY KEY,
    user_id           UUID        NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    table_name        TEXT        NOT NULL CHECK (char_length(table_name) <= 63),
    loser_program_id  UUID        NOT NULL,
    winner_program_id UUID        NOT NULL,
    row_data          JSONB       NOT NULL,
    merged_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_program_merge_archive_user ON program_merge_archive (user_id);
CREATE INDEX IF NOT EXISTS idx_program_merge_archive_loser ON program_merge_archive (loser_program_id);

ALTER TABLE program_merge_archive ENABLE ROW LEVEL SECURITY;
ALTER TABLE program_merge_archive FORCE ROW LEVEL SECURITY;
REVOKE ALL ON TABLE program_merge_archive FROM PUBLIC;
DO $rls$
BEGIN
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
    REVOKE ALL ON TABLE program_merge_archive FROM anon;
  END IF;
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
    REVOKE ALL ON TABLE program_merge_archive FROM authenticated;
  END IF;
END
$rls$;
DROP POLICY IF EXISTS program_merge_archive_all_service ON program_merge_archive;
CREATE POLICY program_merge_archive_all_service ON program_merge_archive
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());

COMMENT ON TABLE program_merge_archive IS
    'Per-user rows of a duplicate programme that collided with the same user''s row on the kept programme, archived by the statement that removed them (merge_program_user_data).';

-- One keyed table: rows are unique on (user_id, program_id, extra keys).
-- `rank` is a SQL expression over the row alias `r`; of the two rows of a
-- collision the higher rank stays on the winner (NULL lowest; a tie keeps
-- the winner's row). The pair's rows are locked in (user, programme) order,
-- then one statement removes and archives the rows that do not stay.
CREATE OR REPLACE FUNCTION merge_program_rows(
    tbl regclass, rank text, extra_keys text[], loser uuid, winner uuid
) RETURNS void LANGUAGE plpgsql SET search_path = pg_catalog, public AS $fn$
DECLARE
    same text := 'w.user_id = l.user_id';
    k text;
    lr text := format('COALESCE((%s), ''-1e30''::numeric)', replace(rank, 'r.', 'l.'));
    wr text := format('COALESCE((%s), ''-1e30''::numeric)', replace(rank, 'r.', 'w.'));
BEGIN
    FOREACH k IN ARRAY extra_keys LOOP
        same := same || format(' AND w.%1$I IS NOT DISTINCT FROM l.%1$I', k);
    END LOOP;
    EXECUTE format(
        'SELECT 1 FROM %1$s WHERE program_id IN ($1, $2) ORDER BY user_id, program_id FOR UPDATE',
        tbl) USING loser, winner;
    EXECUTE format(
        'WITH pairs AS (
             SELECT CASE WHEN %3$s > %4$s THEN w.ctid ELSE l.ctid END AS gone_ctid
               FROM %1$s l JOIN %1$s w ON w.program_id = $2 AND %5$s
              WHERE l.program_id = $1),
         gone AS (
             DELETE FROM %1$s t USING pairs p WHERE t.ctid = p.gone_ctid RETURNING t.*)
         INSERT INTO program_merge_archive (user_id, table_name, loser_program_id, winner_program_id, row_data)
         SELECT g.user_id, %2$L, $1, $2, to_jsonb(g) FROM gone g',
        tbl, tbl::text, lr, wr, same) USING loser, winner;
    EXECUTE format('UPDATE %1$s SET program_id = $2 WHERE program_id = $1', tbl)
        USING loser, winner;
END
$fn$;

CREATE OR REPLACE FUNCTION merge_program_user_data(loser uuid, winner uuid)
RETURNS void LANGUAGE plpgsql SET search_path = pg_catalog, public SET lock_timeout = '5s' AS $fn$
DECLARE
    alert_on uuid[];
BEGIN
    IF loser IS NULL OR winner IS NULL OR loser = winner THEN
        RETURN;
    END IF;
    -- Holds back rows keyed to either programme (see the header).
    PERFORM 1 FROM programs WHERE id IN (loser, winner) ORDER BY id FOR UPDATE;
    -- Nothing to move: most retired copies have no user rows.
    IF NOT (EXISTS (SELECT 1 FROM user_bookmarks WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM alert_subscriptions WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM alert_deliveries WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM user_program_states WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM application_preparations WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM application_journeys WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM application_program_snapshots WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM assistant_program_fingerprints WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM user_program_state_history WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM user_document_items WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM assistant_proactive_deliveries WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM assistant_conversations WHERE context_program_id = loser)
         OR EXISTS (SELECT 1 FROM behavior_events WHERE program_id = loser)
         OR EXISTS (SELECT 1 FROM application_submissions WHERE program_id = loser)) THEN
        RETURN;
    END IF;
    PERFORM set_config('mazimi.merging', 'on', true);

    -- The earliest saved bookmark.
    PERFORM merge_program_rows('user_bookmarks',
        '-extract(epoch FROM r.created_at)', '{}', loser, winner);
    -- Users with an alert on either copy, read under the rows' lock and
    -- before either row changes.
    PERFORM 1 FROM alert_subscriptions WHERE program_id IN (loser, winner)
     ORDER BY user_id, program_id FOR UPDATE;
    SELECT array_agg(DISTINCT l.user_id) INTO alert_on
      FROM alert_subscriptions l JOIN alert_subscriptions w
        ON w.user_id = l.user_id AND w.program_id = winner
     WHERE l.program_id = loser AND (l.enabled OR w.enabled);
    PERFORM merge_program_rows('alert_subscriptions',
        'extract(epoch FROM r.updated_at)', '{}', loser, winner);
    WITH changed AS (
        UPDATE alert_subscriptions a SET enabled = true, updated_at = now()
          FROM alert_subscriptions before
         WHERE a.program_id = winner AND a.user_id = ANY (COALESCE(alert_on, '{}')) AND NOT a.enabled
           AND before.ctid = a.ctid
        RETURNING before.*)
    INSERT INTO program_merge_archive (user_id, table_name, loser_program_id, winner_program_id, row_data)
    SELECT c.user_id, 'alert_subscriptions', loser, winner, to_jsonb(c) FROM changed c;
    -- A delivery already made for that day and kind is not made twice.
    PERFORM merge_program_rows('alert_deliveries',
        'extract(epoch FROM r.created_at)', '{alert_type,alert_date}', loser, winner);
    -- The most advanced state, then the latest.
    PERFORM merge_program_rows('user_program_states',
        'array_position(ARRAY[''abandoned'',''interested'',''planning'',''applying'',''applied'',''waiting'',''received''], r.state)::numeric * 1e12 + extract(epoch FROM r.updated_at)',
        '{}', loser, winner);
    PERFORM merge_program_rows('application_preparations',
        'extract(epoch FROM r.updated_at)', '{}', loser, winner);
    PERFORM merge_program_rows('application_journeys',
        'extract(epoch FROM r.updated_at)', '{}', loser, winner);
    -- A submitted snapshot first, then the latest.
    PERFORM merge_program_rows('application_program_snapshots',
        'r.submitted::int::numeric * 1e12 + extract(epoch FROM r.captured_at)', '{}', loser, winner);
    PERFORM merge_program_rows('assistant_program_fingerprints',
        'extract(epoch FROM r.observed_at)', '{}', loser, winner);

    -- No key on the programme: re-pointed as they are.
    UPDATE user_program_state_history SET program_id = winner WHERE program_id = loser;
    UPDATE user_document_items SET program_id = winner WHERE program_id = loser;
    UPDATE assistant_proactive_deliveries SET program_id = winner WHERE program_id = loser;
    UPDATE assistant_conversations SET context_program_id = winner WHERE context_program_id = loser;
    UPDATE behavior_events SET program_id = winner WHERE program_id = loser;
    -- Finished submissions move; one in progress stays where it runs, and so
    -- does an accepted one where the user has a live or accepted one on the
    -- kept programme (one per user and programme).
    UPDATE application_submissions s SET program_id = winner
     WHERE s.program_id = loser AND s.state IN ('accepted', 'rejected', 'cancelled', 'expired')
       AND NOT (s.state = 'accepted' AND EXISTS (
           SELECT 1 FROM application_submissions w
            WHERE w.user_id = s.user_id AND w.program_id = winner
              AND w.state IN ('queued', 'submitting', 'unknown', 'accepted')));

    PERFORM set_config('mazimi.merging', 'off', true);
END
$fn$;

COMMENT ON FUNCTION merge_program_user_data(uuid, uuid) IS
    'Moves every per-user row of a duplicate programme to the kept one (migration 20261209960002). Idempotent; a removed collision row is archived by the statement that removes it.';

-- The row a retired duplicate finally points to: `duplicate_of` followed
-- while the row it names is itself a retired duplicate (at most 5 hops).
-- A row that is no retired duplicate is its own root.
CREATE OR REPLACE FUNCTION program_duplicate_root(start uuid)
RETURNS uuid LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $fn$
    WITH RECURSIVE chain(id, depth) AS (
        SELECT start, 0
        UNION ALL
        SELECT (p.normalized_payload->>'duplicate_of')::uuid, c.depth + 1
          FROM chain c JOIN programs p ON p.id = c.id
         WHERE c.depth < 5 AND NOT p.is_active AND p.retirement_reason = 'duplicate'
           AND p.normalized_payload->>'duplicate_of'
               ~* '^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$'
    )
    SELECT id FROM chain ORDER BY depth DESC LIMIT 1
$fn$;

-- A bookmark the merge removes is no unsave (20261209500001's trigger,
-- unchanged otherwise).
CREATE OR REPLACE FUNCTION behavior_bookmark_event() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    IF current_setting('mazimi.merging', true) = 'on' THEN
        RETURN NULL;
    END IF;
    IF TG_OP = 'INSERT' THEN
        PERFORM record_behavior_event(NEW.user_id, 'save', NEW.program_id, NULL);
    ELSIF EXISTS (SELECT 1 FROM users WHERE id = OLD.user_id)
          AND EXISTS (SELECT 1 FROM programs WHERE id = OLD.program_id) THEN
        PERFORM record_behavior_event(OLD.user_id, 'unsave', OLD.program_id, NULL);
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION behavior_bookmark_event() FROM PUBLIC;

-- Worker only: no client role may call these functions.
REVOKE ALL ON FUNCTION merge_program_rows(regclass, text, text[], uuid, uuid) FROM PUBLIC;
REVOKE ALL ON FUNCTION merge_program_user_data(uuid, uuid) FROM PUBLIC;
REVOKE ALL ON FUNCTION program_duplicate_root(uuid) FROM PUBLIC;
DO $grants$
BEGIN
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
    REVOKE ALL ON FUNCTION merge_program_rows(regclass, text, text[], uuid, uuid) FROM anon;
    REVOKE ALL ON FUNCTION merge_program_user_data(uuid, uuid) FROM anon;
    REVOKE ALL ON FUNCTION program_duplicate_root(uuid) FROM anon;
  END IF;
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
    REVOKE ALL ON FUNCTION merge_program_rows(regclass, text, text[], uuid, uuid) FROM authenticated;
    REVOKE ALL ON FUNCTION merge_program_user_data(uuid, uuid) FROM authenticated;
    REVOKE ALL ON FUNCTION program_duplicate_root(uuid) FROM authenticated;
  END IF;
END
$grants$;
