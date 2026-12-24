-- Runs after the data of a backup, in restore.sh's single transaction.
-- Triggers are off there (restore-reset.sql), so what they would have written
-- is written here. pg_dump leaves search_path empty: name every schema.

-- The text a catalogue search matches (migration 20261225000001). A backup
-- made before that table has no rows for it, and every search would find
-- nothing. The worker's statements are in crates/worker/src/categories.rs.
INSERT INTO public.program_search_text (program_id, body, title_text, title_names)
SELECT p.id, x.body, x.title_text, x.title_names
  FROM public.programs p,
       public.program_search_texts(p.title, p.provider_name, p.summary) x
ON CONFLICT (program_id) DO UPDATE SET body = EXCLUDED.body,
    title_text = EXCLUDED.title_text, title_names = EXCLUDED.title_names;

-- Members who withdrew after the backup was made are in it: delete them again.
-- The live database's own notes name them (restore-reset.sql keeps them over
-- the TRUNCATE). A database that was lost has none: see docs/oracle-runbook.md.
INSERT INTO public.account_deletions
SELECT * FROM pg_temp.kept_account_deletions ON CONFLICT DO NOTHING;
INSERT INTO public.kakao_unlink_jobs
SELECT * FROM pg_temp.kept_kakao_unlink_jobs ON CONFLICT DO NOTHING;
-- The deletion needs the foreign keys' cascades and the triggers' search_path.
SET LOCAL session_replication_role = origin;
SET LOCAL search_path = public;
DELETE FROM public.users u USING public.account_deletions d WHERE u.id = d.user_id;
