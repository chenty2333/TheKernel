//! SysV shared-memory segment registry for one IPC namespace.
//!
//! This owns Linux-style key lookup, sequence-checked identity, raw slot
//! lookup for `SHM_STAT`, and reserved page accounting. The adapter owns locks,
//! credentials, physical backing, attachments, and the decision to remove a
//! segment after its final attachment. Behavior reference: Linux 7.2.3
//! `ipc/shm.c` and `ipc/util.c`.

use hashbrown::HashMap;

use crate::{IpcId, IpcIdTable, ipcid_to_idx};

struct Segment<T> {
    id: IpcId,
    key: Option<i32>,
    pages: usize,
    value: T,
}

/// Errors returned before a new segment is published.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublishError<E> {
    /// The key is still published by another segment.
    KeyExists,
    /// No identifier is available, or the new page charge is unrepresentable.
    NoSpace,
    /// Table capacity could not be reserved.
    NoMemory,
    /// The adapter could not construct the new object.
    Build(E),
}

/// An inconsistent internal page balance, which prevents removal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageAccountingError;

/// Allocated IDs, searchable keys, and reserved pages for live SHM segments.
///
/// Creation and removal update both indexes and the page balance under the
/// caller's namespace lock. Removing only a key does not remove its segment.
pub struct ShmSegments<T> {
    by_index: HashMap<i32, Segment<T>>,
    by_key: HashMap<i32, i32>,
    pages: usize,
    ids: IpcIdTable,
}

impl<T> ShmSegments<T> {
    /// Empty namespace registry.
    pub fn new() -> Self {
        Self {
            by_index: HashMap::new(),
            by_key: HashMap::new(),
            pages: 0,
            ids: IpcIdTable::new(),
        }
    }

    /// Number of live segments, including those waiting for final detach.
    pub fn len(&self) -> usize {
        self.by_index.len()
    }

    /// Whether there are any live segments.
    pub fn is_empty(&self) -> bool {
        self.by_index.is_empty()
    }

    /// Sum of reserved pages, including segments waiting for final detach.
    pub const fn total_pages(&self) -> usize {
        self.pages
    }

    /// Highest occupied slot, or -1 when no segments are published.
    pub const fn max_index(&self) -> i32 {
        self.ids.max_index()
    }

    /// Published raw identifier for a non-private key.
    pub fn id_for_key(&self, key: i32) -> Option<i32> {
        self.by_key.get(&key).copied()
    }

    /// Look up a raw slot, independent of the segment's sequence number.
    pub fn get_by_index(&self, index: i32) -> Option<&T> {
        self.by_index.get(&index).map(|segment| &segment.value)
    }

    /// Look up a published identifier, rejecting a stale sequence or slot.
    pub fn get_by_id(&self, id: i32) -> Option<&T> {
        self.by_index
            .get(&ipcid_to_idx(id))
            .filter(|segment| segment.id.raw() == id)
            .map(|segment| &segment.value)
    }

    /// Iterate over live objects with their published identifiers.
    pub fn entries(&self) -> impl Iterator<Item = (i32, &T)> {
        self.by_index
            .values()
            .map(|segment| (segment.id.raw(), &segment.value))
    }

    /// Reserve and publish a segment. Pass no key for `IPC_PRIVATE`.
    ///
    /// The adapter takes any one-time requested ID only after reserving index
    /// capacity. Neither a failed identifier allocation nor a failed builder
    /// leaves a live key, page charge, or advanced cursor in this registry.
    /// The builder must not publish its object through other indexes.
    pub fn try_publish<E>(
        &mut self,
        key: Option<i32>,
        pages: usize,
        take_requested_id: impl FnOnce() -> Option<i32>,
        build: impl FnOnce(IpcId) -> Result<T, E>,
    ) -> Result<IpcId, PublishError<E>> {
        if key.is_some_and(|key| self.by_key.contains_key(&key)) {
            return Err(PublishError::KeyExists);
        }
        let total = self.pages.checked_add(pages).ok_or(PublishError::NoSpace)?;
        self.by_index
            .try_reserve(1)
            .map_err(|_| PublishError::NoMemory)?;
        if key.is_some() {
            self.by_key
                .try_reserve(1)
                .map_err(|_| PublishError::NoMemory)?;
        }
        let mut ids = self.ids;
        let id = ids
            .allocate(take_requested_id(), |index| {
                self.by_index.contains_key(&index)
            })
            .map_err(|_| PublishError::NoSpace)?;
        let value = build(id).map_err(PublishError::Build)?;

        self.by_index.insert(
            id.index(),
            Segment {
                id,
                key,
                pages,
                value,
            },
        );
        if let Some(key) = key {
            self.by_key.insert(key, id.raw());
        }
        self.pages = total;
        self.ids = ids;
        Ok(id)
    }

    /// Unlink a live segment's key without retiring its ID or page charge.
    /// Stale IDs and already-private segments are no-ops.
    pub fn unlink(&mut self, id: i32) -> bool {
        let key = self
            .by_index
            .get_mut(&ipcid_to_idx(id))
            .filter(|segment| segment.id.raw() == id)
            .and_then(|segment| segment.key.take());
        if let Some(key) = key {
            self.by_key.remove(&key);
            true
        } else {
            false
        }
    }

    /// Remove a live segment and refund its own reserved page charge.
    /// A stale or absent ID never mutates the key, charge, or slot occupant.
    pub fn remove(&mut self, id: i32) -> Result<Option<T>, PageAccountingError> {
        let index = ipcid_to_idx(id);
        let Some(segment) = self
            .by_index
            .get(&index)
            .filter(|segment| segment.id.raw() == id)
        else {
            return Ok(None);
        };
        let total = self
            .pages
            .checked_sub(segment.pages)
            .ok_or(PageAccountingError)?;
        self.unlink(id);
        let segment = self
            .by_index
            .remove(&index)
            .expect("published slot was checked");
        self.ids
            .release(index, |candidate| self.by_index.contains_key(&candidate));
        self.pages = total;
        Ok(Some(segment.value))
    }
}

impl<T> Default for ShmSegments<T> {
    fn default() -> Self {
        Self::new()
    }
}
