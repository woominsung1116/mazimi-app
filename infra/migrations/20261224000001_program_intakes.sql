SET LOCAL lock_timeout = '5s';
-- sqlx runs this file in one transaction (it has no `-- no-transaction`
-- header), so the setting lasts until commit. Replacing current_programs
-- waits for every open read of it, and new reads queue behind; the foreign
-- key holds off writes to programs. Behind a long transaction the migration
-- fails after 5 s, changes nothing and can be run again.

-- When each programme takes applications (mazimi_core::intake): the stored
-- form of the one intake state every list, detail, alert and recommendation
-- reads.
--
-- program_intakes holds, per published non-corporate programme, the intake
-- from today on: entry i holds from from_at[i] until from_at[i + 1]. The view
-- picks the entry of now(), so an opening or closing takes effect at its
-- minute and never waits for the worker. An entry counts only while the row
-- still has the dates and status it was read from (src_*); otherwise the
-- view answers with the stored columns until the worker has read the row
-- again (every five minutes).
--
-- Two views read it:
--   * catalogue_programs (new): every published row, one whose text, badge or
--     reviewed round closed it included (intake_phase and program_status
--     'closed'). For the readers that also answer for a closed row: the
--     detail page, a search by name, saved rows, the duplicate targets.
--   * current_programs: the same without the closed rows. Its columns keep
--     their names, types and order; program_status, application_start_at,
--     application_end_at and deadline_at are the effective ones. Appended:
--     intake_phase, and intake (the timeline, for readers that hold rows
--     across a change, with the source's own dates for fingerprints made
--     before this migration).
-- A business year that has ended (1 January to 31 December, or the source's
-- own business period to 31 December) is no closed intake: the row stays in
-- both as 'unknown' until the first of May after it.
--
-- Never write a date or status read from a view back to programs: the row's
-- own columns are what the intake is read from.
--
-- Derived data, no user data. The previous API and worker read the same
-- columns of current_programs and can list no closed row as open. The table
-- starts empty and the views then answer as before, apart from the held
-- business years. An entry nobody renews (the worker was rolled back) stops
-- counting at computed_until.
--
-- Rollback of the schema (do not run automatically; not needed to roll back
-- the images): DROP VIEW current_programs, catalogue_programs; recreate
-- current_programs as in 20261209800001_withheld_program_sources.sql with
-- its grants, and expire_all_programs as in
-- 20261008000001_source_lifecycle.sql; then DROP TABLE program_intakes and
-- DROP FUNCTION intake_is_held.

CREATE TABLE IF NOT EXISTS program_intakes (
    program_id        UUID          PRIMARY KEY REFERENCES programs(id) ON DELETE CASCADE,
    from_at           TIMESTAMPTZ[] NOT NULL,
    phases            TEXT[]        NOT NULL CHECK (phases <@ ARRAY
        ['open', 'upcoming', 'off_season', 'closed', 'unknown']),
    opens_at          TIMESTAMPTZ[] NOT NULL,
    closes_at         TIMESTAMPTZ[] NOT NULL,
    -- reviewed_round, stored_date, stated_text, provider_badge; NULL = none
    bases             TEXT[]        NOT NULL,
    -- Open at any time (상시)
    rolling           BOOLEAN[]     NOT NULL,
    -- What the row held when it was read
    src_status        TEXT          NOT NULL,
    src_start_at      TIMESTAMPTZ,
    src_end_at        TIMESTAMPTZ,
    src_deadline_at   TIMESTAMPTZ,
    src_valid_until   TIMESTAMPTZ,
    rules_version     TEXT          NOT NULL,
    -- No change after this moment has been looked for
    computed_until    TIMESTAMPTZ   NOT NULL,
    computed_at       TIMESTAMPTZ   NOT NULL DEFAULT now(),
    CONSTRAINT program_intakes_one_timeline CHECK (
        cardinality(from_at) >= 1
        AND cardinality(phases) = cardinality(from_at)
        AND cardinality(opens_at) = cardinality(from_at)
        AND cardinality(closes_at) = cardinality(from_at)
        AND cardinality(bases) = cardinality(from_at)
        AND cardinality(rolling) = cardinality(from_at))
);
-- Readers look a row up by program_id (the primary key); no other index.

ALTER TABLE program_intakes ENABLE ROW LEVEL SECURITY;
ALTER TABLE program_intakes FORCE ROW LEVEL SECURITY;
REVOKE ALL ON TABLE program_intakes FROM PUBLIC;
DO $rls$
DECLARE
  client_role text;
BEGIN
  FOREACH client_role IN ARRAY ARRAY['anon', 'authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE program_intakes FROM %I', client_role);
    END IF;
  END LOOP;
END
$rls$;
DROP POLICY IF EXISTS program_intakes_all_service ON program_intakes;
CREATE POLICY program_intakes_all_service ON program_intakes
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
-- As withheld_program_sources: a role granted the table never silently reads
-- current_programs without it.
DROP POLICY IF EXISTS program_intakes_select_public ON program_intakes;
CREATE POLICY program_intakes_select_public ON program_intakes
    FOR SELECT USING (true);

