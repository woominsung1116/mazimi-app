-- 새 혜택 알림 (notification_preferences.notify_new_program) off by default
-- and for everyone.
--
-- The app showed a 새 혜택 알림 toggle that defaulted to on, but no code reads
-- the setting or sends such a notice. The toggle is gone from the app; this
-- makes the stored value say the same: the column defaults to false and
-- every existing row is set to false. The API field stays so installed apps
-- that send it keep working.
--
-- Before a new-benefit notice is ever sent: it advertises benefits, so it is
-- 영리목적의 광고성 정보 under 정보통신망법 제50조. Ask for consent under the
-- name "광고성 정보 수신 동의" as its own item (not folded into an alert
-- toggle), ask separately before sending between 21:00 and 08:00
-- (제50조 제3항), and reconfirm the consent every two years (시행령 제62조의3).
-- Only then add a sender and a toggle bound to that consent.
--
-- Rollback: ALTER TABLE notification_preferences
--   ALTER COLUMN notify_new_program SET DEFAULT true;
--   The previous per-user values are not restored (nothing read them).

ALTER TABLE notification_preferences
    ALTER COLUMN notify_new_program SET DEFAULT false;

UPDATE notification_preferences
SET notify_new_program = false
WHERE notify_new_program;
