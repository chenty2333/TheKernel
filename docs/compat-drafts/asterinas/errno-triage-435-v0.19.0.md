# Asterinas v0.19.0: ordinary errno triage of the fixed-435 capture

**Local draft; source review of existing data, not a new run or a conformance
result.** This classifies only the 60 numeric differences already recorded in
the [fixed-435 isolated diagnostic](continuation-fixed-435-v0.19.0.md).
Its Linux 7.2.3 side calibrated 435/435 with all four controls. On Asterinas
320 numeric comparisons matched, 60 differed, and 55 did not issue the syscall
because the descriptor-limit fixture failed. The unchanged strict policy was
not satisfied. These counts are not pooled with the 423-case or selected-12
captures.

| Classification | Rows | Rule |
|---|---:|---|
| Tier 1: single condition | 5 | One bad condition gives a different errno or succeeds; the pinned predicate explains the recorded result. |
| Tier 2: pure reported-error order | 24 | Both single-condition counterparts agree; the sources explain which of the two errors is returned first. |
| Tier 3: missing dispatch | 19 | The exact native x86-64 syscall number is absent and the common fallback returns `ENOSYS`. |
| Pending | 12 | A constituent already differs, or the recorded fixture state and examined source cannot identify the decisive path. |

Numbers are Linux ABI errnos. “Success” below is a raw numeric syscall return,
not a judgment about resources, side effects, or application compatibility.
A Tier 2 finding is about **the reported error**, not necessarily about when
the kernel first reads user memory. Each row is one existing observation, not
one distinct defect or a new test to run.

## Tier 1 — single-condition discrepancies

