-- Account numbers of deleted accounts, so a restore deletes them again.
--
-- A restore replaces the data with a backup up to 8 days old, which still
-- holds members who withdrew after it was made. scripts/restore-reset.sql
-- carries these rows over the restore and scripts/restore-finish.sql deletes
-- the accounts they name. mazimi_core::accounts::delete_account writes a row
-- in the statement that deletes the account; the worker deletes it after 10
-- days (privacy_retention), when no backup of the account is left.
-- Only the random account number and the time: nothing about the person.
--
-- New table only, so the previous release runs unchanged beside it.
-- Rollback (deploy the previous images first): DROP TABLE account_deletions;
CREATE TABLE account_deletions (
    user_id    UUID        PRIMARY KEY,
    deleted_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

DO $access$
DECLARE
  client_role text;
BEGIN
  ALTER TABLE public.account_deletions ENABLE ROW LEVEL SECURITY;
  ALTER TABLE public.account_deletions FORCE ROW LEVEL SECURITY;
  CREATE POLICY account_deletions_service ON public.account_deletions
      FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
  REVOKE ALL ON TABLE public.account_deletions FROM PUBLIC;
  FOREACH client_role IN ARRAY ARRAY['anon','authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE public.account_deletions FROM %I', client_role);
    END IF;
  END LOOP;
END $access$;

COMMENT ON TABLE account_deletions IS
    'Account numbers of accounts deleted in the last 10 days. A restore from a backup deletes them again.';
