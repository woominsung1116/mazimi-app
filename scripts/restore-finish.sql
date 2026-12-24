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
