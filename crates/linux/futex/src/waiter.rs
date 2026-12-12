//! State protected by the embedding kernel's individual waiter lock.
//!
//! Wake, PI handoff, requeue and cancellation all use that same lock. Queue
//! gates serialize link updates, but cancellation may start without a gate:
//! once it wins, the owner is frozen and cleanup needs only that one queue.

use core::task::Waker;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitTerminalOwnership {
    Woken,
    Cancelled,
}

/// One registration, not a reference to a table slot. The owner token must
/// allow cloning and replacement under the queue gate (e.g. weak handles).
/// The adapter must drop the waiter and any retired waker outside its locks.
pub struct WaiterState<O, P> {
    owner: O,
    bitset: u32,
    terminal: Option<WaitTerminalOwnership>,
    waker: Option<Waker>,
    pi: Option<P>,
    requeued_pi: bool,
}

impl<O, P> WaiterState<O, P> {
    pub const fn new(owner: O, bitset: u32) -> Self {
        Self {
            owner,
            bitset,
            terminal: None,
            waker: None,
            pi: None,
            requeued_pi: false,
        }
    }

    pub fn owner(&self) -> &O {
        &self.owner
    }

    pub fn is_waiting(&self) -> bool {
        self.terminal.is_none()
    }

    /// Attach the PI payload before the queue gate publishes this entry.
    pub fn attach_pi(&mut self, payload: P) {
        assert!(self.is_waiting() && self.pi.is_none());
        self.pi = Some(payload);
    }

    pub fn pi(&self) -> Option<&P> {
        self.pi.as_ref()
    }

    /// The caller must hold the waiter lock from the liveness check through
    /// successful publication of the user word and this handoff.
    pub fn handoff_pi(&mut self) {
        assert!(self.is_waiting() && self.pi.is_some());
        self.terminal = Some(WaitTerminalOwnership::Woken);
    }

    /// Move to a contended PI target. Unlike direct handoff, this changes
    /// both the cancellation owner and the result of an interrupted PI wait.
    pub fn requeue_pi(&mut self, target: &O)
    where
        O: Clone,
    {
        assert!(self.is_waiting() && self.pi.is_some());
        self.owner = target.clone();
        self.requeued_pi = true;
    }

    /// Pass a pre-cloned waker, returning any unused or displaced reference
    /// for retirement outside the lock. Never clone, invoke or drop one here.
    #[must_use]
    pub fn register_waker(&mut self, candidate: Waker) -> (bool, Option<Waker>) {
        if let Some(terminal) = self.terminal {
            return (terminal == WaitTerminalOwnership::Woken, Some(candidate));
        }
        if self
            .waker
            .as_ref()
            .is_some_and(|old| old.will_wake(&candidate))
        {
            return (false, Some(candidate));
        }
        (false, self.waker.replace(candidate))
    }

    /// A detached wake batch consumes the registration at most once.
    pub fn take_waker(&mut self) -> Option<Waker> {
        assert_eq!(self.terminal, Some(WaitTerminalOwnership::Woken));
        self.waker.take()
    }

    /// Cancel unless a wake already owns completion. Read the PI move marker
    /// in the same critical section as the terminal decision.
    pub fn resolve(&mut self) -> (WaitTerminalOwnership, bool) {
        let terminal = *self
            .terminal
            .get_or_insert(WaitTerminalOwnership::Cancelled);
        (terminal, self.requeued_pi)
    }
}

/// Queue-link action for a single visit. Reject leaves the node in place;
/// earlier wake and requeue effects of this scan are not rolled back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeAction {
    Keep,
    Retire,
    Wake,
    Requeue,
    RejectPi,
}

/// One ordinary wake/requeue scan. Same-key requeues consume the same budget
/// but retain their owner. Separate counters avoid summing the two limits.
pub struct WakeScan {
    wake_limit: usize,
    requeue_limit: usize,
    mask: u32,
    reject_pi: bool,
    woke: usize,
    moved: usize,
}

impl WakeScan {
    pub fn new(wake_limit: usize, requeue_limit: usize, mask: u32, reject_pi: bool) -> Self {
        Self {
            wake_limit,
            requeue_limit,
            mask,
            reject_pi,
            woke: 0,
            moved: 0,
        }
    }

    pub fn counts(&self) -> (usize, usize) {
        (self.woke, self.moved)
    }

    /// Visit each node present at the start at most once, under its waiter
    /// lock. Supply the destination owner only for a cross-key requeue.
    pub fn visit<O: Clone, P>(
        &mut self,
        waiter: &mut WaiterState<O, P>,
        destination: Option<&O>,
    ) -> WakeAction {
        if !waiter.is_waiting() {
            return WakeAction::Retire;
        }
        let matches = waiter.bitset & self.mask != 0;
        let can_wake = self.woke < self.wake_limit;
        let can_move = self.moved < self.requeue_limit;
        if self.reject_pi && (can_wake || can_move) && matches && waiter.pi.is_some() {
            return WakeAction::RejectPi;
        }
        if can_wake && matches {
            waiter.terminal = Some(WaitTerminalOwnership::Woken);
            self.woke += 1;
            return WakeAction::Wake;
        }
        if can_move {
            self.moved += 1;
            if let Some(owner) = destination {
                waiter.owner = owner.clone();
                return WakeAction::Requeue;
            }
        }
        WakeAction::Keep
    }
}

/// Resolve *every* waitv registration, even after finding a winner. Prefer
/// the polled index if it really won; otherwise a wake that raced a setup
/// error, timeout or interruption still wins over that error.
pub fn resolve_waitv<E>(
    registrations: impl IntoIterator<Item = WaitTerminalOwnership>,
    result: Result<usize, E>,
) -> Result<usize, E> {
    let proposed = result.as_ref().ok().copied();
    let mut winner = None;
    for (index, terminal) in registrations.into_iter().enumerate() {
        if terminal == WaitTerminalOwnership::Woken && (winner.is_none() || proposed == Some(index))
        {
            winner = Some(index);
        }
    }
    winner.map_or(result, Ok)
}
