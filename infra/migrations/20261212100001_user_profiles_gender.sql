-- 성별 answer of the saved profile (audit 2026-12-09 #9, server side only).
-- Sources publish gender restrictions as codes (rule field `gender`,
-- mazimi_core::models::GENDERS); with this column a saved answer decides
-- them. NULL = not answered: a gender condition stays Unknown, never Fail.
-- No client asks it yet (the onboarding question is a separate decision).
-- user_profiles keeps its existing RLS policies; no new table.
--
-- Rollback:
--   ALTER TABLE user_profiles DROP COLUMN IF EXISTS gender;
ALTER TABLE user_profiles
    ADD COLUMN IF NOT EXISTS gender TEXT
        CHECK (gender IS NULL OR gender IN ('male', 'female'));

COMMENT ON COLUMN user_profiles.gender IS
    'Self-reported 성별 (male | female); NULL = not answered. Personal data: never logged.';
