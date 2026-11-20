use alloc::{collections::TryReserveError, vec::Vec};
use core::time::Duration;

use axhal::uspace::UserContext;
use syscalls::Sysno;
use tk_linux_signal::SignalOSAction;

use super::{AlarmClock, Thread};

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum RestartClass {
    Sys,
    NoIntr,
    NoHand,
}

#[derive(Debug, Clone, Copy)]
struct SavedSyscall {
    sysno: usize,
    args: [usize; 6],
    return_ip: usize,
    restart_ip: usize,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct FutexWaitRestart {
    pub uaddr: usize,
    pub expected: u32,
    pub bitset: u32,
    pub deadline: Duration,
    pub clock: AlarmClock,
    pub private: bool,
}

/// Clock a restarted sleep's deadline is expressed on.
///
/// Linux stores one `clockid_t` in `restart->nanosleep.clockid` and reads it
/// back from `t.timer.base->clockid`; both the hrtimer clocks and the encoded
/// CPU clocks fit in that field.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum SleepClock {
    /// Wall clock served by the alarm/hrtimer sleep path.
    Wall(AlarmClock),
    /// Encoded Linux CPU clock (`~pid << 3 | clock-type`), resolved again on
    /// every restart exactly like `posix_cpu_nsleep_restart()`.
    Cpu(i32),
}

/// Linux `struct restart_block::nanosleep` (`kernel/time/hrtimer.c`).
///
/// `hrtimer_nanosleep()` records the *absolute* expiry and the clock the
/// original request was made on, so a restarted relative sleep resumes at the
/// original deadline instead of sleeping the requested interval again. Only a
/// relative `nanosleep()`/`clock_nanosleep()` request arms this block:
/// `clock_nanosleep()` with `TIMER_ABSTIME` returns `-ERESTARTNOHAND` without a
/// restart block, for the wall clocks and for the CPU clocks alike.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct NanosleepRestart {
    /// Absolute expiry, from `hrtimer_get_expires()` (or the CPU timer's
    /// remaining time) after the first attempt armed its timer.
    pub deadline: Duration,
    /// Clock the deadline is expressed on.
    pub clock: SleepClock,
    /// User `struct timespec *rem`, or null. Linux's
    /// `restart->nanosleep.rmtp` is written on every interrupt of the
    /// restarted sleep.
    pub rem: usize,
}

/// Linux `struct restart_block::poll` (`fs/select.c`).
///
/// `SYSCALL_DEFINE3(poll)` records the caller's descriptor array and the
/// absolute `end_time` through `set_restart_fn(restart_block, do_restart_poll)`.
/// That helper returns `-ERESTART_RESTARTBLOCK`, so the interrupted call's
/// transparent restart -- with or without a handler -- re-enters
/// `restart_syscall`, and `do_restart_poll()` resumes the wait at the
/// absolute expiry instead of recomputing the relative timeout.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) struct PollRestart {
    /// User `struct pollfd` array, re-read on every restart exactly like
    /// `do_restart_poll()` → `do_sys_poll()`.
    pub fds: usize,
    /// Admitted entry count.
    pub nfds: u32,
    /// Absolute expiry of the original timeout, or `None` for an infinite
    /// wait. Linux stores `end_time` as an absolute ktime.
    pub deadline: Option<Duration>,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum RestartBlock {
    FutexWait(FutexWaitRestart),
    Nanosleep(NanosleepRestart),
    Poll(PollRestart),
}

#[derive(Debug, Clone, Copy)]
enum RestartActionKind {
    Replay,
    RestartBlock(RestartBlock),
}

#[derive(Debug, Clone, Copy)]
struct RestartAction {
    syscall: SavedSyscall,
    kind: RestartActionKind,
}

