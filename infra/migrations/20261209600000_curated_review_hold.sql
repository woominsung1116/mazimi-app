-- A hold only a person lifts: `curated_review`.
--
-- A curated row (`normalized_payload.display = 'curated'`) carries text a
-- person wrote. When its page changes, a fresh extraction replaces its facts
-- and monitor baseline but never its text; the row then waits hidden under
-- this hold until a source review approves the text against the page.
-- Automatic restores (the evidence pass, a published fresh extraction) never
-- lift it (`reverify::ONLY_OWN_FLOW_LIFTS`).
--
-- Rollback (after resolving or re-labelling every open curated_review hold):
--   ALTER TABLE program_source_holds DROP CONSTRAINT program_source_holds_hold_reason_check;
--   ALTER TABLE program_source_holds ADD CONSTRAINT program_source_holds_hold_reason_check CHECK (
--     hold_reason IN ('content_changed','source_unreachable','verification_overdue','access_revoked',
--                     'redirected','not_found','evidence_failed','publisher_optout'));

ALTER TABLE program_source_holds DROP CONSTRAINT IF EXISTS program_source_holds_hold_reason_check;
ALTER TABLE program_source_holds ADD CONSTRAINT program_source_holds_hold_reason_check CHECK (
    hold_reason IN (
        'content_changed', 'source_unreachable', 'verification_overdue',
        'access_revoked', 'redirected', 'not_found', 'evidence_failed',
        'publisher_optout', 'curated_review'
    )
);
