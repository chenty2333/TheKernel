# memfd_create rejects the MFD_NOEXEC_SEAL bit before name or fd admission

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

All three fixed calls selected MFD_NOEXEC_SEAL (8), not an unknown-flags test. The unreadable name and full fd table were case-local conditions.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `memfd_create:UNREADABLE_MEMFD_NAME` | `rc=-1`, EFAULT (`14`) | `rc=-1`, EINVAL (`22`) |
| `memfd_create:FULL_TABLE` | `rc=-1`, EMFILE (`24`) | `rc=-1`, EINVAL (`22`) |
| `memfd_create:UNREADABLE_MEMFD_NAME_AND_FULL_TABLE` | `rc=-1`, EFAULT (`14`) | `rc=-1`, EINVAL (`22`) |

**Source explanation.** Linux includes this bit in its supported mask ([`mm/memfd.c:338–344`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/memfd.c?h=v7.2.3#n338), [`mm/memfd.c:409–427`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/memfd.c?h=v7.2.3#n409)); after flag admission it copies the name, then reserves the fd ([`mm/memfd.c:442–446`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/memfd.c?h=v7.2.3#n442) and [`mm/memfd.c:505–523`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/memfd.c?h=v7.2.3#n505)). This runsc release admits only MFD_CLOEXEC and MFD_ALLOW_SEALING and returns EINVAL for other bits before copying the name ([`pkg/sentry/syscalls/linux/sys_file.go:1787–1810`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1787-L1810)). This is a flag-support difference, not evidence of an independent filename/fd priority difference for supported flags.

**Compatibility consequence.** A program requesting the nonexecutable memfd option can see unsupported-flag EINVAL rather than the later errors in the table. A fully valid creation call with this bit and application impact were not measured. The comparator did not classify these rows as documented-unsupported.
