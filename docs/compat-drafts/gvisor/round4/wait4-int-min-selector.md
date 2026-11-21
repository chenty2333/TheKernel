# wait4 treats INT_MIN as an ordinary negative process-group selector

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

The fixed native wait used PID INT_MIN, WNOHANG, and null output pointers. No wait result or process state was consumed in this observation.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `wait4:MINIMUM_WAIT_PID` | `rc=-1`, ESRCH (`3`) | `rc=-1`, ECHILD (`10`) |

**Source explanation.** Linux checks the minimum 32-bit PID sentinel after options and returns ESRCH before taking its absolute value ([`kernel/exit.c:1888–1900`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/exit.c?h=v7.2.3#n1888)). runsc reads a signed integer into its native handler ([`pkg/sentry/syscalls/linux/sys_thread.go:333–342`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_thread.go#L333-L342)), dispatches it through the normal negative process-group alternative, and propagates the wait result ([`pkg/sentry/syscalls/linux/sys_thread.go:280–318`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_thread.go#L280-L318)). The wait path returns ECHILD when no eligible task exists ([`pkg/sentry/kernel/task_exit.go:1134–1163`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/kernel/task_exit.go#L1134-L1163)), explaining this run.

**Compatibility consequence.** The observed effect is an extreme-selector diagnostic mismatch. No ordinary child-reaping regression was observed or measured.
