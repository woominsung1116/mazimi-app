-- Behaviour events: collection starts at 00:00 KST on 2026-12-13, the
-- 시행일 of the privacy policy that first discloses it
-- (mazimi_core::privacy_policy::BEHAVIOR_EVENTS_FROM). The API's event routes
-- drop earlier events; before then the triggers of 20261209500001 record
-- nothing, not even the member's pseudonym.
-- mazimi.behavior_events_from, a connection setting, moves the start for that
-- connection only: the API tests set it on their own pool. Nothing in the
-- services sets it.
-- Only the start instant differs from the definition in 20261209950001.
--
-- Rollback: re-run the record_behavior_event definition of 20261209950001.

CREATE OR REPLACE FUNCTION record_behavior_event(p_user UUID, p_type TEXT, p_program UUID, p_attrs JSONB)
    RETURNS VOID
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    v UUID;
BEGIN
    IF now() < COALESCE(
        NULLIF(current_setting('mazimi.behavior_events_from', true), '')::timestamptz,
        '2026-12-12 15:00:00+00'::timestamptz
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

REVOKE ALL ON FUNCTION record_behavior_event(UUID, TEXT, UUID, JSONB) FROM PUBLIC;
