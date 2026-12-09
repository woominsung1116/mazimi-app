-- Behaviour events: when collection starts, and a member's 처리 정지 요구.
--
-- 1. Collection starts at 00:00 KST on the 2026-12-09 privacy policy's
--    시행일, which first discloses it (mazimi_core::privacy_policy::
--    BEHAVIOR_EVENTS_FROM, fixed). scripts/set-policy-dates.sh writes the
--    instant below with the deploy date, only while this migration is
--    applied nowhere: once its checksum is recorded the file never changes. The API's event routes drop earlier
--    events; before then the triggers of 20261209500001 record nothing, not
--    even the member's pseudonym.
--    mazimi.behavior_events_from, a connection setting, moves the start for
--    that connection only: the API tests set it on their own pool. Nothing in
--    the services sets it.
--
-- 2. behavior_opt_outs: members whose behaviour events must no longer be
--    processed (개인정보 보호법 제37조). For a listed member behavior_pseudo_id
--    returns NULL, so neither the API nor a trigger makes a pseudonym or an
--    event. The operator adds the row and deletes the member's pseudonym (its
--    events go with it, ON DELETE CASCADE): docs/oracle-runbook.md §5.
--    A row goes with its account. Service role only (RLS forced, client roles
--    revoked).
--
-- Rollback: DROP TABLE behavior_opt_outs; re-run the behavior_pseudo_id and
--   record_behavior_event definitions of 20261209500001.

CREATE TABLE IF NOT EXISTS behavior_opt_outs (
    user_id    UUID        PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE public.behavior_opt_outs ENABLE ROW LEVEL SECURITY;
ALTER TABLE public.behavior_opt_outs FORCE ROW LEVEL SECURITY;
DROP POLICY IF EXISTS behavior_opt_outs_all_service ON public.behavior_opt_outs;
CREATE POLICY behavior_opt_outs_all_service ON public.behavior_opt_outs
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
REVOKE ALL ON TABLE public.behavior_opt_outs FROM PUBLIC;
DO $access$
BEGIN
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
    REVOKE ALL ON TABLE public.behavior_opt_outs FROM anon;
  END IF;
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
    REVOKE ALL ON TABLE public.behavior_opt_outs FROM authenticated;
  END IF;
END
$access$;

-- The member's pseudonym, created on first use. NULL when the account does not
-- exist (any more) or the member asked to stop: nothing is recorded for it.
CREATE OR REPLACE FUNCTION behavior_pseudo_id(p_user UUID) RETURNS UUID
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    v UUID;
BEGIN
    IF EXISTS (SELECT 1 FROM behavior_opt_outs WHERE user_id = p_user) THEN
        RETURN NULL;
    END IF;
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

CREATE OR REPLACE FUNCTION record_behavior_event(p_user UUID, p_type TEXT, p_program UUID, p_attrs JSONB)
    RETURNS VOID
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    v UUID;
BEGIN
    IF now() < COALESCE(
        NULLIF(current_setting('mazimi.behavior_events_from', true), '')::timestamptz,
        '2026-12-15 15:00:00+00'::timestamptz
    ) THEN
        RETURN;
    END IF;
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

REVOKE ALL ON FUNCTION behavior_pseudo_id(UUID) FROM PUBLIC;
REVOKE ALL ON FUNCTION record_behavior_event(UUID, TEXT, UUID, JSONB) FROM PUBLIC;
