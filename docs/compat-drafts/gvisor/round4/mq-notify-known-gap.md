# Local compatibility note: POSIX message queue notification

**Target:** x86-64 runsc release-20261116.0. Not filed. This is an already
documented unsupported operation, not a newly established implementation bug.

LTP 20260529's unchanged `mq_notify01` passed on Linux 7.2.3 and TheKernel.
In the matched unprivileged runsc guest its seven registration variants
returned ENOSYS. These are one missing operation, not seven separate defects.
The [tagged x86 dispatch table](https://github.com/google/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L272-L278)
handles queue creation and unlink separately but assigns a fixed ENOSYS to
notification. This does not show that every message queue operation fails.

**User-visible consequence:** a program that depends on POSIX queue arrival
notifications cannot register its callback even after opening the queue.
No independent stock application depending on this registration was measured
here; the observed program is the unmodified LTP binary.

The reference and runsc case streams, actual exits, VM consoles and joined
results are under
`/home/ava/Documents/TheKernel/abi-results/round4/continuation/ltp-ipc-l-day17/`.
This group is outside the 57 numerical mismatches of the frozen 435-input corpus.
