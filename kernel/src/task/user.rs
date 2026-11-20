use axhal::uspace::{
    ExceptionInfo, ExceptionKind, ReturnReason, UserContext, UserReturnHookResult,
};
use axtask::{TaskCreateError, TaskInner};
use linux_raw_sys::general::{BUS_ADRERR, BUS_MCEERR_AO, BUS_MCEERR_AR, SEGV_ACCERR, SEGV_MAPERR};
use tk_linux_arch_x86_64::SEGV_CPERR;
use tk_linux_process_adapter::{LINUX_PID_MAX, Pid, try_pid_from_task_id};
use tk_linux_signal::{SignalInfo, Signo};

use super::{
    AsThread, TimerState, check_signals, do_exit, fail_closed_exit,
    force_rseq_fault_signal_current_thread, force_signal_current_thread, has_pending_fatal_signal,
    has_pending_syscall_signal, set_timer_state, terminate_rseq_fault_current_thread,
    wait_if_stopped,
};
use crate::{
    mm::{
        PageFaultFailure, PageFaultResult, UserMemoryCapability, handle_user_page_fault,
        map_usercopy_error,
    },
};

/// Maps an `ExceptionKind::Other` exception to the correct POSIX signal using
/// x86_64 exception information.
fn map_other_exception(exc_info: &ExceptionInfo) -> Signo {
    // x86_64 exception vectors that map to specific signals:
    match exc_info.vector {
        // Division error, Overflow, x87 FP, SIMD FP → SIGFPE
        0x00 | 0x04 | 0x10 | 0x13 => return Signo::SIGFPE,
        // Debug → SIGTRAP
        0x01 => return Signo::SIGTRAP,
        // Segment not present, Stack fault, Alignment check → SIGBUS
        0x0B | 0x0C | 0x11 => return Signo::SIGBUS,
        // Bound range exceeded, General protection, Double fault → SIGSEGV
        0x05 | 0x08 | 0x0D => return Signo::SIGSEGV,
        _ => {}
    }

    // Default: unknown exceptions are most likely access violations.
    // SIGSEGV is the safest default (SIGTRAP would incorrectly suggest a
    // debugger event).
    Signo::SIGSEGV
}

/// Preserve the Linux x86 #CP `siginfo_t` ABI instead of reducing the fault
/// to a generic SI_KERNEL SIGSEGV. `cr2` is the x86 fault-address register,
/// but #CP does not update it; Linux reports the trapping instruction address
/// in `si_addr` for that exception.
fn map_exception_signal_info(exc_info: &ExceptionInfo, instruction_pointer: usize) -> SignalInfo {
    if exc_info.vector == 1 && exc_info.error_code & (1 << 14) != 0 {
        return SignalInfo::new_fault(Signo::SIGTRAP, linux_raw_sys::general::TRAP_TRACE as i32, instruction_pointer);
    }
    if exc_info.vector == 21 {
        return control_protection_signal_info(instruction_pointer);
    }
    if exc_info.vector == 18 {
        // #MC arriving while executing a user image is delivered according
        // to that thread's PR_MCE_KILL policy. EARLY means action required;
        // LATE/DEFAULT report action optional and let normal signal policy
        // decide whether the task can continue.
        let code = match axtask::current().as_thread().mce_kill_policy() {
            1 => BUS_MCEERR_AR,
            _ => BUS_MCEERR_AO,
        };
        return SignalInfo::new_fault(Signo::SIGBUS, code as i32, instruction_pointer);
    }
    let signo = match exc_info.kind() {
        ExceptionKind::Misaligned => Signo::SIGBUS,
        ExceptionKind::Breakpoint => Signo::SIGTRAP,
        ExceptionKind::IllegalInstruction => Signo::SIGILL,
        ExceptionKind::Other => map_other_exception(exc_info),
    };
    SignalInfo::new_kernel(signo)
}

fn control_protection_signal_info(instruction_pointer: usize) -> SignalInfo {
    SignalInfo::new_fault(Signo::SIGSEGV, SEGV_CPERR as i32, instruction_pointer)
}

fn deliver_fatal_user_signal_info(info: SignalInfo) {
    force_signal_current_thread(info);
}

fn deliver_fatal_user_signal(signo: Signo) {
    deliver_fatal_user_signal_info(SignalInfo::new_kernel(signo));
}

