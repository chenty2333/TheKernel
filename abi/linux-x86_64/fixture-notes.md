# Fixed fixture inputs and limits

The generator reads each bound condition's Linux 7.2.3 `source` (and
`report_at`, where applicable) from `errno.toml`; those are the per-condition
source citations. The C inputs are fixed. No result below is inferred from
successful generation or static source review.

| Fixtures | Why the representative input reaches the cited check |
| --- | --- |
| `sched_get_priority_min/max`, `sched_getattr` | The out-of-range policy selects no switch arm (`kernel/sched/syscalls.c:1469-1514`). Attribute lookup uses size 48 (the first native ABI size) and zero flags. An absent positive PID, a null required pointer, and an unwritable nonnull output exercise separate decisions (`kernel/sched/syscalls.c:1060-1105`). |
| `getcpu`, `getresuid/gid`, `getgroups` | `getcpu` requests only its CPU-word store, so the fixture covers the aggregate EFAULT condition without claiming a store order or separately covering the node store (`kernel/sys.c:2918-2928`). The identity queries use distinct writable words except for the one focused store; equal-errno stores make no priority test (`kernel/sys.c:788-805,877-895`). `getgroups` checks negative capacity before using the actual group count; short capacity and destination faults depend on ambient supplementary groups and are not bound (`kernel/groups.c:161-183`). |
| `timer_getoverrun/delete` | The negative ID is not a live timer. Both calls stop at the common lookup admission; neither arms a timer or deletes an existing timer (`kernel/time/posix-timers.c:76-77,800-804,1067-1078`). |
| `statfs/fstatfs`, `fcntl`, `fsync/fdatasync`, `syncfs` | Filesystem-statistics copyout uses the ordinary current-directory filesystem, while invalid/empty filename and fd fixtures change only the designated argument (`fs/statfs.c:162-163,191-219`). Fcntl dispatch uses a valid ordinary fd; the unknown command runs no supported suboperation (`fs/fcntl.c:451-453,587-605`). Linux's null device provides no fsync operation (`drivers/char/mem.c:647-655`), so this case does not request actual writeback (`fs/sync.c:178-186`). Syncfs is called only with a missing fd (`fs/sync.c:148-165`). |
| `readv/writev` | Open the null device with both directions enabled. The nominal vectors have zero length, including the fully allocated 1025-element array used for the size-ceiling case. The one unreadable descriptor and the one signed-negative length reach descriptor import separately (`lib/iov_iter.c:1275-1319`); their relative order across *different* descriptor slots is not claimed by these inputs. |
| `socket/socketpair`, `pidfd_open` | The default socket type is an ordinary private UNIX stream, without bind, connect, or traffic. The unknown type bit preserves that valid stream type; the invalid masked type is a separate alternative. The pair fixture faults the **first** output word, not both output sites separately. Failed pair creation may already have copied descriptor numbers but the reservations are refunded; cleanup closes the numbers only on successful return (`net/socket.c:1814-1903`). Pidfd uses this process for its valid PID control (`kernel/pid.c:697-716`). |

The standalone harness uses the same observations as the guest protocol, but
it separates collection from verdict. Run it with standard descriptors
open, a readable working directory on an ordinary filesystem, a mounted
`/proc` including `/proc/self/fd`, the null device, and writable temporary
storage. Process-local fixtures may open auto-removed temporary files, make
and remove a private empty directory, allocate a disarmed timer, create a
pipe or reap their own child. The directory is private even if a target
wrongly admits its truncate request. `pread64` uses the pipe's read end,
and `pwrite64` uses its write end: the positioned-access predicate is not
confounded with an unreadable/unwritable descriptor
(`fs/read_write.c:753-803`). FD pressure is bounded to one process with a
soft descriptor limit no greater than 32. Once `dup` reports EMFILE, a
separate bounded `F_GETFD` scan must confirm every slot below that limit,
including the standard descriptors.

`rt_sigtimedwait` does not use an empty wait set as a neutral control.
Before each observation the harness blocks and queues one `SIGUSR1` to its
own thread and checks the pending state; a valid wait set selects that
signal with a zero timeout (`kernel/signal.c:3758-3844`). If the signal number
is already pending, setup fails rather than consuming it. Cleanup discards
only the fixture's pending signal by installing `SIG_IGN`, then restores the
saved action and mask, without another wait (`kernel/signal.c:4313-4378`).
Malformed nanoseconds are positive and at most one second when normalized;
the `getrandom` invalid-bit case retains `GRND_INSECURE` so its control
cannot require entropy readiness.

