-- A site that refuses our visitor is left alone as a whole, across runs.
--
-- Until now a refusal delayed only the address that was asked, and a
-- refusal served as an ordinary 200 page was recorded as a pass.
--   paused_until, pause_reason  no fetcher asks this origin before then
--   pause_count                 pauses in a row (each lasts longer); 0 after
--                               an ordinary answer
--   last_url, last_end, last_text  the origin's last answer: the address
--                               asked, where it ended if elsewhere, and a
--                               digest of its text when that is short.
--                               A different address with the same answer is
--                               a refusal (worker: sources/site_pause.rs)
--
-- Additive only; RLS and grants of link_check_hosts are unchanged.
-- Rollback (do not run automatically): deploy the previous worker, then
-- DROP the six columns.
ALTER TABLE link_check_hosts
    ADD COLUMN IF NOT EXISTS paused_until TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS pause_reason TEXT CHECK (pause_reason IS NULL OR char_length(pause_reason) BETWEEN 1 AND 80),
    ADD COLUMN IF NOT EXISTS pause_count  INTEGER NOT NULL DEFAULT 0 CHECK (pause_count >= 0),
    ADD COLUMN IF NOT EXISTS last_url     TEXT CHECK (last_url IS NULL OR char_length(last_url) <= 2048),
    ADD COLUMN IF NOT EXISTS last_end     TEXT CHECK (last_end IS NULL OR char_length(last_end) <= 2048),
    ADD COLUMN IF NOT EXISTS last_text    TEXT CHECK (last_text IS NULL OR last_text ~ '^[0-9a-f]{64}$');
