from __future__ import annotations

from dataclasses import replace
import json
import os
from pathlib import Path
import shutil
import subprocess
import unittest
from unittest.mock import patch

from tests.support import repo_root, test_tmpdir
from tools.qemu_runner.kernel_benchmark import (
    BenchmarkConfig, BenchmarkTarget, COMPLETE_MARKER, PRESSURES, IO_TARGET, IO_FIELDS,
    parse_io_trace, _validate_config,
    paired_improvement, parse_benchmark_log, run_benchmark_experiment, _metrics, _benchmark_commands, SHELL_MARKER,
)
from tools.qemu_runner.model import RunResult
from tools.qemu_runner.runner import RunnerError


def scheduler_rows(iterations=32, workers=1):
    rows = []
    for pressure in PRESSURES:
        kinds = []
        if pressure in {"cpu", "mixed"}:
            kinds += ["lcg_65536"] * workers
        if pressure in {"io", "mixed"}:
            kinds += ["write_fsync_read_4k"] * workers
        rows.append({
            "suite": "scheduler", "workload": "pipe_handoff", "pressure": pressure,
            "iterations": iterations, "elapsed_ns": 32000, "workers_per_kind": workers,
            "wake_trace": {"scope": "handoff_child", "clock": "monotonic", "samples": 32,
                           "wake_to_run_p50_ns": 50, "wake_to_run_p95_ns": 100, "wake_to_run_p99_ns": 150},
            "handoff_p50_ns": 100, "handoff_p95_ns": 200, "handoff_p99_ns": 300,
            "background_cpu_workers": kinds.count("lcg_65536"),
            "background_io_workers": kinds.count("write_fsync_read_4k"),
            "zero_progress_workers": 0, "pressure_elapsed_ns": 250000000,
            "measurement": {"scope": "foreground_caller", "cpu_user_ns": 1000,
                            "cpu_system_ns": 2000, "voluntary_switches": 32,
                            "involuntary_switches": 0, "cpu_migrations": 0, "maxrss_kib": 1024},
            "workers": [{"kind": kind, "units": 100, "units_per_second": 400, "max_progress_gap_ns": 1000000}
                        for kind in kinds],
        })
    return rows


def write_log(path, rows, version="7.2.3", complete=True):
    path.write_text(f"Linux version {version} (builder)\n" +
                    "\n".join(json.dumps(row, separators=(",", ":")) for row in rows) +
                    (f"\n{COMPLETE_MARKER}\n" if complete else "\n"))


def native_net_rows():
    return [
        {"suite": "net", "workload": workload, "work_unit": unit,
         "iterations": 32, "operations": 32, "bytes": byte_count, "digest": 528,
         "elapsed_ns": 32000, "measurement": scheduler_rows()[0]["measurement"],
         **({"rtt_samples": 32, "rtt_p50_ns": 100, "rtt_p95_ns": 200, "rtt_p99_ns": 300}
            if unit == "round_trip" else {})}
        for workload, unit, byte_count in (
            ("tcp_round_trip", "round_trip", 4096),
            ("tcp_throughput", "chunk", 524288),
            ("udp_round_trip", "round_trip", 4096),
            ("unix_stream_round_trip", "round_trip", 4096),
        )
    ]


