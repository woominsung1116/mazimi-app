SET LOCAL lock_timeout = '5s';
-- sqlx runs this file in one transaction, so the setting lasts until commit.
-- CREATE TRIGGER waits for open writes to `programs`. If another session holds
-- the table, the file fails after 5s, leaves nothing behind and can be run
-- again.

-- What an operator corrects on a programme outlives every collection, replay
-- and maintenance step.
--
-- program_ai_field_overrides already held one value per programme and field
-- that wins over the source (an approved AI value). It now also holds an
-- operator's: origin = 'operator', any editable field, "no value" included.
-- One row per field, so the later decision of a person replaces the earlier.
--
--   operator_value     what the operator set (JSON null = emptied)
--   source_value       what the source said when it was corrected
--   source_now         what the source says since it changed that field
--                      (NULL = unchanged): the row waits for an operator
--   approved_by, approved_at, note   who, when, why
--
-- The trigger programs_keep_operator_corrections applies the rows to every
-- UPDATE of programs, whoever writes it, so no write path has to know of them.
-- To change a corrected field, write the correction first, then the programme.
-- A correction ends when an operator lifts it or the source comes to agree.
--
-- Two columns can only be stored together: start <= end, min_age <= max_age.
-- When the source moves the other half past a corrected one (the next yearly
-- round), keeping the correction would have the whole row refused. Then the
-- source's pair is stored and the correction set aside (origin = 'set_aside'):
-- it no longer applies and waits for an operator. A corrected title that the
-- issuer rule refuses (check_issuer_redeem) is set aside the same way. No
-- other check of programs joins two correctable columns.
--
-- program_admin_changes: old and new value of every operator change, and what
-- the source did to a corrected field.
--
-- Additive. The previous release keeps working: its collection cannot undo a
-- correction. Its edit form cannot change a corrected field either; after
-- rolling the images back for long, run
--   ALTER TABLE programs DISABLE TRIGGER programs_keep_operator_corrections;
-- Rollback of the schema (do not run automatically): DROP TRIGGER
-- programs_keep_operator_corrections ON programs; DROP FUNCTION
-- programs_keep_operator_corrections(), program_field_value(text, jsonb),
-- program_sido(text), open_correction_review(uuid),
-- correction_needs_review(uuid, text), title_names_redeem_brand(uuid, text);
-- restore check_issuer_redeem() as in 20261107000001_issuer_redeem_model.sql;
-- DELETE FROM program_ai_field_overrides WHERE origin <> 'ai'; restore its two
-- checks as in 20261010000001_ai_extraction.sql and NOT NULL on candidate_id;
-- DROP TABLE program_admin_changes.

ALTER TABLE program_ai_field_overrides
    ADD COLUMN origin            TEXT NOT NULL DEFAULT 'ai' CHECK (origin IN ('ai', 'operator', 'set_aside')),
    ADD COLUMN operator_value    JSONB,
    ADD COLUMN source_value      JSONB,
    ADD COLUMN source_now        JSONB,
    ADD COLUMN source_changed_at TIMESTAMPTZ,
    ADD COLUMN note              TEXT CHECK (char_length(note) <= 1000),
    ALTER COLUMN candidate_id DROP NOT NULL,
    DROP CONSTRAINT program_ai_field_overrides_field_check,
    DROP CONSTRAINT program_ai_field_overrides_check,
    ADD CONSTRAINT program_ai_field_overrides_field_check CHECK (field IN (
        'program_type', 'title', 'summary', 'provider_name', 'official_url', 'program_status',
        'application_start_at', 'application_end_at', 'benefit_amount_monthly',
        'benefit_amount_semester', 'benefit_amount_once', 'min_age', 'max_age', 'regions',
        'deadline_at', 'company_name', 'benefit_category', 'provider_kind', 'benefit_valid_until')),
    ADD CONSTRAINT program_ai_field_overrides_check CHECK (
        (origin <> 'ai' AND candidate_id IS NULL AND operator_value IS NOT NULL
            AND source_value IS NOT NULL AND (origin = 'operator' OR source_now IS NOT NULL)
            AND (source_now IS NULL) = (source_changed_at IS NULL))
        OR (origin = 'ai' AND candidate_id IS NOT NULL AND operator_value IS NULL AND (
            (field IN ('min_age', 'max_age') AND int_value BETWEEN 0 AND 100
                AND int_value IS NOT NULL AND timestamp_value IS NULL)
            OR (field IN ('application_start_at', 'application_end_at')
                AND timestamp_value IS NOT NULL AND int_value IS NULL))));