COMMENT ON TABLE program_intakes IS
    'When each programme takes applications (mazimi_core::intake), from today on. Derived; read through current_programs; recomputed by the worker.';

-- For a row the worker has not read yet: whether its window is a business
-- period that is still held (mazimi_core::intake::is_business_period,
-- held_until; a test ties the two).
CREATE OR REPLACE FUNCTION intake_is_held(
    program_type TEXT, start_at TIMESTAMPTZ, end_at TIMESTAMPTZ, raw JSONB, at TIMESTAMPTZ
) RETURNS BOOLEAN LANGUAGE sql IMMUTABLE PARALLEL SAFE SET search_path = pg_catalog AS $$
    SELECT COALESCE(
        $1 <> 'corporate_benefit'
        AND to_char(w.last, 'MMDD') = '1231'
        AND (to_char(w.first, 'MMDD') = '0101'
             OR ($4->>'bizPrdBgngYmd' = to_char(w.first, 'YYYYMMDD')
                 AND $4->>'bizPrdEndYmd' = to_char(w.last, 'YYYYMMDD')))
        AND $5 < make_timestamptz(extract(year FROM w.last)::int + 1, 5, 1, 0, 0, 0, 'Asia/Seoul'),
        false)
    FROM (SELECT $2 AT TIME ZONE 'Asia/Seoul' AS first,
                 ($3 - interval '1 second') AT TIME ZONE 'Asia/Seoul' AS last) w
$$;

CREATE OR REPLACE VIEW catalogue_programs WITH (security_invoker=true) AS
SELECT p.id, p.program_type, p.source_type, p.source_id, p.title, p.summary,
       p.provider_name, p.official_url,
       (CASE WHEN i.phase IS NULL THEN p.program_status::text
             WHEN i.phase = 'closed' THEN 'closed'
             WHEN i.phase = 'upcoming' THEN 'upcoming'
             WHEN i.phase = 'open' AND i.rolling THEN 'always_open'
             WHEN p.program_status = 'open' THEN 'open'
             ELSE 'active' END) AS program_status,
       CASE WHEN i.phase IS NULL THEN p.application_start_at ELSE i.opens_at END
           AS application_start_at,
       CASE WHEN i.phase IS NULL OR i.closes_at = s.deadline THEN p.application_end_at
            ELSE i.closes_at END AS application_end_at,
       p.benefit_amount_monthly, p.benefit_amount_semester,
       p.benefit_amount_once, p.region_scope, p.school_scope, p.tags, p.raw_payload,
       p.normalized_payload, p.search_tsv, p.min_age, p.max_age, p.regions,
       CASE WHEN i.phase IS NULL OR i.closes_at = s.deadline THEN p.deadline_at END
           AS deadline_at,
       p.is_active, p.last_synced_at, p.created_at, p.updated_at,
       p.company_name, p.company_logo_url, p.benefit_category, p.application_steps,
       p.application_method, p.submission_documents, p.screening_method,
       p.provider_kind, p.source_health, p.source_verified_at, p.source_review_due_at,
       p.source_change_detected_at, p.normalizer_version, p.normalized_at,
       CASE WHEN i.phase IS NULL OR i.closes_at = s.deadline THEN p.benefit_valid_until END
           AS benefit_valid_until,
       p.retired_at, p.retirement_reason, p.university_id,
       p.region_districts, p.provider_category, p.provider_categories, p.field_category,
       p.browse_category, p.browse_category_by, p.eligibility_condition,
       -- The holder requirement (`field:value`) of the primary sponsor that
       -- carries a holder key (NULL for every first-party offer).
       (SELECT hb.holder_field || ':' || hb.holder_value
          FROM program_brands hpb JOIN brands hb ON hb.id = hpb.brand_id
         WHERE hpb.program_id = p.id AND hpb.relationship_type = 'sponsor'
           AND hb.holder_field IS NOT NULL
         ORDER BY hpb.is_primary DESC, hb.id LIMIT 1) AS holder_requirement,
       p.age_basis,
       COALESCE(i.phase, CASE
           WHEN p.program_status = 'upcoming' OR p.application_start_at > now() THEN 'upcoming'
           WHEN s.deadline > now() OR p.program_type = 'corporate_benefit'
                OR p.program_status = 'always_open' THEN 'open'
           ELSE 'unknown' END) AS intake_phase,
       CASE WHEN i.phase IS NOT NULL THEN jsonb_build_object(
           'from_at', pi.from_at, 'phases', pi.phases, 'opens_at', pi.opens_at,
           'closes_at', pi.closes_at, 'bases', pi.bases, 'rolling', pi.rolling,
           'source', jsonb_build_object('start', p.application_start_at,
               'end', p.application_end_at, 'deadline', p.deadline_at,
               'valid_until', p.benefit_valid_until)) END AS intake
