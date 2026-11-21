# clock_nanosleep validates the timespec before admitting the clock

Local draft only; not submitted. One fixed x86-64 comparison of the same static fixture binary on Linux 7.2.3 and runsc release-20261116.0 (systrap, network disabled). Each target completed 423 cases and all four controls passed. The table lists only the captured differences for this family; no additional probes were performed.

The fixed rows use an unknown clock ID or CLOCK_MONOTONIC_RAW, either with a readable request, an unreadable request, or an invalid nanoseconds field.

| Captured label | Linux rc / errno | runsc rc / errno |
|---|---:|---:|
| `clock_nanosleep:UNSLEEPABLE_CLOCK` | `-1` / EOPNOTSUPP (95) | `-1` / EINVAL (22) |
| `clock_nanosleep:INVALID_CLOCK_AND_UNREADABLE_SLEEP` | `-1` / EINVAL (22) | `-1` / EFAULT (14) |
| `clock_nanosleep:UNSLEEPABLE_CLOCK_AND_UNREADABLE_SLEEP` | `-1` / EOPNOTSUPP (95) | `-1` / EFAULT (14) |
| `clock_nanosleep:UNSLEEPABLE_CLOCK_AND_INVALID_SLEEP` | `-1` / EOPNOTSUPP (95) | `-1` / EINVAL (22) |

**Linux source:** The [native entry](https://github.com/gregkh/linux/blob/v7.2.3/kernel/time/posix-timers.c#L1383-L1399) rejects unknown clocks with EINVAL and clocks with no sleep method with EOPNOTSUPP before reading the request. [CLOCK_MONOTONIC_RAW](https://github.com/gregkh/linux/blob/v7.2.3/kernel/time/posix-timers.c#L1475-L1478) has no sleep method.

**runsc source:** [ClockNanosleep](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_time.go#L199-L227) imports and validates the request first, then rejects CLOCK_MONOTONIC_RAW in the permitted-clock check with EINVAL rather than distinguishing a known clock without sleep support.

**Demonstrated scope:** The direct caller gets a different failure class, including with a readable zero request for CLOCK_MONOTONIC_RAW. No external command, libc behavior, or alternate-clock fallback was exercised.
