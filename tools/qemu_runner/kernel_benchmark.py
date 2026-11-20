"""Equivalent KVM workload trials using the existing product QEMU runner.

Builds and artifact configuration validation belong to tools/thekernel.py.
This module runs already prepared drive-rootfs ESPs, validates observations,
and compares paired trials. It never selects a default kernel policy.
"""
from __future__ import annotations

from contextlib import contextmanager
from dataclasses import dataclass, replace
import itertools
import json
import math
import os
from pathlib import Path
import random
import re
import shutil
import subprocess
import sys
import tempfile
from typing import Literal

from .boot_artifacts import validate_linux_esp_kernel, validate_thekernel_esp_kernel, validate_linux_boot
from .model import Interaction, RunLimits, QmpControls
from .runner import RunConfig, RunnerError, run

COMPLETE_MARKER = "THEKERNEL_BENCH_EXIT_ZERO"
SHELL_MARKER = "THEKERNEL_SHELL_READY"
PRESSURES = ("none", "cpu", "io", "mixed")
IO_TARGET = ("io", "random", 4096, 32, "fixed", "buffered", "read", "none")
IO_FIELDS = ("workload", "block_bytes", "queue_depth", "resources", "cache", "operation", "durability")


@dataclass(frozen=True)
class NativeWorkload:
    unit: str
    # Application bytes transferred or touched, not kernel-internal copies/I/O.
    bytes_per_operation: int = 0
    throughput: bool = False


NATIVE_WORKLOADS = {
    ("syscall", "getpid_raw"): NativeWorkload("call"),
    ("process", "fork_wait"): NativeWorkload("child"),
    ("process", "fork_exec_wait"): NativeWorkload("child"),
    ("process", "posix_spawn_wait"): NativeWorkload("child"),
    ("ipc", "pipe_round_trip"): NativeWorkload("round_trip", 16),
    ("ipc", "futex_shared_round_trip"): NativeWorkload("round_trip", 8),
    ("memory", "anon_mmap_munmap_4k"): NativeWorkload("mapping"),
    ("memory", "anon_first_touch_4k"): NativeWorkload("page", 16),
    ("memory", "file_first_touch_4k_hot"): NativeWorkload("page", 8),
    ("fs", "pread_4k_hot"): NativeWorkload("block", 4096, throughput=True),
    ("fs", "pwrite_4k_buffered"): NativeWorkload("block", 4096, throughput=True),
    ("fs", "stat_path_hot"): NativeWorkload("lookup"),
    ("fs", "open_close_path_hot"): NativeWorkload("open_close"),
    ("fs", "pread_128k_sequential_hot"): NativeWorkload("block", 131072, throughput=True),
    ("fs", "pwrite_128k_sequential_buffered"): NativeWorkload("block", 131072, throughput=True),
    ("net", "tcp_round_trip"): NativeWorkload("round_trip", 128),
    ("net", "tcp_throughput"): NativeWorkload("chunk", 16384, throughput=True),
    ("net", "udp_round_trip"): NativeWorkload("round_trip", 128),
    ("net", "unix_stream_round_trip"): NativeWorkload("round_trip", 128),
}
NATIVE_SUITES = tuple(dict.fromkeys(suite for suite, _ in NATIVE_WORKLOADS))
NETWORK_SUITES = {
    "net-tcp": ("tcp_round_trip", "tcp_throughput"),
    "net-tcp-rtt": ("tcp_round_trip",),
    "net-tcp-stream": ("tcp_throughput",),
    "net-udp": ("udp_round_trip",),
    "net-unix": ("unix_stream_round_trip",),
}
APPLICATION_SUITES = {
    "apps": ("sqlite_speedtest1", "postgresql_pgbench", "nginx_http", "c_multifile_build"),
    "app-sqlite": ("sqlite_speedtest1",),
    "app-postgresql": ("postgresql_pgbench",),
    "app-nginx": ("nginx_http",),
    "app-c-build": ("c_multifile_build",),
}
APPLICATION_DRIVER = "/opt/thekernel-tests/apps/benchmark.py"
BENCHMARK_SUITES = ("scheduler", "scheduler-mixed", "io", *NATIVE_SUITES, *NETWORK_SUITES, "native", "all", *APPLICATION_SUITES)


@dataclass(frozen=True)
class BenchmarkTarget:
    name: Literal["baseline", "linux", "candidate"]
    kernel: Path
    esp: Path


@dataclass(frozen=True)
class BenchmarkConfig:
    targets: tuple[BenchmarkTarget, ...]
    rootfs: Path
    workdir: Path
    suite: str
    iterations: int = 1000
    trials: int = 10
    cpus: int = 4
    memory: str = "4G"
    host_cpus: tuple[int, ...] = ()
    timeout: float = 1800.0
    qemu_binary: str | None = None
    io_target: bool = False
    io_trace: bool = False


def _scenario(row: dict) -> tuple:
    if row.get("suite") == "scheduler":
        return ("scheduler", row.get("pressure"))
    if row.get("suite") == "io":
        return ("io", *(row.get(field) for field in IO_FIELDS))
    return (row.get("suite"), row.get("workload"))


