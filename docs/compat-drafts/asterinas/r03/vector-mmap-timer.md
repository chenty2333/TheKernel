# Asterinas v0.19.0 r03: vector I/O, mmap, and timer_create review

This source-only follow-up adjudicates **18** rows previously pending in the
[r03 first-pass note][prior]. It uses the existing root-to-root r03 captures
and frozen C, Linux 7.2.3, and pinned Asterinas v0.19.0 source. No inputs,
captures, or admission decisions changed. All newly adjudicated rows return
errors on both sides. These are observations, not 18 distinct causes.

| New source adjudication | Rows |
|---|---:|
| Tier 2 — vector I/O | 16 |
| Tier 2 — file-backed `mmap` | 1 |
| Tier 1 — `timer_create` for a recognized, non-timer clock | 1 |
| Still pending in this review scope | 0 |

Within the same **943 numeric pairs**, the updated local partition is **755
equal, 8 Tier 1, 64 Tier 2, 72 exact native dispatch gaps, 44 still pending**.
The 44 were outside this follow-up. The other 93 labels did not reach their
target calls, and the strict 3/4-control result remains unchanged.

## Per-row readout

The line numbers are 1-based in **both** root `stdout` streams; all listed
returns have `rc=-1`. For an order row, the two single-condition line numbers
are in Linux-first, Asterinas-first order: at each of those lines both
guests returned the stated error for that condition. The timer case is a
single-condition errno distinction, not an order pair.

