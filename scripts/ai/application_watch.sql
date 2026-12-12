-- A read-only inventory of public programme, link and form changes. No link
-- query strings, page text, application answers or account tables leave SQL.
WITH active AS MATERIALIZED (
  SELECT p.id, p.title, p.source_type,
    md5(jsonb_build_array(p.title,p.provider_name,p.official_url,p.application_method,
      p.application_start_at,p.deadline_at,p.application_end_at,p.benefit_valid_until,
      p.raw_payload#>'{detail,신청방법}',p.raw_payload#>'{detail,구비서류}',p.raw_payload->'aplyYmd')::text) AS notice
  FROM current_programs p
  WHERE p.is_active AND p.program_status IN ('open','active','always_open')
    AND (p.application_start_at IS NULL OR p.application_start_at<=now())
    AND (least(p.benefit_valid_until,p.deadline_at,p.application_end_at) IS NULL
      OR least(p.benefit_valid_until,p.deadline_at,p.application_end_at)>now())
), files AS (
  SELECT r.*, lower(substring(r.url from '^https://([^/?#:@]+)')) AS host,
    substring(r.url from '^https://[^/?#]+(/[^?#]*)') AS path
  FROM program_application_resources r JOIN active p ON p.id=r.program_id
  WHERE r.kind='template' AND r.status<>'rejected'
), approved AS (
  SELECT domain,allow_subdomains,allowed_path_prefixes FROM benefit_source_domains
  WHERE is_active AND verification_status='verified' AND crawl_allowed AND compliance_status='approved'
    AND robots_status='allowed' AND approval_expires_at>now() AND collection_mode='direct_public'
), unsafe AS (
  SELECT c.program_id,count(*) AS failures FROM program_link_candidates c JOIN active p ON p.id=c.program_id
  WHERE NOT c.free_text AND c.origin<>'rejected' AND (c.demoted OR c.check_status IN ('hard_fail','broken'))
  GROUP BY 1
)
SELECT jsonb_build_object('id',p.id,'title',left(p.title,200),'source',p.source_type,'notice',p.notice,
  'scan',a.outcome,'reader',a.reader,'reason',a.reason,
  'entry',md5(jsonb_build_array(e.url,e.status,e.access,e.valid_until<=now())::text),
  'state',coalesce(s.state,'missing'),'check',c.check_status,'kind',c.kind,
  'broken',coalesce(u.failures,0),'demoted',coalesce(c.demoted,false),
  'link',md5(jsonb_build_array(c.url,c.final_url,n.url,n.final_url)::text),
  'page',md5(jsonb_build_array(c.content_hash,n.content_hash)::text),
  'overdue',coalesce(c.next_check_at < now()-interval '1 day' AND c.check_status<>'skipped',false))
FROM active p LEFT JOIN program_link_selections s ON p.id=s.program_id
LEFT JOIN program_link_candidates c ON c.id=s.selected_id AND c.program_id=s.program_id
LEFT JOIN program_link_candidates n ON n.id=s.notice_id AND n.program_id=s.program_id
LEFT JOIN program_apply_link_scans a ON a.program_id=p.id
LEFT JOIN program_application_resources e ON e.id=a.resource_id AND e.program_id=p.id
LEFT JOIN unsafe u ON u.program_id=p.id
UNION ALL
SELECT jsonb_build_object('id',r.id,'program',r.program_id,'label',r.label,'host',r.host,
  'hash',r.content_hash,'status',r.status,'check',r.check_status,'error',r.last_failure_code,
  'expired',coalesce(r.valid_until<=now(),false),'url_hash',md5(r.url),
  'scope',coalesce(r.path !~ '(%|[.][.]|//)' AND EXISTS (
    SELECT FROM approved d WHERE (d.domain=r.host OR
      (d.allow_subdomains AND right(r.host,length(d.domain)+1)='.'||d.domain))
    AND EXISTS (SELECT FROM unnest(d.allowed_path_prefixes) prefix WHERE
      prefix='/' OR r.path=prefix OR (starts_with(r.path,prefix)
      AND (right(prefix,1)='/' OR substr(r.path,length(prefix)+1,1)='/')))),false))
FROM files r;
