//! Runtime adapter for the optional native rseq slice-extension profile.

use alloc::sync::Arc;
use core::sync::atomic::Ordering;

use axerrno::{AxError, AxResult, LinuxError};
use axhal::{time::monotonic_time_nanos, uspace::UserReturnHookAction};
use axsync::Mutex;
use kernel_guard::NoPreemptIrqSave;
use tk_linux_rseq::{
    RSEQ_AREA_SIZE, RSEQ_SLICE_CONTROL_OFFSET, RSEQ_SLICE_EXT_AVAILABLE, RSEQ_SLICE_EXT_ENABLED,
    RSEQ_SLICE_YIELD_SYSCALL, RseqSliceControl,
};

use crate::{
    mm::{
        AddrSpace, UserMemoryCapability, UserNofaultError, try_current_irq_user_word_transaction,
    },
    task::{Thread, force_rseq_fault_signal_current_thread, terminate_rseq_fault_current_thread},
};

const RSEQ_FLAGS_OFFSET: usize = 16;
const PR_RSEQ_SLICE_EXTENSION_GET: usize = 1;
const PR_RSEQ_SLICE_EXTENSION_SET: usize = 2;
const PR_RSEQ_SLICE_EXT_ENABLE: usize = 1;
// Linux's in-kernel ENOTSUPP is not EOPNOTSUPP and has no AxError variant.
const ENOTSUPP_RESULT: isize = -524;

pub(crate) fn rseq_slice_enabled() -> bool {
    static ENABLED: spin::Once<bool> = spin::Once::new();
    *ENABLED.call_once(|| {
        !matches!(
            axhal::boot::command_line_value("rseq_slice_ext"),
            Some("0" | "n" | "N" | "no" | "NO" | "off" | "OFF" | "false" | "FALSE"),
        )
    })
}

fn slice_fault_current() {
    if !force_rseq_fault_signal_current_thread() {
        terminate_rseq_fault_current_thread();
    }
}

impl Thread {
    /// Called only by the frame-aware user IRQ dispatch after the IRQ's
    /// handler returned. A contended image/page-table view declines the
    /// extension rather than faulting or waiting at this scheduler boundary.
    pub(crate) fn maybe_extend_rseq_slice(&self, aspace: &Arc<Mutex<AddrSpace>>) {
        axtask::defer_user_irq_preempt(|| {
            if self.revoke_rseq_slice() {
                // Another reschedule request interrupts an already granted
                // slice. Do not clear its new pending scheduler bit.
                return false;
            }
            let task = axtask::current();
            if self.pending_exit()
                || task.is_interrupted()
                || self.signal.may_have_pending_signals()
            {
                return false;
            }
            let Some(registration) = self.with_rseq_state(|state| {
                if !state.slice().enabled()
                    || state.slice().clear_pending()
                    || !state.pending_events().is_empty()
                    || state.has_pending_operation()
                {
                    return None;
                }
                state.registration()
            }) else {
                return false;
            };
            let address = registration.area_address() as usize + RSEQ_SLICE_CONTROL_OFFSET;
            let result = try_current_irq_user_word_transaction(aspace, address, |tx| {
                let mut bytes = [0; 4];
                tx.read(address, &mut bytes)?;
                let Some(grant) =
                    RseqSliceControl::from_raw(u32::from_ne_bytes(bytes)).grant_word()
                else {
                    return Ok(false);
                };
                let grant = grant.to_ne_bytes();
                let destination = tx.pin_user_write(address, grant.len())?;
                // There is no remote writer of the current task's policy or
                // scheduler switch while this CPU owns the IRQ-off context.
                let mut state = self.rseq.lock();
                tx.write_pinned(&destination, &grant);
                // Linux starts the budget after publishing the grant.
                if state.slice_mut().grant(monotonic_time_nanos()).is_none() {
                    tx.write_pinned(&destination, &[0; 4]);
                    return Ok(false);
                }
                self.rseq_slice_work.store(true, Ordering::Relaxed);
                Ok(true)
            });
            match result {
                Ok(granted) => granted,
                Err(UserNofaultError::Retry) => false,
                Err(_) => {
                    self.rseq_slice_fault.store(true, Ordering::Relaxed);
                    false
                }
            }
        });
    }

    /// Revokes on real switch-out or a new reschedule. The existing rseq
    /// user-return transaction owns deferred clearing; the IRQ timer never
    /// touches user memory.
    pub(in crate::task) fn revoke_rseq_slice(&self) -> bool {
        if !self.rseq_slice_work.swap(false, Ordering::Relaxed) {
            return false;
        }
        self.with_rseq_state(|state| state.slice_mut().revoke());
        axruntime::cancel_current_preempt_deadline();
        true
    }

