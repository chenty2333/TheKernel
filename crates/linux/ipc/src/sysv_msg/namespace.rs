//! Per-namespace message-queue identity, publication and accounting.

use alloc::collections::BTreeMap;

use super::{MSGMNI, QueueSnapshot};
use crate::{IPCMNI, IpcId, IpcIdTable, ipcid_to_idx};

struct Entry<T> {
    id: IpcId,
    key: Option<i32>,
    handle: T,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublishError<E> {
    KeyExists,
    NoSpace,
    Build(E),
}

/// Invalid msgmni or msg_next_id sysctl value; no state was changed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NamespaceValueError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NamespaceSnapshot {
    pub queues: usize,
    pub messages: usize,
    pub bytes: usize,
}

/// Owns the indexes, cyclic ID allocator, one-shot requested ID and queue
/// ceiling. T is only the runtime's retained object handle: lookups and
/// unpublication never ask it to decide identity or allocate another ID.
/// The caller serializes this namespace independently of each queue lock.
pub struct MessageQueues<T> {
    by_index: BTreeMap<i32, Entry<T>>,
    by_key: BTreeMap<i32, i32>,
    ids: IpcIdTable,
    next_id: i32,
    limit: usize,
}

impl<T> MessageQueues<T> {
    pub const fn new() -> Self {
        Self {
            by_index: BTreeMap::new(),
            by_key: BTreeMap::new(),
            ids: IpcIdTable::new(),
            next_id: -1,
            limit: MSGMNI,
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
    pub const fn limit(&self) -> usize {
        self.limit
    }
    pub const fn requested_id(&self) -> i32 {
        self.next_id
    }

    pub fn set_limit(&mut self, value: usize) -> Result<(), NamespaceValueError> {
        if value > IPCMNI as usize {
            return Err(NamespaceValueError);
        }
        self.limit = value;
        Ok(())
    }
    pub fn set_requested_id(&mut self, value: i32) -> Result<(), NamespaceValueError> {
        if value < 0 {
            return Err(NamespaceValueError);
        }
        self.next_id = value;
        Ok(())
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

    /// Publish both indexes and the allocated ID together. IPC_PRIVATE has no
    /// key index. A failed build leaves no live ID or key; like IPC allocation,
    /// an attempted requested ID is consumed even when creation cannot finish.
    pub fn try_publish<E>(
        &mut self,
        key: Option<i32>,
        build: impl FnOnce(IpcId) -> Result<T, E>,
    ) -> Result<IpcId, PublishError<E>> {
        if key.is_some_and(|key| self.by_key.contains_key(&key)) {
            return Err(PublishError::KeyExists);
        }
        if self.len() >= self.limit {
            return Err(PublishError::NoSpace);
        }
        let requested = core::mem::replace(&mut self.next_id, -1);
        let mut ids = self.ids;
        let id = ids
            .allocate((requested >= 0).then_some(requested), |index| {
                self.by_index.contains_key(&index)
            })
            .map_err(|_| PublishError::NoSpace)?;
        let handle = build(id).map_err(PublishError::Build)?;
        self.by_index.insert(id.index(), Entry { id, key, handle });
        if let Some(key) = key {
            self.by_key.insert(key, id.raw());
        }
        self.ids = ids;
        Ok(id)
    }

    /// Unpublish the exact object only. A stale remover can never remove a
    /// later sequence occupying the same slot or erase its key.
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

    /// INFO occupancy counts only nonremoved payloads, while the queue count
    /// includes every still-published ID, matching the separate object/table
    /// removal critical sections. Snapshot acquisition may take the runtime
    /// object lock; it does not decide or mutate namespace policy.
    pub fn statistics(&self, mut snapshot: impl FnMut(&T) -> QueueSnapshot) -> NamespaceSnapshot {
        let mut result = NamespaceSnapshot {
            queues: self.len(),
            messages: 0,
            bytes: 0,
        };
        for entry in self.by_index.values() {
            let queue = snapshot(&entry.handle);
            if !queue.removed {
                result.messages += queue.messages;
                result.bytes += queue.bytes;
            }
        }
        result
    }
}

impl<T> Default for MessageQueues<T> {
    fn default() -> Self {
        Self::new()
    }
}
