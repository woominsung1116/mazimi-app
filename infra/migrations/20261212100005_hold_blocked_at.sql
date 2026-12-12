-- When a hold was named access_revoked after it was placed for another
-- reason (the evidence job or the monitoring job found the source closed
-- to our reader later): the day the source is known closed from. NULL
-- means "since created_at": a hold placed as access_revoked, and a hold
-- renamed before this column existed (its rename day was not recorded).
-- The search for another official source counts its wait from
-- COALESCE(blocked_at, created_at).
--
-- Rollback:
--   ALTER TABLE program_source_holds DROP COLUMN blocked_at;

ALTER TABLE program_source_holds ADD COLUMN IF NOT EXISTS blocked_at timestamptz;

COMMENT ON COLUMN program_source_holds.blocked_at IS
    'When an existing hold was renamed access_revoked: the day the source is known closed from. NULL means since created_at (placed as access_revoked, or renamed before this column existed).';
