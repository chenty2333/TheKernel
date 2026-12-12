//! A context is serialized by its adapter's lock. No provider callback or
//! eventfd signal is needed inside the critical section.

use alloc::{
    collections::{BTreeMap, VecDeque, btree_map::Entry},
    sync::Arc,
};
use core::sync::atomic::{AtomicU64, Ordering};

use crate::{AioError, IoEvent, cancelled_completion, event_budget::EventBudget};

// Independent of the reusable userspace context ID and of the address of a
// movable ContextState. Old submissions must never bind to a new context.
static NEXT_CONTEXT: AtomicU64 = AtomicU64::new(1);

/// Outcome of the operation's atomic terminal claim, including a cooperative
/// cancellation that raced worker completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Terminal {
    Completed(i64),
    Cancelled,
    /// Worker publication failed. Return the credit without a CQE unless
    /// the operation's atomic claim observes a successful io_cancel.
    SubmissionFailed,
}

/// The identity and operation token carried by a retained provider request.
/// The object (userspace iocb address) must be stable for the request's life.
pub trait RetainedRequest {
    fn object(&self) -> u64;
    fn data(&self) -> u64;
    fn is_poll(&self) -> bool;
    fn begin_issue(&self) -> bool;
    fn claim_terminal(&self, proposed: Terminal) -> Option<Terminal>;
    fn request_cancel(&self);
}

struct Charge<'a> {
    budget: &'a EventBudget,
    capacity: usize,
}

impl Drop for Charge<'_> {
    fn drop(&mut self) {
        self.budget.release(self.capacity);
    }
}

/// Only unregistered slots belong to a batch. As soon as a request is
/// visible to io_cancel, the batch can no longer release its credit.
#[must_use = "return unused slots to the originating context with finish_submit"]
#[derive(Debug)]
pub struct Submission {
    context: u64,
    remaining: usize,
}

impl Submission {
    pub fn remaining(&self) -> usize {
        self.remaining
    }
}

/// Capacity is partitioned into unused slots, outstanding batch reservations,
/// registered requests, and unread events. No second in-flight count shadows
/// the request map.
pub struct ContextState<'a, R> {
    id: u64,
    charge: Option<Charge<'a>>,
    reserved: usize,
    requests: BTreeMap<u64, Arc<R>>,
    events: VecDeque<IoEvent>,
}

impl<'a, R: RetainedRequest> ContextState<'a, R> {
    pub fn new(budget: &'a EventBudget, capacity: usize) -> Result<Self, AioError> {
        if capacity == 0 {
            return Err(AioError::InvalidEntries);
        }
        budget.try_reserve(capacity)?;
        let charge = Charge { budget, capacity };
        let id = NEXT_CONTEXT
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
            .map_err(|_| AioError::Limit)?;
        // Each registered request already owns a completion credit. Back
        // every credit before publication so completion never grows the CQ
        // after taking the irreversible terminal claim.
        let mut events = VecDeque::new();
        events
            .try_reserve_exact(capacity)
            .map_err(|_| AioError::NoMemory)?;
        Ok(Self {
            id,
            charge: Some(charge),
            reserved: 0,
            requests: BTreeMap::new(),
            events,
        })
    }

    pub fn accepting(&self) -> bool {
        self.charge.is_some()
    }

    pub fn reserve(&mut self, requested: usize) -> Result<Submission, AioError> {
        let capacity = self.charge.as_ref().ok_or(AioError::Busy)?.capacity;
        let available = capacity - self.reserved - self.requests.len() - self.events.len();
        if available == 0 && requested != 0 {
            return Err(AioError::Limit);
        }
        let remaining = requested.min(available);
        self.reserved += remaining;
        Ok(Submission {
            context: self.id,
            remaining,
        })
    }

    /// Return a mismatched batch intact so its owner can still refund it.
    pub fn finish_submit(&mut self, batch: Submission) -> Result<(), Submission> {
        if batch.context != self.id {
            return Err(batch);
        }
        self.reserved -= batch.remaining;
        Ok(())
    }

    pub fn register(&mut self, batch: &mut Submission, request: &Arc<R>) -> Result<(), AioError> {
        if batch.context != self.id {
            return Err(AioError::WrongContext);
        }
        if !self.accepting() || batch.remaining == 0 {
            return Err(AioError::Busy);
        }
        let Entry::Vacant(slot) = self.requests.entry(request.object()) else {
            return Err(AioError::Busy);
        };
        slot.insert(request.clone());
        batch.remaining -= 1;
        self.reserved -= 1;
        Ok(())
    }

