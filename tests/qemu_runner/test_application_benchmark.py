from __future__ import annotations

from copy import deepcopy
import json
import os
import subprocess
from unittest.mock import patch
from pathlib import Path
import unittest

from tests.support import test_tmpdir
from tools.qemu_runner.kernel_benchmark import (
    APPLICATION_DRIVER, APPLICATION_SUITES, BenchmarkConfig, BenchmarkTarget,
    COMPLETE_MARKER, _benchmark_commands, _check_application_equivalence,
    _expected_scenarios, _metrics, _validate_application_image, parse_benchmark_log,
    run_benchmark_experiment,
)
from tools.qemu_runner.runner import RunnerError
from tools.qemu_runner.model import RunResult


def application_rows(iterations=32, workers=4):
    common = {"suite": "apps", "iterations": iterations, "elapsed_ns": 1_000_000_000}
    def row(workload, unit, operations, region, work, validation, **extra):
        return dict(common, workload=workload, work_unit=unit, operations=operations,
                    measurement={"scope": "application_work", "clock": "monotonic",
                                 "setup_included": False, "teardown_included": False,
                                 "region": region}, work=work, validation=validation, **extra)
    units = 32 + iterations // 32
    count = units * 64
    checksum = count * (count + 1) * (2 * count + 1) // 6 + 7 * count * (count + 1) // 2
    return [
        row("sqlite_speedtest1", "speedtest_run", 1, "speedtest1_main_with_verify",
            {"size": iterations // 32, "testset": "main", "journal": "delete", "page_size": 4096},
            {"integrity": "ok", "verification_bytes": 123, "verification_digest": "a" * 48}),
        row("postgresql_pgbench", "transaction", iterations * 2, "pgbench_transactions_with_connect",
            {"clients": 2, "jobs": 2, "transactions_per_client": iterations, "seed": 42,
             "scale": 1, "fsync": True, "synchronous_commit": True},
            {"transactions": iterations * 2, "failed": 0, "accounts": 100000, "balanced": True},
            pgbench_tps_excluding_connect=100.5),
        row("nginx_http", "request", iterations, "persistent_http_requests_with_validation",
            {"clients": 2, "body_bytes": 4096, "keepalive": True},
            {"responses": iterations, "status": 200, "body_matches": iterations, "bytes": iterations * 4096},
            request_samples=iterations, request_p50_ns=100, request_p95_ns=200, request_p99_ns=300),
        row("c_multifile_build", "translation_unit", units + 1, "make_compile_and_link",
            {"translation_units": units + 1, "functions_per_unit": 64, "jobs": workers,
             "optimization": "-O2", "seed": 7},
            {"object_files": units + 1, "program_result": checksum, "executable": True}),
    ]


class ApplicationBenchmarkTests(unittest.TestCase):
    def parse(self, rows, suite="apps"):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "log"
            log.write_text("\n".join(json.dumps(row, separators=(",", ":")) for row in rows)
                           + "\n" + COMPLETE_MARKER + "\n")
            return parse_benchmark_log(log, suite, 32, workers=4)

    def test_four_real_workloads_are_opt_in_not_part_of_legacy_all(self):
        expected = {("apps", row["workload"]) for row in application_rows()}
        self.assertEqual(_expected_scenarios("apps"), expected)
        self.assertFalse(expected & _expected_scenarios("all"))
        self.assertEqual(_expected_scenarios("app-sqlite"), {("apps", "sqlite_speedtest1")})
        self.assertEqual(set(self.parse(application_rows())), expected)
        self.assertEqual(len(self.parse(application_rows()[:1], "app-sqlite")), 1)

    def test_applications_require_exact_work_and_successful_validation(self):
        mutations = [
            (0, ("validation", "integrity"), "corrupt"),
            (0, ("validation", "verification_digest"), ""),
            (0, ("validation", "verification_bytes"), 0),
            (0, ("work", "size"), 2),
            (1, ("validation", "failed"), 1),
            (1, ("validation", "balanced"), False),
            (1, ("validation", "transactions"), 63),
            (1, ("work", "fsync"), False),
            (2, ("validation", "status"), 404),
            (2, ("validation", "body_matches"), 31),
            (2, ("request_p99_ns",), 99),
            (3, ("validation", "object_files"), 1),
            (3, ("validation", "program_result"), 0),
            (3, ("work", "jobs"), 1),
            (0, ("measurement", "setup_included"), True),
            (1, ("measurement", "region"), "initdb_and_startup"),
            (0, ("elapsed_ns",), 10.0),
            (0, ("host_smoke",), True),
        ]
        for index, path, value in mutations:
            with self.subTest(index=index, path=path, value=value):
                rows = deepcopy(application_rows())
                target = rows[index]
                for key in path[:-1]: target = target[key]
                target[path[-1]] = value
                with self.assertRaises(RunnerError): self.parse(rows)
        with self.assertRaises(RunnerError): self.parse(application_rows()[:-1])
        with self.assertRaises(RunnerError): self.parse(application_rows() + application_rows()[:1])

    def test_application_metrics_do_not_invent_whole_guest_cpu_accounting(self):
        rows = self.parse(application_rows())
        pg = _metrics(rows[("apps", "postgresql_pgbench")])
        self.assertEqual(pg["transactions_per_second"], (64.0, False))
        self.assertEqual(pg["pgbench_tps_excluding_connect"], (100.5, False))
        nginx = _metrics(rows[("apps", "nginx_http")])
        self.assertEqual(nginx["requests_per_second"], (32.0, False))
        self.assertEqual(nginx["request_p99_ns"], (300.0, True))
        self.assertFalse(any("cpu" in key for row in rows.values() for key in _metrics(row)))

    def test_application_commands_are_explicit_and_keep_uart_boundaries(self):
        for suite in APPLICATION_SUITES:
            config = BenchmarkConfig((), Path("rootfs"), Path("work"), suite, iterations=4096, cpus=4)
            commands = _benchmark_commands(config)
            self.assertIn(f"b={APPLICATION_DRIVER}", commands)
            self.assertIn(f'/usr/bin/python3 -IB "$b" {suite} 4096', commands)
            self.assertNotIn("workload.sh", commands)
            self.assertNotIn("tracefs", commands)
            self.assertTrue(all(len(line.encode()) + 1 < 128 for line in commands.splitlines()))

    def test_application_image_validation_is_read_only_and_rejects_stale_or_missing_driver(self):
        source = Path(__file__).resolve().parents[2] / "tests/guest/apps/benchmark.py"
        for content, errors, accepted in [
            (source.read_bytes(), b"debugfs 1.47.3\n", True),
            (b"old driver", b"debugfs 1.47.3\n", False),
            (b"", b"debugfs 1.47.3\nFile not found\n", False),
        ]:
            result = subprocess.CompletedProcess([], 0, content, errors)
            with patch("tools.qemu_runner.kernel_benchmark.subprocess.run", return_value=result) as run:
                if accepted:
                    _validate_application_image(Path("image"))
                else:
                    with self.assertRaises(RunnerError): _validate_application_image(Path("image"))
                self.assertNotIn("-w", run.call_args.args[0])
                self.assertEqual(run.call_args.args[0][2], f"cat {APPLICATION_DRIVER}")

    def test_pairing_rejects_different_sqlite_results_not_just_equal_exit_status(self):
        reference = self.parse(application_rows())
        changed = deepcopy(reference)
        changed[("apps", "sqlite_speedtest1")]["validation"]["verification_digest"] = "b" * 48
        with self.assertRaisesRegex(RunnerError, "results differ"):
            _check_application_equivalence(reference, changed)

    def test_explicit_capable_rootfs_is_required_before_product_bootstrap(self):
        from tools import product_suites, product_state, thekernel
        args = thekernel.build_parser().parse_args(["bench", "--suite", "apps"])
        with patch.object(product_suites, "paired_guest") as paired:
            with self.assertRaisesRegex(product_state.ProductError, "apps-dev.*rootfs"):
                product_suites.kernel_benchmark_cmd(args)
            paired.assert_not_called()

    @patch("tools.qemu_runner.kernel_benchmark.os.sched_getaffinity", return_value={0})
    @patch("tools.qemu_runner.kernel_benchmark.os.sched_setaffinity")
    @patch("tools.qemu_runner.kernel_benchmark.validate_linux_esp_kernel")
    @patch("tools.qemu_runner.kernel_benchmark.validate_thekernel_esp_kernel")
    @patch("tools.qemu_runner.kernel_benchmark._validate_application_image")
    def test_application_matrix_reuses_rotated_private_trials_and_bootstrap(self, *_patches):
        with test_tmpdir() as temporary:
            root = Path(temporary)
            for name in ("disk", "baseline-kernel", "baseline-esp", "linux-kernel", "linux-esp"):
                (root / name).write_bytes(b"original")
            targets = tuple(BenchmarkTarget(name, root / f"{name}-kernel", root / f"{name}-esp")
                            for name in ("baseline", "linux"))
            config = BenchmarkConfig(targets, root / "disk", root / "runs", "apps",
                                     iterations=32, trials=10, cpus=1, host_cpus=(0,))
            runs = []
            def guest(run_config, **kwargs):
                runs.append(run_config)
                self.assertEqual(run_config.rootfs.read_bytes(), b"original")
                run_config.rootfs.write_bytes(b"changed only this private trial")
                self.assertIn("benchmark.py", run_config.input_path.read_text())
                rows = application_rows(workers=1)
                run_config.log_path.write_text("Linux version 7.2.3 (test)\n" +
                    "\n".join(json.dumps(row, separators=(",", ":")) for row in rows) + "\n" + COMPLETE_MARKER + "\n")
                return RunResult(0, run_config.log_path, vcpu_affinity=((0, 12345, 0),))
            with patch("tools.qemu_runner.kernel_benchmark.run", side_effect=guest):
                report = run_benchmark_experiment(config)
            self.assertEqual(len(runs), 22)
            self.assertEqual(report["discarded_warmup_rounds"], 1)
            self.assertEqual(report["order"][:2], [["baseline", "linux"], ["linux", "baseline"]])
            self.assertEqual(report["acceptance"], "measured")
            self.assertEqual(set(report["application_workloads"]), {row["workload"] for row in application_rows()})
            self.assertTrue(all("ci95_improvement_percent" in item for item in report["comparisons"]))
            self.assertEqual((root / "disk").read_bytes(), b"original")
            self.assertTrue(all(not item.rootfs.exists() for item in runs))
