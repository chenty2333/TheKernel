use std::{
    cell::Cell,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Wake, Waker},
};

use tk_linux_futex::{
    WaitTerminalOwnership::{Cancelled, Woken},
    WaiterState,
    WakeAction::*,
    WakeScan, resolve_waitv,
};

type Waiter = WaiterState<u32, u32>;

#[test]
fn cancellation_freezes_the_last_owner_and_never_spends_a_wake_or_move() {
    let mut waiter = Waiter::new(1, 1);
    let mut scan = WakeScan::new(0, 1, u32::MAX, true);
    assert_eq!(scan.visit(&mut waiter, Some(&2)), Requeue);
    assert_eq!(scan.counts(), (0, 1));
    assert_eq!(waiter.resolve(), (Cancelled, false));
    let mut scan = WakeScan::new(1, 1, u32::MAX, true);
    assert_eq!(scan.visit(&mut waiter, Some(&3)), Retire);
    assert_eq!(*waiter.owner(), 2);
    assert_eq!(scan.counts(), (0, 0));

    let mut next = Waiter::new(2, 1);
    assert_eq!(scan.visit(&mut next, Some(&3)), Wake);
    assert_eq!(next.resolve(), (Woken, false));
    assert_eq!(scan.visit(&mut next, Some(&3)), Retire);
    assert_eq!(scan.counts(), (1, 0));
    assert_eq!(*next.owner(), 2);
}

#[test]
fn same_key_accounts_for_moves_and_pi_rejection_preserves_the_prefix() {
    for target in [None, Some(&2)] {
        let mut first = Waiter::new(1, 1);
        let mut second = Waiter::new(1, 1);
        let mut pi = Waiter::new(1, 1);
        pi.attach_pi(7);
        // Independent limits must not overflow when combined.
        let mut scan = WakeScan::new(1, usize::MAX, 1, true);
        assert_eq!(scan.visit(&mut first, target), Wake);
        assert_eq!(
            scan.visit(&mut second, target),
            if target.is_some() { Requeue } else { Keep }
        );
        assert_eq!(scan.visit(&mut pi, target), RejectPi);
        assert_eq!(scan.counts(), (1, 1));
        assert_eq!(first.resolve(), (Woken, false));
        assert_eq!(*second.owner(), target.copied().unwrap_or(1));
        assert_eq!(*pi.owner(), 1);
        assert!(pi.is_waiting());
    }
}

#[test]
fn pi_rejection_observes_mask_and_remaining_budget() {
    let mut scan = WakeScan::new(1, 0, 1, true);
    let mut pi = Waiter::new(1, 2);
    pi.attach_pi(7);
    assert_eq!(scan.visit(&mut pi, None), Keep);
    assert_eq!(scan.visit(&mut Waiter::new(1, 1), None), Wake);
    let mut matching = Waiter::new(1, 1);
    matching.attach_pi(8);
    assert_eq!(scan.visit(&mut matching, None), Keep);
    assert!(matching.is_waiting());
    assert_eq!(scan.counts(), (1, 0));
}

#[test]
fn pi_direct_handoff_and_contended_requeue_have_different_terminal_results() {
    let mut direct = Waiter::new(1, 1);
    direct.attach_pi(7);
    direct.handoff_pi();
    assert_eq!(direct.resolve(), (Woken, false));

    for handoff in [false, true] {
        let mut waiter = Waiter::new(1, 1);
        waiter.attach_pi(7);
        waiter.requeue_pi(&2);
        assert_eq!(waiter.pi(), Some(&7));
        if handoff {
            waiter.handoff_pi();
        }
        assert_eq!(
            waiter.resolve(),
            (if handoff { Woken } else { Cancelled }, true)
        );
        assert_eq!(*waiter.owner(), 2);
    }
}

#[test]
fn waitv_prefers_a_real_polled_winner_but_drains_all_registrations() {
    for (result, expected) in [(Ok(2), Ok(2)), (Ok(1), Ok(0)), (Err("timeout"), Ok(0))] {
        let visits = Cell::new(0);
        let entries = [Woken, Cancelled, Woken, Cancelled]
            .into_iter()
            .inspect(|_| visits.set(visits.get() + 1));
        assert_eq!(resolve_waitv(entries, result), expected);
        assert_eq!(visits.get(), 4);
    }
    assert_eq!(
        resolve_waitv([Cancelled, Cancelled], Err("retry")),
        Err("retry")
    );
}

#[derive(Default)]
struct Counter(AtomicUsize);
impl Wake for Counter {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn waker_replacement_and_late_poll_return_the_unused_reference() {
    let first = Arc::new(Counter::default());
    let last = Arc::new(Counter::default());
    let mut waiter = Waiter::new(1, 1);
    let (ready, retired) = waiter.register_waker(Waker::from(first.clone()));
    assert!(!ready && retired.is_none());
    for candidate in [&first, &last] {
        let (ready, retired) = waiter.register_waker(Waker::from(candidate.clone()));
        assert!(!ready);
        assert!(retired.unwrap().will_wake(&Waker::from(first.clone())));
    }
    assert_eq!(Arc::strong_count(&first), 1);
    assert_eq!(WakeScan::new(1, 0, 1, true).visit(&mut waiter, None), Wake);
    let (ready, retired) = waiter.register_waker(Waker::from(first.clone()));
    assert!(ready && retired.is_some());
    assert_eq!(waiter.resolve(), (Woken, false));
    waiter.take_waker().unwrap().wake();
    assert!(waiter.take_waker().is_none());
    assert_eq!(first.0.load(Ordering::Relaxed), 0);
    assert_eq!(last.0.load(Ordering::Relaxed), 1);
}