    pub fn lookup(&self, object: u64) -> Option<&Arc<R>> {
        self.requests.get(&object)
    }

    pub fn begin_issue(&self, request: &Arc<R>) -> bool {
        self.lookup(request.object())
            .is_some_and(|current| Arc::ptr_eq(current, request))
            && request.begin_issue()
    }

    /// Compare the retained allocation, not just the reusable iocb address.
    /// A failed worker spawn, a worker and io_cancel all contend for this
    /// same removal, even if user space has already reused the address.
    fn take_terminal(&mut self, request: &Arc<R>, proposed: Terminal) -> Option<Terminal> {
        let Entry::Occupied(entry) = self.requests.entry(request.object()) else {
            return None;
        };
        if !Arc::ptr_eq(entry.get(), request) {
            return None;
        }
        let outcome = request.claim_terminal(proposed)?;
        entry.remove();
        Some(outcome)
    }

    /// Returns the sole permission to signal the request's eventfd.
    pub fn complete(&mut self, request: &Arc<R>, proposed: Terminal) -> bool {
        let Some(outcome) = self.take_terminal(request, proposed) else {
            return false;
        };
        let result = match outcome {
            Terminal::Completed(result) => result,
            Terminal::Cancelled => cancelled_completion(request.is_poll()),
            Terminal::SubmissionFailed => return false,
        };
        self.events.push_back(IoEvent {
            data: request.data(),
            object: request.object(),
            result,
            result2: 0,
        });
        true
    }

    pub fn ready(&self) -> usize {
        self.events.len()
    }

    /// Commit only the prefix successfully copied to user memory.
    pub fn copy_events<E>(
        &mut self,
        max: usize,
        mut copy: impl FnMut(usize, IoEvent) -> Result<(), E>,
    ) -> Result<usize, E> {
        let count = max.min(self.events.len());
        for index in 0..count {
            if let Err(error) = copy(index, self.events[0]) {
                return if index == 0 { Err(error) } else { Ok(index) };
            }
            self.events.pop_front();
        }
        Ok(count)
    }

    /// Detach all live requests at once. Outstanding batches may still return
    /// their unused slots, but cannot register, issue, or publish any more.
    pub fn close(&mut self) -> Option<Retired<'a, R>> {
        let charge = self.charge.take()?;
        Some(Retired {
            _events: core::mem::take(&mut self.events),
            _charge: charge,
            requests: core::mem::take(&mut self.requests),
        })
    }
}

/// Holds capacity until detached providers have been retired. Late workers
/// can keep their own references without pinning the context's budget.
#[must_use = "cancel detached requests outside the context and registry locks"]
pub struct Retired<'a, R> {
    // Free the CQ outside the lock, before returning its budget charge,
    // even if a late worker keeps the detached context alive.
    _events: VecDeque<IoEvent>,
    _charge: Charge<'a>,
    requests: BTreeMap<u64, Arc<R>>,
}

impl<R: RetainedRequest> Retired<'_, R> {
    pub fn cancel(self, mut retire_provider: impl FnMut(Arc<R>)) {
        for request in self.requests.values() {
            request.request_cancel();
            let claimed = request.claim_terminal(Terminal::Cancelled);
            debug_assert!(claimed.is_some(), "live request without terminal claim");
        }
        for request in self.requests.into_values() {
            retire_provider(request);
        }
    }
}

#[cfg(test)]
mod tests {
    use core::sync::atomic::{AtomicBool, Ordering::Relaxed};

    use super::*;

    struct Request {
        object: u64,
        poll: bool,
        cancelled: AtomicBool,
        terminal: AtomicBool,
    }

    impl Request {
        fn new(object: u64, poll: bool) -> Arc<Self> {
            Arc::new(Self {
                object,
                poll,
                cancelled: AtomicBool::new(false),
                terminal: AtomicBool::new(false),
            })
        }
    }

    impl RetainedRequest for Request {
        fn object(&self) -> u64 {
            self.object
        }

        fn data(&self) -> u64 {
            self.object + 10
        }

        fn is_poll(&self) -> bool {
            self.poll
        }

        fn begin_issue(&self) -> bool {
            !self.cancelled.load(Relaxed) && !self.terminal.load(Relaxed)
        }

        fn request_cancel(&self) {
            self.cancelled.store(true, Relaxed);
        }