COMMENT ON TABLE program_ai_field_overrides IS
    'One value per programme and field that wins over the source: an approved AI value while the notice is unchanged (origin ai), or an operator''s correction until it is lifted (origin operator). Origin set_aside: a correction that no longer fits the source''s other values and waits for an operator.';

CREATE TABLE program_admin_changes (
    id          BIGSERIAL   PRIMARY KEY,
    program_id  UUID        NOT NULL REFERENCES programs(id) ON DELETE CASCADE,
    changed_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- NULL: the source, not a person
    admin_id    UUID        REFERENCES users(id) ON DELETE SET NULL,
    action      TEXT        NOT NULL CHECK (action IN (
        'create', 'edit', 'keep', 'lift', 'publish', 'hide',
        'source_changed', 'source_agreed', 'ended', 'set_aside')),
    field       TEXT,
    old_value   JSONB,
    new_value   JSONB,
    note        TEXT        CHECK (char_length(note) <= 1000)
);
CREATE INDEX idx_program_admin_changes_program ON program_admin_changes (program_id, id DESC);
CREATE INDEX idx_program_admin_changes_admin ON program_admin_changes (admin_id);

COMMENT ON TABLE program_admin_changes IS
    'Old and new value of every operator change to a programme, and what the source did to a corrected field.';

DO $rls$
DECLARE
  client_role text;
BEGIN
  ALTER TABLE public.program_admin_changes ENABLE ROW LEVEL SECURITY;
  ALTER TABLE public.program_admin_changes FORCE ROW LEVEL SECURITY;
  REVOKE ALL ON TABLE public.program_admin_changes FROM PUBLIC;
  FOREACH client_role IN ARRAY ARRAY['anon', 'authenticated'] LOOP
    IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = client_role) THEN
      EXECUTE format('REVOKE ALL ON TABLE public.program_admin_changes FROM %I', client_role);
    END IF;
  END LOOP;
  CREATE POLICY program_admin_changes_all_service ON public.program_admin_changes
    FOR ALL USING (is_service_role()) WITH CHECK (is_service_role());
END
$rls$;

-- The operator's review list is the one of the data quality issues.
ALTER TABLE program_data_quality_issues
    DROP CONSTRAINT program_data_quality_issues_issue_code_check,
    ADD CONSTRAINT program_data_quality_issues_issue_code_check CHECK (issue_code IN (
        'invalid_title', 'invalid_age_range', 'negative_benefit_amount',
        'invalid_date_range', 'unknown_region', 'missing_official_url',
        'missing_brand_link', 'missing_source_monitor',
        -- the source changed a corrected field; the corrected window ended and
        -- the notice states a later round; the corrected row was merged away
        'corrected_field_changed', 'corrected_window_ended', 'corrected_row_merged'));

-- Whether the review `p_code` of a corrected programme still has a cause.
CREATE FUNCTION correction_needs_review(p_id uuid, p_code text) RETURNS boolean
    LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$
    SELECT CASE p_code
        WHEN 'corrected_field_changed' THEN EXISTS (
            SELECT 1 FROM program_ai_field_overrides
             WHERE program_id = p_id AND source_now IS NOT NULL)
        WHEN 'corrected_row_merged' THEN EXISTS (
            SELECT 1 FROM programs p JOIN program_ai_field_overrides o ON o.program_id = p.id
             WHERE p.id = p_id AND o.origin = 'operator'
               AND NOT p.is_active AND p.retirement_reason = 'duplicate')
        WHEN 'corrected_window_ended' THEN EXISTS (
            SELECT 1 FROM programs p JOIN program_ai_field_overrides o ON o.program_id = p.id
              CROSS JOIN LATERAL jsonb_array_elements(
                  CASE WHEN jsonb_typeof(p.normalized_payload->'application_rounds') = 'array'
                       THEN p.normalized_payload->'application_rounds' ELSE '[]' END) round
             WHERE p.id = p_id AND o.origin = 'operator'
               AND o.field IN ('application_start_at', 'application_end_at')
               AND p.application_end_at <= now() AND (round->>'end')::timestamptz > now()
               AND (p.is_active OR p.retirement_reason = 'expired'))
    END
