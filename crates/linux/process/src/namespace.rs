//! Namespace identity and selection, separate from namespace lifetimes and credentials.

use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use core::{
    num::NonZeroU64,
    sync::atomic::{AtomicU64, Ordering},
};

/// A nonzero ID in one namespace domain, shared across all namespace kinds.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NamespaceId(NonZeroU64);

impl NamespaceId {
    /// Interprets a raw nonzero namespace ID. This does not check existence.
    pub const fn from_raw(raw: u64) -> Option<Self> {
        match NonZeroU64::new(raw) {
            Some(raw) => Some(Self(raw)),
            None => None,
        }
    }

    /// Returns the namespace ID as reported by the ABI.
    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

/// An exhausted namespace ID space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NamespaceIdsExhausted;

/// Monotonic ID source for one namespace domain.
pub struct NamespaceIdAllocator {
    next: AtomicU64,
}

impl NamespaceIdAllocator {
    /// Creates a source for dynamically allocated IDs, after Linux's initial
    /// namespace IDs and the unused value following them.
    pub const fn new() -> Self {
        Self {
            next: AtomicU64::new(10),
        }
    }

    /// Allocates a never-reused ID. Exhaustion does not wrap the source.
    pub fn try_allocate(&self) -> Result<NamespaceId, NamespaceIdsExhausted> {
        // The source starts above the reserved IDs and only increases.
        let raw = self
            .next
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| NamespaceIdsExhausted)?;
        Ok(NamespaceId(NonZeroU64::new(raw).unwrap()))
    }
}

impl Default for NamespaceIdAllocator {
    fn default() -> Self {
        Self::new()
    }
}

/// One of Linux's namespace types. Each value is the corresponding clone flag.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum NamespaceKind {
    /// Boot and monotonic clock offsets.
    Time   = 1 << 7,
    /// Mount topology.
    Mount  = 1 << 17,
    /// Cgroup root views.
    Cgroup = 1 << 25,
    /// Host and domain names.
    Uts    = 1 << 26,
    /// System V IPC and POSIX message queue state.
    Ipc    = 1 << 27,
    /// User and group ID mappings.
    User   = 1 << 28,
    /// Process identifier mappings.
    Pid    = 1 << 29,
    /// Network stack state.
    Net    = 1 << 30,
}

impl NamespaceKind {
    /// Linux's fixed ID for the initial namespace of this type.
    pub const fn initial_id(self) -> NamespaceId {
        let raw = match self {
            Self::Ipc => 1,
            Self::Uts => 2,
            Self::User => 3,
            Self::Pid => 4,
            Self::Cgroup => 5,
            Self::Time => 6,
            Self::Net => 7,
            Self::Mount => 8,
        };
        NamespaceId(NonZeroU64::new(raw).unwrap())
    }
}

/// Validated listns type mask. A zero mask requests every kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NamespaceTypes(u32);

impl NamespaceTypes {
    const ALL_BITS: u32 = (NamespaceKind::Time as u32)
        | (NamespaceKind::Mount as u32)
        | (NamespaceKind::Cgroup as u32)
        | (NamespaceKind::Uts as u32)
        | (NamespaceKind::Ipc as u32)
        | (NamespaceKind::User as u32)
        | (NamespaceKind::Pid as u32)
        | (NamespaceKind::Net as u32);

    /// Rejects any bit outside Linux's eight namespace type flags.
    pub const fn from_bits(bits: u32) -> Option<Self> {
        if bits & !Self::ALL_BITS == 0 {
            Some(Self(bits))
        } else {
            None
        }
    }

    /// Returns a filter for just one namespace type.
    pub const fn only(kind: NamespaceKind) -> Self {
        Self(kind as u32)
    }

    /// Whether this namespace type was requested.
    pub const fn matches(self, kind: NamespaceKind) -> bool {
        self.0 == 0 || self.0 & kind as u32 != 0
    }
}

