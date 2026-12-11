-- 필수 약관 동의 per account: 만 14세 이상 확인, 이용약관, 개인정보 처리 안내.
-- The app shows the consent sheet after a social login whenever the account
-- has no row for the current versions (a new account, a version the account
-- has not agreed to yet, or a member from before this table), and lets
-- nobody into the app until the account agrees. The versions are the app's
-- TERMS_VERSION and PRIVACY_VERSION (apps/mobile/store/consent.ts) and the
-- API's terms_consent::{TERMS_VERSION, PRIVACY_VERSION}; the API accepts only
-- the current pair.
--
-- One row per account and version pair. Agreeing again to the same pair
-- keeps the first row (its agreed_at); a new version adds a row, so earlier
-- agreements stay as the record of what the account agreed to and when.
-- Rows are deleted only with the account (ON DELETE CASCADE).
--
-- RLS forced, service-role policy only, client roles revoked.
--
-- Rollback (deploy the previous API image first: it does not read this):
--   DROP TABLE IF EXISTS terms_consents;
CREATE TABLE terms_consents (
    user_id         UUID        NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    terms_version   TEXT        NOT NULL CHECK (terms_version ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'),
    privacy_version TEXT        NOT NULL CHECK (privacy_version ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'),
    over_14         BOOLEAN     NOT NULL CHECK (over_14),
    agreed_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, terms_version, privacy_version)
);

DO $access$
DECLARE
  client_role text;
BEGIN
  ALTER TABLE public.terms_consents ENABLE ROW LEVEL SECURITY;
  ALTER TABLE public.terms_consents FORCE ROW LEVEL SECURITY;
  CREATE POLICY terms_consents_service ON public.terms_consents
      FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
  REVOKE ALL ON TABLE public.terms_consents FROM PUBLIC;
  FOREACH client_role IN ARRAY ARRAY['anon','authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE public.terms_consents FROM %I', client_role);
    END IF;
  END LOOP;
END $access$;

COMMENT ON TABLE terms_consents IS
    '필수 약관 동의 (만 14세 확인, 이용약관, 개인정보 처리 안내), one row per account and version pair. Deleted with the account.';
