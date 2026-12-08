-- Admin access log (개인정보의 안전성 확보조치 기준 제8조: 개인정보취급자의
-- 접속기록을 1년 이상 보관하고 점검).
--
-- One row per request an admin makes to an /api/v1/admin route: who
-- (admin_id), when (accessed_at), from where (client_ip, the address the
-- rate limiter reads), what (method and path, never the query string) and
-- the outcome (status). Written by the API's admin route layer after the
-- handler answers. No request or response body is stored.
--
-- admin_id has no foreign key: the record must outlive the admin account.
-- The worker deletes rows older than one year (privacy_retention), nothing
-- younger.
--
-- Service role only (RLS forced, client roles revoked).
--
-- Rollback: DROP TABLE admin_access_logs; (the API then fails to write the
--   log and records an error per admin request; deploy the previous API
--   image first).

CREATE TABLE IF NOT EXISTS admin_access_logs (
    id          BIGSERIAL   PRIMARY KEY,
    admin_id    UUID        NOT NULL,
    accessed_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    client_ip   INET        NULL,
    method      TEXT        NOT NULL CHECK (char_length(method) <= 10),
    path        TEXT        NOT NULL CHECK (char_length(path) <= 500),
    status      SMALLINT    NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_admin_access_logs_accessed ON admin_access_logs (accessed_at);
CREATE INDEX IF NOT EXISTS idx_admin_access_logs_admin ON admin_access_logs (admin_id, accessed_at);

ALTER TABLE admin_access_logs ENABLE ROW LEVEL SECURITY;
ALTER TABLE admin_access_logs FORCE ROW LEVEL SECURITY;
REVOKE ALL ON TABLE admin_access_logs FROM PUBLIC;
DO $rls$
BEGIN
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
    REVOKE ALL ON TABLE admin_access_logs FROM anon;
  END IF;
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
    REVOKE ALL ON TABLE admin_access_logs FROM authenticated;
  END IF;
END
$rls$;
DROP POLICY IF EXISTS admin_access_logs_all_service ON admin_access_logs;
CREATE POLICY admin_access_logs_all_service ON admin_access_logs
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());

COMMENT ON TABLE admin_access_logs IS
    'Admin API access log (who, when, from where, method, path, status). Kept one year, then deleted by the worker.';
