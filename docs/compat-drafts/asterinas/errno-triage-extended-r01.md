# Asterinas v0.19.0: extended-v2 r01 raw errno appendix

**Local draft: transcription of the existing r01 root capture, not new
measurements or a conformance result.** The frozen registry is
`extended-v2/r01/freeze/registry.json`. Compare only the recorded native
`r01/linux-root` (Linux 7.2.3) and `r01/asterinas-v0.19.0-root` streams.
Both record UID/GID/groups `0/0/[0]` for the fixture and controls. Linux
calibrated 821/821 with all four controls. Asterinas has an accepted
**transport**, not accepted construction controls.

| Raw r01 transcription | Count |
|---|---:|
| Frozen ordered labels in each complete stream | 821 |
| Numeric result on both sides | 766 |
| Same errno category, or both successful | 620 |
| Different errno category, including error versus success | 146 |
| Asterinas setup marker; no numeric result to compare | 55 |

The Asterinas standalone exited 1 despite its terminal `ERRNO_COMPLETE`.
The control program exited 1 after `rt_sigtimedwait pass` and `fd_table fail`,
reported `fd limit not enforced`, and emitted no `ERRNO_CONTROLS_COMPLETE`.
The standalone did not reach the later `pwrite64` and `fchdir` controls;
neither has a result here. The capture does not establish the active
descriptor-occupancy table or an exact slot count. The 55 setup markers match
the [previously enumerated full-table-dependent labels][blocked] and have no
target syscall errno. The [prior descriptor-control draft][nofile] explains
the pinned `dup` source; it does not supply the missing full-table results.

**Every r01 numeric row below remains raw-only.** There were no predeclared
per-label r01 prerequisites permitting comparisons after this control
failure. The fixed-435 isolated verdicts do not carry over to r01, even for
equal labels and equal numbers. Tables show the original `rc / errno`
tuples for differences in errno/success category; otherwise successful
descriptor numbers or byte counts were not compared for exact equality.
No cohorts are pooled.

## 60 labels indexed to the prior isolated draft

Each label and its two differing errno numbers also appear in the fixed-435
readout. “Prior” labels describe **that** adjudication (5 single-condition,
24 reported-order, 19 missing-dispatch, 12 pending), not an r01 Tier
assignment. Nothing previously pending was promoted.

