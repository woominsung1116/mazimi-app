-- A report belongs to the existing answer. Conversation deletion, account
-- deletion and normal expiry remove it together. No copy of the message.
ALTER TABLE assistant_runs ADD COLUMN reported_at TIMESTAMPTZ;
COMMENT ON COLUMN assistant_runs.reported_at IS
    'First in-app report by the owner of this answer. Exclude it from future training exports.';

-- Same columns, security invoker and opt-in rules as the original view.
CREATE OR REPLACE VIEW assistant_training_runs WITH (security_invoker = true) AS
SELECT r.id, r.user_id, r.created_at, r.context_program_id, r.selected_program_ids,
       r.planner, r.goal_kind, r.model, r.prompt_version, r.status, r.error_code,
       r.latency_ms, r.plan
FROM assistant_runs r
JOIN assistant_training_consents c ON c.user_id = r.user_id
WHERE c.status = 'granted'
  AND c.text_version >= assistant_training_consent_version()
  AND r.created_at >= c.granted_at
  AND r.reported_at IS NULL;
COMMENT ON VIEW assistant_training_runs IS
    'Unreported runs after opt-in on the current consent version. The only source for training exports.';