$$;

-- Opens the review of the corrected fields whose source changed.
CREATE FUNCTION open_correction_review(p_id uuid) RETURNS void
    LANGUAGE sql SET search_path = pg_catalog, public AS $$
    INSERT INTO program_data_quality_issues (program_id, issue_code, original_value)
    SELECT p_id, 'corrected_field_changed',
           jsonb_object_agg(field, jsonb_build_object(
               'operator', operator_value, 'source', source_now))
      FROM program_ai_field_overrides
     WHERE program_id = p_id AND source_now IS NOT NULL
    HAVING count(*) > 0
    ON CONFLICT (program_id, issue_code) DO UPDATE SET
        original_value = EXCLUDED.original_value, status = 'open',
        resolution_note = NULL, resolved_at = NULL, last_detected_at = now()
$$;

-- One spelling per value of a programs column, so that two can be compared:
-- a day in one time zone, a list of regions in one order.
CREATE FUNCTION program_field_value(p_field text, p_value jsonb) RETURNS jsonb
    LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$
    SELECT CASE WHEN p_field = 'regions' AND jsonb_typeof(v) = 'array'
                THEN (SELECT COALESCE(jsonb_agg(r ORDER BY r), '[]'::jsonb)
                        FROM (SELECT DISTINCT jsonb_array_elements_text(v) AS r) d)
                ELSE v END
      FROM (SELECT to_jsonb(jsonb_populate_record(NULL::public.programs,
                        jsonb_build_object(p_field, p_value)))->p_field AS v) t
$$;

-- The sido of a district code (core structural::district_region; a test ties
-- the two).
CREATE FUNCTION program_sido(p_code text) RETURNS text
    LANGUAGE sql IMMUTABLE PARALLEL SAFE SET search_path = pg_catalog AS $$
    SELECT CASE left(p_code, 2)
        WHEN '11' THEN 'seoul' WHEN '26' THEN 'busan' WHEN '27' THEN 'daegu'
        WHEN '28' THEN 'incheon' WHEN '29' THEN 'gwangju' WHEN '30' THEN 'daejeon'
        WHEN '31' THEN 'ulsan' WHEN '36' THEN 'sejong' WHEN '41' THEN 'gyeonggi'
        WHEN '42' THEN 'gangwon' WHEN '51' THEN 'gangwon' WHEN '43' THEN 'chungbuk'
        WHEN '44' THEN 'chungnam' WHEN '45' THEN 'jeonbuk' WHEN '52' THEN 'jeonbuk'
        WHEN '46' THEN 'jeonnam' WHEN '47' THEN 'gyeongbuk' WHEN '48' THEN 'gyeongnam'
        WHEN '50' THEN 'jeju' END
$$;

CREATE FUNCTION programs_keep_operator_corrections() RETURNS trigger
    LANGUAGE plpgsql SET search_path = pg_catalog, public AS $$
DECLARE
    c        record;
    written  jsonb;
    have     jsonb;
    mine     jsonb;
    was      jsonb;
    says     jsonb;
    source   jsonb := '{}';
    pair     text[];
    ended    text;
    changed  boolean := false;