| Exact frozen label | Pair line | Linux errno | Asterinas errno | Agreeing single lines | Source |
|---|---:|---|---|---|---|
| `readv:V2_ACCESS_MODE_AND_IOV_COUNT` | 649 | EBADF (9) | EINVAL (22) | 648, 277 | [V1](#v1-access-mode-before-count) |
| `writev:V2_ACCESS_MODE_AND_IOV_COUNT` | 651 | EBADF (9) | EINVAL (22) | 650, 285 | [V1](#v1-access-mode-before-count) |
| `preadv:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | 659 | ESPIPE (29) | EINVAL (22) | 654, 655 | [V2](#v2-pipe-positioned-capability-before-count) |
| `pwritev:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | 667 | ESPIPE (29) | EINVAL (22) | 662, 663 | [V2](#v2-pipe-positioned-capability-before-count) |
| `preadv2:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | 676 | ESPIPE (29) | EINVAL (22) | 670, 671 | [V2](#v2-pipe-positioned-capability-before-count) |
| `preadv2:V2_MISSING_FD_AND_RWF_UNKNOWN` | 677 | EBADF (9) | EOPNOTSUPP (95) | 668, 672 | [V3](#v3-unknown-flags-at-entry-or-in-the-io-path) |
| `preadv2:V2_NEGATIVE_OFFSET_AND_RWF_UNKNOWN` | 678 | EINVAL (22) | EOPNOTSUPP (95) | 669, 672 | [V3](#v3-unknown-flags-at-entry-or-in-the-io-path) |
| `preadv2:V2_IOV_COUNT_AND_RWF_UNKNOWN` | 679 | EINVAL (22) | EOPNOTSUPP (95) | 671, 672 | [V3](#v3-unknown-flags-at-entry-or-in-the-io-path) |
| `preadv2:V2_POSITIONED_CAPABILITY_AND_RWF_UNKNOWN` | 680 | ESPIPE (29) | EOPNOTSUPP (95) | 670, 672 | [V3](#v3-unknown-flags-at-entry-or-in-the-io-path) |
| `pwritev2:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | 690 | ESPIPE (29) | EINVAL (22) | 683, 684 | [V2](#v2-pipe-positioned-capability-before-count) |
| `pwritev2:V2_MISSING_FD_AND_RWF_UNKNOWN` | 691 | EBADF (9) | EOPNOTSUPP (95) | 681, 685 | [V3](#v3-unknown-flags-at-entry-or-in-the-io-path) |
| `pwritev2:V2_NEGATIVE_OFFSET_AND_RWF_UNKNOWN` | 692 | EINVAL (22) | EOPNOTSUPP (95) | 682, 685 | [V3](#v3-unknown-flags-at-entry-or-in-the-io-path) |
| `pwritev2:V2_IOV_COUNT_AND_RWF_UNKNOWN` | 693 | EINVAL (22) | EOPNOTSUPP (95) | 684, 685 | [V3](#v3-unknown-flags-at-entry-or-in-the-io-path) |
| `pwritev2:V2_POSITIONED_CAPABILITY_AND_RWF_UNKNOWN` | 694 | ESPIPE (29) | EOPNOTSUPP (95) | 683, 685 | [V3](#v3-unknown-flags-at-entry-or-in-the-io-path) |
| `pwritev2:V2_ACCESS_MODE_AND_RWF_UNKNOWN` | 695 | EBADF (9) | EOPNOTSUPP (95) | 686, 685 | [V3](#v3-unknown-flags-at-entry-or-in-the-io-path) |
| `pwritev2:V2_ACCESS_MODE_AND_IOV_COUNT` | 696 | EBADF (9) | EINVAL (22) | 686, 684 | [V1](#v1-access-mode-before-count) |
| `mmap:V2_FILE_DESCRIPTOR_AND_ZERO_LENGTH` | 931 | EBADF (9) | EINVAL (22) | 928, 929 | [M](#m-file-backed-mmap-descriptor-versus-length) |
| `timer_create:V2_TIMER_SUPPORT` | 1027 | EOPNOTSUPP (95) | EINVAL (22) | Not an order pair | [T](#t-recognized-clock-without-posix-timer-creation) |

### V1. Access mode before count

Linux checks the descriptor's read or write **open mode** in
[`vfs_readv`][ln-vread] or [`vfs_writev`][ln-vwrite] before importing the
vector. [Its importer][ln-iov] rejects the excessive count if reached.
Asterinas first resolves the descriptor, but [`do_sys_readv`][as-readv] and
[`do_sys_writev`][as-writev] call the [count-checking importer][as-iov]
before invoking [the inode handle's read/write methods][as-mode], which
return `EBADF` for the wrong open mode. With the zero flags and positioned
offset in the frozen `pwritev2` row, [`do_sys_pwritev`][as-pwritev] likewise
imports before the [inode handle's positional write mode check][as-pos-mode].
Thus the later open-mode error is not a missing descriptor on the target.

The actual r03 `readv` fixture uses an open write-only regular file;
the two write rows use an open read-only regular file. The standalone
`readv:TOO_MANY_IOVECS` and `writev:TOO_MANY_IOVECS` instead use an
appropriately opened `/dev/null`. The source pins the same excessive-count
predicate before any I/O provider call; the difference in valid resource
type does not select another count check.

### V2. Pipe positioned capability before count

The frozen single and pair rows use the read end for `preadv*` and write
end for `pwritev*` at a positioned offset. Linux constructs the anonymous
pipe with [`stream_open`][ln-pipe], which [clears the positioned I/O mode
bits][ln-stream]. [`do_preadv`/`do_pwritev`][ln-position] therefore report
`ESPIPE` before reaching the vector importer, including via their
[native v2 wrappers][ln-v2]. Asterinas's [positioned read][as-preadv] and
[positioned write][as-pwritev] helpers import the vector first. Their later
[inode-handle positional path][as-pos-mode] uses [the per-open positional
check][as-pos-cap], which delegates to [the pipe's `ESPIPE` branch][as-pipe].
The underlying pipe behavior agrees in isolation; the difference is when
it can supply the returned error.

### V3. Unknown flags at entry or in the I/O path

For the frozen unknown flag bit, Asterinas's [read][as-preadv2] and
[write][as-pwritev2] v2 wrappers return `EOPNOTSUPP` while decoding flags,
before the positioned helper can report any other condition.
For these rows the [Linux native v2 wrappers][ln-v2] enter their positioned
helpers. [Those helpers][ln-position] report the invalid negative offset
(the frozen value is not the special current-position value), invalid
descriptor, or absent pipe positioned capability before the VFS I/O path.
For a valid positioned descriptor, the VFS layer separately reports
the [wrong write open mode][ln-vwrite] or [excessive count][ln-iov] before
[the iterator applies and validates flags][ln-iter-flags]. The isolated
unknown bit fails with `EOPNOTSUPP` on both sides; the Linux iterator's
[unsupported-bits predicate][ln-rwf] gives that error for the ordinary file
counterpart. This does not adjudicate other flag bits or legacy providers.

### M. File-backed mmap descriptor versus length

The frozen request is file-backed (`MAP_PRIVATE`, not anonymous), with
aligned offset and otherwise unchanged options. After [the x86 offset
alignment check][ln-mmap-x86], Linux [`ksys_mmap_pgoff`][ln-mmap-fd] resolves
the file and returns `EBADF` for the invalid descriptor, before the
[inner zero-length check][ln-mmap-len]. Asterinas's [`do_sys_mmap`][as-mmap]
calls [`check_len`][as-mmap-len] before the file-backed
[descriptor conversion/lookup][as-mmap-fd]. The negative raw descriptor
would yield [`EBADF`][as-raw-fd] if reached. The two single-condition
counterparts agree; this is not a claim about anonymous mappings.

### T. Recognized clock without POSIX timer creation

This fixture supplies `CLOCK_MONOTONIC_RAW`, a valid `SIGEV_NONE` event,
and an ordinary output buffer. Linux [resolves the registered clock][ln-clock]
to a [provider with time and resolution operations but no timer-create hook][ln-raw].
After the wrapper copies the event, [`do_timer_create`][ln-timer] returns
`EOPNOTSUPP` for that missing operation. Asterinas has [native syscall
222 registered][as-timer-entry], accepts `SIGEV_NONE` in [the syscall][as-timer],
and recognizes `CLOCK_MONOTONIC_RAW` in [`ClockId`][as-clock]. Its
[`create_timer_for_clock`][as-timer-provider] does not select that clock
for timer creation and returns `EINVAL` from the default arm. The unrelated
invalid clock-ID row at 1026 gives `EINVAL` on both sides; the already
recorded timer-settime fixtures starting at 1028 required successful
`CLOCK_MONOTONIC` timer construction in setup. This is an errno distinction
for one recognized clock, not missing dispatch or general POSIX timer support.

The frozen C, prerequisites, and the original `linux-root/stdout` and
`asterinas-v0.19.0-root/stdout` are under
`/home/ava/Documents/TheKernel/abi-results/extended-v2/r03/`.

[prior]: README.md
[ln-vread]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n1000
[ln-vwrite]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n1038
[ln-iov]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/lib/iov_iter.c?h=v7.2.3#n1318
[ln-position]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n1121
[ln-v2]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n1183
[ln-pipe]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/pipe.c?h=v7.2.3#n1064
[ln-stream]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1578
[ln-iter-flags]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n813
[ln-rwf]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/include/linux/fs.h?h=v7.2.3#n3427
[ln-mmap-x86]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/arch/x86/kernel/sys_x86_64.c?h=v7.2.3#n82
[ln-mmap-fd]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/mmap.c?h=v7.2.3#n568
[ln-mmap-len]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/mmap.c?h=v7.2.3#n349
[ln-clock]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/time/posix-timers.c?h=v7.2.3#n1524
[ln-raw]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/time/posix-timers.c?h=v7.2.3#n1475
[ln-timer]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/time/posix-timers.c?h=v7.2.3#n466
[as-readv]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/preadv.rs#L126-L158
[as-writev]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/pwritev.rs#L126-L154
[as-preadv]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/preadv.rs#L66-L112
[as-pwritev]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/pwritev.rs#L66-L113
[as-preadv2]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/preadv.rs#L42-L64
[as-pwritev2]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/pwritev.rs#L42-L64
[as-iov]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/util/iovec.rs#L55-L81
[as-mode]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/file/inode_handle.rs#L260-L282
[as-pos-mode]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/file/inode_handle.rs#L306-L320
[as-pos-cap]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/file/inode_handle.rs#L108-L122
[as-pipe]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/pipe/common.rs#L130-L136
[as-mmap]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/mmap.rs#L37-L56
[as-mmap-len]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/mmap.rs#L141-L149
[as-mmap-fd]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/mmap.rs#L115-L118
[as-raw-fd]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/file/file_table.rs#L84-L92
[as-timer-entry]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L352-L357
[as-timer]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/timer_create.rs#L29-L50
[as-clock]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/clock_gettime.rs#L35-L48
[as-timer-provider]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/timer_create.rs#L156-L174
