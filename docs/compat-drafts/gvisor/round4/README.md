# gVisor release-20261116.0 — Linux 7.2.3 errno comparison

The same frozen x86-64 Linux ELF produced 423 observations in each environment,
and all four nominal controls passed. These are **captured errno results, not
423 independent programs**. The earlier truncated serial copy was not used.

| Accounting | Match | Different | Documented unsupported |
| --- | ---: | ---: | ---: |
| Raw numeric errno (no support exemptions) | 361 | 62 | — |
| After checking the target release source | 361 | 57 | 5 |

All five unsupported observations call `sched_rr_get_interval`: this release
unconditionally returns EPERM; they do not become successes. The 57 differences
include two priority-bound observations from documented partial implementations,
not two more wholly absent syscalls. The frozen comparator recognized documented ENOSYS only. To reproduce the
source-reviewed classification on the same raw captures, select the exact archived gVisor release profile from revision `a10132ae`
(the [current release profile](../../../../abi/linux-x86_64/profiles/gvisor-release-20261116.0.json) additionally includes `cachestat` in the expanded 435-case corpus)
in the [portable comparator](../../../../abi/linux-x86_64/comparison.md).
Only this call's exact constant EPERM can be classified this way. No observed value or Linux expectation was edited.

Each raw difference is assigned to exactly one draft below. A source-backed
difference at the API boundary need not break a stock workload; issues for
which an application-level consequence was not measured say so. Nothing was
submitted to a third party.

| Group / local draft | Observations |
| --- | ---: |
| [clock_nanosleep validates the timespec before admitting the clock](clock-nanosleep-clock-admission.md) | 4 |
| [getdents/getdents64 check a short count before descriptor admission](getdents-count-before-fd.md) | 4 |
| [getdents/getdents64 check output memory before rejecting a non-directory](getdents-output-before-directory.md) | 2 |
| [getrandom accepts conflicting GRND_RANDOM and GRND_INSECURE flags](getrandom-conflicting-flags.md) | 2 |
| [Legacy open/openat report pathname errors for O_CREAT | O_DIRECTORY](legacy-open-create-directory.md) | 8 |
| [Legacy open/creat report bad pathname before fd exhaustion](legacy-open-fd-versus-pathname.md) | 6 |
| [lseek dispatches invalid whence to the file provider](lseek-whence-before-provider.md) | 2 |
| [memfd_create rejects the MFD_NOEXEC_SEAL bit before name or fd admission](memfd-noexec-seal-admission.md) | 3 |
| [pread64/pwrite64 report descriptor absence before a negative offset](positioned-io-negative-offset.md) | 2 |
| [prlimit64 checks the resource selector before input copy and target lookup](prlimit-resource-before-input-target.md) | 2 |
| [rt_sigpending ignores the native sigsetsize argument](rt-sigpending-sigsetsize.md) | 2 |
| [sched_get_priority_min/max stubs accept an invalid policy](sched-priority-bound-stubs.md) | 2 |
| [sched_rr_get_interval has a documented unconditional EPERM stub](sched-rr-get-interval-unimplemented.md) | 5 |
| [sigaltstack accepts invalid new-stack settings and copies old state first](sigaltstack-new-stack-validation.md) | 4 |
| [socketpair runs family/type selection before fd and output errors](socketpair-provider-before-fd-output.md) | 4 |
| [setitimer and timerfd_settime accept a negative interval with zero expiration](timer-negative-interval.md) | 4 |
| [timerfd_settime checks flags and descriptor before importing the new timer](timerfd-settime-input-order.md) | 5 |
| [wait4 treats INT_MIN as an ordinary negative process-group selector](wait4-int-min-selector.md) | 1 |

## Expanded cohort (435 inputs, a separate run)

The same release produced 364 numeric matches and 71 numeric differences.
All three new `getcwd` inputs matched. The nine new `cachestat` inputs hit
the release's [missing native dispatch entry](cachestat-missing-amd64-dispatch.md).
The expanded release profile therefore gives **364 matches, 57 differences and
14 documented unsupported observations** (nine `cachestat`, five
`sched_rr_get_interval`). Both the raw and the profiled comparison still
return a nonzero verdict. Do not sum this cohort with the 423-input one.

The [priority-bounds draft](sched-priority-bound-stubs.md) includes a separate
stock-command consequence: `busybox chrt -m` exits normally on both kernels
but prints different FIFO and RR bounds.

Additional LTP-only observation, outside the 57 errno differences: [unsupported queue notification](mq-notify-known-gap.md).

Additional LTP-only feature gap: [vmsplice on the screened release](vmsplice-release-gap.md).
