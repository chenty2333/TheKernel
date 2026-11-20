//! Accounting for the total number of event slots in published AIO contexts.

use core::sync::atomic::{AtomicUsize, Ordering};

use crate::AioError;

/// A shared admission budget for classic AIO contexts.
pub struct EventBudget {
    occupied: AtomicUsize,
    maximum: AtomicUsize,
}

impl EventBudget {
    /// Creates an empty budget with the given initial limit.
    pub const fn new(maximum: usize) -> Self {
        Self {
            occupied: AtomicUsize::new(0),
            maximum: AtomicUsize::new(maximum),
        }
    }

    /// Total slots held by context construction or a live context.
    pub fn occupied(&self) -> usize {
        self.occupied.load(Ordering::Acquire)
    }

    /// Limit used by the next admission attempt.
    pub fn maximum(&self) -> usize {
        self.maximum.load(Ordering::Acquire)
    }

    /// Changes the admission limit without evicting existing contexts.
    pub fn set_maximum(&self, value: usize) {
        self.maximum.store(value, Ordering::Release);
    }

    /// Reserves an entire context's event capacity or leaves it uncharged.
    /// Concurrent limit updates affect later admissions.
    pub fn try_reserve(&self, count: usize) -> Result<(), AioError> {
        let max = self.maximum();
        if count > max {
            return Err(AioError::Limit);
        }
        let mut current = self.occupied();
        loop {
            let Some(next) = current.checked_add(count) else {
                return Err(AioError::Limit);
            };
            if next > max {
                return Err(AioError::Limit);
            }
            match self
                .occupied
                .compare_exchange(current, next, Ordering::AcqRel, Ordering::Acquire)
            {
                Ok(_) => return Ok(()),
                Err(actual) => current = actual,
            }
        }
    }

    /// Releases exactly the amount previously charged for a context.
    /// The caller must release at most once, after its last in-flight I/O
    /// has finished or after a failure before publication.
    pub fn release(&self, count: usize) {
        self.occupied.fetch_sub(count, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowering_limit_keeps_live_charges_and_blocks_new_contexts() {
        let budget = EventBudget::new(8);
        assert_eq!(budget.try_reserve(5), Ok(()));
        budget.set_maximum(3);
        assert_eq!(budget.occupied(), 5);
        assert_eq!(budget.try_reserve(1), Err(AioError::Limit));
        budget.release(5);
        assert_eq!(budget.try_reserve(3), Ok(()));
        assert_eq!(budget.occupied(), 3);
    }

    #[test]
    fn arithmetic_overflow_leaves_accounting_unchanged() {
        let budget = EventBudget::new(usize::MAX);
        assert_eq!(budget.try_reserve(usize::MAX), Ok(()));
        assert_eq!(budget.try_reserve(1), Err(AioError::Limit));
        assert_eq!(budget.occupied(), usize::MAX);
    }
}
