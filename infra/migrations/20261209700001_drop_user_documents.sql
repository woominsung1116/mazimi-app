-- The document vault is on-device only and no route writes user_documents
-- (the server upload route was removed). An empty table, its policies and its
-- updated_at trigger go away. Rows are never deleted: while any remain, the
-- migration keeps the table as it is, raises a NOTICE and lets later
-- migrations run. Running it again is safe either way.
-- Check after deploying: SELECT to_regclass('public.user_documents');
-- (non-null means rows were kept; export or remove them, then drop by hand).
-- Rollback (do not run automatically): recreate the table, policies and
-- trigger from 20260405000002_document_vault_server.sql, then re-apply the
-- user_documents parts of 20260923000012 and 20261008000003.
DO $drop$
DECLARE
  remaining bigint;
BEGIN
  IF to_regclass('public.user_documents') IS NULL THEN
    RETURN;
  END IF;
  EXECUTE 'SELECT count(*) FROM public.user_documents' INTO remaining;
  IF remaining > 0 THEN
    RAISE NOTICE 'user_documents still holds % rows; kept the table, nothing dropped', remaining;
    RETURN;
  END IF;
  DROP POLICY IF EXISTS user_documents_select ON public.user_documents;
  DROP POLICY IF EXISTS user_documents_insert ON public.user_documents;
  DROP POLICY IF EXISTS user_documents_delete ON public.user_documents;
  DROP POLICY IF EXISTS user_documents_service ON public.user_documents;
  DROP POLICY IF EXISTS user_documents_all_service ON public.user_documents;
  DROP TRIGGER IF EXISTS trg_user_documents_updated_at ON public.user_documents;
  DROP TABLE public.user_documents;
  DROP FUNCTION IF EXISTS update_user_documents_updated_at();
END $drop$;
