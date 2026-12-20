from contextlib import ExitStack, nullcontext, redirect_stdout
from io import StringIO
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

from tests.support import test_tmpdir
from tests.qemu_runner.test_errno_comparison import priority_records
from tools.ci.errno_priority import load_expected_errnos
from tools.qemu_runner.abi_differential import (
    AbiConfig, COMPLETE_MARKER, CONTRACTS, PROGRAMS, PROGRAM_CASES, PROGRAM_SUCCESS, PROGRAM_COMPLETIONS, expected_records, parse_abi_log, run_abi_differential, selected_programs,
)
from tools.qemu_runner.kernel_benchmark import BenchmarkTarget
from tools.qemu_runner.model import RunResult
from tools.qemu_runner.runner import RunnerError


def transcript(*, priority_actual=None):
    lines = ["Linux version 7.2.3 (builder)", "Kernel command line: no5lvl"]
    for index, name in enumerate(PROGRAMS, 1):
        if name == "errno-priority":
            lines.extend(priority_records(load_expected_errnos(), priority_actual, index=index))
            continue
        cases = {f"{case}.{CONTRACTS[case][0]}" for case in PROGRAM_CASES[name]}
        lines.append(f"# THEKERNEL_TEST_BEGIN {index} abi-{name} timeout_seconds=120")
        lines.extend(record for record in expected_records() if record.split()[1] in cases)
        lines.extend((PROGRAM_SUCCESS[name], f"# THEKERNEL_TEST_END {index} abi-{name} result=0"))
    if priority_actual is None or priority_actual == load_expected_errnos():
        lines.append(COMPLETE_MARKER)
    return "\n".join(lines) + "\n"