/// Identity and ownership metadata for a published namespace binding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NamespaceRecord {
    /// The namespace's identity, not its namespace-file inode number.
    pub id: NamespaceId,
    /// Its namespace type.
    pub kind: NamespaceKind,
    /// Its immediate owning user namespace, absent for the initial user namespace.
    pub owner: Option<NamespaceId>,
}

/// A weak binding to an externally owned namespace object.
///
/// A bound object can still be inactive under Linux's rules. The owner of
/// active references checks that state independently of the index.
pub trait NamespaceBinding {
    /// A retained object, used to pin the entry outside the index lock.
    type Live;

    /// Tests whether the object is still bound, without pinning or dropping it.
    fn is_bound(&self) -> bool;

    /// Retains the object if it has not already been destroyed.
    fn upgrade(&self) -> Option<Self::Live>;
}

impl<T: ?Sized> NamespaceBinding for Weak<T> {
    type Live = Arc<T>;

    fn is_bound(&self) -> bool {
        self.strong_count() != 0
    }

    fn upgrade(&self) -> Option<Self::Live> {
        Weak::upgrade(self)
    }
}

/// A borrowed entry in the namespace index.
pub struct NamespaceEntry<'a, W> {
    /// The indexed identity and ownership metadata.
    pub record: NamespaceRecord,
    /// Non-owning access to the underlying namespace.
    pub binding: &'a W,
}

/// Failure to publish a namespace binding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NamespaceIndexError {
    /// The ID is already present.
    DuplicateId,
    /// All allowed slots are occupied by live bindings.
    Full,
    /// The index could not allocate storage.
    NoMemory,
}

/// Sorted, bounded namespace index with caller-owned synchronization.
///
/// The index does not hold namespace objects alive. ID lookup and lower-bound
/// seeks use binary search. Owner and multi-type filters scan the bounded
/// ordered set instead of duplicating bindings in additional indexes.
pub struct NamespaceIndex<W> {
    entries: Vec<(NamespaceRecord, W)>,
    limit: usize,
}

impl<W: NamespaceBinding> NamespaceIndex<W> {
    /// Creates an empty index with a hard bound on stored entries.
    pub const fn new(limit: usize) -> Self {
        Self {
            entries: Vec::new(),
            limit,
        }
    }

    /// Publishes the object's weak binding. Stale entries are reclaimed
    /// before rejecting a publication for lack of space.
    pub fn try_insert(
        &mut self,
        record: NamespaceRecord,
        binding: W,
    ) -> Result<(), NamespaceIndexError> {
        if self.locate(record.id).is_ok() {
            return Err(NamespaceIndexError::DuplicateId);
        }
        if self.entries.len() == self.limit {
            self.entries.retain(|(_, binding)| binding.is_bound());
            if self.entries.len() == self.limit {
                return Err(NamespaceIndexError::Full);
            }
        }
        if self.entries.len() == self.entries.capacity() {
            let capacity = self.entries.len().saturating_mul(2).max(4).min(self.limit);
            self.entries
                .try_reserve_exact(capacity - self.entries.len())
                .map_err(|_| NamespaceIndexError::NoMemory)?;
        }
        let offset = self.locate(record.id).unwrap_err();
        self.entries.insert(offset, (record, binding));
        Ok(())
    }

    /// Removes a publication without changing the underlying object's lifetime.
    pub fn remove(&mut self, id: NamespaceId) -> bool {
        if let Ok(offset) = self.locate(id) {
            self.entries.remove(offset);
            true
        } else {
            false
        }
    }