fn acknowledge_user_return_interrupt(task: &TaskInner, pending: impl FnOnce() -> bool) {
    // The acquire acknowledgement synchronizes with a wake published before
    // it. Re-arm if the signal is still eligible, instead of erasing its only
    // route out of the next blocking syscall. A publication after the empty
    // recheck leaves a new interrupt set; nothing below clears it again.
    task.clear_interrupt();
    if pending() {
        task.interrupt();
    }
}

/// Fallibly creates an unpublished user task.
pub fn try_new_user_task(name: String, mut uctx: UserContext) -> AxResult<TaskInner> {
    TaskInner::try_new_with_id_limit(
        move || {
            let curr = axtask::current();
            debug!("Enter user space: ip={:#x}, sp={:#x}", uctx.ip(), uctx.sp());

            let thr = curr.as_thread();
            let tid = linux_pid_from_task_id(curr.id().as_u64())
                .unwrap_or_else(|error| fail_closed_exit(error));
            let child_tid = thr.take_child_tid_address() as *mut Pid;
            if !child_tid.is_null() {
                // Linux publishes CLONE_CHILD_SETTID from schedule_tail() in
                // the child context. A copy fault does not cancel the clone.
                let capability = UserMemoryCapability::new(thr.proc_data.aspace());
                let _ = capability
                    .write_value(child_tid, thr.proc_data.pid_ns().visible_pid(thr.tid()))
                    .map_err(map_usercopy_error);
            }
            while !thr.pending_exit() {
                // Covers initial inherited stops and a new stop arriving while
                // a prior value image is being retired. No user instruction
                // follows a reportable image until a real resume opens the gate.
                wait_if_stopped(thr, &mut uctx);
                if thr.pending_exit() { break; }
                // Cgroup/sysctl clamp writes commit their policy before
                // attempting every live runqueue transaction. A task that
                // was migrating during that bounded pass remains marked dirty
                // and retries here in normal task context, before its next
                // user entry. This never turns an IRQ/switch hook into a
                // scheduler-recursive policy path.
                crate::pseudofs::cgroup::reconcile_current_uclamp_if_stale();
                // The final rseq gate runs while interrupts are disabled by
                // `run_with_return_hook`; a Retry returns here with IRQs
                // restored so task-context scheduling/fault handling can run
                // before the next attempt.
                thr.ptrace_orig_rax
                    .store(u64::MAX, core::sync::atomic::Ordering::Release);
                let reason = loop {
                    let aspace = thr.proc_data.aspace();
                    match uctx.run_with_return_hook(|uctx| {
                        let action = thr.rseq_return_gate(uctx, &aspace);
                        if matches!(action, axhal::uspace::UserReturnHookAction::EnterUser) {
                            // The TSS map is CPU-local, while ioperm/iopl is
                            // task-local. Refresh or invalidate it only at
                            // this IRQ-disabled final return edge so a
                            // migration cannot expose a prior task's ports.
                            super::ptrace_runtime::prepare_user_step(thr, uctx);
                            uctx.debug_registers = thr.hardware_debug.lock().image();
                            thr.install_user_io_permissions();
                            #[cfg(feature = "rseq-slice-extension")]
                            return thr.rseq_slice_final_return();
                        }
                        action
                    }, || {
                        #[cfg(feature = "rseq-slice-extension")]
                        thr.maybe_extend_rseq_slice(&aspace);
                    }) {
                        UserReturnHookResult::Returned(reason) => break reason,
                        UserReturnHookResult::Retry => {
                            thr.perf_clock_domain_transition(false);
                            set_timer_state(&curr, TimerState::Kernel);
                            if thr.pending_exit() {
                                break ReturnReason::Interrupt;
                            }
                            // A nofault rseq snapshot may have observed a
                            // missing PTE or a writable VMA's read-only COW
                            // leaf. The hook has already restored IRQ state;
                            // resolve the complete area/descriptor span in
                            // task context before attempting the gate again.
                            if thr.prepare_rseq_retry(uctx.ip() as u64, &aspace).is_err() {
                                if !force_rseq_fault_signal_current_thread() {
                                    terminate_rseq_fault_current_thread();
                                }
                                break ReturnReason::Interrupt;
                            }
                            axtask::resched_if_needed();
                        }
                        UserReturnHookResult::Fault => {
                            thr.perf_clock_domain_transition(false);
                            set_timer_state(&curr, TimerState::Kernel);
                            // A registered area/descriptor which cannot be
                            // observed without faulting is visible as a fatal
                            // user-memory fault; signal processing remains in
                            // the normal kernel return path.
                            if !force_rseq_fault_signal_current_thread() {
                                terminate_rseq_fault_current_thread();
                            }
                            break ReturnReason::Interrupt;
                        }
                    }
                };

                // We have returned from a ring-3 execution context.  Settle
                // perf clock sources before any syscall/fault kernel work can
                // extend that user interval.
                thr.perf_clock_domain_transition(false);
                set_timer_state(&curr, TimerState::Kernel);

                match reason {
                    ReturnReason::Syscall => {
                        #[cfg(feature = "rseq-slice-extension")]
                        thr.rseq_slice_syscall_enter(uctx.sysno());
                        if thr.pending_exit() { break; }
                        thr.ptrace_orig_rax
                            .store(uctx.sysno() as u64, core::sync::atomic::Ordering::Release);
                        super::ptrace_runtime::handle_traced_syscall(thr, &mut uctx);
                    }
                    ReturnReason::PageFault(addr, flags) => {
                        let aspace_handle = thr.proc_data.aspace();
                        let result =
                            handle_user_page_fault(aspace_handle, addr, flags, uctx.sp().into());
                        if result != PageFaultResult::Handled {
                            debug!(
                                "{:?}: user page fault at {:#x} {:?}, pc={:#x}, sp={:#x}",
                                thr.proc_data.proc,
                                addr,
                                flags,
                                uctx.ip(),
                                uctx.sp(),
                            );
                            let info = match result {
                                PageFaultResult::Handled => unreachable!(),
                                PageFaultResult::Retry => {
                                    unreachable!("FaultSession consumes file-cache reclaim retries")
                                }
                                PageFaultResult::Failed(PageFaultFailure::OutOfMemory) => {
                                    SignalInfo::new_kernel(Signo::SIGKILL)
                                }
                                PageFaultResult::Failed(
                                    PageFaultFailure::BackingUnavailable
                                    | PageFaultFailure::InternalInconsistency,
                                ) => SignalInfo::new_fault(
                                    Signo::SIGBUS,
                                    BUS_ADRERR as i32,
                                    addr.as_usize(),
                                ),
                                PageFaultResult::Failed(PageFaultFailure::AddressNotMapped) => {
                                    SignalInfo::new_fault(
                                        Signo::SIGSEGV,
                                        SEGV_MAPERR as i32,
                                        addr.as_usize(),
                                    )
                                }
                                PageFaultResult::Failed(PageFaultFailure::AccessDenied) => {
                                    SignalInfo::new_fault(
                                        Signo::SIGSEGV,
                                        SEGV_ACCERR as i32,
                                        addr.as_usize(),
                                    )
                                }
                            };
                            deliver_fatal_user_signal_info(info);
                        }
                    }
                    ReturnReason::Interrupt => {}
                    ReturnReason::Exception(exc_info) => {
                        crate::uprobe::abort_xol(&mut uctx);
                        let watch_address = if exc_info.vector == 1 {
                            thr.hardware_debug.lock().trap(exc_info.error_code)
                        } else { None };
                        let info = watch_address.filter(|_| exc_info.error_code & (1 << 14) == 0).map(|_| SignalInfo::new_fault(
                            Signo::SIGTRAP, linux_raw_sys::general::TRAP_HWBKPT as i32, uctx.ip(),
                        )).unwrap_or_else(|| map_exception_signal_info(&exc_info, uctx.ip()));
                        deliver_fatal_user_signal_info(info);
                    }
                    r => {
                        warn!("Unexpected return reason: {r:?}");
                        deliver_fatal_user_signal(Signo::SIGSEGV);
                    }
                }

                if thr.pending_exit() {
                    break;
                }
                // Timer IRQ handling marks the task for preemption. Honor that
                // request at every user-return boundary, regardless of trap kind.
                axtask::resched_if_needed();

                if thr.proc_data.should_exit_for_exec(tid) {
                    if has_pending_fatal_signal(thr) {
                        while check_signals(thr, &mut uctx, None) {}
                    } else {
                        if let Err(error) = do_exit(0, false) {
                            fail_closed_exit(error);
                        }
                        continue;
                    }
                }

                while check_signals(thr, &mut uctx, None) {}

                // Block if the process has been stopped (by this or another thread).
                wait_if_stopped(thr, &mut uctx);

                if thr.proc_data.should_exit_for_exec(tid) {
                    if has_pending_fatal_signal(thr) {
                        while check_signals(thr, &mut uctx, None) {}
                    } else {
                        if let Err(error) = do_exit(0, false) {
                            fail_closed_exit(error);
                        }
                        continue;
                    }
                }

                thr.finish_signal_resume(&mut uctx);
                // This is the final user-return boundary; account the kernel
                // tail before the next interval begins at ring 3.
                thr.perf_clock_domain_transition(true);
                if set_timer_state(&curr, TimerState::User) {
                    // The CPU-timer worker became runnable after the earlier
                    // user-return safe point. Consume that wake before leaving
                    // the kernel so a pure CPU loop cannot defer publication.
                    axtask::resched_if_needed();
                }

                // A signal may arrive after check_signals but before this
                // tail. Acknowledge handled wakes, then preserve any still
                // eligible signal's next blocking-point wake. The cheap
                // hint is only a filter for the authoritative mask/action
                // predicate; it never decides delivery by itself.
                acknowledge_user_return_interrupt(&curr, || {
                    thr.signal.may_have_pending_signals() && has_pending_syscall_signal(thr)
                });

                // The same channel carries sibling exec wakes. A gate
                // published before acknowledgement is seen by this final
                // read; one published afterwards leaves its wake set.
                if thr.proc_data.should_exit_for_exec(tid) {
                    if has_pending_fatal_signal(thr) {
                        while check_signals(thr, &mut uctx, None) {}
                    } else {
                        if let Err(error) = do_exit(0, false) {
                            fail_closed_exit(error);
                        }
                        continue;
                    }
                }
            }
        },
        name,
        crate::config::KERNEL_STACK_SIZE,
        LINUX_PID_MAX as u64,
    )
    .map_err(task_create_error)
}

