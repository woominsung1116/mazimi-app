-- Alternate official sources for corporate offers whose every source is
-- closed to our reader (worker `corporate_auto::alt_sources`). Service role
-- only (RLS forced, client roles revoked). No page body is stored: URLs,
-- verdicts and counts.
--
-- corporate_alternate_searches: one row per programme hidden by an
--   `access_revoked` hold on every live source.
--   - blocked_since: when the oldest of those holds was placed;
--   - rounds: searches in which every source was proven still closed (a
--     fresh census verdict other than direct HTML);
--   - state: searching -> adopted (an allowed official page states every
--     stored quote and became the programme's source) or retired (closed for
--     30 days and three searches found no such page).
-- corporate_alternate_pages: the pages a search read for a programme, keyed
--   by (programme, URL key). `match`: every stored quote of the programme
--   read there verbatim with its stored values; two matches at least 24 h
--   apart adopt the page. A page that did not match is not read again for
--   30 days.
-- programs.retirement_reason gains `source_unreadable`: no official page our
--   reader may read states the offer. Such a programme no longer blocks
--   intake from deriving the brand's offer afresh once a page opens.
--
-- Rollback: DROP TABLE corporate_alternate_pages, corporate_alternate_searches;
-- then, once no programme carries the reason
--   (UPDATE programs SET retirement_reason = 'source_invalid'
--    WHERE retirement_reason = 'source_unreadable'),
-- restore the CHECK without it. Programmes this job retired or moved keep
-- their rows; their holds' resolution_note names the job.

CREATE TABLE IF NOT EXISTS corporate_alternate_searches (
    program_id      UUID        PRIMARY KEY REFERENCES programs(id) ON DELETE CASCADE,
    state           TEXT        NOT NULL DEFAULT 'searching'
                                CHECK (state IN ('searching', 'adopted', 'retired')),
    blocked_since   TIMESTAMPTZ NOT NULL,
    rounds          INT         NOT NULL DEFAULT 0 CHECK (rounds BETWEEN 0 AND 100000),
    pages_read      INT         NOT NULL DEFAULT 0 CHECK (pages_read >= 0),
    next_round_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_round_at   TIMESTAMPTZ,
    last_outcome    TEXT        CHECK (last_outcome IS NULL OR char_length(last_outcome) <= 60),
    last_detail     TEXT        CHECK (last_detail IS NULL OR char_length(last_detail) <= 300),
    adopted_candidate_id UUID   REFERENCES benefit_source_candidates(id) ON DELETE SET NULL,
    settled_at      TIMESTAMPTZ,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_corporate_alternate_searches_due
    ON corporate_alternate_searches (next_round_at) WHERE state = 'searching';

ALTER TABLE corporate_alternate_searches ENABLE ROW LEVEL SECURITY;
ALTER TABLE corporate_alternate_searches FORCE ROW LEVEL SECURITY;
REVOKE ALL ON TABLE corporate_alternate_searches FROM PUBLIC;
DO $rls$
BEGIN
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
    REVOKE ALL ON TABLE corporate_alternate_searches FROM anon;
  END IF;
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
    REVOKE ALL ON TABLE corporate_alternate_searches FROM authenticated;
  END IF;
END
$rls$;
DROP POLICY IF EXISTS corporate_alternate_searches_all_service ON corporate_alternate_searches;
CREATE POLICY corporate_alternate_searches_all_service ON corporate_alternate_searches
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());

COMMENT ON TABLE corporate_alternate_searches IS
    'One search per corporate programme whose every source is closed to our reader: rounds, and how it settled (an allowed official page adopted, or retired as source_unreadable).';

