# runsc release-20261116.0: additional ordinary ABI differences in r02

Local draft only. The same frozen x86-64 probe was already captured on
direct Linux **7.2.3** and on **runsc release-20261116.0**. This note joins
the two captures by exact fixture label and compares the recorded
`(rc, errno)` pairs. Linux calibration matched **1036/1036**; all four
fixture controls passed on both targets. No new workloads were run.

| Disjoint cohorts within r02 | Planned | Numeric matches | Numeric differences | Setup unavailable |
| --- | ---: | ---: | ---: | ---: |
| Original 435 labels | 435 | 364 | 71 | 0 |
| r01 additions, present again in r02 | 386 | 341 | 45 | 0 |
| New labels in r02 only | 215 | 145 | 62 | 8 |
| **Entire r02, raw** | **1036** | **850** | **178** | **8** |

“New” means the exact label is in [r02 bindings][bindings-r02] but not
[r01 bindings][bindings-r01]. The original 435's **57** differences and
**14** documented unsupported observations are the separate accounting
under the [existing release profile](README.md). The **45** differences in
new r01 fixtures have their own [source review](extended-v2-r01.md). Neither
is an additional sample to pool with r02. This supplement does not amend the
release profile or the comparator. The **62** new numeric differences name
17 syscalls; they are not 62 independent defects or application workloads.

Inputs: [Linux stdout][linux-stdout], [runsc stdout][gv-stdout], and the
two frozen binding manifests. An errno name in the tables means `rc=-1`;
success is written as a recorded `(rc, errno)` pair.

## AMD64 dispatch returns ENOSYS (45)

The [native Linux table][linux-table] assigns numbers 452 to `fchmodat2`
and 468 to `file_getattr`. Neither number has an AMD64 dispatch entry in
this runsc release; the [missing-entry handler][gv-table-missing] returns
ENOSYS. In contrast, [the message-queue entries][gv-table-mq] and
[the legacy `sysfs` entry][gv-table-sysfs] are present and explicitly return
ENOSYS. This explains the target return value, not a Linux-side validation
order for any individual fixture. These are still raw differences in this
accounting.

| Syscall | Differences | Linux results (counts) | runsc |
| --- | ---: | --- | --- |
| `fchmodat2` | 17 | EBADF (2), ENOTDIR (2), ENOENT (4), EINVAL (6), ENAMETOOLONG (3) | ENOSYS |
| `file_getattr` | 10 | EINVAL (5), ENOENT (1), ENAMETOOLONG (1), EBADF (1), E2BIG (2) | ENOSYS |
| `mq_getsetattr` | 3 | EBADF (1), EINVAL (2) | ENOSYS |
| `mq_timedsend` | 12 | EBADF (3), EMSGSIZE (1), EINVAL (8) | ENOSYS |
| `sysfs` | 3 | EINVAL (3) | ENOSYS |

Exact new differing suffixes, with `<syscall>:V2_` omitted:

- `fchmodat2`: `DIRFD`, `DIRFD_AND_MISSING_COMPONENT`, `DIRFD_TYPE`,
  `DIRFD_TYPE_AND_MISSING_COMPONENT`, `EMPTY_PATH`, `EMPTY_PATH_AND_DIRFD`,
  `EMPTY_PATH_AND_DIRFD_TYPE`, `FLAGS`, `FLAGS_AND_DIRFD`,
  `FLAGS_AND_DIRFD_TYPE`, `FLAGS_AND_EMPTY_PATH`, `FLAGS_AND_LONG_PATH`,
  `FLAGS_AND_MISSING_COMPONENT`, `LONG_PATH`, `LONG_PATH_AND_DIRFD`,
  `LONG_PATH_AND_DIRFD_TYPE`, `MISSING_COMPONENT`.
- `file_getattr`: `AT_FLAGS`, `AT_FLAGS_AND_RELATIVE_FD`,
  `AT_FLAGS_AND_SIZE_LARGE`, `EMPTY_NAME`, `LONG_NAME`, `RELATIVE_FD`,
  `SIZE_LARGE`, `SIZE_LARGE_AND_EMPTY_NAME`, `SIZE_SMALL`,
  `SIZE_SMALL_AND_LONG_NAME`.
