//! Owned System V semaphore sets, namespace indexes and deferred adjustments.
//!
//! The runtime supplies locks, mapped credentials, PID/time samples and wait
//! queues. This module owns every set value, epoch, pending count and metadata
//! transition, including atomic multi-operation and shared-undo commits.

mod array;
mod namespace;
use alloc::vec::Vec;

use array::Semaphore;
pub use array::{PendingSemWait, SemSetError, SemSetSnapshot, SemaphoreSet, SemaphoreSnapshot};
pub use namespace::{SemNamespaceSnapshot, SemPublishError, SemaphoreSets};

use crate::{SEMVMX, SemBuf, SemPlan, plan_sem_op, sem_undo_delta_in_range};

/// Semaphore array identity within one IPC namespace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SemArrayId {
    id: i32,
    serial: u64,
}

impl SemArrayId {
    /// Pair a Linux identifier (which can be reused) with an instance serial
    /// that must distinguish any two instances that reuse it.
    const fn new(id: i32, serial: u64) -> Self {
        Self { id, serial }
    }
}

/// The value and undo generation of one semaphore under the array lock.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct SemSnapshot {
    /// Current value, in `0..=SEMVMX`.
    pub value: u16,
    /// The set advances this generation when SETVAL or SETALL invalidates
    /// earlier adjustments. A normal semop does not advance it.
    pub generation: u64,
}

/// A deferred adjustment in a process or shared undo list.
struct SemUndoEntry {
    array: SemArrayId,
    semaphore: u16,
    generation: u64,
    adjustment: i32,
}

impl SemUndoEntry {
    const fn semid(&self) -> i32 {
        self.array.id
    }

    /// Return the clamped undo value if the adjustment is nonzero and still
    /// belongs to the live array and generation. An unchanged value still
    /// counts as an operation if the adjustment was nonzero but clamped.
    fn apply(&self, array: SemArrayId, semaphore: SemSnapshot) -> Option<u16> {
        (self.adjustment != 0 && self.array == array && self.generation == semaphore.generation)
            .then(|| (i32::from(semaphore.value) + self.adjustment).clamp(0, SEMVMX) as u16)
    }
}

/// Owned exit adjustments, already ordered by semaphore set.
pub struct SemUndoBatches(Vec<SemUndoEntry>);

impl SemUndoBatches {
    /// Iterates one complete adjustment batch per semaphore identifier.
    pub fn iter(&self) -> impl Iterator<Item = SemUndoBatch<'_>> {
        self.0
            .chunk_by(|left, right| left.semid() == right.semid())
            .map(SemUndoBatch)
    }
}

/// All recorded exit adjustments for one semaphore identifier.
#[derive(Clone, Copy)]
pub struct SemUndoBatch<'a>(&'a [SemUndoEntry]);

impl SemUndoBatch<'_> {
    /// Published Linux identifier of the set to look up.
    pub fn semid(self) -> i32 {
        self.0[0].semid()
    }
}

/// Undo state for one owner or a group of CLONE_SYSVSEM owners.
///
/// Use a separate list per IPC namespace. The adapter must apply entries
/// after the final owner exits and atomically with respect to their arrays.
#[derive(Default)]
pub struct SemUndo {
    entries: Vec<SemUndoEntry>,
}

impl SemUndo {
    /// Empty undo list.
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Drain the list for application by its final owner, without allocating.
    pub fn take_batches(&mut self) -> SemUndoBatches {
        SemUndoBatches(core::mem::take(&mut self.entries))
    }

    fn locate(&self, array: SemArrayId, semaphore: u16) -> Result<usize, usize> {
        self.entries
            .binary_search_by_key(&(array.id, semaphore), |entry| {
                (entry.semid(), entry.semaphore)
            })
    }

    fn prior(&self, array: SemArrayId, semaphore: u16, generation: u64) -> i32 {
        self.locate(array, semaphore)
            .ok()
            .map(|index| &self.entries[index])
            .filter(|entry| entry.array == array && entry.generation == generation)
            .map_or(0, |entry| entry.adjustment)
    }

    fn record_reserved(&mut self, entry: SemUndoEntry) {
        match self.locate(entry.array, entry.semaphore) {
            Ok(index) => self.entries[index] = entry,
            Err(index) => self.entries.insert(index, entry),
        }
    }
}

/// Reason a semaphore operation blocked, also used to classify GETZCNT/GETNCNT.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SemWaitKind {
    /// A wait-for-zero observed a nonzero staged value.
    Zero,
    /// A decrement would have lowered the staged value below zero.
    Decrease,
}

/// The first operation that could not execute in vector order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SemBlock {
    array: SemArrayId,
    semaphore: u16,
    kind: SemWaitKind,
    nowait: bool,
    observed: u16,
}

impl SemBlock {
    /// The semaphore the adapter should wait on.
    pub const fn semaphore(self) -> u16 {
        self.semaphore
    }

    /// The kind of operation that needs a wait.
    pub const fn kind(self) -> SemWaitKind {
        self.kind
    }

    /// The blocking operation itself requested IPC_NOWAIT.
    pub const fn nowait(self) -> bool {
        self.nowait
    }

    /// Test whether the blocking semaphore has changed from the snapshot.
    ///
    /// Comparing against the desired value of the blocking operation alone
    /// can spin if earlier operations in the vector altered the same cell.
    /// A changed snapshot tells the adapter to retry the *whole* vector.
    pub const fn may_retry(self, current_value: u16) -> bool {
        self.observed != current_value
    }
}

