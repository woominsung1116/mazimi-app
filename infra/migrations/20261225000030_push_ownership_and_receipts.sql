-- Who owns a push token, and which message a push receipt belongs to.
--
-- push_tokens.device_secret_hash: SHA-256 of a random value the app keeps in
-- the phone's key store and sends when it registers. A token moves to another
-- account at once when the same value comes with it, so a phone whose
-- sign-out never reached the server serves its next account and stops
-- alerting the last one. NULL = registered by an app version that sends none;
-- such a row moves only after 30 days, as before.
--
-- expo_push_tickets.message_id: the deadline message
-- (alert_deliveries.push_message_id) a ticket was sent for. A receipt can say
-- hours later that Apple or Google refused it; the alert is then corrected and
-- sent again. NULL = no deadline alert, or sent before this column.
--
-- Additive only: nullable columns without a default, no rewrite. The previous
-- API and worker neither read nor write them. Rollback: run the earlier
-- images and leave the columns.
SET LOCAL lock_timeout = '5s';
ALTER TABLE push_tokens
    ADD COLUMN IF NOT EXISTS device_secret_hash TEXT NULL;
ALTER TABLE expo_push_tickets
    ADD COLUMN IF NOT EXISTS message_id UUID NULL;