#[derive(Debug, Clone, Copy)]
struct PendingRestart {
    class: RestartClass,
    action: RestartAction,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum RestartDecision {
    Pending,
    Restart,
    ReturnEintr,
}

#[derive(Debug, Clone, Copy)]
struct RestartState {
    action: RestartAction,
    class: RestartClass,
    decision: RestartDecision,
}

/// Maximum number of interrupted syscalls retained across nested signal
/// handlers.
///
/// Reaching this limit does not reject signal delivery. The interrupted
/// syscall at the overflowing depth simply remains `EINTR`, which is always a
/// valid Linux-visible outcome for a signal interruption. Reserving the whole
/// bounded ledger when the thread is created keeps the later admission path
/// allocation-free while it holds the restart spin lock.
// Sixteen nested restartable handlers are already far beyond ordinary signal
// use. This bounds the per-thread reservation to a few KiB; it does not cap
// signal-handler nesting itself because deeper interrupted syscalls continue
// with `EINTR`.
const MAX_RESTART_DEPTH: usize = 16;

#[derive(Debug)]
pub(crate) struct RestartTracker {
    signal_handler_depth: usize,
    current_restart: Option<PendingRestart>,
    armed_restart_block: Option<RestartBlock>,
    restart_states: Vec<RestartState>,
    resume_restored_context: bool,
}

const SYSCALL_INSN_LEN: usize = 2;

impl SavedSyscall {
    fn capture(uctx: &UserContext) -> Self {
        let return_ip = uctx.ip();
        Self {
            sysno: uctx.sysno(),
            args: [
                uctx.arg0(),
                uctx.arg1(),
                uctx.arg2(),
                uctx.arg3(),
                uctx.arg4(),
                uctx.arg5(),
            ],
            return_ip,
            restart_ip: return_ip.saturating_sub(SYSCALL_INSN_LEN),
        }
    }

    fn restore(self, uctx: &mut UserContext) {
        uctx.set_sysno(self.sysno);
        uctx.set_arg0(self.args[0]);
        uctx.set_arg1(self.args[1]);
        uctx.set_arg2(self.args[2]);
        uctx.set_arg3(self.args[3]);
        uctx.set_arg4(self.args[4]);
        uctx.set_arg5(self.args[5]);
        uctx.set_ip(self.restart_ip);
    }

    fn restore_restart_syscall(self, uctx: &mut UserContext) {
        uctx.set_sysno(Sysno::restart_syscall as usize);
        uctx.set_arg0(0);
        uctx.set_arg1(0);
        uctx.set_arg2(0);
        uctx.set_arg3(0);
        uctx.set_arg4(0);
        uctx.set_arg5(0);
        uctx.set_ip(self.restart_ip);
    }

    fn matches_return_context(self, uctx: &UserContext) -> bool {
        uctx.ip() == self.return_ip
    }
}

impl RestartAction {
    fn matches_return_context(self, uctx: &UserContext) -> bool {
        self.syscall.matches_return_context(uctx)
    }

    fn restore(self, tracker: &mut RestartTracker, uctx: &mut UserContext) {
        match self.kind {
            RestartActionKind::Replay => self.syscall.restore(uctx),
            RestartActionKind::RestartBlock(block) => {
                tracker.armed_restart_block = Some(block);
                self.syscall.restore_restart_syscall(uctx);
            }
        }
    }
}

impl RestartClass {
    fn decide_for_handler(self, restartable_handler: bool) -> RestartDecision {
        match self {
            RestartClass::Sys => {
                if restartable_handler {
                    RestartDecision::Restart
                } else {
                    RestartDecision::ReturnEintr
                }
            }
            RestartClass::NoIntr => RestartDecision::Restart,
            RestartClass::NoHand => RestartDecision::ReturnEintr,
        }
    }

    fn decide_for_non_handler(self) -> RestartDecision {
        match self {
            RestartClass::Sys | RestartClass::NoIntr | RestartClass::NoHand => {
                RestartDecision::Restart
            }
        }
    }
}

impl RestartTracker {
    pub(crate) fn try_new() -> Result<Self, TryReserveError> {
        let mut restart_states = Vec::new();
        restart_states.try_reserve_exact(MAX_RESTART_DEPTH)?;
        Ok(Self {
            signal_handler_depth: 0,
            current_restart: None,
            armed_restart_block: None,
            restart_states,
            resume_restored_context: false,
        })
    }

