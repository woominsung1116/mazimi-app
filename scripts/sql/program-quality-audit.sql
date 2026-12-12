-- One row per current programme. psql -X --csv -f scripts/sql/program-quality-audit.sql
-- The resolver's notice, not a guessed replacement or the user's apply channel.
-- No user tables, raw payloads, private URLs or contact details in the output.
-- Counts are triage indicators. A short summary, crawler block or portal kind
-- does not establish that a link is broken or a benefit is invalid.
WITH inventory AS (
 SELECT p.id,p.source_type,p.program_type,p.title,p.provider_name,
        (least(p.application_end_at,p.deadline_at,p.benefit_valid_until)
          AT TIME ZONE 'Asia/Seoul')::date AS deadline,
        COALESCE(s.state,'pending') AS selection,n.kind AS notice_kind,n.host,
        n.check_status,n.http_status,(n.checked_at AT TIME ZONE 'Asia/Seoul')::date AS last_check,
        n.url ~* '^https://[^/]+/?$' AS root_only,
        CASE WHEN n.kind='information' THEN
          CASE p.source_type
            WHEN 'gov_benefits' THEN coalesce(substring(n.url FROM '[?&]svcId=([^&#]+)'),substring(n.url FROM '/rcvfvrSvc/dtlEx/([^/?#]+)'))=p.source_id
            WHEN 'youth_center' THEN substring(n.url FROM '/ythPlcyDetail/([^/?#]+)')=p.source_id
            WHEN 'local_welfare' THEN substring(n.url FROM '[?&]wlfareInfoId=([^&#]+)')=replace(p.source_id,'local_welfare_','')
            WHEN 'national_welfare' THEN substring(n.url FROM '[?&]wlfareInfoId=([^&#]+)')=replace(p.source_id,'national_welfare_','')
          END END AS detail_id_matches,
        CASE WHEN n.url IS NOT NULL THEN count(*) OVER(PARTITION BY n.url) END AS shared_url_count,
        c.kind AS selected_kind,c.check_status AS selected_check,
        CASE WHEN p.official_url IS NULL THEN 'absent' WHEN p.official_url ~* '^https://' THEN 'https' ELSE 'other' END AS upstream_scheme,
        length(btrim(coalesce(p.summary,''))) AS summary_chars,
        nullif(btrim(p.summary),'')=btrim(p.title) AS title_only,
        p.source_type='gov_benefits' AND nullif(btrim(p.raw_payload->>'지원내용'),'') IS NOT NULL
          AND position(btrim(p.raw_payload->>'지원내용') in coalesce(p.summary,''))=0 AS separate_support_text,
        nullif(btrim(p.normalized_payload->>'conditions'),'') IS NULL AND
          CASE p.source_type
            WHEN 'gov_benefits' THEN coalesce(p.raw_payload->>'지원대상',p.raw_payload->>'선정기준')
            WHEN 'scholarship' THEN coalesce(p.raw_payload->>'특정자격 상세내용',p.raw_payload->>'추천필요여부 상세내용')
            WHEN 'national_welfare' THEN coalesce(p.raw_payload#>>'{detail,tgtrDtlCn}',p.raw_payload#>>'{detail,slctCritCn}')
            WHEN 'youth_center' THEN coalesce(p.raw_payload->>'addAplyQlfcCndCn',p.raw_payload->>'ptcpPrpTrgtCn')
          END IS NOT NULL AS separate_criteria,
        p.source_type='scholarship' AND p.screening_method IS NULL
          AND nullif(btrim(p.raw_payload->>'선발방법 상세내용'),'') IS NOT NULL AS missing_screening,
        coalesce(concat_ws(' ',p.application_method,p.raw_payload->>'추천필요여부 상세내용',
          p.raw_payload#>>'{detail,신청방법}',p.raw_payload->>'신청기한',p.raw_payload->>'aplyYmd')
          ~ '(추천|[[:space:]]내부[[:space:]]*마감|기관별|학교별|별도[[:space:]]*마감)',false) AS check_intermediary,
        coalesce(p.application_method,'')='' AND coalesce(p.raw_payload#>>'{detail,신청방법}','')=''
          AND p.raw_payload#>'{detail,applmetList}' IS NULL AS no_method_text,
        length(coalesce(p.raw_payload->>'지원내용','')) > length(coalesce(p.summary,'')) AS longer_support,
        CASE WHEN p.application_end_at IS NULL AND p.deadline_at IS NULL AND p.benefit_valid_until IS NULL
             THEN (SELECT max(m[1]::int) FROM regexp_matches(
                 coalesce(p.raw_payload->>'신청기한',p.raw_payload->>'aplyYmd',''),
                 '(20[0-9]{2})','g') m) < extract(year FROM now() AT TIME ZONE 'Asia/Seoul')
             ELSE false END AS past_year_only,
        CASE WHEN n.check_status IN ('hard_fail','soft_fail','blocked') THEN EXISTS (
         SELECT FROM program_link_candidates a WHERE a.program_id=p.id AND a.id<>n.id
           AND a.kind='information' AND a.check_status IN ('skipped','ok')
           AND a.origin<>'rejected' AND NOT a.demoted AND NOT a.free_text AND (
             (p.source_type='youth_center' AND a.url='https://www.youthcenter.go.kr/youthPolicy/ythPlcyTotalSearch/ythPlcyDetail/'||p.source_id)
             OR (p.source_type='gov_benefits' AND (
               a.url='https://www.gov.kr/portal/rcvfvrSvc/dtlEx/'||p.source_id
               OR (a.url LIKE 'https://plus.gov.kr/portal/benefitV2/benefitTotalSrvcList/benefitSrvcDtl?%'
                   AND substring(a.url FROM '[?&]svcId=([^&#]+)')=p.source_id)))))
        ELSE false END AS alternate_detail_candidate
 FROM current_programs p LEFT JOIN program_link_selections s ON s.program_id=p.id
 LEFT JOIN program_link_candidates n ON n.id=s.notice_id AND n.program_id=p.id
 LEFT JOIN program_link_candidates c ON c.id=s.selected_id AND c.program_id=p.id
)
SELECT * FROM inventory ORDER BY source_type, title, id;