class KernelBenchmarkTests(unittest.TestCase):
    def setUp(self):
        validation = patch("tools.qemu_runner.kernel_benchmark.validate_linux_esp_kernel")
        self.validate_linux_boot = validation.start()
        self.addCleanup(validation.stop)
        tk_validation = patch("tools.qemu_runner.kernel_benchmark.validate_thekernel_esp_kernel")
        self.validate_tk_boot = tk_validation.start()
        self.addCleanup(tk_validation.stop)

    def test_network_parser_validates_equivalent_work_and_metric_units(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            rows = native_net_rows()
            write_log(log, rows)
            parsed = parse_benchmark_log(log, "net", 32, linux=True)
            rtt = _metrics(parsed[("net", "tcp_round_trip")])
            self.assertEqual(rtt["rtt_p99_ns"], (300, True))
            self.assertNotIn("payload_bytes_per_second", rtt)
            throughput = _metrics(parsed[("net", "tcp_throughput")])
            self.assertEqual(throughput["elapsed_ns_per_operation"], (1000, True))
            self.assertEqual(throughput["payload_bytes_per_second"], (16384000000, False))
            for field, value in (("bytes", 4095), ("operations", 31), ("digest", 529),
                                 ("work_unit", "chunk"), ("rtt_samples", 31), ("rtt_p95_ns", 99),
                                 ("rtt_p99_ns", 32001), ("elapsed_ns", 32000.0),
                                 ("iterations", 32.0), ("bytes", 4096.0), ("host_smoke", True)):
                with self.subTest(field=field, value=value):
                    write_log(log, [dict(rows[0], **{field: value}), *rows[1:]])
                    with self.assertRaises(RunnerError):
                        parse_benchmark_log(log, "net", 32)
            for invalid in (rows[1:], rows + rows[:1], [dict(rows[0], workload="other"), *rows[1:]]):
                write_log(log, invalid)
                with self.assertRaises(RunnerError):
                    parse_benchmark_log(log, "net", 32)

    def test_incomplete_network_run_names_the_last_started_lane(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            log.write_text("THEKERNEL_BENCH_NATIVE_BEGIN net tcp_round_trip\n"
                           "THEKERNEL_BENCH_NATIVE_SETUP net udp_round_trip\n"
                           "THEKERNEL_BENCH_NATIVE_BEGIN net udp_round_trip\n"
                           "native datagram transfer: Resource temporarily unavailable\n")
            with self.assertRaisesRegex(RunnerError, "last_native=net/udp_round_trip.*begin"):
                parse_benchmark_log(log, "net", 32)

    @unittest.skipUnless(shutil.which("gcc"), "requires the guest C compiler (gcc)")
    def test_native_guest_workloads_produce_verified_results_without_kvm(self):
        with test_tmpdir() as temporary:
            root = Path(temporary)
            binary, data, console = (root / name for name in ("kernel-bench", "bench.data", "console.log"))
            subprocess.run([
                "gcc", "-std=c11", "-O2", "-static", "-Wall", "-Wextra", "-Werror", "-pthread",
                "-DKERNEL_BENCH_NATIVE_SMOKE", str(repo_root() / "tests/guest/tools/kernel-bench.c"),
                "-o", str(binary),
            ], check=True, timeout=60)
            # Cross the 64-page corpus/batch boundary, not just the first batch.
            result = subprocess.run([str(binary), "native", "65", str(data)],
                                    text=True, capture_output=True, timeout=30)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertFalse(data.exists())
            rows = [json.loads(line) for line in result.stdout.splitlines() if line.startswith('{"suite":')]
            self.assertEqual(len(rows), 19)
            # Smoke builds must not be accepted as formal guest observations.
            write_log(console, rows)
            with self.assertRaises(RunnerError):
                parse_benchmark_log(console, "native", 65)
            for row in rows:
                self.assertIs(row.pop("host_smoke"), True)
            write_log(console, rows)
            parsed = parse_benchmark_log(console, "native", 65)
            self.assertEqual({name for _, name in parsed}, {
                "getpid_raw", "fork_wait", "fork_exec_wait", "posix_spawn_wait", "pipe_round_trip",
                "futex_shared_round_trip", "anon_mmap_munmap_4k", "anon_first_touch_4k",
                "file_first_touch_4k_hot", "pread_4k_hot", "pwrite_4k_buffered", "stat_path_hot",
                "open_close_path_hot", "pread_128k_sequential_hot", "pwrite_128k_sequential_buffered",
                "tcp_round_trip", "tcp_throughput", "udp_round_trip", "unix_stream_round_trip",
            })
            self.assertEqual(parsed[("fs", "pread_4k_hot")]["bytes"], 266240)
            for workload in ("pread_128k_sequential_hot", "pwrite_128k_sequential_buffered"):
                self.assertEqual(parsed[("fs", workload)]["bytes"], 8519680)
            self.assertEqual(parsed[("ipc", "futex_shared_round_trip")]["digest"], 2145)
            # A failed UDP lane must not discard otherwise complete TCP or
            # Unix measurements. Subgroups keep the same row/protocol schema.
            for suite, names in {
                "net-tcp": {"tcp_round_trip", "tcp_throughput"},
                "net-tcp-rtt": {"tcp_round_trip"},
                "net-tcp-stream": {"tcp_throughput"},
                "net-udp": {"udp_round_trip"},
                "net-unix": {"unix_stream_round_trip"},
            }.items():
                result = subprocess.run([str(binary), suite, "32", str(data)],
                                        text=True, capture_output=True, timeout=15)
                self.assertEqual(result.returncode, 0, result.stderr)
                rows = [json.loads(line) for line in result.stdout.splitlines() if line.startswith('{"suite":')]
                for row in rows:
                    self.assertIs(row.pop("host_smoke"), True)
                write_log(console, rows)
                self.assertEqual({name for _, name in parse_benchmark_log(console, suite, 32)}, names)
                write_log(console, native_net_rows())
                with self.assertRaises(RunnerError):
                    parse_benchmark_log(console, suite, 32)

    @unittest.skipUnless(shutil.which("gcc"), "requires the guest C compiler (gcc)")
    def test_pressure_and_native_datagram_diagnostics_preserve_work_contracts(self):
        with test_tmpdir() as temporary:
            root = Path(temporary)
            source, binary = root / "diagnostics.c", root / "diagnostics"
            source.write_text('''#define main benchmark_main
#include "kernel-bench.c"
#undef main

int main(int argc, char **argv)
{
    if (argc != 2) return 1;
    if (strcmp(argv[1], "pressure") != 0) {
        unsigned char data[NATIVE_ECHO_BYTES + 1] = {0};
        native_pair_transfer(-1, data, NATIVE_ECHO_BYTES, !strcmp(argv[1], "send"), 1,
                             "echoer", 137);
        return 4;
    }

    struct pressure_state state = {.phase = PRESSURE_ACTIVE, .start = 100};
    struct pressure_debug debug = {0};
    pressure_complete(&state, 0, PRESSURE_WARMUP, 99, &debug);
    if (debug.at[PRESSURE_WARMUP_COMPLETED_DURING_WINDOW]) return 2;
    pressure_complete(&state, 0, PRESSURE_WARMUP, 130, &debug);
    if (state.count[0] || state.max_gap[0] || state.last_progress[0] ||
        debug.at[PRESSURE_WARMUP_COMPLETED_DURING_WINDOW] != 130) return 3;
    pressure_complete(&state, 0, PRESSURE_ACTIVE, 150, &debug);
    state.phase = PRESSURE_STOPPED;
    pressure_complete(&state, 0, PRESSURE_ACTIVE, 175, &debug);
    if (state.count[0] != 1 || state.max_gap[0] != 50 || state.last_progress[0] != 150 ||
        debug.at[PRESSURE_VERIFIED] != 175) return 5;
    return 0;
}
''', encoding="utf-8")
            subprocess.run([
                "gcc", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-pthread",
                "-DKERNEL_BENCH_NATIVE_SMOKE", "-I", str(repo_root() / "tests/guest/tools"),
                str(source), "-o", str(binary),
            ], check=True, timeout=60)
            subprocess.run([str(binary), "pressure"], check=True, timeout=5)
            for operation in ("send", "recv"):
                result = subprocess.run([str(binary), operation], text=True, capture_output=True, timeout=5)
                self.assertEqual(result.returncode, 1)
                self.assertRegex(result.stderr,
                                 rf"native datagram failure: side=echoer op={operation} ticket=137 "
                                 r"monotonic_ns=[1-9][0-9]* errno=[0-9]+")

    @unittest.skipUnless(shutil.which("gcc"), "requires the guest C compiler (gcc)")
    def test_wake_trace_publishes_validated_pages_before_a_partial_record(self):
        with test_tmpdir() as temporary:
            root = Path(temporary)
            source, binary = root / "wake-drain.c", root / "wake-drain"
            source.write_text('''#define main benchmark_main
#include "kernel-bench.c"
#undef main

static void mock_ring_write(struct trace_ring *ring, uint64_t pos,
                            const void *record, size_t length)
{
    size_t offset = pos & (ring->size - 1);
    size_t first = length < ring->size - offset ? length : ring->size - offset;
    unsigned char *data = (unsigned char *)ring->mapping + ring->offset;
    memcpy(data + offset, record, first);
    memcpy(data, (const unsigned char *)record + first, length - first);
}

int main(int argc, char **argv)
{
    enum { PAGE = 4096, RING = 2 * PAGE, RECORD = 24, BATCH = (PAGE + RECORD - 1) / RECORD };
    if (argc != 2) return 2;
    int partial = !strcmp(argv[1], "partial");
    struct trace_edge edges[BATCH + 2];
    struct wake_trace trace = {
        .page_size = PAGE, .ring_count = 1, .target = 42, .start = 1,
        .edges = edges, .capacity = BATCH + 2,
    };
    struct trace_ring *ring = &trace.rings[0];
    ring->mapping = mmap(NULL, PAGE + RING, PROT_READ | PROT_WRITE,
                         MAP_SHARED | MAP_ANONYMOUS, -1, 0);
    if (ring->mapping == MAP_FAILED) return 2;
    ring->offset = PAGE;
    ring->size = RING;
    ring->cpu = 3;
    uint64_t start = RING - 16; /* The first complete sample wraps. */
    ring->mapping->data_tail = start;
    struct perf_event_header header = {.type = PERF_RECORD_SAMPLE, .size = RECORD};
    unsigned char record[RECORD] = {0};
    uint32_t raw_len = 4, pid = 42;
    memcpy(record, &header, sizeof(header));
    memcpy(record + 16, &raw_len, sizeof(raw_len));
    memcpy(record + 20, &pid, sizeof(pid));
    for (unsigned i = 0; i < BATCH + 1; i++) {
        uint64_t ts = i + 1;
        memcpy(record + 8, &ts, sizeof(ts));
        mock_ring_write(ring, start + i * RECORD, record, sizeof(record));
    }
    uint64_t end = start + (BATCH + 1) * RECORD;
    if (!partial) {
        ring->mapping->data_head = end;
        wake_trace_drain(&trace);
        return !(ring->mapping->data_tail == end && ring->records == BATCH + 1 &&
                 trace.count == BATCH + 1 && edges[0].time == 1 &&
                 edges[BATCH].time == BATCH + 1);
    }

    /* An incomplete next record must fail, not reclaim its bytes. The
     * parent's shared metadata still sees the earlier fully consumed page. */
    mock_ring_write(ring, end, &header, sizeof(header));
    ring->mapping->data_head = end + sizeof(header);
    pid_t consumer = fork();
    if (consumer < 0) return 2;
    if (!consumer) {
        wake_trace_drain(&trace);
        _exit(2);
    }
    int status;
    if (waitpid(consumer, &status, 0) != consumer ||
        !WIFEXITED(status) || WEXITSTATUS(status) != 1) return 3;
    return ring->mapping->data_tail != start + BATCH * RECORD;
}
''', encoding="utf-8")
            subprocess.run([
                "gcc", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-pthread",
                "-I", str(repo_root() / "tests/guest/tools"),
                str(source), "-o", str(binary),
            ], check=True, timeout=60)
            subprocess.run([str(binary), "complete"], check=True, timeout=5)
            partial = subprocess.run([str(binary), "partial"], text=True, capture_output=True, timeout=5)
            self.assertEqual(partial.returncode, 0, partial.stderr)
            self.assertIn("event=sched_wakeup cpu=3 record_type=9", partial.stderr)
            self.assertIn("partial trace record", partial.stderr)

    @unittest.skipUnless(shutil.which("gcc"), "requires the guest C compiler (gcc)")
    def test_native_socket_deadline_bounds_a_peer_that_sends_nothing(self):
        with test_tmpdir() as temporary:
            root = Path(temporary)
            source, binary = root / "deadline.c", root / "deadline"
            source.write_text('''#define main benchmark_main
#include "''' + str(repo_root() / "tests/guest/tools/kernel-bench.c") + '''"
#undef main
int main(void) {
    int sockets[2];
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, sockets)) return 1;
    native_socket_deadlines(sockets[0]);
    uint64_t start = now_ns();
    char byte;
    ssize_t result = read(sockets[0], &byte, 1);
    int timed_out = result == -1 && (errno == EAGAIN || errno == EWOULDBLOCK);
    uint64_t elapsed = now_ns() - start;
    close(sockets[0]); close(sockets[1]);
    return !(timed_out && elapsed >= 1000000000ULL && elapsed < 8000000000ULL);
}
''')
            subprocess.run(["gcc", "-std=c11", "-O2", "-static", "-Wall", "-Wextra", "-Werror",
                            "-pthread", "-DKERNEL_BENCH_NATIVE_SMOKE", str(source), "-o", str(binary)],
                           check=True, timeout=60)
            result = subprocess.run([str(binary)], capture_output=True, timeout=10)
            self.assertEqual(result.returncode, 0, result.stderr)

    @unittest.skipUnless(shutil.which("gcc"), "requires the guest C compiler (gcc)")
    def test_sequential_lanes_reject_corruption_beyond_the_first_page(self):
        with test_tmpdir() as temporary:
            root = Path(temporary)
            source, binary = root / "corrupt.c", root / "corrupt"
            source.write_text('''#define main benchmark_main
#include "''' + str(repo_root() / "tests/guest/tools/kernel-bench.c") + '''"
#undef main
int main(int argc, char **argv) {
    if (argc != 3) return 2;
    struct native_disk disk;
    native_disk_open(&disk, argv[1]);
    struct native_sequential *state = calloc(1, sizeof(*state));
    if (!state) return 2;
    state->disk = &disk;
    for (unsigned page = 0; page < NATIVE_SEQ_PAGES; page++)
        native_payload_init(state->expected + page * NATIVE_PAGE, NATIVE_PAGE);
    if (!strcmp(argv[2], "write"))
        for (unsigned i = 0; i < 32; i++) native_sequential_write(state, i, 32, NATIVE_WARMUP);
    char corrupt = 0;
    if (pwrite(disk.fd, &corrupt, 1, NATIVE_SEQ_BYTES - 1) != 1) return 2;
    if (!strcmp(argv[2], "write")) native_sequential_write_verify(state, 32);
    else native_sequential_read(state, 0, 32, 0);
    return 0;
}
''')
            subprocess.run(["gcc", "-std=c11", "-O2", "-static", "-Wall", "-Wextra", "-Werror",
                            "-pthread", "-DKERNEL_BENCH_NATIVE_SMOKE", str(source), "-o", str(binary)],
                           check=True, timeout=60)
            for lane in ("read", "write"):
                result = subprocess.run([str(binary), str(root / lane), lane],
                                        capture_output=True, text=True, timeout=10)
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn("native payload mismatch", result.stderr)

    def test_isolated_mixed_pressure_keeps_all_worker_and_trace_requirements(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            mixed = next(row for row in scheduler_rows() if row["pressure"] == "mixed")
            write_log(log, [mixed])
            self.assertEqual(set(parse_benchmark_log(log, "scheduler-mixed", 32, workers=1)),
                             {("scheduler", "mixed")})
            with self.assertRaises(RunnerError):
                parse_benchmark_log(log, "scheduler", 32, workers=1)
            mixed["wake_trace"]["samples"] = 0
            write_log(log, [mixed])
            with self.assertRaises(RunnerError):
                parse_benchmark_log(log, "scheduler-mixed", 32, workers=1)
            mixed["wake_trace"]["samples"] = 32
            mixed["zero_progress_workers"] = 1
            write_log(log, [mixed])
            with self.assertRaisesRegex(RunnerError, "no progress"):
                parse_benchmark_log(log, "scheduler-mixed", 32, workers=1)

    def test_parser_rejects_partial_duplicate_and_starved_pressure(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            rows = scheduler_rows()
            write_log(log, rows)
            self.assertEqual(len(parse_benchmark_log(log, "scheduler", 32, linux=True, workers=1)), 4)
            for invalid in (rows[:-1], rows + rows[:1]):
                write_log(log, invalid)
                with self.assertRaises(RunnerError):
                    parse_benchmark_log(log, "scheduler", 32)
            rows[1]["zero_progress_workers"] = 1
            write_log(log, rows)
            with self.assertRaisesRegex(RunnerError, "no progress"):
                parse_benchmark_log(log, "scheduler", 32)

    def test_measurements_accept_zero_counts_but_reject_missing_or_invalid_fields(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            for field, invalid in (("cpu_migrations", -1), ("cpu_system_ns", True), ("scope", "whole_guest")):
                rows = scheduler_rows()
                rows[0]["measurement"][field] = invalid
                write_log(log, rows)
                with self.assertRaisesRegex(RunnerError, "measurement"):
                    parse_benchmark_log(log, "scheduler", 32)
            rows = scheduler_rows()
            del rows[0]["measurement"]["cpu_migrations"]
            write_log(log, rows)
            with self.assertRaisesRegex(RunnerError, "measurement"):
                parse_benchmark_log(log, "scheduler", 32)
            rows = scheduler_rows()
            rows[1]["workers"][0]["max_progress_gap_ns"] = 250000001
            write_log(log, rows)
            with self.assertRaisesRegex(RunnerError, "gap"):
                parse_benchmark_log(log, "scheduler", 32)

    def test_parser_requires_workload_completion_and_exact_oracle_version(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            write_log(log, scheduler_rows(), complete=False)
            with self.assertRaisesRegex(RunnerError, "marker"):
                parse_benchmark_log(log, "scheduler", 32)
            write_log(log, scheduler_rows(), version="7.2.30")
            with self.assertRaisesRegex(RunnerError, "7.2.3"):
                parse_benchmark_log(log, "scheduler", 32, linux=True)
            write_log(log, scheduler_rows())
            with self.assertRaisesRegex(RunnerError, "iteration"):
                parse_benchmark_log(log, "scheduler", 33)
            with self.assertRaisesRegex(RunnerError, "worker count"):
                parse_benchmark_log(log, "scheduler", 32, workers=4)

    def test_wake_trace_requires_exact_scope_clock_samples_and_order(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            for field, value in (("clock", "realtime"), ("scope", "foreground_caller"),
                                 ("samples", 0), ("wake_to_run_p50_ns", 1000)):
                rows = scheduler_rows()
                rows[0]["wake_trace"][field] = value
                write_log(log, rows)
                with self.assertRaisesRegex(RunnerError, "wake trace"):
                    parse_benchmark_log(log, "scheduler", 32)

    def test_fairness_and_boundary_gap_are_derived_per_worker_kind(self):
        row = scheduler_rows(workers=2)[1]
        row["workers"][1]["units_per_second"] = 200
        row["workers"][1]["max_progress_gap_ns"] = 9000000
        metrics = _metrics(row)
        self.assertAlmostEqual(metrics["cpu_jain_fairness"][0], 0.9)
        self.assertEqual(metrics["cpu_max_progress_gap_ns"], (9000000, True))
        self.assertEqual(metrics["foreground_cpu_migrations"], (0, True))

    def test_io_target_requires_explicit_exact_singleton(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            row = {"suite": "io", **dict(zip(IO_FIELDS, IO_TARGET[1:]))}
            row.update(suite="io", iterations=32, bytes=32 * 4096, elapsed_ns=32000,
                       includes_buffer_work=True, measurement=scheduler_rows()[0]["measurement"])
            write_log(log, [row])
            self.assertEqual(set(parse_benchmark_log(log, "io", 32, io_target=True)), {IO_TARGET})
            with self.assertRaisesRegex(RunnerError, "matrix"):
                parse_benchmark_log(log, "io", 32)
            row["queue_depth"] = 8
            write_log(log, [row])
            with self.assertRaisesRegex(RunnerError, "matrix"):
                parse_benchmark_log(log, "io", 32, io_target=True)

    def test_io_trace_validates_identities_order_loss_and_completeness(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            lines = ["THEKERNEL_IO_TRACE_BEGIN",
                     "# io_uring lifecycle snapshot; capacity=1024 policy=stop-on-full dropped=0 dropped_total=7",
                     "seq=0 ns=0 ring=1 event=head_reclaimed head=128 count=32"]
            for request in range(64):
                for stage, (event, extra) in enumerate((
                    ("reserved", f"user_data={request % 32} operation=Read"),
                    ("submitted", ""), ("issued", ""),
                    ("executor_started", ""), ("permission_started", ""),
                    ("permission_returned", ""), ("read_started", ""), ("read_returned", ""),
                    ("notification_returned", ""), ("executor_returned", ""),
                    ("completion_accepted", "cause=Completed result=4096 flags=0"),
                    ("publication_started", "terminal=true"),
                    ("published", "tail=1 terminal=true result=4096 flags=0"),
                )):
                    sequence = request * 13 + stage + 1
                    lines.append(f"seq={sequence} ns={sequence * 10} ring=1 slot={request % 32} "
                                 f"generation={request // 32 + 1} event={event} {extra}".rstrip())
            lines += ["THEKERNEL_IO_TRACE_END", COMPLETE_MARKER]
            valid = "\n".join(lines) + "\n"
            log.write_text(valid)
            result = parse_io_trace(log, 64)
            self.assertEqual(len(result["requests"]), 64)
            self.assertEqual(result["head_reclaimed_count"], 32)
            for interval in ("permission_started_to_permission_returned",
                             "read_started_to_read_returned", "read_returned_to_notification_returned"):
                self.assertEqual(result["intervals"][interval]["mean_ns"], 10)
            for invalid in (valid.replace("dropped=0", "dropped=1"),
                            valid.replace("result=4096", "result=-5 result=4096", 1),
                            valid.replace("seq=1 ns=10", "garbage seq=1 ns=10", 1),
                            valid.replace("seq=1 ns=10", "seq=1 ns=10 malformed", 1),
                            valid.replace("ring=1 event=head_reclaimed", "ring=2 event=head_reclaimed"),
                            valid.replace("event=issued", "event=submitted", 1),
                            valid.replace("event=read_returned", "event=read_started", 1),
                            valid.replace("event=permission_returned", "event=notification_returned", 1),
                            valid.replace("result=4096", "result=0", 1),
                            valid.replace("generation=2", "generation=1"),
                            valid.replace(lines[-3] + "\n", "")):
                log.write_text(invalid)
                with self.assertRaises(RunnerError):
                    parse_io_trace(log, 64)

    def test_io_trace_configuration_and_commands_are_bounded(self):
        with test_tmpdir() as temporary:
            config = replace(self.config(temporary, trials=1), suite="io", iterations=64,
                             io_target=True, io_trace=True)
            for linux in (False, True):
                commands = _benchmark_commands(config, linux=linux)
                self.assertIn("KERNEL_BENCH_IO_TARGET=1", commands)
                self.assertEqual("KERNEL_BENCH_IO_TRACE=1" in commands, not linux)
                self.assertTrue(all(len(line.encode()) + 1 < 128 for line in commands.splitlines()))
            for invalid in (replace(config, suite="all"), replace(config, io_target=False),
                            replace(config, iterations=128), replace(config, trials=10)):
                with self.assertRaisesRegex(RunnerError, "I/O"):
                    _validate_config(invalid)

    def test_io_primary_metric_uses_nanoseconds_per_operation(self):
        row = {"suite": "io", "elapsed_ns": 64000, "iterations": 32,
               "measurement": scheduler_rows()[0]["measurement"]}
        self.assertEqual(_metrics(row)["elapsed_ns_per_operation"], (2000, True))

    def test_paired_statistics_use_trial_unit_and_direction(self):
        change = paired_improvement([100.0] * 10, [80.0] * 10, smaller_better=True)
        self.assertAlmostEqual(change["improvement_percent"], 20)
        self.assertTrue(change["meets_10_percent_threshold"])
        self.assertFalse(change["point_regression_exceeds_5_percent"])
        throughput = paired_improvement([100.0] * 10, [80.0] * 10, smaller_better=False)
        self.assertAlmostEqual(throughput["improvement_percent"], -20)
        self.assertTrue(throughput["point_regression_exceeds_5_percent"])
        with self.assertRaises(RunnerError):
            paired_improvement([100.0] * 9, [80.0] * 9, smaller_better=True)

    @patch("tools.qemu_runner.kernel_benchmark.os.sched_getaffinity", return_value={0})
    @patch("tools.qemu_runner.kernel_benchmark.run")
    def test_boot_mismatch_fails_before_guest_start(self, run, _get):
        with test_tmpdir() as temporary:
            config = self.config(temporary)
            self.validate_linux_boot.side_effect = RunnerError("ESP kernel mismatch")
            with self.assertRaisesRegex(RunnerError, "ESP kernel mismatch"):
                run_benchmark_experiment(config)
            run.assert_not_called()

    def test_parser_rejects_replay_trailing_data_and_false_boot(self):
        with test_tmpdir() as temporary:
            log = Path(temporary) / "console.log"
            write_log(log, scheduler_rows())
            valid = log.read_text()
            invalid_logs = [
                valid + COMPLETE_MARKER + "\n",
                valid + json.dumps(scheduler_rows()[0], separators=(",", ":")) + "\n",
                valid + "THEKERNEL_BENCH_FAIL\n",
                valid.replace("Linux version 7.2.3", "echo Linux version 7.2.3"),
                valid.replace("Linux version 7.2.3", "Linux version 7.2.3-custom"),
                "Linux version 7.2.3 (reboot)\n" + valid,
            ]
            for invalid in invalid_logs:
                log.write_text(invalid)
                with self.assertRaises(RunnerError):
                    parse_benchmark_log(log, "scheduler", 32, linux=True)

    def config(self, directory, trials=10):
        root = Path(directory)
        for name in ("rootfs", "baseline-kernel", "baseline-esp", "linux-kernel", "linux-esp"):
            (root / name).write_bytes(b"unchanged source image")
        return BenchmarkConfig(
            targets=tuple(BenchmarkTarget(name, root / f"{name}-kernel", root / f"{name}-esp")
                          for name in ("baseline", "linux")),
            rootfs=root / "rootfs", workdir=root / "runs", suite="scheduler",
            iterations=32, trials=trials, cpus=1, host_cpus=(0,),
        )

    def test_uart_commands_fit_independent_prompt_lines_at_max_iterations(self):
        with test_tmpdir() as temporary:
            for suite in ("scheduler", "scheduler-mixed", "io", "syscall", "process", "ipc", "memory", "fs", "net",
                          "net-tcp", "net-tcp-rtt", "net-tcp-stream", "net-udp", "net-unix", "native", "all"):
                config = replace(self.config(temporary), suite=suite, iterations=1000000, cpus=4)
                for linux in (False, True):
                    commands = _benchmark_commands(config, linux=linux)
                    self.assertTrue(all(len(line.encode()) + 1 < 128 for line in commands.splitlines()))
                    self.assertNotIn("if ", commands)
                    self.assertIn(f'[ "$failed" = 0 ] && echo {COMPLETE_MARKER}', commands)
                    self.assertIn('[ "$failed" != 0 ] || "$b"', commands)
                    self.assertEqual("dmesg -n 4" in commands, linux)
                    self.assertEqual("ip link set lo up" in commands,
                                     linux and suite in {"net", "net-tcp", "net-tcp-rtt", "net-tcp-stream", "net-udp", "net-unix", "native", "all"})
                    if linux:
                        self.assertEqual(commands.splitlines()[:2],
                                         ["failed=0", "/bin/busybox dmesg -n 4 || failed=1"])

    @patch("tools.qemu_runner.kernel_benchmark.os.sched_getaffinity", return_value={0, 1, 2, 3})
    @patch("tools.qemu_runner.kernel_benchmark.os.sched_setaffinity")
    def test_runner_rotates_uses_identical_private_disks_and_restores_environment(self, affinity, _get):
        with test_tmpdir() as temporary:
            config = self.config(temporary)
            calls = []
            original_tmp = os.environ.get("TMPDIR")

            def fake_run(run_config, **kwargs):
                kwargs["console_stream"].write(b"binary UART data\n")
                calls.append(run_config)
                for original in config.targets:
                    original.kernel.write_bytes(b"concurrent rebuilt kernel")
                    original.esp.write_bytes(b"concurrent rebuilt ESP")
                self.assertEqual(run_config.kernel.read_bytes(), b"unchanged source image")
                self.assertEqual(run_config.esp.read_bytes(), b"unchanged source image")
                self.assertEqual(run_config.rootfs.read_bytes(), b"unchanged source image")
                self.assertEqual((run_config.rootfs_transport, run_config.rootfs_mode), ("drive", "rw"))
                self.assertEqual((run_config.accel, run_config.cpus, run_config.memory), ("kvm", 1, "4G"))
                self.assertEqual(run_config.graphics_profile, "headless")
                self.assertEqual(run_config.qmp.vcpu_host_cpus, (0,))
                self.assertEqual(run_config.qmp.socket, run_config.workdir / "qmp.sock")
                commands = run_config.input_path.read_text()
                self.assertEqual("dmesg -n 4" in commands, run_config.workdir.name.endswith("-linux"))
                self.assertIn("KERNEL_BENCH_WORKERS=1", commands)
                self.assertIn("/root/thekernel-bench.data", commands)
                self.assertNotIn("/var/tmp/", commands)
                self.assertTrue(all(len(line.encode()) + 1 < 128 for line in commands.splitlines()))
                self.assertEqual(run_config.interaction.input_line_after_marker, SHELL_MARKER)
                self.assertTrue(Path(os.environ["TMPDIR"]).is_relative_to(config.workdir))
                run_config.rootfs.write_bytes(b"guest modified disk")
                write_log(run_config.log_path, scheduler_rows())
                return RunResult(0, run_config.log_path, vcpu_affinity=((0, 12345, 0),))

            with patch("tools.qemu_runner.kernel_benchmark.run", side_effect=fake_run):
                report = run_benchmark_experiment(config)
            self.assertEqual(len(calls), 22)
            linux = next(target for target in config.targets if target.name == "linux")
            self.assertEqual(self.validate_linux_boot.call_args_list[0].args, (linux.kernel, linux.esp))
            self.assertEqual(self.validate_linux_boot.call_count, 2)
            self.assertEqual(self.validate_tk_boot.call_count, 2)
            self.assertTrue(all(not call.kernel.exists() and not call.esp.exists() for call in calls))
            self.assertEqual(report["order"][:3], [["baseline", "linux"], ["linux", "baseline"], ["baseline", "linux"]])
            self.assertEqual(report["discarded_warmup_rounds"], 1)
            self.assertTrue(all(not call.rootfs.exists() for call in calls))
            self.assertEqual(config.rootfs.read_bytes(), b"unchanged source image")
            self.assertFalse(list(config.workdir.rglob("rootfs-base.img")))
            self.assertEqual(os.environ.get("TMPDIR"), original_tmp)
            self.assertEqual(affinity.call_args.args, (0, {0, 1, 2, 3}))
            self.assertEqual(report["default_policy_selection"], "not_performed")
            zeros = [entry for entry in report["comparisons"] if entry["metric"] == "foreground_cpu_migrations"]
            self.assertTrue(zeros)
            self.assertTrue(all(entry["inference"] == "incomparable_counter_semantics" for entry in zeros))
            self.assertTrue(all("absolute_trial_changes" not in entry and "improvement_percent" not in entry for entry in zeros))
            self.assertTrue(report["configuration"]["per_vcpu_thread_pinning"])
            self.assertEqual(len(report["vcpu_affinity_runs"]), 22)

    @patch("tools.qemu_runner.kernel_benchmark.os.sched_getaffinity", return_value={0})
    @patch("tools.qemu_runner.kernel_benchmark.os.sched_setaffinity")
    def test_single_pair_is_smoke_without_inference_and_failure_cleans_disk(self, _set, _get):
        with test_tmpdir() as temporary:
            config = self.config(temporary, trials=1)
            calls = []

            def fake_run(run_config, **kwargs):
                calls.append(run_config)
                write_log(run_config.log_path, scheduler_rows())
                return RunResult(0, run_config.log_path, vcpu_affinity=((0, 12345, 0),))

            with patch("tools.qemu_runner.kernel_benchmark.run", side_effect=fake_run):
                report = run_benchmark_experiment(config)
            self.assertEqual(len(calls), 2)
            self.assertEqual(report["acceptance"], "smoke_only")
            self.assertEqual(report["discarded_warmup_rounds"], 0)
            self.assertTrue(all(c["inference"] in {"insufficient_trials", "incomparable_counter_semantics"} for c in report["comparisons"]))
            self.assertTrue(all("ci95_improvement_percent" not in c for c in report["comparisons"]))
            with patch("tools.qemu_runner.kernel_benchmark.run", side_effect=RunnerError("timeout")):
                with self.assertRaisesRegex(RunnerError, "timeout"):
                    run_benchmark_experiment(config)
            for failed in (
                RunResult(0, Path("unused"), error_message="timeout"),
                RunResult(-15, Path("unused")),
                RunResult(0, Path("unused"), runner_terminated=True),
                RunResult(0, Path("unused"), runner_termination_reason="total-timeout"),
            ):
                with patch("tools.qemu_runner.kernel_benchmark.run", return_value=failed):
                    with self.assertRaisesRegex(RunnerError, "benchmark guest failed"):
                        run_benchmark_experiment(config)
            self.assertFalse(list(config.workdir.rglob("*.input")))
            self.assertFalse(list(config.workdir.rglob("rootfs*.img")))
            with self.assertRaisesRegex(RunnerError, "outside tmpfs"):
                run_benchmark_experiment(replace(config, workdir=Path("/tmp/thekernel-benchmark")))


if __name__ == "__main__":
    unittest.main()
