# rt_sigpending ignores the native sigsetsize argument

Local draft only; not submitted. One fixed x86-64 comparison of the same static fixture binary on Linux 7.2.3 and runsc release-20261116.0 (systrap, network disabled). Each target completed 423 cases and all four controls passed. The table lists only the captured differences for this family; no additional probes were performed.

Both rows pass a native output size of 9 bytes, larger than the x86-64 kernel signal set; one uses writable storage and the other unwritable storage.

| Captured label | Linux rc / errno | runsc rc / errno |
|---|---:|---:|
| `rt_sigpending:OVERSIZE_OUTPUT_MASK` | `-1` / EINVAL (22) | `0` / none (0) |
| `rt_sigpending:OVERSIZE_OUTPUT_MASK_AND_UNWRITABLE_MASK` | `-1` / EINVAL (22) | `-1` / EFAULT (14) |

**Linux source:** [Native rt_sigpending](https://github.com/gregkh/linux/blob/v7.2.3/kernel/signal.c#L3400-L3412) rejects an oversized size before gathering or copying the pending mask.

**runsc source:** [RtSigpending](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_signal.go#L298-L303) reads only the output address and copies the pending mask without consuming the size. A writable buffer therefore succeeds; an unwritable buffer fails at copyout.

**Demonstrated scope:** The direct API return differs in both rows. No signal delivery, buffer-content comparison, or higher-level caller impact was demonstrated.
