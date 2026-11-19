#[cfg(feature = "bpf")]
mod bpf;
mod dispatch;
pub(crate) mod fs;
mod io_mpx;
pub(crate) mod ipc;
pub(crate) mod landlock;
mod mm;
mod net;
mod resources;
mod seccomp;
pub(crate) mod signal;
mod sync;
mod sys;
pub(crate) mod task;
mod time;

use core::{fmt, time::Duration};

use axerrno::{AxError, LinuxError};
use axhal::uspace::UserContext;
use axnet::options::{Configurable, GetSocketOption};
use axtask::current;
use syscalls::Sysno;
use tk_linux_futex::{FutexRestart, restart_class as futex_restart_class};
pub(crate) use tk_linux_usercopy::RawSigevent;

pub(crate) use self::sync::init_membarrier_ipi;
pub use self::{
    fs::*, io_mpx::*, ipc::*, landlock::*, mm::*, net::*, resources::*, seccomp::*, signal::*,
    sync::*, sys::*, task::*, time::*,
};
use crate::{
    file::{FileLike, Socket},
    task::{AsThread, RestartClass, Thread, has_pending_syscall_signal},
};

#[derive(Clone, Copy)]
enum SocketIoDirection {
    Read,
    Write,
}

fn socket_timeout_configured(fd: i32, direction: SocketIoDirection) -> bool {
    let Ok(socket) = Socket::from_fd(fd) else {
        return false;
    };

    let mut timeout = Duration::ZERO;
    let result = match direction {
        SocketIoDirection::Read => socket
            .inner
            .get_option(GetSocketOption::ReceiveTimeout(&mut timeout)),
        SocketIoDirection::Write => socket
            .inner
            .get_option(GetSocketOption::SendTimeout(&mut timeout)),
    };
    result.is_ok() && timeout != Duration::ZERO
}

fn restart_class_for_fd_io(fd: i32, direction: SocketIoDirection) -> Option<RestartClass> {
    (!socket_timeout_configured(fd, direction)).then_some(RestartClass::Sys)
}

fn restart_class_for_futex(uctx: &UserContext) -> Option<RestartClass> {
    // `do_futex()` masks `op` with the complement of the four modifier bits
    // (`include/uapi/linux/futex.h`), so an unknown opcode with a stray high
    // bit stays unknown and must not be truncated into a restartable command.
    match futex_restart_class(uctx.arg1() as u32)? {
        FutexRestart::Sys => Some(RestartClass::Sys),
        // `futex_lock_pi()` reports `-ERESTARTNOINTR` for an interrupted
        // acquisition, which x86_64's `handle_signal()` replays even when the
        // handler was not installed with `SA_RESTART`.
        FutexRestart::NoIntr => Some(RestartClass::NoIntr),
    }
}

fn restart_class_for_syscall(sysno: Sysno, uctx: &UserContext) -> Option<RestartClass> {
    match sysno {
        Sysno::ioctl
        | Sysno::openat
        | Sysno::openat2
        | Sysno::wait4
        | Sysno::waitid
        | Sysno::flock => Some(RestartClass::Sys),
        #[cfg(target_arch = "x86_64")]
        Sysno::open | Sysno::creat => Some(RestartClass::Sys),
        Sysno::read | Sysno::readv => {
            restart_class_for_fd_io(uctx.arg0() as i32, SocketIoDirection::Read)
        }
        Sysno::readahead => Some(RestartClass::Sys),
        Sysno::write | Sysno::writev => {
            restart_class_for_fd_io(uctx.arg0() as i32, SocketIoDirection::Write)
        }
        Sysno::accept | Sysno::accept4 | Sysno::recvfrom | Sysno::recvmsg | Sysno::recvmmsg => {
            restart_class_for_fd_io(uctx.arg0() as i32, SocketIoDirection::Read)
        }
        Sysno::connect | Sysno::sendto | Sysno::sendmsg | Sysno::sendmmsg => {
            restart_class_for_fd_io(uctx.arg0() as i32, SocketIoDirection::Write)
        }
        Sysno::futex => restart_class_for_futex(uctx),
        Sysno::futex_waitv => Some(RestartClass::Sys),
        #[cfg(target_arch = "x86_64")]
        Sysno::futex_wait => Some(RestartClass::Sys),
        // `nanosleep`/relative `clock_nanosleep` report
        // `-ERESTART_RESTARTBLOCK` (Linux `do_nanosleep()`), and
        // `clock_nanosleep(TIMER_ABSTIME)` reports `-ERESTARTNOHAND`. Both are
        // restartable only without a handler: `handle_signal()` on x86_64 maps
        // `-ERESTARTNOHAND` and `-ERESTART_RESTARTBLOCK` to `-EINTR` even when
        // the handler set `SA_RESTART`.
        Sysno::nanosleep | Sysno::clock_nanosleep => Some(RestartClass::NoHand),
        // `poll` reports `-ERESTARTNOHAND` from `do_sys_poll()` and `sys_poll()`
        // then publishes `restart_block->poll` for `do_restart_poll()`.
        Sysno::poll => Some(RestartClass::NoHand),
        // `ppoll`, `select`, and `pselect6` report `-ERESTARTNOHAND` with no
        // restart block; their remaining-time write-back is what makes the
        // no-handler replay resume with the shortened timeout.
        Sysno::ppoll | Sysno::select | Sysno::pselect6 => Some(RestartClass::NoHand),
        _ => None,
    }
}

