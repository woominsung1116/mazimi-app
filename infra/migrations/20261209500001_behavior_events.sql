-- Behaviour events: what members do in the app, counted for the service's own
-- improvement (funnel, D7/D30 retention, search failures, outbound clicks).
--
-- Three tables:
-- - behavior_pseudonyms: member id -> random pseudonym. Raw events carry
--   only the pseudonym. The mapping goes with the account (ON DELETE
--   CASCADE), and with it every raw event of that member (pseudonymous data
--   is still personal data; deleting the link alone would not anonymise it).
-- - behavior_events: raw member events, kept 36 months (rolling, worker
--   privacy_retention). No search text, chat text, income or document content:
--   attrs holds only short lowercase tokens the API allowlists per event type.
-- - behavior_daily_counts: per-day counts (KST day) by event type, audience,
--   source and one normalized dimension. Member rows are rebuilt by the
--   worker from raw events; anonymous rows are incremented by the
--   non-member endpoint, which stores no identifier of the person or device.
--   Shown with 1-4 as "<5" and every other count rounded to a multiple of 5.
--   Dimensions are server code lists (mazimi_core::behavior), never client
--   text.
-- - behavior_anonymous_receipts: event ids already counted from non-members,
--   so a retried batch is not counted twice. Only the random event id and
--   the arrival time; deleted after 8 days.
--
-- Server-truth events (signup, save, unsave, self_reported_applied,
-- benefit_result) are written by triggers below, so every write path (route,
-- assistant confirmation, older endpoints) records them once. A row removed by
-- an account or programme deletion records nothing.
--
-- Service role only (RLS forced, client roles revoked).
--
-- Rollback: DROP TRIGGER behavior_signup ON users; DROP TRIGGER
--   behavior_bookmark ON user_bookmarks; DROP TRIGGER behavior_program_state
--   ON user_program_states; DROP FUNCTION behavior_signup_event(),
--   behavior_bookmark_event(), behavior_program_state_event(),
--   record_behavior_event(uuid,text,uuid,jsonb), behavior_pseudo_id(uuid);
--   DROP TABLE behavior_anonymous_receipts, behavior_counts_state, behavior_daily_counts,
--   behavior_events, behavior_pseudonyms; (deploy the previous API first: the
--   event routes write these tables).

CREATE TABLE IF NOT EXISTS behavior_pseudonyms (
    user_id    UUID        PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    pseudo_id  UUID        NOT NULL UNIQUE DEFAULT gen_random_uuid(),
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS behavior_events (
    event_id    UUID        PRIMARY KEY,
    pseudo_id   UUID        NOT NULL REFERENCES behavior_pseudonyms(pseudo_id) ON DELETE CASCADE,
    event_type  TEXT        NOT NULL CHECK (event_type IN (
        'signup', 'app_open', 'detail_view', 'search', 'search_failed',
        'save', 'unsave', 'outbound_click', 'apply_assistant_started',
        'documents_step_reached', 'notification_open',
        'self_reported_applied', 'benefit_result',
        -- Reserved, no UI yet (the API refuses them).
        'brand_favorite', 'brand_unfavorite', 'dismiss')),
    source      TEXT        NULL CHECK (source IN (
        'home', 'explore', 'search', 'recommendation', 'notification',
        'assistant', 'share', 'saved', 'detail', 'compare',
        'apply_assistant', 'journey', 'vault', 'form', 'other')),
    program_id  UUID        NULL REFERENCES programs(id) ON DELETE SET NULL,
    brand_id    UUID        NULL REFERENCES brands(id) ON DELETE SET NULL,
    attrs       JSONB       NOT NULL DEFAULT '{}'::jsonb
                CHECK (jsonb_typeof(attrs) = 'object' AND octet_length(attrs::text) <= 512),
    occurred_at TIMESTAMPTZ NOT NULL,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- occurred_at: retention and the worker's day rebuild; (event_type,
-- occurred_at): the admin funnel, signup cohorts and per-type members;
-- (pseudo_id, occurred_at): a cohort member's later activity; (pseudo_id,
-- received_at): the per-member hourly cap; received_at: whether anything
-- arrived since the last rebuild.
CREATE INDEX IF NOT EXISTS idx_behavior_events_occurred ON behavior_events (occurred_at);
CREATE INDEX IF NOT EXISTS idx_behavior_events_type_occurred ON behavior_events (event_type, occurred_at);
CREATE INDEX IF NOT EXISTS idx_behavior_events_pseudo_occurred ON behavior_events (pseudo_id, occurred_at);
CREATE INDEX IF NOT EXISTS idx_behavior_events_pseudo ON behavior_events (pseudo_id, received_at);
CREATE INDEX IF NOT EXISTS idx_behavior_events_received ON behavior_events (received_at);
CREATE INDEX IF NOT EXISTS idx_behavior_events_program ON behavior_events (program_id) WHERE program_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_behavior_events_brand ON behavior_events (brand_id) WHERE brand_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS behavior_daily_counts (
    day        DATE   NOT NULL,
    event_type TEXT   NOT NULL CHECK (char_length(event_type) <= 40),
    audience   TEXT   NOT NULL CHECK (audience IN ('member', 'anonymous')),
    source     TEXT   NOT NULL DEFAULT '' CHECK (char_length(source) <= 40),
    dimension  TEXT   NOT NULL DEFAULT '' CHECK (char_length(dimension) <= 40),
    events     BIGINT NOT NULL CHECK (events >= 0),
    -- Distinct members that day; NULL for non-members (nothing to count by).
    users      BIGINT NULL CHECK (users >= 0),
    PRIMARY KEY (day, event_type, audience, source, dimension)
);

