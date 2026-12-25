"""scripts/restore.sh: what is left behind when a restore ends early."""
import gzip
import hashlib

from ops_stubs import HostScripts

DOCKER = '''case "$*" in
  *"db-tools psql"*) cat > /dev/null; exit {psql} ;;
  *pg_dump*) echo "COPY public.users FROM stdin;" ;;
esac'''


class Restore(HostScripts):
    def restore(self, psql, **env):
        self.command('docker', DOCKER.format(psql=psql))
        backup = self.root / 'backups' / 'wello_1.sql.gz'
        backup.parent.mkdir(exist_ok=True)
        backup.write_bytes(gzip.compress(b'SELECT 1;\n'))
        digest = hashlib.sha256(backup.read_bytes()).hexdigest()
        backup.with_name('wello_1.sql.gz.sha256').write_text(f'{digest}  wello_1.sql.gz\n')
        self.mark = backup.with_name('.restore-in-progress')
        return self.run_script('restore.sh', str(backup), RESTORE_CONFIRM='RESTORE', **env)

    def test_a_failed_restore_keeps_the_services_stopped_and_says_so(self):
        done = self.restore(psql=1)
        self.assertNotEqual(done.returncode, 0)
        self.assertTrue(self.mark.exists())
        self.assertIn('did not finish', done.stdout)
        self.assertFalse(self.called(' up -d '))

    def test_a_good_restore_removes_the_mark(self):
        done = self.restore(psql=0)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertFalse(self.mark.exists())
        self.assertNotIn('did not finish', done.stdout)
        self.assertTrue(self.called(' up -d api worker web'))
        proxy, = [line for line in self.called(' up -d ') if line.endswith('caddy')]
        self.assertIn('--no-recreate', proxy, 'it serves other projects too, some over networks joined by hand')

    def test_the_services_start_with_the_files_a_deploy_uses(self):
        self.settings('MAZIMI_TEAM_SITE=https://mazimi-qa.tail874359.ts.net')
        done = self.restore(psql=0)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        started, = self.called(' up -d api worker web')
        self.assertIn('infra/docker/compose.team.yml', started)

    def test_it_says_which_database_is_replaced_and_hides_the_password(self):
        self.settings('DATABASE_URL=postgres://user:s3cret@db.example:5432/app?sslmode=require')
        done = self.restore(psql=0)
        self.assertIn('data in db.example:5432/app will be replaced', done.stdout)
        self.assertNotIn('s3cret', done.stdout + done.stderr + self.calls.read_text())

    def test_a_missing_off_host_copy_does_not_stop_a_restore(self):
        self.settings('USE_S3=true')  # switched on, no target: backup.sh ends with 3
        done = self.restore(psql=0)
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