    /// Copies only the state needed to continue already-entered signal
    /// handlers after fork. The destination reserved its bounded ledger at
    /// thread construction, so this cannot allocate or import signal queues.
    pub(crate) fn copy_handler_state_from(&mut self, source: &Self) {
        self.signal_handler_depth = source.signal_handler_depth;
        self.current_restart = source.current_restart;
        self.armed_restart_block = source.armed_restart_block;
        self.restart_states.clear();
        self.restart_states
            .extend_from_slice(&source.restart_states);
        self.resume_restored_context = source.resume_restored_context;
    }

    fn enter_syscall(
        &mut self,
        uctx: &UserContext,
        preserve_restart_state: bool,
        restart_class: Option<RestartClass>,
    ) -> usize {
        self.current_restart = restart_class.map(|class| PendingRestart {
            class,
            action: RestartAction {
                syscall: SavedSyscall::capture(uctx),
                kind: RestartActionKind::Replay,
            },
        });
        // x86 restore_sigcontext resets the restart function. Ordinary
        // syscall entry does not: a handler may query getpid (or see a
        // failed usercopy) before explicitly invoking restart_syscall.
        if uctx.sysno() == Sysno::rt_sigreturn as usize {
            self.clear_restart_block();
        }
        if !preserve_restart_state && self.signal_handler_depth == 0 {
            self.restart_states.clear();
            self.resume_restored_context = false;
        }
        self.signal_handler_depth
    }

    /// Finish the same entry transaction before publishing a return value.
    /// A handler or sigreturn may already own the live user register image.
    fn finish_syscall(&mut self, entry_depth: usize) -> bool {
        self.current_restart = None;
        !core::mem::take(&mut self.resume_restored_context)
            && self.signal_handler_depth == entry_depth
    }

    fn in_signal_handler(&self) -> bool {
        self.signal_handler_depth > 0
    }

    fn signal_handler_depth(&self) -> usize {
        self.signal_handler_depth
    }

    fn install_restart_block(&mut self, block: RestartBlock) {
        // Published here, not only from `RestartAction::restore()`: Linux's
        // `set_restart_fn()` stores the resume function while the syscall is
        // still returning, so a *handler* that calls `restart_syscall()` finds
        // it, and so does the kernel's own transparent restart when no handler
        // runs. Poll/hrtimer keep that function installed even after a
        // successful restart. Futex's restart function clears itself on
        // entry; valid new sleeps and sigreturn are the other reset owners.
        self.armed_restart_block = Some(block);
        let Some(restart) = self.current_restart.as_mut() else {
            return;
        };
        restart.action.kind = RestartActionKind::RestartBlock(block);
    }

    fn clear_restart_block(&mut self) {
        self.armed_restart_block = None;
    }

    fn begin_restart_syscall(&mut self, uctx: &UserContext) -> Option<RestartBlock> {
        let block = self.armed_restart_block?;
        // kernel/futex/waitwake.c:futex_wait_restart explicitly installs
        // do_no_restart_syscall before re-entering the wait. Poll and both
        // wall/CPU nanosleep restart handlers do not consume the function.
        if matches!(block, RestartBlock::FutexWait(_)) {
            self.clear_restart_block();
        }
        self.current_restart = Some(PendingRestart {
            // The syscall being restarted here is the caller's
            // `restart_syscall`, and every block in this ledger resumes work
            // whose Linux return code is `-ERESTART_RESTARTBLOCK`
            // (`nanosleep`, futex, `poll`). `handle_signal()` on x86_64 maps
            // it to `-EINTR` (`arch/x86/kernel/signal.c`), even when the
            // handler asked for `SA_RESTART`, so a second interrupt of a
            // restarted wait is never replayed behind the handler's back.
            class: RestartClass::NoHand,
            action: RestartAction {
                syscall: SavedSyscall::capture(uctx),
                kind: RestartActionKind::RestartBlock(block),
            },
        });
        Some(block)
    }

    /// Records a restart candidate without allocating.
    ///
    /// `false` means that no candidate was present or that the bounded ledger
    /// was full. In either case the syscall's existing `EINTR` result remains
    /// authoritative.
    fn request_syscall_restart(&mut self) -> bool {
        let Some(restart) = self.current_restart else {
            return false;
        };
        if self.restart_states.len() == MAX_RESTART_DEPTH {
            return false;
        }
        debug_assert!(self.restart_states.capacity() >= MAX_RESTART_DEPTH);
        self.restart_states.push(RestartState {
            action: restart.action,
            class: restart.class,
            decision: RestartDecision::Pending,
        });
        true
    }

