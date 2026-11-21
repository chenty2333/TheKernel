# sched_rr_get_interval has a documented unconditional EPERM stub

Local draft only; not submitted. One fixed x86-64 comparison of the same static fixture binary on Linux 7.2.3 and runsc release-20261116.0 (systrap, network disabled). Each target completed 423 cases and all four controls passed. The table lists only the captured differences for this family; no additional probes were performed.

The fixed rows cover negative or missing PIDs, unwritable interval output, and their combinations. These are five observations of the same unsupported call, not recurring permission or ordering defects.

| Captured label | Linux rc / errno | runsc rc / errno |
|---|---:|---:|
| `sched_rr_get_interval:NEGATIVE_PID` | `-1` / EINVAL (22) | `-1` / EPERM (1) |
| `sched_rr_get_interval:MISSING_PID` | `-1` / ESRCH (3) | `-1` / EPERM (1) |
| `sched_rr_get_interval:UNWRITABLE_INTERVAL` | `-1` / EFAULT (14) | `-1` / EPERM (1) |
| `sched_rr_get_interval:NEGATIVE_PID_AND_UNWRITABLE_INTERVAL` | `-1` / EINVAL (22) | `-1` / EPERM (1) |
| `sched_rr_get_interval:MISSING_PID_AND_UNWRITABLE_INTERVAL` | `-1` / ESRCH (3) | `-1` / EPERM (1) |

**Linux source:** The [scheduler helper](https://github.com/gregkh/linux/blob/v7.2.3/kernel/sched/syscalls.c#L1516-L1536) rejects negative PIDs and absent tasks before collecting the interval. The [native syscall](https://github.com/gregkh/linux/blob/v7.2.3/kernel/sched/syscalls.c#L1555-L1565) writes the timespec only after successful lookup.

**runsc source:** The [release syscall table](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L181-L183) installs an unconditional EPERM handler for this call. [ErrorWithEvent](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/syscalls.go#L92-L105) tags that handler as unimplemented and returns the supplied error without consulting syscall arguments. The [official Linux/amd64 compatibility table](https://gvisor.dev/docs/user_guide/compatibility/linux/amd64/) documents this return. The release table does not give a further reason for nonimplementation; no caller credential decision is inferred.

**Demonstrated scope:** The direct API traces confirm the documented limitation, not a new regression in a supported implementation. No external command depended on this result in the captured run.
