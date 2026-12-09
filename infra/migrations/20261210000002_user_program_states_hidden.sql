-- 신청 이력 숨기기: the user hides one of their records from 신청 관리.
-- A hidden record is kept (status, history, snapshot) but left out of the
-- list, its totals and the dashboard count; unhiding or writing a new
-- status restores it. NULL = shown.
--
-- Rollback:
--   ALTER TABLE user_program_states DROP COLUMN IF EXISTS hidden_at;
ALTER TABLE user_program_states
    ADD COLUMN IF NOT EXISTS hidden_at TIMESTAMPTZ NULL;

COMMENT ON COLUMN user_program_states.hidden_at IS
    'When the user hid this record from 신청 관리; NULL = shown.';
