-- Push send results leave with the account (privacy policy 제3조).
--
-- expo_push_tickets.user_id was ON DELETE SET NULL, so a deleted account's
-- tickets, push token included, stayed without an owner and with no end.
-- Now they are deleted with the account (ON DELETE CASCADE), and the rows
-- already left by deleted accounts (user_id NULL: every insert names its
-- user) are deleted here. The worker deletes every ticket 30 days after the
-- send (privacy_retention); the receipt check only waits on a ticket for
-- 48 hours, so neither change touches a ticket it still reads.
--
-- Rollback: ALTER TABLE expo_push_tickets
--   DROP CONSTRAINT expo_push_tickets_user_id_fkey,
--   ADD CONSTRAINT expo_push_tickets_user_id_fkey FOREIGN KEY (user_id)
--     REFERENCES users (id) ON DELETE SET NULL;
--   The deleted orphan rows are not restored.

-- Whatever name the original inline REFERENCES got, drop every foreign key
-- from user_id to users before adding the cascading one.
DO $fk$
DECLARE
  fk text;
BEGIN
  FOR fk IN
    SELECT c.conname FROM pg_constraint c
    WHERE c.conrelid = 'public.expo_push_tickets'::regclass
      AND c.confrelid = 'public.users'::regclass
      AND c.contype = 'f'
  LOOP
    EXECUTE format('ALTER TABLE public.expo_push_tickets DROP CONSTRAINT %I', fk);
  END LOOP;
END
$fk$;
ALTER TABLE expo_push_tickets
    ADD CONSTRAINT expo_push_tickets_user_id_fkey FOREIGN KEY (user_id)
        REFERENCES users (id) ON DELETE CASCADE;

DELETE FROM expo_push_tickets WHERE user_id IS NULL;
