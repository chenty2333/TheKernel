//! Descriptor authority is not the same as strong OFD ownership. A mapping,
//! worker or epoll reference keeps the object alive but cannot resurrect it.

use alloc::sync::Arc;
use core::ops::DerefMut;

use crate::{OfdId, ScmCustody};

/// IRQ discipline and external effects supplied by the OFD implementation.
/// All callbacks other than locking run outside the lifetime lock.
pub trait DescriptorOwner {
    /// Shared terminal notification source.
    type Source;
    /// Identity used by the queued-rights graph, independent of fd reuse.
    fn ofd_id(&self) -> OfdId;
    /// Locks the same per-OFD state for every alias.
    fn lock_lifetime(&self) -> impl DerefMut<Target = DescriptorLifetime<Self::Source>> + '_;
    /// Settle provider state if the current context can block.
    fn pre_close(&self);
    /// Notify registered listeners, including a concurrent late registrant.
    fn close_source(source: Arc<Self::Source>);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Unpublished,
    Published,
    Closed,
}

/// Publication authority shared by all tables and queued rights for one OFD.
/// Protected by the embedding's short lock, not a particular table's lock.
pub struct DescriptorLifetime<S> {
    references: usize,
    pending: usize,
    custodies: usize,
    phase: Phase,
    source: Option<Arc<S>>,
}

impl<S> Default for DescriptorLifetime<S> {
    fn default() -> Self {
        Self {
            references: 0,
            pending: 0,
            custodies: 0,
            phase: Phase::Unpublished,
            source: None,
        }
    }
}

impl<S> DescriptorLifetime<S> {
    /// Accounted descriptor roots, excluding transfer and publication charges.
    pub fn references(&self) -> usize {
        self.references
    }

    /// Admissions not yet committed or refunded.
    pub fn pending(&self) -> usize {
        self.pending
    }

    /// Release one table root. An unaccounted close poisons future admission
    /// and returns false so the adapter can diagnose the invariant violation.
    #[must_use]
    pub fn close<D: DescriptorOwner<Source = S>>(owner: &D) -> bool {
        Self::release(owner, Charge::Descriptor)
    }

    // Any one of the three releases can end the last published epoch. Make
    // that decision under the lock, including when there are no listeners.
    fn release<D: DescriptorOwner<Source = S>>(owner: &D, charge: Charge) -> bool {
        let source = {
            let mut state = owner.lock_lifetime();
            match charge {
                Charge::Descriptor => {
                    let Some(remaining) = state.references.checked_sub(1) else {
                        state.phase = Phase::Closed;
                        return false;
                    };
                    state.references = remaining;
                }
                Charge::Publication => state.pending -= 1,
                Charge::Custody => state.custodies -= 1,
            }
            if state.phase != Phase::Published
                || state.references != 0
                || state.pending != 0
                || state.custodies != 0
            {
                return true;
            }
            state.finish()
        };
        owner.pre_close();
        if let Some(source) = source {
            D::close_source(source);
        }
        true
    }

    /// Detach any remaining source on final object destruction, including
    /// descriptions that were never published.
    pub fn finish(&mut self) -> Option<Arc<S>> {
        self.phase = Phase::Closed;
        self.source.take()
    }

    /// Lazily share one source. Allocation and destruction of a losing
    /// candidate must happen outside the lock; recheck close before installing.
    pub fn try_close_source<D: DescriptorOwner<Source = S>, E>(
        owner: &D,
        closed: E,
        allocate: impl FnOnce() -> Result<Arc<S>, E>,
    ) -> Result<Arc<S>, E> {
        {
            let state = owner.lock_lifetime();
            if state.phase == Phase::Closed {
                return Err(closed);
            }
            if let Some(source) = &state.source {
                return Ok(source.clone());
            }
        }
        let candidate = allocate()?;
        let mut state = owner.lock_lifetime();
        if state.phase == Phase::Closed {
            return Err(closed);
        }
        if let Some(source) = &state.source {
            return Ok(source.clone());
        }
        state.source = Some(candidate.clone());
        Ok(candidate)
    }
}

enum Charge {
    Descriptor,
    Publication,
    Custody,
}

/// One queued right. Only a table lookup can create the initial custody;
/// MSG_PEEK clones an existing right even after all sender fds have closed.
/// An arbitrary retained Arc cannot start a new custody.
#[must_use = "dropping the right relinquishes its publication authority"]
pub struct DescriptorCustody<D: DescriptorOwner> {
    owner: Arc<D>,
}

