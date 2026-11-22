# runsc release-20261116.0: additional ordinary ABI differences in r01

Local draft only; nothing submitted upstream. This is a source check of
existing, accepted x86-64 captures, not a new workload. The comparator used
direct Linux **7.2.3** (`linux-root`) as its numeric reference and the same
frozen probe under **runsc release-20261116.0**. The target guard completed,
all four fixture controls passed, and the profiled output reports zero Linux
calibration disagreements and zero unscored entries.

| Cohort | Observations | Numeric matches | Numeric differences | Profiled differences | Documented unsupported |
| --- | ---: | ---: | ---: | ---: | ---: |
| Entire r01 | 821 | 705 | 116 | 102 | 14 |
| Existing fixtures in this capture | 435 | 364 | 71 | 57 | 14 |
| New V2 fixtures only | 386 | 341 | 45 | 45 | 0 |

The 45 new differences name 23 syscalls. They are not 45 independent defects
or 45 workloads. The 14 profiled exclusions were already in the 435-fixture
cohort; none was recategorized for this draft. See the [earlier drafts](README.md)
for that cohort, not as an additional sample to pool with r01.

Inputs: the original
[`profiled.stdout`](/home/ava/Documents/TheKernel/abi-results/extended-v2/r01/gvisor-release-20261116.0/profiled.stdout)
and frozen [`bindings.json`](/home/ava/Documents/TheKernel/abi-results/extended-v2/r01/freeze/bindings.json).
The labels below are the captured labels. Unless marked `rc=0`, both
sides returned `rc=-1`. `ENOTSUP` and `EOPNOTSUPP` have the same numeric
value (95) here.

## Path operations and timestamps (14 differences)

**Legacy open: flags versus pathname length (2).** Linux rejects the combined
creation/directory flags in [`build_open_flags`][linux-openflags] before
[`do_sys_openat2` imports the filename][linux-openorder]. The release's
[`Open` and `Openat`][gv-open] use [shared `openat`][gv-openpath], which
returns the path-import error first. The explicit combination check in
[`Openat2`][gv-openat2] does not run on these legacy entries.

| Fixture | Linux → runsc |
| --- | --- |
| `open:V2_CREATE_DIR_AND_TOO_LONG` | EINVAL → ENAMETOOLONG |
| `openat:V2_CREATE_DIR_AND_TOO_LONG` | EINVAL → ENAMETOOLONG |

**Rename: parent resolution and flags (4).** Linux [checks rename flags,
then resolves the old parent before the new parent][linux-rename]. runsc
[`renameat`][gv-rename] constructs both path operations first and hands the
flags on to the VFS. The path-operation helper admits a present relative
dirfd as a starting dentry but rejects an absent dirfd at construction
([`path.go`][gv-pathfd]); actual old-parent resolution is later
([`VirtualFilesystem.RenameAt`][gv-vfsrename]). For the two flag rows,
the source establishes that the wrapper does not reject the unknown flag
before the reported pathname failure. These rows do not establish what
would happen with the same flag and two valid paths.

| Fixture | Linux → runsc |
| --- | --- |
| `renameat:V2_OLD_PARENT_NOT_DIR_AND_NEW_PARENT_BAD_FD` | ENOTDIR → EBADF |
| `renameat2:V2_OLD_PARENT_NOT_DIR_AND_NEW_PARENT_BAD_FD` | ENOTDIR → EBADF |
| `renameat2:V2_UNKNOWN_FLAGS_AND_OLD_EMPTY` | EINVAL → ENOENT |
| `renameat2:V2_UNKNOWN_FLAGS_AND_NEW_TOO_LONG` | EINVAL → ENAMETOOLONG |

**Hard link: source lookup versus destination setup (3).** Linux
[`do_linkat`][linux-link] reports source lookup failure before consuming
the destination-creation result; this is not a claim about when Linux
copies either path. The runsc [wrapper][gv-link] imports the new path and
constructs its path operation before [the VFS looks up the old
dentry][gv-vfslink]. The new-name import/dirfd error is therefore already
returned for these fixtures.

