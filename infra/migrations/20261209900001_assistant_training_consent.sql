-- AI 비서 대화 학습 동의 (policy decision 2026-12-09 §3): explicit opt-in,
-- default not consented. Account-level, one row per user once they choose.
--
-- status:
--   granted   허용하기 (popup or settings). Runs created at or after
--             granted_at may be used to retrain the assistant's models.
--   denied    허용하지 않기. Never asked again.
--   deferred  나중에 결정하기 or closing the popup. Asked again on the first
--             assistant entry three months after deferred_at.
--   withdrawn turned off in settings after a grant. Never asked again.
-- No row: undecided, asked on the first assistant entry.
--
-- text_version is the version of the consent text the user saw. A material
-- change of purpose or scope bumps assistant_training_consent_version() in a
-- new migration: a grant on an older version is then outside the new scope
-- (excluded from training below) and the user is asked again.
--
-- Training data is read only through assistant_training_runs: runs of users
-- whose current state is granted on the current text version, created at or
-- after that grant. Not consented, deferred, denied, withdrawn, older-version
-- and pre-grant runs never appear in it. The export (api::training_export,
-- the agent-usage-export binary behind scripts/agent-usage-export.sh) reads
-- this view, not assistant_runs, and masks what it prints.
--
-- History: every insert and change of the state row is copied to
-- assistant_training_consent_history by trigger (proof of who chose what,
-- when, on which text). It cannot be updated, and a row is deleted only with
-- its account (ON DELETE CASCADE).
--
-- Both tables: RLS forced, service-role policy only, client roles revoked.
--
-- Rollback: DROP VIEW assistant_training_runs; DROP TABLE
--   assistant_training_consent_history, assistant_training_consents;
--   DROP FUNCTION assistant_training_consent_log(),
--   assistant_training_consent_history_guard(),
--   assistant_training_consent_version(); (deploy the previous API image
--   and export script first: both read these).

CREATE FUNCTION assistant_training_consent_version() RETURNS INTEGER
    LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$ SELECT 1 $$;

CREATE TABLE assistant_training_consents (
    user_id      UUID        PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    status       TEXT        NOT NULL CHECK (status IN ('granted', 'denied', 'deferred', 'withdrawn')),
    text_version INTEGER     NOT NULL CHECK (text_version >= 1),
    source       TEXT        NOT NULL CHECK (source IN ('popup', 'settings')),
    decided_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    granted_at   TIMESTAMPTZ NULL,
    deferred_at  TIMESTAMPTZ NULL,
    CHECK ((status = 'granted') = (granted_at IS NOT NULL)),
    CHECK ((status = 'deferred') = (deferred_at IS NOT NULL))
);

CREATE TABLE assistant_training_consent_history (
    id           BIGSERIAL   PRIMARY KEY,
    user_id      UUID        NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    status       TEXT        NOT NULL CHECK (status IN ('granted', 'denied', 'deferred', 'withdrawn')),
    text_version INTEGER     NOT NULL CHECK (text_version >= 1),
    source       TEXT        NOT NULL CHECK (source IN ('popup', 'settings')),
    decided_at   TIMESTAMPTZ NOT NULL
);
CREATE INDEX assistant_training_consent_history_user
    ON assistant_training_consent_history (user_id, decided_at);

CREATE FUNCTION assistant_training_consent_log() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    INSERT INTO assistant_training_consent_history(user_id, status, text_version, source, decided_at)
    VALUES (NEW.user_id, NEW.status, NEW.text_version, NEW.source, NEW.decided_at);
    RETURN NEW;
END $$;
CREATE TRIGGER assistant_training_consents_history
    AFTER INSERT OR UPDATE ON assistant_training_consents
    FOR EACH ROW EXECUTE FUNCTION assistant_training_consent_log();
REVOKE ALL ON FUNCTION assistant_training_consent_log() FROM PUBLIC;

-- Append-only: no update ever; a delete only once the account is gone (the
-- ON DELETE CASCADE from users).
CREATE FUNCTION assistant_training_consent_history_guard() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    IF TG_OP = 'DELETE' AND NOT EXISTS (SELECT 1 FROM users WHERE id = OLD.user_id) THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'assistant_training_consent_history is append-only';
END $$;
CREATE TRIGGER assistant_training_consent_history_no_mutation
    BEFORE UPDATE OR DELETE ON assistant_training_consent_history
    FOR EACH ROW EXECUTE FUNCTION assistant_training_consent_history_guard();
REVOKE ALL ON FUNCTION assistant_training_consent_history_guard() FROM PUBLIC;

CREATE VIEW assistant_training_runs WITH (security_invoker = true) AS
SELECT r.id, r.user_id, r.created_at, r.context_program_id, r.selected_program_ids,
       r.planner, r.goal_kind, r.model, r.prompt_version, r.status, r.error_code,
       r.latency_ms, r.plan
FROM assistant_runs r
JOIN assistant_training_consents c ON c.user_id = r.user_id
WHERE c.status = 'granted'
  AND c.text_version >= assistant_training_consent_version()
  AND r.created_at >= c.granted_at;

DO $access$
DECLARE
  t text;
  client_role text;
BEGIN
  FOREACH t IN ARRAY ARRAY['assistant_training_consents','assistant_training_consent_history'] LOOP
    EXECUTE format('ALTER TABLE public.%I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE public.%I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('CREATE POLICY %I ON public.%I FOR ALL USING (is_service_role()) WITH CHECK (is_service_role())',
                   t || '_service', t);
  END LOOP;
  FOREACH t IN ARRAY ARRAY['assistant_training_consents','assistant_training_consent_history','assistant_training_runs'] LOOP
    EXECUTE format('REVOKE ALL ON TABLE public.%I FROM PUBLIC', t);
    FOREACH client_role IN ARRAY ARRAY['anon','authenticated'] LOOP
      IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
        EXECUTE format('REVOKE ALL ON TABLE public.%I FROM %I', t, client_role);
      END IF;
    END LOOP;
  END LOOP;
  FOREACH client_role IN ARRAY ARRAY['anon','authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON SEQUENCE public.assistant_training_consent_history_id_seq FROM %I', client_role);
    END IF;
  END LOOP;
END $access$;

COMMENT ON TABLE assistant_training_consents IS
    'AI 비서 대화 학습 동의, one row per account (granted/denied/deferred/withdrawn). Deleted with the account.';
COMMENT ON TABLE assistant_training_consent_history IS
    'Append-only copy of every assistant_training_consents change. Deleted only with the account.';
COMMENT ON VIEW assistant_training_runs IS
    'The only assistant runs that may be exported for training: granted on the current text version, created at or after the grant.';