FROM programs p
CROSS JOIN LATERAL (
    SELECT LEAST(p.benefit_valid_until, p.deadline_at, p.application_end_at) AS deadline) s
LEFT JOIN program_intakes pi ON pi.program_id = p.id AND pi.computed_until > now()
    AND p.program_type <> 'corporate_benefit'
    AND pi.src_status = p.program_status
    AND pi.src_start_at IS NOT DISTINCT FROM p.application_start_at
    AND pi.src_end_at IS NOT DISTINCT FROM p.application_end_at
    AND pi.src_deadline_at IS NOT DISTINCT FROM p.deadline_at
    AND pi.src_valid_until IS NOT DISTINCT FROM p.benefit_valid_until
LEFT JOIN LATERAL (
    SELECT pi.phases[n] AS phase, pi.opens_at[n] AS opens_at,
           pi.closes_at[n] AS closes_at, pi.rolling[n] AS rolling
    FROM (SELECT width_bucket(now(), pi.from_at) AS n) nth) i ON true
WHERE p.is_active AND p.program_status NOT IN ('closed','review_required')
  AND NOT EXISTS (SELECT 1 FROM withheld_program_sources w WHERE w.source_type = p.source_type)
  AND (s.deadline IS NULL OR s.deadline > now()
       OR CASE WHEN i.phase IS NOT NULL THEN i.phase <> 'closed'
               ELSE intake_is_held(p.program_type, p.application_start_at, s.deadline,
                                   p.raw_payload, now()) END)
  AND (p.source_type<>'corporate_feed' OR EXISTS (
    SELECT 1 FROM benefit_feed_items i JOIN benefit_feeds f ON f.id=i.feed_id
    JOIN benefit_source_domains d ON d.id=f.domain_id JOIN brands b ON b.id=f.brand_id
    WHERE i.program_id=p.id AND i.publisher_enabled AND NOT i.publication_suspended AND i.valid_until>now()
      AND f.is_active AND f.authorized_until>now() AND d.is_active AND d.verification_status='verified' AND b.is_active));

CREATE OR REPLACE VIEW current_programs WITH (security_invoker=true) AS
SELECT * FROM catalogue_programs WHERE intake_phase <> 'closed';

-- As current_programs (20260923000012_private_database_access.sql). Both are
-- security_invoker: a role that may read current_programs must also be able
-- to read the view under it, whatever the default privileges are.
REVOKE ALL ON TABLE catalogue_programs FROM PUBLIC;
DO $grants$
DECLARE
  client_role text;
BEGIN
  FOR client_role IN
    SELECT DISTINCT r.rolname FROM pg_class c
      CROSS JOIN LATERAL aclexplode(c.relacl) a JOIN pg_roles r ON r.oid = a.grantee
     WHERE c.oid = 'current_programs'::regclass AND a.privilege_type = 'SELECT'
  LOOP
    EXECUTE format('GRANT SELECT ON TABLE catalogue_programs TO %I', client_role);
  END LOOP;
  FOREACH client_role IN ARRAY ARRAY['anon', 'authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE catalogue_programs FROM %I', client_role);
    END IF;
  END LOOP;
END
$grants$;

-- Too small for autovacuum ever to analyse. Without statistics the planner
-- expects one programme to pass the withheld check and reads the catalogue
-- once per alert subscription (20,000 subscriptions: 53 s, with it 0.07 s).
ANALYZE withheld_program_sources;

-- The six-hourly closure of ended rows: by the same state. A row the worker
-- has read closes when its intake is closed; an unread one when its date is
-- over and no business period is held.
CREATE OR REPLACE FUNCTION expire_all_programs() RETURNS BIGINT LANGUAGE plpgsql AS $$
DECLARE expired BIGINT;
BEGIN
    UPDATE programs p SET is_active=false, program_status='closed',
        retired_at=now(), retirement_reason='expired', updated_at=now()
    WHERE p.is_active
      AND LEAST(p.benefit_valid_until,p.deadline_at,p.application_end_at)<=now()
      AND NOT COALESCE(
          (SELECT pi.phases[width_bucket(now(), pi.from_at)] <> 'closed'
             FROM program_intakes pi
            WHERE pi.program_id = p.id AND pi.computed_until > now()
              AND p.program_type <> 'corporate_benefit'
              AND pi.src_status = p.program_status
              AND pi.src_start_at IS NOT DISTINCT FROM p.application_start_at
              AND pi.src_end_at IS NOT DISTINCT FROM p.application_end_at
              AND pi.src_deadline_at IS NOT DISTINCT FROM p.deadline_at
              AND pi.src_valid_until IS NOT DISTINCT FROM p.benefit_valid_until),
          intake_is_held(p.program_type, p.application_start_at,
              LEAST(p.benefit_valid_until,p.deadline_at,p.application_end_at),
              p.raw_payload, now()));
    GET DIAGNOSTICS expired=ROW_COUNT;
    RETURN expired;
END;
$$;
REVOKE EXECUTE ON FUNCTION expire_all_programs() FROM PUBLIC;
