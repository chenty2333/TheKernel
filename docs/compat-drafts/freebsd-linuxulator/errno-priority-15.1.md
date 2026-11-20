# FreeBSD 15.1 Linuxulator: native amd64 errno comparison

Local compatibility draft. This records ordinary interface behavior on one
release; it is not a security finding or an assessment of other Linuxulator
versions, native FreeBSD syscalls, or full Linux ABI coverage.

## Scope and result

The same checked-in [68-observation fixture][fixture] and [bounded fd
setup][setup] ran on Linux 7.2.3 and an official FreeBSD 15.1-RELEASE amd64
guest. The FreeBSD running kernel, installed kernel, and userland all reported
15.1-RELEASE, and `kldstat` listed `linux64.ko`. Both the native and Linuxulator
`/dev/null` were character devices. The static Linux ELF ran as `nobody` with
an initial soft descriptor limit of 28,377. The fixture temporarily limits
only its own process to 32 descriptors and uses `dup` until `EMFILE` for the
full-table cases, then closes those duplicates and restores the limit.

The complete Linux transcript contained all 68 unique numeric observations,
each equal to the model. The complete FreeBSD transcript independently passed
observation-integrity checks and shut down normally; its test exited 1. An
all-label comparison found **37 matches and 31 differences**. Earlier runs
with an unusable configuration disk or interleaved serial output were
excluded. The numbers below are syscall errnos in the **Linux** ABI.

## Shared source explanations

<a id="open-flag-admission"></a>

### Open flag admission — 8 observations

Linux checks `O_CREAT | O_DIRECTORY` in `build_open_flags()` before it
imports the pathname or reserves a descriptor, giving `EINVAL` for all
eight cases.
In FreeBSD, the [flag translation][fb-openflags] forwards both bits to
`kern_openat()` via [the common Linuxulator open adapter][fb-open]. The
[native VFS chooses lookup instead of create for this pair][fb-vn-branch].
It can thus report the [pathname import/empty-name error][fb-namecopy], or
[the directory requirement on a resolved non-directory][fb-notdir], where
Linux stops at flag admission. Both entry points use [that same adapter][fb-open-entries].

Reference: Linux 7.2.3 [flag admission][linux-flags] and
[`do_sys_openat2()`][linux-open].

<a id="descriptor-allocation-order"></a>

### Descriptor allocation order — 6 observations

Linux `do_sys_openat2()` imports the filename first, but its
[`FD_ADD()`][linux-fd-add] reserves the descriptor before consuming the
filename result in `do_file_open()`. With both errors present, Linux reports
`EMFILE`. [Linux `creat()`][linux-creat] uses the same path.
[FreeBSD Linuxulator `creat()`][fb-creat] calls the native open implementation
directly. For all three entry points, [`openatfp()`][fb-openatfp] allocates a
file object but runs vnode open before the [descriptor installation][fb-install].
A copy failure or empty pathname returns before
[`fdalloc()`][fb-fdalloc] can report the limit.

<a id="unknown-clock-error"></a>

### Unknown clock ID — 2 observations

Linux [`clock_getres()`][linux-clock] rejects an unknown clock before output
copy, using `EINVAL`. FreeBSD's [default clock-ID conversion][fb-clock-id]
returns native `ENOTSUP` for the tested unknown positive clock ID, and
[`linux_clock_getres()`][fb-clock] propagates the error before copying the
resolution. The Linux binary observed `EOPNOTSUPP` (95). These observations
do not suggest a different order of checking the output pointer; the
reported errno for the same clock-ID rejection differs.

## Individual ordinary discrepancy drafts

Each entry names one confirmed fixture input. The 16 entries share three
source explanations; they are not 16 independent causes.
`unreadable_name` denotes the fixture’s unreadable pathname pointer;
`writable_output` and `unwritable_output` denote its resolution buffers.

<a id="open-create-directory"></a>

### `open:CREATE_DIRECTORY`

