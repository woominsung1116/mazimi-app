-- How widely a published programme is looked at on the source that lists it
-- (mazimi_core::usefulness).
--
-- 온통청년, 보조금24 and 복지로 publish a view count with every record. The
-- worker ranks each current programme among the rows of its own source and
-- scope (nationwide, or its one sido) and stores the percentile here in
-- steps of 10, so the counts' daily drift rarely rewrites a row; the
-- catalogue sorts and the recommendation ranking read it as one input of
-- the usefulness order. Ordering only: nothing here hides a programme,
-- decides eligibility or changes a card's status.
--
-- Derived data: recomputed by the worker (hourly and at start); a programme
-- whose source publishes no count has no row. No user data.
--
-- Additive only. Rollback (do not run automatically): revert the API and
-- worker readers first, then DROP TABLE program_reach.
CREATE TABLE IF NOT EXISTS program_reach (
    program_id  UUID        PRIMARY KEY REFERENCES programs(id) ON DELETE CASCADE,
    -- 0 (least viewed of its source and scope) to 100 (most viewed).
    percentile  SMALLINT    NOT NULL CHECK (percentile BETWEEN 0 AND 100),
    computed_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- Readers look a row up by program_id (the primary key); no other index.

DO $rls$
DECLARE
  client_role text;
BEGIN
  ALTER TABLE public.program_reach ENABLE ROW LEVEL SECURITY;
  ALTER TABLE public.program_reach FORCE ROW LEVEL SECURITY;
  REVOKE ALL ON TABLE public.program_reach FROM PUBLIC;
  FOREACH client_role IN ARRAY ARRAY['anon', 'authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE public.program_reach FROM %I', client_role);
    END IF;
  END LOOP;
  DROP POLICY IF EXISTS program_reach_all_service ON public.program_reach;
  CREATE POLICY program_reach_all_service ON public.program_reach
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
END
$rls$;

COMMENT ON TABLE program_reach IS
    'View-count percentile of a programme within its source and scope (mazimi_core::usefulness). Derived, ordering only; recomputed by the worker.';
