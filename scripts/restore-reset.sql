-- The schema is recreated or upgraded by api-migrate before this file runs.
-- Replace every application table in public while retaining SQLx's migration
-- ledger, which belongs to the currently deployed application version.
--
-- The backup is data only and already consistent, so triggers stay off while
-- it is replaced. With them on, the restore fails: form_auto_imports refuses
-- TRUNCATE (it is append-only), and the programs insert trigger fills
-- program_ai_extraction_queue before that table's own rows arrive. Foreign
-- keys are also triggers, so rows load in dump order even across circular
-- references. The role must be allowed to set session_replication_role
-- (Supabase's postgres role is). SET LOCAL ends with restore.sh's single
-- transaction.
SET LOCAL session_replication_role = replica;

-- What the live database knows and an older backup does not: who withdrew and
-- which Kakao unlinks still wait. restore-finish.sql puts both back.
CREATE TEMP TABLE kept_account_deletions ON COMMIT DROP AS
    SELECT * FROM public.account_deletions;
CREATE TEMP TABLE kept_kakao_unlink_jobs ON COMMIT DROP AS
    SELECT * FROM public.kakao_unlink_jobs;

DO $restore$
DECLARE
    managed_tables TEXT;
BEGIN
    SELECT string_agg(format('%I.%I', schemaname, tablename), ', ' ORDER BY tablename)
      INTO managed_tables
      FROM pg_tables
     WHERE schemaname = 'public'
       AND tablename <> '_sqlx_migrations';

    IF managed_tables IS NOT NULL THEN
        EXECUTE 'TRUNCATE TABLE ' || managed_tables || ' RESTART IDENTITY CASCADE';
    END IF;
END
$restore$;
