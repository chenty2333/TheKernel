use tk_linux_process::{PidBindingError, PidBindings, PidPublication};

#[test]
fn saturated_first_pass_terminates_without_wrapping_into_low_ids() {
    let mut index = PidBindings::try_new(None, 301, 301..=1_000).unwrap();
    for local in 1..301 {
        let claim = index.try_reserve(local + 1_000, Some(local)).unwrap();
        assert_eq!(index.finish(claim, PidPublication::Ancestor), Some(false));
    }
    assert!(matches!(
        index.try_reserve(5_000, None),
        Err(PidBindingError::Exhausted)
    ));
    index.release(1_300);
    let claim = index.try_reserve(5_000, None).unwrap();
    assert_eq!(index.visible_pid(5_000), Some(300));
    assert_eq!(index.finish(claim, PidPublication::Local), Some(true));
    index.release(1_001);
    assert!(matches!(
        index.try_reserve(5_001, None),
        Err(PidBindingError::Exhausted)
    ));
}

#[test]
fn admitted_publications_drain_when_closed_without_reviving_cancelled_bindings() {
    let mut index = PidBindings::try_new(Some(90), 301, 301..=1_000).unwrap();
    let init = index.try_reserve(90, Some(1)).unwrap();
    assert!(matches!(
        index.try_reserve(90, Some(1)),
        Err(PidBindingError::InUse)
    ));
    let cancel = index.try_reserve(91, None).unwrap();
    index.close();
    assert!(index.has_pending());
    assert!(matches!(
        index.try_reserve(92, None),
        Err(PidBindingError::Closed)
    ));
    assert_eq!(index.finish(init, PidPublication::Local), Some(true));
    assert!(index.has_pending());
    assert_eq!(index.finish(cancel, PidPublication::Rollback), Some(false));
    assert!(!index.has_pending());
    assert_eq!(index.visible_pid(91), None);
    assert_eq!(index.global_pid(2), None);
    assert_eq!(index.last_allocated_pid(), 2);
    assert!(index.release(90));
}

#[test]
fn changing_ceiling_preserves_bindings_and_the_real_cursor() {
    let mut index = PidBindings::try_new(None, 301, 301..=1_000).unwrap();
    for local in 1..300 {
        let claim = index.try_reserve(local + 1_000, Some(local)).unwrap();
        index.finish(claim, PidPublication::Ancestor);
    }
    let claim = index.try_reserve(9_000, None).unwrap();
    index.finish(claim, PidPublication::Ancestor);
    assert_eq!(index.visible_pid(9_000), Some(300));
    index.set_pid_max(302).unwrap();
    let claim = index.try_reserve(9_001, None).unwrap();
    index.finish(claim, PidPublication::Ancestor);
    assert_eq!(index.visible_pid(9_001), Some(301));
    index.set_pid_max(301).unwrap();
    assert_eq!(index.visible_pid(9_001), Some(301));
    assert_eq!(index.global_pid(301), Some(9_001));
    assert!(matches!(
        index.try_reserve(9_002, Some(301)),
        Err(PidBindingError::InvalidPid)
    ));
}

#[test]
fn explicit_pid_collisions_do_not_modify_either_direction() {
    let mut index = PidBindings::try_new(None, 1_000, 301..=1_000).unwrap();
    let claim = index.try_reserve(10, Some(42)).unwrap();
    index.finish(claim, PidPublication::Ancestor);
    let existing = index.try_reserve(10, Some(42)).unwrap();
    index.finish(existing, PidPublication::Rollback);
    assert!(matches!(
        index.try_reserve(11, Some(42)),
        Err(PidBindingError::InUse)
    ));
    assert!(matches!(
        index.try_reserve(10, Some(43)),
        Err(PidBindingError::InUse)
    ));
    assert!(matches!(
        index.try_reserve(12, Some(0)),
        Err(PidBindingError::InvalidPid)
    ));
    assert_eq!(index.visible_pid(10), Some(42));
    assert_eq!(index.global_pid(42), Some(10));
    assert_eq!(index.global_pid(43), None);
}