fn maybe_request_syscall_restart(thr: &Thread, result: &Result<isize, AxError>) {
    if !matches!(result, Err(AxError::Interrupted)) || !has_pending_syscall_signal(thr) {
        return;
    }
    // A full bounded restart ledger intentionally leaves this interruption as
    // EINTR; signal delivery itself must still proceed.
    let _ = thr.request_syscall_restart();
}

#[derive(Clone, Copy)]
enum NativeSyscall {
    Standard(Sysno),
    Extended(dispatch::LaterSyscall),
}

impl fmt::Debug for NativeSyscall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Standard(sysno) => fmt::Debug::fmt(sysno, f),
            Self::Extended(_) => fmt::Display::fmt(self, f),
        }
    }
}

impl fmt::Display for NativeSyscall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Standard(sysno) => fmt::Display::fmt(sysno, f),
            Self::Extended(dispatch::LaterSyscall::Listns) => f.write_str("listns"),
            Self::Extended(dispatch::LaterSyscall::RseqSliceYield) => f.write_str("rseq_slice_yield"),
        }
    }
}

pub fn handle_syscall(uctx: &mut UserContext) {
    // Seccomp observes the raw syscall number before decoding, so filters can
    // reject even numbers the kernel does not recognize.
    if !seccomp::enforce_syscall_seccomp(uctx) {
        return;
    }

    let syscall = dispatch::decode_later_syscall(uctx.sysno())
        .map(NativeSyscall::Extended)
        .or_else(|| Sysno::new(uctx.sysno()).map(NativeSyscall::Standard));
    let Some(syscall) = syscall else {
        warn!("Invalid syscall number: {}", uctx.sysno());
        uctx.set_retval(-LinuxError::ENOSYS.code() as _);
        return;
    };

    trace!("Syscall {syscall:?}");

    let curr = current();
    let thr = curr.as_thread();
    let signal_handler_depth = thr.signal_handler_depth();
    let restart_class = match syscall {
        NativeSyscall::Standard(sysno) => restart_class_for_syscall(sysno, uctx),
        NativeSyscall::Extended(_) => None,
    };
    let preserve_restart_state =
        matches!(syscall, NativeSyscall::Standard(Sysno::rt_sigreturn)) || thr.in_signal_handler();
    thr.enter_syscall(uctx, preserve_restart_state, restart_class);

    let aspace = || thr.proc_data.aspace();
    let result = match syscall {
        NativeSyscall::Standard(sysno) => dispatch::dispatch_syscall(sysno, uctx, aspace),
        NativeSyscall::Extended(sysno) => dispatch::dispatch_later_syscall(sysno, uctx, aspace),
    };
    // Syscalls such as close, munmap, execve, and umount may release the final
    // filesystem identity. All syscall-local handles have been dropped by this
    // point, and policy work is safe in the current task context.
    axtask::run_deferred_work();
    maybe_request_syscall_restart(thr, &result);
    debug!("Syscall {syscall} return {result:?}");

    if thr.take_resume_restored_context() {
        thr.clear_saved_syscall();
        return;
    }

    if thr.signal_handler_depth() == signal_handler_depth {
        uctx.set_retval(result.unwrap_or_else(|err| -LinuxError::from(err).code() as _) as _);
    }
    thr.clear_saved_syscall();
}

#[cfg(test)]
mod syscall_name_tests {
    use alloc::format;

    use super::*;

    #[test]
    fn diagnostic_names_do_not_include_dispatch_variants() {
        let sysno = Sysno::getpid;
        let standard = NativeSyscall::Standard(sysno);
        assert_eq!(format!("{standard:?}"), format!("{sysno:?}"));
        assert_eq!(format!("{standard}"), format!("{sysno}"));
        let listns = NativeSyscall::Extended(dispatch::LaterSyscall::Listns);
        assert_eq!(format!("{listns:?}"), "listns");
        assert_eq!(format!("{listns}"), "listns");
    }
}