BEGIN
    -- By field name: the window comes before the status that depends on it.
    FOR c IN SELECT field, origin, operator_value, source_value, source_now
               FROM program_ai_field_overrides
              WHERE program_id = NEW.id AND origin <> 'ai' ORDER BY field
    LOOP
        written := COALESCE(written, to_jsonb(NEW) - 'raw_payload');
        have := program_field_value(c.field, written->c.field);
        mine := program_field_value(c.field, c.operator_value);
        was  := program_field_value(c.field, COALESCE(c.source_now, c.source_value));
        -- What the source says: its own record where the row keeps one.
        says := CASE
            WHEN jsonb_typeof(NEW.normalized_payload) = 'object' AND NEW.normalized_payload ? c.field
                THEN program_field_value(c.field, NEW.normalized_payload->c.field)
            WHEN have <> mine THEN have
            ELSE was END;
        ended := NULL;
        IF c.field = 'program_status' THEN
            -- A closing or a hold takes the row off the list: that is no
            -- statement of the source against the correction.
            CONTINUE WHEN NOT NEW.is_active AND NEW.program_status IN ('closed', 'review_required');
            -- "예정" is over on the day it names.
            IF mine = '"upcoming"' AND NEW.application_start_at <= now() THEN
                ended := 'ended';
            END IF;
        END IF;
        -- Only a source that comes to agree: an operator may also have
        -- decided for the source's own value, against a later step that
        -- replaces it.
        IF says = mine AND have = mine AND program_field_value(c.field, c.source_value) <> mine THEN
            ended := 'source_agreed';
        END IF;
        IF ended IS NOT NULL THEN
            DELETE FROM program_ai_field_overrides WHERE program_id = NEW.id AND field = c.field;
            INSERT INTO program_admin_changes (program_id, action, field, old_value, new_value)
            VALUES (NEW.id, ended, c.field, c.operator_value, says);
            changed := true;
            CONTINUE;
        END IF;
        IF c.origin = 'operator' AND have <> mine THEN
            NEW := jsonb_populate_record(NEW, jsonb_build_object(c.field, c.operator_value));
        END IF;
        IF says <> was THEN
            changed := true;
            IF c.origin = 'operator' AND says = program_field_value(c.field, c.source_value) THEN
                UPDATE program_ai_field_overrides SET source_now = NULL, source_changed_at = NULL
                 WHERE program_id = NEW.id AND field = c.field;
            ELSE
                UPDATE program_ai_field_overrides SET source_now = says, source_changed_at = now()
                 WHERE program_id = NEW.id AND field = c.field;
            END IF;
            INSERT INTO program_admin_changes (program_id, action, field, old_value, new_value)
            VALUES (NEW.id, 'source_changed', c.field, was, says);
        END IF;
        IF c.origin = 'operator' THEN
            source := source || jsonb_build_object(c.field, says);
        END IF;
    END LOOP;
    IF written IS NULL THEN
        RETURN NEW;
    END IF;

    FOREACH pair SLICE 1 IN ARRAY ARRAY[['application_start_at', 'application_end_at'],
                                        ['min_age', 'max_age']]
    LOOP
        CONTINUE WHEN NOT source ?| pair OR NOT CASE pair[1]
            WHEN 'min_age' THEN COALESCE(NEW.min_age > NEW.max_age, false)
            ELSE COALESCE(NEW.application_start_at > NEW.application_end_at, false) END;
        NEW := jsonb_populate_record(NEW, (
            SELECT jsonb_object_agg(key, value) FROM jsonb_each(source) WHERE key = ANY(pair)));
        INSERT INTO program_admin_changes (program_id, action, field, old_value, new_value)
        SELECT NEW.id, 'set_aside', o.field, o.operator_value, source->o.field
          FROM program_ai_field_overrides o
         WHERE o.program_id = NEW.id AND o.origin = 'operator' AND o.field = ANY(pair);
        UPDATE program_ai_field_overrides
           SET origin = 'set_aside', source_now = source->field,
               source_changed_at = COALESCE(source_changed_at, now())
         WHERE program_id = NEW.id AND origin = 'operator' AND field = ANY(pair);
        changed := true;
    END LOOP;

    -- What the notice's text and districts add to the ages and regions speaks
    -- of the source's values, not of the corrected ones.
    IF jsonb_typeof(NEW.normalized_payload) = 'object' AND EXISTS (
        SELECT 1 FROM program_ai_field_overrides WHERE program_id = NEW.id
           AND origin = 'operator' AND field IN ('min_age', 'max_age')) THEN
        NEW.normalized_payload := NEW.normalized_payload #- '{eligibility_text,age}';
    END IF;
    IF EXISTS (SELECT 1 FROM program_ai_field_overrides WHERE program_id = NEW.id
                AND origin = 'operator' AND field = 'regions') THEN
        IF jsonb_typeof(NEW.normalized_payload) = 'object' THEN
            NEW.normalized_payload := NEW.normalized_payload - 'scope_note';
        END IF;
        IF cardinality(NEW.region_districts) > 0 THEN
            NEW.region_districts := NULLIF(ARRAY(
                SELECT d FROM unnest(NEW.region_districts) WITH ORDINALITY u(d, n)
                 WHERE program_sido(d) = ANY(NEW.regions) ORDER BY n), '{}');
        END IF;
    END IF;

    IF changed THEN
        PERFORM open_correction_review(NEW.id);
        UPDATE program_data_quality_issues SET status = 'resolved', resolved_at = now()
         WHERE program_id = NEW.id AND issue_code = 'corrected_field_changed'
           AND status <> 'resolved'
           AND NOT correction_needs_review(NEW.id, 'corrected_field_changed');
    END IF;
    -- Behind a copy nobody corrected, users see the source's value again.
    IF NEW.retirement_reason = 'duplicate' AND OLD.retirement_reason IS DISTINCT FROM 'duplicate' THEN
        INSERT INTO program_data_quality_issues (program_id, issue_code, original_value)
        SELECT NEW.id, 'corrected_row_merged', jsonb_object_agg(field, operator_value)
          FROM program_ai_field_overrides WHERE program_id = NEW.id AND origin = 'operator'
        HAVING count(*) > 0
        ON CONFLICT (program_id, issue_code) DO UPDATE SET
            original_value = EXCLUDED.original_value, status = 'open',
            resolution_note = NULL, resolved_at = NULL, last_detected_at = now();
    ELSIF OLD.retirement_reason = 'duplicate' AND NEW.retirement_reason IS DISTINCT FROM 'duplicate' THEN
        UPDATE program_data_quality_issues SET status = 'resolved', resolved_at = now()
         WHERE program_id = NEW.id AND issue_code = 'corrected_row_merged' AND status <> 'resolved';
    END IF;
    RETURN NEW;