        fn claim_terminal(&self, proposed: Terminal) -> Option<Terminal> {
            assert!(!self.terminal.swap(true, Relaxed), "double terminal claim");
            Some(if self.cancelled.load(Relaxed) {
                Terminal::Cancelled
            } else {
                proposed
            })
        }
    }

    #[test]
    fn batches_are_bound_to_their_context_even_after_a_move() {
        let budget = EventBudget::new(4);
        let mut first = ContextState::new(&budget, 2).unwrap();
        let mut second = ContextState::new(&budget, 2).unwrap();
        let mut batch = first.reserve(2).unwrap();
        let other = second.reserve(1).unwrap();
        core::mem::swap(&mut first, &mut second);
        let request = Request::new(1, false);
        assert_eq!(
            first.register(&mut batch, &request),
            Err(AioError::WrongContext)
        );
        assert!(first.lookup(1).is_none());
        let mut batch = first.finish_submit(batch).unwrap_err();
        assert_eq!(batch.remaining(), 2);
        let spare = first.reserve(2).unwrap();
        assert_eq!(spare.remaining(), 1);
        first.finish_submit(spare).unwrap();
        first.finish_submit(other).unwrap();
        assert_eq!(second.reserve(1).unwrap_err(), AioError::Limit);
        second.register(&mut batch, &request).unwrap();
        second.finish_submit(batch).unwrap();
        assert!(second.complete(&request, Terminal::Completed(1)));
        let spare = second.reserve(2).unwrap();
        assert_eq!(spare.remaining(), 1);
        second.finish_submit(spare).unwrap();
    }

    #[test]
    fn failed_cq_allocation_refunds_the_budget() {
        let budget = EventBudget::new(usize::MAX);
        assert!(matches!(
            ContextState::<Request>::new(&budget, usize::MAX),
            Err(AioError::NoMemory)
        ));
        assert_eq!(budget.occupied(), 0);
    }

    #[test]
    fn failed_spawn_publishes_only_if_cancellation_already_won() {
        for poll in [false, true] {
            for cancelled in [false, true] {
                let budget = EventBudget::new(1);
                let mut state = ContextState::new(&budget, 1).unwrap();
                let mut batch = state.reserve(1).unwrap();
                let request = Request::new(1, poll);
                state.register(&mut batch, &request).unwrap();
                if cancelled {
                    // io_cancel won the operation but has not yet taken the
                    // context lock to post its event.
                    request.request_cancel();
                }
                assert_eq!(
                    state.complete(&request, Terminal::SubmissionFailed),
                    cancelled
                );
                state.finish_submit(batch).unwrap();
                assert!(!state.complete(&request, Terminal::Cancelled));
                assert!(state.lookup(1).is_none());
                if cancelled {
                    assert_eq!(state.reserve(1).unwrap_err(), AioError::Limit);
                }
                assert_eq!(
                    state.copy_events(2, |_, event| {
                        assert_eq!(event.result, if poll { 0 } else { -crate::ECANCELED });
                        Ok::<_, ()>(())
                    }),
                    Ok(usize::from(cancelled))
                );
                let next = state.reserve(1).unwrap();
                state.finish_submit(next).unwrap();
            }
        }
    }

    #[test]
    fn cancellation_before_failed_spawn_does_not_release_a_concurrent_credit() {
        let budget = EventBudget::new(3);
        let mut state = ContextState::new(&budget, 3).unwrap();
        let mut first = state.reserve(2).unwrap();
        let second = state.reserve(2).unwrap();
        assert_eq!(second.remaining(), 1);
        let request = Request::new(1, true);
        state.register(&mut first, &request).unwrap();
        request.request_cancel();
        assert!(state.complete(&request, Terminal::Completed(32)));
        assert!(!state.complete(&request, Terminal::Cancelled));
        assert!(!state.complete(&request, Terminal::SubmissionFailed));
        state.finish_submit(first).unwrap();
        // One unread CQE, one concurrent reservation and one unused slot.
        let third = state.reserve(3).unwrap();
        assert_eq!(third.remaining(), 1);
        assert_eq!(state.reserve(1).unwrap_err(), AioError::Limit);
        state.finish_submit(second).unwrap();
        state.finish_submit(third).unwrap();
        assert_eq!(
            state.copy_events(1, |_, event| {
                assert_eq!(
                    event,
                    IoEvent {
                        data: 11,
                        object: 1,
                        result: 0,
                        result2: 0
                    }
                );
                Ok::<_, ()>(())
            }),
            Ok(1)
        );
    }

