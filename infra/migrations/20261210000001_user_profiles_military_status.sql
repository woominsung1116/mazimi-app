-- 군 복무 answer of the saved profile (Figma redesign, 프로필 편집).
-- none = 해당 없음, planned = 복무 예정, serving = 복무 중,
-- discharged = 전역. NULL = not answered. No matching rule reads it yet.
-- user_profiles keeps its existing RLS policies; no new table.
--
-- Rollback:
--   ALTER TABLE user_profiles DROP COLUMN IF EXISTS military_status;
ALTER TABLE user_profiles
    ADD COLUMN IF NOT EXISTS military_status TEXT
        CHECK (military_status IS NULL
               OR military_status IN ('none', 'planned', 'serving', 'discharged'));

COMMENT ON COLUMN user_profiles.military_status IS
    'Self-reported 군 복무 (none | planned | serving | discharged); NULL = not answered. Personal data: never logged.';
