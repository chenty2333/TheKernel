# getdents/getdents64 check output memory before rejecting a non-directory

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

Both calls used an open /dev/null descriptor and an unwritable output address, with a count large enough for the normal buffer-size check.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `getdents:NOT_DIR_FD_AND_UNWRITABLE_DIRENT` | `rc=-1`, ENOTDIR (`20`) | `rc=-1`, EFAULT (`14`) |
| `getdents64:NOT_DIR_FD_AND_UNWRITABLE_DIRENT` | `rc=-1`, ENOTDIR (`20`) | `rc=-1`, EFAULT (`14`) |

**Source explanation.** Linux enters iterate_dir and returns ENOTDIR if the file cannot iterate before either dirent callback can write anything ([`fs/readdir.c:87–95`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/readdir.c?h=v7.2.3#n87), [`fs/readdir.c:316–321`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/readdir.c?h=v7.2.3#n316), [`fs/readdir.c:396–401`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/readdir.c?h=v7.2.3#n396)). runsc checks that the buffer has a memory mapping before invoking IterDirents ([`pkg/sentry/syscalls/linux/sys_getdents.go:52–68`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_getdents.go#L52-L68)). Its /dev/null uses the default file implementation ([`pkg/sentry/devices/memdev/null.go:50–58`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/devices/memdev/null.go#L50-L58)), whose iterator reports ENOTDIR ([`pkg/sentry/vfs/file_description_impl_util.go:121–126`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/vfs/file_description_impl_util.go#L121-L126)). The preflight returns earlier for the recorded invalid address.

**Compatibility consequence.** A caller can see an output-buffer error for a descriptor that cannot enumerate a directory. No effect on valid directory enumeration or whole-program behavior was measured.