| Fixture | Linux → runsc |
| --- | --- |
| `link:V2_SOURCE_MISSING_AND_NEW_TOO_LONG` | ENOENT → ENAMETOOLONG |
| `linkat:V2_SOURCE_MISSING_AND_NEW_TOO_LONG` | ENOENT → ENAMETOOLONG |
| `linkat:V2_SOURCE_NOT_DIR_AND_NEW_PARENT_BAD_FD` | ENOTDIR → EBADF |

**utimensat: pathname errors versus invalid nanoseconds (5).** For these
pathname forms, Linux [reports lookup failure][linux-utimespath] before
[`vfs_utimes` checks the timespec fields][linux-utimesnsec]. This is not a
claim that pathname lookup runs before copying the timespec from userspace.
The runsc [wrapper and timestamp helper][gv-utimens] validate the copied
nanoseconds before calling [its pathname handler][gv-utimespath].

| Fixture | Linux → runsc |
| --- | --- |
| `utimensat:V2_EMPTY_PATH_AND_NSEC` | ENOENT → EINVAL |
| `utimensat:V2_LONG_PATH_AND_NSEC` | ENAMETOOLONG → EINVAL |
| `utimensat:V2_MISSING_COMPONENT_AND_NSEC` | ENOENT → EINVAL |
| `utimensat:V2_DIRFD_AND_NSEC` | EBADF → EINVAL |
| `utimensat:V2_DIRFD_TYPE_AND_NSEC` | ENOTDIR → EINVAL |

## Vectored I/O (11 differences)

Linux checks the applicable [access mode][linux-iovread] ([write path][linux-iovwrite])
or [positioned-I/O capability][linux-piov] before
[`import_iovec` rejects an excessive count][linux-iovcount].
The release's [`readv`][gv-readv], [`writev`][gv-writev], [`preadv` and
`preadv2`][gv-preadv], and [`pwritev` and `pwritev2`][gv-pwritev] get a
file reference, then construct an I/O sequence. The
[`IovecsIOSequence` count check][gv-iovcount]
is before the later [VFS read capabilities][gv-vfsread] or
[write capabilities][gv-vfswrite]. A separate ordering in the positioned
wrappers explains the negative-offset rows: runsc gets the fd before checking
the offset, whereas the [Linux helpers][linux-piov] check it first. For the
`*v2` rows the recorded negative offset is the invalid positioned form,
not the special `-1` current-position route
([native Linux entries][linux-piov-entries]).