def _expected_scenarios(suite: str, io_target: bool = False) -> set[tuple]:
    if io_target:
        if suite != "io":
            raise RunnerError("I/O target requires suite io")
        return {IO_TARGET}
    if suite == "scheduler-mixed":
        return {("scheduler", "mixed")}
    if suite in APPLICATION_SUITES:
        return {("apps", workload) for workload in APPLICATION_SUITES[suite]}
    if suite in NETWORK_SUITES:
        return {("net", workload) for workload in NETWORK_SUITES[suite]}
    keys = {key for key in NATIVE_WORKLOADS if suite in (key[0], "native", "all")}
    if suite in {"scheduler", "all"}:
        keys.update(("scheduler", pressure) for pressure in PRESSURES)
    if suite in {"io", "all"}:
        for (workload, size), depth, resources, cache, (operation, durability) in itertools.product(
            (("random", 4096), ("sequential", 131072)), (1, 8, 32),
            ("ordinary", "fixed"), ("buffered", "direct"),
            (("read", "none"), ("write", "none"), ("write", "fsync_per_batch")),
        ):
            keys.add(("io", workload, size, depth, resources, cache, operation, durability))
    return keys


def _number(row: dict, name: str, *, positive: bool = True) -> float:
    value = row.get(name)
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise RunnerError(f"benchmark field {name} is not a finite number")
    if (positive and value <= 0) or (not positive and value < 0):
        raise RunnerError(f"benchmark field {name} is outside its valid range")
    return float(value)


