//! Weak runtime lookup and publication admission. The topology registry is a
//! separate authority and may retain a PID after its runtime entry is gone.

use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};

use hashbrown::{HashMap, HashSet};

use crate::Pid;

const CLEANUP_INTERVAL: usize = 1_000;

/// A non-owning binding to externally owned runtime state.
///
/// The liveness and identity predicates must not acquire a strong reference:
/// the registry's caller may be holding a lock needed by the value's destructor.
pub trait RuntimeWeak {
    /// Owned value returned by a successful runtime lookup.
    type Strong;

    /// Creates a weak binding without transferring strong ownership.
    fn downgrade(value: &Self::Strong) -> Self;

    /// Pins the value if it has not been destroyed.
    fn upgrade(&self) -> Option<Self::Strong>;

    /// Samples whether a strong owner still exists.
    fn is_live(&self) -> bool;

    /// Tests whether the binding names this exact owner, independent of PID.
    fn matches(&self, value: &Self::Strong) -> bool;
}

impl<T: ?Sized> RuntimeWeak for Weak<T> {
    type Strong = Arc<T>;

    fn downgrade(value: &Self::Strong) -> Self {
        Arc::downgrade(value)
    }

    fn upgrade(&self) -> Option<Self::Strong> {
        Weak::upgrade(self)
    }

    fn is_live(&self) -> bool {
        self.strong_count() != 0
    }

    fn matches(&self, value: &Self::Strong) -> bool {
        core::ptr::addr_eq(self.as_ptr(), Arc::as_ptr(value))
    }
}

/// Failure to reserve or publish a runtime lookup key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeRegistryError {
    /// Zero is the caller's implicit identity, not a publishable key.
    ZeroKey,
    /// This key is already reserved by another transaction.
    Reserved,
    /// A different live runtime owns this key.
    AlreadyPublished,
    /// The live and reserved entries have reached the domain's ceiling.
    AtCapacity,
    /// The allocator could not reserve lookup storage.
    NoMemory,
    /// The caller attempted publication without an outstanding reservation.
    NotReserved,
}

/// Fallible two-phase lookup publication, with caller-owned synchronization.
///
/// The owner holds each successful reservation until commit or rollback.
/// Reservations prepay a map slot so no allocator work is needed at commit.
/// The ceiling counts outstanding reservations and live objects; stale weak
/// entries do not charge it, and bounded maintenance can retire them outside
/// the caller's lock. Values are not retained by this index.
pub struct RuntimeRegistry<W> {
    entries: HashMap<Pid, W>,
    reserved: HashSet<Pid>,
    limit: usize,
    operations_since_cleanup: usize,
}

