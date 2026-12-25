-- A host nobody has reviewed is asked at a modest pace too, across runs and
-- by all its readers together (link checks, application pages).
--
--   next_request_at      no reader asks this origin before then
--   requests_day         the Korean day the count is for
--   requests_count       requests of that day, robots.txt and redirects too
--   requests_day_before  requests of the day before it
-- The interval and the daily limit are constants of the worker
-- (sources/source_access.rs). A reviewed domain keeps its own numbers in
-- benefit_source_domains and never uses these columns.
--
-- Additive only; RLS and grants of link_check_hosts are unchanged.
-- Rollback (do not run automatically): deploy the previous worker, then
-- DROP the four columns.
SET LOCAL lock_timeout = '5s';
ALTER TABLE link_check_hosts
    ADD COLUMN IF NOT EXISTS next_request_at     TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS requests_day        DATE,
    ADD COLUMN IF NOT EXISTS requests_count      INTEGER NOT NULL DEFAULT 0 CHECK (requests_count >= 0),
    ADD COLUMN IF NOT EXISTS requests_day_before INTEGER NOT NULL DEFAULT 0 CHECK (requests_day_before >= 0);
