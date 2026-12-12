# Comparing builds

Benchmarks run separately from verification. Start with a working KVM
setup and a passing correctness test for the behavior you want to measure.
A useful first run checks workload completion, not speed:

```sh
make bench SUITE=scheduler RUN_ARGS="--trials 1"
```

The kernel benchmark runner prepares TheKernel and the pinned Linux
reference, boots private guest copies and prints a `results.json` path.
A cold run may build the Linux oracle. The file is inside the execution
environment; see [state and storage](build-workflow.md).

## Pick a workload

| Suite | What varies |
| --- | --- |
| `scheduler`, `scheduler-mixed` | Foreground work under competing load, or the mixed case alone |
| `native` | Native syscall, memory, file and network workloads defined by [the runner](../tools/qemu_runner/kernel_benchmark.py) |
| `net-tcp-rtt`, `net-tcp-stream` | TCP round-trip latency or streaming throughput independently |
| `io` | Random 4 KiB and sequential 128 KiB; depth, registration, buffering, reads, writes and sync policy |
| `all` | Native, scheduler and I/O groups, not applications or graphics |
| `apps` | SQLite, PostgreSQL, nginx and a C build; requires a [prepared apps image](../tests/guest/apps/README.md) |
| `graphics` | Separate graphics profile and oracle, not a CPU benchmark |

For a narrow I/O comparison use `make bench SUITE=io RUN_ARGS="--io-target"`.
This selects the fixed-buffer, buffered 4 KiB random read at depth 32.
For a diagnostic capture add `--io-trace --iterations 64 --trials 1`.
A traced run is not an uninstrumented throughput sample.

## Compare a candidate

Inside the development environment, supply both files from the **same**
candidate build. They must be visible inside that environment.

```sh
./tools/thekernel.py bench --suite fs --accel kvm --trials 10 \
    --candidate-kernel "$candidate_kernel" --candidate-esp "$candidate_esp"
```

Keep the baseline at default policy. Use the same rootfs, CPU count,
memory, accelerator and host placement for all arms. `--host-cpus` takes
a comma-separated CPU list. Use `--linux-kernel` only for a matching
reference image. Inspect the guest output before comparing numbers.

A warm file read may measure page-cache service rather than device latency.
A buffered write may finish before durable storage. Report sync policy,
payload size and whether the measured work includes verification. For
example, the [native file workload](../tests/guest/tools/kernel-bench-native.h)
checks read data and mutates the write payload. Fewer backing writes before
sync are not, by themselves, evidence of an end-to-end speedup.

## Application timing boundaries

Prepare the [application image](../tests/guest/apps/README.md) with the
current [benchmark driver](../tests/guest/apps/benchmark.py). Its timed
regions differ from the acceptance tests. Let N be `--iterations` (32 to
4096); use one or four guest CPUs.

| Selector | Timed work | Check outside the timer |
| --- | --- | --- |
| `app-sqlite` | One speedtest1 run at size ⌊N/32⌋, including verification computation | Check the verification hash and database integrity |
| `app-postgresql` | Two pgbench clients, N transactions each, including connection setup | Check transaction count and balances |
| `app-nginx` | N requests over two warm connections, including guest client overhead | Check response counts; body checks also run during the workload |
| `app-c-build` | Compile and link 32 + ⌊N/32⌋ generated units and a main program | Run the executable and compare its result |

Do not compare the raw iteration count across rows. These are different
units of work, not four implementations of the same operation.
