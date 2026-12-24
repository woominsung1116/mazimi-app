-- Read-only production triage. psql -X -v ON_ERROR_STOP=1 -f scripts/sql/collection-health.sql
-- Outputs contain only provider names, aggregate counts and timestamps.
-- A worker can still be running. Compare counts after it finishes. A retained
-- row is the current snapshot touched during that run, not a historical copy.
-- The second result covers the whole catalogue, including other or old sources.
-- Its default count mirrors anonymous browsing, without filters. The additional
-- search count includes rows shown with a matching query or profile only.
-- Unset deadlines can mean rolling terms, no application, or an unknown date.
BEGIN TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY;
SET LOCAL TIME ZONE 'Asia/Seoul';
SET LOCAL statement_timeout = '30s';
WITH catalogue(job, src, label, pos) AS (
    VALUES ('daily:youth', 'youth_center', '온통청년', 1),
           ('daily:government', 'gov_benefits', '정부24', 2),
           ('daily:scholarship', 'scholarship', '한국장학재단', 3),
           ('daily:national_welfare', 'national_welfare', '복지로 중앙부처', 4),
           ('daily:local_welfare', 'local_welfare', '복지로 지자체', 5)
), recent AS (
    SELECT c.*, j.status, j.attempts, j.last_attempt_at, j.last_success_at,
           CASE WHEN j.status IN ('success','degraded') THEN j.details->'run' END AS stats,
           CASE WHEN j.status IN ('success','degraded')
                THEN j.details#>>'{dataset,dataset_date}' END AS dataset,
           r.started_at, r.finished_at, r.total_fetched, r.total_quarantined,
           r.total_rejected, r.total_duplicate_ids
    FROM catalogue c
    LEFT JOIN worker_daily_jobs j ON j.job_name = c.job
    LEFT JOIN LATERAL (
        SELECT started_at, finished_at, total_fetched, total_quarantined,
               total_rejected, total_duplicate_ids
        FROM ingestion_runs
        WHERE source_name = c.src AND run_kind = 'ingestion'
          AND status IN ('success','success_with_rejections','empty')
          AND finished_at IS NOT NULL
        ORDER BY started_at DESC LIMIT 1
    ) r ON true
), days AS (
    SELECT source_name,
           count(DISTINCT started_at::date) FILTER (WHERE status IN ('success','success_with_rejections')) AS days_with_run,
           count(*) FILTER (WHERE status='failed') AS failed_attempts
    FROM ingestion_runs
    WHERE started_at >= current_date - 29 AND run_kind='ingestion'
    GROUP BY source_name
), snapshots AS (
    SELECT r.src, count(*) AS retained
    FROM recent r JOIN source_snapshots s
      ON s.source_name = r.src AND s.fetched_at BETWEEN r.started_at AND r.finished_at
    GROUP BY r.src
)
SELECT r.label AS "수집처", coalesce(r.status, 'pending') AS "상태",
       r.last_attempt_at::timestamp(0) AS "최근 시도", r.attempts AS "해당일 시도",
       r.last_success_at::timestamp(0) AS "최근 작업 완료", r.dataset AS "자료 기준일",
       (r.stats->>'upstream_seen')::int AS "읽음", (r.stats->>'kept')::int AS "수집",
       CASE WHEN r.stats IS NOT NULL THEN s.retained END AS "원본 보관 수",
       CASE WHEN r.stats IS NOT NULL THEN r.total_duplicate_ids END AS "중복 번호",
       CASE WHEN r.stats IS NOT NULL THEN r.total_rejected END AS "반려",
       CASE WHEN r.stats IS NOT NULL THEN r.total_quarantined END AS "격리",
       round(extract(epoch FROM r.finished_at - r.started_at)) AS "마지막 완료 소요 초",
       coalesce(d.days_with_run,0) AS "30일 중 수집한 날",
       coalesce(d.failed_attempts,0) AS "30일 중 실패한 시도",
       CASE WHEN r.status IN ('running','requested') AND r.last_attempt_at >= now() - interval '50 minutes' THEN '진행 중'
            WHEN r.status = 'requested' THEN '대기'
            WHEN r.status IS NULL OR r.status <> 'success' THEN '작업 상태 확인'
            WHEN r.last_success_at IS NULL OR r.last_success_at < now() - interval '36 hours' THEN '갱신 지연'
            WHEN r.stats IS NULL OR r.stats->>'upstream_seen' IS NULL OR r.stats->>'kept' IS NULL THEN '수집 수 확인'
            WHEN r.stats->>'upstream_seen' IS DISTINCT FROM r.stats->>'kept' THEN '수집 전 필터 확인'
            WHEN r.total_duplicate_ids > 0 THEN '번호 중복 확인'
            WHEN r.stats->>'complete' = 'false' THEN '전체 목록 확인 불가'
            WHEN coalesce(s.retained, 0) IS DISTINCT FROM r.total_fetched
              OR r.total_fetched IS DISTINCT FROM (r.stats->>'kept')::int THEN '수집 기록 대조 필요'
            WHEN r.total_rejected > 0 OR r.total_quarantined > 0 THEN '원문 오류 확인'
            WHEN r.stats->>'complete' IS NULL THEN '페이지 검증 기록 없음'
            ELSE '건수 일치' END AS "점검"
FROM recent r LEFT JOIN days d ON d.source_name=r.src LEFT JOIN snapshots s USING (src)
ORDER BY r.pos;

WITH availability AS (
    SELECT p.source_type, p.source_id, p.id,
           LEAST(p.benefit_valid_until, p.application_end_at, p.deadline_at) AS deadline,
           CASE
             WHEN p.retirement_reason = 'duplicate' THEN 'duplicate'
             WHEN p.program_status = 'closed'
               OR (LEAST(p.benefit_valid_until, p.application_end_at, p.deadline_at) <= now()
                   AND p.id NOT IN (SELECT id FROM current_programs)) THEN 'closed'
             WHEN p.id NOT IN (SELECT id FROM catalogue_programs) THEN 'held'
             WHEN p.id NOT IN (SELECT id FROM current_programs) THEN 'closed'
             WHEN p.application_start_at > now() OR p.program_status = 'upcoming' THEN 'future'
             WHEN p.program_type = 'campus_benefit' THEN 'school'
             WHEN p.program_status NOT IN ('active','always_open','open') THEN 'other'
             WHEN coalesce(yf.reviewed_verdict,yf.verdict,'fit') NOT IN ('fit','disability_only','veteran_only') THEN 'search'
             ELSE 'default' END AS stage
    FROM programs p
    LEFT JOIN program_youth_fit yf ON yf.program_id = p.id
)
SELECT coalesce(source_type, '합계') AS "출처",
       count(*) AS "프로그램 전체",
       count(*) FILTER (WHERE stage='duplicate') AS "중복 통합",
       count(*) FILTER (WHERE stage='closed') AS "종료",
       count(*) FILTER (WHERE stage IN ('held','other')) AS "비공개 등",
       count(*) FILTER (WHERE stage='future') AS "예정",
       count(*) FILTER (WHERE stage='school') AS "학교 전용",
       count(*) FILTER (WHERE stage='search') AS "추가 검색 대상",
       count(*) FILTER (WHERE stage='default') AS "기본 목록",
       count(*) FILTER (WHERE stage='default' AND deadline IS NOT NULL) AS "기본 중 마감 시각 있음"
FROM availability GROUP BY ROLLUP (source_type)
ORDER BY grouping(source_type), source_type;
ROLLBACK;
