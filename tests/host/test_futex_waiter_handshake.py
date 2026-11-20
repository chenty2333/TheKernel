from __future__ import annotations

import shutil
import subprocess
import unittest
from pathlib import Path

from tests.support import repo_root, test_tmpdir


@unittest.skipUnless(shutil.which("cc"), "requires a host C compiler")
class FutexWaiterHandshakeTests(unittest.TestCase):
    def test_preparation_is_outside_timeout_and_stat_observation_is_live(self):
        fixture = repo_root() / "tests/host/futex_waiter_handshake.c"
        with test_tmpdir() as directory:
            binary = Path(directory) / "futex-handshake"
            compiled = subprocess.run(
                ["cc", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-pthread", str(fixture), "-o", str(binary)],
                capture_output=True, text=True,
            )
            self.assertEqual(compiled.returncode, 0, compiled.stdout + compiled.stderr)
            for mode, marker in (
                ("late-setup", "LIVE_STAT_R_TO_S"),
                ("snapshot-s", "PREPARE_S_REJECTED"),
                ("snapshot-r", "SNAPSHOT_R_REJECTED"),
            ):
                with self.subTest(mode=mode):
                    result = subprocess.run([binary, mode], capture_output=True, text=True, timeout=10)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertIn(marker, result.stdout)
