# getdents/getdents64 check a short count before descriptor admission

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

The existing tests supplied a count of one byte and either a missing descriptor or an open non-directory descriptor. A writable result pointer was supplied, so buffer accessibility was not the competing failure.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `getdents:MISSING_FD_AND_SHORT_DIRENT_BUFFER` | `rc=-1`, EBADF (`9`) | `rc=-1`, EINVAL (`22`) |
| `getdents:NOT_DIR_FD_AND_SHORT_DIRENT_BUFFER` | `rc=-1`, ENOTDIR (`20`) | `rc=-1`, EINVAL (`22`) |
| `getdents64:MISSING_FD_AND_SHORT_DIRENT_BUFFER` | `rc=-1`, EBADF (`9`) | `rc=-1`, EINVAL (`22`) |
| `getdents64:NOT_DIR_FD_AND_SHORT_DIRENT_BUFFER` | `rc=-1`, ENOTDIR (`20`) | `rc=-1`, EINVAL (`22`) |

**Source explanation.** Linux performs fd lookup and directory-iterator admission first ([`fs/readdir.c:316–321`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/readdir.c?h=v7.2.3#n316), [`fs/readdir.c:396–401`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/readdir.c?h=v7.2.3#n396), [`fs/readdir.c:87–95`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/readdir.c?h=v7.2.3#n87)). Record size is checked only by the active iterator callback ([`fs/readdir.c:273–275`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/readdir.c?h=v7.2.3#n273), [`fs/readdir.c:357–359`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/readdir.c?h=v7.2.3#n357)). runsc sends both native forms to one helper and rejects the small raw count before even looking up the fd ([`pkg/sentry/syscalls/linux/sys_getdents.go:29–56`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_getdents.go#L29-L56)).

**Compatibility consequence.** A caller can see a buffer-size diagnostic instead of EBADF or ENOTDIR. No whole-program impact was measured. This is distinct from the separate output-memory preflight difference.