/// Result of a successful attempt or a wait decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SemOpOutcome {
    /// All values (and any undo deltas) were published.
    Committed,
    /// Neither values nor undo deltas were published.
    Blocked(SemBlock),
}

/// A failed vector attempt. No values or undo deltas were published.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SemOpError {
    /// A retained set was removed before this attempt.
    Removed,
    /// An empty vector is not a semop.
    Empty,
    /// At least one operation named a semaphore outside the array.
    InvalidIndex,
    /// A value or a deferred adjustment exceeded its Linux ABI range.
    OutOfRange,
    /// Reserving staging or undo storage failed.
    NoMemory,
    /// The adapter did not supply an undo list for SEM_UNDO.
    MissingUndo,
}

#[derive(Clone, Copy, Default)]
struct Staged {
    semaphore: u16,
    original: SemSnapshot,
    value: u16,
    adjustment: Option<i32>,
}

impl Staged {
    fn block(self, array: SemArrayId, kind: SemWaitKind, nowait: bool) -> SemOpOutcome {
        SemOpOutcome::Blocked(SemBlock {
            array,
            semaphore: self.semaphore,
            kind,
            nowait,
            observed: self.original.value,
        })
    }
}

// The set invokes this under its own exclusive borrow plus the undo owner's
// lock. All storage and checks precede the infallible value/PID publication.
fn try_semops<Op: Copy + Into<SemBuf>>(
    semaphores: &mut [Semaphore],
    array: SemArrayId,
    ops: &[Op],
    mut undo: Option<&mut SemUndo>,
    pid: i32,
) -> Result<SemOpOutcome, SemOpError> {
    if ops.is_empty() {
        return Err(SemOpError::Empty);
    }
    if ops
        .iter()
        .any(|op| usize::from((*op).into().num) >= semaphores.len())
    {
        return Err(SemOpError::InvalidIndex);
    }

    // Keep the common one-op path allocation-free when no new undo entry is
    // needed. Bigger vectors use an ordered index so validating a configurable
    // semopm-sized vector doesn't search the entire staged set for every op.
    let mut inline = [Staged {
        semaphore: ops[0].into().num,
        ..Staged::default()
    }];
    let mut scratch = Vec::new();
    let staged = if ops.len() == 1 || semaphores.len() == 1 {
        &mut inline[..]
    } else {
        scratch
            .try_reserve_exact(ops.len())
            .map_err(|_| SemOpError::NoMemory)?;
        scratch.extend(ops.iter().copied().map(|op| Staged {
            semaphore: op.into().num,
            ..Staged::default()
        }));
        scratch.sort_unstable_by_key(|entry| entry.semaphore);
        scratch.dedup_by_key(|entry| entry.semaphore);
        &mut scratch[..]
    };
    for entry in staged.iter_mut() {
        entry.original = semaphores[usize::from(entry.semaphore)].snapshot();
        entry.value = entry.original.value;
    }

    for op in ops.iter().copied().map(Into::into) {
        let slot = staged
            .binary_search_by_key(&op.num, |entry| entry.semaphore)
            .expect("all operations were indexed before validation");
        let entry = &mut staged[slot];
        let plan = plan_sem_op(op);
        let value = match plan {
            SemPlan::WaitZero { nowait, .. } if entry.value != 0 => {
                return Ok(entry.block(array, SemWaitKind::Zero, nowait));
            }
            SemPlan::WaitZero { .. } => entry.value,
            SemPlan::WaitDecrease { amount, nowait, .. } => {
                let Some(value) = entry.value.checked_sub(amount) else {
                    return Ok(entry.block(array, SemWaitKind::Decrease, nowait));
                };
                value
            }
            SemPlan::Adjust { delta, .. } => {
                let value = i32::from(entry.value) + i32::from(delta);
                if value > SEMVMX {
                    return Err(SemOpError::OutOfRange);
                }
                value as u16
            }
        };
        if plan.undo() {
            let undo = undo.as_deref().ok_or(SemOpError::MissingUndo)?;
            let prior = entry
                .adjustment
                .unwrap_or_else(|| undo.prior(array, op.num, entry.original.generation));
            if !sem_undo_delta_in_range(prior, op.op) {
                return Err(SemOpError::OutOfRange);
            }
            if plan.records_undo() {
                entry.adjustment = Some(prior - i32::from(op.op));
            }
        }
        entry.value = value;
    }

    if let Some(undo) = undo.as_mut() {
        let additional = staged
            .iter()
            .filter(|entry| {
                entry.adjustment.is_some() && undo.locate(array, entry.semaphore).is_err()
            })
            .count();
        undo.entries
            .try_reserve(additional)
            .map_err(|_| SemOpError::NoMemory)?;
        for entry in staged.iter() {
            if let Some(adjustment) = entry.adjustment {
                undo.record_reserved(SemUndoEntry {
                    array,
                    semaphore: entry.semaphore,
                    generation: entry.original.generation,
                    adjustment,
                });
            }
        }
    }
    for entry in staged {
        let sem = &mut semaphores[usize::from(entry.semaphore)];
        sem.value = entry.value;
        sem.pid = pid;
    }
    Ok(SemOpOutcome::Committed)
}