- `mq_getsetattr`: `DESCRIPTOR`, `FLAGS`, `FLAGS_AND_DESCRIPTOR`.
- `mq_timedsend`: `ACCESS_MODE`, `ACCESS_MODE_AND_MESSAGE_SIZE`,
  `DESCRIPTOR`, `MESSAGE_SIZE`, `PRIORITY`, `PRIORITY_AND_ACCESS_MODE`,
  `PRIORITY_AND_DESCRIPTOR`, `PRIORITY_AND_MESSAGE_SIZE`, `TIMEOUT_VALUE`,
  `TIMEOUT_VALUE_AND_ACCESS_MODE`, `TIMEOUT_VALUE_AND_DESCRIPTOR`,
  `TIMEOUT_VALUE_AND_MESSAGE_SIZE`.
- `sysfs`: `COMMAND`, `LONG_NAME`, `UNREGISTERED`.

## Epoll argument checks (6)

Linux [rejects the exclusive/oneshot combination during registration][linux-epctl].
runsc [forwards the add request][gv-epctl] to
[`AddInterest`][gv-epadd], which does not reject the combination for the
fixture's disarmed timerfd. This shows acceptance of the registration, not
equivalence of wakeup behavior.

For the three wait pairs, Linux [checks whether the epoll fd exists
before checking the event count][linux-epfd]; runsc checks the count
first in [the shared wait helper][gv-epwait]. Separately,
[Linux's `epoll_pwait2` entry][linux-epwait2] validates the copied timeout
with [the select timeout helper][linux-timeout] before waiting. runsc
[converts the copied value directly][gv-epwait2] with
[`ToNsec`][gv-tonsec] without validating the nanoseconds field in this
path. That accounts for reaching the empty-epoll wait or the descriptor
check in the two timeout rows. The capture does not measure wait duration.

| Fixture | Linux → runsc |
| --- | --- |
| `epoll_ctl:V2_EXCLUSIVE_ADD` | EINVAL → (0, 0) |
| `epoll_wait:V2_BAD_EPFD_AND_MAXEVENTS` | EBADF → EINVAL |
| `epoll_pwait:V2_BAD_EPFD_AND_MAXEVENTS` | EBADF → EINVAL |
| `epoll_pwait2:V2_BAD_EPFD_AND_MAXEVENTS` | EBADF → EINVAL |
| `epoll_pwait2:V2_TIMEOUT_VALUE` | EINVAL → (0, 0) |
| `epoll_pwait2:V2_TIMEOUT_VALUE_AND_BAD_EPFD` | EINVAL → EBADF |

## Mapping arguments (3)

- **File-backed `mmap`:** The [Linux x86-64 entry][linux-mmap]
  rejects the unaligned byte offset before file lookup. The [runsc
  wrapper][gv-mmap] reaches the invalid fd lookup without an earlier
  offset-alignment check.
- **`madvise`:** The fixture uses `MADV_NORMAL`, an unaligned address
  within its own page, and length zero. [Linux's input-range
  check][linux-madvise] rejects the unaligned address; the [runsc
  `MADV_NORMAL` branch][gv-madvise] returns success without checking it.
- **`mprotect`:** On a single private read/write page, Linux [validates
  the protection bits][linux-mprotect] and rejects the unknown bit.
  The [runsc wrapper][gv-mprotect] projects the known bits into the
  memory-manager arguments and does not pass on this unknown bit.

| Fixture | Linux → runsc |
| --- | --- |
| `mmap:V2_OFFSET_ALIGNMENT_AND_FILE_DESCRIPTOR` | EINVAL → EBADF |
| `madvise:V2_UNALIGNED_START` | EINVAL → (0, 0) |
| `mprotect:V2_UNSUPPORTED_PROTECTION` | EINVAL → (0, 0) |

## Other ordinary IPC and socket argument differences (4)

[Linux's existing-queue path][linux-mq-mode] rejects the reserved access-mode
combination. The [runsc `MqOpen` path][gv-mq-mode] decodes these flags
independently and selects read/write instead of rejecting the combination.
The fixture opens its own pre-created queue.

For `semctl(SETVAL)` with an in-range value but an out-of-range index,
[Linux][linux-sem-index] returns EINVAL while [runsc's `SetVal`][gv-sem-index]
returns ERANGE for that index. For native `sendmmsg`, Linux
[rejects the compat-only flag][linux-sendmmsg] before descriptor lookup;
[runsc][gv-sendmmsg] checks descriptor existence and socket type first.
Neither of the two captured `sendmmsg` pairs sends a message.

| Fixture | Linux → runsc |
| --- | --- |
| `mq_open:V2_ACCESS_MODE` | EINVAL → (6, 0) |
| `semctl:V2_SETVAL_INDEX` | EINVAL → ERANGE |
| `sendmmsg:V2_COMPAT_FLAG_AND_BAD_FD` | EINVAL → EBADF |
| `sendmmsg:V2_COMPAT_FLAG_AND_NOT_SOCKET` | EINVAL → ENOTSOCK |

## Capture only; source attribution pending (4)

| Fixture | Linux → runsc |
| --- | --- |
| `clock_adjtime:V2_ADJUST_SUPPORT` | EOPNOTSUPP → EPERM |
| `clock_adjtime:V2_CLOCK` | EINVAL → EPERM |
| `clock_adjtime:V2_DYNAMIC_DESCRIPTOR` | EINVAL → EPERM |
| `timer_settime:V2_NULL_INPUT` | EINVAL → EFAULT |

## Setup unavailable, not a numeric difference (8)

runsc stdout records `ERRNO_SETUP_ERROR`, not `ERRNO_OBS`, for the eight
new `mq_timedreceive` fixtures. The [prerequisite manifest][prereqs] requires
a pre-seeded message queue for each; the [same frozen setup code][seed]
seeds using `mq_timedsend`. That prerequisite is unavailable in this release
(see the dispatch table above). No return value for the intended receive
call is inferred from the setup. Suffixes with `mq_timedreceive:V2_` omitted:
`ACCESS_MODE`, `ACCESS_MODE_AND_MESSAGE_SIZE`, `DESCRIPTOR`, `MESSAGE_SIZE`,
`TIMEOUT_VALUE`, `TIMEOUT_VALUE_AND_ACCESS_MODE`,
`TIMEOUT_VALUE_AND_DESCRIPTOR`, `TIMEOUT_VALUE_AND_MESSAGE_SIZE`.

[bindings-r02]: /home/ava/Documents/TheKernel/abi-results/extended-v2/r02/freeze/bindings.json
[bindings-r01]: /home/ava/Documents/TheKernel/abi-results/extended-v2/r01/freeze/bindings.json
[linux-stdout]: /home/ava/Documents/TheKernel/abi-results/extended-v2/r02/linux-root/stdout
[gv-stdout]: /home/ava/Documents/TheKernel/abi-results/extended-v2/r02/gvisor-release-20261116.0/stdout
[prereqs]: /home/ava/Documents/TheKernel/abi-results/extended-v2/r02/freeze/prerequisites.tsv
[seed]: /home/ava/Documents/TheKernel/abi-results/extended-v2/r02/freeze/errno-standalone.c
[linux-table]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/arch/x86/entry/syscalls/syscall_64.tbl?h=v7.2.3
[linux-epctl]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/eventpoll.c?h=v7.2.3#n2663
[linux-epfd]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/eventpoll.c?h=v7.2.3#n2805
[linux-epwait2]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/eventpoll.c?h=v7.2.3#n2875
[linux-timeout]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/select.c?h=v7.2.3#n271
[linux-mmap]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/arch/x86/kernel/sys_x86_64.c?h=v7.2.3#n82
[linux-madvise]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/madvise.c?h=v7.2.3#n1843
[linux-mprotect]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/mprotect.c?h=v7.2.3#n862
[linux-mq-mode]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/ipc/mqueue.c?h=v7.2.3#n860
[linux-sem-index]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/ipc/sem.c?h=v7.2.3#n1343
[linux-sendmmsg]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2793
[gv-table-missing]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L376-L398
[gv-table-mq]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L273-L278
[gv-table-sysfs]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L169-L173
[gv-epctl]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_epoll.go#L103-L116
[gv-epadd]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/vfs/epoll.go#L220-L279
[gv-epwait]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_epoll.go#L118-L131
[gv-epwait2]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_epoll.go#L202-L225
[gv-tonsec]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/abi/linux/time.go#L121-L124
[gv-mmap]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_mmap.go#L39-L90
[gv-madvise]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_mmap.go#L194-L216
[gv-mprotect]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_mmap.go#L183-L193
[gv-mq-mode]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_mq.go#L23-L64
[gv-sem-index]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/kernel/semaphore/semaphore.go#L405-L423
[gv-sendmmsg]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_socket.go#L945-L976
