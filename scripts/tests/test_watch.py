"""The watchdog, the failure hook and the way this host tells somebody."""
import os
import re
import time

from ops_stubs import REPO, HostScripts

INSPECT = '''
case "$1" in
  ps) for a; do case "$a" in *service="${GONE:-}") ;; *service=*) echo "id-${a##*service=}"
       case "$a" in *service="${TWIN:-}") echo "id-$TWIN-twin" ;; esac ;; esac; done ;;
  inspect) for id; do :; done
     case "$*" in *"{{.Name}}"*) case "$id" in *-twin) echo "/0123_mazimi-$TWIN-1" ;; *) echo "/mazimi-${id#id-}-1" ;; esac; exit ;; esac
     cat "%s/state-$id" 2>/dev/null || echo "running healthy" ;;
  restart) exit ${RESTART_FAILS:-0} ;;
  compose) case "$*" in *ops-notify*) exit ${TOOL_FAILS:-0} ;; esac ;;
esac'''


class Watch(HostScripts):
    def setUp(self):
        super().setUp()
        self.command('docker', INSPECT % self.tmp)
        self.command('curl', f'cat >> "{self.tmp}/curl-stdin"')

    def state(self, service, text):
        (self.tmp / f'state-id-{service}').write_text(text + '\n')

    def told(self, what='ops-notify open'):
        return [line for line in self.called(what) if line.startswith('docker compose')]

    def pinged(self):
        path = self.tmp / 'curl-stdin'
        return path.exists() and 'beat.example' in path.read_text()

    def watch(self, **env):
        done = self.run_script('worker-watchdog.sh', **env)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done

    def test_a_healthy_host_pings_and_says_nothing(self):
        self.settings('OPS_HOST_HEARTBEAT_URL="https://beat.example/host"')
        self.watch()
        self.assertTrue(self.pinged())
        self.assertNotIn('beat.example', self.calls.read_text(), 'the address stays out of the process list')
        self.assertFalse(self.called('docker restart') + self.told())

    def test_no_heartbeat_address_is_fine(self):
        self.watch()
        self.assertFalse(self.called('curl'))

    def test_a_restart_is_told_once_and_closed_after_a_quiet_hour(self):
        self.settings('OPS_HOST_HEARTBEAT_URL=https://beat.example/host')
        for service in ('api', 'worker', 'web', 'caddy'):
            with self.subTest(service):
                self.calls.write_text('')
                self.state(service, 'running unhealthy')
                self.watch()
                self.assertEqual(len(self.called(f'docker restart id-{service}')), 1)
                self.assertEqual(len(self.told(f'ops-notify open restart-{service}')), 1)
                self.assertFalse(self.pinged(), 'a sick host does not say it is well')
                self.watch()
                self.assertEqual(len(self.told()), 1, 'not again five minutes later')
                self.state(service, 'running healthy')
                self.watch()
                self.assertFalse(self.told('ops-notify close'), 'it may come back')
                mark = self.tmp / 'watchdog-state' / service
                os.utime(mark, (time.time() - 3700,) * 2)
                self.watch()
                self.assertEqual(len(self.told(f'ops-notify close restart-{service}')), 1)
                self.assertFalse(mark.exists())
                (self.tmp / 'curl-stdin').unlink()

    def test_a_failed_restart_does_not_hide_the_next_service(self):
        self.state('api', 'exited ')
        self.state('worker', 'exited ')
        self.watch(RESTART_FAILS='1')
        self.assertEqual(len(self.told()), 2)

    def test_the_half_made_container_of_a_killed_deploy_is_not_started(self):
        """Two versions of the worker would run side by side."""
        self.state('worker', 'exited ')
        self.state('worker-twin', 'created ')
        self.watch(TWIN='worker')
        self.assertEqual(self.called('docker restart'), ['docker restart id-worker'])

    def test_a_container_that_keeps_dying_is_told(self):
        self.state('worker', 'restarting ')
        self.watch()
        self.assertEqual(len(self.told('ops-notify open restart-worker')), 1)

    def test_a_service_that_never_started_or_is_gone_is_told(self):
        self.settings('OPS_HOST_HEARTBEAT_URL=https://beat.example/host')
        self.state('web', 'created ')
        self.watch(GONE='api')
        self.assertEqual(self.called('docker restart'), ['docker restart id-web'])
        self.assertEqual(len(self.told('ops-notify open restart-web')), 1)
        self.assertEqual(len(self.told('ops-notify open restart-api')), 1)
        self.assertFalse(self.pinged())

    def test_a_service_that_is_starting_is_given_time(self):
        self.state('web', 'running starting')
        self.watch()
        self.assertFalse(self.called('docker restart') + self.told())

    def test_a_running_deploy_is_left_alone_but_not_a_dead_one(self):
        (self.root / 'backups').mkdir()
        mark = self.root / 'backups' / '.deploy-running'
        mark.touch()
        self.state('api', 'exited ')
        self.watch()
        self.assertFalse(self.called('docker restart') + self.told())
        os.utime(mark, (time.time() - 3600,) * 2)
        self.watch()
        self.assertEqual(len(self.told()), 1)

    def test_one_off_containers_are_not_services(self):
        self.watch()
        for line in self.called('docker ps'):
            self.assertIn('com.docker.compose.oneoff=False', line)

    def test_a_restore_is_left_alone(self):
        self.settings('OPS_HOST_HEARTBEAT_URL=https://beat.example/host')
        (self.root / 'backups').mkdir()
        (self.root / 'backups' / '.restore-in-progress').touch()
        self.state('api', 'exited ')
        self.watch()
        self.assertFalse(self.called('docker restart') or self.pinged())

    def test_the_webhook_is_called_when_docker_is_down(self):
        self.settings('OPS_ALERT_WEBHOOK_URL=https://hook.example/secret', 'OPS_ALERT_WEBHOOK_FORMAT=discord')
        done = self.run_script('ops-notify.sh', 'unit-failed', 'mazimi-backup', TOOL_FAILS='1')
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn('hook.example', (self.tmp / 'curl-stdin').read_text())
        sent = [line for line in self.called('{"content":') if 'mazimi-backup' in line]
        self.assertEqual(len(sent), 1)
        self.assertNotIn('hook.example', self.calls.read_text())

    def test_nobody_to_tell_is_a_failure_and_is_tried_again(self):
        for _ in range(2):
            done = self.run_script('ops-notify.sh', 'unit-failed', 'mazimi-backup', TOOL_FAILS='1')
            self.assertEqual(done.returncode, 1)
            self.assertIn('NOBODY WAS TOLD', done.stderr)
        self.assertEqual(len(self.told()), 2)

    def test_a_unit_that_works_again_closes_its_incident(self):
        self.run_script('ops-notify.sh', 'unit-ok', 'mazimi-backup')
        self.assertFalse(self.told('ops-notify close'), 'no container for the usual good run')
        self.run_script('ops-notify.sh', 'unit-failed', 'mazimi-backup')
        self.run_script('ops-notify.sh', 'unit-ok', 'mazimi-backup')
        self.assertEqual(len(self.told('ops-notify close unit-mazimi-backup')), 1)

    def test_every_timer_has_the_failure_hook(self):
        units = REPO / 'scripts' / 'systemd'
        timers = sorted(units.glob('*.timer'))
        self.assertTrue(timers)
        for timer in timers:
            text = timer.with_suffix('.service').read_text()
            self.assertIn('OnFailure=mazimi-failure@%N.service', text.split('[Service]')[0], timer.name)
            self.assertIn('ops-notify.sh unit-ok %N', text, timer.name)
        self.assertTrue((units / 'mazimi-failure@.service').exists())
        for unit in units.iterdir():
            for script in re.findall(r'/opt/mazimi/(scripts/\S+\.sh)', unit.read_text()):
                self.assertTrue((REPO / script).exists(), f'{unit.name}: {script}')
