# lseek dispatches invalid whence to the file provider

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

Both calls supplied whence 5 and offset zero, with either /dev/null or a private pipe descriptor.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `lseek:INVALID_WHENCE` | `rc=-1`, EINVAL (`22`) | `rc=0`, success (`0`) |
| `lseek:INVALID_WHENCE_AND_NONSEEKABLE_FD` | `rc=-1`, EINVAL (`22`) | `rc=-1`, ESPIPE (`29`) |

**Source explanation.** Linux checks fd presence first, then rejects whence above SEEK_MAX before it can dispatch to the file or return the normal nonseekable error ([`fs/read_write.c:387–409`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n387)). runsc checks only fd presence before forwarding whence to the VFS provider ([`pkg/sentry/syscalls/linux/sys_read_write.go:541–555`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_read_write.go#L541-L555), [`pkg/sentry/vfs/file_description.go:776–779`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/vfs/file_description.go#L776-L779)). Its /dev/null seek returns zero ([`pkg/sentry/devices/memdev/null.go:85–88`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/devices/memdev/null.go#L85-L88)); its pipe inherits the default nonseekable result ([`pkg/sentry/kernel/pipe/vfs.go:170–174`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/kernel/pipe/vfs.go#L170-L174), [`pkg/sentry/vfs/file_description_impl_util.go:128–132`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/vfs/file_description_impl_util.go#L128-L132)).

**Compatibility consequence.** A bound check or capability probe may see a successful seek or ESPIPE instead of EINVAL. The reported success was for /dev/null; no file-offset change or application regression was measured.
