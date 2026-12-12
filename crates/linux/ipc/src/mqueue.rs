//! POSIX queues. The namespace lock serializes names, not queue operations.
//! A caller holds the individual queue lock through selection of a waiter and
//! handoff, then publishes wakeups and notifications after unlocking.

use alloc::{
    collections::{BTreeMap, TryReserveError},
    sync::Arc,
    vec::Vec,
};

/// Name bindings hold the same object as open descriptors and mqueuefs nodes.
/// Unlink removes only a binding, never invalidating a retained handle.
pub struct Names<K, Q>(BTreeMap<K, Arc<Q>>);

impl<K: Ord + Clone, Q> Names<K, Q> {
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub fn names(&self) -> impl ExactSizeIterator<Item = &K> {
        self.0.keys()
    }

    pub fn lookup(&self, name: &K) -> Option<Arc<Q>> {
        self.0.get(name).cloned()
    }

    /// Check access to an existing queue or build a fully charged queue
    /// before publishing it. The builder sees the current named queue count.
    pub fn open<E>(
        &mut self,
        name: &K,
        check: impl FnOnce(&Q) -> Result<(), E>,
        build: impl FnOnce(usize) -> Result<Arc<Q>, E>,
    ) -> Result<(Arc<Q>, bool), E> {
        if let Some(queue) = self.0.get(name) {
            check(queue)?;
            return Ok((queue.clone(), false));
        }
        let queue = build(self.0.len())?;
        self.0.insert(name.clone(), queue.clone());
        Ok((queue, true))
    }

    pub fn unlink<E>(
        &mut self,
        name: &K,
        check: impl FnOnce(&Q) -> Result<(), E>,
    ) -> Result<Option<Arc<Q>>, E> {
        if let Some(queue) = self.0.get(name) {
            check(queue)?;
            Ok(self.0.remove(name))
        } else {
            Ok(None)
        }
    }

    /// Descriptor installation failed after publication. Another task may
    /// already have unlinked this queue and published a different one.
    pub fn rollback(&mut self, name: &K, created: &Arc<Q>) {
        if self.0.get(name).is_some_and(|q| Arc::ptr_eq(q, created)) {
            self.0.remove(name);
        }
    }
}

impl<K: Ord + Clone, Q> Default for Names<K, Q> {
    fn default() -> Self {
        Self::new()
    }
}

/// Loaded message, including the sender identity sampled before blocking.
#[derive(Debug)]
pub struct Message<S> {
    pub priority: u32,
    pub sender: S,
    pub data: Vec<u8>,
}

pub enum Sent<S, N, R> {
    Direct(R, Message<S>),
    Queued { notify: Option<(N, S)> },
}

/// A single live queue. C is the runtime's RAII reservation: construction
/// failure refunds it, and neither unlink nor dequeue can detach it.
pub struct Queue<S, N, C> {
    max_messages: usize,
    message_size: usize,
    messages: Vec<Message<S>>,
    notification: Option<N>,
    _charge: C,
}

impl<S: Clone, N, C> Queue<S, N, C> {
    /// The caller validates attributes before charging the queue.
    pub fn try_new(
        max_messages: usize,
        message_size: usize,
        charge: C,
    ) -> Result<Self, TryReserveError> {
        let mut messages = Vec::new();
        messages.try_reserve_exact(max_messages)?;
        Ok(Self {
            max_messages,
            message_size,
            messages,
            notification: None,
            _charge: charge,
        })
    }

    pub fn max_messages(&self) -> usize {
        self.max_messages
    }

    pub fn message_size(&self) -> usize {
        self.message_size
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.len() == self.max_messages
    }

    pub fn notification(&self) -> Option<&N> {
        self.notification.as_ref()
    }

    /// Return a rejected reservation intact for cleanup outside the lock.
    pub fn register(&mut self, notification: N) -> Result<(), N> {
        if self.notification.is_some() {
            return Err(notification);
        }
        self.notification = Some(notification);
        Ok(())
    }

    pub fn detach_if(&mut self, matches: impl FnOnce(&N) -> bool) -> Option<N> {
        self.notification.take_if(|n| matches(n))
    }

    fn insert(&mut self, message: Message<S>) {
        // Insert *after* all equal priorities. FIFO needs no wrapping sequence
        // counter, even if the queue never drains.
        let index = self
            .messages
            .partition_point(|m| m.priority >= message.priority);
        self.messages.insert(index, message);
    }

    /// The caller checks priority and size before usercopy. A full queue
    /// returns the staged message untouched, without selecting a receiver.
    /// Direct handoff never makes the queue readable or consumes mq_notify.
    pub fn send<R>(
        &mut self,
        message: Message<S>,
        next_receiver: impl FnOnce() -> Option<R>,
    ) -> Result<Sent<S, N, R>, Message<S>> {
        if self.is_full() {
            return Err(message);
        }
        if let Some(receiver) = next_receiver() {
            return Ok(Sent::Direct(receiver, message));
        }
        let notify = if self.is_empty() {
            self.notification
                .take()
                .map(|n| (n, message.sender.clone()))
        } else {
            None
        };
        self.insert(message);
        Ok(Sent::Queued { notify })
    }

    /// Commit before copyout. Transfer the freed slot to a parked sender if
    /// present, without creating a writable edge or firing mq_notify.
    pub fn receive<W>(
        &mut self,
        refill: impl FnOnce() -> Option<(W, Message<S>)>,
    ) -> Option<(Message<S>, Option<W>)> {
        if self.is_empty() {
            return None;
        }
        let message = self.messages.remove(0);
        let sender = refill().map(|(waiter, staged)| {
            self.insert(staged);
            waiter
        });
        Some((message, sender))
    }
}
