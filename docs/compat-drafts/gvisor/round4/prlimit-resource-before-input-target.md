# prlimit64 checks the resource selector before input copy and target lookup

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

The existing calls combined the unsupported resource selector with either a self call and an unreadable nonnull new-limit pointer, or a missing positive PID with no new-limit pointer. Neither call updates a limit.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `prlimit64:UNREADABLE_NEW_RLIMIT_AND_INVALID_RESOURCE` | `rc=-1`, EFAULT (`14`) | `rc=-1`, EINVAL (`22`) |
| `prlimit64:MISSING_PID_AND_INVALID_RESOURCE` | `rc=-1`, ESRCH (`3`) | `rc=-1`, EINVAL (`22`) |

**Source explanation.** Linux first imports a nonnull new-limit value and resolves the target ([`kernel/sys.c:1740–1756`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/sys.c?h=v7.2.3#n1740)). Only eligible requests reach do_prlimit ([`kernel/sys.c:1772–1779`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/sys.c?h=v7.2.3#n1772)), where the resource selector is checked ([`kernel/sys.c:1501–1507`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/sys.c?h=v7.2.3#n1501)). runsc maps that selector and returns EINVAL immediately before either operation ([`pkg/sentry/syscalls/linux/sys_rlimit.go:176–204`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_rlimit.go#L176-L204)).

**Compatibility consequence.** The result can send an errno-driven caller down the unsupported-resource branch rather than the bad pointer or vanished process branch. No limit mutation or application impact was measured.
