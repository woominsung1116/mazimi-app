-- An admin who registered a benefit feed can delete their account.
--
-- benefit_feeds.created_by was NOT NULL with no delete rule, so the account
-- deletion of that admin failed. The feed stays and forgets who made it.
-- A handful of rows: the check of the new foreign key is immediate. The
-- previous release only inserts created_by, which still works.
--
-- Rollback: ALTER TABLE benefit_feeds
--   DROP CONSTRAINT benefit_feeds_created_by_fkey,
--   ADD CONSTRAINT benefit_feeds_created_by_fkey FOREIGN KEY (created_by) REFERENCES users(id);
--   (NOT NULL can return only while no feed has lost its creator.)
-- Behind a long transaction the migration fails instead of holding up writes.
SET LOCAL lock_timeout = '5s';

ALTER TABLE benefit_feeds
    ALTER COLUMN created_by DROP NOT NULL,
    DROP CONSTRAINT benefit_feeds_created_by_fkey,
    ADD CONSTRAINT benefit_feeds_created_by_fkey FOREIGN KEY (created_by)
        REFERENCES users(id) ON DELETE SET NULL;