    fn finish_signal_delivery(&mut self, os_action: SignalOSAction, restartable_handler: bool) {
        match os_action {
            SignalOSAction::Handler => {
                self.signal_handler_depth += 1;
                if let Some(state) = self.restart_states.last_mut()
                    && state.decision == RestartDecision::Pending
                {
                    state.decision = state.class.decide_for_handler(restartable_handler);
                }
            }
            _ => {
                if let Some(state) = self.restart_states.last_mut()
                    && state.decision == RestartDecision::Pending
                {
                    state.decision = state.class.decide_for_non_handler();
                }
            }
        }
    }

    fn finish_signal_resume(&mut self, uctx: &mut UserContext) {
        if self.signal_handler_depth != 0 {
            return;
        }

        let Some(state) = self.restart_states.last().copied() else {
            return;
        };
        if !state.action.matches_return_context(uctx) {
            return;
        }

        let state = self.restart_states.pop().unwrap();
        // Ptrace can suppress the signal, or reinject one whose disposition
        // drops it before delivery. No handler callback then selects a restart
        // decision. At the final user edge this is Linux's no-handler case,
        // not an observable EINTR. A debugger-written return value must win.
        let no_handler_restart = state.decision == RestartDecision::Pending
            && uctx.retval() == (-4isize) as usize
            && state.class.decide_for_non_handler() == RestartDecision::Restart;
        if state.decision == RestartDecision::Restart || no_handler_restart {
            state.action.restore(self, uctx);
        }
    }

    fn complete_sigreturn(&mut self, uctx: &mut UserContext) {
        if self.signal_handler_depth > 0 {
            self.signal_handler_depth -= 1;
        }

        let Some(state) = self.restart_states.last().copied() else {
            return;
        };
        if !state.action.matches_return_context(uctx) {
            return;
        }

        let state = self.restart_states.pop().unwrap();
        if state.decision == RestartDecision::Restart {
            state.action.restore(self, uctx);
            self.resume_restored_context = true;
        }
    }

    #[cfg(test)]
    fn take_resume_restored_context(&mut self) -> bool {
        core::mem::take(&mut self.resume_restored_context)
    }

    /// A debugger edits the live syscall frame, not an ancestor handler's
    /// saved restart. Keep the private replay ledger coherent with that frame.
    fn ptrace_update_registers(
        &mut self,
        original_ip: usize,
        regs: &super::registers::GeneralRegisters,
    ) {
        let cancel = (regs[15] as i64) < 0;
        let update = |saved: &mut SavedSyscall| {
            saved.sysno = regs[15] as usize;
            saved.args = [
                regs[14] as usize,
                regs[13] as usize,
                regs[12] as usize,
                regs[7] as usize,
                regs[9] as usize,
                regs[8] as usize,
            ];
            saved.return_ip = regs[16] as usize;
            saved.restart_ip = saved.return_ip.saturating_sub(SYSCALL_INSN_LEN);
        };
        if let Some(current) = self.current_restart.as_mut()
            && current.action.syscall.return_ip == original_ip
        {
            if cancel {
                self.current_restart = None;
                self.armed_restart_block = None;
            } else {
                update(&mut current.action.syscall);
            }
        }
        if let Some(state) = self.restart_states.last_mut()
            && state.action.syscall.return_ip == original_ip
        {
            if cancel {
                self.restart_states.pop();
                self.armed_restart_block = None;
            } else {
                update(&mut state.action.syscall);
            }
        }
    }

}

impl Thread {
    pub(crate) fn ptrace_update_restart_registers(
        &self,
        original_ip: usize,
        regs: &super::registers::GeneralRegisters,
    ) {
        self.restart
            .lock()
            .ptrace_update_registers(original_ip, regs);
    }

    pub(crate) fn enter_syscall(
        &self,
        uctx: &UserContext,
        preserve_restart_state: bool,
        restart_class: Option<RestartClass>,
    ) -> usize {
        self.restart
            .lock()
            .enter_syscall(uctx, preserve_restart_state, restart_class)
    }

