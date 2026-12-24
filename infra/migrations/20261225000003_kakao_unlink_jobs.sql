-- Kakao unlinks still to be asked for after an account deletion.
--
-- Kakao requires a service to unlink a member who withdraws
-- (POST https://kapi.kakao.com/v1/user/unlink). The deletion itself never
-- waits for Kakao: mazimi_core::accounts::delete_account writes the row in
-- the statement that deletes the account, and the worker
-- (mazimi_worker::kakao_unlink) asks Kakao and deletes the row when Kakao
-- has unlinked, when the person signs up again, or 7 days after the
-- deletion at the latest. The Kakao member number is the only personal
-- value here: nothing points at the deleted account.
--
-- New table only, so the previous release runs unchanged beside it.
-- Rollback (deploy the previous images first): DROP TABLE kakao_unlink_jobs;
CREATE TABLE kakao_unlink_jobs (
    kakao_id        TEXT        PRIMARY KEY CHECK (kakao_id ~ '^[0-9]{1,19}$'),
    requested_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    attempts        INT         NOT NULL DEFAULT 0,
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

DO $access$
DECLARE
  client_role text;
BEGIN
  ALTER TABLE public.kakao_unlink_jobs ENABLE ROW LEVEL SECURITY;
  ALTER TABLE public.kakao_unlink_jobs FORCE ROW LEVEL SECURITY;
  CREATE POLICY kakao_unlink_jobs_service ON public.kakao_unlink_jobs
      FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
  REVOKE ALL ON TABLE public.kakao_unlink_jobs FROM PUBLIC;
  FOREACH client_role IN ARRAY ARRAY['anon','authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE public.kakao_unlink_jobs FROM %I', client_role);
    END IF;
  END LOOP;
END $access$;

COMMENT ON TABLE kakao_unlink_jobs IS
    'Kakao member numbers of deleted accounts still to be unlinked at Kakao. Deleted after the unlink, 7 days after the account deletion at the latest.';
