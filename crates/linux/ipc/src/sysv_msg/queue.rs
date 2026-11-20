//! One message queue's complete mutable Linux state; caller serialized.

use super::{
    MSGMNB, Message, MessageSelection, MessageStore, ReceiveError, ReceivedMessage, SendError,
};
use crate::{IpcId, IpcPermission};

/// A consistent object snapshot, before namespace-dependent PID rendering or
/// native ABI padding is applied by the syscall adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueueSnapshot {
    pub id: IpcId,
    pub key: i32,
    pub permission: IpcPermission,
    pub send_time: i64,
    pub receive_time: i64,
    pub change_time: i64,
    pub last_sender: i32,
    pub last_receiver: i32,
    pub messages: usize,
    pub bytes: usize,
    pub limit: usize,
    pub removed: bool,
}

/// A retained queue cannot be changed after IPC_RMID.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueueRemoved;

/// Raising qbytes above the default requires CAP_SYS_RESOURCE.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceLimitDenied;

/// `msgctl_down()` receives qbytes as signed C int, compares it as unsigned
/// against msg_ctlmnb, then sign-extends it into the native unsigned long.
/// Do this resource check before asking the adapter to map new owner IDs.
pub const fn message_queue_byte_limit(
    qbytes: i32,
    resource_override: bool,
) -> Result<usize, ResourceLimitDenied> {
    if qbytes as u32 > MSGMNB as u32 && !resource_override {
        Err(ResourceLimitDenied)
    } else {
        Ok(qbytes as i64 as usize)
    }
}

/// Payloads, metadata and lifetime state have one owner. Runtime locking and
/// wait queues wrap this object; they do not duplicate any of its state.
pub struct MessageQueue {
    id: IpcId,
    key: i32,
    permission: IpcPermission,
    send_time: i64,
    receive_time: i64,
    change_time: i64,
    last_sender: i32,
    last_receiver: i32,
    messages: MessageStore,
    removed: bool,
}

impl MessageQueue {
    pub const fn new(
        id: IpcId,
        key: i32,
        permission: IpcPermission,
        limit: usize,
        now: i64,
    ) -> Self {
        Self {
            id,
            key,
            permission,
            send_time: 0,
            receive_time: 0,
            change_time: now,
            last_sender: 0,
            last_receiver: 0,
            messages: MessageStore::new(limit),
            removed: false,
        }
    }

    pub const fn id(&self) -> IpcId {
        self.id
    }
    pub const fn key(&self) -> i32 {
        self.key
    }
    pub const fn permission(&self) -> IpcPermission {
        self.permission
    }
    pub const fn is_removed(&self) -> bool {
        self.removed
    }
    pub fn len(&self) -> usize {
        self.messages.len()
    }
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
    pub const fn bytes(&self) -> usize {
        self.messages.bytes()
    }
    pub const fn limit(&self) -> usize {
        self.messages.limit()
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        QueueSnapshot {
            id: self.id,
            key: self.key,
            permission: self.permission,
            send_time: self.send_time,
            receive_time: self.receive_time,
            change_time: self.change_time,
            last_sender: self.last_sender,
            last_receiver: self.last_receiver,
            messages: self.len(),
            bytes: self.bytes(),
            limit: self.limit(),
            removed: self.removed,
        }
    }

    /// Commit mapped owner IDs and an authorized byte limit together. The
    /// creator, identifier, and existing payloads survive a lowered limit.
    pub fn update_attributes(
        &mut self,
        uid: u32,
        gid: u32,
        mode: u16,
        limit: usize,
        now: i64,
    ) -> Result<(), QueueRemoved> {
        if self.removed {
            return Err(QueueRemoved);
        }
        self.permission.uid = uid;
        self.permission.gid = gid;
        self.permission.mode = (self.permission.mode & !0o777) | (mode & 0o777);
        self.messages.set_limit(limit);
        self.change_time = now;
        Ok(())
    }

    /// Commit removal before the adapter wakes blocked tasks and unpublishes
    /// the ID. Payload ownership lasts until the last retained object drops.
    pub fn mark_removed(&mut self, now: i64) -> bool {
        if self.removed {
            return false;
        }
        self.removed = true;
        self.change_time = now;
        true
    }

    pub fn can_send(&self, bytes: usize) -> bool {
        !self.removed && self.messages.can_send(bytes)
    }

    /// A blocked sender must retry on capacity *or removal*, to observe EIDRM.
    pub fn send_ready(&self, bytes: usize) -> bool {
        self.removed || self.messages.can_send(bytes)
    }

    pub fn has_match(&self, selection: MessageSelection) -> bool {
        !self.removed && self.messages.has_match(selection)
    }

    /// A blocked receiver must retry even if removal left no matching message.
    pub fn receive_ready(&self, selection: MessageSelection) -> bool {
        self.removed || self.messages.has_match(selection)
    }

    /// The adapter checks access before this lifecycle/occupancy transition.
    /// Successful publication changes sender metadata; failed sends do not.
    pub fn try_send(&mut self, message: Message, sender: i32, now: i64) -> Result<(), SendError> {
        if self.removed {
            return Err(SendError::Removed(message));
        }
        self.messages.try_send(message)?;
        self.last_sender = sender;
        self.send_time = now;
        Ok(())
    }

    /// Remove before usercopy, or snapshot MSG_COPY without touching receive
    /// metadata. Size/allocation failures leave both payload and metadata intact.
    pub fn try_receive(
        &mut self,
        selection: MessageSelection,
        length: usize,
        truncate: bool,
        receiver: i32,
        now: i64,
    ) -> Result<Option<ReceivedMessage>, ReceiveError> {
        if self.removed {
            return Err(ReceiveError::Removed);
        }
        let received = self.messages.try_receive(selection, length, truncate)?;
        if received.as_ref().is_some_and(|received| received.removed) {
            self.last_receiver = receiver;
            self.receive_time = now;
        }
        Ok(received)
    }
}
