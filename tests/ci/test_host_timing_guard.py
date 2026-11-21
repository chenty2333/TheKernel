import os
import subprocess
import sys
import time
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase, mock

from tools.dev import host_timing_guard as guard


class HostTimingTests(TestCase):
    def test_only_timing_owner_controls_provisioned_host(self):
        with TemporaryDirectory() as tmp, mock.patch.object(guard, 'conflict', side_effect=AssertionError):
            d = Path(tmp)
            self.assertIsNone(guard.admission(d))
            p = d / 'os12.pid'
            value = f'{os.getpid()}\nopened_at=now\nbatch=sample\n'
            p.write_text(value)
            self.assertIn(str(os.getpid()), guard.admission(d))
            with mock.patch.object(guard, 'live_pid', return_value=False):
                self.assertIsNone(guard.admission(d))
            self.assertEqual(p.read_text(), value)
            p.write_bytes(b'')
            self.assertIn('valid', guard.admission(d))
            p.unlink()
            self.assertIsNone(guard.admission(d))

    def test_migration_is_detected_without_restarting_supervisor(self):
        with TemporaryDirectory() as tmp, mock.patch.object(guard, 'conflict', return_value='old policy') as old:
            d = Path(tmp) / 'host-timing'
            self.assertEqual(guard.admission(d, found={}), 'old policy')
            self.assertFalse(d.exists())
            d.mkdir()
            self.assertIsNone(guard.admission(d))
            old.assert_called_once()
            self.assertLessEqual(guard.POLL_INTERVAL, .2)

    def test_marker_opening_stops_private_tree_and_invalidates_run(self):
        # The real host marker is never touched. The outer test launcher
        # continues to obey the actual OS timing window.
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            timing = root / '.cache/host-timing'
            timing.mkdir(parents=True)
            ready = root / 'ready'
            receipt = root / 'scratch/round4/.accepted'
            program = (
                'import os,sys,time,subprocess; from pathlib import Path; '
                'c=subprocess.Popen([sys.executable,"-c","import time; time.sleep(30)"],start_new_session=True); '
                'Path(sys.argv[1]).write_text(f"{os.getpid()} {c.pid}"); time.sleep(30)'
            )
            proc = subprocess.Popen(
                [sys.executable, '-c',
                 'import sys;from pathlib import Path;from tools.dev import host_timing_guard as g;'
                 'g.TIMING_DIRECTORY=Path(sys.argv.pop(1));sys.exit(g.main())',
                 str(timing), '--accept', str(receipt), sys.executable, '-c', program, str(ready)],
                env={**os.environ, 'HOME': str(root), 'THEKERNEL_STATE_DIR': str(root / 'scratch')},
                stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )
            try:
                deadline = time.monotonic() + 5
                while (not ready.exists() or not ready.stat().st_size) and time.monotonic() < deadline:
                    time.sleep(.01)
                self.assertTrue(ready.exists(), 'guarded work did not start')
                pids = [int(n) for n in ready.read_text().split()]
                self.assertEqual(len(pids), 2)
                marker = timing / 'os12.pid'
                marker.write_text(str(os.getpid()))
                _, err = proc.communicate(timeout=5)
                self.assertEqual(proc.returncode, 75, err)
                self.assertFalse(receipt.exists())
                self.assertTrue(marker.exists())
                self.assertFalse(any(guard.live_pid(pid) for pid in pids))
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    proc.communicate(timeout=5)
