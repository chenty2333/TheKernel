# Asterinas v0.19.0: fixed-435 isolated diagnostic continuation

**This is not a conformance result.** The same newly built static programs
ran all 435 frozen blocks and four unchanged controls in separate private
Linux 7.2.3 and installed Asterinas v0.19.0 guests, each with effective UID
0. Linux calibrated 435/435 with 4/4 controls. Asterinas produced a complete
435-case status ledger and passed 3/4 controls; the descriptor-limit control
still failed. Neither the previous 423-case diagnostic nor the selected-12
run is used as calibration or added to these totals.

| Readout on the same 435 inputs | Numeric match | Numeric difference | Source-confirmed unsupported | Blocked, unreviewed, or unexercised |
|---|---:|---:|---:|---:|
| Original strict diagnostic policy | 7 | 0 | Not adjudicated | 373 blocked/unreviewed + 55 unexercised |
| Frozen fixture-prerequisite policy, numeric only | 320 | 60 | Not adjudicated | 55 unexercised |
| Fixture-prerequisite policy, with the release-source adjudication below | 320 | 41 | 19 | 55 unexercised |

The 41 remaining differences are numerical, not 41 confirmed bugs.
The [separate ordinary errno triage](errno-triage-435-v0.19.0.md) separates
five single-condition rows, 24 pure reported-error-order rows and 12 pending
rows without changing this readout. The
[pre-run manifest](../../../abi/diagnostic/prerequisites/fixtures.tsv)
binds all full-table and mixed-error-plus-full-table inputs to the
actual `prepare_fds(1)` call. All 55 of these Asterinas children stopped
with `fd limit not enforced` before executing the syscall under test.
None is recoverable as a non-full-table observation: removing the fill
would alter the fixed input, even if that input also supplies an invalid
flag, descriptor or pointer. The separate non-full-table inputs were run
and compared where qualified. See the [descriptor-limit draft][nofile]
for why this is a platform limit-enforcement gap rather than a generic
FD transport failure.

## Release-source-confirmed missing native dispatch

Each row below returned `-1/ENOSYS` (38) on Asterinas; the Linux column is
the paired observed errno. These are the only differences reclassified
here. The five native numbers are absent from the v0.19.0 dispatch table
in the linked source ranges; they share the [default ENOSYS branch][fallback]
before any syscall-specific argument handling. This does not infer missing
support for adjacent APIs, from `ENOSYS` alone, or on other architectures.

| Native syscall and source | Exact fixed input label | Linux 7.2.3 |
|---|---|---|
| [100 `times`][times] | `times:UNWRITABLE_TMS` | `EFAULT` (14) |
| [148 `sched_rr_get_interval`][rr] | `sched_rr_get_interval:NEGATIVE_PID` | `EINVAL` (22) |
| 148 | `sched_rr_get_interval:MISSING_PID` | `ESRCH` (3) |
| 148 | `sched_rr_get_interval:UNWRITABLE_INTERVAL` | `EFAULT` (14) |
| 148 | `sched_rr_get_interval:NEGATIVE_PID_AND_UNWRITABLE_INTERVAL` | `EINVAL` (22) |
| 148 | `sched_rr_get_interval:MISSING_PID_AND_UNWRITABLE_INTERVAL` | `ESRCH` (3) |
| [225 `timer_getoverrun`][timers] | `timer_getoverrun:MISSING_TIMER` | `EINVAL` (22) |
| [229 `clock_getres`][timers] | `clock_getres:INVALID_CLOCK` | `EINVAL` (22) |
| 229 | `clock_getres:UNWRITABLE_RESOLUTION` | `EFAULT` (14) |
| 229 | `clock_getres:INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION` | `EINVAL` (22) |
| [451 `cachestat`][cache] | `cachestat:MISSING_FD` | `EBADF` (9) |
| 451 | `cachestat:UNREADABLE_CACHE_RANGE` | `EFAULT` (14) |
| 451 | `cachestat:NONZERO_CACHE_FLAGS` | `EINVAL` (22) |
| 451 | `cachestat:UNWRITABLE_CACHESTAT` | `EFAULT` (14) |
| 451 | `cachestat:MISSING_FD_AND_UNREADABLE_CACHE_RANGE` | `EBADF` (9) |
| 451 | `cachestat:MISSING_FD_AND_NONZERO_CACHE_FLAGS` | `EBADF` (9) |
| 451 | `cachestat:MISSING_FD_AND_UNWRITABLE_CACHESTAT` | `EBADF` (9) |
| 451 | `cachestat:UNREADABLE_CACHE_RANGE_AND_NONZERO_CACHE_FLAGS` | `EFAULT` (14) |
| 451 | `cachestat:NONZERO_CACHE_FLAGS_AND_UNWRITABLE_CACHESTAT` | `EINVAL` (22) |

**Ordinary consequence inferred from dispatch:** direct callers cannot
obtain process time accounting, a round-robin interval, POSIX timer overrun
counts, clock resolution, or a file range's cache statistics through these
entries. No valid-input application or libc/vDSO fallback was measured
here. The [earlier missing-dispatch draft][earlier] describes the same
source mechanism on separately denominated runs.

Actual stdout, stderr, status and driver exits for both guests are under
`/home/ava/Documents/TheKernel/abi-results/round4/continuation/asterinas/{linux,target}/results/`.
The Linux calibration and per-row numeric/strict readout are
`linux-calibration.stdout` and `comparison.json` in the parent results
directory.

[nofile]: rlimit-nofile-dup-v0.19.0.md
[earlier]: missing-clock-scheduler-accounting-syscalls-v0.19.0.md
[times]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L278-L281
[rr]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L319-L323
[timers]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L356-L362
[cache]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L427-L432
[fallback]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/mod.rs#L317-L337