Input: `open("/dev/null", O_CREAT | O_DIRECTORY, 0)`.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `ENOTDIR` (20). [Source explanation](#open-flag-admission).

<a id="open-create-directory-and-full-table"></a>

### `open:CREATE_DIRECTORY_AND_FULL_TABLE`

Input: `open("/dev/null", O_CREAT | O_DIRECTORY, 0)`, with a full descriptor table.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `ENOTDIR` (20). [Source explanation](#open-flag-admission).

<a id="open-create-directory-and-empty-name"></a>

### `open:CREATE_DIRECTORY_AND_EMPTY_NAME`

Input: `open("", O_CREAT | O_DIRECTORY, 0)`.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `ENOENT` (2). [Source explanation](#open-flag-admission).

<a id="open-create-directory-and-unreadable-name"></a>

### `open:CREATE_DIRECTORY_AND_UNREADABLE_NAME`

Input: `open(unreadable_name, O_CREAT | O_DIRECTORY, 0)`.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `EFAULT` (14). [Source explanation](#open-flag-admission).

<a id="openat-create-directory"></a>

### `openat:CREATE_DIRECTORY`

Input: `openat(AT_FDCWD, "/dev/null", O_CREAT | O_DIRECTORY, 0)`.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `ENOTDIR` (20). [Source explanation](#open-flag-admission).

<a id="openat-create-directory-and-full-table"></a>

### `openat:CREATE_DIRECTORY_AND_FULL_TABLE`

Input: `openat(AT_FDCWD, "/dev/null", O_CREAT | O_DIRECTORY, 0)`, with a full descriptor table.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `ENOTDIR` (20). [Source explanation](#open-flag-admission).

<a id="openat-create-directory-and-empty-name"></a>

### `openat:CREATE_DIRECTORY_AND_EMPTY_NAME`

Input: `openat(AT_FDCWD, "", O_CREAT | O_DIRECTORY, 0)`.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `ENOENT` (2). [Source explanation](#open-flag-admission).

<a id="openat-create-directory-and-unreadable-name"></a>

### `openat:CREATE_DIRECTORY_AND_UNREADABLE_NAME`

Input: `openat(AT_FDCWD, unreadable_name, O_CREAT | O_DIRECTORY, 0)`.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `EFAULT` (14). [Source explanation](#open-flag-admission).

<a id="creat-full-table-and-empty-name"></a>

### `creat:FULL_TABLE_AND_EMPTY_NAME`

Input: `creat("", 0)`, with a full descriptor table.
Expected (Linux): `EMFILE` (24).
Observed (Linuxulator): `ENOENT` (2). [Source explanation](#descriptor-allocation-order).

<a id="creat-full-table-and-unreadable-name"></a>

### `creat:FULL_TABLE_AND_UNREADABLE_NAME`

Input: `creat(unreadable_name, 0)`, with a full descriptor table.
Expected (Linux): `EMFILE` (24).
Observed (Linuxulator): `EFAULT` (14). [Source explanation](#descriptor-allocation-order).

<a id="open-full-table-and-empty-name"></a>

### `open:FULL_TABLE_AND_EMPTY_NAME`

Input: `open("", 0, 0)`, with a full descriptor table.
Expected (Linux): `EMFILE` (24).
Observed (Linuxulator): `ENOENT` (2). [Source explanation](#descriptor-allocation-order).

<a id="open-full-table-and-unreadable-name"></a>

### `open:FULL_TABLE_AND_UNREADABLE_NAME`

Input: `open(unreadable_name, 0, 0)`, with a full descriptor table.
Expected (Linux): `EMFILE` (24).
Observed (Linuxulator): `EFAULT` (14). [Source explanation](#descriptor-allocation-order).

<a id="openat-full-table-and-empty-name"></a>

### `openat:FULL_TABLE_AND_EMPTY_NAME`

Input: `openat(AT_FDCWD, "", 0, 0)`, with a full descriptor table.
Expected (Linux): `EMFILE` (24).
Observed (Linuxulator): `ENOENT` (2). [Source explanation](#descriptor-allocation-order).

<a id="openat-full-table-and-unreadable-name"></a>

### `openat:FULL_TABLE_AND_UNREADABLE_NAME`

Input: `openat(AT_FDCWD, unreadable_name, 0, 0)`, with a full descriptor table.
Expected (Linux): `EMFILE` (24).
Observed (Linuxulator): `EFAULT` (14). [Source explanation](#descriptor-allocation-order).

<a id="clock-getres-invalid-clock"></a>

### `clock_getres:INVALID_CLOCK`

Input: `clock_getres(0x7fffffff, writable_output)`.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `EOPNOTSUPP` (95). [Source explanation](#unknown-clock-error).

<a id="clock-getres-invalid-clock-and-unwritable-resolution"></a>

### `clock_getres:INVALID_CLOCK_AND_UNWRITABLE_RESOLUTION`

Input: `clock_getres(0x7fffffff, unwritable_output)`.
Expected (Linux): `EINVAL` (22).
Observed (Linuxulator): `EOPNOTSUPP` (95). [Source explanation](#unknown-clock-error).

## Documented coverage gap: `signalfd` and `signalfd4` — 15 observations

The release's [amd64 dispatch table][fb-dispatch] routes 282 and 289 to
`linux_signalfd` and `linux_signalfd4`, respectively. These are explicit
[DUMMY entries for `signalfd`][fb-signalfd] and
[`signalfd4`][fb-signalfd4]; the [macro returns `ENOSYS`][fb-dummy]. This
is source-documented missing support in the tested release, not 15 separate
errno bugs. Each call below used fd `-1`; unmentioned arguments were the
fixture's valid defaults. FreeBSD returned `ENOSYS` (38) for every listed
input.

| Fixture label suffix | Entry point(s) | Linux 7.2.3 |
|---|---|---|
| `WRONG_SIGNAL_SIZE` | `signalfd`, `signalfd4` | `EINVAL` (22) |
| `UNREADABLE_MASK` | `signalfd`, `signalfd4` | `EFAULT` (14) |
| `FULL_TABLE` | `signalfd`, `signalfd4` | `EMFILE` (24) |
| `WRONG_SIGNAL_SIZE_AND_UNREADABLE_MASK` | `signalfd`, `signalfd4` | `EINVAL` (22) |
| `WRONG_SIGNAL_SIZE_AND_FULL_TABLE` | `signalfd`, `signalfd4` | `EINVAL` (22) |
| `UNREADABLE_MASK_AND_FULL_TABLE` | `signalfd`, `signalfd4` | `EFAULT` (14) |
| `INVALID_FD_FLAGS` | `signalfd4` | `EINVAL` (22) |
| `INVALID_FD_FLAGS_AND_FULL_TABLE` | `signalfd4` | `EINVAL` (22) |
| `UNREADABLE_MASK_AND_INVALID_FD_FLAGS` | `signalfd4` | `EFAULT` (14) |

[fixture]: ../../../tests/guest/portable/errno-priority-differential.c
[setup]: ../../../tests/guest/errno_priority_fixture.h
[fb-openflags]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_file.c#L110-L154
[fb-open]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_file.c#L157-L172
[fb-open-entries]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_file.c#L208-L225
[fb-creat]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_file.c#L99-L107
[fb-vn-branch]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/vfs_vnops.c#L267-L289
[fb-namecopy]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/vfs_lookup.c
[fb-notdir]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/vfs_vnops.c#L444-L449
[fb-openatfp]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/vfs_syscalls.c#L1249-L1268
[fb-install]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/vfs_syscalls.c#L1317-L1335
[fb-fdalloc]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/kern_descrip.c#L2098-L2120
[fb-clock-id]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_time.c#L315-L319
[fb-clock]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_time.c#L646-L656
[fb-dispatch]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/amd64/linux/linux_sysent.c#L299-L306
[fb-signalfd]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/x86/linux/linux_dummy_x86.c#L50
[fb-signalfd4]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_dummy.c#L86
[fb-dummy]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_util.h#L49-L63
[linux-flags]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1200
[linux-open]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1359
[linux-fd-add]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/include/linux/file.h?h=v7.2.3#n233
[linux-creat]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1446
[linux-clock]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/time/posix-timers.c?h=v7.2.3#n1262
