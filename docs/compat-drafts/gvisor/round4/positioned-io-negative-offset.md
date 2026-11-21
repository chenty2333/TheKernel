# pread64/pwrite64 report descriptor absence before a negative offset

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

Both calls used offset −1, fd −1, and a zero-byte length. No data transfer or provider invocation was needed.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `pread64:NEGATIVE_OFFSET_AND_MISSING_FD` | `rc=-1`, EINVAL (`22`) | `rc=-1`, EBADF (`9`) |
| `pwrite64:NEGATIVE_OFFSET_AND_MISSING_FD` | `rc=-1`, EINVAL (`22`) | `rc=-1`, EBADF (`9`) |

**Source explanation.** Linux checks the negative offset before descriptor lookup in both paths ([`fs/read_write.c:753–761`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n753), [`fs/read_write.c:783–791`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n783)). runsc performs the lookup first and only validates the offset afterward ([`pkg/sentry/syscalls/linux/sys_read_write.go:132–147`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_read_write.go#L132-L147), [`pkg/sentry/syscalls/linux/sys_read_write.go:375–390`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_read_write.go#L375-L390)).

**Compatibility consequence.** This changes error attribution between an invalid offset and an invalid descriptor. No valid descriptor read/write behavior or application effect was measured.