| Fixture | Linux → runsc |
| --- | --- |
| `readv:V2_ACCESS_MODE_AND_IOV_COUNT` | EBADF → EINVAL |
| `writev:V2_ACCESS_MODE_AND_IOV_COUNT` | EBADF → EINVAL |
| `preadv:V2_NEGATIVE_OFFSET_AND_MISSING_FD` | EINVAL → EBADF |
| `preadv:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | ESPIPE → EINVAL |
| `pwritev:V2_NEGATIVE_OFFSET_AND_MISSING_FD` | EINVAL → EBADF |
| `pwritev:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | ESPIPE → EINVAL |
| `preadv2:V2_NEGATIVE_OFFSET_AND_MISSING_FD` | EINVAL → EBADF |
| `preadv2:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | ESPIPE → EINVAL |
| `pwritev2:V2_NEGATIVE_OFFSET_AND_MISSING_FD` | EINVAL → EBADF |
| `pwritev2:V2_POSITIONED_CAPABILITY_AND_IOV_COUNT` | ESPIPE → EINVAL |
| `pwritev2:V2_ACCESS_MODE_AND_IOV_COUNT` | EBADF → EINVAL |

## Locking, file ranges and transfer (12 differences)

- **flock (1):** Linux [translates a command before fd lookup][linux-flock].
  The release's [`Flock`][gv-flock] gets the fd before that switch.
- **fadvise64 (1):** Linux's [generic path][linux-fadvise] rejects a negative
  offset. The release [checks length but does not read offset][gv-fadvise],
  and succeeds for the recorded file and advice. This is an observed return
  difference; no cache effect was measured.
- **fallocate (4):** Linux's [generic handler][linux-fallocate] checks range,
  supported mask and mode combination before write-mode admission on the
  resolved file. The release [checks writability before nonzero mode, then
  range][gv-fallocate]. This comparison is with an existing descriptor;
  it does not imply that Linux validates range before descriptor lookup.
- **sync_file_range (3):** Linux [gets the fd][linux-syncfd] before
  [checking flags and range][linux-syncargs] and then
  [checks file type][linux-synctype]. The release
  [validates its range and flags first][gv-syncargs]. The zero-flags pipe
  case follows its [no-sync success branch][gv-syncend] without a matching
  file-type check; success does not show that anything was flushed.
- **sendfile (3):** Linux [checks the input's positioned capability and
  verifies the input range before fetching the output fd][linux-sendfile];
  [`rw_verify_area` reports the recorded negative position][linux-rwverify].
  runsc [validates the output earlier][gv-sendfile-out] and
  [rejects the input pipe by file type before its positioned-capability
  check][gv-sendfile-in]. These are observations on the existing ordinary
  input/output descriptors; no transfer-success or data effect was measured.

| Fixture | Linux → runsc |
| --- | --- |
| `flock:V2_COMMAND_AND_DESCRIPTOR` | EINVAL → EBADF |
| `fadvise64:V2_GENERIC_GEOMETRY` | EINVAL → rc=0 |
| `fallocate:V2_RANGE_AND_MODE_MASK` | EINVAL → EOPNOTSUPP |
| `fallocate:V2_RANGE_AND_WRITE_MODE` | EINVAL → EBADF |
| `fallocate:V2_MODE_MASK_AND_WRITE_MODE` | EOPNOTSUPP → EBADF |
| `fallocate:V2_MODE_COMBINATION_AND_WRITE_MODE` | EOPNOTSUPP → EBADF |
| `sync_file_range:V2_FILE_TYPE` | ESPIPE → rc=0 |
| `sync_file_range:V2_DESCRIPTOR_AND_FLAGS` | EBADF → EINVAL |
| `sync_file_range:V2_DESCRIPTOR_AND_RANGE` | EBADF → EINVAL |
| `sendfile:V2_INPUT_POSITIONED` | ESPIPE → EINVAL |
| `sendfile:V2_INPUT_POSITIONED_AND_OUTPUT_FD` | ESPIPE → EBADF |
| `sendfile:V2_NEGATIVE_POSITION_AND_OUTPUT_FD` | EINVAL → EBADF |

## Scheduler and socket argument admission (8 differences)

- **sched_getaffinity (1):** Linux checks [mask capacity][linux-affinitylen]
  before [looking up the task][linux-affinitytarget]. The release still
  checks alignment early, but [looks up the task before comparing mask
  capacity][gv-affinity]. The recorded zero-capacity request is aligned.
- **connect (1):** Linux [looks up an existing fd and imports its
  address][linux-connectentry], then [checks whether the file is a
  socket][linux-connectfile]. The release [checks the type before importing
  the address][gv-connect]. This row concerns a present non-socket fd, not
  the order for a missing fd.
- **sendmsg/recvmsg (4):** Linux's native entries reject the compatibility
  flag before fd or socket-type admission
  ([send][linux-sendmsg], [receive][linux-recvmsg]).
  runsc [send][gv-sendmsg] and [receive][gv-recvmsg] both look up the fd and
  check its socket type before the supported-flag mask.
- **recvmmsg (2):** Linux [validates the supplied timeout value before
  the fd/socket lookup][linux-recvmmsg]. The release
  [admits the fd/socket first][gv-recvmmsg], then checks the timeout.
  These are value-validation rows, not timeout-expiry measurements.

| Fixture | Linux → runsc |
| --- | --- |
| `sched_getaffinity:V2_CAPACITY_AND_TARGET` | EINVAL → ESRCH |
| `connect:V2_ADDRESS_LENGTH_AND_NOT_SOCKET` | EINVAL → ENOTSOCK |
| `sendmsg:V2_COMPAT_FLAG_AND_BAD_FD` | EINVAL → EBADF |
| `sendmsg:V2_COMPAT_FLAG_AND_NOT_SOCKET` | EINVAL → ENOTSOCK |
| `recvmsg:V2_COMPAT_FLAG_AND_BAD_FD` | EINVAL → EBADF |
| `recvmsg:V2_COMPAT_FLAG_AND_NOT_SOCKET` | EINVAL → ENOTSOCK |
| `recvmmsg:V2_TIMEOUT_VALUE_AND_BAD_FD` | EINVAL → EBADF |
| `recvmmsg:V2_TIMEOUT_VALUE_AND_NOT_SOCKET` | EINVAL → ENOTSOCK |

The source findings explain the recorded errno/return differences at the
ordinary API boundary. They are limited to these fixtures and the pinned
release; no application-level consequence, isolated flag behavior outside
the capture, or broader provider behavior is inferred.

[linux-openflags]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1205
[linux-openorder]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1359
[linux-rename]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/namei.c?h=v7.2.3#n6125
[linux-link]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/namei.c?h=v7.2.3#n5839
[linux-utimespath]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/utimes.c?h=v7.2.3#n94
[linux-utimesnsec]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/utimes.c?h=v7.2.3#n21
[linux-iovread]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n991
[linux-iovwrite]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n1029
[linux-piov]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n1121
[linux-piov-entries]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n1175
[linux-iovcount]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/lib/iov_iter.c?h=v7.2.3#n1316
[linux-flock]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/locks.c?h=v7.2.3#n2298
[linux-fadvise]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/fadvise.c?h=v7.2.3#n41
[linux-fallocate]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n250
[linux-syncfd]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/sync.c?h=v7.2.3#n348
[linux-syncargs]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/sync.c?h=v7.2.3#n232
[linux-synctype]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/sync.c?h=v7.2.3#n267
[linux-sendfile]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n1313
[linux-rwverify]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n461
[linux-affinitylen]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/sched/syscalls.c?h=v7.2.3#n1307
[linux-affinitytarget]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/sched/syscalls.c?h=v7.2.3#n1284
[linux-connectentry]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2141
[linux-connectfile]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2118
[linux-sendmsg]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2753
[linux-recvmsg]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2962
[linux-recvmmsg]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/net/socket.c?h=v7.2.3#n2992
[gv-open]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L84-L99
[gv-openpath]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L202-L213
[gv-openat2]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L134-L141
[gv-rename]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1667-L1709
[gv-pathfd]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/path.go#L48-L82
[gv-vfsrename]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/vfs/vfs.go#L621-L640
[gv-link]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1125-L1172
[gv-vfslink]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/vfs/vfs.go#L366-L375
[gv-utimens]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1581-L1635
[gv-utimespath]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1638-L1657
[gv-readv]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_read_write.go#L66-L89
[gv-writev]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_read_write.go#L310-L334
[gv-preadv]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_read_write.go#L167-L239
[gv-pwritev]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_read_write.go#L410-L483
[gv-iovcount]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/kernel/task_usermem.go#L287-L294
[gv-vfsread]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/vfs/file_description.go#L706-L728
[gv-vfswrite]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/vfs/file_description.go#L739-L760
[gv-flock]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1751-L1782
[gv-fadvise]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1000-L1037
[gv-fallocate]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1712-L1733
[gv-syncargs]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_sync.go#L72-L91
[gv-syncend]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_sync.go#L114-L126
[gv-sendfile-out]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_splice.go#L278-L308
[gv-sendfile-in]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_splice.go#L310-L334
[gv-affinity]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_thread.go#L545-L574
[gv-connect]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_socket.go#L264-L286
[gv-sendmsg]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_socket.go#L979-L1005
[gv-recvmsg]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_socket.go#L626-L652
[gv-recvmmsg]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_socket.go#L693-L720
