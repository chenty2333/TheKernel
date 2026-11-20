//! A semaphore set owns its complete mutable state; callers serialize access.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use super::{
    SemArrayId, SemBlock, SemOpError, SemOpOutcome, SemSnapshot, SemUndo, SemUndoBatch,
    SemWaitKind, try_semops,
};
use crate::{IpcId, IpcPermission, SEMVMX, SemBuf};

static NEXT_SERIAL: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub(super) struct Semaphore {
    pub(super) value: u16,
    generation: u64,
    pub(super) pid: i32,
    negative_waiters: usize,
    zero_waiters: usize,
}

impl Semaphore {
    const fn new() -> Self {
        Self {
            value: 0,
            generation: 0,
            pid: 0,
            negative_waiters: 0,
            zero_waiters: 0,
        }
    }
    pub(super) const fn snapshot(&self) -> SemSnapshot {
        SemSnapshot {
            value: self.value,
            generation: self.generation,
        }
    }
}

/// Read-only state of one cell, including the counters exposed by semctl.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SemaphoreSnapshot {
    pub value: u16,
    pub pid: i32,
    pub negative_waiters: usize,
    pub zero_waiters: usize,
}

/// Metadata independent of native ABI padding and caller PID namespaces.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SemSetSnapshot {
    pub id: IpcId,
    pub key: i32,
    pub permission: IpcPermission,
    pub operation_time: i64,
    pub change_time: i64,
    pub semaphores: usize,
    pub removed: bool,
}

/// An unsuccessful set-control or pending-wait operation changes no state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SemSetError {
    Removed,
    InvalidIndex,
    InvalidCount,
    OutOfRange,
    GenerationExhausted,
    NoMemory,
    WrongArray,
}

/// One counted pending wait, bound to the exact set instance and cell.
/// The runtime retains this while sleeping and returns it under the same
/// object's lock on completion, cancellation, timeout or interruption.
#[must_use = "finish the pending wait before releasing its runtime owner"]
pub struct PendingSemWait {
    array: SemArrayId,
    semaphore: u16,
    kind: SemWaitKind,
}

/// Values, last operators, undo epochs, pending counts and lifetime metadata
/// share one owner. No raw mutable cell access or caller publication callback
/// can split a vector's value/undo/PID/time commit.
pub struct SemaphoreSet {
    id: IpcId,
    serial: u64,
    key: i32,
    permission: IpcPermission,
    operation_time: i64,
    change_time: i64,
    semaphores: Vec<Semaphore>,
    removed: bool,
}

