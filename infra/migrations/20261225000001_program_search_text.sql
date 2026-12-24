SET LOCAL lock_timeout = '5s';
-- sqlx runs this file in one transaction, so the setting lasts until commit.
-- CREATE TRIGGER waits for open writes to `programs`, and writes wait from
-- then until commit (the fill, well under a second for 25,000 rows). Reads
-- never wait. If another session holds the table, the file fails after 5s,
-- leaves nothing behind and can be run again.

-- program_search_text: what a catalogue search matches its words against and
-- ranks titles by, one row per programme. Building that text for every row was
-- most of the time of every search. Derived data: triggers write it in the transaction that writes
-- the programme, so a search always reads the current title, provider and
-- summary. The worker adds rows a restore without triggers left out
-- (categories::fill_search_text).
--
-- program_search_texts is the one definition of the texts; the query side is
-- api routes::programs::search_patterns and plain.
--
-- Additive only; the previous binaries read none of it, and their writes keep
-- it up to date. Rollback (do not run automatically): revert the API and
-- worker first, then DROP TRIGGER programs_search_text_insert,
-- programs_search_text_update, programs_search_text_delete ON programs,
-- DROP FUNCTION programs_search_text(), program_search_texts(text, text, text),
-- DROP TABLE program_search_text.
CREATE TABLE program_search_text (
    -- No foreign key: the delete trigger does its work, and a row left behind
    -- names no programme and is read by nobody.
    program_id  UUID PRIMARY KEY,
    -- Title, provider and summary, then the title without marks, then the
    -- title without marks and spaces; all in lower case.
    body        TEXT NOT NULL,
    -- The same of the title alone.
    title_text  TEXT NOT NULL,
    -- The title, and the title before a bracket, without marks and spaces.
    title_names TEXT[] NOT NULL
);

CREATE FUNCTION program_search_texts(p_title text, p_provider text, p_summary text)
    RETURNS TABLE (body text, title_text text, title_names text[])
    LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT lower(concat_ws(chr(10), p_title, p_provider, p_summary)) || chr(10) || spelt,
           lower(p_title) || chr(10) || spelt,
           ARRAY[unspaced, lower(translate(split_part(p_title, '(', 1), '-·ㆍ・‧,.:/~&()[]（）［］<>「」『』 ', ''))]
      FROM (SELECT lower(translate(p_title, '-·ㆍ・‧,.:/~&()[]（）［］<>「」『』 ', '')) AS unspaced) u,
           LATERAL (SELECT lower(translate(p_title, '-·ㆍ・‧,.:/~&()[]（）［］<>「」『』', '')) || chr(1) || unspaced AS spelt) t
$$;

CREATE FUNCTION programs_search_text() RETURNS TRIGGER
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
BEGIN
    IF TG_OP = 'DELETE' THEN
        DELETE FROM program_search_text WHERE program_id = OLD.id;
    ELSE
        INSERT INTO program_search_text (program_id, body, title_text, title_names)
        SELECT NEW.id, t.* FROM program_search_texts(NEW.title, NEW.provider_name, NEW.summary) t
        ON CONFLICT (program_id) DO UPDATE SET body = EXCLUDED.body,
            title_text = EXCLUDED.title_text, title_names = EXCLUDED.title_names;
    END IF;
    RETURN NULL;
END;
$$;

CREATE TRIGGER programs_search_text_insert
    AFTER INSERT ON programs
    FOR EACH ROW EXECUTE FUNCTION programs_search_text();

-- A sync that rewrites identical values writes nothing here.
CREATE TRIGGER programs_search_text_update
    AFTER UPDATE ON programs
    FOR EACH ROW
    WHEN (OLD.title IS DISTINCT FROM NEW.title
       OR OLD.provider_name IS DISTINCT FROM NEW.provider_name
       OR OLD.summary IS DISTINCT FROM NEW.summary)
    EXECUTE FUNCTION programs_search_text();

CREATE TRIGGER programs_search_text_delete
    AFTER DELETE ON programs
    FOR EACH ROW EXECUTE FUNCTION programs_search_text();

INSERT INTO program_search_text (program_id, body, title_text, title_names)
SELECT p.id, t.* FROM programs p, program_search_texts(p.title, p.provider_name, p.summary) t;

DO $rls$
DECLARE
  client_role text;
BEGIN
  ALTER TABLE public.program_search_text ENABLE ROW LEVEL SECURITY;
  ALTER TABLE public.program_search_text FORCE ROW LEVEL SECURITY;
  REVOKE ALL ON TABLE public.program_search_text FROM PUBLIC;
  FOREACH client_role IN ARRAY ARRAY['anon', 'authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE public.program_search_text FROM %I', client_role);
    END IF;
  END LOOP;
  CREATE POLICY program_search_text_all_service ON public.program_search_text
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
END
$rls$;

COMMENT ON TABLE program_search_text IS
    'What a catalogue search matches and ranks by (program_search_texts of the programme). Derived; written by triggers on programs.';