impl<D: DescriptorOwner> DescriptorCustody<D> {
    /// The caller holds the source table read lock through this transition.
    pub(crate) fn from_live_descriptor(owner: &Arc<D>) -> Option<Self> {
        let mut state = owner.lock_lifetime();
        if state.phase != Phase::Published || state.references == 0 {
            return None;
        }
        // Each charge owns one Arc, so Arc's reference limit also bounds
        // the custody count. Release the charge before dropping that Arc.
        let right = Self {
            owner: owner.clone(),
        };
        state.custodies += 1;
        Some(right)
    }

    /// Borrow the exact OFD while retaining its publication authority.
    pub fn description(&self) -> &Arc<D> {
        &self.owner
    }
}

impl<D: DescriptorOwner> Clone for DescriptorCustody<D> {
    fn clone(&self) -> Self {
        let owner = self.owner.clone();
        owner.lock_lifetime().custodies += 1;
        Self { owner }
    }
}

impl<D: DescriptorOwner> Drop for DescriptorCustody<D> {
    fn drop(&mut self) {
        DescriptorLifetime::release(self.owner.as_ref(), Charge::Custody);
    }
}

impl<D: DescriptorOwner> ScmCustody for DescriptorCustody<D> {
    type Description = D;

    fn description(&self) -> &Arc<D> {
        &self.owner
    }

    fn identity(description: &D) -> OfdId {
        description.ofd_id()
    }

    fn has_live_descriptor(description: &D) -> bool {
        description.lock_lifetime().references() != 0
    }

    fn duplicate(&self) -> Self {
        self.clone()
    }
}

/// Failure to admit one more descriptor publication.
#[derive(Debug, PartialEq, Eq)]
pub enum PublicationError {
    /// Only a non-publishable object reference remains.
    Closed,
    /// Committing all pending descriptors would overflow the root count.
    Overflow,
}

/// A pending publication prevents retirement across concurrent final close.
/// Dropping it refunds exactly one charge on the original OFD.
#[must_use = "descriptor publication must be committed or rolled back"]
pub struct DescriptorPublication<D: DescriptorOwner> {
    owner: Arc<D>,
    active: bool,
}

impl<D: DescriptorOwner> DescriptorPublication<D> {
    /// Reserve enough headroom for an infallible commit.
    pub fn begin(owner: &Arc<D>) -> Result<Self, PublicationError> {
        let mut state = owner.lock_lifetime();
        if state.phase == Phase::Closed {
            return Err(PublicationError::Closed);
        }
        state
            .references
            .checked_add(state.pending)
            .and_then(|total| total.checked_add(1))
            .ok_or(PublicationError::Overflow)?;
        state.pending += 1;
        Ok(Self {
            owner: owner.clone(),
            active: true,
        })
    }

    /// Convert the pending charge to a descriptor root at table publication.
    pub fn commit(mut self) {
        let mut state = self.owner.lock_lifetime();
        state.pending -= 1;
        state.references += 1;
        if state.phase == Phase::Unpublished {
            state.phase = Phase::Published;
        }
        self.active = false;
    }
}

impl<D: DescriptorOwner> Drop for DescriptorPublication<D> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        DescriptorLifetime::release(self.owner.as_ref(), Charge::Publication);
    }
}

#[cfg(test)]
mod tests {
    use spin::Mutex;

    use super::*;

    #[test]
    fn publication_headroom_is_reserved_before_commit() {
        struct Owner(Mutex<DescriptorLifetime<()>>);
        impl DescriptorOwner for Owner {
            type Source = ();
            fn ofd_id(&self) -> OfdId {
                unreachable!()
            }
            fn lock_lifetime(&self) -> impl DerefMut<Target = DescriptorLifetime<()>> + '_ {
                self.0.lock()
            }
            fn pre_close(&self) {
                unreachable!()
            }
            fn close_source(_: Arc<()>) {
                unreachable!()
            }
        }
        let owner = Arc::new(Owner(Mutex::new(DescriptorLifetime {
            references: usize::MAX - 1,
            phase: Phase::Published,
            ..DescriptorLifetime::default()
        })));
        let token = DescriptorPublication::begin(&owner).unwrap();
        assert_eq!(
            DescriptorPublication::begin(&owner).err(),
            Some(PublicationError::Overflow)
        );
        token.commit();
        let state = owner.lock_lifetime();
        assert_eq!(state.references(), usize::MAX);
        assert_eq!(state.pending(), 0);
    }
}
