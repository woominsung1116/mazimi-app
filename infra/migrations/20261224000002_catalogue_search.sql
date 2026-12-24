SET LOCAL lock_timeout = '5s';
-- sqlx runs this file in one transaction, so the setting lasts until commit.
-- Nothing below locks `programs`; if another session holds what this file
-- needs, it fails after 5s, leaves nothing behind and can be run again.

-- What the catalogue search and list order read besides `programs`
-- (api services::catalogue_search, mazimi_core::copies).
--
-- 1. program_copies: rows of several sources that are one programme. The
--    list shows one of them and gives all of them one field. Derived data,
--    recomputed by the worker (at start and hourly). No row is retired and
--    no user data moves because of it.
-- 2. program_search_aliases: other names people search a programme by that
--    its collected rows do not carry in title, provider or summary. Reviewed
--    data, one row per name, keyed by the source's own id.
-- 3. program_search_tsv: the words of a row with its support text, read only
--    when a search finds nothing. Its index (programs_search_support) is
--    built by the worker's category job (categories::repair_indexes) with
--    CREATE INDEX CONCURRENTLY, so no write to programs waits on this file.
--
-- Additive only; the previous binaries read none of it. Rollback (do not run
-- automatically): revert the API and worker first, then DROP INDEX
-- CONCURRENTLY programs_search_support, DROP FUNCTION program_search_tsv
-- (text, text, text, jsonb), DROP TABLE program_copies, program_search_aliases.
CREATE TABLE IF NOT EXISTS program_copies (
    -- No foreign key: adding one makes every write to programs wait. A
    -- deleted programme's row is read by nobody and leaves at the next run.
    program_id  UUID PRIMARY KEY,
    -- One of the programme's rows, the same for all of them.
    programme   UUID NOT NULL,
    computed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS program_search_aliases (
    source_type TEXT NOT NULL,
    source_id   TEXT NOT NULL,
    alias       TEXT NOT NULL CHECK (char_length(alias) BETWEEN 2 AND 40),
    -- Where the name was seen for this programme.
    evidence    TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (source_type, source_id, alias)
);

INSERT INTO program_search_aliases (source_type, source_id, alias, evidence) VALUES
    ('national_welfare', 'national_welfare_WLF00000055', '문화누리카드',
     'The notice''s own application text: 문화누리카드 누리집(mnuri.kr)에서 서비스 신청'),
    ('youth_center', '20260918005400113440', '군적금',
     'Everyday name of the soldiers'' savings account the notice describes'),
    ('gov_benefits', '161300000104', '케이패스', 'The programme''s name in Hangul'),
    ('youth_center', '20260710005400113257', '케이패스', 'The programme''s name in Hangul')
ON CONFLICT DO NOTHING;

CREATE OR REPLACE FUNCTION program_search_tsv(
    p_title text, p_provider text, p_summary text, p_raw jsonb
) RETURNS tsvector LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT to_tsvector('simple'::regconfig, concat_ws(' ',
        p_title, p_provider, p_summary,
        -- 보조금24, 온통청년 (and its keywords), 한국장학재단
        left(p_raw->>'지원내용', 4000),
        left(p_raw->>'plcySprtCn', 4000),
        p_raw->>'plcyKywdNm',
        left(p_raw->>'지원내역 상세내용', 4000)))
$$;

DO $rls$
DECLARE
  client_role text;
  t text;
BEGIN
  FOREACH t IN ARRAY ARRAY['program_copies', 'program_search_aliases'] LOOP
    EXECUTE format('ALTER TABLE public.%I ENABLE ROW LEVEL SECURITY', t);
    EXECUTE format('ALTER TABLE public.%I FORCE ROW LEVEL SECURITY', t);
    EXECUTE format('REVOKE ALL ON TABLE public.%I FROM PUBLIC', t);
    FOREACH client_role IN ARRAY ARRAY['anon', 'authenticated'] LOOP
      IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
        EXECUTE format('REVOKE ALL ON TABLE public.%I FROM %I', t, client_role);
      END IF;
    END LOOP;
    EXECUTE format('DROP POLICY IF EXISTS %I ON public.%I', t || '_all_service', t);
    EXECUTE format('CREATE POLICY %I ON public.%I FOR ALL USING (is_service_role()) WITH CHECK (is_service_role())', t || '_all_service', t);
  END LOOP;
END
$rls$;

COMMENT ON TABLE program_copies IS
    'Rows of several sources that are one programme (mazimi_core::copies). Derived; recomputed by the worker.';
COMMENT ON TABLE program_search_aliases IS
    'Reviewed names a programme is searched by that its rows do not carry (api services::catalogue_search).';
