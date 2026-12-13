from datetime import datetime
import os
import select
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase, mock

from tools.dev import host_timing_guard as guard


class HostTimingTests(TestCase):
    def setUp(self):
        # Legacy marker/descendant tests exercise their own clock-independent
        # condition. Clock policy is checked separately at both boundaries.
        clock = mock.patch.object(guard, 'available_seconds', return_value=3600)
        self.clock = clock.start()
        self.addCleanup(clock.stop)

    def test_no_start_when_budget_will_not_fit(self):
        self.clock.return_value = 35
        self.assertIsNone(guard.shift_reason(35))
        self.assertIsNotNone(guard.shift_reason(36))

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

    def test_handover_checks_new_live_marker_even_after_a_clear_scan(self):
        with TemporaryDirectory() as tmp:
            d = Path(tmp) / 'host-timing'

            def clear_legacy_scan(*_):
                d.mkdir()
                (d / 'os12.pid').write_text(f'{os.getpid()}\nopened_at=now\n')
                return None

            with mock.patch.object(guard, 'conflict', side_effect=clear_legacy_scan):
                self.assertEqual(guard.admission(d, found={}), f'OS12 timed window pid={os.getpid()}')

    def test_cleanup_signals_a_child_adopted_after_the_first_snapshot(self):
        child_code = """
import os, signal, subprocess, sys
from pathlib import Path
def on_term(*_):
    late = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(30)"],
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL, start_new_session=True)
    Path(sys.argv[1]).write_text(str(late.pid))
    os._exit(0)
signal.signal(signal.SIGTERM, on_term)
print('ready', flush=True)
signal.pause()
"""
        supervisor_code = """
import ctypes, os, select, signal, subprocess, sys
from pathlib import Path
from tools.dev import host_timing_guard as guard
late = Path(sys.argv[2])
guard.TIMING_DIRECTORY = late.parent
guard.available_seconds = lambda now=None: 3600
assert ctypes.CDLL(None).prctl(36, 1, 0, 0, 0) == 0
child = subprocess.Popen([sys.executable, "-c", sys.argv[1], str(late)], stdout=subprocess.PIPE)
try:
    assert select.select([child.stdout], [], [], 3)[0], "TERM handler readiness timed out"
    assert child.stdout.readline().strip() == b"ready", "child exited before installing TERM handler"
    guard.stop_private(child, guard.processes())
    assert late.is_file(), "TERM handler did not create the late child"
    assert not guard.live_pid(int(late.read_text())), "late adopted child survived cleanup"
finally:
    if child.poll() is None:
        child.kill()
        child.wait()
    if late.is_file():
        try:
            # This supervisor is the subreaper and owns the unreaped pid.
            pid = int(late.read_text())
            if os.waitpid(pid, os.WNOHANG)[0] == 0:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
        except ChildProcessError:
            pass
"""
        with TemporaryDirectory() as tmp:
            result = subprocess.run(
                [sys.executable, '-c', supervisor_code, child_code,
                 str(Path(tmp) / 'adopted')],
                capture_output=True, text=True, timeout=10,
            )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_marker_opening_stops_private_tree_and_invalidates_run(self):
        # Each fresh interpreter needs its own private clock and marker.
        # The outer test launcher still follows the actual host policy.
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            timing = root / '.cache/host-timing'
            timing.mkdir(parents=True)
            terminated = root / 'term-handler-ran'
            receipt = root / 'scratch/round4/.accepted'
            program = (
                'import os,sys,signal,subprocess; from pathlib import Path\n'
                'def on_term(*_):\n Path(sys.argv[1]).touch(); sys.exit(0)\n'
                'signal.signal(signal.SIGTERM,on_term); '
                'c=subprocess.Popen([sys.executable,"-c","import time; time.sleep(30)"],start_new_session=True); '
                'print(os.getpid(), c.pid, flush=True); signal.pause()'
            )
            proc = subprocess.Popen(
                [sys.executable, '-c',
                 'import sys;from pathlib import Path;from tools.dev import host_timing_guard as g;'
                 'g.TIMING_DIRECTORY=Path(sys.argv.pop(1));g.available_seconds=lambda now=None: 3600;sys.exit(g.main())',
                 str(timing), '--budget-seconds', '30', '--accept', str(receipt), sys.executable, '-c', program, str(terminated)],
                env={**os.environ, 'HOME': str(root), 'THEKERNEL_STATE_DIR': str(root / 'scratch')},
                stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            )
            try:
                self.assertTrue(select.select([proc.stdout], [], [], 5)[0], 'guarded work did not start')
                line = proc.stdout.readline()
                if not line:
                    self.fail(f'guard exited before readiness: {proc.communicate(timeout=5)[1]!r}')
                pids = [int(n) for n in line.split()]
                self.assertEqual(len(pids), 2)
                marker = timing / 'os12.pid'
                marker.write_text(str(os.getpid()))
                _, err = proc.communicate(timeout=5)
                self.assertEqual(proc.returncode, 75, err)
                self.assertFalse(terminated.exists(), 'timing owners must not wait for a TERM handler')
                self.assertFalse(receipt.exists())
                self.assertTrue(marker.exists())
                self.assertFalse(any(guard.live_pid(pid) for pid in pids))
            finally:
                if proc.poll() is None:
                    proc.terminate()
                    proc.communicate(timeout=5)


class DaytimeWindowTests(TestCase):
    def test_clock_boundaries_and_teardown_margin(self):
        def at(hour, minute=0, second=0):
            return datetime(2026, 11, 22, hour, minute, second, tzinfo=guard.JST)
        self.assertEqual(guard.available_seconds(at(9, 59, 59)), 0)
        self.assertEqual(guard.available_seconds(at(10)), 12*3600 - guard.HAND_BACK_SECONDS)
        self.assertIsNone(guard.shift_reason(60, at(21, 57)))
        self.assertIsNotNone(guard.shift_reason(61, at(21, 57)))
        for t in (at(21, 58), at(22), at(0)):
            self.assertEqual(guard.available_seconds(t), 0)

    def test_wait_option_never_parks_a_host_process(self):
        with TemporaryDirectory() as tmp, mock.patch.object(sys, "argv", ["guard", "--wait", "not-a-command"]), \
             mock.patch.object(guard.time, "sleep", side_effect=AssertionError), \
             mock.patch.object(guard.subprocess, "Popen", side_effect=AssertionError):
            self.assertEqual(guard.main(Path(tmp)), 75)
