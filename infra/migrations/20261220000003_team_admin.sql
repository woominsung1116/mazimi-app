-- Distinguish the team site's callback from the main site. Both use the
-- existing one-time handoff and a verifier kept by the initiating browser.
ALTER TABLE oauth_handoffs DROP CONSTRAINT oauth_handoffs_client_check,
    ADD CONSTRAINT oauth_handoffs_client_check CHECK (client IN ('mobile','web','site','team_site'));

-- A discarded draft loses its content but its version number and audit
-- history remain reserved. Published surveys are ended, never discarded.
ALTER TABLE benefit_surveys DROP CONSTRAINT benefit_surveys_state_check,
    ADD CONSTRAINT benefit_surveys_state_check CHECK (state IN ('draft','published','ended','discarded'));
ALTER TABLE benefit_survey_audit DROP CONSTRAINT benefit_survey_audit_action_check,
    ADD CONSTRAINT benefit_survey_audit_action_check CHECK (action IN ('draft','publish','end','discard'));