    pub(crate) fn in_signal_handler(&self) -> bool {
        self.restart.lock().in_signal_handler()
    }

    pub(crate) fn signal_handler_depth(&self) -> usize {
        self.restart.lock().signal_handler_depth()
    }

    pub(crate) fn request_syscall_restart(&self) -> bool {
        self.restart.lock().request_syscall_restart()
    }

    pub(crate) fn install_restart_block(&self, block: RestartBlock) {
        self.restart.lock().install_restart_block(block);
    }

    /// Clears only the persistent Linux restart function, not the current
    /// syscall entry/exit transaction or a saved signal-frame replay.
    pub(crate) fn clear_restart_block(&self) {
        self.restart.lock().clear_restart_block();
    }

    pub(crate) fn begin_restart_syscall(&self, uctx: &UserContext) -> Option<RestartBlock> {
        self.restart.lock().begin_restart_syscall(uctx)
    }

    pub(crate) fn finish_signal_delivery(
        &self,
        os_action: SignalOSAction,
        restartable_handler: bool,
    ) {
        self.restart
            .lock()
            .finish_signal_delivery(os_action, restartable_handler);
    }

    pub(crate) fn complete_sigreturn(&self, uctx: &mut UserContext) {
        self.restart.lock().complete_sigreturn(uctx);
    }

    pub(crate) fn finish_signal_resume(&self, uctx: &mut UserContext) {
        self.restart.lock().finish_signal_resume(uctx);
    }

    pub(crate) fn finish_syscall(&self, entry_depth: usize) -> bool {
        self.restart.lock().finish_syscall(entry_depth)
    }
}

#[cfg(test)]
mod tests {
    use axhal::uspace::UserContext;
    use memory_addr::VirtAddr;
    use syscalls::Sysno;

    use super::*;

    fn make_uctx(arg0: usize, sysno: usize, ip: usize) -> UserContext {
        let mut uctx = UserContext::new(ip, VirtAddr::from_usize(0x8000), arg0);
        uctx.set_sysno(sysno);
        uctx.set_arg1(0x22);
        uctx.set_arg2(0x33);
        uctx.set_arg3(0x44);
        uctx.set_arg4(0x55);
        uctx.set_arg5(0x66);
        uctx
    }

    #[test]
    fn syscall_exit_never_overwrites_a_handler_or_a_restored_context() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let frame = make_uctx(1, 2, 0x1000);
        let entry = tracker.enter_syscall(&frame, false, Some(RestartClass::Sys));
        assert!(tracker.finish_syscall(entry));
        assert!(tracker.current_restart.is_none());

        let entry = tracker.enter_syscall(&frame, false, Some(RestartClass::Sys));
        tracker.finish_signal_delivery(SignalOSAction::Handler, false);
        assert!(!tracker.finish_syscall(entry));
        assert!(tracker.current_restart.is_none());

        let entry = tracker.enter_syscall(&frame, true, None);
        tracker.resume_restored_context = true;
        assert!(!tracker.finish_syscall(entry));
        assert!(!tracker.resume_restored_context);
        // The next ordinary syscall in the handler can publish its own return.
        let entry = tracker.enter_syscall(&frame, false, None);
        assert!(tracker.finish_syscall(entry));
    }

