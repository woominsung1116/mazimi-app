-- Read-only snapshot. No accounts, chat, vault, user selections or form values.
-- Do not distribute this input. The Rust inventory exports counts and labels.
\pset tuples_only on
\pset format unaligned
SELECT jsonb_build_object(
  'program',jsonb_build_object('id',p.id,'title',p.title,'program_type',p.program_type,
    'source_id',p.source_id,'source_type',p.source_type,'provider_name',p.provider_name,
    'official_url',p.official_url,'program_status',p.program_status,'is_active',p.is_active,
    'created_at',p.created_at,'updated_at',p.updated_at,'application_start_at',p.application_start_at,
    'application_end_at',p.application_end_at,'deadline_at',p.deadline_at,
    'benefit_valid_until',p.benefit_valid_until,'application_method',p.application_method,
    'benefit_category',p.benefit_category,'raw_payload',jsonb_strip_nulls(jsonb_build_object(
      '신청기한',p.raw_payload->'신청기한','aplyYmd',p.raw_payload->'aplyYmd',
      '전화문의',p.raw_payload->'전화문의','rprsCtadr',p.raw_payload->'rprsCtadr',
      '접수기관',p.raw_payload->'접수기관','상품명',p.raw_payload->'상품명',
      '운영기관명',p.raw_payload->'운영기관명','모집시작일',p.raw_payload->'모집시작일',
      '모집종료일',p.raw_payload->'모집종료일',
      'detail',jsonb_build_object('신청방법',p.raw_payload#>'{detail,신청방법}',
      '접수기관명',p.raw_payload#>'{detail,접수기관명}','applmetList',p.raw_payload#>'{detail,applmetList}')))),
  'state',s.state,
  'selected',CASE WHEN c.id IS NOT NULL THEN jsonb_build_object('url',c.url,'kind',c.kind,'access',c.access) END,
  'notice',CASE WHEN n.id IS NOT NULL THEN jsonb_build_object('url',n.url,'kind',n.kind,'access',n.access) END,
  'notice_ok',coalesce(n.check_status IN ('ok','skipped') AND NOT n.demoted AND NOT n.free_text AND n.origin<>'rejected',false),
  'application_ok',coalesce(c.check_status='ok' AND c.kind='application' AND NOT c.demoted AND NOT c.free_text AND c.origin<>'rejected',false),
  'verified',coalesce(r.verified,0),'candidates',coalesce(r.candidates,0),
  'document_list',exists(select 1 from program_documents d where d.program_id=p.id and d.is_required is distinct from false)
) FROM current_programs p
LEFT JOIN program_link_selections s ON s.program_id=p.id
LEFT JOIN program_link_candidates c ON c.program_id=p.id AND c.id=s.selected_id
LEFT JOIN program_link_candidates n ON n.program_id=p.id AND n.id=s.notice_id
LEFT JOIN (select program_id,count(*) filter(where status='verified') as verified,
           count(*) filter(where kind='template' and status='candidate') as candidates
           from program_application_resources group by program_id) r ON r.program_id=p.id
WHERE p.is_active AND p.program_status IN ('open','active','always_open') AND (p.application_start_at IS NULL OR p.application_start_at<=now()) AND (least(p.benefit_valid_until,p.deadline_at,p.application_end_at) IS NULL OR least(p.benefit_valid_until,p.deadline_at,p.application_end_at)>now())
ORDER BY p.id;