impl SemaphoreSet {
    pub fn try_new(
        id: IpcId,
        key: i32,
        count: usize,
        mut permission: IpcPermission,
        now: i64,
    ) -> Result<Self, SemSetError> {
        let mut semaphores = Vec::new();
        semaphores
            .try_reserve_exact(count)
            .map_err(|_| SemSetError::NoMemory)?;
        semaphores.resize(count, Semaphore::new());
        permission.mode &= 0o777;
        Ok(Self {
            id,
            serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
            key,
            permission,
            operation_time: 0,
            change_time: now,
            semaphores,
            removed: false,
        })
    }
    pub const fn id(&self) -> IpcId {
        self.id
    }
    pub const fn key(&self) -> i32 {
        self.key
    }
    pub const fn permission(&self) -> IpcPermission {
        self.permission
    }
    pub const fn is_removed(&self) -> bool {
        self.removed
    }
    pub fn len(&self) -> usize {
        self.semaphores.len()
    }
    pub fn is_empty(&self) -> bool {
        self.semaphores.is_empty()
    }
    pub const fn identity(&self) -> SemArrayId {
        SemArrayId::new(self.id.raw(), self.serial)
    }
    pub fn snapshot(&self) -> SemSetSnapshot {
        SemSetSnapshot {
            id: self.id,
            key: self.key,
            permission: self.permission,
            operation_time: self.operation_time,
            change_time: self.change_time,
            semaphores: self.len(),
            removed: self.removed,
        }
    }
    pub fn cell(&self, index: usize) -> Option<SemaphoreSnapshot> {
        self.semaphores.get(index).map(|sem| SemaphoreSnapshot {
            value: sem.value,
            pid: sem.pid,
            negative_waiters: sem.negative_waiters,
            zero_waiters: sem.zero_waiters,
        })
    }
    /// Allocate an owned GETALL snapshot while the runtime holds its lock.
    /// Usercopy occurs only after releasing that lock.
    pub fn values(&self) -> Result<Vec<u16>, SemSetError> {
        let mut values = Vec::new();
        values
            .try_reserve_exact(self.len())
            .map_err(|_| SemSetError::NoMemory)?;
        values.extend(self.semaphores.iter().map(|sem| sem.value));
        Ok(values)
    }
    fn require_live(&self) -> Result<(), SemSetError> {
        if self.removed {
            Err(SemSetError::Removed)
        } else {
            Ok(())
        }
    }
    /// Commit already-authorized, mapped owner IDs. Creator IDs never change.
    pub fn update_permission(
        &mut self,
        uid: u32,
        gid: u32,
        mode: u16,
        now: i64,
    ) -> Result<(), SemSetError> {
        self.require_live()?;
        self.permission.uid = uid;
        self.permission.gid = gid;
        self.permission.mode = mode;
        self.change_time = now;
        Ok(())
    }
    pub fn mark_removed(&mut self, now: i64) -> bool {
        if self.removed {
            return false;
        }
        self.removed = true;
        self.change_time = now;
        true
    }
    /// SETVAL invalidates all previous undo owners for this cell only.
    pub fn set_value(
        &mut self,
        index: usize,
        value: u16,
        pid: i32,
        now: i64,
    ) -> Result<(), SemSetError> {
        self.require_live()?;
        let sem = self
            .semaphores
            .get_mut(index)
            .ok_or(SemSetError::InvalidIndex)?;
        if i32::from(value) > SEMVMX {
            return Err(SemSetError::OutOfRange);
        }
        let generation = sem
            .generation
            .checked_add(1)
            .ok_or(SemSetError::GenerationExhausted)?;
        sem.generation = generation;
        sem.value = value;
        sem.pid = pid;
        self.change_time = now;
        Ok(())
    }
    /// SETALL preflights every cell before changing values, undo epochs or
    /// metadata; even generation exhaustion cannot publish a partial update.
    pub fn set_values(&mut self, values: &[u16], pid: i32, now: i64) -> Result<(), SemSetError> {
        self.require_live()?;
        if values.len() != self.len() {
            return Err(SemSetError::InvalidCount);
        }
        if values.iter().any(|value| i32::from(*value) > SEMVMX) {
            return Err(SemSetError::OutOfRange);
        }
        if self.semaphores.iter().any(|sem| sem.generation == u64::MAX) {
            return Err(SemSetError::GenerationExhausted);
        }
        for (sem, value) in self.semaphores.iter_mut().zip(values) {
            sem.generation += 1;
            sem.value = *value;
            sem.pid = pid;
        }
        self.change_time = now;
        Ok(())
    }
    /// The runtime holds both the set lock and, for SEM_UNDO, the shared undo
    /// owner lock. Failed or blocked attempts change neither owner nor times.
    pub fn try_ops<Op: Copy + Into<SemBuf>>(
        &mut self,
        ops: &[Op],
        pid: i32,
        now: i64,
        undo: Option<&mut SemUndo>,
    ) -> Result<SemOpOutcome, SemOpError> {
        if self.removed {
            return Err(SemOpError::Removed);
        }
        let identity = self.identity();
        let outcome = try_semops(&mut self.semaphores, identity, ops, undo, pid)?;
        if outcome == SemOpOutcome::Committed {
            self.operation_time = now;
        }
        Ok(outcome)
    }
    /// Apply a final owner's complete adjustment batch under this set's lock.
    /// Ignore removed/reused sets and reset cells. A live adjustment that was
    /// clamped still updates pid/otime. The bool says whether any value changed.
    pub fn apply_undo(&mut self, batch: SemUndoBatch<'_>, pid: i32, now: i64) -> Option<bool> {
        if self.removed || batch.semid() != self.id.raw() {
            return None;
        }
        let identity = self.identity();
        let mut applied = false;
        let mut changed = false;
        for adjustment in batch.0 {
            let Some(sem) = self.semaphores.get_mut(usize::from(adjustment.semaphore)) else {
                continue;
            };
            let Some(value) = adjustment.apply(identity, sem.snapshot()) else {
                continue;
            };
            applied = true;
            changed |= sem.value != value;
            sem.value = value;
            sem.pid = pid;
        }
        if applied {
            self.operation_time = now;
        }
        applied.then_some(changed)
    }
    pub fn wait_ready(&self, blocked: SemBlock) -> Result<bool, SemSetError> {
        self.require_live()?;
        if blocked.array != self.identity() {
            return Err(SemSetError::WrongArray);
        }
        Ok(self
            .semaphores
            .get(usize::from(blocked.semaphore()))
            .is_none_or(|sem| blocked.may_retry(sem.value)))
    }
    /// Count the first blocking operation of a vector. Registration is kept
    /// separate from the attempt so the runtime preserves its existing wait
    /// protocol and signal/timeout precedence; readiness is rechecked at sleep.
    pub fn begin_wait(&mut self, blocked: SemBlock) -> Result<PendingSemWait, SemSetError> {
        if blocked.array != self.identity() {
            return Err(SemSetError::WrongArray);
        }
        let sem = self
            .semaphores
            .get_mut(usize::from(blocked.semaphore()))
            .ok_or(SemSetError::InvalidIndex)?;
        match blocked.kind() {
            SemWaitKind::Zero => sem.zero_waiters = sem.zero_waiters.saturating_add(1),
            SemWaitKind::Decrease => sem.negative_waiters = sem.negative_waiters.saturating_add(1),
        }
        Ok(PendingSemWait {
            array: blocked.array,
            semaphore: blocked.semaphore(),
            kind: blocked.kind(),
        })
    }
    /// Retire exactly one runtime wait, including on an already removed set.
    pub fn finish_wait(&mut self, pending: PendingSemWait) -> bool {
        if pending.array != self.identity() {
            return false;
        }
        let Some(sem) = self.semaphores.get_mut(usize::from(pending.semaphore)) else {
            return false;
        };
        match pending.kind {
            SemWaitKind::Zero => sem.zero_waiters = sem.zero_waiters.saturating_sub(1),
            SemWaitKind::Decrease => sem.negative_waiters = sem.negative_waiters.saturating_sub(1),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn set() -> SemaphoreSet {
        SemaphoreSet::try_new(
            IpcId::from_parts(1, 0),
            1,
            2,
            IpcPermission {
                uid: 0,
                gid: 0,
                cuid: 0,
                cgid: 0,
                mode: 0o600,
            },
            100,
        )
        .unwrap()
    }
    #[test]
    fn exhausted_setval_does_not_wrap_or_change_semaphore() {
        let mut set = set();
        set.semaphores[0].value = 7;
        set.semaphores[0].pid = 12;
        set.semaphores[0].generation = u64::MAX;
        assert_eq!(
            set.set_value(0, 20, 99, 200),
            Err(SemSetError::GenerationExhausted)
        );
        assert_eq!(set.cell(0).unwrap().value, 7);
        assert_eq!(set.cell(0).unwrap().pid, 12);
        assert_eq!(set.semaphores[0].generation, u64::MAX);
        assert_eq!(set.snapshot().change_time, 100);
    }
    #[test]
    fn failed_setall_preserves_every_value_and_undo_generation() {
        let mut set = set();
        set.semaphores[0].value = 7;
        set.semaphores[0].generation = 3;
        set.semaphores[1].value = 8;
        set.semaphores[1].generation = u64::MAX;
        assert_eq!(
            set.set_values(&[20], 99, 200),
            Err(SemSetError::InvalidCount)
        );
        assert_eq!(
            set.set_values(&[20, 30], 99, 200),
            Err(SemSetError::GenerationExhausted)
        );
        assert_eq!(set.cell(0).unwrap().value, 7);
        assert_eq!(set.semaphores[0].generation, 3);
        assert_eq!(set.cell(0).unwrap().pid, 0);
        assert_eq!(set.cell(1).unwrap().value, 8);
        assert_eq!(set.semaphores[1].generation, u64::MAX);
        assert_eq!(set.cell(1).unwrap().pid, 0);
        assert_eq!(set.snapshot().change_time, 100);
    }
}
