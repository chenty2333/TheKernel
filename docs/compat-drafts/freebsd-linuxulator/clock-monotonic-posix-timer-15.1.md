# FreeBSD 15.1 Linuxulator: `timer_create(CLOCK_MONOTONIC)` uses an unregistered clock

**Captured.** On 15.1-RELEASE amd64 (`linux64.ko`, uid 65534), the fixed
fixture stopped at `ERRNO_SETUP_ERROR timer_gettime:UNWRITABLE_TIMER_SETTING`.
Its prerequisite was the raw Linux `timer_create(CLOCK_MONOTONIC, NULL, &id)`
with a writable timer-ID output and default notification, not an explicit
`SIGEV_NONE`. The capture establishes a nonzero setup result: the other
pre-observation helper, `prepare_fds(0)`, returns zero immediately. It
records neither the setup call's exact result or errno nor an observation of
the intended `timer_gettime()` call. This run is excluded from the errno
comparison.

**Release source.** [`linux_timer_create()`][adapter] accepts the null event
pointer, translates the clock, and calls the native timer allocator before
copying out the ID. The shared [clock translation][clock] maps Linux
`CLOCK_MONOTONIC` to FreeBSD `CLOCK_UPTIME`, a [distinct native
clock][clock-ids] from `CLOCK_MONOTONIC`. The native POSIX timer code
[registers][init] the latter but not `CLOCK_UPTIME`, and [rejects a clock
without a timer provider][create]. This path predicts `EINVAL` before
copyout; `EINVAL` was not measured for the setup call. Linux 7.2.3
[provides][linux-timer] a timer creation operation for `CLOCK_MONOTONIC`.

**Ordinary consequence.** A Linux binary using this call cannot create its
ordinary monotonic POSIX timer on this path. The fixed fixture could not
proceed to its time query. Timer delivery and separate application behavior
were not measured.

[adapter]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_timer.c#L85-L112
[clock]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/compat/linux/linux_time.c#L285-L291
[clock-ids]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/sys/_clock_id.h#L55-L63
[init]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/kern_time.c#L1173-L1189
[create]: https://github.com/freebsd/freebsd-src/blob/release/15.1.0/sys/kern/kern_time.c#L1273-L1285
[linux-timer]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/time/posix-timers.c?h=v7.2.3#n1458
