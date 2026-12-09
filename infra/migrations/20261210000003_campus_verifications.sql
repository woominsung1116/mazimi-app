-- 재학 인증 요청 (Figma redesign, 마이페이지): the user names a school and a
-- school type; an admin marks the request verified or rejected. No email or
-- document check: the admin's decision is the only verification. A verified
-- request also writes the school to the user's profile (the API does it in
-- the same transaction).
--
-- One pending request per user (partial unique index): a new request
-- replaces the previous pending one. Decided rows are kept as the user's
-- record and deleted with the account (ON DELETE CASCADE). decided_by is
-- cleared when the deciding admin's account is deleted.
--
-- RLS forced, service-role policy only, client roles revoked.
--
-- Rollback:
--   DROP TABLE IF EXISTS campus_verifications;
CREATE TABLE campus_verifications (
    id           UUID        PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id      UUID        NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    school_name  TEXT        NOT NULL CHECK (btrim(school_name) <> '' AND char_length(school_name) <= 200),
    school_type  TEXT        NOT NULL CHECK (school_type IN ('university', 'graduate')),
    status       TEXT        NOT NULL DEFAULT 'pending'
                             CHECK (status IN ('pending', 'verified', 'rejected')),
    requested_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    decided_at   TIMESTAMPTZ NULL,
    decided_by   UUID        NULL REFERENCES users(id) ON DELETE SET NULL,
    CHECK ((status = 'pending') = (decided_at IS NULL))
);
CREATE UNIQUE INDEX campus_verifications_one_pending
    ON campus_verifications (user_id) WHERE status = 'pending';
CREATE INDEX campus_verifications_user
    ON campus_verifications (user_id, status, decided_at DESC);
CREATE INDEX campus_verifications_pending
    ON campus_verifications (requested_at) WHERE status = 'pending';

DO $access$
DECLARE
  client_role text;
BEGIN
  ALTER TABLE public.campus_verifications ENABLE ROW LEVEL SECURITY;
  ALTER TABLE public.campus_verifications FORCE ROW LEVEL SECURITY;
  CREATE POLICY campus_verifications_service ON public.campus_verifications
      FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
  REVOKE ALL ON TABLE public.campus_verifications FROM PUBLIC;
  FOREACH client_role IN ARRAY ARRAY['anon','authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE public.campus_verifications FROM %I', client_role);
    END IF;
  END LOOP;
END $access$;

COMMENT ON TABLE campus_verifications IS
    '재학 인증 요청 (pending/verified/rejected), decided by an admin. Deleted with the account.';