-- When the worker last rebuilt member counts; a run with nothing received
-- since then is skipped. One row.
CREATE TABLE IF NOT EXISTS behavior_counts_state (
    id            BOOLEAN     PRIMARY KEY DEFAULT true CHECK (id),
    last_run_at   TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS behavior_anonymous_receipts (
    event_id    UUID        PRIMARY KEY,
    received_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_behavior_anonymous_receipts_received ON behavior_anonymous_receipts (received_at);

DO $access$
DECLARE
  t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['behavior_pseudonyms','behavior_events','behavior_daily_counts','behavior_counts_state','behavior_anonymous_receipts'] LOOP
    EXECUTE format('ALTER TABLE public.%I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE public.%I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('DROP POLICY IF EXISTS %I ON public.%I', t || '_all_service', t);
    EXECUTE format('CREATE POLICY %I ON public.%I FOR ALL USING (is_service_role()) WITH CHECK (is_service_role())',
                   t || '_all_service', t);
    EXECUTE format('REVOKE ALL ON TABLE public.%I FROM PUBLIC', t);
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
      EXECUTE format('REVOKE ALL ON TABLE public.%I FROM anon', t);
    END IF;
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
      EXECUTE format('REVOKE ALL ON TABLE public.%I FROM authenticated', t);
    END IF;
  END LOOP;
END
$access$;

-- The member's pseudonym, created on first use. NULL when the account does not
-- exist (any more): nothing is recorded for it.
CREATE OR REPLACE FUNCTION behavior_pseudo_id(p_user UUID) RETURNS UUID
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    v UUID;
BEGIN
    SELECT pseudo_id INTO v FROM behavior_pseudonyms WHERE user_id = p_user;
    IF v IS NOT NULL THEN
        RETURN v;
    END IF;
    INSERT INTO behavior_pseudonyms (user_id)
    SELECT id FROM users WHERE id = p_user
    ON CONFLICT (user_id) DO NOTHING
    RETURNING pseudo_id INTO v;
    IF v IS NULL THEN
        SELECT pseudo_id INTO v FROM behavior_pseudonyms WHERE user_id = p_user;
    END IF;
    RETURN v;
END $$;

-- One server-recorded event. An unknown programme id is stored as NULL.
-- Statistics never block the write that triggered them: any failure here is
-- rolled back to this block and reported as a warning, and the signup, save
-- or status change goes on.
CREATE OR REPLACE FUNCTION record_behavior_event(p_user UUID, p_type TEXT, p_program UUID, p_attrs JSONB)
    RETURNS VOID
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    v UUID;
BEGIN
    v := behavior_pseudo_id(p_user);
    IF v IS NULL THEN
        RETURN;
    END IF;
    INSERT INTO behavior_events (event_id, pseudo_id, event_type, program_id, attrs, occurred_at)
    VALUES (gen_random_uuid(), v, p_type,
            (SELECT id FROM programs WHERE id = p_program),
            COALESCE(p_attrs, '{}'::jsonb), now());
EXCEPTION WHEN OTHERS THEN
    RAISE WARNING 'behavior event % not recorded: %', p_type, SQLSTATE;
END $$;

CREATE OR REPLACE FUNCTION behavior_signup_event() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    PERFORM record_behavior_event(NEW.id, 'signup', NULL, NULL);
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS behavior_signup ON users;
CREATE TRIGGER behavior_signup AFTER INSERT ON users
    FOR EACH ROW EXECUTE FUNCTION behavior_signup_event();

-- save / unsave. A bookmark removed because its account or programme is being
-- deleted is not an unsave: the parent row is already gone when the cascade
-- reaches here, so nothing is recorded.
CREATE OR REPLACE FUNCTION behavior_bookmark_event() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        PERFORM record_behavior_event(NEW.user_id, 'save', NEW.program_id, NULL);
    ELSIF EXISTS (SELECT 1 FROM users WHERE id = OLD.user_id)
          AND EXISTS (SELECT 1 FROM programs WHERE id = OLD.program_id) THEN
        PERFORM record_behavior_event(OLD.user_id, 'unsave', OLD.program_id, NULL);
    END IF;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS behavior_bookmark ON user_bookmarks;
CREATE TRIGGER behavior_bookmark AFTER INSERT OR DELETE ON user_bookmarks
    FOR EACH ROW EXECUTE FUNCTION behavior_bookmark_event();

-- The member's own report (journey report or status change): first entry
-- into applied/waiting/received is self_reported_applied; entering received
-- is benefit_result. A self-report, never a verified application.
CREATE OR REPLACE FUNCTION behavior_program_state_event() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    was_settled BOOLEAN := TG_OP = 'UPDATE' AND OLD.state IN ('applied', 'waiting', 'received');
BEGIN
    IF NEW.state IN ('applied', 'waiting', 'received') AND NOT was_settled THEN
        PERFORM record_behavior_event(NEW.user_id, 'self_reported_applied', NEW.program_id, NULL);
    END IF;
    IF NEW.state = 'received' AND (TG_OP = 'INSERT' OR OLD.state IS DISTINCT FROM 'received') THEN
        PERFORM record_behavior_event(NEW.user_id, 'benefit_result', NEW.program_id,
                                      '{"result":"received"}'::jsonb);
    END IF;
    RETURN NULL;
END $$;
DROP TRIGGER IF EXISTS behavior_program_state ON user_program_states;
CREATE TRIGGER behavior_program_state AFTER INSERT OR UPDATE OF state ON user_program_states
    FOR EACH ROW EXECUTE FUNCTION behavior_program_state_event();

REVOKE ALL ON FUNCTION behavior_pseudo_id(UUID) FROM PUBLIC;
REVOKE ALL ON FUNCTION record_behavior_event(UUID, TEXT, UUID, JSONB) FROM PUBLIC;
REVOKE ALL ON FUNCTION behavior_signup_event() FROM PUBLIC;
REVOKE ALL ON FUNCTION behavior_bookmark_event() FROM PUBLIC;
REVOKE ALL ON FUNCTION behavior_program_state_event() FROM PUBLIC;

COMMENT ON TABLE behavior_pseudonyms IS
    'Member id -> random pseudonym for behavior_events. Deleted with the account, and with it the member''s raw events.';
COMMENT ON TABLE behavior_events IS
    'Raw member behaviour events by pseudonym, no free text. Kept 36 months, then deleted by the worker.';
COMMENT ON TABLE behavior_daily_counts IS
    'Daily event counts (KST). Member rows rebuilt by the worker; non-member rows counted without identifiers. Show with small-cell suppression.';
COMMENT ON TABLE behavior_counts_state IS
    'When the worker last rebuilt member daily counts (skip when nothing arrived since).';
COMMENT ON TABLE behavior_anonymous_receipts IS
    'Random event ids of counted non-member events (retry dedupe only). Deleted after 8 days.';
