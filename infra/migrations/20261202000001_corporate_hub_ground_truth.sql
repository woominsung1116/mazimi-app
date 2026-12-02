-- The hub gate (doors::metrics): a hub_rows door shows new offers only
-- once a person checked every offer it holds against the live page and a
-- migration recorded it here. A live hub without it reads, records and
-- hides, never shows. ground_truth_note says who checked, when and how many
-- offers.
--
-- Effect alone: none. No door is checked here, so nothing new is shown.
--
-- Rollback: ALTER TABLE corporate_doors DROP COLUMN ground_truth_note,
--   DROP COLUMN ground_truth_checked_at;

ALTER TABLE corporate_doors
    ADD COLUMN IF NOT EXISTS ground_truth_checked_at TIMESTAMPTZ,
    ADD COLUMN IF NOT EXISTS ground_truth_note TEXT
        CHECK (ground_truth_note IS NULL OR char_length(ground_truth_note) <= 500);
