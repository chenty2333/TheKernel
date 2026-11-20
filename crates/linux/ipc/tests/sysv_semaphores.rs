use tk_linux_ipc::{
    IPC_NOWAIT, SEM_UNDO, SEMVMX, SemBuf,
    sysv_sem::{
        SemArrayId, SemOpError, SemOpOutcome, SemSnapshot, SemUndo, SemWaitKind, try_semops,
    },
};

const ARRAY: SemArrayId = SemArrayId::new(2, 42);

fn op(num: u16, op: i16, flags: u16) -> SemBuf {
    SemBuf {
        num,
        op,
        flags: flags as i16,
    }
}

fn cells<const N: usize>(values: [u16; N]) -> [SemSnapshot; N] {
    values.map(|value| SemSnapshot {
        value,
        generation: 0,
    })
}

fn transact(
    semaphores: &mut [SemSnapshot],
    ops: &[SemBuf],
    undo: Option<&mut SemUndo>,
) -> Result<SemOpOutcome, SemOpError> {
    try_semops(
        semaphores,
        ARRAY,
        ops,
        undo,
        |cell| *cell,
        |cell, value| cell.value = value,
    )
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
    assert_eq!(sems, cells([3, 0]));
    let mut entries = undo.take_entries();
    let entry = entries.next().unwrap();
    assert_eq!(entry.semaphore(), 0);
    assert_eq!(entry.apply(ARRAY, sems[0]), Some(4));
    assert!(entries.next().is_none());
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
    assert_eq!(sems, cells([2; COUNT]));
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
    assert_eq!(sems, cells([1, 0, SEMVMX as u16]));
    assert!(undo.take_entries().next().is_none());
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
    assert_eq!(sems, cells([0]));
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
    assert_eq!(sems, cells([1]));

    sems[0].generation = 1; // SETVAL invalidated every existing undo owner.
    assert_eq!(
        transact(&mut sems, &[op(0, 1, SEM_UNDO)], Some(&mut undo)),
        Ok(SemOpOutcome::Committed)
    );
    assert_eq!(sems[0].value, 2);
    let entry = undo.take_entries().next().unwrap();
    assert_eq!(entry.apply(ARRAY, sems[0]), Some(1));
    assert_eq!(entry.apply(SemArrayId::new(2, 43), sems[0]), None);
    assert_eq!(entry.apply(ARRAY, cells([2])[0]), None);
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
    let entry = undo.take_entries().next().unwrap();
    assert_eq!(entry.apply(ARRAY, sems[0]), Some(0));
}

#[test]
fn value_overflow_and_invalid_index_leave_earlier_effects_unpublished() {
    let mut sems = cells([0, SEMVMX as u16]);
    let mut undo = SemUndo::new();
    let ops = [op(0, 1, SEM_UNDO), op(1, 1, 0)];
    assert_eq!(
        transact(&mut sems, &ops, Some(&mut undo)),
        Err(SemOpError::OutOfRange)
    );
    assert_eq!(sems, cells([0, SEMVMX as u16]));
    assert!(undo.take_entries().next().is_none());
    let ops = [op(0, -1, 0), op(2, 1, 0)];
    assert_eq!(
        transact(&mut sems, &ops, None),
        Err(SemOpError::InvalidIndex)
    );
}
