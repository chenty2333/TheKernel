# timerfd_settime checks flags and descriptor before importing the new timer

Local draft only; not submitted. One fixed x86-64 comparison of the same static fixture binary on Linux 7.2.3 and runsc release-20261116.0 (systrap, network disabled). Each target completed 423 cases and all four controls passed. The table lists only the captured differences for this family; no additional probes were performed.

The already executed rows combine an unreadable new timer with invalid flags, a missing descriptor or a non-timer descriptor, or combine a missing descriptor with a negative interval or expiration.

| Captured label | Linux rc / errno | runsc rc / errno |
|---|---:|---:|
| `timerfd_settime:UNREADABLE_NEW_TIMER_AND_INVALID_FD_FLAGS` | `-1` / EFAULT (14) | `-1` / EINVAL (22) |
| `timerfd_settime:UNREADABLE_NEW_TIMER_AND_MISSING_TIMER_FD` | `-1` / EFAULT (14) | `-1` / EBADF (9) |
| `timerfd_settime:UNREADABLE_NEW_TIMER_AND_NON_TIMER_FD` | `-1` / EFAULT (14) | `-1` / EINVAL (22) |
| `timerfd_settime:INVALID_TIMER_INTERVAL_AND_MISSING_TIMER_FD` | `-1` / EINVAL (22) | `-1` / EBADF (9) |
| `timerfd_settime:INVALID_TIMER_EXPIRATION_AND_MISSING_TIMER_FD` | `-1` / EINVAL (22) | `-1` / EBADF (9) |

**Linux source:** The [native wrapper](https://github.com/gregkh/linux/blob/v7.2.3/fs/timerfd.c#L567-L578) imports the new record first. [do_timerfd_settime](https://github.com/gregkh/linux/blob/v7.2.3/fs/timerfd.c#L473-L489) then checks flags and both time fields before looking up the descriptor and testing its type.

**runsc source:** [TimerfdSettime](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_timerfd.go#L70-L98) checks flags, descriptor presence and descriptor type before copying the new record. These earlier returns explain all five rows independently of the separate negative-interval acceptance after a valid timerfd is found.

**Demonstrated scope:** The raw API reports a different input failure when both defects are present. No higher-level recovery behavior was demonstrated.