    #[test]
    fn duplicate_registration_and_stale_workers_leave_replacement_intact() {
        let budget = EventBudget::new(2);
        let mut state = ContextState::new(&budget, 2).unwrap();
        let mut batch = state.reserve(2).unwrap();
        let old = Request::new(1, false);
        let replacement = Request::new(1, false);
        state.register(&mut batch, &old).unwrap();
        assert_eq!(
            state.register(&mut batch, &replacement),
            Err(AioError::Busy)
        );
        assert!(!state.complete(&old, Terminal::SubmissionFailed));
        state.register(&mut batch, &replacement).unwrap();
        state.finish_submit(batch).unwrap();
        assert!(!state.begin_issue(&old));
        assert!(!state.complete(&old, Terminal::Completed(3)));
        assert!(!state.complete(&old, Terminal::SubmissionFailed));
        assert!(state.begin_issue(&replacement));
        assert!(state.complete(&replacement, Terminal::Cancelled));
        assert!(!state.complete(&replacement, Terminal::Completed(3)));
        assert_eq!(
            state.copy_events(2, |_, event| {
                assert_eq!(event.result, -crate::ECANCELED);
                Ok::<_, ()>(())
            }),
            Ok(1)
        );
    }

    #[test]
    fn copy_fault_commits_only_successful_prefix_and_frees_its_slots() {
        let budget = EventBudget::new(3);
        let mut state = ContextState::new(&budget, 3).unwrap();
        let mut batch = state.reserve(3).unwrap();
        let capacity = state.events.capacity();
        assert!(capacity >= 3);
        for object in 1..=3 {
            let request = Request::new(object, false);
            state.register(&mut batch, &request).unwrap();
            assert!(state.complete(&request, Terminal::Completed(object as i64)));
        }
        state.finish_submit(batch).unwrap();
        assert_eq!(state.events.capacity(), capacity);
        assert_eq!(state.copy_events(3, |_, _| Err(42)), Err(42));
        assert_eq!(state.reserve(1).unwrap_err(), AioError::Limit);
        assert_eq!(
            state.copy_events(3, |i, _| if i == 0 { Ok(()) } else { Err(42) }),
            Ok(1)
        );
        let batch = state.reserve(3).unwrap();
        assert_eq!(batch.remaining(), 1);
        state.finish_submit(batch).unwrap();
        assert_eq!(
            state.copy_events(5, |i, event| {
                assert_eq!(event.object, 2 + i as u64);
                Ok::<_, ()>(())
            }),
            Ok(2)
        );
        assert_eq!(state.ready(), 0);
    }

    #[test]
    fn close_detaches_before_callbacks_and_releases_budget_only_once() {
        let budget = EventBudget::new(3);
        let mut state = ContextState::new(&budget, 3).unwrap();
        let mut batch = state.reserve(3).unwrap();
        let live = Request::new(1, false);
        let done = Request::new(2, false);
        state.register(&mut batch, &live).unwrap();
        state.register(&mut batch, &done).unwrap();
        assert!(state.complete(&done, Terminal::Completed(0)));
        let retired = state.close().unwrap();
        assert!(state.close().is_none());
        assert_eq!(state.events.capacity(), 0);
        assert_eq!(state.ready(), 0);
        assert_eq!(state.reserve(1).unwrap_err(), AioError::Busy);
        assert_eq!(state.register(&mut batch, &done), Err(AioError::Busy));
        state.finish_submit(batch).unwrap();
        assert!(!state.begin_issue(&live));
        assert!(!state.complete(&live, Terminal::Completed(1)));
        retired.cancel(|request| {
            assert_eq!(budget.occupied(), 3);
            assert!(Arc::ptr_eq(&live, &request));
            assert!(request.terminal.load(Relaxed));
            assert!(!state.complete(&request, Terminal::Cancelled));
        });
        assert!(live.cancelled.load(Relaxed));
        assert_eq!(budget.occupied(), 0);
        drop(state);
        assert_eq!(budget.occupied(), 0);
    }

    #[test]
    fn unpublished_context_returns_its_charge_on_drop() {
        let budget = EventBudget::new(4);
        let state = ContextState::<Request>::new(&budget, 4).unwrap();
        assert!(matches!(
            ContextState::<Request>::new(&budget, 1),
            Err(AioError::Limit)
        ));
        drop(state);
        assert_eq!(budget.occupied(), 0);
    }
}
