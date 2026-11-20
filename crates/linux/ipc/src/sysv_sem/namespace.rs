//! Semaphore namespace identity and dual-index publication.

use alloc::collections::BTreeMap;

use super::SemSetSnapshot;
use crate::{IpcId, IpcIdTable, ipcid_to_idx};

struct Entry<T> {
    id: IpcId,
    key: Option<i32>,
    handle: T,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SemPublishError<E> {
    KeyExists,
    NoSpace,
    Build(E),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SemNamespaceSnapshot {
    pub arrays: usize,
    pub semaphores: usize,
}

/// Owns key/index membership and cyclic sequence allocation. The retained T
/// only supplies runtime locking/waiting. A snapshot callback may lock T but
/// never decides namespace identity or changes semaphore policy.
pub struct SemaphoreSets<T> {
    by_index: BTreeMap<i32, Entry<T>>,
    by_key: BTreeMap<i32, i32>,
    ids: IpcIdTable,
}

impl<T> SemaphoreSets<T> {
    pub const fn new() -> Self {
        Self {
            by_index: BTreeMap::new(),
            by_key: BTreeMap::new(),
            ids: IpcIdTable::new(),
        }
    }
    pub fn len(&self) -> usize {
        self.by_index.len()
    }
    pub fn is_empty(&self) -> bool {
        self.by_index.is_empty()
    }
    pub const fn max_index(&self) -> i32 {
        self.ids.max_index()
    }
    pub fn id_for_key(&self, key: i32) -> Option<i32> {
        self.by_key.get(&key).copied()
    }
    pub fn get_by_index(&self, index: i32) -> Option<&T> {
        self.by_index.get(&index).map(|entry| &entry.handle)
    }
    pub fn get_by_id(&self, id: i32) -> Option<&T> {
        self.by_index
            .get(&ipcid_to_idx(id))
            .filter(|entry| entry.id.raw() == id)
            .map(|entry| &entry.handle)
    }
    pub fn entries(&self) -> impl Iterator<Item = (IpcId, &T)> {
        self.by_index
            .values()
            .map(|entry| (entry.id, &entry.handle))
    }
    /// Publish one requested/cyclic identifier and both indexes together.
    /// The adapter consumes its namespace's one-shot next-ID sysctl before
    /// calling, and checks its live semaphore/set limits under the same lock.
    pub fn try_publish<E>(
        &mut self,
        key: Option<i32>,
        requested: Option<i32>,
        build: impl FnOnce(IpcId) -> Result<T, E>,
    ) -> Result<IpcId, SemPublishError<E>> {
        if key.is_some_and(|key| self.by_key.contains_key(&key)) {
            return Err(SemPublishError::KeyExists);
        }
        let mut ids = self.ids;
        let id = ids
            .allocate(requested, |index| self.by_index.contains_key(&index))
            .map_err(|_| SemPublishError::NoSpace)?;
        let handle = build(id).map_err(SemPublishError::Build)?;
        self.by_index.insert(id.index(), Entry { id, key, handle });
        if let Some(key) = key {
            self.by_key.insert(key, id.raw());
        }
        self.ids = ids;
        Ok(id)
    }
    /// Remove only this sequence; a stale identifier cannot unpublish a later
    /// occupant or its key after index reuse.
    pub fn remove(&mut self, id: i32) -> Option<T> {
        let index = ipcid_to_idx(id);
        if self.by_index.get(&index)?.id.raw() != id {
            return None;
        }
        let entry = self.by_index.remove(&index)?;
        if let Some(key) = entry.key {
            self.by_key.remove(&key);
        }
        self.ids
            .release(index, |index| self.by_index.contains_key(&index));
        Some(entry.handle)
    }
    pub fn statistics(
        &self,
        mut snapshot: impl FnMut(&T) -> SemSetSnapshot,
    ) -> SemNamespaceSnapshot {
        let mut result = SemNamespaceSnapshot::default();
        for entry in self.by_index.values() {
            let set = snapshot(&entry.handle);
            if !set.removed {
                result.arrays += 1;
                result.semaphores += set.semaphores;
            }
        }
        result
    }
}
impl<T> Default for SemaphoreSets<T> {
    fn default() -> Self {
        Self::new()
    }
}