class AbiDifferentialTests(unittest.TestCase):
    def test_enabled_rseq_slice_is_separate_from_the_default_abi_registry(self):
        with patch.dict("os.environ", {}, clear=True):
            self.assertEqual(selected_programs(rseq_slice_extension=True), ("rseq-slice",))
            self.assertEqual(selected_programs(), PROGRAMS)
        self.assertNotIn("rseq-slice", PROGRAMS)
        self.assertIn("SLICE_DISABLED_PROFILE", CONTRACTS["rseq"][2])
        with patch.dict("os.environ", {"THEKERNEL_ABI_PROGRAMS": "rseq"}):
            self.assertEqual(selected_programs(), ("rseq",))
            with self.assertRaisesRegex(RunnerError, "THEKERNEL_ABI_PROGRAMS"):
                selected_programs(rseq_slice_extension=True)
        with patch.dict("os.environ", {"THEKERNEL_ABI_PROGRAMS": "rseq-slice"}):
            with self.assertRaisesRegex(RunnerError, "THEKERNEL_ABI_PROGRAMS"):
                selected_programs()

    def test_enabled_rseq_requires_all_five_real_assertions_and_pinned_linux(self):
        programs = ("rseq-slice",)
        case = "rseq_slice_yield.enabled-differential"
        assertions = [f"THEKERNEL_ABI_ASSERT {case} {name} pass" for name in (
            "V2_REGISTRATION_AND_PRCTL", "IRQ_GRANT_YIELDS", "IRQ_GRANT_EXPIRES_WITHOUT_SYSCALL",
            "UNRELATED_SYSCALL_REVOKES", "UNREGISTER_CLEARS_OPT_IN",
        )]
        lines = ["Linux version 7.2.3 (builder)", "Kernel command line: no5lvl",
                 "# THEKERNEL_TEST_BEGIN 1 abi-rseq-slice timeout_seconds=30",
                 f"THEKERNEL_ABI_CASE {case}", *assertions, f"THEKERNEL_ABI_RESULT {case} pass",
                 "THEKERNEL_RSEQ_SLICE_DIFFERENTIAL_OK", "# THEKERNEL_TEST_END 1 abi-rseq-slice result=0",
                 COMPLETE_MARKER]
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            log.write_text("\n".join(lines))
            self.assertEqual(sum(parse_abi_log(log, linux=True, programs=programs).values()), 8)
            for assertion in assertions:
                with self.subTest(assertion=assertion):
                    log.write_text("\n".join(line for line in lines if line != assertion))
                    with self.assertRaisesRegex(RunnerError, "assertions missing"):
                        parse_abi_log(log, linux=True, programs=programs)
            log.write_text("\n".join(lines).replace("7.2.3", "7.2.4"))
            with self.assertRaisesRegex(RunnerError, "Linux 7.2.3"):
                parse_abi_log(log, linux=True, programs=programs)

    def test_every_handler_number_has_a_registered_behavioral_case(self):
        import tomllib
        from tools.qemu_runner.abi_differential import SYSCALL_CASES
        root = Path(__file__).resolve().parents[2]
        ledger = tomllib.loads((root / "config/linux-contracts.toml").read_text())
        for cell in ledger["cell"]:
            if cell["status"] == "explicit-enosys":
                continue
            with self.subTest(number=cell["number"], name=cell["name"]):
                self.assertIn(cell["number"], SYSCALL_CASES)
                program, case = SYSCALL_CASES[cell["number"]]
                self.assertIn(program, PROGRAM_CASES)
                self.assertIn(case, PROGRAM_CASES[program])

    def test_existing_behavioral_cases_bind_the_syscalls_they_exercise(self):
        from tools.qemu_runner.abi_differential import SYSCALL_CASES
        expected = {
            56: ("ptrace-fork", "ptrace-fork"),
            57: ("ptrace-fork", "ptrace-fork"),
            58: ("ptrace-fork", "ptrace-fork"),
            231: ("wait-abi", "exit_group"),
            59: ("ptrace-exec", "ptrace-exec"),
            322: ("memfd-create", "memfd-create"),
            426: ("io-uring-setup-batch", "io-uring-setup-batch"),
            67: ("sysv-ipc", "sysvipc-shm-dest"),
        }
        for number, binding in expected.items():
            with self.subTest(number=number):
                self.assertEqual(SYSCALL_CASES.get(number), binding)

        # The primary binding is now the direct multithreaded exit_group test.
        # Its previous fork/ptrace evidence must remain independently runnable.
        import tomllib
        ledger = Path(__file__).resolve().parents[2] / "config/linux-contracts.toml"
        row = next(c for c in tomllib.loads(ledger.read_text())["cell"] if c["number"] == 231)
        for program, entry in (("ptrace-fork", "main"), ("wait-abi", "case_exit_group")):
            self.assertIn(program, PROGRAMS)
            self.assertIn(f"tests/guest/portable/{program}-differential.c:{entry}", row["tests"])
        self.assertIn("tests/guest/portable/exit-status.c:main", row["tests"])

    def test_io_multiplexing_syscalls_have_required_raw_cases(self):
        from tools.qemu_runner.abi_differential import SYSCALL_CASES
        for number, name in {
            7: "poll", 23: "select", 270: "pselect6", 271: "ppoll",
            213: "epoll_create", 291: "epoll_create1", 232: "epoll_wait",
            281: "epoll_pwait", 441: "epoll_pwait2",
        }.items():
            with self.subTest(number=number):
                self.assertEqual(SYSCALL_CASES.get(number), ("io-mpx", name))
                self.assertIn(name, PROGRAM_CASES["io-mpx"])
                self.assertTrue(CONTRACTS[name][2])

    def test_registered_programs_own_every_case_and_completion_once(self):
        cases = [case for group in PROGRAM_CASES.values() for case in group]
        self.assertEqual(len(cases), len(set(cases)))
        self.assertEqual(set(cases), set(CONTRACTS))
        self.assertEqual(set(PROGRAMS), set(PROGRAM_SUCCESS))
        root = Path(__file__).resolve().parents[2]
        for program in PROGRAMS:
            source = root / "tests/guest/portable" / f"{program}-differential.c"
            source_text = source.read_text()
            self.assertIn(PROGRAM_SUCCESS[program], source_text)
            for case in PROGRAM_CASES[program]:
                for assertion in CONTRACTS[case][2].split():
                    self.assertIn(assertion, source_text, (program, case, assertion))

    def test_only_hosted_kvm_accepts_the_distinct_shadow_stack_rejection(self):
        programs = ("shadow-stack",)
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            def write(no_shstk, marker, result=0):
                log.write_text("\n".join([
                    "# THEKERNEL_TEST_BEGIN 1 abi-shadow-stack timeout_seconds=30",
                    *expected_records(programs, no_shstk=no_shstk), marker,
                    f"# THEKERNEL_TEST_END 1 abi-shadow-stack result={result}", COMPLETE_MARKER]))

            write(False, PROGRAM_SUCCESS["shadow-stack"])
            supported = parse_abi_log(log, programs=programs, hosted=True)
            self.assertEqual(supported, parse_abi_log(log, programs=programs))
            rejection = "THEKERNEL_SHADOW_STACK_REJECTION_OK"
            write(True, rejection)
            rejected = parse_abi_log(log, programs=programs, hosted=True)
            self.assertNotEqual(supported, rejected)
            with self.assertRaises(RunnerError):
                parse_abi_log(log, programs=programs)
            for alternate, marker, result in [(True, rejection, 77), (False, rejection, 0),
                                               (True, PROGRAM_SUCCESS["shadow-stack"], 0)]:
                write(alternate, marker, result)
                with self.assertRaises(RunnerError):
                    parse_abi_log(log, programs=programs, hosted=True)

    def test_requires_every_assertion_and_exact_linux_version(self):
        with test_tmpdir() as temporary:
            path = Path(temporary) / "console.log"
            path.write_text(transcript())
            parse_abi_log(path, linux=True)
            invalid = [
                transcript().replace(expected_records()[1] + "\n", ""),
                transcript() + expected_records()[1] + "\n",
                transcript().replace("7.2.3", "7.2.30"),
                transcript().replace("7.2.3", "7.2.3-custom"),
                transcript().replace("no5lvl", "other=no5lvl"),
                transcript().replace(COMPLETE_MARKER, ""),
                transcript().replace(" pass", " skip", 1),
                transcript().replace(" enosys", " pass", 1),
                transcript().replace(COMPLETE_MARKER, "# echo " + COMPLETE_MARKER),
                transcript().replace("Linux version", "echo Linux version"),
                "Linux version 7.1.0 (other)\n" + transcript(),
                COMPLETE_MARKER + "\n" + transcript().replace(COMPLETE_MARKER + "\n", ""),
                transcript().replace(expected_records()[0] + "\n" + expected_records()[1],
                                     expected_records()[1] + "\n" + expected_records()[0]),
                transcript().replace(PROGRAM_COMPLETIONS[0] + "\n", ""),
                transcript() + PROGRAM_COMPLETIONS[0] + "\n",
                transcript() + "THEKERNEL_FSATTRS_FAIL cleanup\n",
                transcript() + "THEKERNEL_TEST_SKIP unavailable\n",
                transcript().replace("result=0", "result=1", 1),
            ]
            for text in invalid:
                with self.subTest(text=text[-80:]):
                    path.write_text(text)
                    with self.assertRaises(RunnerError):
                        parse_abi_log(path, linux=True)

    def test_pair_uses_equivalent_private_rootfs_and_cleans_images(self):
        with test_tmpdir() as temporary:
            directory = Path(temporary)
            source = directory / "source.img"
            source.write_bytes(b"same rootfs")
            targets = []
            for name in ("baseline", "linux"):
                kernel, esp = directory / (name + ".kernel"), directory / (name + ".esp")
                kernel.write_bytes(b"kernel")
                esp.write_bytes(b"esp")
                targets.append(BenchmarkTarget(name, kernel, esp))
            calls = []
            def fake_run(config):
                calls.append(config)
                self.assertEqual(config.rootfs.read_bytes(), b"same rootfs")
                self.assertNotEqual(config.rootfs, source)
                self.assertEqual(config.kernel.read_bytes(), b"kernel")
                self.assertEqual(config.esp.read_bytes(), b"esp")
                if len(calls) == 1:
                    targets[1].kernel.write_bytes(b"source changed during trial")
                    targets[1].esp.write_bytes(b"source ESP changed during trial")
                config.rootfs.write_bytes(b"guest mutation")
                config.log_path.write_text(transcript())
                command_lines = config.input_path.read_text().splitlines()
                self.assertEqual(command_lines[0], "failed=0")
                programs = [line for line in command_lines if line.startswith("/opt/thekernel-tests/portable/")]
                self.assertEqual(len(programs), len(PROGRAMS))
                self.assertIn("/opt/thekernel-tests/portable/unix-write-credentials-differential --require-id-change; result=$?", programs)
                self.assertTrue(all(line.endswith("; result=$?") for line in programs))
                self.assertEqual(command_lines.count('[ "$result" = 0 ] || failed=1'), len(PROGRAMS))
                self.assertEqual(sum("THEKERNEL_TEST_BEGIN" in line for line in command_lines), len(PROGRAMS))
                self.assertEqual(sum("THEKERNEL_TEST_END" in line for line in command_lines), len(PROGRAMS))
                printk = "echo 3 > /proc/sys/kernel/printk || failed=1"
                if config.workdir.name == "linux":
                    self.assertEqual(command_lines[1], printk)
                else:
                    self.assertNotIn(printk, command_lines)
                self.assertIn('[ "$failed" = 0 ] && echo ' + COMPLETE_MARKER, command_lines)
                self.assertTrue(all(len(line) < 128 for line in command_lines))
                return RunResult(returncode=0, log_path=config.log_path)
            with patch("tools.qemu_runner.abi_differential.validate_linux_esp_kernel") as validate, patch("tools.qemu_runner.abi_differential.validate_thekernel_esp_kernel") as validate_tk, patch("tools.qemu_runner.abi_differential.run", side_effect=fake_run):
                output = run_abi_differential(AbiConfig(tuple(targets), source, directory))
            validate.assert_called_once_with(calls[1].kernel, calls[1].esp)
            validate_tk.assert_called_once_with(calls[0].kernel, calls[0].esp)
            self.assertNotEqual(calls[1].kernel, targets[1].kernel)
            self.assertEqual(source.read_bytes(), b"same rootfs")
            self.assertEqual(len(calls), 2)
            for field in ("cpus", "memory", "accel", "rootfs_transport", "rootfs_mode", "graphics_profile"):
                self.assertEqual(getattr(calls[0], field), getattr(calls[1], field))
            self.assertFalse((output / "rootfs-base.img").exists())
            self.assertTrue(all(not call.rootfs.exists() for call in calls))
            self.assertTrue(all(not call.kernel.exists() and not call.esp.exists() for call in calls))
            self.assertTrue(all(call.log_path.exists() for call in calls))

    def test_guest_failure_cannot_pass_with_success_markers(self):
        with test_tmpdir() as temporary:
            directory = Path(temporary)
            source = directory / "image"
            source.write_bytes(b"data")
            targets = tuple(BenchmarkTarget(name, source, source) for name in ("baseline", "linux"))
            outcomes = (
                {"returncode": -15},
                {"returncode": 124, "runner_terminated": True, "runner_termination_reason": "timeout"},
                {"returncode": 0, "runner_terminated": True, "runner_termination_reason": "stop-after-marker"},
                {"returncode": 0, "error_message": "runner failure after guest output"},
                {"returncode": 0, "runner_termination_reason": "unexpected-stop"},
                {"returncode": 1, "runner_termination_reason": "kernel-crash",
                 "error_message": "kernel crash while running test abi-clock (diagnostic stream): panic"},
            )
            for outcome in outcomes:
                def fake_run(config):
                    config.log_path.write_text(transcript())
                    return RunResult(log_path=config.log_path, **outcome)
                with self.subTest(outcome=outcome), patch("tools.qemu_runner.abi_differential.validate_linux_esp_kernel"), patch("tools.qemu_runner.abi_differential.validate_thekernel_esp_kernel"), patch("tools.qemu_runner.abi_differential.run", side_effect=fake_run):
                    with self.assertRaisesRegex(RunnerError, "guest failed") as caught:
                        run_abi_differential(AbiConfig(targets, source, directory))
                    reason = outcome.get("error_message") or outcome.get("runner_termination_reason") or "exit=-15"
                    for name in ("baseline", "linux"):
                        self.assertIn(f"{name}: {reason};", str(caught.exception))
            self.assertFalse(list(directory.glob("abi-*/*/rootfs.img")))

    def test_errno_attribution_checks_success_and_both_kinds_of_disagreement(self):
        expected = load_expected_errnos()
        label = next(iter(expected))
        different = dict(expected, **{label: 0})
        good = transcript()
        bad_observation = good.replace(f"THEKERNEL_ERRNO_OBS {label} ", f"THEKERNEL_ERRNO_OBS {label}_UNKNOWN ")
        scenarios = (
            (bad_observation, good, "priority observation|fixture expectation"),
            (transcript(priority_actual=different), good, "kernel=1.*contract=0"),
            (good, transcript(priority_actual=different), "kernel=1.*contract=1"),
            (transcript(priority_actual=different), transcript(priority_actual=different), "kernel=0.*contract=1"),
        )
        with test_tmpdir() as temporary:
            directory = Path(temporary)
            source = directory / "image"
            source.write_bytes(b"data")
            targets = tuple(BenchmarkTarget(name, source, source) for name in ("baseline", "linux"))
            for product, oracle, reason in scenarios:
                with self.subTest(reason=reason), ExitStack() as stack:
                    def fake_run(config):
                        config.log_path.write_text(oracle if config.workdir.name == "linux" else product)
                        return RunResult(returncode=0, log_path=config.log_path)

                    stack.enter_context(patch("tools.qemu_runner.abi_differential.validate_thekernel_esp_kernel"))
                    stack.enter_context(patch("tools.qemu_runner.abi_differential.validate_linux_esp_kernel"))
                    execute = stack.enter_context(patch("tools.qemu_runner.abi_differential.run", side_effect=fake_run))
                    with self.assertRaisesRegex(RunnerError, reason):
                        run_abi_differential(AbiConfig(targets, source, directory))
                    self.assertEqual(execute.call_count, 2)

    def test_stale_linux_payload_is_rejected_before_any_guest(self):
        with test_tmpdir() as temporary:
            directory = Path(temporary)
            source = directory / "image"
            source.write_bytes(b"data")
            targets = tuple(BenchmarkTarget(name, source, source) for name in ("baseline", "linux"))
            with patch("tools.qemu_runner.abi_differential.validate_thekernel_esp_kernel"), patch("tools.qemu_runner.abi_differential.validate_linux_esp_kernel", side_effect=RunnerError("stale Linux ESP")), patch("tools.qemu_runner.abi_differential.run") as execute:
                with self.assertRaisesRegex(RunnerError, "stale Linux ESP"):
                    run_abi_differential(AbiConfig(targets, source, directory))
                execute.assert_not_called()
            self.assertFalse(list(directory.glob("abi-*/*/kernel")))
            self.assertFalse(list(directory.glob("abi-*/*/boot.esp")))

    def test_no_build_never_rebuilds_linux_esp(self):
        from tools import product_build, product_state, product_suites, thekernel
        with test_tmpdir() as temporary, ExitStack() as stack:
            directory = Path(temporary)
            kernel = directory / "linux"
            kernel.write_bytes(b"kernel")
            args = thekernel.build_parser().parse_args([
                "test", "--suite", "abi", "--no-build", "--accel", "kvm",
                "--linux-kernel", str(kernel),
                "--rootfs", str(directory / "graphics.img"),
            ])
            stack.enter_context(patch.object(product_state, "state_root", return_value=directory))
            stack.enter_context(patch.object(product_state, "state_lock", side_effect=lambda *a, **k: nullcontext()))
            build = stack.enter_context(patch.object(product_build, "run_checked"))
            stack.enter_context(patch.object(product_state, "validate_artifact_config"))
            execute = stack.enter_context(patch.object(product_suites, "run_abi_differential", return_value=directory))
            with self.assertRaisesRegex(product_state.ProductError, "existing Linux ESP"):
                product_suites.abi_test_cmd(args)
            execute.assert_not_called()
            esp = directory / "out/linux-7.2.3/abi.esp"
            esp.parent.mkdir(parents=True)
            esp.write_bytes(b"esp")
            with redirect_stdout(StringIO()):
                self.assertEqual(product_suites.abi_test_cmd(args), 0)
            build.assert_not_called()
            execute.assert_called_once()
            self.assertNotEqual(execute.call_args.args[0].rootfs, Path(args.rootfs))

    def test_enabled_rseq_cli_uses_isolated_oracle_inputs_and_summary(self):
        from tools import product_build, product_state, product_suites, thekernel
        with test_tmpdir() as temporary, ExitStack() as stack:
            directory = Path(temporary)
            kernel = directory / "linux"
            kernel.write_bytes(b"kernel")
            rootfs = directory / "private.img"
            rootfs.write_bytes(b"rootfs")
            parser = thekernel.build_parser()
            args = parser.parse_args([
                "test", "--suite", "abi", "--no-build", "--accel", "kvm", "--rseq-slice-extension",
                "--linux-kernel", str(kernel), "--rootfs", str(rootfs),
            ])
            stack.enter_context(patch.dict("os.environ", {}, clear=True))
            stack.enter_context(patch.object(product_state, "state_root", return_value=directory))
            stack.enter_context(patch.object(product_state, "state_lock", return_value=nullcontext()))
            build = stack.enter_context(patch.object(product_build, "run_checked"))
            stack.enter_context(patch.object(product_state, "validate_artifact_config"))
            execute = stack.enter_context(patch.object(product_suites, "run_abi_differential", return_value=directory))
            default_esp = directory / "out/linux-7.2.3/abi.esp"
            default_esp.parent.mkdir(parents=True)
            default_esp.write_bytes(b"default esp")
            with self.assertRaisesRegex(product_state.ProductError, "abi-rseq-slice[.]esp"):
                product_suites.abi_test_cmd(args)
            execute.assert_not_called()
            build.assert_not_called()
            enabled_esp = default_esp.with_name("abi-rseq-slice.esp")
            enabled_esp.write_bytes(b"enabled esp")
            with redirect_stdout(StringIO()) as stdout:
                self.assertEqual(product_suites.abi_test_cmd(args), 0)
            config = execute.call_args.args[0]
            self.assertTrue(config.rseq_slice_extension)
            self.assertEqual(config.rootfs, rootfs)
            self.assertEqual(config.workdir, directory / "runs/abi-rseq-slice")
            self.assertEqual(config.targets[1].esp, enabled_esp)
            self.assertIn("enabled rseq slice compatibility lane", stdout.getvalue())
            self.assertNotIn("PARTIAL", stdout.getvalue())
            build.assert_not_called()

    def test_enabled_rseq_cli_build_asks_for_the_enabled_oracle(self):
        from types import SimpleNamespace
        from tools import product_build, product_state, product_suites, thekernel
        with test_tmpdir() as temporary, ExitStack() as stack:
            directory = Path(temporary)
            kernel = directory / "linux"
            kernel.write_bytes(b"kernel")
            args = thekernel.build_parser().parse_args([
                "test", "--suite", "abi", "--accel", "kvm", "--rseq-slice-extension",
            ])
            stack.enter_context(patch.dict("os.environ", {}, clear=True))
            stack.enter_context(patch.object(product_state, "state_root", return_value=directory))
            stack.enter_context(patch.object(product_state, "state_lock", return_value=nullcontext()))
            stack.enter_context(patch.object(product_state, "validate_artifact_config"))
            stack.enter_context(patch.object(product_build, "build_rootfs"))
            stack.enter_context(patch.object(product_build, "build_kernel"))
            esp = stack.enter_context(patch.object(product_build, "run_checked"))
            oracle = stack.enter_context(patch.object(product_suites.subprocess, "run", return_value=SimpleNamespace(
                returncode=0, stdout=str(kernel),
            )))
            stack.enter_context(patch.object(product_suites, "run_abi_differential", return_value=directory))
            with redirect_stdout(StringIO()):
                self.assertEqual(product_suites.abi_test_cmd(args), 0)
            self.assertEqual(oracle.call_args.args[0][2:], ["--rseq-slice-extension", "--jobs", "2"])
            self.assertIn(str(directory / "out/linux-7.2.3/abi-rseq-slice.esp"), esp.call_args.args[0])

    def test_enabled_rseq_oracle_uses_its_own_cache_and_rejects_conflicting_profiles(self):
        from tools.product_state import REPO_ROOT
        script = REPO_ROOT / "tools/build/build-linux-oracle.sh"
        with test_tmpdir() as temporary:
            state = Path(temporary)
            env = {"THEKERNEL_STATE_DIR": str(state)}
            command = ["bash", str(script), "--rseq-slice-extension"]
            # Stop before extraction or networking while exercising the
            # checked-in fragments and actual shell cache selection.
            missing = subprocess.run([*command, "--tarball", str(state / "missing.tar.xz")],
                                     env=env, capture_output=True, text=True)
            self.assertEqual(missing.returncode, 1, missing.stderr)
            self.assertIn("Linux tarball does not exist", missing.stderr)
            self.assertTrue((state / "linux-7.2.3-rseq-slice-oracle").is_dir())
            self.assertFalse((state / "linux-7.2.3-oracle").exists())
            for conflict in (["--apps"], ["--config", "custom.config"]):
                with self.subTest(conflict=conflict):
                    result = subprocess.run([*command, *conflict], env=env, capture_output=True, text=True)
                    self.assertEqual(result.returncode, 2, result.stderr)
                    self.assertIn("mutually exclusive", result.stderr)

    def test_abi_requires_static_gate_and_propagates_guest_failure(self):
        from tools import product_build, product_suites, thekernel
        from tools.product_state import ProductError
        args = thekernel.build_parser().parse_args(["test", "--suite", "abi"])
        with patch.object(product_build, "run_checked") as gate, \
                patch.object(product_suites, "abi_test_cmd", return_value=7) as guest:
            gate.side_effect = ProductError("invalid contracts")
            with self.assertRaisesRegex(ProductError, "invalid contracts"):
                thekernel.test_cmd(args)
            guest.assert_not_called()
            gate.side_effect = None
            self.assertEqual(thekernel.test_cmd(args), 7)
            self.assertEqual(gate.call_args.args[0][1:], ["tools/ci/linux_abi_gate.py", "all", "--final"])
            guest.assert_called_once_with(args)
            self.assertEqual(args.accel, "kvm")
