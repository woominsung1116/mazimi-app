-- The approved daily page limit of a source domain, kept by all fetchers
-- together.
--
-- max_pages_per_day was read by the corporate crawler alone, per run; the
-- form collector sent about 900 requests a day to a domain approved for 200.
-- The shared request slot now counts every request it hands out.
--   requests_day         the Korean day the count is for
--   requests_count       requests of that day, robots.txt and redirects too
--   requests_day_before  requests of the day before it
--
-- Additive only; RLS and grants of benefit_source_domains are unchanged.
-- Rollback (do not run automatically): deploy the previous worker and API,
-- then DROP the three columns.
SET LOCAL lock_timeout = '5s';
ALTER TABLE benefit_source_domains
    ADD COLUMN IF NOT EXISTS requests_day        DATE,
    ADD COLUMN IF NOT EXISTS requests_count      INTEGER NOT NULL DEFAULT 0 CHECK (requests_count >= 0),
    ADD COLUMN IF NOT EXISTS requests_day_before INTEGER NOT NULL DEFAULT 0 CHECK (requests_day_before >= 0);