    /// Validate and arm the deadline at the final IRQ-disabled ring-3 gate.
    pub(crate) fn rseq_slice_final_return(&self) -> UserReturnHookAction {
        if !self.rseq_slice_work.load(Ordering::Relaxed) {
            return UserReturnHookAction::EnterUser;
        }
        let deadline = self.with_rseq_state(|state| state.slice().deadline());
        if let Some(deadline) = deadline
            && monotonic_time_nanos() < deadline
            && !axtask::current_need_resched()
            && !axtask::current().is_interrupted()
        {
            axruntime::arm_current_preempt_deadline(deadline);
            if monotonic_time_nanos() < deadline {
                return UserReturnHookAction::EnterUser;
            }
        }
        self.revoke_rseq_slice();
        axtask::request_resched_current();
        UserReturnHookAction::Retry
    }

    /// Called for *all* native syscall entries before ptrace/seccomp (even
    /// entries later skipped). An actual grant is relinquished here, not in
    /// the dedicated syscall body.
    pub(crate) fn rseq_slice_syscall_enter(&self, syscall: usize) {
        if !self.rseq_slice_work.load(Ordering::Relaxed) {
            return;
        }
        let registration = {
            let _guard = NoPreemptIrqSave::new();
            if !self.rseq_slice_work.swap(false, Ordering::Relaxed) {
                return;
            }
            let registration = self.with_rseq_state(|state| {
                state
                    .slice_mut()
                    .on_syscall(monotonic_time_nanos(), syscall == RSEQ_SLICE_YIELD_SYSCALL)
                    .then(|| state.registration())
                    .flatten()
            });
            axruntime::cancel_current_preempt_deadline();
            axtask::request_resched_current();
            registration
        };
        axtask::resched_if_needed();
        if let Some(registration) = registration {
            let pointer =
                (registration.area_address() as usize + RSEQ_SLICE_CONTROL_OFFSET) as *mut u32;
            let memory = UserMemoryCapability::new(self.proc_data.aspace());
            if memory.write_value(pointer, 0).is_err() {
                slice_fault_current();
            } else {
                self.with_rseq_state(|state| state.slice_mut().user_cleared());
            }
        }
    }

    /// Returns and atomically consumes the result of the native entry work.
    pub(crate) fn take_rseq_slice_yielded(&self) -> isize {
        self.with_rseq_state(|state| state.slice_mut().take_yielded() as isize)
    }

    /// Validates `PR_RSEQ_SLICE_EXTENSION` (the prctl dispatcher checks arg4/5).
    pub(crate) fn rseq_slice_prctl(&self, command: usize, flags: usize) -> AxResult<isize> {
        match command {
            PR_RSEQ_SLICE_EXTENSION_GET if flags == 0 => {
                return Ok(self.with_rseq_state(|state| state.slice().enabled() as isize));
            }
            PR_RSEQ_SLICE_EXTENSION_SET if flags & !PR_RSEQ_SLICE_EXT_ENABLE == 0 => {}
            _ => return Err(AxError::InvalidInput),
        }
        if !rseq_slice_enabled() {
            return Ok(ENOTSUPP_RESULT);
        }
        let (registration, old_enabled) =
            self.with_rseq_state(|state| (state.registration(), state.slice().enabled()));
        let registration = registration.ok_or(LinuxError::ENXIO)?;
        if registration.area_length() as usize <= RSEQ_AREA_SIZE {
            return Ok(ENOTSUPP_RESULT);
        }
        let enabled = flags & PR_RSEQ_SLICE_EXT_ENABLE != 0;
        if enabled == old_enabled {
            return Ok(0);
        }
        let address = (registration.area_address() as usize + RSEQ_FLAGS_OFFSET) as *mut u32;
        let memory = UserMemoryCapability::new(self.proc_data.aspace());
        let valid = RSEQ_SLICE_EXT_AVAILABLE
            | if old_enabled {
                RSEQ_SLICE_EXT_ENABLED
            } else {
                0
            };
        let updated = memory
            .read_value(address.cast_const())
            .ok()
            .filter(|current| current & valid == valid)
            .map(|current| {
                (current & !RSEQ_SLICE_EXT_ENABLED)
                    | if enabled { RSEQ_SLICE_EXT_ENABLED } else { 0 }
            });
        if !updated.is_some_and(|value| memory.write_value(address, value).is_ok()) {
            slice_fault_current();
            return Err(LinuxError::EFAULT.into());
        }
        self.with_rseq_state(|state| state.slice_mut().set_enabled(enabled));
        Ok(0)
    }
}
