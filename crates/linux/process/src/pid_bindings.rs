//! Namespace-local PID numbers. Namespace hierarchy, permissions, and
//! task/zombie lifetime remain the responsibility of the embedding kernel.

use core::ops::RangeInclusive;

use hashbrown::HashMap;

use crate::Pid;

/// First number eligible again once automatic Linux PID allocation wraps.
pub const RESERVED_PID_START: Pid = 300;

/// A failure before publishing a namespace-local PID binding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PidBindingError {
    /// A PID is zero or outside the requested allocation bound.
    InvalidPid,
    /// A PID was already bound or is awaiting publication.
    InUse,
    /// This namespace is permanently closed to further allocations.
    Closed,
    /// No free PID remains in the current cyclic allocation range.
    Exhausted,
    /// Storage cannot be reserved for another binding or publication.
    NoMemory,
}

struct Binding {
    local: Pid,
    pending: bool,
    active: bool,
}

/// Exclusive receipt for one binding preparation. The caller keeps this with
/// the originating index until it commits or rolls back under the same lock.
#[must_use = "finish this reservation in its originating PID bindings"]
pub struct PidBindingReservation {
    global: Pid,
    inserted: bool,
}

/// How a caller settles a prepared binding.
#[derive(Clone, Copy)]
pub enum PidPublication {
    /// The process's own namespace acquires an active PID owner.
    Local,
    /// An ancestor only receives a numeric translation.
    Ancestor,
    /// Cancel preparation, removing only a binding inserted by this receipt.
    Rollback,
}

/// Namespace-local bijection and cyclic Linux PID allocation state.
///
/// Callers own locking. An uncommitted binding can be read for translation
/// while a fork is prepared, but it does not confer task existence; the
/// embedding core registry still owns that decision. PID bindings remain
/// through zombie state and can be explicitly released at authoritative reap.
pub struct PidBindings {
    by_global: HashMap<Pid, Binding>,
    by_local: HashMap<Pid, Pid>,
    allowed_max: RangeInclusive<Pid>,
    pid_max: Pid,
    next: Pid,
    closed: bool,
    pending: usize,
}

impl PidBindings {
    /// Creates an index with an exclusive `pid_max`. An optional prepared
    /// namespace init is prebound at PID 1 without yet counting as active.
    pub fn try_new(
        init: Option<Pid>,
        pid_max: Pid,
        mut allowed_max: RangeInclusive<Pid>,
    ) -> Result<Self, PidBindingError> {
        allowed_max = (*allowed_max.start()).max(RESERVED_PID_START + 1)..=*allowed_max.end();
        if !allowed_max.contains(&pid_max) {
            return Err(PidBindingError::InvalidPid);
        }
        let mut index = Self {
            by_global: HashMap::new(),
            by_local: HashMap::new(),
            allowed_max,
            pid_max,
            next: 1,
            closed: false,
            pending: 0,
        };
        if let Some(global) = init {
            if global == 0 {
                return Err(PidBindingError::InvalidPid);
            }
            index.insert(global, 1, false)?;
            index.next = 2;
        }
        Ok(index)
    }

    /// Current exclusive ceiling, which may be below an existing binding.
    pub fn pid_max(&self) -> Pid {
        self.pid_max
    }

    /// Changes future allocation only; existing bindings and cursor remain.
    pub fn set_pid_max(&mut self, pid_max: Pid) -> Result<(), PidBindingError> {
        if !self.allowed_max.contains(&pid_max) {
            return Err(PidBindingError::InvalidPid);
        }
        self.pid_max = pid_max;
        Ok(())
    }

    /// Last PID allocated automatically or prebound for namespace init.
    pub fn last_allocated_pid(&self) -> Pid {
        self.next - 1
    }

    /// Whether there are currently no bindings.
    pub fn is_empty(&self) -> bool {
        self.by_global.is_empty()
    }

    /// Returns a namespace-local translation for this kernel identity.
    pub fn visible_pid(&self, global: Pid) -> Option<Pid> {
        self.by_global.get(&global).map(|binding| binding.local)
    }