END
$$;

-- BEFORE triggers run by name: this one before programs_set_categories and
-- trig_programs_search_tsv, which derive from the corrected values.
CREATE TRIGGER programs_keep_operator_corrections
    BEFORE UPDATE ON programs
    FOR EACH ROW EXECUTE FUNCTION programs_keep_operator_corrections();

-- Whether an issuer's offer would be titled by the brand it is redeemed at.
CREATE FUNCTION title_names_redeem_brand(p_id uuid, p_title text) RETURNS boolean
    LANGUAGE sql STABLE SET search_path = pg_catalog, public AS $$
    SELECT EXISTS (
        SELECT 1 FROM program_brands r JOIN brands b ON b.id = r.brand_id
         WHERE r.program_id = p_id AND r.relationship_type = 'redeemable_at'
           AND EXISTS (SELECT 1 FROM program_brands s
                        WHERE s.program_id = p_id AND s.relationship_type = 'sponsor')
           AND NOT EXISTS (SELECT 1 FROM program_brands s
                            WHERE s.program_id = p_id AND s.relationship_type = 'sponsor'
                              AND s.brand_id = r.brand_id)
           AND left(lower(btrim(p_title)), length(lower(btrim(b.name)))) = lower(btrim(b.name)))
$$;

-- As in 20261107000001_issuer_redeem_model.sql, but a corrected title that a
-- new brand link makes invalid gives way to the source's, which is checked in
-- its turn.
CREATE OR REPLACE FUNCTION check_issuer_redeem() RETURNS trigger
LANGUAGE plpgsql SET search_path = public AS $fn$
DECLARE
    -- program_brands rows carry program_id; programs rows are the programme.
    pid UUID := COALESCE((to_jsonb(NEW)->>'program_id')::uuid, (to_jsonb(NEW)->>'id')::uuid);
    p RECORD;
    was JSONB;
    says JSONB;
