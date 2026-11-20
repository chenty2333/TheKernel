use tk_linux_ipc::{
    IPC_NOWAIT, IpcId, IpcPermission, SEM_UNDO, SEMVMX, SemBuf,
    sysv_sem::{SemOpError, SemOpOutcome, SemUndo, SemWaitKind, SemaphoreSet},
};

fn op(num: u16, op: i16, flags: u16) -> SemBuf {
    SemBuf {
        num,
        op,
        flags: flags as i16,
    }
}

fn cells<const N: usize>(values: [u16; N]) -> SemaphoreSet {
    let mut set = SemaphoreSet::try_new(
        IpcId::from_parts(2, 0),
        0,
        N,
        IpcPermission {
            uid: 0,
            gid: 0,
            cuid: 0,
            cgid: 0,
            mode: 0o600,
        },
        1,
    )
    .unwrap();
    set.set_values(&values, 0, 1).unwrap();
    set
}

fn transact(
    set: &mut SemaphoreSet,
    ops: &[SemBuf],
    undo: Option<&mut SemUndo>,
) -> Result<SemOpOutcome, SemOpError> {
    set.try_ops(ops, 7, 2, undo)
}

#[test]
fn repeated_operations_read_staged_values_and_publish_one_final_undo() {
    let mut sems = cells([4, 2]);
    let mut undo = SemUndo::new();
    let ops = [
        op(0, -3, SEM_UNDO),
        op(1, -2, 0),
        op(1, 0, SEM_UNDO),
        op(0, 2, SEM_UNDO),
    ];
    assert_eq!(
        transact(&mut sems, &ops, Some(&mut undo)),
        Ok(SemOpOutcome::Committed)
    );
    assert_eq!(sems.values().unwrap(), [3, 0]);
    let drained = undo.take_batches();
    let mut batches = drained.iter();
    assert_eq!(sems.apply_undo(batches.next().unwrap(), 8, 3), Some(true));
    assert_eq!(sems.values().unwrap(), [4, 0]);
    assert_eq!(sems.cell(1).unwrap().pid, 7);
    assert!(batches.next().is_none());
}

#[test]
fn large_scrambled_vector_preserves_the_order_of_duplicate_operations() {
    const COUNT: usize = 1024;
    let mut sems = cells([1; COUNT]);
    let mut ops = Vec::new();
    for n in 0..COUNT {
        let index = ((n * 405 + 513) % COUNT) as u16;
        ops.push(op(index, -1, 0));
        ops.push(op(index, 0, IPC_NOWAIT));
        ops.push(op(index, 3, 0));
    }
    for index in (0..COUNT as u16).rev() {
        ops.push(op(index, -1, 0));
    }
    assert_eq!(transact(&mut sems, &ops, None), Ok(SemOpOutcome::Committed));
    assert_eq!(sems.values().unwrap(), [2; COUNT]);
}

#[test]
fn blocked_duplicate_does_not_mutate_and_waits_on_the_original_value() {
    let mut sems = cells([1, 0, SEMVMX as u16]);
    let mut undo = SemUndo::new();
    let ops = [
        op(0, -1, IPC_NOWAIT | SEM_UNDO),
        op(1, 1, SEM_UNDO),
        op(0, -1, SEM_UNDO),
        op(2, 1, 0),
    ];
    let Ok(SemOpOutcome::Blocked(blocked)) = transact(&mut sems, &ops, Some(&mut undo)) else {
        panic!("expected the second decrement to block before the later overflow");
    };
    assert_eq!(blocked.semaphore(), 0);
    assert_eq!(blocked.kind(), SemWaitKind::Decrease);
    assert!(!blocked.nowait());
    assert!(!blocked.may_retry(1));
    assert!(blocked.may_retry(2));
    assert_eq!(sems.values().unwrap(), [1, 0, SEMVMX as u16]);
    assert_eq!(sems.snapshot().operation_time, 0);
    assert!(undo.take_batches().iter().next().is_none());
}

