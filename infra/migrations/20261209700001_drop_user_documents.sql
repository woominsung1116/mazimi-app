-- The document vault is on-device only and no route writes user_documents
-- (the server upload route was removed). The table, its policies and its
-- updated_at trigger go away. Rows are never dropped silently: the
-- migration refuses while any remain.
-- Pre-deploy check: SELECT count(*) FROM user_documents;
-- Rollback (do not run automatically): recreate the table, policies and
-- trigger from 20260405000002_document_vault_server.sql, then re-apply the
-- user_documents parts of 20260923000012 and 20261008000003.
DO $drop$
DECLARE
  remaining bigint;
BEGIN
  IF to_regclass('public.user_documents') IS NOT NULL THEN
    EXECUTE 'SELECT count(*) FROM public.user_documents' INTO remaining;
    IF remaining > 0 THEN
      RAISE EXCEPTION 'user_documents still holds % rows; export or delete them before dropping', remaining;
    END IF;
  END IF;
END $drop$;

DROP POLICY IF EXISTS user_documents_select ON user_documents;
DROP POLICY IF EXISTS user_documents_insert ON user_documents;
DROP POLICY IF EXISTS user_documents_delete ON user_documents;
DROP POLICY IF EXISTS user_documents_service ON user_documents;
DROP POLICY IF EXISTS user_documents_all_service ON user_documents;
DROP TRIGGER IF EXISTS trg_user_documents_updated_at ON user_documents;
DROP FUNCTION IF EXISTS update_user_documents_updated_at();
DROP TABLE IF EXISTS user_documents;
