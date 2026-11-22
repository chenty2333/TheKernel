"""Guarded teardown regressions using only synthetic, ordinary pipelines."""

import os
from pathlib import Path
import shlex
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import worker


QUICK = worker.Budget(sandbox_seconds=0.5, cpu_seconds=2, outer_seconds=8)
LAUNCHER = """
import subprocess, sys, time
subprocess.Popen(sys.argv[sys.argv.index("--") + 1:])
time.sleep(6)
"""


class TeardownTests(unittest.TestCase):
    def test_timeout_reaps_pipeline_before_releasing_status(self):
        # Model staggered shutdown deterministically: the launcher exits
        # before its ordinary pipeline, which needs cleanup by its owner.
        with tempfile.TemporaryDirectory() as temporary:
            pid_file = Path(temporary) / "shell.pid"
            script = (f"printf '%s\\n' \"$$\" > {shlex.quote(str(pid_file))}; "
                      "printf ordinary | { cat >/dev/null; sleep 5; }")
            status, output = worker.run_subject(
                [sys.executable, "-I", "-B", "-c", LAUNCHER], script,
                stdin=subprocess.DEVNULL, budget=QUICK,
            )
            self.assertEqual((status, output), (124, b"subject exceeded its time limit\n"))
            pid = int(pid_file.read_text(encoding="ascii"))
            with self.assertRaises(ProcessLookupError):
                os.close(os.pidfd_open(pid))
            with self.assertRaises(ChildProcessError):
                os.waitpid(-1, os.WNOHANG)

    @unittest.skipUnless(Path(worker.BWRAP).is_file(), "requires Bubblewrap")
    def test_bwrap_timeout_and_normal_exit(self):
        command = [
            worker.BWRAP, "--unshare-user", "--unshare-pid", "--unshare-net",
            "--die-with-parent", "--new-session", "--clearenv",
            "--ro-bind", "/usr", "/usr", "--symlink", "usr/lib64", "/lib64",
            "--setenv", "PATH", "/usr/bin",
        ]
        for script, expected in (
            ("printf ordinary | { cat >/dev/null; sleep 5; }",
             (124, b"subject exceeded its time limit\n")),
            ("printf normal | cat; exit 7", (7, b"normal")),
            ("printf '%040000d' 1", (122, b"subject exceeded its visible output limit\n")),
        ):
            with self.subTest(expected=expected):
                result = worker.run_subject(command, script, stdin=subprocess.DEVNULL, budget=QUICK)
                self.assertEqual(result, expected)
                with self.assertRaises(ChildProcessError):
                    os.waitpid(-1, os.WNOHANG)


if __name__ == "__main__":
    unittest.main()
