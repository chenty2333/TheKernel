"""Host checks for strict application-workload results (no VM needed)."""

from contextlib import contextmanager, nullcontext, redirect_stdout
from http.client import HTTPConnection
from io import StringIO
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from tests.support import load_script_module, repo_root, test_tmpdir
from tools import product_suites, thekernel
from tools.product_state import ProductError
from tools.qemu_runner import app_acceptance
from tools.qemu_runner.app_acceptance import (
    AppConfig, BenchmarkTarget, RunnerError, _copy_image, parse_app_log, validate_app_scripts,
)


GIT = (
    "# THEKERNEL_TEST_BEGIN 1 app-git timeout_seconds=60\n"
    "THEKERNEL_APP_CHECK git clone=verified\n"
    "# THEKERNEL_TEST_END 1 app-git result=0\n"
    "THEKERNEL_APP_EXIT_ZERO\n"
)
SQLITE = (
    "# THEKERNEL_TEST_BEGIN 1 app-sqlite timeout_seconds=120\n"
    "THEKERNEL_APP_CHECK sqlite verify=27:1234567890abcdef1234567890abcdef1234567890abcdef\n"
    "# THEKERNEL_TEST_END 1 app-sqlite result=0\n"
    "THEKERNEL_APP_EXIT_ZERO\n"
)


