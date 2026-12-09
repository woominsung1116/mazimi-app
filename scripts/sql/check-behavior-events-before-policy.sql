-- Read-only: behaviour-event rows stored before collection starts
-- (mazimi_core::privacy_policy::BEHAVIOR_EVENTS_FROM 00:00 KST; written by
-- scripts/set-policy-dates.sh). Every count should be 0: the
-- API and the triggers (migration 20261209950001) record nothing before it.
-- Run in the Supabase SQL editor or with psql -At after migration
-- 20261209500001 is applied (before it the tables do not exist and nothing
-- was stored). Prints counts only.
SELECT
  (SELECT count(*) FROM behavior_events
     WHERE received_at < '2026-12-15 15:00:00+00' OR occurred_at < '2026-12-15 15:00:00+00')
     AS behavior_events_before,
  (SELECT count(*) FROM behavior_pseudonyms
     WHERE created_at < '2026-12-15 15:00:00+00') AS behavior_pseudonyms_before,
  (SELECT count(*) FROM behavior_anonymous_receipts
     WHERE received_at < '2026-12-15 15:00:00+00') AS anonymous_receipts_before,
  (SELECT coalesce(sum(events), 0) FROM behavior_daily_counts
     WHERE day < DATE '2026-12-16') AS daily_count_events_before;
