"""infra/docker/local-postgres.sh: a volume of another major version is
explained and left alone."""
from ops_stubs import REPO, HostScripts
import subprocess


class LocalPostgres(HostScripts):
    def start(self, made_by):
        data = self.tmp / 'data'
        data.mkdir()
        if made_by:
            (data / 'PG_VERSION').write_text(made_by + '\n')
        self.command('docker-entrypoint.sh')
        return subprocess.run(['sh', str(REPO / 'infra/docker/local-postgres.sh'), 'postgres'],
                              capture_output=True, text=True,
                              env={'PATH': f'{self.bin}:/usr/bin:/bin', 'PGDATA': str(data), 'PG_MAJOR': '17'})

    def test_production_keeps_the_version_of_its_volume(self):
        db = (REPO / 'compose.yml').read_text().split('\n  db:\n')[1].split('\n  db-tools:\n')[0]
        self.assertIn('image: ${LOCAL_POSTGRES_IMAGE:-postgres:17-alpine}', db)
        self.assertIn('memory: 2g', db)
        # A file of the checkout would have to be there at every restart.
        self.assertNotIn('local-postgres.sh:', db)

    def test_new_and_current_volumes_start(self):
        for made_by in (None, '17'):
            with self.subTest(made_by):
                self.setUp()
                self.assertEqual(self.start(made_by).returncode, 0)
                self.assertTrue(self.called('docker-entrypoint.sh postgres'))

    def test_an_older_volume_is_explained(self):
        done = self.start('16')
        self.assertEqual(done.returncode, 1)
        self.assertIn('made by PostgreSQL 16', done.stderr)
        self.assertIn('LOCAL_POSTGRES_IMAGE=postgres:16-alpine', done.stderr)
        self.assertFalse(self.called('docker-entrypoint.sh'))