class AppAcceptanceTests(unittest.TestCase):
    def parse(self, transcript, programs=("git",), *, linux=False):
        with test_tmpdir() as temp:
            path = Path(temp) / "console.log"
            path.write_bytes(transcript.encode("utf-8"))
            return parse_app_log(path, programs, linux=linux)

    def test_exact_records_tolerate_serial_carriage_returns_and_noise(self):
        self.assertEqual(
            self.parse("QEMU boot\r\n" + GIT.replace("\n", "\r\n") + "Power down\n"),
            ("THEKERNEL_APP_CHECK git clone=verified",),
        )

    def test_forged_or_incomplete_transcript_does_not_pass(self):
        check = "THEKERNEL_APP_CHECK git clone=verified\n"
        bad = {
            "no guest assertion": GIT.replace(check, ""),
            "output escaped case": check + GIT.replace(check, ""),
            "passed after a bad return": GIT.replace("result=0", "result=1"),
            "stale duplicate": GIT + check,
            "wrong observed value": GIT.replace("clone=verified", "clone=skipped"),
            "no clean suite completion": GIT.split("THEKERNEL_APP_EXIT_ZERO")[0],
            "missing executable": GIT.replace(check, "THEKERNEL_APP_ERROR git missing=/usr/bin/git\n"),
        }
        for reason, transcript in bad.items():
            with self.subTest(reason=reason), self.assertRaises(RunnerError):
                self.parse(transcript)

    def test_linux_identity_is_checked(self):
        with self.assertRaisesRegex(RunnerError, "Linux 7.2.3"):
            self.parse(GIT, linux=True)
        self.parse("[    0.000000] Linux version 7.2.3 (test)\n" + GIT, linux=True)

    def test_assertions_are_owned_by_each_selected_program_in_order(self):
        sqlite_after_git = SQLITE.replace("1 app-sqlite", "2 app-sqlite")
        ordered = GIT.removesuffix("THEKERNEL_APP_EXIT_ZERO\n") + sqlite_after_git
        self.assertEqual(len(self.parse(ordered, ("git", "sqlite"))), 2)
        with self.assertRaisesRegex(RunnerError, "application protocol"):
            self.parse(ordered, ("sqlite", "git"))
        with self.assertRaisesRegex(RunnerError, "unique names"):
            self.parse(ordered, ("git", "git"))

    def test_sqlite_compares_the_real_verification_digest_not_the_timing(self):
        records = self.parse(SQLITE, ("sqlite",))
        self.assertEqual(records, (
            "THEKERNEL_APP_CHECK sqlite verify=27:1234567890abcdef1234567890abcdef1234567890abcdef",
        ))
        self.assertNotEqual(records, self.parse(SQLITE.replace("abcdef", "bbcdef"), ("sqlite",)))
        with self.assertRaises(RunnerError):
            self.parse(SQLITE.replace("27:123", "0:123"), ("sqlite",))

    def test_real_python_workload_round_trips_files_process_threads_and_tcp(self):
        source = repo_root() / "tests/guest/apps/python-smoke.py"
        with test_tmpdir() as temp:
            result = subprocess.run([sys.executable, "-IB", str(source)], cwd=temp,
                                    capture_output=True, text=True, check=True, timeout=15)
        self.assertEqual(result.stdout.splitlines(), [
            "THEKERNEL_APP_CHECK python files=round-trip",
            "THEKERNEL_APP_CHECK python process=42",
            "THEKERNEL_APP_CHECK python threads=140",
            "THEKERNEL_APP_CHECK python tcp=round-trip",
        ])

    def test_private_writable_copy_does_not_mutate_readonly_source(self):
        with test_tmpdir() as temp:
            original, copy = Path(temp) / "original", Path(temp) / "copy"
            original.write_bytes(b"root filesystem")
            original.chmod(0o400)
            _copy_image(original, copy)
            self.assertEqual(stat.S_IMODE(copy.stat().st_mode), 0o600)
            self.assertEqual(copy.read_bytes(), b"root filesystem")
            copy.write_bytes(b"guest writes")
            self.assertEqual(original.read_bytes(), b"root filesystem")

    def test_app_acceleration_must_be_selected_explicitly(self):
        args = thekernel.build_parser().parse_args(["test", "--suite", "apps", "--app", "git"])
        with self.assertRaisesRegex(ProductError, "explicit --accel"):
            thekernel.test_cmd(args)

    def test_explicit_tcg_uses_a_separate_lane_and_reports_no_kvm_acceptance(self):
        with test_tmpdir() as temp:
            root = Path(temp)
            image = root / "rootfs"
            image.touch()
            args = thekernel.build_parser().parse_args([
                "test", "--suite", "apps", "--accel", "tcg", "--rootfs", str(image), "--app", "git",
            ])

            @contextmanager
            def paired(_args, lane, requested_rootfs):
                self.assertEqual(lane, "apps-tcg")
                self.assertEqual(requested_rootfs, str(image))
                yield (), image, root

            output = StringIO()
            with patch.object(product_suites, "paired_guest", paired), \
                    patch.object(app_acceptance, "run_app_acceptance", return_value=root) as run, \
                    redirect_stdout(output):
                self.assertEqual(thekernel.test_cmd(args), 0)
            self.assertEqual(run.call_args.args[0].accel, "tcg")
            self.assertIn("TCG diagnostic only", output.getvalue())
            self.assertIn("not KVM acceptance", output.getvalue())

    def test_application_oracle_is_separate_from_abi_and_benchmarks(self):
        with test_tmpdir() as temp:
            root = Path(temp)
            image = root / "rootfs"
            linux = root / "bzImage"
            linux.touch()
            args = SimpleNamespace(no_build=False, linux_kernel=None, workdir=None)
            artifacts = SimpleNamespace(root=root, rootfs=image, kernel=root / "kernel",
                                        drive_esp=root / "baseline.esp")
            for lane in ("apps", "apps-tcg", "abi", "benchmark"):
                with self.subTest(lane=lane), \
                        patch.object(product_suites.product_build, "artifacts_for", return_value=artifacts), \
                        patch.object(product_suites.product_build, "build_kernel"), \
                        patch.object(product_suites.product_build, "run_checked"), \
                        patch.object(product_suites.product_state, "state_lock", side_effect=lambda *a, **k: nullcontext()), \
                        patch.object(product_suites.product_state, "validate_artifact_config"), \
                        patch.object(product_suites.subprocess, "run",
                                     return_value=SimpleNamespace(returncode=0, stdout=f"{linux}\n")) as build:
                    with product_suites.paired_guest(args, lane, str(image)) as (targets, _, _):
                        self.assertEqual(targets[1].esp, root / f"out/linux-7.2.3/{lane}.esp")
                    command = build.call_args.args[0]
                    if lane in {"apps", "apps-tcg"}:
                        self.assertIn("--apps", command)
                        self.assertNotIn("--config", command)
                    else:
                        self.assertNotIn("--apps", command)
                        self.assertTrue(command[command.index("--config") + 1].endswith("-q35-abi.config"))

    def test_tcg_still_checks_both_guests_and_exact_records(self):
        with test_tmpdir() as temp:
            root = Path(temp)
            image = root / "rootfs"
            image.write_bytes(b"fixture")
            targets = tuple(BenchmarkTarget(name, image, image) for name in ("baseline", "linux"))
            config = AppConfig(targets, image, root, programs=("git",), accel="tcg")
            calls = []

            def run(guest):
                calls.append((guest.workdir.name, guest.accel, guest.rootfs_mode))
                live_root = Path(guest.rootfs)
                self.assertNotEqual(live_root, image)
                self.assertEqual(live_root.read_bytes(), b"fixture")
                live_root.write_bytes(b"private guest mutation")
                # The Linux guest is not allowed to omit its application evidence.
                content = GIT if guest.workdir.name == "baseline" else "Linux version 7.2.3 (test)\n"
                guest.log_path.write_text(content)
                return SimpleNamespace(guest_clean_shutdown=True, error_message=None,
                                       runner_termination_reason=None, log_path=guest.log_path)

            with patch.object(app_acceptance, "validate_app_scripts"), \
                    patch.object(app_acceptance, "validate_thekernel_esp_kernel"), \
                    patch.object(app_acceptance, "validate_linux_esp_kernel"), \
                    patch.object(app_acceptance, "run", side_effect=run), \
                    self.assertRaisesRegex(RunnerError, "TCG diagnostic failed:\nlinux:"):
                app_acceptance.run_app_acceptance(config)
            self.assertEqual(calls, [("baseline", "tcg", "rw"), ("linux", "tcg", "rw")])
            self.assertEqual(image.read_bytes(), b"fixture")
            self.assertEqual(len(list(root.glob("apps-tcg-*"))), 1)

    def test_interrupted_guest_does_not_launch_the_next_kernel(self):
        with test_tmpdir() as temp:
            root = Path(temp)
            image = root / "rootfs"
            image.write_bytes(b"fixture")
            targets = tuple(BenchmarkTarget(name, image, image) for name in ("baseline", "linux"))
            config = AppConfig(targets, image, root, programs=("git",))
            interrupted = SimpleNamespace(guest_clean_shutdown=False, error_message="interrupted",
                                          runner_termination_reason="interrupted", log_path=root / "console")
            with patch.object(app_acceptance, "validate_app_scripts"), \
                    patch.object(app_acceptance, "validate_thekernel_esp_kernel"), \
                    patch.object(app_acceptance, "validate_linux_esp_kernel"), \
                    patch.object(app_acceptance, "run", return_value=interrupted) as run, \
                    self.assertRaises(KeyboardInterrupt):
                app_acceptance.run_app_acceptance(config)
            self.assertEqual(run.call_count, 1)
            self.assertFalse(list(root.glob("apps-*/boot-*")))

    @unittest.skipUnless(shutil.which("mke2fs") and shutil.which("debugfs"), "requires e2fsprogs")
    def test_preflight_rejects_missing_or_stale_scripts_inside_ext4(self):
        with test_tmpdir() as temp:
            root = Path(temp)
            stage = root / "stage"
            target = stage / "opt/thekernel-tests/apps"
            target.mkdir(parents=True)
            source = repo_root() / "tests/guest/apps"
            shutil.copyfile(source / "run.sh", target / "run.sh")
            shutil.copyfile(source / "workload.sh", target / "workload.sh")
            image = root / "rootfs.img"

            def update_image():
                subprocess.run(["mke2fs", "-q", "-F", "-t", "ext4", "-d",
                                str(stage), str(image), "8192"], check=True, capture_output=True)

            update_image()
            validate_app_scripts(image, ("git",))
            with self.assertRaisesRegex(RunnerError, r"missing: /opt/.*/python-smoke.py"):
                validate_app_scripts(image, ("python",))
            (target / "python-smoke.py").write_text("stale\n")
            update_image()
            with self.assertRaisesRegex(RunnerError, r"differs.*python-smoke.py"):
                validate_app_scripts(image, ("python",))
            shutil.copyfile(source / "python-smoke.py", target / "python-smoke.py")
            update_image()
            validate_app_scripts(image, ("python",))

    def test_browser_loopback_fixture_requires_page_then_correct_javascript_result(self):
        smoke = load_script_module("app_browser_smoke", "tests/guest/apps/minibrowser-smoke.py")
        with smoke.Fixture() as server:
            server.timeout = 2
            thread = threading.Thread(target=lambda: [server.handle_request() for _ in range(6)])
            thread.start()
            connection = HTTPConnection(*server.server_address, timeout=2)

            def request(path):
                connection.request("GET", path)
                response = connection.getresponse()
                return response.status, response.read()

            try:
                self.assertEqual(request("/proof/140")[0], 404)
                self.assertEqual(request("/phase/script")[0], 404)
                status, body = request("/smoke")
                self.assertEqual(status, 200)
                self.assertIn(b"<title>TheKernel MiniBrowser smoke</title>", body)
                self.assertEqual(request("/phase/script")[0], 204)
                self.assertEqual(server.phases, {"script"})
                self.assertEqual(request("/proof/139")[0], 404)
                self.assertFalse(server.proved)
                self.assertEqual(request("/proof/140")[0], 204)
                self.assertTrue(server.proved)
            finally:
                connection.close()
                thread.join()


if __name__ == "__main__":
    unittest.main()