BEGIN
    SELECT title, eligibility_condition INTO p FROM programs WHERE id = pid;
    IF NOT FOUND THEN
        RETURN NULL;
    END IF;
    IF EXISTS (
        SELECT 1 FROM program_brands s
        JOIN program_brands r ON r.program_id = s.program_id
         AND r.relationship_type = 'redeemable_at' AND r.brand_id <> s.brand_id
        WHERE s.program_id = pid AND s.relationship_type = 'sponsor'
    ) THEN
        IF p.eligibility_condition IS NULL OR btrim(p.eligibility_condition) = '' THEN
            RAISE EXCEPTION 'issuer offer % needs its eligibility_condition', pid
                USING ERRCODE = 'check_violation';
        END IF;
        IF title_names_redeem_brand(pid, p.title) THEN
            UPDATE program_ai_field_overrides
               SET origin = 'set_aside', source_now = COALESCE(source_now, source_value),
                   source_changed_at = COALESCE(source_changed_at, now())
             WHERE program_id = pid AND field = 'title' AND origin = 'operator'
            RETURNING operator_value, source_now INTO was, says;
            IF NOT FOUND THEN
                RAISE EXCEPTION 'issuer offer % is titled by its redeem brand', pid
                    USING ERRCODE = 'check_violation';
            END IF;
            INSERT INTO program_admin_changes (program_id, action, field, old_value, new_value)
            VALUES (pid, 'set_aside', 'title', was, says);
            PERFORM open_correction_review(pid);
            UPDATE programs SET title = says #>> '{}', updated_at = now() WHERE id = pid;
        END IF;
    END IF;
    RETURN NULL;
END
$fn$;

-- Corrections made before this table held them, as far as they still stand: a
-- field that differs from the source's own record on a row an operator saved
-- after that record was last written. An approved AI value and a window the
-- daily step moved to a later round are no operator's.
INSERT INTO program_ai_field_overrides
    (program_id, field, origin, operator_value, source_value, int_value, timestamp_value,
     approved_by, approved_at, note)
SELECT p.id, f.field, 'operator', v.stored, v.source,
       CASE WHEN f.field IN ('min_age', 'max_age') THEN (v.stored #>> '{}')::int END,
       CASE WHEN f.field LIKE 'application%' THEN (v.stored #>> '{}')::timestamptz END,
       edit.admin_id, edit.accessed_at, '이전 편집에서 옮김'
  FROM (SELECT DISTINCT ON (l.path) l.path, l.accessed_at, u.id AS admin_id
          FROM admin_access_logs l LEFT JOIN users u ON u.id = l.admin_id
         WHERE l.method = 'PUT' AND l.status = 200
           AND l.path ~ '^/api/v1/admin/programs/[0-9a-f-]{36}$'
         ORDER BY l.path, l.accessed_at DESC) edit
  JOIN programs p ON p.id = right(edit.path, 36)::uuid
   AND edit.accessed_at > p.normalized_at AND jsonb_typeof(p.normalized_payload) = 'object'
 CROSS JOIN unnest(ARRAY['program_type', 'title', 'summary', 'provider_name', 'official_url',
     'application_start_at', 'application_end_at', 'min_age', 'max_age', 'regions',
     'company_name', 'benefit_category', 'provider_kind']) AS f(field)
 CROSS JOIN LATERAL (
     SELECT program_field_value(f.field, to_jsonb(p)->f.field) AS stored,
            program_field_value(f.field, p.normalized_payload->f.field) AS source) v
 WHERE p.normalized_payload ? f.field AND v.stored <> v.source
   AND (f.field <> 'official_url' OR p.official_url = p.admin_official_url)
   AND NOT (f.field LIKE 'application%' AND p.normalized_payload ? 'application_rounds')
ON CONFLICT (program_id, field) DO NOTHING;

INSERT INTO program_admin_changes
    (program_id, changed_at, admin_id, action, field, old_value, new_value, note)
SELECT program_id, approved_at, approved_by, 'edit', field, source_value, operator_value, note
  FROM program_ai_field_overrides WHERE origin = 'operator';
