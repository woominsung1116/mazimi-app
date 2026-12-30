"""deploy.sh puts the previous images back when the new ones do not work, and
installs the host timers."""
import fcntl
import os
import re
import shutil
import subprocess
import termios
import time
from pathlib import Path
from unittest.mock import patch

from ops_stubs import REPO, HostScripts

# `latest` is what every other command on the host starts, so the stand-in
# decides from the tags which version a container runs.
DOCKER = '''
switched() { grep -q "docker tag mazimi-api:candidate mazimi-api:latest" "%(calls)s"; }
back() { grep -q "docker tag mazimi-api:rollback-.* mazimi-api:latest" "%(calls)s"; }
# Whether the container in question is a new one: networks connected by hand are gone.
replaced() { if [ "$last" = id-caddy ]; then grep -q " up -d --no-deps caddy" "%(calls)s"; else switched; fi; }
for last; do :; done
case " $* " in *" up -d "*) ps -o pgid=,tpgid= -p $$ >> "%(calls)s.groups" ;; esac
case "$*" in
  "ps -aq "*oneoff=False*) [ -z "${PS_FAILS:-}" ] || exit 1; last=${last##*=}; case " ${FIRST:-} ${MISSING:-} " in *" $last "*|*" all "*) ;; *) echo "id-$last"; [ "${TWIN:-}" != "$last" ] || echo "id-$last-twin" ;; esac ;;
  *"{{.Name}}"*) case "$last" in *-twin) echo /0123_mazimi-api-1 ;; *) echo "/mazimi-${last#id-}-1" ;; esac ;;
  *" ps -q "*) echo "id-$last" ;;
  *"image inspect"*) case " ${GOOD:-} " in *" $last "*) echo sha256:good ;; *) echo; exit 1 ;; esac ;;
  *psql*) [ -z "${PENDING:-}" ] && ls "%(root)s/infra/migrations" | sed 's/_.*//' ;;
  *pg_dump*) echo data ;;
  *".Image}}"*) echo "sha256:old" ;;
  *"{{.State.Status}} {{"*) case "$last" in "id-${WAS_ID:-}") echo "$WAS" ;; *) echo "running healthy" ;; esac ;;
  *State.Health*)
     if switched && ! back && [ "$last" = "id-${SICK:-}" ]; then echo unhealthy
     elif [ -n "${OLD_SICK:-}" ] && back; then echo unhealthy
     else echo healthy; fi ;;
  *2019/config*) [ -z "${PROXY_STOPPED:-}" ] || exit 1; echo "{\\"match\\":[{\\"host\\":[\\"app.example\\"${OTHER:+,\\"$OTHER\\"}]}]}" ;;
  *"caddy adapt"*) echo "{\\"match\\":[{\\"host\\":[\\"app.example\\"]}${KEPT:+,{\\"host\\":[\\"$KEPT\\"]}}]}" ;;
  *NetworkSettings*) echo mazimi_default
     for pair in ${DECLARED:-}; do [ "id-${pair%%%%:*}" != "$last" ] || echo "${pair#*:}"; done
     for pair in ${BY_HAND:-}; do [ "id-${pair%%%%:*}" != "$last" ] || replaced || echo "${pair#*:}"; done
     [ -n "${CONNECT_FAILS:-}" ] || awk -v id="$last" 'id == "id-caddy" && / up -d .*caddy$/ && !/--no-recreate/ {n = ""}
       / network connect / && $NF == id {n = n $(NF - 1) "\\n"} END {printf "%%s", n}' "%(calls)s" ;;
  "network inspect"*) case "$last" in mazimi_*) echo mazimi ;; *) echo ;; esac ;;
  *"network connect"*) [ -z "${CONNECT_FAILS:-}" ] || exit 1 ;;
  *"caddy validate"*) [ -z "${CADDYFILE_BAD:-}" ] || exit 1 ;;
  *"caddy reload"*) [ -z "${RELOAD_FAILS:-}" ] || exit 1 ;;
  *" build "*) [ -z "${BUILD_FAILS:-}" ] || exit 1 ;;
  *" up -d api worker web") if [ -n "${UP_HANGS:-}" ]; then
       /bin/sleep 60 & echo $! > "%(calls)s.hung"; kill -s "$UP_HANGS" "$PPID"; wait; fi
     [ -z "${UP_FAILS:-}" ] || exit 1 ;;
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
        self.command('systemctl')
        self.command('sleep', '[ -z "${SIGNAL:-}" ] || kill -s "$SIGNAL" "$PPID"')
        self.command('curl', 'case "$*" in *--resolve*) [ -z "${PROXY_DOWN:-}" ] || exit 7 ;; esac')

    def deploy(self, **env):
        self.calls.write_text('')
        return self.run_script('deploy.sh', **env)

    def up(self):
        return [line for line in self.called(' up -d') if line.startswith('docker')]

    def tagged(self, source, tag):
        """The services whose image `source` got the tag."""
        return [m[1] for line in self.called('docker tag ')
                if (m := re.fullmatch(rf'docker tag {source} mazimi-(\w+):{tag}', line))]

    def assertPutBack(self, done, services=('api', 'worker', 'web'), proxy='--no-recreate'):
        self.assertNotEqual(done.returncode, 0, 'the deploy did fail')
        self.assertEqual(self.tagged(r'mazimi-\w+:rollback-\d+', 'latest'), list(services))
        self.assertTrue(self.up()[-2].endswith(f"up -d --no-build --no-deps --force-recreate {' '.join(services)}"), self.up())
        self.assertTrue(self.up()[-1].endswith(f'up -d --no-deps {proxy} caddy'), self.up())
        self.assertFalse(self.called('migrate revert'))

    def assertUntouched(self, done):
        self.assertNotEqual(done.returncode, 0)
        self.assertFalse(self.up(), 'no service was started')
        self.assertFalse([line for line in self.called('docker tag') if line.endswith(':latest')],
                         'latest still names the version that runs')

    def test_a_good_deploy(self):
        done = self.deploy()
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        everything = ['api', 'worker', 'web']
        self.assertEqual(self.tagged('sha256:old', r'rollback-\d+'), everything)
        self.assertEqual(self.tagged(r'mazimi-\w+:candidate', 'latest'), everything)
        self.assertEqual(self.tagged(r'mazimi-\w+:latest', 'last-good'), everything)
        self.assertEqual(self.tagged(r'mazimi-\w+:rollback-\d+', 'latest'), [])
        order = self.calls.read_text()
        steps = ['docker tag sha256:old', ' build --parallel', 'api-migrate',
                 'docker tag mazimi-api:candidate', ' up -d api worker web', ' up -d --no-deps caddy',
                 'docker tag mazimi-api:latest']
        self.assertEqual(sorted(steps, key=order.index), steps)
        self.assertEqual(len(self.up()), 2)
        self.assertFalse((self.root / 'backups' / '.deploy-running').exists())

    def test_new_images_are_not_latest_before_their_migrations(self):
        """`latest` is what the watchdog, a restore and the timers start."""
        for name, env in {'build': {'BUILD_FAILS': '1'}, 'migration': {'MIGRATE_FAILS': '1'}}.items():
            with self.subTest(name):
                self.assertUntouched(self.deploy(**env))
        for line in self.called(' build ') + self.called('api-migrate'):
            self.assertIn('compose.candidate.yml', line)

    def test_the_previous_version_comes_back(self):
        for name, env in {'api sick': {'SICK': 'api'}, 'worker sick': {'SICK': 'worker'},
                          'start refused': {'UP_FAILS': '1'}}.items():
            with self.subTest(name):
                done = self.deploy(**env)
                self.assertPutBack(done)
                self.assertIn('previous version runs again', done.stderr)
                self.assertEqual(self.tagged(r'mazimi-\w+:latest', 'last-good'), [], 'a sick version is not good')

    def test_an_interrupted_deploy_puts_the_previous_version_back(self):
        for signal in ('INT', 'HUP', 'TERM'):
            with self.subTest(signal):
                self.assertPutBack(self.deploy(SICK='web', SIGNAL=signal))

    def test_a_stopped_service_does_not_cost_the_others_their_way_back(self):
        done = self.deploy(SICK='api', WAS_ID='worker', WAS='exited ')
        self.assertPutBack(done)

    def test_a_worker_without_a_way_back_does_not_stop_api_and_web(self):
        done = self.deploy(SICK='api', WAS_ID='worker', WAS='restarting ')
        self.assertPutBack(done, ('api', 'web'))

    def test_a_sick_version_is_never_the_one_to_go_back_to(self):
        for was in ('running unhealthy', 'running starting', 'restarting ', 'created '):
            with self.subTest(was):
                done = self.deploy(SICK='api', WAS_ID='web', WAS=was, GOOD='mazimi-web:last-good')
                self.assertPutBack(done)
                self.assertEqual(self.tagged('sha256:good', r'rollback-\d+'), ['web'])
                self.assertUntouched(self.deploy(WAS_ID='web', WAS=was))
                self.assertFalse(self.called(' build '))
        done = self.deploy(WAS_ID='web', WAS='restarting ', DEPLOY_WITHOUT_ROLLBACK='true')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_a_docker_that_does_not_answer_is_not_a_first_deploy(self):
        self.assertUntouched(self.deploy(PS_FAILS='1'))

    def test_without_curl_nothing_starts(self):
        (self.bin / 'curl').unlink()
        for name in ('bash', 'dirname', 'docker', 'openssl'):
            if not (self.bin / name).exists():
                (self.bin / name).symlink_to(shutil.which(name))
        done = self.deploy(PATH=str(self.bin))
        self.assertUntouched(done)
        self.assertIn('curl is required', done.stderr)

    def test_a_first_deploy_has_nothing_to_go_back_to(self):
        self.assertEqual(self.deploy(FIRST='all').returncode, 0)
        done = self.deploy(FIRST='all', UP_FAILS='1')
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(self.tagged('.*', r'rollback-\d+'), [])
        self.assertIn('no previous version', done.stderr)

    def test_the_previous_version_may_be_sick_too(self):
        done = self.deploy(SICK='api', OLD_SICK='1')
        self.assertPutBack(done)
        self.assertNotIn('runs again', done.stderr)
        self.assertIn('not healthy either', done.stderr)

    def test_an_off_host_copy_that_fails_does_not_block_a_deploy(self):
        self.settings('DOMAIN=app.example', 'DB_PASSWORD=x', 'OFFICIAL_PAGE_MCP_TOKEN=x', 'USE_S3=true')
        done = self.deploy(PENDING='1')
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn('off-host copy', done.stdout + done.stderr)

    def test_an_interrupted_restore_ends_with_a_deploy(self):
        (self.root / 'backups').mkdir()
        mark = self.root / 'backups' / '.restore-in-progress'
        mark.touch()
        self.deploy()
        self.assertFalse(mark.exists())

    def test_a_bad_proxy_file_stops_before_the_build(self):
        self.assertUntouched(self.deploy(CADDYFILE_BAD='1'))
        self.assertFalse(self.called(' build '))

    def test_the_proxy_loads_its_file_and_is_checked(self):
        self.assertEqual(self.deploy().returncode, 0)
        order = self.calls.read_text()
        self.assertLess(order.index(' up -d'), order.index('caddy reload'))
        for name, env in {'down': {'PROXY_DOWN': '1'}, 'refused': {'RELOAD_FAILS': '1'}}.items():
            with self.subTest(name):
                self.assertPutBack(self.deploy(**env), proxy='--force-recreate')

    def test_a_site_of_another_project_is_never_dropped(self):
        other = 'other.example'
        done = self.deploy(OTHER=other)
        self.assertUntouched(done)
        self.assertIn(other, done.stderr)
        self.assertFalse(self.called(' build '))
        for env in ({'KEPT': other}, {'DEPLOY_DROP_SITES': 'true'}, {'PROXY_STOPPED': '1'}):
            with self.subTest(env):
                done = self.deploy(OTHER=other, **env)
                self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_networks_connected_by_hand_are_kept(self):
        """The proxy is on the team board's network by hand, web through
        compose.team.yml, and the API was on a network of ours that is off now."""
        nets = {'BY_HAND': 'caddy:board api:mazimi_planner', 'DECLARED': 'web:board'}
        joined = 'docker network connect board id-caddy'
        self.assertEqual(self.deploy(**nets).returncode, 0)
        self.assertEqual(self.called('network connect'), [joined])
        self.assertPutBack(self.deploy(**nets, RELOAD_FAILS='1'), proxy='--force-recreate')
        self.assertEqual(self.called('network connect'), [joined, joined], 'after a rollback too')
        self.assertEqual(self.deploy(BY_HAND='api:other web:other').returncode, 0)
        self.assertEqual(self.called('network connect'),
                         ['docker network connect other id-api', 'docker network connect other id-web'])
        done = self.deploy(**nets, CONNECT_FAILS='1')
        self.assertEqual(done.returncode, 0, 'their network does not fail our deploy')
        self.assertIn('could not join the network board', done.stdout)

    def test_the_network_list_outlives_a_deploy_that_was_killed(self):
        listed = self.root / 'backups' / '.service-networks'
        joined = ['docker network connect board id-caddy']
        done = self.deploy(BY_HAND='caddy:board', SICK='web', SIGNAL='KILL')
        self.assertEqual(done.returncode, -9)
        self.assertIn('caddy board', listed.read_text())
        # The proxy is new by now and no longer on it; only the list knows.
        self.assertUntouched(self.deploy(BUILD_FAILS='1'))
        self.assertTrue(listed.exists())
        self.assertEqual(self.deploy(CONNECT_FAILS='1').returncode, 0)
        self.assertTrue(listed.exists(), 'not back yet')
        self.assertEqual(self.deploy().returncode, 0)
        self.assertEqual(self.called('network connect'), joined * 2, 'before and after the proxy is replaced')
        self.assertFalse(listed.exists())

    def test_networks_come_back_without_a_previous_version_too(self):
        done = self.deploy(BY_HAND='api:board', WAS_ID='web', WAS='restarting ',
                           DEPLOY_WITHOUT_ROLLBACK='true', SICK='web', SIGNAL='TERM',
                           CONNECT_FAILS='1')
        self.assertIn('no previous version', done.stderr)
        self.assertEqual(len(self.called('network connect')), 2, 'after the start and on the way out')

    def test_development_targets_never_touch_production(self):
        shutil.copy(REPO / 'Makefile', self.root)
        settings = self.root / '.env.production'
        kept = settings.read_text()
        for target, command in {'dev': 'up --build', 'dev-up': 'up --build', 'dev-down': 'down',
                                'clean': 'down -v'}.items():
            with self.subTest(target):
                def make():
                    self.calls.write_text('')
                    return subprocess.run(['make', '-C', str(self.root), target], capture_output=True, text=True,
                                          env={'PATH': f'{self.bin}:/usr/bin:/bin'})
                settings.write_text(kept)
                refused = make()
                self.assertNotEqual(refused.returncode, 0)
                self.assertIn('Refused', refused.stderr)
                self.assertFalse(self.called('docker'))
                settings.unlink()
                self.assertEqual(make().returncode, 0)
                self.assertEqual(self.called('docker'), [f'docker compose -f compose.dev.yml {command}'])

    def test_no_make_target_starts_a_version_past_the_deploy_script(self):
        self.assertNotIn('--build', (REPO / 'Makefile').read_text().split('prod-up:')[1])

    def test_a_proxy_file_edited_on_the_host_stops_pull_and_deploy(self):
        """With real git: neither may overwrite sites somebody added by hand."""
        def git(where, *args):
            return subprocess.run(['git', '-C', str(where), '-c', 'user.name=t', '-c', 'user.email=t@example.test', *args],
                                  capture_output=True, text=True)

        origin = self.tmp / 'origin'
        (origin / 'infra' / 'caddy').mkdir(parents=True)
        shared = origin / 'infra' / 'caddy' / 'Caddyfile'
        shared.write_text('app.example {\n}\n')
        git(self.tmp, 'init', '-q', str(origin))
        git(origin, 'add', '.')
        self.assertEqual(git(origin, 'commit', '-qm', 'one').returncode, 0)
        host = self.tmp / 'host'
        self.assertEqual(git(self.tmp, 'clone', '-q', str(origin), str(host)).returncode, 0)
        shutil.copytree(host / '.git', self.root / '.git')
        (self.root / 'infra' / 'caddy').mkdir()
        mine = self.root / 'infra' / 'caddy' / 'Caddyfile'
        mine.write_text(shared.read_text())
        self.assertEqual(self.deploy().returncode, 0)

        edited = shared.read_text() + 'other.example {\n}\n'
        mine.write_text(edited)
        shared.write_text(shared.read_text() + 'import host/*.caddy\n')
        git(origin, 'commit', '-qam', 'two')
        pulled = git(self.root, 'pull', '--ff-only')
        self.assertNotEqual(pulled.returncode, 0)
        self.assertIn('infra/caddy/Caddyfile', pulled.stderr)
        done = self.deploy()
        self.assertNotEqual(done.returncode, 0)
        self.assertIn('infra/caddy/host/', done.stderr)
        self.assertFalse(self.called('docker compose --env-file'), 'nothing was touched')
        self.assertEqual(mine.read_text(), edited)

    def test_a_second_ctrl_c_does_not_reach_the_rollback(self):
        """The terminal signals its foreground process group, and Docker obeys
        although the script ignores it."""
        self.calls.write_text('')
        terminal, end = os.openpty()
        with patch('ops_stubs.subprocess.run', lambda *args, capture_output, **kwargs: subprocess.Popen(
                *args, **kwargs, stdin=end, stdout=end, stderr=end, start_new_session=True,
                preexec_fn=lambda: fcntl.ioctl(0, termios.TIOCSCTTY, 0))):
            deploy = self.run_script('deploy.sh', SICK='web', SIGNAL='INT')
        os.close(end)
        try:
            while os.read(terminal, 4096):
                pass
        except OSError:  # Linux: the other end is closed
            pass
        os.close(terminal)
        self.assertNotEqual(deploy.wait(), 0)
        foreground = [own == front for own, front in
                      (line.split() for line in Path(f'{self.calls}.groups').read_text().splitlines())]
        self.assertEqual(foreground, [True, False, False], 'the start, then the rollback')

    def test_a_start_that_hangs_when_interrupted_is_ended(self):
        """Compose 5.3 does after Ctrl+C, and the services are down meanwhile."""
        for signal in ('INT', 'HUP'):
            with self.subTest(signal):
                began = time.monotonic()
                self.assertPutBack(self.deploy(UP_HANGS=signal))
                self.assertLess(time.monotonic() - began, 40)
                hung = Path(f'{self.calls}.hung').read_text().strip()
                self.assertNotEqual(subprocess.run(['ps', '-p', hung], capture_output=True).returncode, 0)

    def test_half_replaced_containers_are_removed_before_every_start(self):
        """Compose leaves a twin when an `up` is interrupted, and fails on its name."""
        self.assertPutBack(self.deploy(TWIN='api', SICK='web'))
        calls = [line for line in self.called('docker ') if ' rm -f id-' in line or ' up -d ' in line]
        twin = 'docker rm -f id-api-twin'
        self.assertEqual([line if ' rm ' in line else 'up' for line in calls], [twin, 'up', twin, 'up', 'up'])

    def test_a_failed_version_never_replaces_the_proxy(self):
        """It serves other projects too."""
        for env in ({'SICK': 'api'}, {'UP_FAILS': '1'}):
            with self.subTest(env):
                self.assertPutBack(self.deploy(**env))
                self.assertEqual([line.split(' up ')[1] for line in self.up() if line.endswith('caddy')],
                                 ['-d --no-deps --no-recreate caddy'])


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
        shipped = {p.name for p in (REPO / 'scripts' / 'systemd').iterdir()} - self.BY_HAND
        self.assertEqual({p.name for p in self.units.iterdir()}, shipped)
        self.assertEqual(self.started(), {n for n in shipped if n.endswith('.timer')})
        for unit in self.units.iterdir():
            self.assertNotIn('/opt/mazimi', unit.read_text())

    BY_HAND = {'mazimi-cost-guard.service', 'mazimi-cost-guard.timer'}

    def test_the_guard_that_can_stop_the_server_is_not_touched(self):
        for answer in (None, 'disabled', 'enabled'):
            with self.subTest(answer):
                self.setUp()
                self.enabled(answer)
                (self.units / 'mazimi-cost-guard.service').write_text('as installed')
                self.install()
                self.assertEqual((self.units / 'mazimi-cost-guard.service').read_text(), 'as installed')
                self.assertFalse([c for c in self.called('cost-guard') if 'enable --now' in c])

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
