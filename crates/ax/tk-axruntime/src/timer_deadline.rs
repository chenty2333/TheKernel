//! Clock-independent policy supporting the platform one-shot timer.

pub(crate) fn periodic_for_rearm(now: u64, deadline: u64, period: u64) -> u64 {
    if deadline == 0 {
        now.saturating_add(period)
    } else {
        deadline
    }
}

pub(crate) fn periodic_after_tick(now: u64, deadline: u64, period: u64) -> Option<u64> {
    if deadline == 0 {
        return Some(now.saturating_add(period));
    }
    if deadline == u64::MAX || now < deadline {
        return None;
    }
    let next = deadline.saturating_add(period);
    Some(if now >= next {
        now.saturating_add(period)
    } else {
        next
    })
}

/// The independent CPU-local preemption slot in the same hardware timer.
#[cfg(any(feature = "preempt-deadline", test))]
#[derive(Clone, Copy)]
pub(crate) struct PreemptDeadline {
    pub(crate) at: u64,
    pub(crate) owner: u64,
}

#[cfg(any(feature = "preempt-deadline", test))]
impl PreemptDeadline {
    pub(crate) const EMPTY: Self = Self {
        at: u64::MAX,
        owner: 0,
    };

    pub(crate) fn consume_due(&mut self, now: u64, task: u64) -> bool {
        if self.owner == 0 || now < self.at {
            return false;
        }
        let matches = self.owner == task;
        *self = Self::EMPTY;
        matches
    }
}

#[cfg(test)]
mod tests {
    use super::{PreemptDeadline, periodic_after_tick, periodic_for_rearm};

    const PERIOD: u64 = 1_000;

    #[test]
    fn unrelated_rearm_keeps_the_tick_pending_until_irq_consumes_it() {
        let original = periodic_for_rearm(42, 0, PERIOD);
        assert_eq!(original, 42 + PERIOD);
        assert_eq!(periodic_for_rearm(original - 1, original, PERIOD), original);
        assert_eq!(periodic_after_tick(original - 1, original, PERIOD), None);

        // Other IRQ/alarm/rseq rearms cannot consume the pending tick.
        let later = original + PERIOD / 2;
        let rearmed = periodic_for_rearm(later, original, PERIOD);
        assert_eq!(rearmed, original);
        assert_eq!(periodic_for_rearm(later, rearmed, PERIOD), original);
        let next = periodic_after_tick(later, original, PERIOD).unwrap();
        assert_eq!(next, original + PERIOD);
        assert_eq!(periodic_after_tick(later, next, PERIOD), None);
    }

    #[test]
    fn delayed_irq_coalesces_missed_periods_without_a_repeated_expiry() {
        let original = 42 + PERIOD;
        let late = original + 4 * PERIOD;
        assert_eq!(periodic_for_rearm(late, original, PERIOD), original);
        let next = periodic_after_tick(late, original, PERIOD).unwrap();
        assert_eq!(next, late + PERIOD);
        assert_eq!(periodic_for_rearm(late, next, PERIOD), next);
        assert_eq!(periodic_after_tick(late, next, PERIOD), None);
        assert_eq!(periodic_after_tick(next, next, PERIOD), Some(next + PERIOD));
        assert_eq!(periodic_after_tick(u64::MAX, u64::MAX, PERIOD), None);
    }

    #[test]
    fn preemption_is_absolute_owner_specific_and_single_shot() {
        let mut timer = PreemptDeadline {
            at: 5_000,
            owner: 7,
        };
        assert!(!timer.consume_due(4_999, 7));
        assert!(timer.consume_due(5_000, 7));
        assert!(!timer.consume_due(8_000, 7));

        let mut timer = PreemptDeadline {
            at: 5_000,
            owner: 7,
        };
        assert!(!timer.consume_due(5_000, 8));
        assert!(!timer.consume_due(5_000, 7));
    }
}
