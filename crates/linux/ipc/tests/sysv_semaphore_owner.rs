use tk_linux_ipc::{
    IpcId, IpcPermission, SEM_UNDO, SemBuf,
    sysv_sem::{SemOpOutcome, SemSetError, SemUndo, SemaphoreSet, SemaphoreSets},
};

fn set(id: IpcId, values: &[u16]) -> SemaphoreSet {
    let mut set = SemaphoreSet::try_new(
        id,
        17,
        values.len(),
        IpcPermission {
            uid: 10,
            gid: 20,
            cuid: 10,
            cgid: 20,
            mode: 0o640,
        },
        100,
    )
    .unwrap();
    set.set_values(values, 2, 101).unwrap();
    set
}

fn op(num: u16, amount: i16, flags: u16) -> SemBuf {
    SemBuf {
        num,
        op: amount,
        flags: flags as i16,
    }
}

#[test]
fn owner_commits_values_pids_undo_and_time_together() {
    let mut set = set(IpcId::from_parts(2, 3), &[4, 2]);
    let mut undo = SemUndo::new();
    let before = set.snapshot();
    assert!(matches!(
        set.try_ops(
            &[op(0, -2, SEM_UNDO), op(1, -3, 0)],
            7,
            200,
            Some(&mut undo)
        ),
        Ok(SemOpOutcome::Blocked(_))
    ));
    assert_eq!(set.snapshot(), before);
    assert_eq!(set.cell(0).unwrap().value, 4);
    assert_eq!(set.cell(0).unwrap().pid, 2);
    assert!(undo.take_batches().iter().next().is_none());
    assert_eq!(
        set.try_ops(
            &[op(0, -2, SEM_UNDO), op(1, -2, 0)],
            7,
            200,
            Some(&mut undo)
        ),
        Ok(SemOpOutcome::Committed)
    );
    assert_eq!(set.cell(0).unwrap().value, 2);
    assert_eq!(set.cell(1).unwrap().value, 0);
    assert_eq!(set.cell(0).unwrap().pid, 7);
    assert_eq!(set.snapshot().operation_time, 200);
    assert_eq!(set.snapshot().change_time, 101);
    let drained = undo.take_batches();
    assert_eq!(set.apply_undo(drained.iter().next().unwrap(), 9, 300), Some(true));
    assert_eq!(set.cell(0).unwrap().value, 4);
    assert_eq!(set.cell(0).unwrap().pid, 9);
    assert_eq!(set.snapshot().operation_time, 300);
}

#[test]
fn exit_undo_commits_one_batch_per_identifier() {
    let mut one = set(IpcId::from_parts(2, 3), &[8, 9]);
    let mut two = set(IpcId::from_parts(8, 3), &[10]);
    let mut undo = SemUndo::new();
    one.try_ops(
        &[op(1, -2, SEM_UNDO), op(0, -1, SEM_UNDO)],
        7,
        200,
        Some(&mut undo),
    )
    .unwrap();
    two.try_ops(&[op(0, -4, SEM_UNDO)], 7, 201, Some(&mut undo))
        .unwrap();
    let drained = undo.take_batches();
    let mut batches = drained.iter();
    let first = batches.next().unwrap();
    assert_eq!(first.semid(), one.snapshot().id.raw());
    assert_eq!(two.apply_undo(first, 9, 300), None);
    assert_eq!(one.apply_undo(first, 9, 300), Some(true));
    assert_eq!(one.values().unwrap(), [8, 9]);
    assert_eq!(one.cell(0).unwrap().pid, 9);
    assert_eq!(one.cell(1).unwrap().pid, 9);
    assert_eq!(one.snapshot().operation_time, 300);
    assert_eq!(one.snapshot().change_time, 101);
    assert_eq!(two.values().unwrap(), [6]);
    assert_eq!(two.apply_undo(batches.next().unwrap(), 9, 301), Some(true));
    assert_eq!(two.values().unwrap(), [10]);
    assert!(batches.next().is_none());
}

#[test]
fn pending_counts_belong_to_the_set_not_to_runtime_fields() {
    let mut set = set(IpcId::from_parts(2, 3), &[0, 1]);
    let SemOpOutcome::Blocked(decrease) = set.try_ops(&[op(0, -1, 0)], 7, 200, None).unwrap()
    else {
        panic!("must block")
    };
    let SemOpOutcome::Blocked(zero) = set.try_ops(&[op(1, 0, 0)], 8, 200, None).unwrap() else {
        panic!("must block")
    };
    let first = set.begin_wait(decrease).unwrap();
    let second = set.begin_wait(zero).unwrap();
    assert_eq!(set.cell(0).unwrap().negative_waiters, 1);
    assert_eq!(set.cell(1).unwrap().zero_waiters, 1);
    assert_eq!(set.wait_ready(decrease), Ok(false));
    set.set_value(0, 2, 9, 201).unwrap();
    assert_eq!(set.wait_ready(decrease), Ok(true));
    assert!(set.finish_wait(first));
    assert_eq!(set.cell(0).unwrap().negative_waiters, 0);
    set.mark_removed(202);
    assert_eq!(set.wait_ready(zero), Err(SemSetError::Removed));
    assert!(set.finish_wait(second));
    assert_eq!(set.cell(1).unwrap().zero_waiters, 0);
    assert_eq!(
        set.try_ops(&[op(0, 1, 0)], 1, 203, None),
        Err(tk_linux_ipc::sysv_sem::SemOpError::Removed)
    );
}

