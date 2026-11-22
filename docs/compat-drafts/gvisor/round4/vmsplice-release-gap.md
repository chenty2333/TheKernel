# Local note: vmsplice does not reach argument checking on this release

The x86-64 release-20261116.0 [dispatch entry for vmsplice](https://github.com/google/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L307-L312)
returns a constant ENOSYS. This is a documented feature gap, not three
independently identified defects.

In the screened LTP HIJ cohort, Linux 7.2.3 passed the matched vmsplice
invocations; runsc failed them. The invalid-descriptor and invalid-argument
expectations in vmsplice02 are errno-expressible. The normal transfer
assertions in other invocations concern success and data movement rather
than competing errnos. Do not count all three as separate precedence
findings, or infer the behavior of other splice-family operations.

A pipe producer relying on vmsplice cannot perform the transfer through this
interface; a separate unmodified application exhibiting that consequence was
not identified here. Original records: `continuation/ltp/linux-hij-day17/raw/`
and `continuation/ltp/gvisor-hij-day17/raw/` beneath the permanent round4
results directory. Not submitted.
