-- Sources whose rows the app no longer shows (금융 콘텐츠 운영 E안).
--
-- General bank deposit, savings and loan products (금융감독원 금융상품
-- 비교공시, source_type 'fss_financial') leave every public surface; the app
-- links to the official 금융상품 한눈에 service instead. Government youth
-- finance POLICIES (청년도약계좌 and the like from 온통청년, 보조금24 and the
-- other policy sources) are other source types and stay.
--
-- The classification is data: one row per withheld source_type. It is read
-- in one place, `current_programs` below, which every public list, search,
-- detail, recommendation, assistant and alert path reads. The few reads that
-- must also see closed rows (a saved row's card, alert subscription checks,
-- the agent's saved/closed programme references, change alerts) use the
-- same EXISTS on this table through `mazimi_core::withheld::withheld_sql`,
-- whose text a test ties to this view.
--
-- Nothing is deleted: the rows stay in `programs` (admin routes read the
-- table and still see them); saved bookmarks, alert subscriptions and
-- application records are kept. Deadline alerts stop because the alert
-- worker joins `current_programs`.
--
-- Read by the API and worker roles; client roles (anon, authenticated) are
-- revoked as for every table. Select is open to any role that is granted
-- the table so a read-only role never silently reads the view without the
-- filter (RLS would return no row and the EXISTS would be false).
--
-- Rollback (do not run automatically): DELETE FROM withheld_program_sources
--   WHERE source_type = 'fss_financial'; shows the rows again at once. To
--   remove the table, first recreate current_programs as in
--   20261112000051_programs_age_basis.sql, then DROP TABLE
--   withheld_program_sources; (deploy the previous API and worker images
--   first: they do not read it).

CREATE TABLE IF NOT EXISTS withheld_program_sources (
    source_type TEXT        PRIMARY KEY CHECK (char_length(source_type) BETWEEN 1 AND 100),
    reason      TEXT        NOT NULL CHECK (reason IN ('general_finance_product')),
    withheld_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

ALTER TABLE withheld_program_sources ENABLE ROW LEVEL SECURITY;
ALTER TABLE withheld_program_sources FORCE ROW LEVEL SECURITY;
REVOKE ALL ON TABLE withheld_program_sources FROM PUBLIC;
DO $rls$
BEGIN
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
    REVOKE ALL ON TABLE withheld_program_sources FROM anon;
  END IF;
  IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
    REVOKE ALL ON TABLE withheld_program_sources FROM authenticated;
  END IF;
END
$rls$;
DROP POLICY IF EXISTS withheld_program_sources_all_service ON withheld_program_sources;
CREATE POLICY withheld_program_sources_all_service ON withheld_program_sources
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
DROP POLICY IF EXISTS withheld_program_sources_select_public ON withheld_program_sources;
CREATE POLICY withheld_program_sources_select_public ON withheld_program_sources
    FOR SELECT USING (true);

COMMENT ON TABLE withheld_program_sources IS
    'Source types whose programmes are kept but not shown publicly (current_programs). Delete a row to show them again.';

INSERT INTO withheld_program_sources (source_type, reason)
VALUES ('fss_financial', 'general_finance_product')
ON CONFLICT (source_type) DO NOTHING;

CREATE OR REPLACE VIEW current_programs WITH (security_invoker=true) AS
SELECT p.id, p.program_type, p.source_type, p.source_id, p.title, p.summary,
       p.provider_name, p.official_url, p.program_status, p.application_start_at,
       p.application_end_at, p.benefit_amount_monthly, p.benefit_amount_semester,
       p.benefit_amount_once, p.region_scope, p.school_scope, p.tags, p.raw_payload,
       p.normalized_payload, p.search_tsv, p.min_age, p.max_age, p.regions,
       p.deadline_at, p.is_active, p.last_synced_at, p.created_at, p.updated_at,
       p.company_name, p.company_logo_url, p.benefit_category, p.application_steps,
       p.application_method, p.submission_documents, p.screening_method,
       p.provider_kind, p.source_health, p.source_verified_at, p.source_review_due_at,
       p.source_change_detected_at, p.normalizer_version, p.normalized_at,
       p.benefit_valid_until, p.retired_at, p.retirement_reason, p.university_id,
       p.region_districts, p.provider_category, p.provider_categories, p.field_category,
       p.browse_category, p.browse_category_by, p.eligibility_condition,
       -- The holder requirement (`field:value`) of the primary sponsor that
       -- carries a holder key (NULL for every first-party offer).
       (SELECT hb.holder_field || ':' || hb.holder_value
          FROM program_brands hpb JOIN brands hb ON hb.id = hpb.brand_id
         WHERE hpb.program_id = p.id AND hpb.relationship_type = 'sponsor'
           AND hb.holder_field IS NOT NULL
         ORDER BY hpb.is_primary DESC, hb.id LIMIT 1) AS holder_requirement,
       p.age_basis
FROM programs p
WHERE p.is_active AND p.program_status NOT IN ('closed','review_required')
  AND NOT EXISTS (SELECT 1 FROM withheld_program_sources w WHERE w.source_type = p.source_type)
  AND (LEAST(p.benefit_valid_until,p.deadline_at,p.application_end_at) IS NULL OR LEAST(p.benefit_valid_until,p.deadline_at,p.application_end_at)>now())
  AND (p.source_type<>'corporate_feed' OR EXISTS (
    SELECT 1 FROM benefit_feed_items i JOIN benefit_feeds f ON f.id=i.feed_id
    JOIN benefit_source_domains d ON d.id=f.domain_id JOIN brands b ON b.id=f.brand_id
    WHERE i.program_id=p.id AND i.publisher_enabled AND NOT i.publication_suspended AND i.valid_until>now()
      AND f.is_active AND f.authorized_until>now() AND d.is_active AND d.verification_status='verified' AND b.is_active));
