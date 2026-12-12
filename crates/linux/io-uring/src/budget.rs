//! Admission charges outlive registration when a request still owns a lease.
//! The adapter chooses all limits and supplies the shared pools.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::IoUringError;

/// One bounded counter, measured in slots or in page-cover units.
pub struct ResourceBudget {
    used: AtomicUsize,
    limit: usize,
}

impl ResourceBudget {
    pub const fn new(limit: usize) -> Self {
        Self {
            used: AtomicUsize::new(0),
            limit,
        }
    }

    fn reserve(&self, count: usize) -> bool {
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(count).filter(|next| *next <= self.limit)
            })
            .is_ok()
    }

    fn refund(&self, count: usize) {
        self.used.fetch_sub(count, Ordering::AcqRel);
    }

    /// Slot exhaustion has a different errno for each table in the adapter.
    pub fn try_charge(&self, count: usize) -> Option<ResourceCharge<'_>> {
        if !self.reserve(count) {
            return None;
        }
        Some(ResourceCharge {
            budget: self,
            count,
        })
    }
}

#[must_use = "dropping the charge returns capacity to the pool"]
pub struct ResourceCharge<'a> {
    budget: &'a ResourceBudget,
    count: usize,
}

impl Drop for ResourceCharge<'_> {
    fn drop(&mut self) {
        self.budget.refund(self.count);
    }
}

/// Each registered descriptor pays for its entire page cover, even if two
/// descriptors overlap. Bytes are exactly pages * page_bytes, not a second
/// independent quota.
pub struct RegisteredBufferPinBudget<'a> {
    ring: ResourceBudget,
    shared: &'a ResourceBudget,
    page_bytes: usize,
}

impl<'a> RegisteredBufferPinBudget<'a> {
    pub const fn new(shared: &'a ResourceBudget, ring_pages: usize, page_bytes: usize) -> Self {
        Self {
            ring: ResourceBudget::new(ring_pages),
            shared,
            page_bytes,
        }
    }

    pub fn charged_pages(&self) -> usize {
        self.ring.used.load(Ordering::Acquire)
    }

    /// Reserve before attempting a lower-layer pin. Dropping the uncommitted
    /// charge (including on pin failure) returns both reservations.
    pub fn try_charge(
        self: &Arc<Self>,
        pages: usize,
    ) -> Result<RegisteredBufferPinCharge<'a>, IoUringError> {
        pages
            .checked_mul(self.page_bytes)
            .ok_or(IoUringError::AllocationFailed)?;
        if !self.ring.reserve(pages) {
            return Err(IoUringError::Busy);
        }
        if !self.shared.reserve(pages) {
            self.ring.refund(pages);
            return Err(IoUringError::Busy);
        }
        Ok(RegisteredBufferPinCharge {
            budget: self.clone(),
            pages,
        })
    }
}

#[must_use = "retain the charge with the registered pin"]
pub struct RegisteredBufferPinCharge<'a> {
    budget: Arc<RegisteredBufferPinBudget<'a>>,
    pages: usize,
}

impl<'a> RegisteredBufferPinCharge<'a> {
    pub fn with_pin<P>(self, pin: P) -> RegisteredBufferPin<'a, P> {
        RegisteredBufferPin { pin, _charge: self }
    }
}

impl Drop for RegisteredBufferPinCharge<'_> {
    fn drop(&mut self) {
        self.budget.ring.refund(self.pages);
        self.budget.shared.refund(self.pages);
    }
}

/// Fields drop in declaration order. Finish the potentially slow VM unpin
/// before another registration can reuse either quota.
pub struct RegisteredBufferPin<'a, P> {
    pin: P,
    _charge: RegisteredBufferPinCharge<'a>,
}

impl<P> RegisteredBufferPin<'_, P> {
    pub fn pin(&self) -> &P {
        &self.pin
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_charge_is_checked_and_refunded_once() {
        let slots = ResourceBudget::new(3);
        let first = slots.try_charge(2).unwrap();
        assert!(slots.try_charge(usize::MAX).is_none());
        let second = slots.try_charge(1).unwrap();
        assert!(slots.try_charge(1).is_none());
        drop(first);
        assert!(slots.try_charge(3).is_none());
        drop(second);
        assert!(slots.try_charge(3).is_some());
    }

    #[test]
    fn shared_refusal_rolls_back_only_the_attempted_ring_charge() {
        let pool = ResourceBudget::new(5);
        let a = Arc::new(RegisteredBufferPinBudget::new(&pool, 4, 4096));
        let b = Arc::new(RegisteredBufferPinBudget::new(&pool, 4, 4096));
        let first = a.try_charge(3).unwrap();
        let second = b.try_charge(1).unwrap();
        assert!(matches!(a.try_charge(2), Err(IoUringError::Busy)));
        assert!(matches!(b.try_charge(2), Err(IoUringError::Busy)));
        assert_eq!((a.charged_pages(), b.charged_pages()), (3, 1));
        assert_eq!(pool.used.load(Ordering::Acquire), 4);
        drop(first);
        let rest = b.try_charge(3).unwrap();
        assert_eq!(b.charged_pages(), 4);
        drop((second, rest));
        assert_eq!(pool.used.load(Ordering::Acquire), 0);
    }

    #[test]
    fn cover_overflow_precedes_quota_and_never_charges() {
        let pool = ResourceBudget::new(1);
        let ring = Arc::new(RegisteredBufferPinBudget::new(&pool, 1, 4096));
        assert!(matches!(
            ring.try_charge(usize::MAX / 4096 + 1),
            Err(IoUringError::AllocationFailed)
        ));
        assert_eq!(ring.charged_pages(), 0);
        assert!(ring.try_charge(1).is_ok());
    }

    #[test]
    fn last_lease_unpins_before_both_refunds() {
        struct Pin<'a>(&'a RegisteredBufferPinBudget<'a>);
        impl Drop for Pin<'_> {
            fn drop(&mut self) {
                assert_eq!(self.0.charged_pages(), 2);
                assert_eq!(self.0.shared.used.load(Ordering::Acquire), 2);
            }
        }

        let pool = ResourceBudget::new(2);
        let ring = Arc::new(RegisteredBufferPinBudget::new(&pool, 2, 4096));
        let owner = Arc::new(ring.try_charge(2).unwrap().with_pin(Pin(&ring)));
        let lease = owner.clone();
        drop(owner);
        assert_eq!(ring.charged_pages(), 2);
        drop(lease);
        assert_eq!(ring.charged_pages(), 0);
        assert_eq!(pool.used.load(Ordering::Acquire), 0);
    }
}