| Exact r01 label | Linux rc / errno | Asterinas rc / errno | Earlier source index |
|---|---:|---:|---|
| `memfd_create:INVALID_FD_FLAGS_AND_UNREADABLE_MEMFD_NAME` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `memfd_create:CONFLICTING_MEMFD_FLAGS_AND_UNREADABLE_MEMFD_NAME` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `newfstatat:INVALID_STAT_FLAG_AND_UNREADABLE_NAME` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `statx:STATX_RESERVED_MASK_AND_UNREADABLE_NAME` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `statx:STATX_BAD_SYNC_AND_UNREADABLE_NAME` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `statx:INVALID_FD_FLAGS_AND_UNREADABLE_NAME` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `socket:INVALID_SOCKET_BITS` | `-1 / 22` | `3 / 0` | [Prior single-condition](errno-triage-435-v0.19.0.md#tier-1--single-condition-discrepancies) |
| `socket:INVALID_SOCKET_FAMILY` | `-1 / 97` | `-1 / 22` | [Prior single-condition](errno-triage-435-v0.19.0.md#tier-1--single-condition-discrepancies) |
| `socket:INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE` | `-1 / 97` | `-1 / 22` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `socketpair:INVALID_SOCKET_BITS` | `-1 / 22` | `0 / 0` | [Prior single-condition](errno-triage-435-v0.19.0.md#tier-1--single-condition-discrepancies) |
| `socketpair:INVALID_SOCKET_FAMILY` | `-1 / 97` | `-1 / 22` | [Prior single-condition](errno-triage-435-v0.19.0.md#tier-1--single-condition-discrepancies) |
| `socketpair:INVALID_SOCKET_BITS_AND_UNWRITABLE_SOCKET_PAIR` | `-1 / 22` | `-1 / 14` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `socketpair:UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_FAMILY` | `-1 / 14` | `-1 / 22` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `socketpair:UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_TYPE` | `-1 / 14` | `-1 / 22` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `socketpair:INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE` | `-1 / 97` | `-1 / 22` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `times:UNWRITABLE_TMS` | `-1 / 14` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `timer_getoverrun:MISSING_TIMER` | `-1 / 22` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `clock_getres:INVALID_CLOCK` | `-1 / 22` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `clock_getres:UNWRITABLE_RESOLUTION` | `-1 / 14` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `clock_getres:INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION` | `-1 / 22` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `rt_sigaction:UNREADABLE_ACTION_AND_INVALID_SIGNAL` | `-1 / 14` | `-1 / 22` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `rt_sigprocmask:UNREADABLE_NEW_SIGSET_AND_INVALID_SIGMASK_OPERATION` | `-1 / 14` | `-1 / 22` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `sigaltstack:INVALID_ALTSTACK_FLAGS_AND_UNWRITABLE_ALTSTACK` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `sigaltstack:TINY_ALTSTACK_AND_UNWRITABLE_ALTSTACK` | `-1 / 12` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `open:CREATE_DIRECTORY_AND_UNREADABLE_NAME` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `open:CREATE_DIRECTORY_AND_EMPTY_NAME` | `-1 / 22` | `-1 / 2` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `openat:CREATE_DIRECTORY_AND_UNREADABLE_NAME` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `openat:CREATE_DIRECTORY_AND_EMPTY_NAME` | `-1 / 22` | `-1 / 2` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `getdents:SHORT_DIRENT_BUFFER` | `-1 / 22` | `0 / 0` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `getdents:UNWRITABLE_DIRENT` | `-1 / 14` | `0 / 0` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `getdents:SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT` | `-1 / 22` | `0 / 0` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `getdents64:SHORT_DIRENT_BUFFER` | `-1 / 22` | `0 / 0` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `getdents64:UNWRITABLE_DIRENT` | `-1 / 14` | `0 / 0` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `getdents64:SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT` | `-1 / 22` | `0 / 0` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `lseek:MISSING_FD_AND_INVALID_WHENCE` | `-1 / 9` | `-1 / 22` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `cachestat:MISSING_FD` | `-1 / 9` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `cachestat:UNREADABLE_CACHE_RANGE` | `-1 / 14` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `cachestat:NONZERO_CACHE_FLAGS` | `-1 / 22` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `cachestat:UNWRITABLE_CACHESTAT` | `-1 / 14` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `cachestat:MISSING_FD_AND_UNREADABLE_CACHE_RANGE` | `-1 / 9` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `cachestat:MISSING_FD_AND_NONZERO_CACHE_FLAGS` | `-1 / 9` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `cachestat:MISSING_FD_AND_UNWRITABLE_CACHESTAT` | `-1 / 9` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `cachestat:UNREADABLE_CACHE_RANGE_AND_NONZERO_CACHE_FLAGS` | `-1 / 14` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `cachestat:NONZERO_CACHE_FLAGS_AND_UNWRITABLE_CACHESTAT` | `-1 / 22` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `timerfd_settime:UNREADABLE_NEW_TIMER_AND_INVALID_FD_FLAGS` | `-1 / 14` | `-1 / 22` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `timerfd_settime:UNREADABLE_NEW_TIMER_AND_MISSING_TIMER_FD` | `-1 / 14` | `-1 / 9` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `timerfd_settime:UNREADABLE_NEW_TIMER_AND_NON_TIMER_FD` | `-1 / 14` | `-1 / 22` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `timerfd_settime:INVALID_TIMER_INTERVAL_AND_MISSING_TIMER_FD` | `-1 / 22` | `-1 / 9` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `timerfd_settime:INVALID_TIMER_EXPIRATION_AND_MISSING_TIMER_FD` | `-1 / 22` | `-1 / 9` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `sched_getaffinity:MISALIGNED_AFFINITY_SIZE` | `-1 / 22` | `0 / 0` | [Prior single-condition](errno-triage-435-v0.19.0.md#tier-1--single-condition-discrepancies) |
| `sched_getaffinity:MISALIGNED_AFFINITY_SIZE_AND_MISSING_PID` | `-1 / 22` | `-1 / 3` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `sched_getaffinity:MISALIGNED_AFFINITY_SIZE_AND_UNWRITABLE_AFFINITY` | `-1 / 22` | `0 / 0` | [Prior pending](errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution) |
| `sched_rr_get_interval:NEGATIVE_PID` | `-1 / 22` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `sched_rr_get_interval:MISSING_PID` | `-1 / 3` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `sched_rr_get_interval:UNWRITABLE_INTERVAL` | `-1 / 14` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `sched_rr_get_interval:NEGATIVE_PID_AND_UNWRITABLE_INTERVAL` | `-1 / 22` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `sched_rr_get_interval:MISSING_PID_AND_UNWRITABLE_INTERVAL` | `-1 / 3` | `-1 / 38` | [Prior missing dispatch](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `clock_nanosleep:INVALID_CLOCK_AND_UNREADABLE_SLEEP` | `-1 / 22` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `clock_nanosleep:UNSLEEPABLE_CLOCK_AND_UNREADABLE_SLEEP` | `-1 / 95` | `-1 / 14` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |
| `clock_nanosleep:UNSLEEPABLE_CLOCK_AND_INVALID_SLEEP` | `-1 / 95` | `-1 / 22` | [Prior pure order](errno-triage-435-v0.19.0.md#tier-2--pure-reported-error-order) |


## 86 extended-v2 labels — source classification pending

A link is a source-review pointer, not an adjudication of that r01 row.
The earlier stat/open findings describe pathname-error handling, not proof
for these longer-path pairs. The affinity capacity label is not the earlier
alignment test. The two new clock-resolution labels use the previously
reviewed native entry point, but do not add admitted coverage. The new
`sync_file_range` and `recvmmsg` rows record `ENOSYS`; that alone does not
establish a source classification. All remaining rows state only the
recorded numerical difference.

| Exact r01 label | Linux rc / errno | Asterinas rc / errno | Existing family pointer, if any |
|---|---:|---:|---|
| `newfstatat:V2_PATH_FLAGS_AND_LONG_PATH` | `-1 / 22` | `-1 / 36` | [stat pathname/flags](errno-triage-435-v0.19.0.md#s-newfstatat-and-statx) |
| `statx:V2_PATH_FLAGS_AND_LONG_PATH` | `-1 / 22` | `-1 / 36` | [stat pathname/flags](errno-triage-435-v0.19.0.md#s-newfstatat-and-statx) |
| `statx:V2_RESERVED_MASK_AND_LONG_PATH` | `-1 / 22` | `-1 / 36` | [stat pathname/flags](errno-triage-435-v0.19.0.md#s-newfstatat-and-statx) |
| `statx:V2_SYNC_TYPE_AND_LONG_PATH` | `-1 / 22` | `-1 / 36` | [stat pathname/flags](errno-triage-435-v0.19.0.md#s-newfstatat-and-statx) |
| `open:V2_CREATE_DIR_AND_TOO_LONG` | `-1 / 22` | `-1 / 36` | [open pathname/flags](errno-triage-435-v0.19.0.md#o-open-and-openat) |
| `openat:V2_CREATE_DIR_AND_TOO_LONG` | `-1 / 22` | `-1 / 36` | [open pathname/flags](errno-triage-435-v0.19.0.md#o-open-and-openat) |
| `rename:V2_OLD_EMPTY_AND_NEW_TOO_LONG` | `-1 / 2` | `-1 / 36` | — |
| `renameat:V2_OLD_EMPTY_AND_NEW_TOO_LONG` | `-1 / 2` | `-1 / 36` | — |
| `renameat2:V2_OLD_EMPTY_AND_NEW_TOO_LONG` | `-1 / 2` | `-1 / 36` | — |
| `renameat2:V2_UNKNOWN_FLAGS_AND_NEW_TOO_LONG` | `-1 / 22` | `-1 / 36` | — |
| `link:V2_OLD_EMPTY_AND_NEW_TOO_LONG` | `-1 / 2` | `-1 / 36` | — |
| `link:V2_SOURCE_MISSING_AND_NEW_TOO_LONG` | `-1 / 2` | `-1 / 36` | — |
| `linkat:V2_OLD_EMPTY_AND_NEW_TOO_LONG` | `-1 / 2` | `-1 / 36` | — |
| `linkat:V2_SOURCE_MISSING_AND_NEW_TOO_LONG` | `-1 / 2` | `-1 / 36` | — |
| `linkat:V2_SOURCE_NOT_DIR_AND_NEW_PARENT_BAD_FD` | `-1 / 20` | `-1 / 9` | — |
| `linkat:V2_UNKNOWN_FLAGS_AND_NEW_TOO_LONG` | `-1 / 22` | `-1 / 36` | — |
| `symlink:V2_TARGET_EMPTY_PATH_AND_LONG_PATH` | `-1 / 2` | `-1 / 36` | — |
| `symlinkat:V2_TARGET_EMPTY_PATH_AND_LONG_PATH` | `-1 / 2` | `-1 / 36` | — |
| `readv:V2_ACCESS_MODE_AND_IOV_COUNT` | `-1 / 9` | `-1 / 22` | — |
| `writev:V2_ACCESS_MODE_AND_IOV_COUNT` | `-1 / 9` | `-1 / 22` | — |
| `preadv:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | `-1 / 29` | `-1 / 22` | — |
| `pwritev:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | `-1 / 29` | `-1 / 22` | — |
| `preadv2:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | `-1 / 29` | `-1 / 22` | — |
| `preadv2:V2_MISSING_FD_AND_RWF_UNKNOWN` | `-1 / 9` | `-1 / 95` | — |
| `preadv2:V2_NEGATIVE_OFFSET_AND_RWF_UNKNOWN` | `-1 / 22` | `-1 / 95` | — |
| `preadv2:V2_IOV_COUNT_AND_RWF_UNKNOWN` | `-1 / 22` | `-1 / 95` | — |
| `preadv2:V2_POSITIONED_CAPABILITY_AND_RWF_UNKNOWN` | `-1 / 29` | `-1 / 95` | — |
| `pwritev2:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | `-1 / 29` | `-1 / 22` | — |
| `pwritev2:V2_MISSING_FD_AND_RWF_UNKNOWN` | `-1 / 9` | `-1 / 95` | — |
| `pwritev2:V2_NEGATIVE_OFFSET_AND_RWF_UNKNOWN` | `-1 / 22` | `-1 / 95` | — |
| `pwritev2:V2_IOV_COUNT_AND_RWF_UNKNOWN` | `-1 / 22` | `-1 / 95` | — |
| `pwritev2:V2_POSITIONED_CAPABILITY_AND_RWF_UNKNOWN` | `-1 / 29` | `-1 / 95` | — |
| `pwritev2:V2_ACCESS_MODE_AND_RWF_UNKNOWN` | `-1 / 9` | `-1 / 95` | — |
| `pwritev2:V2_ACCESS_MODE_AND_IOV_COUNT` | `-1 / 9` | `-1 / 22` | — |
| `flock:V2_COMMAND_AND_DESCRIPTOR` | `-1 / 22` | `-1 / 9` | — |
| `fadvise64:V2_GENERIC_PIPE` | `-1 / 29` | `0 / 0` | — |
| `fadvise64:V2_GENERIC_GEOMETRY` | `-1 / 22` | `0 / 0` | — |
| `fadvise64:V2_GENERIC_PIPE_AND_GENERIC_GEOMETRY` | `-1 / 29` | `0 / 0` | — |
| `fadvise64:V2_MISSING_FD_AND_GENERIC_ADVICE` | `-1 / 9` | `-1 / 22` | — |
| `fadvise64:V2_GENERIC_PIPE_AND_GENERIC_ADVICE` | `-1 / 29` | `-1 / 22` | — |
| `fallocate:V2_DESCRIPTOR_AND_RANGE` | `-1 / 9` | `-1 / 22` | — |
| `sync_file_range:V2_DESCRIPTOR` | `-1 / 9` | `-1 / 38` | — |
| `sync_file_range:V2_FLAGS` | `-1 / 22` | `-1 / 38` | — |
| `sync_file_range:V2_RANGE` | `-1 / 22` | `-1 / 38` | — |
| `sync_file_range:V2_FILE_TYPE` | `-1 / 29` | `-1 / 38` | — |
| `sync_file_range:V2_DESCRIPTOR_AND_FLAGS` | `-1 / 9` | `-1 / 38` | — |
| `sync_file_range:V2_DESCRIPTOR_AND_RANGE` | `-1 / 9` | `-1 / 38` | — |
| `sync_file_range:V2_FLAGS_AND_FILE_TYPE` | `-1 / 22` | `-1 / 38` | — |
| `sync_file_range:V2_RANGE_AND_FILE_TYPE` | `-1 / 22` | `-1 / 38` | — |
| `sendfile:V2_INPUT_POSITIONED` | `-1 / 29` | `0 / 0` | — |
| `sendfile:V2_INPUT_POSITIONED_AND_OUTPUT_FD` | `-1 / 29` | `-1 / 9` | — |
| `sendfile:V2_INPUT_FD_AND_NEGATIVE_POSITION` | `-1 / 9` | `-1 / 22` | — |
| `sched_getaffinity:V2_CAPACITY_AND_TARGET` | `-1 / 22` | `-1 / 3` | [affinity length precedent](errno-triage-435-v0.19.0.md#tier-1--single-condition-discrepancies) |
| `clock_getres:V2_CPU_TARGET` | `-1 / 22` | `-1 / 38` | [earlier native dispatch group](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `clock_getres:V2_DYNAMIC_DESCRIPTOR` | `-1 / 22` | `-1 / 38` | [earlier native dispatch group](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch) |
| `bind:V2_BAD_FD_AND_ADDRESS_LENGTH` | `-1 / 9` | `-1 / 22` | — |
| `bind:V2_NOT_SOCKET_AND_ADDRESS_LENGTH` | `-1 / 88` | `-1 / 22` | — |
| `connect:V2_BAD_FD` | `-1 / 9` | `-1 / 97` | — |
| `connect:V2_NOT_SOCKET` | `-1 / 88` | `-1 / 97` | — |
| `connect:V2_BAD_FD_AND_ADDRESS_LENGTH` | `-1 / 9` | `-1 / 22` | — |
| `getsockopt:V2_BAD_FD_AND_SOL_SOCKET_NEGATIVE_LENGTH` | `-1 / 9` | `-1 / 22` | — |
| `getsockopt:V2_NOT_SOCKET_AND_SOL_SOCKET_NEGATIVE_LENGTH` | `-1 / 88` | `-1 / 22` | — |
| `setsockopt:V2_MISSING_PROVIDER` | `-1 / 95` | `-1 / 92` | — |
| `setsockopt:V2_BAD_FD_AND_NEGATIVE_OPTLEN` | `-1 / 9` | `-1 / 22` | — |
| `setsockopt:V2_NOT_SOCKET_AND_NEGATIVE_OPTLEN` | `-1 / 88` | `-1 / 22` | — |
| `sendmsg:V2_COMPAT_FLAG` | `-1 / 22` | `1 / 0` | — |
| `sendmsg:V2_COMPAT_FLAG_AND_BAD_FD` | `-1 / 22` | `-1 / 9` | — |
| `sendmsg:V2_COMPAT_FLAG_AND_NOT_SOCKET` | `-1 / 22` | `-1 / 88` | — |
| `sendmsg:V2_COMPAT_FLAG_AND_IOV_COUNT` | `-1 / 22` | `-1 / 90` | — |
| `recvmsg:V2_COMPAT_FLAG` | `-1 / 22` | `1 / 0` | — |
| `recvmsg:V2_COMPAT_FLAG_AND_BAD_FD` | `-1 / 22` | `-1 / 9` | — |
| `recvmsg:V2_COMPAT_FLAG_AND_NOT_SOCKET` | `-1 / 22` | `-1 / 88` | — |
| `recvmsg:V2_COMPAT_FLAG_AND_IOV_COUNT` | `-1 / 22` | `-1 / 90` | — |
| `recvmmsg:V2_COMPAT_FLAG` | `-1 / 22` | `-1 / 38` | — |
| `recvmmsg:V2_TIMEOUT_VALUE` | `-1 / 22` | `-1 / 38` | — |
| `recvmmsg:V2_BAD_FD` | `-1 / 9` | `-1 / 38` | — |
| `recvmmsg:V2_NOT_SOCKET` | `-1 / 88` | `-1 / 38` | — |
| `recvmmsg:V2_IOV_COUNT` | `-1 / 90` | `-1 / 38` | — |
| `recvmmsg:V2_COMPAT_FLAG_AND_BAD_FD` | `-1 / 22` | `-1 / 38` | — |
| `recvmmsg:V2_COMPAT_FLAG_AND_NOT_SOCKET` | `-1 / 22` | `-1 / 38` | — |
| `recvmmsg:V2_COMPAT_FLAG_AND_IOV_COUNT` | `-1 / 22` | `-1 / 38` | — |
| `recvmmsg:V2_TIMEOUT_VALUE_AND_BAD_FD` | `-1 / 22` | `-1 / 38` | — |
| `recvmmsg:V2_TIMEOUT_VALUE_AND_NOT_SOCKET` | `-1 / 22` | `-1 / 38` | — |
| `recvmmsg:V2_TIMEOUT_VALUE_AND_IOV_COUNT` | `-1 / 22` | `-1 / 38` | — |
| `recvmmsg:V2_BAD_FD_AND_IOV_COUNT` | `-1 / 9` | `-1 / 38` | — |
| `recvmmsg:V2_NOT_SOCKET_AND_IOV_COUNT` | `-1 / 88` | `-1 / 38` | — |

The original streams, statuses, identities and controls remain under the
two named root subdirectories of
`/home/ava/Documents/TheKernel/abi-results/extended-v2/r01/`.
This appendix does not replace them.

[blocked]: errno-triage-435-v0.19.0.md#descriptor-table-control--55-not-executed
[nofile]: rlimit-nofile-dup-v0.19.0.md
