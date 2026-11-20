//! SysV message queue objects and their namespace registry.
//!
//! This module owns payload order, permissions metadata, send/receive times,
//! removal state, queue limits, keys, and sequence-checked IDs. The caller
//! supplies serialized access, mapped credentials, PID/time samples and
//! scheduler wakeups; no current task, user address or platform handle is
//! consulted here. Runtime handles retained by the registry remain explicit.

use alloc::{collections::VecDeque, vec::Vec};

mod namespace;
mod queue;

pub use namespace::{MessageQueues, NamespaceSnapshot, NamespaceValueError, PublishError};
pub use queue::{
    MessageQueue, QueueRemoved, QueueSnapshot, ResourceLimitDenied, message_queue_byte_limit,
};

/// Default namespace queue count, per-queue bytes and individual payload limit.
pub const MSGMNI: usize = 32000;
pub const MSGMNB: usize = 16384;
pub const MSGMAX: usize = 8192;

/// The strictly positive type carried by a SysV message.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MessageType(i64);

impl MessageType {
    pub const fn new(value: i64) -> Option<Self> {
        if value > 0 { Some(Self(value)) } else { None }
    }

    pub const fn get(self) -> i64 {
        self.0
    }
}

/// A message whose payload is owned by the sender, queue, or receiver.
#[derive(Debug)]
pub struct Message {
    mtype: MessageType,
    payload: Vec<u8>,
}

impl Message {
    pub fn new(mtype: MessageType, payload: Vec<u8>) -> Self {
        Self { mtype, payload }
    }

