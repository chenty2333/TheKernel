//! System power policy shared by the physical keyboard and reboot ABI.
//!
//! Reset initiated by keyboard input flushes the global filesystem root,
//! independent of the namespace of any ioctl caller. Only the reboot syscall
//! can change this policy, after it has admitted the caller and command.

use core::sync::atomic::{AtomicBool, Ordering};

pub(crate) mod kexec;

static CAD_REBOOT: AtomicBool = AtomicBool::new(true);

/// Called by the physical keyboard worker, never under an input/VT lock.
#[cfg(feature = "input")]
pub(crate) fn ctrl_alt_delete() {
    if CAD_REBOOT.load(Ordering::Acquire) {
        let mount = axfs::FS_CONTEXT.lock().root_dir().mountpoint().clone();
        let _ = mount.flush_all_filesystems();
        axhal::power::system_reset();
    } else {
        // The initial PID namespace owns CAD even if a keyboard ioctl caller
        // happens to reside in a nested namespace.
        let _ = crate::task::send_signal_to_process(
            1,
            Some(tk_linux_signal::SignalInfo::new_kernel(
                tk_linux_signal::Signo::SIGINT,
            )),
        );
    }
}

/// Select immediate reset rather than sending SIGINT to the initial init.
pub(crate) fn set_cad_reboot(reboot: bool) {
    CAD_REBOOT.store(reboot, Ordering::Release);
}