CREATE TABLE IF NOT EXISTS corporate_alternate_pages (
    program_id    UUID        NOT NULL REFERENCES programs(id) ON DELETE CASCADE,
    url_key       TEXT        NOT NULL CHECK (char_length(url_key) <= 2000),
    url           TEXT        NOT NULL CHECK (char_length(url) <= 2000),
    domain_id     UUID        NOT NULL REFERENCES benefit_source_domains(id) ON DELETE CASCADE,
    via           TEXT        NOT NULL CHECK (via IN ('sitemap', 'link')),
    outcome       TEXT        NOT NULL CHECK (outcome IN ('match', 'no_match', 'not_direct')),
    detail        TEXT        CHECK (detail IS NULL OR char_length(detail) <= 300),
    sightings     INT         NOT NULL DEFAULT 1 CHECK (sightings >= 1),
    -- The first of the current run of matches; NULL unless outcome = 'match'.
    matched_since TIMESTAMPTZ,
    first_seen_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    last_seen_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (program_id, url_key),
    CHECK ((outcome = 'match') = (matched_since IS NOT NULL))
);
CREATE INDEX IF NOT EXISTS idx_corporate_alternate_pages_domain
    ON corporate_alternate_pages (domain_id);

ALTER TABLE corporate_alternate_pages ENABLE ROW LEVEL SECURITY;
ALTER TABLE corporate_alternate_pages FORCE ROW LEVEL SECURITY;
REVOKE ALL ON TABLE corporate_alternate_pages FROM PUBLIC;
DO $rls$
BEGIN
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
    REVOKE ALL ON TABLE corporate_alternate_pages FROM anon;
  END IF;
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
    REVOKE ALL ON TABLE corporate_alternate_pages FROM authenticated;
  END IF;
END
$rls$;
DROP POLICY IF EXISTS corporate_alternate_pages_all_service ON corporate_alternate_pages;
CREATE POLICY corporate_alternate_pages_all_service ON corporate_alternate_pages
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());

COMMENT ON TABLE corporate_alternate_pages IS
    'Pages an alternate-source search read for a programme and what each read found; no page body.';

ALTER TABLE programs DROP CONSTRAINT IF EXISTS programs_retirement_reason_check;
ALTER TABLE programs ADD CONSTRAINT programs_retirement_reason_check CHECK (
    retirement_reason IS NULL
    OR retirement_reason IN (
        'expired', 'duplicate', 'provider_withdrawn',
        'source_invalid', 'manual', 'source_removed', 'source_unreadable'
    )
);

-- What a source page is read for. NULL: a student or youth offer, or a
-- door's brand discount (the readers that existed). 'membership': what a
-- purchase earns in points and how points are spent, on a line that names
-- one of the programme's brands.
ALTER TABLE benefit_source_candidates
    ADD COLUMN IF NOT EXISTS read_scope TEXT
        CHECK (read_scope IS NULL OR read_scope IN ('membership'));

COMMENT ON COLUMN benefit_source_candidates.read_scope IS
    'The reader of this page: NULL (student/youth offer or a door''s brand discount) or membership (points accrual and use).';

-- The sources of points-membership programmes no reader has read yet: a
-- person's review is all they rest on, and the student/youth reader can
-- never read them, on a domain that belongs to one of the programme's
-- brands. One rule over the rows, no brand named.
UPDATE benefit_source_candidates c
SET read_scope = 'membership', updated_at = now()
WHERE c.read_scope IS NULL
  AND EXISTS (
      SELECT 1 FROM program_source_monitors m JOIN programs p ON p.id = m.program_id
      WHERE m.candidate_id = c.id AND m.verification_state <> 'retired'
        AND m.verification_mode = 'human'
        AND p.program_type = 'corporate_benefit' AND p.retirement_reason IS NULL
        AND p.benefit_category = 'membership'
        -- A membership is read from its brand's own domain only.
        AND EXISTS (
            SELECT 1 FROM benefit_source_domains d
            JOIN program_brands pb ON pb.program_id = p.id
            WHERE d.id = c.domain_id
              AND (d.brand_id = pb.brand_id
                   OR EXISTS (SELECT 1 FROM benefit_source_domain_brands db
                              WHERE db.domain_id = d.id AND db.brand_id = pb.brand_id))))
  AND NOT EXISTS (
      SELECT 1 FROM program_source_monitors m JOIN programs p ON p.id = m.program_id
      WHERE m.candidate_id = c.id AND m.verification_state <> 'retired'
        AND (m.verification_mode <> 'human' OR p.program_type <> 'corporate_benefit'
             OR p.benefit_category IS DISTINCT FROM 'membership'
             OR EXISTS (SELECT 1 FROM corporate_offer_facts f
                        WHERE f.program_id = p.id AND f.status <> 'retired')));
