# Legacy open/creat report bad pathname before fd exhaustion

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

Each existing case had a privately verified full descriptor table and either an unreadable or an empty pathname. No system-wide resource pressure was applied.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `creat:FULL_TABLE_AND_UNREADABLE_NAME` | `rc=-1`, EMFILE (`24`) | `rc=-1`, EFAULT (`14`) |
| `creat:FULL_TABLE_AND_EMPTY_NAME` | `rc=-1`, EMFILE (`24`) | `rc=-1`, ENOENT (`2`) |
| `open:FULL_TABLE_AND_UNREADABLE_NAME` | `rc=-1`, EMFILE (`24`) | `rc=-1`, EFAULT (`14`) |
| `open:FULL_TABLE_AND_EMPTY_NAME` | `rc=-1`, EMFILE (`24`) | `rc=-1`, ENOENT (`2`) |
| `openat:FULL_TABLE_AND_UNREADABLE_NAME` | `rc=-1`, EMFILE (`24`) | `rc=-1`, EFAULT (`14`) |
| `openat:FULL_TABLE_AND_EMPTY_NAME` | `rc=-1`, EMFILE (`24`) | `rc=-1`, ENOENT (`2`) |

**Source explanation.** Linux retains the filename result at [`fs/open.c:1359–1368`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1359), then [`include/linux/file.h:195–202`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/include/linux/file.h?h=v7.2.3#n195) reserves a descriptor before [`fs/namei.c:4882–4890`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/namei.c?h=v7.2.3#n4882) can consume a saved pathname failure. This is report order rather than an assertion about when the string is accessed. runsc shares one handler across these three names ([`pkg/sentry/syscalls/linux/sys_file.go:85–99`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L85-L99), [`pkg/sentry/syscalls/linux/sys_file.go:195–225`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L195-L225)); it reports path import and path admission failures before calling NewFDFrom.

**Compatibility consequence.** An errno-directed caller can see a pathname diagnostic instead of its fd-pressure error. No application impact was measured, and full-table-only controls are not failures. The six results repeat the [earlier 68-observation draft](../release-20261116.0-errno-compat.md).
