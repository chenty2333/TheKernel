# getrandom accepts conflicting GRND_RANDOM and GRND_INSECURE flags

Local draft only; not submitted. Existing x86-64 round-4 capture: native Linux **7.2.3** versus runsc **release-20261116.0** (systrap, no network). The complete comparison had 423 observations, 0 Linux calibration disagreements, and 62 target differences. This draft covers one source-confirmed family, not a new run.

Both fixed calls requested one byte with GRND_RANDOM | GRND_INSECURE; only the output pointer differed.

| Fixture | Linux 7.2.3 | runsc release-20261116.0 |
| --- | --- | --- |
| `getrandom:CONFLICTING_RANDOM_FLAGS` | `rc=-1`, EINVAL (`22`) | `rc=1`, success (`0`) |
| `getrandom:CONFLICTING_RANDOM_FLAGS_AND_UNWRITABLE_RANDOM` | `rc=-1`, EINVAL (`22`) | `rc=-1`, EFAULT (`14`) |

**Source explanation.** Linux validates both set bits as a combination and returns EINVAL before touching the output ([`drivers/char/random.c:1380–1406`](https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/drivers/char/random.c?h=v7.2.3#n1380)). runsc admits each known bit, omits the pair check, then reaches output range validation/copy ([`pkg/sentry/syscalls/linux/sys_random.go:29–64`](https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_random.go#L29-L64)). The accepted writable request reported exactly one byte; the unreadable mapping alternative reported EFAULT.

**Compatibility consequence.** A caller expecting rejection can instead receive a byte or an output-buffer error. No randomness quality or whole-program effect was measured.