#[test]
fn blocking_zero_wait_reports_its_own_nowait_flag() {
    let mut sems = cells([0]);
    let ops = [op(0, 1, 0), op(0, 0, IPC_NOWAIT)];
    let Ok(SemOpOutcome::Blocked(blocked)) = transact(&mut sems, &ops, None) else {
        panic!("expected the staged increment to block the wait-for-zero");
    };
    assert_eq!(blocked.kind(), SemWaitKind::Zero);
    assert!(blocked.nowait());
    assert!(!blocked.may_retry(0));
    assert_eq!(sems.values().unwrap(), [0]);
}

#[test]
fn stale_setval_generation_does_not_reject_new_undo_at_the_old_limit() {
    let mut sems = cells([0]);
    let mut undo = SemUndo::new();
    let reach_limit = [
        op(0, SEMVMX as i16, SEM_UNDO),
        op(0, -(SEMVMX as i16), 0),
        op(0, 1, SEM_UNDO),
    ];
    assert_eq!(
        transact(&mut sems, &reach_limit, Some(&mut undo)),
        Ok(SemOpOutcome::Committed)
    );
    assert_eq!(
        transact(&mut sems, &[op(0, 1, SEM_UNDO)], Some(&mut undo)),
        Err(SemOpError::OutOfRange)
    );
    assert_eq!(sems.values().unwrap(), [1]);
    sems.set_value(0, 1, 8, 3).unwrap();
    assert_eq!(
        transact(&mut sems, &[op(0, 1, SEM_UNDO)], Some(&mut undo)),
        Ok(SemOpOutcome::Committed)
    );
    assert_eq!(sems.cell(0).unwrap().value, 2);
    assert_eq!(
        sems.apply_undo(undo.take_batches().iter().next().unwrap(), 8, 4),
        Some(true)
    );
    assert_eq!(sems.cell(0).unwrap().value, 1);
    // A reused id cannot apply an earlier instance's adjustment, nor can a
    // SETVAL that resets to the same numeric value retain the old authority.
    transact(&mut sems, &[op(0, 1, SEM_UNDO)], Some(&mut undo)).unwrap();
    let mut replacement = cells([2]);
    assert_eq!(
        replacement.apply_undo(undo.take_batches().iter().next().unwrap(), 8, 4),
        None
    );
    transact(&mut sems, &[op(0, 1, SEM_UNDO)], Some(&mut undo)).unwrap();
    sems.set_value(0, 3, 8, 4).unwrap();
    assert_eq!(
        sems.apply_undo(undo.take_batches().iter().next().unwrap(), 8, 5),
        None
    );
}

#[test]
fn a_live_undo_adjustment_still_applies_when_clamped_to_the_current_value() {
    let mut sems = cells([0]);
    let mut undo = SemUndo::new();
    assert_eq!(
        transact(&mut sems, &[op(0, 1, SEM_UNDO)], Some(&mut undo)),
        Ok(SemOpOutcome::Committed)
    );
    assert_eq!(
        transact(&mut sems, &[op(0, -1, 0)], None),
        Ok(SemOpOutcome::Committed)
    );
    assert_eq!(
        sems.apply_undo(undo.take_batches().iter().next().unwrap(), 8, 3),
        Some(false)
    );
    assert_eq!(sems.cell(0).unwrap().value, 0);
    assert_eq!(sems.cell(0).unwrap().pid, 8);
    assert_eq!(sems.snapshot().operation_time, 3);
}

#[test]
fn value_overflow_and_invalid_index_leave_earlier_effects_unpublished() {
    let mut sems = cells([0, SEMVMX as u16]);
    let mut undo = SemUndo::new();
    assert_eq!(
        transact(
            &mut sems,
            &[op(0, 1, SEM_UNDO), op(1, 1, 0)],
            Some(&mut undo)
        ),
        Err(SemOpError::OutOfRange)
    );
    assert_eq!(sems.values().unwrap(), [0, SEMVMX as u16]);
    assert!(undo.take_batches().iter().next().is_none());
    assert_eq!(
        transact(&mut sems, &[op(0, -1, 0), op(2, 1, 0)], None),
        Err(SemOpError::InvalidIndex)
    );
}
