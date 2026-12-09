-- Read-only, for the owner to run after the deploy migration (Supabase SQL
-- editor or psql -At). Lists the rows 20261209600001 rewrote without a
-- title of its own (the title is the one the row already had), each with
-- the page sentences its shown text rests on, so a number in a title can be
-- checked against them. `title_numbers` lists the numbers in the title;
-- any of them missing from every `supports[].shown` is a title to fix.
SELECT b.fix_key,
       p.id,
       p.is_active,
       p.title,
       ARRAY(SELECT m[1] FROM regexp_matches(p.title, '([0-9][0-9,.]*)', 'g') m) AS title_numbers,
       b.after->'evidence'->'url' AS page,
       b.after->'evidence'->'supports' AS supports
FROM corporate_audit_fix_backup b
JOIN programs p ON p.id = b.program_id
WHERE b.fix_key ~ '^20261209:[a-z_]+$'
  AND b.before ? 'title'
  AND b.after ? 'title'
  AND b.after->>'title' IS NOT DISTINCT FROM b.before->>'title'
ORDER BY b.fix_key;
