-- Read only. Names for file review, no download links or user data.
\pset tuples_only on
\pset format unaligned
SELECT jsonb_build_object('id',r.program_id,'resource',r.id,
  'host',split_part(r.url,'/',3),'label',left(r.label,140),
  'check',r.check_status,'problem',r.last_failure_code,'format',r.file_format,
  'has_hash',r.content_hash IS NOT NULL)
FROM current_programs p JOIN program_application_resources r ON p.id=r.program_id
WHERE p.is_active AND p.program_status IN ('open','active','always_open') AND (p.application_start_at IS NULL OR p.application_start_at<=now()) AND (least(p.benefit_valid_until,p.deadline_at,p.application_end_at) IS NULL OR least(p.benefit_valid_until,p.deadline_at,p.application_end_at)>now()) AND r.status='candidate' AND r.kind='template'
ORDER BY 1;
