# sigaltstack accepts invalid new-stack settings and copies old state first

Local draft only; not submitted. One fixed x86-64 comparison of the same static fixture binary on Linux 7.2.3 and runsc release-20261116.0 (systrap, network disabled). Each target completed 423 cases and all four controls passed. The table lists only the captured differences for this family; no additional probes were performed.

The fixed rows pass either an unrecognized flag (4) or a one-byte enabled alternate stack, with and without unwritable old-stack output.

| Captured label | Linux rc / errno | runsc rc / errno |
|---|---:|---:|
| `sigaltstack:INVALID_ALTSTACK_FLAGS` | `-1` / EINVAL (22) | `0` / none (0) |
| `sigaltstack:TINY_ALTSTACK` | `-1` / ENOMEM (12) | `0` / none (0) |
| `sigaltstack:INVALID_ALTSTACK_FLAGS_AND_UNWRITABLE_ALTSTACK` | `-1` / EINVAL (22) | `-1` / EFAULT (14) |
| `sigaltstack:TINY_ALTSTACK_AND_UNWRITABLE_ALTSTACK` | `-1` / ENOMEM (12) | `-1` / EFAULT (14) |

**Linux source:** [do_sigaltstack](https://github.com/gregkh/linux/blob/v7.2.3/kernel/signal.c#L4413-L4445) validates the new mode and enabled-stack size. The [native wrapper](https://github.com/gregkh/linux/blob/v7.2.3/kernel/signal.c#L4456-L4467) copies the old state out only if that operation succeeds.

**runsc source:** [Task.SigaltStack](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/kernel/task_signals.go#L865-L889) copies the old state out before fetching a new stack. With no old-output fault, [SetSignalStack](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/kernel/task_signals.go#L903-L919) handles the disable bit but neither rejects the unrecognized flag nor checks the minimum size. Thus accepting bad parameters and reporting an earlier copyout fault are distinct behaviors within this family.

**Demonstrated scope:** The direct ABI result differs; no signal was delivered on the supplied stack for this finding, and no downstream behavior was established.
