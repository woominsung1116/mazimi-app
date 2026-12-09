-- Read-only gates for 20261209600001_corporate_published_23_fixes and
-- 20261209600002_corporate_display_evidence_split. Run with psql -At after
-- the deploy migration. `applied` must be 24 and `missing` empty (a missing
-- key is a row 600001 skipped: programme not found, host drifted, or the
-- kept SKT row not shown); `display_moved` counts the rows 600002 split and
-- `still_quoting` must be empty (an id there is a row it left with a NOTICE,
-- or an automatically shown row, hub or not, with no internal evidence).
SELECT json_build_object(
  'applied', (SELECT count(*) FROM corporate_audit_fix_backup WHERE fix_key ~ '^20261209:[a-z_]+$'),
  'expected', 24,
  'missing', COALESCE((
    SELECT json_agg(e.key ORDER BY e.key)
    FROM jsonb_array_elements_text('["samsung","starbucks","canva_campus","miro_hidden","ediya","daiso","nike","axure","bootstrap_studio","polypane","spotify","paperpile","zeplin","capture_one","imgbot","dashlane","deepscan","native_instruments","working_copy","popsql","reason_studios","skt_cgv","skt_roaming","skt_duplicate"]') e(key)
    WHERE NOT EXISTS (SELECT 1 FROM corporate_audit_fix_backup b WHERE b.fix_key = '20261209:' || e.key)
  ), '[]'::json),
  'display_moved', (SELECT count(*) FROM corporate_audit_fix_backup WHERE fix_key LIKE '20261209-display:%'),
  'still_quoting', COALESCE((
    SELECT json_agg(p.id ORDER BY p.id) FROM programs p
    WHERE p.program_type = 'corporate_benefit'
      AND (p.summary LIKE '%원문%'
           OR ((p.normalized_payload ? 'door' OR p.normalized_payload->>'display' = 'verbatim')
               AND NOT p.normalized_payload ? 'display_evidence'))
  ), '[]'::json)
);
