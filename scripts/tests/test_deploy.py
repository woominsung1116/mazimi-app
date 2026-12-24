"""deploy.sh puts the previous images back when the new ones do not work, and
installs the host timers."""
from ops_stubs import REPO, HostScripts

DOCKER = '''
new() { ! grep -q "docker tag mazimi-api:rollback-.* mazimi-api:latest" "%(calls)s"; }
case "$*" in
  *" ps -q "*) for s; do :; done; [ -n "${FIRST:-}" ] || echo "id-$s" ;;
  *"psql --dbname"*) [ -z "${PENDING:-}" ] && ls "%(root)s/infra/migrations" | sed 's/_.*//' ;;
  *pg_dump*) echo data ;;
  *".Image}}"*) echo sha256:old ;;
  *State.Health*) for id; do :; done
     if new && [ "$id" = "id-${SICK:-}" ]; then echo unhealthy
     elif [ -n "${OLD_SICK:-}" ] && ! new; then echo unhealthy
     else echo healthy; fi ;;
  *" up -d api worker web caddy") [ -z "${UP_FAILS:-}" ] || exit 1 ;;
  *api-migrate*) [ -z "${MIGRATE_FAILS:-}" ] || exit 1 ;;
esac'''


class Deploy(HostScripts):
    def setUp(self):
        super().setUp()
        (self.root / 'infra' / 'migrations').mkdir(parents=True)
        (self.root / 'infra' / 'migrations' / '20260101000001_a.sql').touch()
        self.settings('DOMAIN=app.example', 'DB_PASSWORD=x', 'OFFICIAL_PAGE_MCP_TOKEN=x')
        self.command('docker', DOCKER % {'calls': self.calls, 'root': self.root})
        self.command('df', 'printf "x\\n/ 1 1 99999999 1%% /\\n"')
        for name in ('sleep', 'systemctl', 'curl'):
            self.command(name)

    def up(self):
        return [line for line in self.called(' up -d') if line.startswith('docker')]

    def test_a_good_deploy_changes_no_tag_back(self):
        done = self.run_script('deploy.sh')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        tags = self.called('docker tag sha256:old mazimi-')
        self.assertEqual(len(tags), 3)
        order = self.calls.read_text()
        self.assertLess(order.index('docker tag sha256:old'), order.index(' build --parallel'))
        self.assertFalse([c for c in self.called(':latest') if 'docker tag' in c])
        self.assertEqual(len(self.up()), 1)

    def test_the_previous_version_comes_back(self):
        for name, env in {'api sick': {'SICK': 'api'}, 'worker sick': {'SICK': 'worker'},
                          'start refused': {'UP_FAILS': '1'}}.items():
            with self.subTest(name):
                self.calls.write_text('')
                done = self.run_script('deploy.sh', **env)
                self.assertNotEqual(done.returncode, 0, 'the deploy did fail')
                self.assertEqual(len([c for c in self.called(':latest') if 'docker tag mazimi-' in c]), 3)
                self.assertTrue(self.up()[-1].endswith('up -d --no-build --no-deps api worker web caddy'))
                self.assertIn('previous version runs again', done.stderr)
                self.assertFalse(self.called('migrate revert'))

    def test_nothing_to_go_back_to(self):
        done = self.run_script('deploy.sh', FIRST='1', UP_FAILS='1')
        self.assertNotEqual(done.returncode, 0)
        self.assertFalse(self.called('docker tag'))
        self.assertIn('no previous version', done.stderr)

    def test_the_previous_version_may_be_sick_too(self):
        done = self.run_script('deploy.sh', SICK='api', OLD_SICK='1')
        self.assertNotEqual(done.returncode, 0)
        self.assertNotIn('runs again', done.stderr)
        self.assertIn('not healthy either', done.stderr)

    def test_a_failed_migration_never_touches_the_running_version(self):
        done = self.run_script('deploy.sh', MIGRATE_FAILS='1')
        self.assertNotEqual(done.returncode, 0)
        self.assertFalse(self.up())

    def test_an_off_host_copy_that_fails_does_not_block_a_deploy(self):
        self.settings('DOMAIN=app.example', 'DB_PASSWORD=x', 'OFFICIAL_PAGE_MCP_TOKEN=x', 'USE_S3=true')
        done = self.run_script('deploy.sh', PENDING='1')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn('off-host copy', done.stdout + done.stderr)

    def test_an_interrupted_restore_ends_with_a_deploy(self):
        (self.root / 'backups').mkdir()
        mark = self.root / 'backups' / '.restore-in-progress'
        mark.touch()
        self.run_script('deploy.sh')
        self.assertFalse(mark.exists())


class Timers(HostScripts):
    def setUp(self):
        super().setUp()
        self.units = self.tmp / 'units'
        self.units.mkdir()
        self.command('id', 'echo 0')
        self.enabled(None)

    def enabled(self, answer):
        """What `systemctl is-enabled` says of the units that were there before."""
        self.command('systemctl', f'[ "$1" = is-enabled ] && {{ echo "{answer or "not-found"}"; exit 1; }}; exit 0')

    def install(self):
        done = self.run_script('install-timers.sh', SYSTEMD_UNIT_DIR=str(self.units))
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        return done

    def started(self):
        return {c.split()[-1] for c in self.called('enable --now')}

    def test_all_units_are_installed_for_this_checkout(self):
        self.install()
        shipped = {p.name for p in (REPO / 'scripts' / 'systemd').iterdir()}
        self.assertEqual({p.name for p in self.units.iterdir()}, shipped)
        self.assertEqual(self.started(), {n for n in shipped if n.endswith('.timer')})
        for unit in self.units.iterdir():
            self.assertNotIn('/opt/mazimi', unit.read_text())

    def test_work_timers_somebody_switched_off_stay_off(self):
        self.enabled('disabled')
        done = self.install()
        self.assertEqual(self.started(), {'mazimi-backup.timer', 'mazimi-host-cleanup.timer', 'mazimi-watchdog.timer'})
        self.assertIn('mazimi-form-auto.timer', done.stdout)

    def test_the_retired_revalidation_timer_goes(self):
        for end in ('service', 'timer'):
            (self.units / f'mazimi-revalidate.{end}').touch()
        self.install()
        self.assertFalse(list(self.units.glob('mazimi-revalidate.*')))
        self.assertTrue(self.called('systemctl disable --now mazimi-revalidate.timer'))

    def test_without_root_it_says_what_to_run(self):
        self.command('id', 'echo 501')
        done = self.run_script('install-timers.sh', SYSTEMD_UNIT_DIR=str(self.units))
        self.assertNotEqual(done.returncode, 0)
        self.assertIn('sudo bash', done.stderr)
        self.assertFalse(list(self.units.iterdir()))