A resource setup or teardown failure is not a syscall observation and
currently terminates the bare capture; no later case in that capture is
therefore claimed as run. Missing kernel syscall support is not inferred
from such a setup failure.

## Separate nominal controls

The standalone generator can emit a second program that constructs and
verifies four clean controls. It does not read the errno spec or write a
registry in this mode:

```sh
python3 generate_errno.py --controls --output /private/work/errno-controls.c
cd /private/work
cc -std=c11 -O2 -Wall -Wextra -Werror errno-controls.c -o errno-controls
./errno-controls
```

Run in a private, writable working directory with standard descriptors open
and no external sends of the fixture's signal. The controls do not need
root. Temporary files and directories are private to the invocation; in
particular, the file used for the write test is unlinked before any write.

| Control | Evidence the program requires |
| --- | --- |
| `rt_sigtimedwait` | The raw call returns the seeded `SIGUSR1` and consumes it with zero timeout. The harness then independently checks the restored disposition and blocked state for that signal. |
| `fd_table` | All slots below the temporary limit are independently accounted for with `F_GETFD`. The harness closes one fixture-owned descriptor and confirms the hole, then an ordinary `dup` must refill it. It checks restoration of the original limits and slot flags. This tests the table construction, not successful allocation by every syscall using the pressure fixture. |
| `pwrite64` | On an independently identified private regular file, write and reread a single byte by positioned calls while the ordinary file position stays unchanged. Separately confirm writable/readable ends and a one-byte transfer on a private pipe; only this roundtrip uses nonblocking mode. This is not a claim that positioned writes on pipes should succeed. |
| `fchdir` | The raw call selects a private directory and then restores the original directory; independent device/inode checks distinguish both results. The control removes the new directory relative to the saved directory descriptor, even if restoring the working directory fails. |

No other syscall or construction is covered by this control program. It
emits one `ERRNO_CONTROL <label> pass` per verified control. On failure it
reports the failing step on stderr, exits nonzero, and does not emit the
terminal `ERRNO_CONTROLS_COMPLETE` record. Require all four records, the
terminal record, and exit status 0 before crediting a complete control run.
These are not errno observations and do not enter the registry, calibration,
or acceptance counts.

## Cachestat/getcwd follow-up cohort

These are additions to the same generator, not a second probe implementation.
They need a separate Linux-first calibration; generating them does not extend
any already frozen experiment or historical acceptance result.

- **`cachestat` (9 observations):** a missing descriptor, unreadable range,
  nonzero flags, and unwritable result, plus distinguishable two-condition
  combinations. The valid descriptor is the existing private `tmpfile()`
  resource opened for read/write. Run on ordinary, non-hugetlb temporary
  storage; the writable file passes `can_do_cachestat` without credentials or
  permission manipulation. The case-local native range is two 64-bit words,
  offset 0 and length 1, and the result uses the existing writable scratch
  buffer. This selects a bounded empty-file query, not page-cache pressure.
  Linux checks fd, range import, file admission, flags and result copy in that
  order (`mm/filemap.c:4709-4715,4752-4789`). No hugetlb, denied-authority,
  counter-value or allocation-failure coverage is claimed. Equal-errno
  range/result faults do not form a priority observation. Native syscall
  number 451 is pinned from `arch/x86/entry/syscalls/syscall_64.tbl:378`, so
  these new cases do not depend on a newer host libc syscall macro.
- **`getcwd` (3 observations):** a one-byte buffer, an unwritable destination
  with full scratch capacity, and their combination. Every case saves the
  original directory descriptor, creates a fresh private directory, resolves
  its bounded absolute path with `realpath`, and enters it. Setup does not
  call `getcwd` as its own control. The linked, reachable private directory
  avoids inherited deleted/unreachable/overlong cwd conditions. Linux checks
  pathname length, supplied size, then destination access
  (`fs/d_path.c:413-449`), so ERANGE must precede EFAULT in the combination.
  Teardown restores the saved directory and removes only the fixture-owned
  empty directory. Concurrent external directory removal/rename is outside
  this ordinary fixture. Scratch-allocation, unlinked-cwd and long-path
  failure conditions are deliberately not bound.

The combined follow-up has 12 observations. The full default corpus has 435;
removing the `cachestat:` and `getcwd:` labels recovers the original 423
expressions, order and expected values. All added declarations live inside
these cases/resources, so the common header and nominal control program do
not change, and generating an older spec remains reproducible.
