# sched_get_priority_min/max stubs accept an invalid policy

Local draft only; not submitted. One fixed x86-64 comparison of the same static fixture binary on Linux 7.2.3 and runsc release-20261116.0 (systrap, network disabled). Each target completed 423 cases and all four controls passed. The table lists only the captured errno differences for this family; the stock command below is a separate observation.

The fixed raw calls both pass the unrecognized policy value 0x7fffffff. These rows do not ask runsc to implement a real-time scheduling policy.

| Captured label | Linux rc / errno | runsc rc / errno |
|---|---:|---:|
| `sched_get_priority_max:UNSUPPORTED_SCHED_POLICY` | `-1` / EINVAL (22) | `0` / none (0) |
| `sched_get_priority_min:UNSUPPORTED_SCHED_POLICY` | `-1` / EINVAL (22) | `0` / none (0) |

**Linux source:** Both policy switches retain EINVAL for unknown values: [maximum](https://github.com/gregkh/linux/blob/v7.2.3/kernel/sched/syscalls.c#L1469-L1487) and [minimum](https://github.com/gregkh/linux/blob/v7.2.3/kernel/sched/syscalls.c#L1497-L1514).

**runsc source:** The [release syscall table](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L178-L183) marks both calls as partial stubs, consistent with the [official Linux/amd64 compatibility table](https://gvisor.dev/docs/user_guide/compatibility/linux/amd64/). The [two stub functions](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_sched.go#L126-L134) return priority 0 without consulting policy. That value is consistent with [the declared scheduler subset](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_sched.go#L24-L31), but the stubs do not reject policy values outside it.

**Stock command consequence:** In one Linux 7.2.3 guest, the same byte-verified stock BusyBox executable ran `chrt -m` first directly and then under runsc release-20261116.0 (systrap, network disabled). Both invocations exited 0 with empty stderr. The read-only command displayed these ranges:

| Policy | Linux min/max | runsc min/max |
|---|---:|---:|
| `SCHED_FIFO` | 1/99 | 0/0 |
| `SCHED_RR` | 1/99 | 0/0 |
| `SCHED_OTHER`, `SCHED_BATCH`, `SCHED_IDLE` | 0/0 | 0/0 |

The applet therefore presented zero bounds rather than Linux's real-time ranges. This demonstrates a reporting difference, not an ability or requirement to run either real-time policy. No scheduling policy was changed. Raw stdout, stderr, exits, versions, and the guest console are in `~/Documents/TheKernel/abi-results/round4/targets/scheduler-app-linux-7.2.3-runsc-release-20261116.0/`. This command did not change the 423-case comparison.
