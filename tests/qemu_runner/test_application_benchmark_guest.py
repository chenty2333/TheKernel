from __future__ import annotations

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import shutil
import os
import signal
import sys
import time
import subprocess
import threading
import unittest

from tests.support import load_script_module, test_tmpdir


class ApplicationBenchmarkGuestTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.driver = load_script_module("application_benchmark_guest", "tests/guest/apps/benchmark.py")

    def test_sqlite_requires_one_upstream_nonempty_verification_and_completion(self):
        parse = self.driver.parse_speedtest_output
        valid = "  TOTAL............................... 1.234s\nVerification Hash: 456 " + "a" * 48 + "\n"
        self.assertEqual(parse(valid), (456, "a" * 48))
        for invalid in (valid.replace("TOTAL", "ABORT"), valid.replace("456", "0"),
                        valid.replace("a" * 48, "a" * 47), valid + valid):
            with self.assertRaises(ValueError): parse(invalid)

    def test_postgresql_requires_all_commits_no_failure_and_real_tps(self):
        valid = ("number of transactions actually processed: 64/64\n"
                 "number of failed transactions: 0 (0.000%)\n"
                 "tps = 123.456 (without initial connection time)\n")
        self.assertEqual(self.driver.parse_pgbench_output(valid, 64), 123.456)
        for invalid in (valid.replace("64/64", "63/64"), valid.replace(": 0 (", ": 1 ("),
                        valid.replace("123.456", "nan"), valid.replace("123.456", "0"), valid + valid):
            with self.assertRaises(ValueError): self.driver.parse_pgbench_output(invalid, 64)

    def test_http_driver_checks_real_status_and_every_body(self):
        driver = self.driver
        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            wrong = False
            status = 200
            disconnect = False
            def do_GET(self):
                payload = b"bad" if self.wrong else driver.HTTP_BODY
                self.send_response(self.status)
                if self.disconnect:
                    self.send_header("Connection", "close")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)
            def log_message(self, *args): pass
        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            connection = driver.http_connection(server.server_port)
            samples = driver.http_requests(connection, 4)
            self.assertEqual(len(samples), 4)
            self.assertTrue(all(value > 0 for value in samples))
            retained = connection.sock
            driver.http_requests(connection, 2)
            self.assertIs(connection.sock, retained)
            Handler.disconnect = True
            with self.assertRaisesRegex(ValueError, "persistent"):
                driver.http_requests(connection, 1)
            connection.close()
            Handler.disconnect = False
            connection = driver.http_connection(server.server_port)
            Handler.wrong = True
            with self.assertRaises(ValueError): driver.http_requests(connection, 1)
            connection.close()
            Handler.wrong, Handler.status = False, 404
            connection = driver.http_connection(server.server_port)
            with self.assertRaises(ValueError): driver.http_requests(connection, 1)
            connection.close()
        finally:
            server.shutdown()
            server.server_close()
            thread.join(timeout=5)


    def test_failed_or_timed_out_command_kills_its_owned_descendants(self):
        # Killing just make/pg_ctl leaves compiler/server descendants running.
        for failure in ("exit", "timeout"):
            with self.subTest(failure=failure), test_tmpdir() as temporary:
                root = Path(temporary)
                script = (
                    "import subprocess, sys, time\n"
                    "from pathlib import Path\n"
                    "child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(60)'])\n"
                    "Path('child.pid').write_text(str(child.pid))\n"
                    + ("sys.exit(3)\n" if failure == "exit" else "time.sleep(60)\n"))
                child = None
                try:
                    with self.assertRaises((subprocess.CalledProcessError, subprocess.TimeoutExpired)):
                        self.driver.run_command([sys.executable, "-c", script], root, "run.log", timeout=0.5)
                    child = int((root / "child.pid").read_text())
                    deadline = time.monotonic() + 2
                    while time.monotonic() < deadline:
                        status = Path(f"/proc/{child}/stat")
                        if not status.exists() or status.read_text().split()[2] == "Z":
                            break
                        time.sleep(0.01)
                    else:
                        self.fail("failed command left its child running")
                finally:
                    if child is not None:
                        try: os.kill(child, signal.SIGKILL)
                        except ProcessLookupError: pass

    @unittest.skipUnless(shutil.which("gcc") and shutil.which("make"), "requires real GCC and make")
    def test_medium_generated_build_links_and_executes_all_translation_units(self):
        with test_tmpdir() as temporary:
            root = Path(temporary)
            units, expected = self.driver.prepare_c_build(root, 32)
            self.assertEqual(units, 34)  # 33 generated units plus main
            self.driver.run_command([shutil.which("make"), "-j1", "CC=" + shutil.which("gcc"), "probe"], root, "make.log")
            self.assertEqual(self.driver.verify_c_build(root, units, expected),
                             {"object_files": 34, "program_result": expected, "executable": True})
            (root / "unit0.o").unlink()
            with self.assertRaises(ValueError): self.driver.verify_c_build(root, units, expected)
            (root / "unit0.c").write_text("not C!\n")
            with self.assertRaises(subprocess.CalledProcessError):
                self.driver.run_command([shutil.which("make"), "-j1", "CC=" + shutil.which("gcc"), "probe"], root, "negative.log")
