# setitimer and timerfd_settime accept a negative interval with zero expiration

Local draft only; not submitted. One fixed x86-64 comparison of the same static fixture binary on Linux 7.2.3 and runsc release-20261116.0 (systrap, network disabled). Each target completed 423 cases and all four controls passed. The table lists only the captured differences for this family; no additional probes were performed.

Despite the setitimer fixture name, both APIs receive a negative interval in the first struct field and a zero initial expiration. The paired fixtures also pass unwritable old-value storage.

| Captured label | Linux rc / errno | runsc rc / errno |
|---|---:|---:|
| `setitimer:INVALID_ITIMER_VALUE` | `-1` / EINVAL (22) | `0` / none (0) |
| `setitimer:INVALID_ITIMER_VALUE_AND_UNWRITABLE_OLD_ITIMER` | `-1` / EINVAL (22) | `-1` / EFAULT (14) |
| `timerfd_settime:INVALID_TIMER_INTERVAL` | `-1` / EINVAL (22) | `0` / none (0) |
| `timerfd_settime:INVALID_TIMER_INTERVAL_AND_UNWRITABLE_TIMER` | `-1` / EINVAL (22) | `-1` / EFAULT (14) |

**Linux source:** The [setitimer import](https://github.com/gregkh/linux/blob/v7.2.3/kernel/time/itimer.c#L332-L360) rejects either invalid timeval before changing the timer or copying the old value. [timerfd input validation](https://github.com/gregkh/linux/blob/v7.2.3/fs/timerfd.c#L473-L482) similarly rejects an invalid itimerspec before timer setup; the [native wrapper](https://github.com/gregkh/linux/blob/v7.2.3/fs/timerfd.c#L567-L582) only attempts old-value copyout after that setup succeeds.

**runsc source:** The [setitimer wrapper](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_timer.go#L61-L80) delegates to [Task.Setitimer](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/kernel/task_acct.go#L63-L92), which converts the two timevals to durations without validating the fields. The [timerfd wrapper](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_timerfd.go#L95-L118) likewise uses [duration conversion](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/ktime/ktime.go#L327-L335). Both reach [SettingFromSpecAt](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/ktime/ktime.go#L289-L308), which checks the initial value but accepts the negative period in the zero-value branch. Both wrappers can then report the old-value copyout fault instead.

**Demonstrated scope:** The raw APIs show a success or a late copyout error instead of the input rejection. Timer state, later expiration, and effects on a higher-level application were not measured.
