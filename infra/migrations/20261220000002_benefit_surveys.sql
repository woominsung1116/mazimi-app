-- No sample campaign or live popup is seeded. A version has its own UUID.
-- The published payload is frozen: answer indices refer to that version.
CREATE TABLE benefit_surveys (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    family_id uuid NOT NULL,
    version integer NOT NULL CHECK (version > 0),
    revision integer NOT NULL DEFAULT 1 CHECK (revision > 0),
    state text NOT NULL DEFAULT 'draft' CHECK (state IN ('draft','published','ended')),
    surface text NOT NULL CHECK (surface IN ('home','interest')),
    starts date NOT NULL,
    ends date NOT NULL CHECK (ends >= starts AND ends - starts <= 365),
    payload jsonb NOT NULL CHECK (jsonb_typeof(payload) = 'object' AND octet_length(payload::text) <= 16384),
    updated_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (family_id, version)
);
CREATE INDEX benefit_surveys_schedule_idx ON benefit_surveys(surface, starts, ends) WHERE state='published';

CREATE TABLE benefit_survey_audit (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    survey_id uuid NOT NULL REFERENCES benefit_surveys(id),
    actor_id uuid REFERENCES users(id) ON DELETE SET NULL,
    action text NOT NULL CHECK (action IN ('draft','publish','end')),
    revision integer NOT NULL,
    recorded_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (survey_id, revision)
);

-- One participant per version. No search terms, free text, contact details
-- or profile values. Cancelling processing/account deletion cascades.
CREATE TABLE benefit_survey_participation (
    survey_id uuid NOT NULL REFERENCES benefit_surveys(id) ON DELETE CASCADE,
    pseudo_id uuid NOT NULL REFERENCES behavior_pseudonyms(pseudo_id) ON DELETE CASCADE,
    first_seen timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    dismissed_at timestamptz,
    completed_at timestamptz,
    choices smallint[],
    CHECK ((completed_at IS NULL) = (choices IS NULL)),
    CHECK (completed_at IS NULL OR (started_at IS NOT NULL AND cardinality(choices) BETWEEN 1 AND 3)),
    PRIMARY KEY (survey_id, pseudo_id)
);
CREATE INDEX benefit_survey_viewer_idx ON benefit_survey_participation(pseudo_id,first_seen DESC);
CREATE INDEX benefit_survey_retention_idx ON benefit_survey_participation(first_seen);
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['user_brand_favorites','benefit_surveys','benefit_survey_audit','benefit_survey_participation'] LOOP
        EXECUTE format('ALTER TABLE public.%I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format('ALTER TABLE public.%I FORCE ROW LEVEL SECURITY', t);
        EXECUTE format('CREATE POLICY %I ON public.%I FOR ALL USING (is_service_role()) WITH CHECK (is_service_role())', t || '_all_service', t);
        EXECUTE format('REVOKE ALL ON TABLE public.%I FROM PUBLIC', t);
        IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'anon') THEN
            EXECUTE format('REVOKE ALL ON TABLE public.%I FROM anon', t);
        END IF;
        IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'authenticated') THEN
            EXECUTE format('REVOKE ALL ON TABLE public.%I FROM authenticated', t);
        END IF;
    END LOOP;
END $$;
