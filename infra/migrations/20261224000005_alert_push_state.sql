-- The state of the push of a deadline alert, so that a send the provider
-- refused is tried again and one it accepted never is.
--
-- alert_deliveries stays one row per user, programme, kind and day (the in-app
-- notice). Several rows of one user and day share one push: push_message_id.
--
-- NULL = written before this column existed, or by an earlier worker, which
-- sends in the same step and records no outcome: never sent again.
--   pending     not sent yet; tried again within the day's sending hours
--   sending     claimed by a run; its outcome is not recorded yet
--   sent        a channel accepted the message
--   failed      given up: refused for good, unconfirmed, or the day ended
--   no_channel  nowhere to push (no device registered)
--   withdrawn   the user applied or turned the alert off before it was sent
--
-- Additive only: nullable columns, no rewrite. Rollback: run the earlier
-- worker and leave the columns; it neither reads nor writes them. This
-- migration stays recorded, so dropped columns would not come back.
SET LOCAL lock_timeout = '5s';
ALTER TABLE alert_deliveries
    ADD COLUMN IF NOT EXISTS push_state TEXT NULL
        CHECK (push_state IN ('pending', 'sending', 'sent', 'failed', 'no_channel', 'withdrawn')),
    ADD COLUMN IF NOT EXISTS push_attempts SMALLINT NOT NULL DEFAULT 0,
    ADD COLUMN IF NOT EXISTS push_message_id UUID NULL,
    ADD COLUMN IF NOT EXISTS push_updated_at TIMESTAMPTZ NULL;
CREATE INDEX IF NOT EXISTS idx_alert_del_push_open ON alert_deliveries(push_state)
    WHERE push_state IN ('pending', 'sending');