    pub const fn mtype(&self) -> MessageType {
        self.mtype
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

/// Which queued message a receive would select.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MessageSelection {
    /// The oldest message, regardless of type.
    First,
    /// The oldest message with this type.
    Exact(i64),
    /// The oldest message with a different type.
    Except(i64),
    /// The oldest message with the lowest type no greater than this bound.
    LowestAtMost(i64),
    /// An ordinal `MSG_COPY` lookup, with the scratch buffer's capacity.
    CopyAt { index: usize, max_len: usize },
}

impl MessageSelection {
    /// Decode a destructive receive. `MSG_EXCEPT` only applies to positive
    /// types; Linux treats `i64::MIN` as a bound admitting every type.
    pub const fn by_type(requested: i64, except: bool) -> Self {
        if requested < 0 {
            Self::LowestAtMost(requested.saturating_neg())
        } else if requested == 0 {
            Self::First
        } else if except {
            Self::Except(requested)
        } else {
            Self::Exact(requested)
        }
    }
}

#[derive(Debug)]
pub enum SendError {
    /// A retained queue handle was removed from its namespace. Ownership of
    /// the unsent message stays with the caller, just as for a full queue.
    Removed(Message),
    /// The limit on bytes or message count would be exceeded. The sender can
    /// keep the still-owned message and retry after a receive or limit change.
    Full(Message),
    /// Allocation for a new queue entry failed.
    Allocation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReceiveError {
    /// An already-resolved queue was removed while the caller held its handle.
    Removed,
    /// The selected message exceeds the requested size without `MSG_NOERROR`.
    TooLarge,
    /// `MSG_COPY` cannot copy into its scratch buffer without truncating.
    CopyBufferTooSmall,
    /// Allocation for an owned `MSG_COPY` snapshot failed.
    Allocation,
}

#[derive(Debug)]
pub struct ReceivedMessage {
    /// The payload is already truncated to the receive size when applicable.
    pub message: Message,
    /// False for an ordinal copy, which leaves queue state unchanged.
    pub removed: bool,
}

/// The authoritative message order, payload bytes, and capacity for a queue.
///
/// Linux's `msg_qbytes` bounds both the payload byte count and the message
/// count; the latter keeps even zero-length messages bounded.
struct MessageStore {
    messages: VecDeque<Message>,
    bytes: usize,
    limit: usize,
}

impl MessageStore {
    pub const fn new(limit: usize) -> Self {
        Self {
            messages: VecDeque::new(),
            bytes: 0,
            limit,
        }
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub const fn bytes(&self) -> usize {
        self.bytes
    }

    pub const fn limit(&self) -> usize {
        self.limit
    }

    /// Apply an authorized limit change without evicting existing messages.
    pub fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    fn bytes_after_send(&self, payload_len: usize) -> Option<usize> {
        let bytes = self.bytes.checked_add(payload_len)?;
        (self.len() < self.limit && bytes <= self.limit).then_some(bytes)
    }

    /// Whether both queue limits admit a new message of this size.
    pub fn can_send(&self, payload_len: usize) -> bool {
        self.bytes_after_send(payload_len).is_some()
    }

    /// Append a message without changing occupancy if it cannot be enqueued.
    pub fn try_send(&mut self, message: Message) -> Result<(), SendError> {
        let Some(bytes) = self.bytes_after_send(message.payload.len()) else {
            return Err(SendError::Full(message));
        };
        self.messages
            .try_reserve(1)
            .map_err(|_| SendError::Allocation)?;
        self.messages.push_back(message);
        self.bytes = bytes;
        Ok(())
    }

    fn matching_index(&self, selection: MessageSelection) -> Option<usize> {
        match selection {
            MessageSelection::First => (!self.is_empty()).then_some(0),
            MessageSelection::Exact(mtype) => self
                .messages
                .iter()
                .position(|message| message.mtype.get() == mtype),
            MessageSelection::Except(mtype) => self
                .messages
                .iter()
                .position(|message| message.mtype.get() != mtype),
            MessageSelection::LowestAtMost(bound) => {
                let mut candidate = None;
                for (index, message) in self.messages.iter().enumerate() {
                    let mtype = message.mtype.get();
                    if mtype <= bound && candidate.is_none_or(|(_, best)| mtype < best) {
                        candidate = Some((index, mtype));
                        if mtype == 1 {
                            break;
                        }
                    }
                }
                candidate.map(|(index, _)| index)
            }
            MessageSelection::CopyAt { index, .. } => (index < self.len()).then_some(index),
        }
    }

    /// Whether a message matches, even if receive would fail its size check.
    /// This is also the predicate a sleeping receiver can use to retry.
    pub fn has_match(&self, selection: MessageSelection) -> bool {
        self.matching_index(selection).is_some()
    }

    /// Remove or snapshot the selected message before the caller copies it to
    /// userspace. `Ok(None)` means no match; a size or allocation error leaves
    /// the queue unchanged. `truncate` is Linux's `MSG_NOERROR`.
    pub fn try_receive(
        &mut self,
        selection: MessageSelection,
        buffer_len: usize,
        truncate: bool,
    ) -> Result<Option<ReceivedMessage>, ReceiveError> {
        let Some(index) = self.matching_index(selection) else {
            return Ok(None);
        };
        let queued = &self.messages[index];
        let len = queued.payload.len();
        if len > buffer_len && !truncate {
            return Err(ReceiveError::TooLarge);
        }

        if let MessageSelection::CopyAt { max_len, .. } = selection {
            // `MSG_NOERROR` suppresses the first check but copy_msg() still
            // rejects a source larger than the bounded scratch message.
            if len > buffer_len.min(max_len) {
                return Err(ReceiveError::CopyBufferTooSmall);
            }
            let mut payload = Vec::new();
            payload
                .try_reserve_exact(len)
                .map_err(|_| ReceiveError::Allocation)?;
            payload.extend_from_slice(&queued.payload);
            Ok(Some(ReceivedMessage {
                message: Message::new(queued.mtype, payload),
                removed: false,
            }))
        } else {
            let mut message = self.messages.remove(index).expect("matched index exists");
            self.bytes -= len;
            message.payload.truncate(buffer_len);
            Ok(Some(ReceivedMessage {
                message,
                removed: true,
            }))
        }
    }
}