#[test]
fn setval_setall_and_reused_identifier_retire_prior_undo_authority() {
    let id = IpcId::from_parts(1, 7);
    let mut old = set(id, &[10, 10]);
    let mut undo = SemUndo::new();
    old.try_ops(
        &[op(0, -3, SEM_UNDO), op(1, -4, SEM_UNDO)],
        4,
        200,
        Some(&mut undo),
    )
    .unwrap();
    old.set_value(0, 20, 8, 201).unwrap();
    let drained = undo.take_batches();
    assert_eq!(old.apply_undo(drained.iter().next().unwrap(), 5, 300), Some(true));
    assert_eq!(old.cell(0).unwrap().value, 20);
    assert_eq!(old.cell(0).unwrap().pid, 8);
    assert_eq!(old.cell(1).unwrap().value, 10);
    old.try_ops(
        &[op(0, -1, SEM_UNDO), op(1, -1, SEM_UNDO)],
        4,
        301,
        Some(&mut undo),
    )
    .unwrap();
    old.set_values(&[6, 7], 8, 302).unwrap();
    let drained = undo.take_batches();
    assert_eq!(old.apply_undo(drained.iter().next().unwrap(), 5, 303), None);
    old.try_ops(&[op(0, -1, SEM_UNDO)], 4, 304, Some(&mut undo))
        .unwrap();
    let mut replacement = set(id, &[9, 9]);
    assert_ne!(old.identity(), replacement.identity());
    assert_eq!(
        replacement.apply_undo(undo.take_batches().iter().next().unwrap(), 5, 305),
        None
    );
    assert_eq!(replacement.cell(0).unwrap().value, 9);
}

#[test]
fn owner_keeps_permission_creators_and_lifecycle_metadata() {
    let mut set = set(IpcId::from_parts(4, 2), &[0]);
    set.update_permission(30, 40, 0o677, 400).unwrap();
    let snapshot = set.snapshot();
    assert_eq!((snapshot.permission.uid, snapshot.permission.gid), (30, 40));
    assert_eq!(
        (snapshot.permission.cuid, snapshot.permission.cgid),
        (10, 20)
    );
    assert_eq!(snapshot.permission.mode, 0o677);
    assert_eq!(snapshot.change_time, 400);
    assert!(set.mark_removed(500));
    assert!(!set.mark_removed(501));
    assert_eq!(
        set.update_permission(1, 1, 0o777, 600),
        Err(SemSetError::Removed)
    );
    assert_eq!(set.set_values(&[1], 1, 600), Err(SemSetError::Removed));
    assert_eq!(set.snapshot().change_time, 500);
}

#[test]
fn namespace_owns_keys_sequence_lookup_and_live_statistics() {
    let mut sets = SemaphoreSets::new();
    let id = IpcId::from_parts(5, 3);
    let allocated = sets
        .try_publish(Some(17), Some(id.raw()), |id| Ok::<_, ()>(set(id, &[0, 0])))
        .unwrap();
    assert_eq!(allocated, id);
    assert_eq!(sets.id_for_key(17), Some(id.raw()));
    assert!(sets.get_by_id(id.raw()).is_some());
    assert!(sets.get_by_id(5).is_none());
    assert!(sets.get_by_index(5).is_some());
    assert_eq!(sets.max_index(), 5);
    assert_eq!(sets.statistics(SemaphoreSet::snapshot).semaphores, 2);
    assert!(sets.remove(IpcId::from_parts(5, 4).raw()).is_none());
    assert!(sets.remove(id.raw()).is_some());
    assert_eq!(sets.id_for_key(17), None);
    assert_eq!(sets.max_index(), -1);
    assert!(sets.is_empty());
}

#[test]
fn failed_namespace_build_leaves_no_allocator_charge_or_key() {
    let mut sets = SemaphoreSets::<SemaphoreSet>::new();
    assert!(matches!(
        sets.try_publish(Some(17), Some(IpcId::from_parts(5, 3).raw()), |_| Err(
            "allocation"
        )),
        Err(tk_linux_ipc::sysv_sem::SemPublishError::Build("allocation"))
    ));
    assert!(sets.is_empty());
    assert_eq!(sets.id_for_key(17), None);
    assert_eq!(sets.max_index(), -1);
    assert_eq!(
        sets.try_publish(Some(17), None, |id| Ok::<_, ()>(set(id, &[0])))
            .unwrap(),
        IpcId::from_parts(0, 0)
    );
}

#[test]
fn removal_statistics_keep_retained_slots_but_not_live_cells() {
    use std::cell::RefCell;
    let mut sets = SemaphoreSets::new();
    let id = sets
        .try_publish(Some(17), None, |id| {
            Ok::<_, ()>(RefCell::new(set(id, &[0, 0])))
        })
        .unwrap();
    let snapshot = || sets.statistics(|array| array.borrow().snapshot());
    assert_eq!(snapshot().arrays, 1);
    assert_eq!(snapshot().semaphores, 2);
    sets.get_by_id(id.raw())
        .unwrap()
        .borrow_mut()
        .mark_removed(300);
    assert_eq!(snapshot().arrays, 0);
    assert_eq!(snapshot().semaphores, 0);
    assert!(sets.get_by_id(id.raw()).is_some());
    assert_eq!(sets.max_index(), id.index());
}

#[test]
fn a_block_decision_cannot_register_or_retry_against_reused_set() {
    let id = IpcId::from_parts(2, 3);
    let mut old = set(id, &[0]);
    let SemOpOutcome::Blocked(blocked) = old.try_ops(&[op(0, -1, 0)], 1, 200, None).unwrap() else {
        panic!("must block")
    };
    let mut replacement = set(id, &[1]);
    assert!(matches!(
        replacement.begin_wait(blocked),
        Err(SemSetError::WrongArray)
    ));
    assert_eq!(
        replacement.wait_ready(blocked),
        Err(SemSetError::WrongArray)
    );
    assert_eq!(replacement.cell(0).unwrap().negative_waiters, 0);
}
