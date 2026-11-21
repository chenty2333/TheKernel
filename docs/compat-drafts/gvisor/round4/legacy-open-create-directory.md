# Legacy open/openat report pathname errors for O_CREAT | O_DIRECTORY

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

The ordinary legacy open forms used a conflicting creation flag pair. The existing cases exercised a valid ordinary path, a private full fd table, and the already registered unreadable or empty pathname alternatives.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `open:CREATE_DIRECTORY` | `rc=-1`, EINVAL (`22`) | `rc=-1`, EISDIR (`21`) |
| `open:CREATE_DIRECTORY_AND_FULL_TABLE` | `rc=-1`, EINVAL (`22`) | `rc=-1`, EISDIR (`21`) |
| `open:CREATE_DIRECTORY_AND_UNREADABLE_NAME` | `rc=-1`, EINVAL (`22`) | `rc=-1`, EFAULT (`14`) |
| `open:CREATE_DIRECTORY_AND_EMPTY_NAME` | `rc=-1`, EINVAL (`22`) | `rc=-1`, ENOENT (`2`) |
| `openat:CREATE_DIRECTORY` | `rc=-1`, EINVAL (`22`) | `rc=-1`, EISDIR (`21`) |
| `openat:CREATE_DIRECTORY_AND_FULL_TABLE` | `rc=-1`, EINVAL (`22`) | `rc=-1`, EISDIR (`21`) |
| `openat:CREATE_DIRECTORY_AND_UNREADABLE_NAME` | `rc=-1`, EINVAL (`22`) | `rc=-1`, EFAULT (`14`) |
| `openat:CREATE_DIRECTORY_AND_EMPTY_NAME` | `rc=-1`, EINVAL (`22`) | `rc=-1`, ENOENT (`2`) |

**Source explanation.** Linux rejects the flag pair in [`fs/open.c:1205–1206`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1205) before pathname handling or descriptor reservation ([`fs/open.c:1359–1368`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1359)). runsc routes both entries to the shared open helper ([`pkg/sentry/syscalls/linux/sys_file.go:85–99`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L85-L99) and [`pkg/sentry/syscalls/linux/sys_file.go:202–219`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L202-L219)); the early flag check is in the separate Openat2 entry ([`pkg/sentry/syscalls/linux/sys_file.go:123–140`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L123-L140)). For the ordinary path in this OCI bundle, the [`runsc/cmd/spec.go:137–147`](https://github.com/gvisor/gvisor/blob/release-20261116.0/runsc/cmd/spec.go#L137-L147) tmpfs /dev mount takes [`pkg/sentry/fsimpl/tmpfs/filesystem.go:402–404`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/fsimpl/tmpfs/filesystem.go#L402-L404) and returns EISDIR. Path import or empty-path admission supplies the other two observed errors.

**Compatibility consequence.** These results change the diagnostic of an invalid flag combination. No application regression was measured. These eight labels were also observed in the [earlier 68-observation draft](../release-20261116.0-errno-compat.md); they are not eight new root causes.
