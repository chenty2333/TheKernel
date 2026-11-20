use tk_linux_rseq::{
    ForkMode, RSEQ_SLICE_EXTENSION_NS, RseqArea, RseqRegistrationRequest, RseqSliceControl,
    RseqSliceState, ThreadRseq,
};

#[test]
fn grant_is_consumable_only_in_its_own_slice() {
    let mut slice = RseqSliceState::new(true);
    let now = 137;
    assert_eq!(slice.grant(now), Some(now + RSEQ_SLICE_EXTENSION_NS));
    assert_eq!(slice.grant(now + 1), None);
    assert!(slice.on_syscall(true));
    assert!(slice.take_yielded());
    assert!(!slice.take_yielded());
    assert!(!slice.on_syscall(true));
}

#[test]
fn other_syscall_expiry_and_switchout_never_report_yielded() {
    let mut slice = RseqSliceState::new(true);
    assert!(slice.grant(0).is_some());
    assert!(slice.on_syscall(false));
    assert!(!slice.take_yielded());
    assert!(slice.clear_pending());
    assert_eq!(slice.grant(2), None);
    slice.user_cleared();

    assert!(slice.grant(13).is_some());
    assert!(slice.revoke());
    assert!(!slice.on_syscall(true));
    assert!(!slice.take_yielded());
}

#[test]
fn consumed_expiry_rejects_yield_but_entry_does_not_rejudge_a_live_grant() {
    let mut live = RseqSliceState::new(true);
    let deadline = live.grant(13).unwrap();
    let mut expired = live;
    // The timer only requests a reschedule. The real expiry IRQ/switch edge
    // retires the grant before that task is allowed to call yield again.
    assert_eq!(expired.deadline(), Some(deadline));
    assert!(expired.revoke());
    assert!(!expired.on_syscall(true));
    assert!(!expired.take_yielded());

    // Conversely, entry for the still-live grant may have spent time in
    // bookkeeping. Without a revocation, it still reports the CPU handoff.
    assert!(live.on_syscall(true));
    assert!(live.take_yielded());
}

#[test]
fn request_and_grant_are_distinct_bytes_and_reserved_bits_survive_grant() {
    assert_eq!(RseqSliceControl::from_raw(0xfeed_0000).grant_word(), None);
    assert_eq!(
        RseqSliceControl::from_raw(0xfeed_0062).grant_word(),
        Some(0xfeed_0100)
    );
    assert_eq!(RseqSliceState::new(false).grant(0), None);
}

#[test]
fn live_grant_does_not_request_return_copy_but_revoked_grant_does() {
    let mut thread = ThreadRseq::new();
    let register = thread
        .prepare_register(RseqRegistrationRequest::new(0x4000, 33, 9))
        .unwrap();
    thread.commit_register(register);
    let initial = thread
        .begin_resume(RseqArea::initial(), None, 0, 9, 0)
        .unwrap();
    thread.commit_resume(initial);
    thread.slice_mut().set_enabled(true);
    thread.slice_mut().grant(123).unwrap();
    assert!(thread.return_work().is_none());
    assert!(thread.slice_mut().revoke());
    let clear = thread.return_work().expect("revocation must clear the visible grant");
    assert!(clear.clear_slice());
    assert!(clear.events().is_empty());
    thread.slice_mut().user_cleared();
    assert!(thread.return_work().is_none());
}

#[test]
fn registration_owns_opt_in_but_children_never_inherit_a_cpu_grant() {
    let mut thread = ThreadRseq::new();
    let request = RseqRegistrationRequest::new(0x4000, 33, 0x5305_3053);
    let register = thread.prepare_register(request).unwrap();
    thread.commit_register(register);
    thread.slice_mut().set_enabled(true);
    thread.slice_mut().grant(123).unwrap();

    let child = thread.fork_child(ForkMode::PrivateVm).unwrap();
    assert!(child.slice().enabled());
    assert_eq!(child.slice().deadline(), None);
    assert!(
        !thread
            .fork_child(ForkMode::CloneVm)
            .unwrap()
            .slice()
            .enabled()
    );

    let unregister = thread.prepare_unregister(request).unwrap();
    thread.commit_unregister(unregister);
    assert!(!thread.slice().enabled());
    assert_eq!(thread.slice().deadline(), None);
}
