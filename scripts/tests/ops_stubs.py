"""A throwaway checkout for the host scripts: the real scripts, stand-in
commands (docker, curl, age, rclone, systemctl) first in PATH, and a made-up
settings file. Nothing here starts a container or uses the network."""
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


class HostScripts(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.root = self.tmp / 'mazimi'
        shutil.copytree(REPO / 'scripts', self.root / 'scripts',
                        ignore=shutil.ignore_patterns('ai', 'forms', 'scraper', 'tests', '__pycache__'))
        self.bin = self.tmp / 'bin'
        self.bin.mkdir()
        self.calls = self.tmp / 'calls'
        self.calls.touch()
        self.command('timeout', 'shift; exec "$@"')  # not on every machine
        self.settings()

    def settings(self, *lines):
        (self.root / '.env.production').write_text('\n'.join(
            ('DATABASE_URL=postgres://u:p@db.example/x', 'JWT_SECRET=signing-secret', *lines)) + '\n')

    def command(self, name, body='exit 0'):
        path = self.bin / name
        path.write_text(f'#!/bin/bash\nprintf "%s\\n" "{name} $*" >> "{self.calls}"\n{body}\n')
        path.chmod(0o755)

    def run_script(self, name, *args, **env):
        return subprocess.run(
            ['/bin/bash', str(self.root / 'scripts' / name), *args], capture_output=True, text=True,
            env={'PATH': f'{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin', 'HOME': str(self.tmp),
                 'OPS_NOTIFY_STATE_DIR': str(self.tmp / 'ops-state'),
                 'SYSTEMD_UNIT_DIR': str(self.tmp / 'no-units'),
                 'STATE_DIRECTORY': str(self.tmp / 'watchdog-state'), **env})

    def called(self, text):
        return [line for line in self.calls.read_text().splitlines() if text in line]