/// Admits one generic scheduler identity into the finite nonzero Linux PID/TID
/// domain without truncation.
pub(crate) fn linux_pid_from_task_id(task_id: u64) -> AxResult<Pid> {
    try_pid_from_task_id(task_id).map_err(|_| AxError::WouldBlock)
}

fn task_create_error(error: TaskCreateError) -> AxError {
    match error {
        TaskCreateError::InvalidStackSize => AxError::BadState,
        TaskCreateError::OutOfMemory => AxError::NoMemory,
        TaskCreateError::IdentifierExhausted => AxError::WouldBlock,
    }
}
use alloc::string::String;

use axerrno::{AxError, AxResult};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_return_keeps_an_unhandled_signal_published_before_acknowledgement() {
        let task = TaskInner::try_new(|| {}, "user-return-pending".into(), 64 * 1024).unwrap();
        task.interrupt();
        acknowledge_user_return_interrupt(&task, || true);
        assert!(task.is_interrupted());
    }

    #[test]
    fn user_return_keeps_a_signal_published_after_the_predicate_read() {
        let task = TaskInner::try_new(|| {}, "user-return-racing".into(), 64 * 1024).unwrap();
        acknowledge_user_return_interrupt(&task, || {
            assert!(!task.is_interrupted());
            // The empty predicate was read first; a producer publishes its
            // new wake before that old empty result reaches the caller.
            task.interrupt();
            false
        });
        assert!(task.is_interrupted());
    }

    #[test]
    fn user_return_clears_wakes_for_already_handled_or_ineligible_signals() {
        let task = TaskInner::try_new(|| {}, "user-return-handled".into(), 64 * 1024).unwrap();
        task.interrupt();
        acknowledge_user_return_interrupt(&task, || false);
        assert!(!task.is_interrupted());
    }

    #[test]
    fn linux_task_identity_exhaustion_maps_to_eagain_without_truncation() {
        assert_eq!(linux_pid_from_task_id(0), Err(AxError::WouldBlock));
        assert_eq!(
            linux_pid_from_task_id(LINUX_PID_MAX as u64),
            Ok(LINUX_PID_MAX)
        );
        assert_eq!(
            linux_pid_from_task_id(LINUX_PID_MAX as u64 + 1),
            Err(AxError::WouldBlock)
        );
        assert_eq!(
            task_create_error(TaskCreateError::IdentifierExhausted),
            AxError::WouldBlock
        );
    }

    #[test]
    fn debug_bs_status_uses_trace_code_and_the_saved_instruction_address() {
        let exception = ExceptionInfo { vector: 1, error_code: 1 << 14, cr2: 0, address: 0x1234 };
        let info = map_exception_signal_info(&exception, exception.address);
        assert_eq!(info.signo(), Signo::SIGTRAP);
        assert_eq!(info.code(), linux_raw_sys::general::TRAP_TRACE as i32);
        assert_eq!(info.fault_address(), 0x1234);
    }

    #[test]
    fn control_protection_fault_uses_the_trapping_instruction_address() {
        assert_eq!(
            control_protection_signal_info(0x7fff_1234_5000).fault_address(),
            0x7fff_1234_5000
        );
    }
}
