// SPDX-License-Identifier: MIT
// Copyright 2026 TheKernel contributors. See ../../LICENSE-MIT.
//! Monotonic clock, delay and relax hooks used by the timed shims (completion
//! waits, iopoll loops).
//!
//! Production samples the HAL monotonic clock without adjustment. Delays
//! advance that clock through real waiting, not through a separate counter.
//! Tests on the dummy HAL use a simulated clock instead: per-thread for
//! standalone unit tests, or shared when a dependent crate explicitly enables
//! `host-test-clock` for fixtures that advance time from another thread.

#[cfg(any(test, target_os = "none", not(feature = "host-test-clock")))]
mod hardware {
    use core::time::Duration;

    #[cfg(not(test))]
    use axhal::time::{busy_wait, monotonic_time_nanos};
    #[cfg(not(test))]
    use axtask::{can_block_current, sleep, yield_now};

    #[cfg(test)]
    use super::tests::platform::{
        busy_wait, can_block_current, monotonic_time_nanos, sleep, yield_now,
    };

    /// Monotonic time in nanoseconds (`ktime_get()`).
    pub fn now_ns() -> u64 {
        monotonic_time_nanos()
    }

    /// Calibrated busy-wait (`udelay()`).
    pub fn delay_us(micros: u32) {
        busy_wait(Duration::from_micros(u64::from(micros)));
    }

    /// Sleep for `micros` (`usleep_range()` minimum), falling back to a busy
    /// wait when the caller cannot block.
    pub fn sleep_us(micros: u64) {
        let duration = Duration::from_micros(micros);
        if sleep(duration).is_err() {
            busy_wait(duration);
        }
    }

    /// One cooperative relax step inside a polling loop.
    pub fn relax() {
        if can_block_current() {
            yield_now();
        } else {
            core::hint::spin_loop();
        }
    }
}

#[cfg(all(not(test), not(target_os = "none"), feature = "host-test-clock"))]
mod hosted_test {
    use core::sync::atomic::{AtomicU64, Ordering};

    static NOW_NS: AtomicU64 = AtomicU64::new(0);

    pub fn test_advance_ns(ns: u64) {
        NOW_NS.fetch_add(ns, Ordering::AcqRel);
    }

    pub fn now_ns() -> u64 {
        NOW_NS.load(Ordering::Acquire)
    }

    pub fn delay_us(micros: u32) {
        test_advance_ns(u64::from(micros) * 1_000);
    }

    pub fn sleep_us(micros: u64) {
        test_advance_ns(micros.saturating_mul(1_000));
    }

    pub fn relax() {
        if axtask::can_block_current() {
            axtask::yield_now();
        } else {
            core::hint::spin_loop();
            test_advance_ns(1_000);
        }
    }
}

#[cfg(test)]
mod imp {
    use std::cell::Cell;

    /// Simulated nanoseconds per clock probe.
    const PROBE_STEP_NS: u64 = 1_000;

    std::thread_local! {
        static NOW_NS: Cell<u64> = const { Cell::new(0) };
    }

    pub fn test_advance_ns(ns: u64) {
        NOW_NS.with(|now| now.set(now.get() + ns));
    }

    pub fn now_ns() -> u64 {
        NOW_NS.with(|now| {
            let next = now.get() + PROBE_STEP_NS;
            now.set(next);
            next
        })
    }

    pub fn delay_us(micros: u32) {
        NOW_NS.with(|now| now.set(now.get() + u64::from(micros) * 1_000));
    }

    pub fn sleep_us(micros: u64) {
        NOW_NS.with(|now| now.set(now.get() + micros * 1_000));
    }

    pub fn relax() {
        let _ = now_ns();
    }
}

#[cfg(all(not(test), any(target_os = "none", not(feature = "host-test-clock"))))]
pub use hardware::{delay_us, now_ns, relax, sleep_us};
#[cfg(all(not(test), not(target_os = "none"), feature = "host-test-clock"))]
pub use hosted_test::{delay_us, now_ns, relax, sleep_us, test_advance_ns};
#[cfg(test)]
pub use imp::{delay_us, now_ns, relax, sleep_us, test_advance_ns};

#[cfg(test)]
mod tests {
    use super::hardware;

    // Real waits on the host monotonic clock. The hosted HAL is a dummy with
    // stopped ticks, so exercise the product implementation with just its
    // time/wait primitives supplied by std.
    pub(super) mod platform {
        use std::{
            cell::Cell,
            time::{Duration, Instant},
        };

        std::thread_local! {
            static EPOCH: Instant = Instant::now();
            pub(super) static LAST_READ_NS: Cell<u64> = const { Cell::new(0) };
            pub(super) static CAN_SLEEP: Cell<bool> = const { Cell::new(true) };
        }

        pub fn monotonic_time_nanos() -> u64 {
            let now = EPOCH.with(|epoch| epoch.elapsed().as_nanos() as u64);
            LAST_READ_NS.set(now);
            now
        }

        pub fn busy_wait(duration: Duration) {
            let deadline = Instant::now() + duration;
            while Instant::now() < deadline {
                std::hint::spin_loop();
            }
        }

        pub fn can_block_current() -> bool {
            CAN_SLEEP.get()
        }

        pub fn sleep(duration: Duration) -> Result<(), ()> {
            if !can_block_current() {
                return Err(());
            }
            std::thread::sleep(duration);
            Ok(())
        }

        pub fn yield_now() {
            std::thread::yield_now();
        }
    }

    #[test]
    fn real_delay_and_sleep_use_the_same_unadjusted_monotonic_epoch() {
        fn sample() -> u64 {
            let now = hardware::now_ns();
            assert_eq!(now, platform::LAST_READ_NS.get());
            now
        }

        const US: u32 = 2_000;
        let before = sample();
        hardware::delay_us(US);
        let after_delay = sample();
        assert!(after_delay - before >= u64::from(US) * 1_000);
        hardware::sleep_us(u64::from(US));
        let after_sleep = sample();
        assert!(after_sleep - after_delay >= u64::from(US) * 1_000);

        platform::CAN_SLEEP.set(false);
        hardware::sleep_us(u64::from(US));
        let after_fallback = sample();
        assert!(after_fallback - after_sleep >= u64::from(US) * 1_000);
        hardware::relax();
        assert!(sample() >= after_fallback);
    }
}