    /// Resolves a local PID without treating it as a fallback global number.
    pub fn global_pid(&self, local: Pid) -> Option<Pid> {
        self.by_local.get(&local).copied()
    }

    /// Denies future reservations; previously admitted owners can still finish.
    pub fn close(&mut self) {
        self.closed = true;
    }

    /// Whether any already-admitted publications still need to settle.
    pub fn has_pending(&self) -> bool {
        self.pending != 0
    }

    /// Reserves an exact or automatically allocated PID. A prebound PID 1
    /// may be adopted by the same global owner without reallocating its slot.
    pub fn try_reserve(
        &mut self,
        global: Pid,
        requested: Option<Pid>,
    ) -> Result<PidBindingReservation, PidBindingError> {
        if self.closed {
            return Err(PidBindingError::Closed);
        }
        if global == 0 || requested.is_some_and(|pid| !(1..self.pid_max).contains(&pid)) {
            return Err(PidBindingError::InvalidPid);
        }
        let next_pending = self
            .pending
            .checked_add(1)
            .ok_or(PidBindingError::NoMemory)?;
        let inserted = if let Some(binding) = self.by_global.get_mut(&global) {
            if binding.pending || requested.is_some_and(|pid| pid != binding.local) {
                return Err(PidBindingError::InUse);
            }
            binding.pending = true;
            false
        } else {
            let local = if let Some(pid) = requested {
                pid
            } else {
                let first = if self.next >= self.pid_max {
                    RESERVED_PID_START
                } else {
                    self.next
                };
                // The first pass may start below the wrap floor. A full
                // scan must never wait to revisit that now-ineligible start.
                (first..self.pid_max)
                    .chain(RESERVED_PID_START..first)
                    .find(|candidate| !self.by_local.contains_key(candidate))
                    .ok_or(PidBindingError::Exhausted)?
            };
            self.insert(global, local, true)?;
            if requested.is_none() {
                self.next = local + 1;
            }
            true
        };
        self.pending = next_pending;
        Ok(PidBindingReservation { global, inserted })
    }

    fn insert(&mut self, global: Pid, local: Pid, pending: bool) -> Result<(), PidBindingError> {
        if self.by_local.contains_key(&local) {
            return Err(PidBindingError::InUse);
        }
        self.by_global
            .try_reserve(1)
            .map_err(|_| PidBindingError::NoMemory)?;
        self.by_local
            .try_reserve(1)
            .map_err(|_| PidBindingError::NoMemory)?;
        self.by_global.insert(
            global,
            Binding {
                local,
                pending,
                active: false,
            },
        );
        self.by_local.insert(local, global);
        Ok(())
    }

    /// Settles a receipt on its originating index, without allocating.
    ///
    /// Returns whether an active PID owner was newly installed. `None`
    /// means the provided receipt does not describe a pending binding here.
    pub fn finish(
        &mut self,
        receipt: PidBindingReservation,
        outcome: PidPublication,
    ) -> Option<bool> {
        let binding = self.by_global.get_mut(&receipt.global)?;
        if !binding.pending {
            return None;
        }
        self.pending -= 1;
        binding.pending = false;
        match outcome {
            PidPublication::Local => Some(!core::mem::replace(&mut binding.active, true)),
            PidPublication::Ancestor => Some(false),
            PidPublication::Rollback => {
                if receipt.inserted {
                    self.release(receipt.global);
                }
                Some(false)
            }
        }
    }

    /// Releases a committed binding and returns whether it held an active
    /// owner. An outstanding preparation must settle before it can be released.
    pub fn release(&mut self, global: Pid) -> bool {
        if self
            .by_global
            .get(&global)
            .is_some_and(|binding| binding.pending)
        {
            return false;
        }
        let Some(binding) = self.by_global.remove(&global) else {
            return false;
        };
        let removed = self.by_local.remove(&binding.local);
        debug_assert_eq!(removed, Some(global));
        binding.active
    }
}