impl<W: RuntimeWeak> RuntimeRegistry<W> {
    /// Creates an independent lookup index with a live/admitted-entry ceiling.
    pub fn new(limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            reserved: HashSet::new(),
            limit,
            operations_since_cleanup: 0,
        }
    }

    /// Looks up a committed runtime binding; private reservations are not visible.
    pub fn get(&self, key: &Pid) -> Option<W::Strong> {
        self.entries.get(key).and_then(RuntimeWeak::upgrade)
    }

    /// Reserves a key that must not have an existing live binding.
    pub fn try_reserve(&mut self, key: Pid) -> Result<(), RuntimeRegistryError> {
        self.reserve(key, |_| false).map(|_| ())
    }

    /// Reserves an unused key, or returns `Ok(false)` when this exact runtime
    /// is already bound (for example, a thread sharing its process runtime).
    pub fn try_reserve_or_match(
        &mut self,
        key: Pid,
        owner: &W::Strong,
    ) -> Result<bool, RuntimeRegistryError> {
        self.reserve(key, |weak| weak.matches(owner))
    }

    fn reserve(
        &mut self,
        key: Pid,
        matches: impl FnOnce(&W) -> bool,
    ) -> Result<bool, RuntimeRegistryError> {
        if key == 0 {
            return Err(RuntimeRegistryError::ZeroKey);
        }
        if self.reserved.contains(&key) {
            return Err(RuntimeRegistryError::Reserved);
        }
        if let Some(weak) = self.entries.get(&key).filter(|weak| weak.is_live()) {
            return if matches(weak) {
                Ok(false)
            } else {
                Err(RuntimeRegistryError::AlreadyPublished)
            };
        }
        let additional = self
            .reserved
            .len()
            .checked_add(1)
            .ok_or(RuntimeRegistryError::AtCapacity)?;
        if self
            .entries
            .len()
            .checked_add(additional)
            .is_none_or(|count| count > self.limit)
        {
            let live = self.entries.values().filter(|weak| weak.is_live()).count();
            if live
                .checked_add(additional)
                .is_none_or(|count| count > self.limit)
            {
                return Err(RuntimeRegistryError::AtCapacity);
            }
        }
        self.entries
            .try_reserve(additional)
            .map_err(|_| RuntimeRegistryError::NoMemory)?;
        self.reserved
            .try_reserve(1)
            .map_err(|_| RuntimeRegistryError::NoMemory)?;
        self.reserved.insert(key);
        self.operations_since_cleanup = self.operations_since_cleanup.saturating_add(1);
        Ok(true)
    }

    /// Cancels the exact key's reservation without affecting published keys.
    pub fn release_reservation(&mut self, key: Pid) -> bool {
        self.reserved.remove(&key)
    }

    /// Publishes against an existing capacity credit, without allocating.
    ///
    /// The old weak entry, if any, is returned for retirement outside the
    /// caller's lock. A missing reservation does not mutate the registry.
    pub fn insert_reserved(
        &mut self,
        key: Pid,
        value: &W::Strong,
    ) -> Result<Option<W>, RuntimeRegistryError> {
        if !self.reserved.remove(&key) {
            return Err(RuntimeRegistryError::NotReserved);
        }
        Ok(self.entries.insert(key, W::downgrade(value)))
    }

    /// Removes a key's binding without disturbing its reservation.
    pub fn remove(&mut self, key: &Pid) -> Option<W> {
        self.entries.remove(key)
    }

    /// Removes only the binding that refers to `expected`, preventing stale
    /// runtime retirement from removing a later publication for the same key.
    pub fn remove_matching(&mut self, key: &Pid, expected: &W::Strong) -> Option<W> {
        if self
            .entries
            .get(key)
            .is_some_and(|current| current.matches(expected))
        {
            self.remove(key)
        } else {
            None
        }
    }

    /// Returns a bound on live snapshot length at this instant. A caller may
    /// use it to reserve outside the lock and then retry if publications race.
    pub fn snapshot_capacity_hint(&self) -> usize {
        self.entries.len().min(self.limit)
    }

    /// Appends live bindings without growing the vector. Returns whether
    /// every binding fit. A full buffer is detected **before** upgrading the
    /// next weak binding, so no strong owner is dropped under the registry lock.
    pub fn append_live_to(&self, output: &mut Vec<W::Strong>) -> bool {
        for weak in self.entries.values() {
            if output.len() == output.capacity() {
                if weak.is_live() {
                    return false;
                }
                continue;
            }
            if let Some(value) = weak.upgrade() {
                output.push(value);
            }
        }
        true
    }

    /// Detaches at most one stale binding once maintenance is due. Returns
    /// the weak binding to the caller for destruction after releasing its lock.
    pub fn take_one_stale_if_due(&mut self) -> Option<W> {
        if self.operations_since_cleanup < CLEANUP_INTERVAL {
            return None;
        }
        let stale = self
            .entries
            .iter()
            .find_map(|(&pid, weak)| (!weak.is_live()).then_some(pid));
        if let Some(pid) = stale {
            self.entries.remove(&pid)
        } else {
            self.operations_since_cleanup = 0;
            None
        }
    }
}
