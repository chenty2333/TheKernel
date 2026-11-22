# Asterinas v0.19.0: four missing native query syscalls share the ENOSYS fallback

**Scope: descriptive isolated lane only.** The installed x86-64 v0.19.0
guest produced a raw, paired numeric result for each of the ten inputs
below. All ten returned Linux ABI `ENOSYS` (38), whereas the paired Linux
7.2.3 guest reported the indicated argument or output error. The Asterinas
lane failed its `fd_table` control and is not an admitted official
comparison. These rows are marked `failed-or-unreviewed-prerequisite` in
the isolated diagnostic; they do not increase official coverage or
mismatch counts.

## Shared cause in the release

The [native x86-64 dispatch table][dispatch] does not register
[100 (`times`)][dispatch-times], [148 (`sched_rr_get_interval`)][dispatch-rr],
or [225 (`timer_getoverrun`) and 229 (`clock_getres`)][dispatch-timers].
Each unmatched number takes the [same default `ENOSYS` branch][fallback],
before reaching any syscall-specific validation. This is one dispatch
coverage gap across four syscall numbers, not ten distinct errno-order
defects.

The release does implement [clock snapshots][clock], [POSIX timer
creation][timer-create], [timer setting and remaining-time queries][timer-setting],
[resource-usage accounting][rusage], and [the scheduler-policy
query][scheduler]. Those adjacent implementations do not register the
four missing queries. The observations do not establish missing timer
or scheduler machinery generally.

| Native syscall (number) | Fixed input label | Linux 7.2.3 observed | Asterinas raw observed |
|---|---|---|---|
| `times` (100) | `UNWRITABLE_TMS` | `EFAULT` (14) | `ENOSYS` (38) |
| `sched_rr_get_interval` (148) | `NEGATIVE_PID` | `EINVAL` (22) | `ENOSYS` (38) |
| `sched_rr_get_interval` (148) | `MISSING_PID` | `ESRCH` (3) | `ENOSYS` (38) |
| `sched_rr_get_interval` (148) | `UNWRITABLE_INTERVAL` | `EFAULT` (14) | `ENOSYS` (38) |
| `sched_rr_get_interval` (148) | `NEGATIVE_PID_AND_UNWRITABLE_INTERVAL` | `EINVAL` (22) | `ENOSYS` (38) |
| `sched_rr_get_interval` (148) | `MISSING_PID_AND_UNWRITABLE_INTERVAL` | `ESRCH` (3) | `ENOSYS` (38) |
| `timer_getoverrun` (225) | `MISSING_TIMER` | `EINVAL` (22) | `ENOSYS` (38) |
| `clock_getres` (229) | `INVALID_CLOCK` | `EINVAL` (22) | `ENOSYS` (38) |
| `clock_getres` (229) | `UNWRITABLE_RESOLUTION` | `EFAULT` (14) | `ENOSYS` (38) |
| `clock_getres` (229) | `INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION` | `EINVAL` (22) | `ENOSYS` (38) |

**Possible ordinary consequence.** A caller that reaches one of these
native syscall numbers cannot obtain its clock resolution, round-robin
interval, POSIX timer overrun count, or `times` accounting record through
that entry point. This follows from the tagged dispatch, not an
application measurement. No valid-input result or libc/vDSO fallback was
measured for these four syscalls in this comparison.

## Separate selected-12 cohort: `cachestat` (451)

The [same release's native x86-64 table][dispatch-cachestat] does not
register 451, so `cachestat` takes the [same default `ENOSYS` branch][fallback],
before descriptor, flags, or user-buffer validation. In the separate
`selected-12-asterinas-control-failed` cohort, the Linux 7.2.3 calibration
matched all 12 fixed inputs. Asterinas returned `ENOSYS` (38) on 9/9
`cachestat` inputs; the paired Linux results were four `EBADF`, three
`EFAULT`, and two `EINVAL`. The other 3/3 inputs, all `getcwd`, matched
the Linux results. Asterinas still failed its `fd_table` control, so these
are descriptive raw outcomes only, not official conformance results.
This cohort is counted separately from the ten observations above.

[dispatch]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L188
[dispatch-times]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L278-L281
[dispatch-rr]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L319-L323
[dispatch-timers]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L356-L362
[dispatch-cachestat]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L427-L432
[fallback]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/mod.rs#L317-L337
[clock]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/clock_gettime.rs
[timer-create]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/timer_create.rs
[timer-setting]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/timer_settime.rs
[rusage]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/getrusage.rs
[scheduler]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/sched_getscheduler.rs
