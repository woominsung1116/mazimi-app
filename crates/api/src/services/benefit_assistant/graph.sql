-- One public catalogue fact sheet per ranked seed. No user joins, private
-- URLs, raw payloads or profile-derived reasons. Caller supplies ranked IDs.
SELECT p.id, jsonb_strip_nulls(jsonb_build_object(
 'title', left(p.title, 140),
 'source', p.source_type,
 'deadline', least(p.benefit_valid_until, p.deadline_at, p.application_end_at),
 'relations', jsonb_strip_nulls(jsonb_build_object(
   'type', p.program_type,
   'field', p.field_category,
   'provider', nullif(left(trim(p.provider_name), 100), ''),
   'region', p.regions,
   'enrollment', ARRAY(SELECT DISTINCT status
      FROM jsonb_array_elements_text(CASE WHEN jsonb_typeof(p.normalized_payload->'enrollment_statuses')='array'
           THEN p.normalized_payload->'enrollment_statuses' ELSE '[]'::jsonb END) status
      WHERE status IN ('enrolled','on_leave','graduated','prospective','graduating') ORDER BY status),
   'redeemable_at', ARRAY(SELECT DISTINCT b.name FROM program_brands pb
      JOIN brands b ON b.id=pb.brand_id AND b.is_active
      WHERE pb.program_id=p.id AND pb.relationship_type='redeemable_at' ORDER BY b.name LIMIT 12),
   'required_document', ARRAY(SELECT DISTINCT left(trim(document_name), 80)
      FROM program_documents WHERE program_id=p.id AND is_required IS TRUE ORDER BY 1 LIMIT 8),
   'application_host', (SELECT c.host FROM program_link_selections s
      JOIN program_link_candidates c ON c.program_id=s.program_id AND c.id=s.selected_id
      WHERE s.program_id=p.id AND s.state='selected' AND c.kind='application'
        AND c.check_status='ok' AND NOT c.free_text AND NOT c.demoted
        AND c.origin<>'rejected' AND c.url NOT LIKE '%&amp;%')
  ))
)) AS fact
FROM current_programs p WHERE p.id = ANY($1::uuid[]) AND (/*available*/)