| Exact frozen label | Linux 7.2.3 | Asterinas v0.19.0 | Pinned explanation |
|---|---|---|---|
| `socket:INVALID_SOCKET_BITS` | `EINVAL` (22) | Success, rc=3 | [Linux rejects non-flag bits][ln-sock-flags]; [Asterinas discards unknown flag bits][as-socket]. |
| `socket:INVALID_SOCKET_FAMILY` | `EAFNOSUPPORT` (97) | `EINVAL` (22) | [Linux's family range check][ln-family] returns `EAFNOSUPPORT`; [Asterinas converts the family at entry][as-socket], before provider selection. |
| `socketpair:INVALID_SOCKET_BITS` | `EINVAL` (22) | Success, rc=0 | [Linux rejects unknown bits][ln-pair]; [Asterinas truncates them][as-pair]. |
| `socketpair:INVALID_SOCKET_FAMILY` | `EAFNOSUPPORT` (97) | `EINVAL` (22) | [Linux's family range check][ln-family] and [Asterinas's early family conversion][as-pair] differ for this value. Both Asterinas entry points use the [same family enum][as-family]. |
| `sched_getaffinity:MISALIGNED_AFFINITY_SIZE` | `EINVAL` (22) | Success, rc=0 | [Linux checks alignment of length][ln-affinity]; [Asterinas converts length to whole bitmap words][as-affinity-write] without that alignment check. The fixed length holds no whole word. |

The flag rows do not establish a difference for accepted flags, and the two
family rows are about the frozen out-of-range family, not every unsupported
family.

## Tier 2 — pure reported-error order

The final column identifies shared code explanations, so, for example, the
two memfd rows are not two implementations of the same order difference.

| Exact frozen label | Linux 7.2.3 | Asterinas v0.19.0 | Source group |
|---|---|---|---|
| `memfd_create:INVALID_FD_FLAGS_AND_UNREADABLE_MEMFD_NAME` | `EINVAL` (22) | `EFAULT` (14) | [M](#m-memfd_create) |
| `memfd_create:CONFLICTING_MEMFD_FLAGS_AND_UNREADABLE_MEMFD_NAME` | `EINVAL` (22) | `EFAULT` (14) | [M](#m-memfd_create) |
| `newfstatat:INVALID_STAT_FLAG_AND_UNREADABLE_NAME` | `EINVAL` (22) | `EFAULT` (14) | [S](#s-newfstatat-and-statx) |
| `statx:STATX_RESERVED_MASK_AND_UNREADABLE_NAME` | `EINVAL` (22) | `EFAULT` (14) | [S](#s-newfstatat-and-statx) |
| `statx:STATX_BAD_SYNC_AND_UNREADABLE_NAME` | `EINVAL` (22) | `EFAULT` (14) | [S](#s-newfstatat-and-statx) |
| `statx:INVALID_FD_FLAGS_AND_UNREADABLE_NAME` | `EINVAL` (22) | `EFAULT` (14) | [S](#s-newfstatat-and-statx) |
| `socketpair:UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_TYPE` | `EFAULT` (14) | `EINVAL` (22) | [P](#p-socketpair) |
| `rt_sigaction:UNREADABLE_ACTION_AND_INVALID_SIGNAL` | `EFAULT` (14) | `EINVAL` (22) | [G](#g-signals) |
| `rt_sigprocmask:UNREADABLE_NEW_SIGSET_AND_INVALID_SIGMASK_OPERATION` | `EFAULT` (14) | `EINVAL` (22) | [G](#g-signals) |
| `sigaltstack:INVALID_ALTSTACK_FLAGS_AND_UNWRITABLE_ALTSTACK` | `EINVAL` (22) | `EFAULT` (14) | [G](#g-signals) |
| `sigaltstack:TINY_ALTSTACK_AND_UNWRITABLE_ALTSTACK` | `ENOMEM` (12) | `EFAULT` (14) | [G](#g-signals) |
| `open:CREATE_DIRECTORY_AND_UNREADABLE_NAME` | `EINVAL` (22) | `EFAULT` (14) | [O](#o-open-and-openat) |
| `open:CREATE_DIRECTORY_AND_EMPTY_NAME` | `EINVAL` (22) | `ENOENT` (2) | [O](#o-open-and-openat) |
| `openat:CREATE_DIRECTORY_AND_UNREADABLE_NAME` | `EINVAL` (22) | `EFAULT` (14) | [O](#o-open-and-openat) |
| `openat:CREATE_DIRECTORY_AND_EMPTY_NAME` | `EINVAL` (22) | `ENOENT` (2) | [O](#o-open-and-openat) |
| `lseek:MISSING_FD_AND_INVALID_WHENCE` | `EBADF` (9) | `EINVAL` (22) | [L](#l-lseek) |
| `timerfd_settime:UNREADABLE_NEW_TIMER_AND_INVALID_FD_FLAGS` | `EFAULT` (14) | `EINVAL` (22) | [T](#t-timerfd_settime) |
| `timerfd_settime:UNREADABLE_NEW_TIMER_AND_MISSING_TIMER_FD` | `EFAULT` (14) | `EBADF` (9) | [T](#t-timerfd_settime) |
| `timerfd_settime:UNREADABLE_NEW_TIMER_AND_NON_TIMER_FD` | `EFAULT` (14) | `EINVAL` (22) | [T](#t-timerfd_settime) |
| `timerfd_settime:INVALID_TIMER_INTERVAL_AND_MISSING_TIMER_FD` | `EINVAL` (22) | `EBADF` (9) | [T](#t-timerfd_settime) |
| `timerfd_settime:INVALID_TIMER_EXPIRATION_AND_MISSING_TIMER_FD` | `EINVAL` (22) | `EBADF` (9) | [T](#t-timerfd_settime) |
| `clock_nanosleep:INVALID_CLOCK_AND_UNREADABLE_SLEEP` | `EINVAL` (22) | `EFAULT` (14) | [N](#n-clock_nanosleep) |
| `clock_nanosleep:UNSLEEPABLE_CLOCK_AND_UNREADABLE_SLEEP` | `EOPNOTSUPP` (95) | `EFAULT` (14) | [N](#n-clock_nanosleep) |
| `clock_nanosleep:UNSLEEPABLE_CLOCK_AND_INVALID_SLEEP` | `EOPNOTSUPP` (95) | `EINVAL` (22) | [N](#n-clock_nanosleep) |

### M. memfd_create

[Linux validates the flags before checking the name][ln-memfd].
[Asterinas reads the name before either flag rejection][as-memfd].

### S. newfstatat and statx

For the frozen relative-name forms, Linux may have a filename error
available before it reaches the flags/mask checks. [The flag check in
`vfs_statx`][ln-stat-flags] and the [mask and sync checks in `do_statx`][ln-statx]
return before that filename error is propagated. Asterinas [newfstatat][as-stat]
and [statx][as-statx] propagate the name-read error at entry, ahead of
these predicates.

### P. socketpair

For the already captured invalid **base type** row, [Linux checks the result
buffer before base-type validation][ln-pair-order], while [Asterinas checks
base type first][as-pair]. Both standalone results match. This does not extend
to unknown flags or invalid family; their single-condition differences
exclude those combinations from Tier 2.

### G. Signals

[Linux rt_sigaction][ln-action] reads a supplied action before validating the
signal in the helper; [Asterinas][as-action] converts the signal first.
[Linux rt_sigprocmask][ln-mask] reads the supplied mask before checking the
operation; [Asterinas][as-mask] converts the operation first. For the
alternate-stack rows, [Linux checks the new stack first][ln-alt] and reports
the flags/size error without returning the old stack to userspace.
[Asterinas checks the old-stack output first][as-alt], giving `EFAULT`.

### O. open and openat

[Linux's common flag parser][ln-open-flags] rejects the create-directory
combination before the [pathname stage shared by these entry points][ln-open].
[Asterinas first reads and constructs the pathname][as-open] and only then
[checks the flag combination][as-open-flags]. Its [empty-path policy][as-empty]
also runs before the flag check.

### L. lseek

[Linux looks up the descriptor before checking whence][ln-seek].
[Asterinas parses whence before the descriptor][as-seek].

### T. timerfd_settime

[Linux copies the new time first][ln-timer-copy], and then [checks flags
and time values before the descriptor][ln-timer-check]. [Asterinas checks
flags and the timer descriptor first][as-timer], followed by the copy and
conversion of the time fields. The non-timer row uses the already opened
read-only null descriptor, not a failed timer-setup child.

### N. clock_nanosleep

[Linux resolves clock and sleep support first][ln-sleep]; [Asterinas reads
and validates the requested time first][as-sleep] for the captured rows.
The single unsupported-for-sleep clock agrees; this is not a missing syscall.

## Tier 3 — release-source-confirmed missing dispatch

The [prior table lists each of the 19 exact labels, paired errnos, and pinned
source links](continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch).
They are the same 19 rows here: `times` (1), `sched_rr_get_interval` (5),
`timer_getoverrun` (1), `clock_getres` (3), and `cachestat` (9). No other
entry is reclassified as unsupported. This table does not assert absence of
an adjacent API or a libc/vDSO path.

## Pending — existing differences, no further attribution

| Exact frozen label | Linux 7.2.3 | Asterinas v0.19.0 | Why not promoted |
|---|---|---|---|
| `socket:INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE` | `EAFNOSUPPORT` (97) | `EINVAL` (22) | Family already differs alone. |
| `socketpair:INVALID_SOCKET_BITS_AND_UNWRITABLE_SOCKET_PAIR` | `EINVAL` (22) | `EFAULT` (14) | Unknown bits are accepted alone on the target. |
| `socketpair:UNWRITABLE_SOCKET_PAIR_AND_INVALID_SOCKET_FAMILY` | `EFAULT` (14) | `EINVAL` (22) | Family already differs alone. |
| `socketpair:INVALID_SOCKET_FAMILY_AND_INVALID_SOCKET_TYPE` | `EAFNOSUPPORT` (97) | `EINVAL` (22) | Family already differs alone. |
| `getdents:SHORT_DIRENT_BUFFER` | `EINVAL` (22) | Success, rc=0 | Directory-provider and no-delivered-entry ambiguity. |
| `getdents:UNWRITABLE_DIRENT` | `EFAULT` (14) | Success, rc=0 | Same ambiguity. |
| `getdents:SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT` | `EINVAL` (22) | Success, rc=0 | Same ambiguity; both singles already differ. |
| `getdents64:SHORT_DIRENT_BUFFER` | `EINVAL` (22) | Success, rc=0 | Directory-provider and no-delivered-entry ambiguity. |
| `getdents64:UNWRITABLE_DIRENT` | `EFAULT` (14) | Success, rc=0 | Same ambiguity. |
| `getdents64:SHORT_DIRENT_BUFFER_AND_UNWRITABLE_DIRENT` | `EINVAL` (22) | Success, rc=0 | Same ambiguity; both singles already differ. |
| `sched_getaffinity:MISALIGNED_AFFINITY_SIZE_AND_MISSING_PID` | `EINVAL` (22) | `ESRCH` (3) | Alignment already differs alone. |
| `sched_getaffinity:MISALIGNED_AFFINITY_SIZE_AND_UNWRITABLE_AFFINITY` | `EINVAL` (22) | Success, rc=0 | Alignment already differs alone. |

The Asterinas [directory-entry visitor][as-dents] can signal insufficient
space and reports serialized bytes, but [the directory handle delegates entry
delivery to the filesystem][as-dents-fs]. A zero return does not show whether
a first entry was delivered to that visitor or an error was absorbed below the
syscall. The capture contains no matched successful dirent read of that
directory/provider. It is not evidence that output validation is absent or
that the combined rows isolate a pure order difference.

## Descriptor-table control — 55 not executed

See the [control and release-source draft](rlimit-nofile-dup-v0.19.0.md).
A failed bounded descriptor-fill control is distinct from a target errno.
All rows below were stopped by the same prerequisite; the target did not
issue the named syscall. The original strict-policy exclusion is unchanged.

<details>
<summary>All 55 unexercised labels</summary>

```text
eventfd:FULL_TABLE
eventfd2:FULL_TABLE
eventfd2:INVALID_FD_FLAGS_AND_FULL_TABLE
creat:FULL_TABLE
creat:FULL_TABLE_AND_UNREADABLE_NAME
creat:FULL_TABLE_AND_EMPTY_NAME
memfd_create:FULL_TABLE
memfd_create:INVALID_FD_FLAGS_AND_FULL_TABLE
memfd_create:CONFLICTING_MEMFD_FLAGS_AND_FULL_TABLE
memfd_create:UNREADABLE_MEMFD_NAME_AND_FULL_TABLE
memfd_create:LONG_MEMFD_NAME_AND_FULL_TABLE
socket:FULL_TABLE
socket:INVALID_SOCKET_BITS_AND_FULL_TABLE
socket:INVALID_SOCKET_FAMILY_AND_FULL_TABLE
socket:INVALID_SOCKET_TYPE_AND_FULL_TABLE
socketpair:FULL_TABLE
socketpair:INVALID_SOCKET_BITS_AND_FULL_TABLE
socketpair:FULL_TABLE_AND_UNWRITABLE_SOCKET_PAIR
socketpair:FULL_TABLE_AND_INVALID_SOCKET_FAMILY
socketpair:FULL_TABLE_AND_INVALID_SOCKET_TYPE
epoll_create:FULL_TABLE
epoll_create:NONPOSITIVE_EPOLL_SIZE_AND_FULL_TABLE
epoll_create1:FULL_TABLE
epoll_create1:INVALID_FD_FLAGS_AND_FULL_TABLE
open:FULL_TABLE
open:CREATE_DIRECTORY_AND_FULL_TABLE
open:FULL_TABLE_AND_UNREADABLE_NAME
open:FULL_TABLE_AND_EMPTY_NAME
openat:FULL_TABLE
openat:CREATE_DIRECTORY_AND_FULL_TABLE
openat:FULL_TABLE_AND_UNREADABLE_NAME
openat:FULL_TABLE_AND_EMPTY_NAME
dup:FULL_TABLE
dup:MISSING_SOURCE_FD_AND_FULL_TABLE
pipe:FULL_TABLE
pipe:FULL_TABLE_AND_UNWRITABLE_FD_PAIR
pipe2:FULL_TABLE
pipe2:INVALID_FD_FLAGS_AND_FULL_TABLE
pipe2:FULL_TABLE_AND_UNWRITABLE_FD_PAIR
pidfd_open:FULL_TABLE
pidfd_open:INVALID_FD_FLAGS_AND_FULL_TABLE
pidfd_open:NONPOSITIVE_PID_AND_FULL_TABLE
pidfd_open:MISSING_PID_AND_FULL_TABLE
inotify_init1:FULL_TABLE
inotify_init1:INVALID_FD_FLAGS_AND_FULL_TABLE
signalfd:FULL_TABLE
signalfd:WRONG_SIGNAL_SIZE_AND_FULL_TABLE
signalfd:UNREADABLE_MASK_AND_FULL_TABLE
signalfd4:FULL_TABLE
signalfd4:WRONG_SIGNAL_SIZE_AND_FULL_TABLE
signalfd4:UNREADABLE_MASK_AND_FULL_TABLE
signalfd4:INVALID_FD_FLAGS_AND_FULL_TABLE
timerfd_create:FULL_TIMER_TABLE
timerfd_create:INVALID_FD_FLAGS_AND_FULL_TIMER_TABLE
timerfd_create:INVALID_TIMER_CLOCK_AND_FULL_TIMER_TABLE
```

</details>

[ln-sock-flags]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n1742
[ln-family]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n1580
[ln-pair]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n1821
[ln-pair-order]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n1843
[ln-affinity]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/sched/syscalls.c?h=v7.2.3#n1307
[ln-memfd]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/memfd.c?h=v7.2.3#n505
[ln-stat-flags]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/stat.c?h=v7.2.3#n341
[ln-statx]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/stat.c?h=v7.2.3#n744
[ln-action]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/signal.c?h=v7.2.3#n4639
[ln-mask]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/signal.c?h=v7.2.3#n3328
[ln-alt]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/signal.c?h=v7.2.3#n4456
[ln-open-flags]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1200
[ln-open]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1359
[ln-seek]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n395
[ln-timer-copy]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/timerfd.c?h=v7.2.3#n567
[ln-timer-check]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/timerfd.c?h=v7.2.3#n474
[ln-sleep]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/time/posix-timers.c?h=v7.2.3#n1383
[as-socket]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/socket.rs#L16-L25
[as-pair]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/socketpair.rs#L15-L65
[as-family]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/util/net/addr/family.rs#L17-L116
[as-affinity-write]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/sched_affinity.rs#L95-L129
[as-memfd]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/memfd_create.rs#L11-L46
[as-stat]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/stat.rs#L54-L65
[as-statx]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/statx.rs#L18-L46
[as-action]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/rt_sigaction.rs#L20-L48
[as-mask]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/rt_sigprocmask.rs#L10-L49
[as-alt]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/sigaltstack.rs#L10-L66
[as-open]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/open.rs#L20-L85
[as-open-flags]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/file/file_attr/open_args.rs#L17-L47
[as-empty]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/vfs/path/resolver.rs#L892-L906
[as-seek]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/lseek.rs#L12-L30
[as-timer]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/timerfd_settime.rs#L17-L35
[as-sleep]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/nanosleep.rs#L50-L103
[as-dents]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/getdents64.rs#L96-L109
[as-dents-fs]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/file/inode_handle.rs#L124-L136
