# sched_get_priority_min/max stubs accept an invalid policy

Local draft only; not submitted. One fixed x86-64 comparison of the same static fixture binary on Linux 7.2.3 and runsc release-20261116.0 (systrap, network disabled). Each target completed 423 cases and all four controls passed. The table lists only the captured differences for this family; no additional probes were performed.

The fixed raw calls both pass the unrecognized policy value 0x7fffffff. These rows do not ask runsc to implement a real-time scheduling policy.

| Captured label | Linux rc / errno | runsc rc / errno |
|---|---:|---:|
| `sched_get_priority_max:UNSUPPORTED_SCHED_POLICY` | `-1` / EINVAL (22) | `0` / none (0) |
| `sched_get_priority_min:UNSUPPORTED_SCHED_POLICY` | `-1` / EINVAL (22) | `0` / none (0) |

**Linux source:** Both policy switches retain EINVAL for unknown values: [maximum](https://github.com/gregkh/linux/blob/v7.2.3/kernel/sched/syscalls.c#L1469-L1487) and [minimum](https://github.com/gregkh/linux/blob/v7.2.3/kernel/sched/syscalls.c#L1497-L1514).

**runsc source:** The [release syscall table](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L178-L183) marks both calls as partial stubs, consistent with the [official Linux/amd64 compatibility table](https://gvisor.dev/docs/user_guide/compatibility/linux/amd64/). The [two stub functions](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_sched.go#L126-L134) return priority 0 without consulting policy. That value is consistent with [the declared scheduler subset](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_sched.go#L24-L31), but the stubs do not reject policy values outside it.

**Demonstrated scope:** The direct queries return zero instead of rejecting the invalid policy. No scheduling change, command impact, or supported-policy regression was demonstrated.
