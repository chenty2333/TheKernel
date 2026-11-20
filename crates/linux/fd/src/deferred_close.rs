//! Completion accounting shared by an actor and its deferred final-close work.

use core::sync::atomic::{AtomicUsize, Ordering};

/// Per-actor completion accounting for final-close work published from an
/// allocation-free Drop path.  The account is allocated with the user thread,
/// not while the final open-file-description reference is being released.
pub struct DeferredCloseAccount {
    pending: AtomicUsize,
}

impl DeferredCloseAccount {
    /// Returns a fresh account with no outstanding work.
    pub const fn new() -> Self {
        Self {
            pending: AtomicUsize::new(0),
        }
    }

    /// Starts one work item. Overflow is impossible under the kernel's bounded
    /// fd limits, but keep the Drop path non-panicking if an invariant is ever
    /// violated.
    pub fn begin(&self) -> bool {
        self.pending
            .try_update(Ordering::AcqRel, Ordering::Acquire, |pending| {
                pending.checked_add(1)
            })
            .is_ok()
    }

    /// Retires one accepted final-close item. An empty account stays empty.
    pub fn complete(&self) {
        let mut pending = self.pending.load(Ordering::Acquire);
        loop {
            if pending == 0 {
                return;
            }
            match self.pending.compare_exchange_weak(
                pending,
                pending - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    return;
                }
                Err(observed) => pending = observed,
            }
        }
    }

    /// Reports whether this actor still has unfinished final-close work.
    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire) != 0
    }
}

impl Default for DeferredCloseAccount {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actor_remains_pending_until_its_last_completion() {
        let owner = DeferredCloseAccount::new();
        let other = DeferredCloseAccount::new();
        assert!(owner.begin());
        assert!(owner.begin());
        assert!(other.begin());
        owner.complete();
        assert!(owner.has_pending());
        owner.complete();
        assert!(!owner.has_pending());
        owner.complete();
        assert!(!owner.has_pending());
        assert!(other.has_pending());
    }

    #[test]
    fn admission_refuses_overflow_without_discarding_pending_work() {
        let account = DeferredCloseAccount {
            pending: AtomicUsize::new(usize::MAX),
        };
        assert!(!account.begin());
        assert_eq!(account.pending.load(Ordering::Acquire), usize::MAX);
    }
}
