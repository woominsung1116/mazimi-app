-- No page sentence in a public corporate summary (the 2026-12-09 rule
-- "공개 설명에 원문 인용 금지, 내부 근거 분리"), for the rows already written
-- before the worker stopped writing them (publish.rs, intake.rs and
-- doors/lifecycle.rs now write our Korean summary and keep the page's text
-- in normalized_payload.display_evidence, which no API serialises).
-- Idempotent and additive: every changed row is copied whole to
-- corporate_audit_fix_backup first (key `20261209-display:<id>`), nothing is
-- deleted, a row already moved is not matched again.
--
-- - issuer condition: an issuer's offer shown through intake (sponsor brand
--   with a holder field, no door, not curated) whose eligibility_condition
--   is `{holder template} · {the page's issuer line}` gets
--   `{holder template} · 세부 조건은 공식 페이지에서 확인`
--   (doors/lifecycle.rs condition; publish.rs condition_page_part no longer
--   accepts a page line there). Backed up as `20261209-condition:<id>`.
-- - verbatim: an auto-published offer (display = 'verbatim', no door) whose
--   summary is `{Korean summary} 원문: {sentences}[ 유의사항(원문): {notes}]`
--   keeps the Korean part as its summary; the whole old summary becomes its
--   display_evidence. Its conditions (normalized_payload.conditions) become
--   publish.rs display_conditions: `세부 조건은 공식 페이지에서 확인` when
--   the old summary carried notes and the eligibility condition does not
--   already say so, otherwise none (a quoted page condition goes). A summary
--   that holds 원문 in any other shape is left as it is with a NOTICE
--   (listed by the gate below).
-- - door: a hub offer (normalized_payload ? 'door') without display_evidence
--   gets the title, summary and condition doors/lifecycle.rs door_display
--   writes, from the same reading: its ledger row (corporate_door_offers by
--   program_id: quote, restriction, value, bound, tiers, end), the redeem
--   brand's name (redeem_brand_id) and the grantor brand's holder field and
--   name (the door's grantor_brand_id). The value is shown only when the
--   row line, without that brand name, the value (and 최대 for a bound) and
--   every 할인, keeps no letter or digit (rows.rs qualifier) and the row has
--   no restriction; otherwise the summary says a discount exists and leaves
--   condition and amount to the official page. The old summary (the hub's
--   row line) becomes its display_evidence. A row with no ledger row, an
--   unknown holder field or an unreadable value is left with a NOTICE.
-- Curated rows (display = 'curated', 20261209600001) are never touched.
-- Recommendations keep both kinds 확인 필요 (display stays 'verbatim').
--
-- Gate (run after deploy): scripts/sql/check-20261209-corporate-23.sql,
-- `still_quoting` must be empty.
--
-- Rollback (do not run automatically; the condition backups first, as they
-- were taken first):
--   UPDATE programs p SET title = b.before->>'title', summary = b.before->>'summary',
--          eligibility_condition = b.before->>'eligibility_condition',
--          normalized_payload = b.before->'normalized_payload'
--   FROM corporate_audit_fix_backup b
--   WHERE b.program_id = p.id AND b.fix_key LIKE '20261209-condition:%';
--   -- then the same with '20261209-display:%'

DO $split$
DECLARE
  r RECORD;
  v_korean TEXT;
  v_number TEXT;
  v_template TEXT;
  v_brand TEXT;
  v_rest TEXT;
  v_pattern TEXT;
  v_shown BOOLEAN;
  v_title TEXT;
  v_condition TEXT;
  v_notes TEXT;
  o RECORD;
  c_details CONSTANT TEXT := '세부 조건은 공식 페이지에서 확인';  -- lifecycle.rs DETAILS_ON_PAGE
BEGIN
  -- Issuer offers shown through intake: our note replaces the issuer line.
  FOR r IN
    SELECT p.*, t.template FROM programs p
    JOIN program_brands pb ON pb.program_id = p.id AND pb.relationship_type = 'sponsor'
    JOIN brands g ON g.id = pb.brand_id
    CROSS JOIN LATERAL (SELECT CASE g.holder_field
        WHEN 'telecom_carrier' THEN g.name || ' 휴대폰 이용 고객'
        WHEN 'card_issuers' THEN g.name || ' 보유 고객'
        WHEN 'pay_apps' THEN g.name || ' 결제 고객' END AS template) t
    WHERE p.program_type = 'corporate_benefit'
      AND NOT COALESCE(p.normalized_payload, '{}'::jsonb) ? 'door'
      AND p.normalized_payload->>'display' IS DISTINCT FROM 'curated'
      AND t.template IS NOT NULL
      AND left(p.eligibility_condition, length(t.template) + 3) = t.template || ' · '
      AND p.eligibility_condition <> t.template || ' · ' || c_details
    ORDER BY p.id
  LOOP
    INSERT INTO corporate_audit_fix_backup (fix_key, program_id, before, after)
    VALUES ('20261209-condition:' || r.id, r.id, to_jsonb(r) - 'search_tsv' - 'template',
            jsonb_build_object('eligibility_condition', r.template || ' · ' || c_details))
    ON CONFLICT (fix_key) DO NOTHING;
    UPDATE programs SET eligibility_condition = r.template || ' · ' || c_details, updated_at = now()
    WHERE id = r.id;
  END LOOP;

  -- Auto-published offers.
  FOR r IN
    SELECT p.* FROM programs p
    WHERE p.program_type = 'corporate_benefit'
      AND p.normalized_payload->>'display' = 'verbatim'
      AND NOT p.normalized_payload ? 'door'
      AND p.summary LIKE '%원문%'
    ORDER BY p.id
  LOOP
    v_korean := substring(r.summary FROM '^(.*?) 원문: .+$');
    IF v_korean IS NULL OR btrim(v_korean) = '' OR v_korean LIKE '%원문%' THEN
      RAISE NOTICE 'display split %: summary is not `{Korean} 원문: {sentences}`, left as it is', r.id;
      CONTINUE;
    END IF;
    -- publish.rs display_conditions.
    v_notes := CASE WHEN position('유의사항(원문):' IN r.summary) > 0
                    THEN btrim(substring(r.summary FROM position('유의사항(원문):' IN r.summary)
                                                       + length('유의사항(원문):'))) END;
    v_condition := CASE WHEN COALESCE(v_notes, '') <> ''
                         AND right(COALESCE(r.eligibility_condition, ''), length(c_details)) <> c_details
                        THEN c_details END;
    INSERT INTO corporate_audit_fix_backup (fix_key, program_id, before, after)
    VALUES ('20261209-display:' || r.id, r.id, to_jsonb(r) - 'search_tsv',
            jsonb_build_object('summary', btrim(v_korean), 'display_evidence', r.summary,
                               'conditions', v_condition))
    ON CONFLICT (fix_key) DO NOTHING;
    UPDATE programs
    SET summary = btrim(v_korean),
        normalized_payload = (normalized_payload - 'conditions')
            || jsonb_build_object('display_evidence', r.summary)
            || CASE WHEN v_condition IS NULL THEN '{}'::jsonb
                    ELSE jsonb_build_object('conditions', v_condition) END,
        updated_at = now()
    WHERE id = r.id;
  END LOOP;

  -- Hub (door) offers: lifecycle.rs door_display, statement for statement.
  FOR r IN
    SELECT p.* FROM programs p
    WHERE p.program_type = 'corporate_benefit'
      AND p.normalized_payload ? 'door'
      AND NOT p.normalized_payload ? 'display_evidence'
      AND p.normalized_payload->>'display' IS DISTINCT FROM 'curated'
    ORDER BY p.id
  LOOP
    SELECT d.quote, d.restriction, d.value_kind, d.value, d.upper_bound, d.tiers, d.ends_on,
           rb.name AS brand, g.name AS grantor, g.holder_field
    INTO o
    FROM corporate_door_offers d
    JOIN corporate_doors dr ON dr.id = d.door_id
    JOIN brands g ON g.id = dr.grantor_brand_id
    LEFT JOIN brands rb ON rb.id = d.redeem_brand_id
    WHERE d.program_id = r.id
    ORDER BY d.last_seen_at DESC, d.id LIMIT 1;
    IF NOT FOUND THEN
      RAISE NOTICE 'display split %: no ledger row for this hub offer, left as it is', r.id;
      CONTINUE;
    END IF;
    -- HolderField::condition_template.
    v_template := CASE o.holder_field
      WHEN 'telecom_carrier' THEN o.grantor || ' 휴대폰 이용 고객'
      WHEN 'card_issuers' THEN o.grantor || ' 보유 고객'
      WHEN 'pay_apps' THEN o.grantor || ' 결제 고객'
    END;
    IF v_template IS NULL OR o.value !~ '^[0-9]+(\.[0-9]+)?$'
       OR o.value_kind NOT IN ('krw', 'discount_percent') THEN
      RAISE NOTICE 'display split %: door reading incomplete, left as it is', r.id;
      CONTINUE;
    END IF;
    v_brand := btrim(COALESCE(o.brand, ''));
    -- rows.rs qualifier.
    v_rest := o.quote;
    IF v_brand <> '' THEN
      v_rest := replace(v_rest, v_brand, ' ');
    END IF;
    v_pattern := CASE o.value_kind
      WHEN 'krw' THEN replace(array_to_string(regexp_split_to_array(o.value, ''), ',?'), '.', '\.') || '\s*원'
      ELSE replace(o.value, '.', '\.') || '\s*%'
    END;
    v_rest := regexp_replace(v_rest, '(^|[^0-9.,])' || v_pattern, '\1 ', 'g');
    IF o.upper_bound THEN
      v_rest := replace(v_rest, '최대', ' ');
    END IF;
    v_rest := regexp_replace(replace(v_rest, '할인', ' '), '[^0-9A-Za-z가-힣]', '', 'g');
    v_shown := v_rest = '' AND btrim(COALESCE(o.restriction, '')) = '';
    v_number := CASE o.value_kind
      WHEN 'krw' THEN to_char(o.value::numeric, 'FM999,999,999,999') || '원'
      ELSE o.value || '%'
    END;
    IF o.upper_bound THEN
      v_number := '최대 ' || v_number;
    END IF;
    -- rows.rs title_for.
    v_title := o.grantor || ' · '
      || array_to_string(ARRAY[NULLIF(v_brand, ''), CASE WHEN v_shown THEN v_number END, '할인'], ' ')
      || CASE WHEN v_shown AND o.tiers = 'every_tier_minimum' THEN ' (등급별 최솟값)' ELSE '' END;
    v_condition := v_template || CASE WHEN v_shown THEN '' ELSE ' · ' || c_details END;
    v_korean := v_template || '은 '
      || CASE WHEN v_brand = '' THEN '' ELSE v_brand || '에서 ' END
      || CASE WHEN v_shown THEN v_number || ' 할인을 받을 수 있습니다.'
              ELSE '할인 혜택을 받을 수 있습니다. 조건과 금액은 공식 페이지에서 확인해 주세요.' END
      || CASE WHEN v_shown AND o.tiers = 'every_tier_minimum'
              THEN ' 등급마다 할인이 다르며, 가장 낮은 등급 기준입니다.' ELSE '' END
      || CASE WHEN o.ends_on IS NULL THEN ''
              ELSE to_char(o.ends_on, ' YYYY"년" FMMM"월" FMDD"일까지입니다."') END;
    INSERT INTO corporate_audit_fix_backup (fix_key, program_id, before, after)
    VALUES ('20261209-display:' || r.id, r.id, to_jsonb(r) - 'search_tsv',
            jsonb_build_object('title', v_title, 'summary', v_korean, 'eligibility_condition', v_condition,
                               'display_evidence', r.summary))
    ON CONFLICT (fix_key) DO NOTHING;
    UPDATE programs
    SET title = v_title, summary = v_korean, eligibility_condition = v_condition,
        normalized_payload = normalized_payload || jsonb_build_object('display_evidence', COALESCE(r.summary, '')),
        updated_at = now()
    WHERE id = r.id;
  END LOOP;
END
$split$;
