-- What a published programme gives (mazimi_core::benefit_signal): the kind of
-- its provision from the source's own codes and, when the support text states
-- it plainly, a monthly equivalent of the money one applicant receives with
-- the words it was read from.
--
-- One input of the recommendation order, nothing else. This is not a
-- published amount: programs.benefit_amount_* stays as it is, and no
-- response carries a column of this table.
--
-- Derived data: read by the worker (at start and hourly) from the rows whose
-- inputs or rules changed. A programme without a row ranks as "unknown". No
-- user data.
--
-- Additive only. Rollback (do not run automatically): revert the API and
-- worker readers first, then DROP TABLE program_benefit_signals.
CREATE TABLE IF NOT EXISTS program_benefit_signals (
    program_id     UUID        PRIMARY KEY REFERENCES programs(id) ON DELETE CASCADE,
    kind           TEXT        NOT NULL CHECK (kind IN
        ('administration', 'information', 'unknown', 'loan', 'service', 'direct')),
    -- Won a month; a one-off or yearly sum is spread over twelve months.
    monthly_amount INTEGER     CHECK (monthly_amount > 0),
    -- The clause of the notice the amount was read from, verbatim.
    amount_quote   TEXT        CHECK (char_length(amount_quote) BETWEEN 1 AND 400),
    rules_version  TEXT        NOT NULL,
    -- Hash of the source texts and codes read.
    input_hash     TEXT        NOT NULL,
    computed_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- An amount is never stored without its words.
    CONSTRAINT program_benefit_signals_amount_quoted
        CHECK ((monthly_amount IS NULL) = (amount_quote IS NULL))
);
-- Readers look a row up by program_id (the primary key); no other index.

DO $rls$
DECLARE
  client_role text;
BEGIN
  ALTER TABLE public.program_benefit_signals ENABLE ROW LEVEL SECURITY;
  ALTER TABLE public.program_benefit_signals FORCE ROW LEVEL SECURITY;
  REVOKE ALL ON TABLE public.program_benefit_signals FROM PUBLIC;
  FOREACH client_role IN ARRAY ARRAY['anon', 'authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE public.program_benefit_signals FROM %I', client_role);
    END IF;
  END LOOP;
  DROP POLICY IF EXISTS program_benefit_signals_all_service ON public.program_benefit_signals;
  CREATE POLICY program_benefit_signals_all_service ON public.program_benefit_signals
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
END
$rls$;

COMMENT ON TABLE program_benefit_signals IS
    'Kind and stated amount of what a programme gives (mazimi_core::benefit_signal). Derived, ordering only, never served; recomputed by the worker.';
