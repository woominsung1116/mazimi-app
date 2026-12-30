"""scripts/backup.sh: an off-host copy that is switched on and not made fails."""
import os
import re
import time

from ops_stubs import HostScripts

KEY = 'age1' + 'q' * 58
REMOTE = ('OFFSITE_BACKUP_TARGET=offsite:bucket/mazimi', f'OFFSITE_BACKUP_AGE_RECIPIENT={KEY}')


class Backup(HostScripts):
    def setUp(self):
        super().setUp()
        self.command('docker', 'case "$*" in *pg_dump*) echo "COPY public.users FROM stdin;";; esac')
        self.command('age', 'while [ $# -gt 1 ]; do [ "$1" = -o ] && out=$2; shift; done; '
                            '{ echo sealed; cat "$1"; } > "$out"')
        self.remote = self.tmp / 'remote'
        self.remote.mkdir()
        self.command('rclone', f'''
case "$1" in
  copyto) mkdir -p "{self.remote}/settings"; cp "$2" "{self.remote}/${{3#offsite:bucket/mazimi/}}" ;;
  lsf) for last; do :; done; wc -c < "{self.remote}/${{last#offsite:bucket/mazimi/}}" | tr -d " " ;;
esac''')

    def backups(self):
        return sorted(p.name for p in (self.root / 'backups').glob('wello_*.sql.gz'))

    def reported(self):
        return [line.split('ops-notify ')[1] for line in self.called('ops-notify backup') if line.startswith('docker')]

    def test_off_by_default(self):
        done = self.run_script('backup.sh')
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(len(self.backups()), 1)
        self.assertEqual(self.reported(), ['backup off'])
        self.assertFalse(self.called('rclone'))

    def test_old_upload_switch_without_its_tool_fails(self):
        self.settings('USE_S3=true', 'S3_BUCKET=s3://bucket/mazimi')
        done = self.run_script('backup.sh')
        self.assertEqual(done.returncode, 3, done.stdout + done.stderr)
        self.assertEqual(len(self.backups()), 1, 'the local backup is kept')

    def test_copies_are_encrypted_and_checked(self):
        self.settings(*REMOTE)
        done = self.run_script('backup.sh')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        there = sorted(re.sub(r'_\d+(_\d+)?', '_N', str(p.relative_to(self.remote)))
                       for p in self.remote.rglob('*') if p.is_file())
        self.assertEqual(there, ['settings/settings_N.env.age', 'wello_N.sql.gz.age', 'wello_N.sql.gz.sha256'])
        deleted, = (line for line in self.called('rclone delete') if line.startswith('rclone'))
        self.assertNotIn('settings', deleted, 'they are needed after the last backup is gone')
        for sealed in self.remote.rglob('*.age'):
            self.assertTrue(sealed.read_bytes().startswith(b'sealed'))
        self.assertTrue(self.called('rclone delete offsite:bucket/mazimi --min-age 7d'))
        self.assertEqual(self.reported(), ['backup ok'])
        self.assertFalse(list((self.root / 'backups').glob('*.age')), 'no encrypted leftovers on the host')

    def test_every_way_the_copy_can_fail_is_loud(self):
        def broken(name, body):
            return lambda: self.command(name, body)

        cases = {
            'no encryption tool': (REMOTE, lambda: (self.bin / 'age').unlink()),
            'no upload tool': (REMOTE, lambda: (self.bin / 'rclone').unlink()),
            'encryption fails': (REMOTE, broken('age', 'exit 1')),
            'upload fails': (REMOTE, broken('rclone', 'exit 1')),
            'remote copy is short': (REMOTE, broken('rclone', '[ "$1" = lsf ] && echo 3; exit 0')),
            'old copies stay': (REMOTE, broken('rclone', f'''
case "$1" in copyto) wc -c < "$2" | tr -d " " > "{self.tmp}/size" ;; lsf) cat "{self.tmp}/size" ;; delete) exit 1 ;; esac''')),
            'no public key': (REMOTE[:1], lambda: None),
            'private key given': ((REMOTE[0], 'OFFSITE_BACKUP_AGE_RECIPIENT=AGE-SECRET-KEY-1ABC'), lambda: None),
            'target on this machine': (('OFFSITE_BACKUP_TARGET=/mnt/backup', REMOTE[1]), lambda: None),
            'target without TLS': (('OFFSITE_BACKUP_TARGET=http://x.example/', REMOTE[1]), lambda: None),
            'kept longer than promised': ((*REMOTE, 'OFFSITE_BACKUP_RETENTION_DAYS=30'), lambda: None),
        }
        for name, (settings, breaks) in cases.items():
            with self.subTest(name):
                self.setUp()
                self.settings(*settings)
                breaks()
                done = self.run_script('backup.sh')
                self.assertEqual(done.returncode, 3, done.stdout + done.stderr)
                self.assertEqual(len(self.backups()), 1)
                self.assertEqual(self.reported(), ['backup failed'])
                self.assertNotIn('AGE-SECRET-KEY-1ABC', done.stdout + done.stderr)

    def test_upload_link_is_not_shown(self):
        link = 'https://store.example/p/secret-token/o/'
        self.settings(f'OFFSITE_BACKUP_TARGET={link}', REMOTE[1])
        self.command('curl', f'cat >> "{self.tmp}/curl-stdin"')
        done = self.run_script('backup.sh')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        sent = (self.tmp / 'curl-stdin').read_text()
        self.assertEqual(sent.count(link.rstrip('/') + '/'), 3)
        self.assertNotIn('secret-token', done.stdout + done.stderr + self.calls.read_text())
        self.command('curl', 'cat >/dev/null; exit 22')
        self.assertEqual(self.run_script('backup.sh').returncode, 3)

    LINK = 'https://store.example/p/secret-token/o/'

    def test_plain_upload_through_the_link(self):
        """BACKUP_UPLOAD_URL, which production uses: the backup as it is, never the settings."""
        self.settings(f'BACKUP_UPLOAD_URL={self.LINK}')
        self.command('curl', f'cat >> "{self.tmp}/curl-stdin"')
        done = self.run_script('backup.sh')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        backup, = self.backups()
        urls = re.findall(r'url = "(.*)"', (self.tmp / 'curl-stdin').read_text())
        self.assertEqual(urls, [self.LINK + backup, self.LINK + backup + '.sha256'])
        self.assertNotIn('secret-token', done.stdout + done.stderr + self.calls.read_text())
        self.assertEqual(self.reported(), ['backup ok'])
        self.assertFalse(self.called('age '))

    def test_a_failed_plain_upload_keeps_the_backup_and_is_loud(self):
        """3, not 1: a deploy goes on with the good backup on this host."""
        for name, link, curl in (('refused', self.LINK, 'cat >/dev/null; exit 22'),
                                 ('no TLS', 'http://store.example/o/', 'cat >/dev/null')):
            with self.subTest(name):
                self.setUp()
                self.settings(f'BACKUP_UPLOAD_URL={link}')
                self.command('curl', curl)
                done = self.run_script('backup.sh')
                self.assertEqual(done.returncode, 3, done.stdout + done.stderr)
                self.assertEqual(len(self.backups()), 1)
                self.assertEqual(self.reported(), ['backup failed'])

    def test_one_failed_copy_of_two_is_a_failure(self):
        for name, breaks in (('link', lambda: self.command('curl', 'cat >/dev/null; exit 22')),
                             ('encrypted', lambda: self.command('age', 'exit 1'))):
            with self.subTest(name):
                self.setUp()
                self.settings(f'BACKUP_UPLOAD_URL={self.LINK}', *REMOTE)
                self.command('curl', 'cat >/dev/null')
                breaks()
                self.assertEqual(self.run_script('backup.sh').returncode, 3)
                self.assertEqual(self.reported(), ['backup failed'])
                self.assertTrue(self.called('curl ') and self.called('age '), 'one failure does not skip the other copy')

    def test_local_copies_last_eight_days_at_most(self):
        """The policy: a backup past 7 days goes with the next daily one."""
        self.settings('USE_S3=true')
        folder = self.root / 'backups'
        folder.mkdir()
        for name, hours in (('wello_old.sql.gz', 7 * 24 + 1), ('wello_kept.sql.gz', 7 * 24 - 1)):
            (folder / name).write_text('x')
            os.utime(folder / name, (time.time() - hours * 3600,) * 2)
        self.run_script('backup.sh')
        self.assertNotIn('wello_old.sql.gz', self.backups())
        self.assertIn('wello_kept.sql.gz', self.backups())

    def test_old_copies_go_before_the_upload(self):
        self.settings(*REMOTE)
        folder = self.root / 'backups'
        folder.mkdir()
        old = folder / 'wello_old.sql.gz'
        old.write_text('x')
        os.utime(old, (time.time() - 8 * 24 * 3600,) * 2)
        self.command('rclone', f'[ ! -e "{old}" ] || echo STILL-THERE >> "{self.calls}"; exit 1')
        self.assertEqual(self.run_script('backup.sh').returncode, 3)
        self.assertFalse(old.exists() or self.called('STILL-THERE'))

    def test_all_uploads_share_one_time_limit(self):
        self.settings(*REMOTE)
        self.command('timeout', 'exit 124')
        done = self.run_script('backup.sh')
        self.assertEqual(done.returncode, 3)
        limits = [int(line.split()[1]) for line in self.called('timeout ') if 'rclone' in line]
        self.assertTrue(limits and max(limits) <= 600)

    def test_the_password_is_not_in_the_process_list(self):
        self.settings('DATABASE_URL=postgres://user:p%40ss%25w\\\\x@db.example:5432/app?sslmode=require')
        self.command('docker', f'case "$*" in *pg_dump*) echo "$PGPASSWORD" > "{self.tmp}/pw"; echo data;; esac')
        self.assertEqual(self.run_script('backup.sh').returncode, 0)
        self.assertEqual((self.tmp / 'pw').read_text(), 'p@ss%w\\x\n')
        self.assertNotIn('ss%25w', self.calls.read_text())
        self.assertTrue(self.called('-e PGPASSWORD db-tools pg_dump --dbname=postgres://user@db.example:5432/app?sslmode=require'))

    def test_a_failed_report_does_not_fail_the_backup(self):
        self.command('docker', 'case "$*" in *pg_dump*) echo data;; *ops-notify*) exit 1;; esac')
        self.assertEqual(self.run_script('backup.sh').returncode, 0)

    def test_a_failed_dump_still_fails(self):
        self.command('docker', 'exit 1')
        self.assertNotIn(self.run_script('backup.sh').returncode, (0, 3))