def _validate_native_row(row: dict, iterations: int) -> None:
    workload = row.get("workload")
    scenario = NATIVE_WORKLOADS.get((row["suite"], workload)) if isinstance(workload, str) else None
    if scenario is None or "host_smoke" in row:
        raise RunnerError("unknown benchmark workload or host smoke observation")
    expected = {"work_unit": scenario.unit, "iterations": iterations, "operations": iterations,
                "bytes": iterations * scenario.bytes_per_operation,
                "digest": iterations * (iterations + 1) // 2}
    for field, value in expected.items():
        if type(row.get(field)) is not type(value) or row[field] != value:
            raise RunnerError(f"native benchmark {field} differs for {workload}")
    if type(row.get("elapsed_ns")) is not int:
        raise RunnerError("native benchmark elapsed_ns must be an integer")
    rtt_fields = ("rtt_p50_ns", "rtt_p95_ns", "rtt_p99_ns")
    if scenario.unit == "round_trip":
        if type(row.get("rtt_samples")) is not int or row["rtt_samples"] != iterations:
            raise RunnerError("native benchmark round-trip sample count differs")
        quantiles = [row.get(field) for field in rtt_fields]
        if (any(type(value) is not int or not 0 < value <= row["elapsed_ns"] for value in quantiles)
            or quantiles != sorted(quantiles)):
            raise RunnerError("invalid native benchmark round-trip quantiles")
    elif any(field in row for field in (*rtt_fields, "rtt_samples")):
        raise RunnerError("unexpected native benchmark round-trip samples")


def _validate_application_row(row: dict, iterations: int, workers: int | None) -> None:
    """Admit real, verified application work, never setup-only timing rows."""
    name = row.get("workload")
    units = 32 + iterations // 32
    functions = units * 64
    checksum = functions * (functions + 1) * (2 * functions + 1) // 6 + 7 * functions * (functions + 1) // 2
    supplied_work = row.get("work")
    if not isinstance(supplied_work, dict):
        raise RunnerError("invalid application work parameters")
    jobs = supplied_work.get("jobs") if workers is None else workers
    contracts = {
        "sqlite_speedtest1": ("speedtest_run", 1, "speedtest1_main_with_verify",
            {"size": iterations // 32, "testset": "main", "journal": "delete", "page_size": 4096},
            None),
        "postgresql_pgbench": ("transaction", iterations * 2, "pgbench_transactions_with_connect",
            {"clients": 2, "jobs": 2, "transactions_per_client": iterations, "seed": 42,
             "scale": 1, "fsync": True, "synchronous_commit": True},
            {"transactions": iterations * 2, "failed": 0, "accounts": 100000, "balanced": True}),
        "nginx_http": ("request", iterations, "persistent_http_requests_with_validation",
            {"clients": 2, "body_bytes": 4096, "keepalive": True},
            {"responses": iterations, "status": 200, "body_matches": iterations, "bytes": iterations * 4096}),
        "c_multifile_build": ("translation_unit", units + 1, "make_compile_and_link",
            {"translation_units": units + 1, "functions_per_unit": 64, "jobs": jobs,
             "optimization": "-O2", "seed": 7},
            {"object_files": units + 1, "program_result": checksum, "executable": True}),
    }
    if (not isinstance(name, str) or name not in contracts or "host_smoke" in row
        or not 32 <= iterations <= 4096 or type(row.get("elapsed_ns")) is not int
        or type(row.get("iterations")) is not int or not isinstance(row.get("work"), dict)):
        raise RunnerError("invalid application benchmark workload or timing")
    unit, operations, region, work, validation = contracts[name]
    expected = {
        "work_unit": unit, "operations": operations, "work": work,
        "measurement": {"scope": "application_work", "clock": "monotonic",
                        "setup_included": False, "teardown_included": False, "region": region},
    }
    if validation is not None:
        expected["validation"] = validation
    for field, value in expected.items():
        if json.dumps(row.get(field), sort_keys=True) != json.dumps(value, sort_keys=True):
            raise RunnerError(f"application benchmark {field} differs for {name}")
    if name == "sqlite_speedtest1":
        checked = row.get("validation")
        if (not isinstance(checked, dict) or set(checked) != {"integrity", "verification_bytes", "verification_digest"}
            or checked.get("integrity") != "ok" or type(checked.get("verification_bytes")) is not int
            or checked["verification_bytes"] <= 0 or not isinstance(checked.get("verification_digest"), str)
            or re.fullmatch(r"[0-9a-f]{48}", checked["verification_digest"]) is None):
            raise RunnerError("SQLite upstream verification or integrity missing")
    elif name == "postgresql_pgbench":
        _number(row, "pgbench_tps_excluding_connect")
    elif name == "nginx_http":
        quantiles = [row.get(f"request_p{q}_ns") for q in (50, 95, 99)]
        if (type(row.get("request_samples")) is not int or row["request_samples"] != operations
            or any(type(value) is not int or not 0 < value <= row["elapsed_ns"] for value in quantiles)
            or quantiles != sorted(quantiles)):
            raise RunnerError("invalid HTTP request latency samples")
    elif type(jobs) is not int or jobs not in (1, 4):
        raise RunnerError("application build parallelism differs")


def _check_application_equivalence(reference: dict[tuple, dict], rows: dict[tuple, dict]) -> None:
    for scenario, row in rows.items():
        if scenario[0] != "apps":
            continue
        original = reference.get(scenario)
        if original is None or any(row[field] != original[field] for field in ("work", "validation")):
            raise RunnerError(f"application work/results differ across paired trials: {scenario}")


def _validate_application_image(image: Path) -> None:
    """Read-only preflight; never patch a running or supplied rootfs in place."""
    source = Path(__file__).resolve().parents[2] / "tests/guest/apps/benchmark.py"
    try:
        result = subprocess.run(["debugfs", "-R", f"cat {APPLICATION_DRIVER}", str(image)],
                                capture_output=True, check=False, timeout=30,
                                env={**os.environ, "LC_ALL": "C"})
    except (OSError, subprocess.TimeoutExpired) as error:
        raise RunnerError(f"cannot inspect application benchmark image: {error}") from error
    errors = [line for line in result.stderr.decode(errors="replace").splitlines()
              if not line.startswith("debugfs ")]
    if result.returncode or errors or result.stdout != source.read_bytes():
        raise RunnerError("application benchmark needs an explicitly prepared apps-dev image with the current driver")


def _native_progress(text: str) -> str:
    stages = re.findall(r"^THEKERNEL_BENCH_NATIVE_(SETUP|BEGIN) ([a-z]+) ([a-z0-9_]+)$",
                        text, re.MULTILINE)
    if not stages:
        apps = re.findall(r"^THEKERNEL_BENCH_APP_BEGIN ([a-z0-9_]+)$", text, re.MULTILINE)
        return f" last_application={apps[-1]}" if apps else ""
    stage, suite, workload = stages[-1]
    return f" last_native={suite}/{workload} ({stage.lower()})"


def parse_benchmark_log(path: Path, suite: str, iterations: int, *, linux: bool = False,
                        workers: int | None = None, io_target: bool = False) -> dict[tuple, dict]:
    """Reject partial/duplicate matrices, silent failures and mismatched work."""
    text = path.read_text(encoding="utf-8", errors="replace")
    lines = text.splitlines()
    if lines.count(COMPLETE_MARKER) != 1:
        raise RunnerError(f"benchmark completion marker missing or duplicated: {path}{_native_progress(text)}")
    complete_index = lines.index(COMPLETE_MARKER)
    if any(line.lstrip().startswith('{"suite":') for line in lines[complete_index + 1:]):
        raise RunnerError(f"benchmark records follow completion: {path}")
    if re.search(r"^THEKERNEL_\S*(?:FAIL|SKIP)(?:\s|$)|^.*(?:Kernel panic|scheduler timeout)", text, re.MULTILINE):
        raise RunnerError(f"benchmark reported failure: {path}")
    if linux:
        validate_linux_boot(text, path)
    rows: dict[tuple, dict] = {}
    for line in text.splitlines():
        line = line.strip()
        if not line.startswith('{"suite":'):
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError as error:
            raise RunnerError(f"invalid benchmark JSON in {path}: {error}") from error
        if row.get("iterations") != iterations:
            raise RunnerError(f"benchmark iteration count differs in {path}")
        _number(row, "elapsed_ns")
        if row.get("suite") == "apps":
            _validate_application_row(row, iterations, workers)
            key = _scenario(row)
            if key in rows:
                raise RunnerError(f"duplicate benchmark scenario {key}")
            rows[key] = row
            continue
        measurement = row.get("measurement")
        if not isinstance(measurement, dict) or measurement.get("scope") != "foreground_caller":
            raise RunnerError("benchmark measurement scope differs")
        for field in ("cpu_user_ns", "cpu_system_ns", "voluntary_switches", "involuntary_switches", "cpu_migrations", "maxrss_kib"):
            value = measurement.get(field)
            if isinstance(value, bool) or not isinstance(value, int) or value < 0:
                raise RunnerError(f"invalid benchmark measurement {field}")
        if row.get("suite") == "scheduler":
            if row.get("workload") != "pipe_handoff":
                raise RunnerError("unexpected scheduler workload")
            wake = row.get("wake_trace")
            if not isinstance(wake, dict) or wake.get("scope") != "handoff_child" or wake.get("clock") != "monotonic":
                raise RunnerError("wake trace scope or clock differs")
            samples = wake.get("samples")
            if isinstance(samples, bool) or not isinstance(samples, int) or samples <= 0:
                raise RunnerError("wake trace contains no valid samples")
            wake_quantiles = [_number(wake, f"wake_to_run_p{q}_ns", positive=False) for q in (50, 95, 99)]
            if wake_quantiles != sorted(wake_quantiles):
                raise RunnerError("wake trace quantiles are not monotonic")
            quantiles = [_number(row, f"handoff_p{q}_ns") for q in (50, 95, 99)]
            if quantiles != sorted(quantiles):
                raise RunnerError("scheduler quantiles are not monotonic")
            pressure = row.get("pressure")
            if pressure not in PRESSURES or not isinstance(row.get("workers"), list):
                raise RunnerError("scheduler pressure or worker records are invalid")
            worker_count = row.get("workers_per_kind")
            if isinstance(worker_count, bool) or not isinstance(worker_count, int) or not 1 <= worker_count <= 64:
                raise RunnerError("invalid scheduler pressure worker count")
            if workers is not None and worker_count != workers:
                raise RunnerError("scheduler pressure worker count differs")
            if row.get("zero_progress_workers") != 0:
                raise RunnerError("scheduler pressure worker made no progress")
            expected_cpu = row.get("workers_per_kind") if pressure in {"cpu", "mixed"} else 0
            expected_io = row.get("workers_per_kind") if pressure in {"io", "mixed"} else 0
            if (row.get("background_cpu_workers"), row.get("background_io_workers")) != (expected_cpu, expected_io):
                raise RunnerError("scheduler pressure topology differs")
            kinds = [worker.get("kind") for worker in row["workers"]]
            if (kinds.count("lcg_65536"), kinds.count("write_fsync_read_4k")) != (expected_cpu, expected_io):
                raise RunnerError("scheduler worker records do not match its pressure topology")
            if len(kinds) != expected_cpu + expected_io:
                raise RunnerError("unexpected scheduler worker kind")
            for worker in row["workers"]:
                _number(worker, "units")
                _number(worker, "units_per_second")
                gap = _number(worker, "max_progress_gap_ns")
                if gap > _number(row, "pressure_elapsed_ns"):
                    raise RunnerError("worker progress gap exceeds measurement window")
        elif row.get("suite") == "io":
            if row.get("bytes") != iterations * row.get("block_bytes", 0):
                raise RunnerError("I/O byte count differs")
            if row.get("includes_buffer_work") is not True:
                raise RunnerError("I/O timing semantics differ")
        elif row.get("suite") in NATIVE_SUITES:
            _validate_native_row(row, iterations)
        else:
            raise RunnerError("unexpected benchmark suite")
        key = _scenario(row)
        if key in rows:
            raise RunnerError(f"duplicate benchmark scenario {key}")
        rows[key] = row
    if rows.keys() != _expected_scenarios(suite, io_target):
        raise RunnerError(f"benchmark matrix incomplete or unexpected: {path}")
    return rows


def parse_io_trace(path: Path, iterations: int) -> dict:
    """Validate the bounded canonical synchronous-read lifecycle, preserving identities.

    Adjacent transition intervals include instrumentation overhead. In particular,
    issue-to-completion combines provider, filesystem, copying and any blocking.
    """
    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    begin, end = "THEKERNEL_IO_TRACE_BEGIN", "THEKERNEL_IO_TRACE_END"
    if iterations != 64 or lines.count(COMPLETE_MARKER) != 1:
        raise RunnerError("I/O trace requires 64 operations and workload completion")
    if lines.count(begin) != 1 or lines.count(end) != 1:
        raise RunnerError("I/O trace markers missing or duplicated")
    first, last = lines.index(begin), lines.index(end)
    if first >= last or last >= lines.index(COMPLETE_MARKER):
        raise RunnerError("I/O trace marker order differs")
    capture = lines[first + 1:last]
    if not capture or not re.fullmatch(
        r"# io_uring lifecycle snapshot; capacity=1024 policy=stop-on-full dropped=0 dropped_total=\d+",
        capture[0],
    ):
        raise RunnerError("I/O trace header invalid or capture dropped events")
    stages = ("reserved", "submitted", "issued", "executor_started",
              "permission_started", "permission_returned", "read_started", "read_returned",
              "notification_returned", "executor_returned", "completion_accepted",
              "publication_started", "published")
    requests = {}
    previous = -1
    reclaimed = 0
    reclaimed_rings = set()
    for line in capture[1:]:
        pairs = re.findall(r"(\w+)=([^ =]+)", line)
        fields = dict(pairs)
        if len(fields) != len(pairs) or " ".join(f"{key}={value}" for key, value in pairs) != line:
            raise RunnerError(f"invalid I/O trace fields: {line}")
        try:
            sequence, nanos, ring = (int(fields[name]) for name in ("seq", "ns", "ring"))
            event = fields["event"]
            if sequence < 0 or (previous >= 0 and sequence != previous + 1) or nanos < 0 or ring <= 0:
                raise ValueError("sequence")
            previous = sequence
            if event == "head_reclaimed":
                if "slot" in fields or "generation" in fields or int(fields["count"]) <= 0:
                    raise ValueError("head reclamation")
                # The first measured enter can reclaim the final warmup batch.
                # Its ring identity is validated after measured reservations arrive.
                reclaimed_rings.add(ring)
                reclaimed += int(fields["count"])
                continue
            key = (ring, int(fields["slot"]), int(fields["generation"]))
            if key[1] < 0 or key[2] <= 0:
                raise ValueError("request identity")
            if key not in requests:
                if event != "reserved" or fields.get("operation") != "Read":
                    raise ValueError("reservation")
                user_data = int(fields["user_data"])
                if not 0 <= user_data < 32:
                    raise ValueError("submission identity")
                requests[key] = {"ring": key[0], "slot": key[1], "generation": key[2],
                                 "user_data": user_data, "timestamps_ns": {}}
            times = requests[key]["timestamps_ns"]
            if len(times) >= len(stages) or event != stages[len(times)]:
                raise ValueError("lifecycle order")
            if times and nanos < next(reversed(times.values())):
                raise ValueError("timestamp order")
            if event in {"completion_accepted", "published"}:
                if fields.get("result") != "4096" or fields.get("flags") != "0":
                    raise ValueError("completion result")
            if event == "completion_accepted" and fields.get("cause") != "Completed":
                raise ValueError("completion cause")
            if event in {"publication_started", "published"} and fields.get("terminal") != "true":
                raise ValueError("terminal publication")
            times[event] = nanos
        except (KeyError, ValueError) as error:
            raise RunnerError(f"invalid I/O trace event: {line}") from error
    if len(requests) != iterations or any(len(row["timestamps_ns"]) != len(stages) for row in requests.values()):
        raise RunnerError("I/O trace request lifecycles incomplete")
    request_rings = {key[0] for key in requests}
    if len(request_rings) != 1 or not reclaimed_rings <= request_rings:
        raise RunnerError("I/O trace contains unrelated rings")
    if any(sum(row["user_data"] == identity for row in requests.values()) != 2 for identity in range(32)):
        raise RunnerError("I/O trace submission identities differ from two QD32 batches")
    intervals = {}
    for start, stop in zip(stages, stages[1:]):
        values = [row["timestamps_ns"][stop] - row["timestamps_ns"][start] for row in requests.values()]
        intervals[f"{start}_to_{stop}"] = {"sum_ns": sum(values), "mean_ns": sum(values) / len(values)}
    return {"scope": "measured_canonical_target", "clock": "monotonic", "dropped": 0,
            "requests": list(requests.values()), "intervals": intervals, "head_reclaimed_count": reclaimed,
            "limitations": "Diagnostic instrumentation overhead is included; permission stages include file-status validation and fanotify; read stages include provider, filesystem, bounce allocation, copying and blocking; read-return-to-notification-return includes post-read fsnotify; all intervals include instrumentation overhead; head reclamation is aggregate."}


def _metrics(row: dict) -> dict[str, tuple[float, bool]]:
    """Metric value and whether smaller is better; compare identical scenarios."""
    if row["suite"] == "apps":
        metrics = {"elapsed_ns": (float(row["elapsed_ns"]), True)}
        if row["workload"] == "postgresql_pgbench":
            metrics["transactions_per_second"] = (row["operations"] * 1e9 / row["elapsed_ns"], False)
            metrics["pgbench_tps_excluding_connect"] = (float(row["pgbench_tps_excluding_connect"]), False)
        elif row["workload"] == "nginx_http":
            metrics["requests_per_second"] = (row["operations"] * 1e9 / row["elapsed_ns"], False)
            metrics.update({f"request_p{q}_ns": (float(row[f"request_p{q}_ns"]), True) for q in (50, 95, 99)})
        return metrics
    measurement = row["measurement"]
    metrics = {f"foreground_{field}": (float(measurement[field]), True) for field in
               ("cpu_user_ns", "cpu_system_ns", "voluntary_switches", "involuntary_switches", "cpu_migrations", "maxrss_kib")}
    if row["suite"] == "io":
        metrics["elapsed_ns_per_operation"] = (float(row["elapsed_ns"]) / row["iterations"], True)
        return metrics
    if row["suite"] in NATIVE_SUITES:
        scenario = NATIVE_WORKLOADS[_scenario(row)]
        metrics["elapsed_ns_per_operation"] = (float(row["elapsed_ns"]) / row["operations"], True)
        if scenario.unit == "round_trip":
            metrics.update({f"rtt_p{q}_ns": (float(row[f"rtt_p{q}_ns"]), True) for q in (50, 95, 99)})
        if scenario.throughput:
            metrics["payload_bytes_per_second"] = (row["bytes"] * 1e9 / row["elapsed_ns"], False)
        return metrics
    metrics.update({f"handoff_p{q}_ns": (float(row[f"handoff_p{q}_ns"]), True) for q in (50, 95, 99)})
    metrics.update({f"wake_to_run_p{q}_ns": (float(row["wake_trace"][f"wake_to_run_p{q}_ns"]), True) for q in (50, 95, 99)})
    for kind, label in (("lcg_65536", "cpu"), ("write_fsync_read_4k", "io")):
        rates = [float(worker["units_per_second"]) for worker in row["workers"] if worker["kind"] == kind]
        if rates:
            metrics[f"background_{label}_units_per_second"] = (sum(rates), False)
            metrics[f"slowest_{label}_worker_units_per_second"] = (min(rates), False)
            metrics[f"{label}_jain_fairness"] = (sum(rates) ** 2 / (len(rates) * sum(rate ** 2 for rate in rates)), False)
            metrics[f"{label}_max_progress_gap_ns"] = (max(float(worker["max_progress_gap_ns"]) for worker in row["workers"] if worker["kind"] == kind), True)
    return metrics


def paired_improvement(reference: list[float], target: list[float], *, smaller_better: bool) -> dict:
    """Geometric mean paired change with a 95% percentile bootstrap interval.

    Trials, not individual handoffs/I/Os, are the resampling unit. A fixed PRNG
    seed makes reformatting the same observations reproducible. This interval
    does not establish semantic correctness or authorize default selection.
    """
    if len(reference) < 10 or len(reference) != len(target):
        raise RunnerError("paired benchmark comparison needs at least ten matching trials")
    if any(not math.isfinite(value) or value <= 0 for value in reference + target):
        raise RunnerError("paired benchmark metrics must be finite and positive")
    logs = [math.log(t / r) for r, t in zip(reference, target)]
    rng = random.Random(0)
    estimates = sorted(math.exp(sum(rng.choices(logs, k=len(logs))) / len(logs)) for _ in range(5000))
    point = math.exp(sum(logs) / len(logs))
    low, high = estimates[124], estimates[4874]
    if smaller_better:
        improvement, ci = 100 * (1 - point), (100 * (1 - high), 100 * (1 - low))
    else:
        improvement, ci = 100 * (point - 1), (100 * (low - 1), 100 * (high - 1))
    return {
        "improvement_percent": improvement,
        "ci95_improvement_percent": list(ci),
        "meets_10_percent_threshold": ci[0] >= 10,
        "point_regression_exceeds_5_percent": improvement < -5,
    }


def _validate_config(config: BenchmarkConfig) -> tuple[int, ...]:
    names = [target.name for target in config.targets]
    if set(names) not in ({"baseline", "linux"}, {"baseline", "linux", "candidate"}) or len(names) != len(set(names)):
        raise RunnerError("benchmark targets must contain baseline and linux, with at most one candidate")
    if config.suite not in BENCHMARK_SUITES or not 32 <= config.iterations <= 1000000:
        raise RunnerError("invalid benchmark suite or iteration count")
    if config.suite in APPLICATION_SUITES and config.iterations > 4096:
        raise RunnerError("application benchmark requires 32..4096 iterations")
    if config.trials < 1 or config.cpus not in (1, 4) or not math.isfinite(config.timeout) or config.timeout <= 0:
        raise RunnerError("benchmark needs >=1 trial, 1/4 vCPUs and a positive timeout")
    if config.io_target and config.suite != "io":
        raise RunnerError("I/O target requires suite io")
    if config.io_trace and (not config.io_target or config.iterations != 64 or config.trials != 1):
        raise RunnerError("I/O trace requires target-only, 64 iterations and one diagnostic trial")
    available = os.sched_getaffinity(0)
    selected = config.host_cpus or tuple(sorted(available)[:config.cpus])
    if (any(type(cpu) is not int or cpu < 0 for cpu in selected)
        or len(selected) != len(set(selected)) or len(selected) < config.cpus or not set(selected) <= available):
        raise RunnerError("benchmark host CPU mask must provide unique available CPUs for every vCPU")
    for path in (config.rootfs, *(p for target in config.targets for p in (target.kernel, target.esp))):
        if not path.is_file() or not path.stat().st_size:
            raise RunnerError(f"benchmark input is missing or empty: {path}")
    if config.suite in APPLICATION_SUITES:
        _validate_application_image(config.rootfs)
    for target in config.targets:
        if target.name == "linux":
            validate_linux_esp_kernel(target.kernel, target.esp)
        else:
            validate_thekernel_esp_kernel(target.kernel, target.esp)
    workdir = config.workdir.expanduser().resolve()
    # Product callers also use validate_storage. Keep the internal API safe when
    # exercised directly by tests or another in-tree runner.
    matches = []
    for line in Path("/proc/self/mountinfo").read_text().splitlines():
        fields = line.split()
        mount = Path(fields[4].replace(r"\040", " "))
        if workdir == mount or mount in workdir.parents:
            matches.append((len(mount.parts), fields[fields.index("-") + 1]))
    if (matches and max(matches)[1] in {"tmpfs", "ramfs"}) or any(
        workdir == base or base in workdir.parents for base in (Path("/tmp"), Path("/dev/shm"))
    ):
        raise RunnerError("benchmark artifacts must be stored outside tmpfs")
    return tuple(selected)


@contextmanager
def _execution_environment(cpus: tuple[int, ...], temporary: Path):
    previous_affinity = os.sched_getaffinity(0)
    previous_tmp = os.environ.get("TMPDIR")
    os.sched_setaffinity(0, cpus)
    os.environ["TMPDIR"] = str(temporary)
    try:
        yield
    finally:
        if previous_tmp is None:
            os.environ.pop("TMPDIR", None)
        else:
            os.environ["TMPDIR"] = previous_tmp
        os.sched_setaffinity(0, previous_affinity)


def _benchmark_commands(config: BenchmarkConfig, *, linux: bool = False) -> str:
    # Each independent command waits for the shell-ready marker. Keep every
    # UART line below the guest's 128-byte input buffer, including its newline.
    lines = ["failed=0"]
    if linux:
        # Preserve the authentic boot banner, then quiet kernel diagnostics
        # before workload JSON shares the serial console.
        lines.append("/bin/busybox dmesg -n 4 || failed=1")
        if config.suite in ("net", "native", "all", *NETWORK_SUITES):
            lines.append("/bin/busybox ip link set lo up || failed=1")
    application = config.suite in APPLICATION_SUITES
    executable = APPLICATION_DRIVER if application else "/opt/thekernel-tests/bin/thekernel-kernel-bench"
    lines += [f"b={executable}", f"export KERNEL_BENCH_WORKERS={config.cpus}"]
    if config.io_target:
        lines.append("export KERNEL_BENCH_IO_TARGET=1")
    if config.io_trace and not linux:
        lines.append("export KERNEL_BENCH_IO_TRACE=1")
    if config.suite in {"scheduler", "scheduler-mixed", "all"}:
        lines += ["tp=/sys/kernel/tracing",
                  '[ -r "$tp/events/sched/sched_wakeup/id" ] || /bin/busybox mount -t tracefs tracefs "$tp" || failed=1']
    invocation = (f'/usr/bin/python3 -IB "$b" {config.suite} {config.iterations}' if application
                  else f'"$b" {config.suite} {config.iterations} /root/thekernel-bench.data')
    lines += [f'[ "$failed" != 0 ] || {invocation} || failed=1',
              f'[ "$failed" = 0 ] && echo {COMPLETE_MARKER}',
              "/bin/busybox poweroff -f", "exit"]
    if any(len(line.encode("utf-8")) + 1 >= 128 for line in lines):
        raise RunnerError("benchmark command exceeds guest UART line capacity")
    return "\n".join(lines) + "\n"


def run_benchmark_experiment(config: BenchmarkConfig) -> dict:
    """Run fresh guests sequentially; rotate order and discard a warmup round."""
    host_cpus = _validate_config(config)
    config.workdir.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="benchmark-", dir=config.workdir))
    base = directory / "rootfs-base.img"
    observations = {target.name: [] for target in config.targets}
    order = []
    pinning_runs = []
    io_traces = {}
    application_reference = None
    boot_files = []
    discarded = 1 if config.trials >= 10 else 0
    try:
        # Build outputs may be replaced by another build during a long trial
        # matrix. Validate and run private input copies for this experiment.
        targets = []
        for target in config.targets:
            copies = []
            for kind, source in (("kernel", target.kernel), ("esp", target.esp)):
                destination = directory / f"{target.name}-{kind}.input"
                boot_files.append(destination)
                shutil.copyfile(source, destination)
                copies.append(destination)
            copied = replace(target, kernel=copies[0], esp=copies[1])
            validator = validate_linux_esp_kernel if target.name == "linux" else validate_thekernel_esp_kernel
            validator(copied.kernel, copied.esp)
            targets.append(copied)
        config = replace(config, targets=tuple(targets))
        shutil.copyfile(config.rootfs, base)
        if config.suite in APPLICATION_SUITES:
            _validate_application_image(base)
        with _execution_environment(host_cpus, directory), open(os.devnull, "wb") as quiet:
            for trial in range(-discarded, config.trials):
                offset = max(trial, 0) % len(config.targets)
                targets = config.targets[offset:] + config.targets[:offset]
                if trial >= 0:
                    order.append([target.name for target in targets])
                for target in targets:
                    phase = "warmup" if trial < 0 else f"trial-{trial:02d}"
                    current = directory / f"{phase}-{target.name}"
                    current.mkdir()
                    rootfs = current / "rootfs.img"
                    command = current / "commands"
                    command.write_text(_benchmark_commands(config, linux=target.name == "linux"), encoding="utf-8")
                    print(f"benchmark {phase} {target.name}: {current / 'console.log'}", file=sys.stderr)
                    try:
                        shutil.copyfile(base, rootfs)
                        with rootfs.open("r+b") as image:
                            os.fsync(image.fileno())
                        result = run(RunConfig(
                            arch="x86_64", kernel=target.kernel, esp=target.esp,
                            rootfs=rootfs, rootfs_transport="drive", rootfs_mode="rw",
                            workdir=current, log_path=current / "console.log",
                            input_path=command, limits=RunLimits(total_timeout_secs=config.timeout),
                            interaction=Interaction(interactive=True, input_after_marker=SHELL_MARKER,
                                                   input_line_after_marker=SHELL_MARKER),
                            memory=config.memory, cpus=config.cpus, accel="kvm",
                            graphics_profile="headless", qemu_binary=config.qemu_binary,
                            qmp=QmpControls(socket=current / "qmp.sock", vcpu_host_cpus=host_cpus[:config.cpus]),
                        ), console_stream=quiet)
                        if not result.guest_clean_shutdown or result.error_message is not None or result.runner_termination_reason is not None:
                            progress = _native_progress(result.log_path.read_text(encoding="utf-8", errors="replace")) if result.log_path.is_file() else ""
                            raise RunnerError(f"benchmark guest failed: target={target.name} exit={result.returncode} log={result.log_path}{progress}")
                        mapping = result.vcpu_affinity
                        if (len(mapping) != config.cpus
                            or tuple((index, host) for index, _tid, host in mapping) != tuple(enumerate(host_cpus[:config.cpus]))
                            or len({tid for _index, tid, _host in mapping}) != config.cpus):
                            raise RunnerError("benchmark did not confirm the requested per-vCPU affinity")
                        pinning_runs.append({"phase": phase, "target": target.name, "mapping": mapping})
                        rows = parse_benchmark_log(result.log_path, config.suite, config.iterations,
                                                   linux=target.name == "linux", workers=config.cpus,
                                                   io_target=config.io_target)
                        if config.suite in APPLICATION_SUITES:
                            if application_reference is None:
                                application_reference = rows
                            else:
                                _check_application_equivalence(application_reference, rows)
                        if config.io_trace and target.name != "linux":
                            io_traces[target.name] = parse_io_trace(result.log_path, config.iterations)
                        if trial >= 0:
                            observations[target.name].append(rows)
                    finally:
                        rootfs.unlink(missing_ok=True)
    finally:
        base.unlink(missing_ok=True)
        for boot_file in boot_files:
            boot_file.unlink(missing_ok=True)
    comparisons = []
    for target in config.targets:
        if target.name == "baseline":
            continue
        for scenario in sorted(observations["baseline"][0]):
            reference_rows = [trial[scenario] for trial in observations["baseline"]]
            target_rows = [trial[scenario] for trial in observations[target.name]]
            for metric, (_value, smaller) in _metrics(reference_rows[0]).items():
                reference_values = [_metrics(row)[metric][0] for row in reference_rows]
                target_values = [_metrics(row)[metric][0] for row in target_rows]
                comparisons.append({
                    "reference": "baseline", "target": target.name, "scenario": list(scenario),
                    "metric": metric, "smaller_is_better": smaller,
                    "predeclared_primary_target": (
                        config.cpus == 4 and scenario == ("scheduler", "mixed") and metric == "wake_to_run_p99_ns"
                    ) or (
                        scenario == ("io", "random", 4096, 32, "fixed", "buffered", "read", "none")
                        and metric == "elapsed_ns_per_operation"
                    ),
                    "reference_trials": reference_values, "target_trials": target_values,
                    **({"inference": "incomparable_counter_semantics",
                        "reason": "Linux counts pending migration at sched-in; TheKernel counts changed execution CPU"}
                       if target.name == "linux" and metric == "foreground_cpu_migrations"
                       else {"inference": "diagnostic_only"} if config.io_trace
                       else paired_improvement(reference_values, target_values, smaller_better=smaller)
                       if config.trials >= 10 and all(value > 0 for value in reference_values + target_values)
                       else {"inference": "zero_values_no_ratio" if config.trials >= 10 else "insufficient_trials",
                             "absolute_trial_changes": [target - reference for reference, target in zip(reference_values, target_values)]}),
                })
    return {
        "suite": config.suite, "trials": config.trials, "discarded_warmup_rounds": discarded,
        "acceptance": "diagnostic_only" if config.io_trace else "measured" if config.trials >= 10 else "smoke_only",
        "io_target": config.io_target, "io_traces": io_traces,
        "iterations": config.iterations, "order": order, "workdir": str(directory),
        "configuration": {"accel": "kvm", "cpus": config.cpus, "memory": config.memory,
                          "host_cpu_mask": list(host_cpus), "per_vcpu_thread_pinning": True,
                          "vcpu_host_cpus": list(host_cpus[:config.cpus]),
                          "rootfs_transport": "drive", "rootfs_mode": "private_raw_rw",
                          "graphics_profile": "headless", "linux_version": "7.2.3"},
        "vcpu_affinity_runs": pinning_runs,
        "native_workloads": [
            {"suite": suite, "workload": workload, "work_unit": scenario.unit,
             "bytes_per_operation": scenario.bytes_per_operation}
            for (suite, workload), scenario in NATIVE_WORKLOADS.items()
            if (suite, workload) in _expected_scenarios(config.suite, config.io_target)
        ],
        "application_workloads": list(APPLICATION_SUITES.get(config.suite, ())),
        "comparisons": comparisons, "default_policy_selection": "not_performed",
        "limitations": ["I/O and emulator threads retain the common host CPU mask",
                        "Foreground counters exclude background workers; maxRSS is the process lifetime high-water mark",
                        "Compare fsync_per_batch only at the same queue depth",
                        "Native timings include validation except buffered-write readback; hot cache and loopback are not storage or NIC benchmarks",
                        "Application wall times exclude setup/startup/teardown; no whole-guest or service CPU counters are fabricated",
                        "SQLite timing includes upstream verification; HTTP timing includes the in-guest client and response validation; PostgreSQL wall timing includes pgbench connection setup"],
    }