    /// Returns an indexed entry if its backing object is still bound.
    pub fn lookup(&self, id: NamespaceId) -> Option<NamespaceEntry<'_, W>> {
        let (record, binding) = &self.entries[self.locate(id).ok()?];
        binding.is_bound().then_some(NamespaceEntry {
            record: *record,
            binding,
        })
    }

    /// Iterates all bindings that are still live, in ascending ID order.
    pub fn iter(&self) -> impl Iterator<Item = NamespaceEntry<'_, W>> + Clone {
        self.entries.iter().filter_map(|(record, binding)| {
            binding.is_bound().then_some(NamespaceEntry {
                record: *record,
                binding,
            })
        })
    }

    fn locate(&self, id: NamespaceId) -> Result<usize, usize> {
        self.entries
            .binary_search_by_key(&id, |(record, _)| record.id)
    }

    fn from_bound(
        &self,
        lower: u64,
        matches: impl Fn(NamespaceRecord) -> bool,
    ) -> Option<NamespaceEntry<'_, W>> {
        let offset = self
            .entries
            .partition_point(|(record, _)| record.id.get() < lower);
        self.entries[offset..].iter().find_map(|(record, binding)| {
            (matches(*record) && binding.is_bound()).then_some(NamespaceEntry {
                record: *record,
                binding,
            })
        })
    }

    /// Prepares a scan from the ABI's previous ID, before filtering output.
    ///
    /// A nonzero cursor seeks to the first ID at or above `previous + 1`
    /// in the selected tree. Only that entry is offered to `pin_active`;
    /// an inactive first entry fails the seek even if a later entry is
    /// active. The pin, if any, is returned to the caller to keep outside
    /// the lock. Zero starts at the beginning with no seek or pin.
    pub fn prepare_scan<P>(
        &self,
        selection: NamespaceSelection,
        previous: u64,
        pin_active: impl FnOnce(&W) -> Option<P>,
    ) -> Result<(NamespaceCursor, Option<P>), NamespaceSeekError> {
        // Linux computes last_id + 1 as a u64, including wrap for U64_MAX.
        let (lower, pin) = if previous == 0 {
            (0, None)
        } else {
            let head = self
                .from_bound(previous.wrapping_add(1), |record| {
                    selection.seek_matches(record)
                })
                .ok_or(NamespaceSeekError)?;
            let pin = pin_active(head.binding).ok_or(NamespaceSeekError)?;
            (head.record.id.get(), Some(pin))
        };
        Ok((
            NamespaceCursor {
                selection,
                lower: Some(lower),
            },
            pin,
        ))
    }
}

/// Scope and output mask for a namespace scan.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NamespaceSelection {
    owner: Option<NamespaceId>,
    types: NamespaceTypes,
}

impl NamespaceSelection {
    /// Selects an immediate owner or the global namespace tree, with a type mask.
    /// If present, the caller must resolve the owner as an active user namespace.
    pub const fn new(owner: Option<NamespaceId>, types: NamespaceTypes) -> Self {
        Self { owner, types }
    }

    fn seek_matches(self, record: NamespaceRecord) -> bool {
        if let Some(owner) = self.owner {
            record.owner == Some(owner)
        } else {
            self.types.0.count_ones() != 1 || self.types.matches(record.kind)
        }
    }

    fn output_matches(self, record: NamespaceRecord) -> bool {
        self.owner.is_none_or(|owner| record.owner == Some(owner))
            && self.types.matches(record.kind)
    }
}

/// The nonzero cursor could not seek to an active namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NamespaceSeekError;

/// Ordered result cursor that can resume after the index lock was released.
///
/// Selection checks owner and type, not activity or actor visibility. The
/// caller checks those for each result and may continue past a rejected entry.
pub struct NamespaceCursor {
    selection: NamespaceSelection,
    lower: Option<u64>,
}

impl NamespaceCursor {
    /// Returns the next bound result matching the requested scope and type.
    pub fn next<'a, W: NamespaceBinding>(
        &mut self,
        index: &'a NamespaceIndex<W>,
    ) -> Option<NamespaceEntry<'a, W>> {
        let next = index.from_bound(self.lower?, |record| self.selection.output_matches(record));
        self.lower = next
            .as_ref()
            .and_then(|entry| entry.record.id.get().checked_add(1));
        next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausted_namespace_allocator_never_wraps_or_reuses() {
        let allocator = NamespaceIdAllocator {
            next: AtomicU64::new(u64::MAX - 1),
        };
        assert_eq!(allocator.try_allocate().unwrap().get(), u64::MAX - 1);
        assert_eq!(allocator.try_allocate(), Err(NamespaceIdsExhausted));
        assert_eq!(allocator.try_allocate(), Err(NamespaceIdsExhausted));
    }
}