    #[test]
    fn ptrace_restart_uses_changed_arguments_even_when_orig_rax_is_unchanged() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let mut context = make_uctx(0x11, 0x77, 0x1000);
        tracker.enter_syscall(&context, false, Some(RestartClass::Sys));
        assert!(tracker.request_syscall_restart());
        tracker.finish_signal_delivery(SignalOSAction::Continue, false);
        let mut regs = [0; super::super::registers::NUM_GREGS];
        super::super::registers::fill_gregs(&context, 0x77, &mut regs);
        regs[14] = 0x99;
        regs[13] = 0x88;
        tracker.ptrace_update_registers(context.ip(), &regs);
        tracker.finish_signal_resume(&mut context);
        assert_eq!(context.arg0(), 0x99);
        assert_eq!(context.arg1(), 0x88);
        assert_eq!(context.sysno(), 0x77);
        assert_eq!(context.ip(), 0x1000 - SYSCALL_INSN_LEN);
    }

    #[test]
    fn ptrace_negative_orig_rax_cancels_only_the_current_restart_frame() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let outer = make_uctx(0x11, 0x77, 0x1000);
        tracker.enter_syscall(&outer, false, Some(RestartClass::Sys));
        assert!(tracker.request_syscall_restart());
        tracker.finish_signal_delivery(SignalOSAction::Handler, true);
        let inner = make_uctx(0x22, 0x88, 0x4000);
        tracker.enter_syscall(&inner, true, Some(RestartClass::Sys));
        assert!(tracker.request_syscall_restart());
        let mut regs = [0; super::super::registers::NUM_GREGS];
        super::super::registers::fill_gregs(&inner, u64::MAX, &mut regs);
        tracker.ptrace_update_registers(inner.ip(), &regs);
        assert!(tracker.current_restart.is_none());
        assert_eq!(tracker.restart_states.len(), 1);
        assert_eq!(tracker.restart_states[0].action.syscall.sysno, 0x77);
    }

    #[test]
    fn saved_syscall_round_trips_registers() {
        let mut uctx = make_uctx(0x11, 0x77, 0x1000);
        let saved = SavedSyscall::capture(&uctx);

        uctx.set_sysno(0x99);
        uctx.set_arg0(0xaa);
        uctx.set_arg1(0xbb);
        uctx.set_arg2(0xcc);
        uctx.set_arg3(0xdd);
        uctx.set_arg4(0xee);
        uctx.set_arg5(0xff);
        uctx.set_ip(0x2000);

        saved.restore(&mut uctx);

        assert_eq!(uctx.sysno(), 0x77);
        assert_eq!(uctx.arg0(), 0x11);
        assert_eq!(uctx.arg1(), 0x22);
        assert_eq!(uctx.arg2(), 0x33);
        assert_eq!(uctx.arg3(), 0x44);
        assert_eq!(uctx.arg4(), 0x55);
        assert_eq!(uctx.arg5(), 0x66);
        assert_eq!(uctx.ip(), 0x1000 - SYSCALL_INSN_LEN);
    }

    #[test]
    fn sigreturn_without_active_handler_does_not_panic_or_mutate_state() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let mut context = make_uctx(0x11, 0x77, 0x1000);

        tracker.complete_sigreturn(&mut context);

        assert_eq!(tracker.signal_handler_depth(), 0);
        assert!(tracker.restart_states.is_empty());
        assert_eq!(context.ip(), 0x1000);
        assert_eq!(context.sysno(), 0x77);
        assert_eq!(context.arg0(), 0x11);
    }

    #[test]
    fn handler_syscall_preserves_outer_restart_state() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let outer = make_uctx(0x11, 0x3d, 0x1000);

        tracker.enter_syscall(&outer, false, Some(RestartClass::Sys));
        tracker.request_syscall_restart();
        tracker.finish_signal_delivery(SignalOSAction::Handler, true);
        assert!(tracker.in_signal_handler());
        assert_eq!(tracker.restart_states.len(), 1);

        let handler_syscall = make_uctx(0x20, 0x25, 0x4000);
        tracker.enter_syscall(&handler_syscall, false, Some(RestartClass::Sys));
        assert_eq!(tracker.restart_states.len(), 1);

        let mut restored = outer;
        tracker.complete_sigreturn(&mut restored);

        assert_eq!(restored.sysno(), 0x3d);
        assert_eq!(restored.arg0(), 0x11);
        assert_eq!(restored.arg1(), 0x22);
        assert_eq!(restored.ip(), 0x1000 - SYSCALL_INSN_LEN);
        assert!(tracker.take_resume_restored_context());
        assert!(tracker.restart_states.is_empty());
    }

    #[test]
    fn non_restart_handler_leaves_eintr_result_in_place() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let outer = make_uctx(0x11, 0x3d, 0x1000);

        tracker.enter_syscall(&outer, false, Some(RestartClass::Sys));
        tracker.request_syscall_restart();
        tracker.finish_signal_delivery(SignalOSAction::Handler, false);

        let mut restored = outer;
        restored.set_retval((-4isize) as usize);
        tracker.complete_sigreturn(&mut restored);

        assert_eq!(restored.ip(), 0x1000);
        assert_eq!(restored.retval(), (-4isize) as usize);
        assert!(!tracker.take_resume_restored_context());
        assert!(tracker.restart_states.is_empty());
    }

    #[test]
    fn no_handler_callback_after_ptrace_suppression_restarts_the_interruption() {
        for class in [RestartClass::Sys, RestartClass::NoIntr, RestartClass::NoHand] {
            let mut tracker = RestartTracker::try_new().unwrap();
            let entry = make_uctx(0x11, 0x3d, 0x1000);
            tracker.enter_syscall(&entry, false, Some(class));
            assert!(tracker.request_syscall_restart());
            let mut resumed = entry;
            resumed.set_retval((-4isize) as usize);
            // No signal delivery occurs: a ptracer suppressed its record.
            tracker.finish_signal_resume(&mut resumed);
            assert_eq!(resumed.sysno(), 0x3d);
            assert_eq!(resumed.ip(), 0x1000 - SYSCALL_INSN_LEN);
            assert!(tracker.restart_states.is_empty());
        }
    }

    #[test]
    fn a_debugger_return_value_overrides_an_unresolved_restart_decision() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let entry = make_uctx(0x11, 0x3d, 0x1000);
        tracker.enter_syscall(&entry, false, Some(RestartClass::Sys));
        assert!(tracker.request_syscall_restart());
        let mut resumed = entry;
        resumed.set_retval(42);
        tracker.finish_signal_resume(&mut resumed);
        assert_eq!(resumed.retval(), 42);
        assert_eq!(resumed.ip(), 0x1000);
        assert!(tracker.restart_states.is_empty());
    }

    #[test]
    fn non_handler_restart_restores_syscall_before_return_to_user() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let outer = make_uctx(0x11, 0x3d, 0x1000);

        tracker.enter_syscall(&outer, false, Some(RestartClass::Sys));
        tracker.request_syscall_restart();
        tracker.finish_signal_delivery(SignalOSAction::Continue, false);

        let mut resumed = outer;
        tracker.finish_signal_resume(&mut resumed);

        assert_eq!(resumed.sysno(), 0x3d);
        assert_eq!(resumed.arg0(), 0x11);
        assert_eq!(resumed.arg1(), 0x22);
        assert_eq!(resumed.ip(), 0x1000 - SYSCALL_INSN_LEN);
        assert!(tracker.restart_states.is_empty());
    }

    #[test]
    fn restart_block_sigreturn_restores_restart_syscall_and_arms_block() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let outer = make_uctx(0x11, Sysno::futex as usize, 0x1000);
        let block = RestartBlock::FutexWait(FutexWaitRestart {
            uaddr: 0x1234,
            expected: 7,
            bitset: u32::MAX,
            deadline: Duration::from_millis(200),
            clock: AlarmClock::Monotonic,
            private: false,
        });

        tracker.enter_syscall(&outer, false, Some(RestartClass::Sys));
        tracker.install_restart_block(block);
        tracker.request_syscall_restart();
        tracker.finish_signal_delivery(SignalOSAction::Handler, true);

        let mut restored = outer;
        tracker.complete_sigreturn(&mut restored);

        assert_eq!(restored.sysno(), Sysno::restart_syscall as usize);
        assert_eq!(restored.ip(), 0x1000 - SYSCALL_INSN_LEN);
        assert_eq!(tracker.armed_restart_block, Some(block));
        assert!(tracker.take_resume_restored_context());
    }

    #[test]
    fn poll_and_sleep_restart_blocks_survive_success_and_unrelated_syscalls() {
        for block in [
            RestartBlock::Poll(PollRestart {
                fds: 0x4000,
                nfds: 1,
                deadline: Some(Duration::from_millis(100)),
            }),
            RestartBlock::Nanosleep(NanosleepRestart {
                deadline: Duration::from_millis(100),
                clock: SleepClock::Wall(AlarmClock::Monotonic),
                rem: 0,
            }),
        ] {
            let mut tracker = RestartTracker::try_new().unwrap();
            tracker.install_restart_block(block);
            let restart = make_uctx(0, Sysno::restart_syscall as usize, 0x2000);
            assert_eq!(tracker.begin_restart_syscall(&restart), Some(block));
            assert!(tracker.finish_syscall(0));
            let ordinary = make_uctx(0, Sysno::getpid as usize, 0x3000);
            let entry = tracker.enter_syscall(&ordinary, false, None);
            assert!(tracker.finish_syscall(entry));
            assert_eq!(tracker.begin_restart_syscall(&restart), Some(block));
            assert_eq!(tracker.begin_restart_syscall(&restart), Some(block));
            tracker.clear_restart_block();
            assert_eq!(tracker.begin_restart_syscall(&restart), None);
        }
    }

    #[test]
    fn futex_restart_is_consumed_but_sigreturn_clears_any_block() {
        let block = RestartBlock::FutexWait(FutexWaitRestart {
            uaddr: 0x1234,
            expected: 7,
            bitset: u32::MAX,
            deadline: Duration::from_millis(100),
            clock: AlarmClock::Monotonic,
            private: true,
        });
        let mut tracker = RestartTracker::try_new().unwrap();
        tracker.install_restart_block(block);
        let restart = make_uctx(0, Sysno::restart_syscall as usize, 0x2000);
        assert_eq!(tracker.begin_restart_syscall(&restart), Some(block));
        assert_eq!(tracker.begin_restart_syscall(&restart), None);
        tracker.install_restart_block(RestartBlock::Poll(PollRestart {
            fds: 0,
            nfds: 0,
            deadline: None,
        }));
        let sigreturn = make_uctx(0, Sysno::rt_sigreturn as usize, 0x3000);
        tracker.enter_syscall(&sigreturn, true, None);
        assert_eq!(tracker.begin_restart_syscall(&restart), None);
    }

    #[test]
    fn begin_restart_syscall_rearms_restart_block_after_another_interrupt() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let block = RestartBlock::FutexWait(FutexWaitRestart {
            uaddr: 0x1234,
            expected: 7,
            bitset: u32::MAX,
            deadline: Duration::from_millis(200),
            clock: AlarmClock::Monotonic,
            private: false,
        });
        tracker.armed_restart_block = Some(block);

        let restart = make_uctx(0, Sysno::restart_syscall as usize, 0x2000);
        assert_eq!(tracker.begin_restart_syscall(&restart), Some(block));
        tracker.request_syscall_restart();
        tracker.finish_signal_delivery(SignalOSAction::Continue, false);

        let mut resumed = restart;
        tracker.finish_signal_resume(&mut resumed);

        assert_eq!(resumed.sysno(), Sysno::restart_syscall as usize);
        assert_eq!(resumed.ip(), 0x2000 - SYSCALL_INSN_LEN);
        assert_eq!(tracker.armed_restart_block, Some(block));
    }

    #[test]
    fn nested_restart_ledger_is_bounded_and_overflow_stays_eintr() {
        let mut tracker = RestartTracker::try_new().unwrap();
        let reserved_capacity = tracker.restart_states.capacity();

        for depth in 0..MAX_RESTART_DEPTH {
            let interrupted = make_uctx(depth, Sysno::read as usize, 0x2000 + depth * 8);
            tracker.enter_syscall(&interrupted, true, Some(RestartClass::Sys));
            assert!(tracker.request_syscall_restart());
            tracker.finish_signal_delivery(SignalOSAction::Handler, true);
        }

        assert_eq!(tracker.restart_states.len(), MAX_RESTART_DEPTH);
        assert_eq!(tracker.restart_states.capacity(), reserved_capacity);

        let overflow = make_uctx(0xfeed, Sysno::read as usize, 0x8000);
        tracker.enter_syscall(&overflow, true, Some(RestartClass::Sys));
        assert!(!tracker.request_syscall_restart());
        tracker.finish_signal_delivery(SignalOSAction::Handler, true);

        let mut returned = overflow;
        returned.set_retval((-4isize) as usize);
        tracker.complete_sigreturn(&mut returned);

        assert_eq!(returned.ip(), overflow.ip());
        assert_eq!(returned.retval(), (-4isize) as usize);
        assert_eq!(tracker.restart_states.len(), MAX_RESTART_DEPTH);
        assert_eq!(tracker.restart_states.capacity(), reserved_capacity);
    }
}
