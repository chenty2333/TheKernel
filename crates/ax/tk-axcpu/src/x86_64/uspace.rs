//! Structures and functions for user space.

use core::{
    mem::size_of,
    ops::{Deref, DerefMut},
};

use memory_addr::VirtAddr;
use x86_64::{
    registers::{
        control::Cr2,
        model_specific::{Efer, EferFlags, GsBase, KernelGsBase, LStar, SFMask, Star},
        rflags::RFlags,
        segmentation::{DS, ES, FS, GS, Segment},
    },
    structures::idt::ExceptionVector,
};

use super::{
    TrapFrame,
    asm::{read_thread_pointer, write_thread_pointer},
    gdt,
    trap::{IRQ_VECTOR_END, IRQ_VECTOR_START, LEGACY_SYSCALL_VECTOR, err_code_to_flags},
};
pub use crate::uspace_common::{ExceptionKind, ReturnReason};

/// Action selected by a final-return hook while interrupts are disabled.
///
/// The hook is deliberately policy-neutral. A scheduler, signal layer, or
/// restartable-sequence adapter may inspect its own state and choose whether
/// this user return may proceed, but `axcpu` does not interpret that policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserReturnHookAction {
    /// Continue directly into the assembly user-entry path.
    EnterUser,
    /// Abort this attempt and let the caller retry in kernel context.
    Retry,
    /// Abort this attempt because the caller needs to handle a fault in
    /// kernel context.
    Fault,
}

/// Result of one [`UserContext::run_with_return_hook`] attempt.
#[derive(Debug, Clone, Copy)]
pub enum UserReturnHookResult {
    /// User mode returned through the normal trap/interrupt classifier.
    Returned(ReturnReason),
    /// The hook rejected this attempt as transient.
    Retry,
    /// The hook rejected this attempt because kernel-side fault handling is
    /// required before another user return.
    Fault,
}

/// Concise aliases for callers that use the shorter return-hook vocabulary.
pub type ReturnHookAction = UserReturnHookAction;
/// Concise alias for [`UserReturnHookResult`].
pub type ReturnHookResult = UserReturnHookResult;

pub use super::debug_registers::HardwareDebugRegisters;

/// Context to enter user space.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct UserContext {
    tf: TrapFrame,
    kernel_rsp: u64,
    /// FS Segment Base
    pub fs_base: u64,
    /// GS Segment Base
    pub gs_base: u64,
    /// Saved legacy DS selector.
    pub ds: u16,
    /// Saved legacy ES selector.
    pub es: u16,
    /// Saved FS selector (independent of its explicit base).
    pub fs_selector: u16,
    /// Saved GS selector (independent of its explicit base).
    pub gs_selector: u16,
    /// Validated task-owned user comparator overlay.
    pub debug_registers: HardwareDebugRegisters,
}

/// Linux x86_64 `struct pt_regs` ABI layout used by tracing programs.
/// This is an invocation-local value snapshot, not a pointer into the live
/// trap frame; consumers may inspect it only while their producer callback is
/// executing.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct LinuxPtRegs {
    /// Saved R15.
    pub r15: u64,
    /// Saved R14.
    pub r14: u64,
    /// Saved R13.
    pub r13: u64,
    /// Saved R12.
    pub r12: u64,
    /// Saved frame pointer (RBP).
    pub bp: u64,
    /// Saved base register (RBX).
    pub bx: u64,
    /// Saved R11.
    pub r11: u64,
    /// Saved R10.
    pub r10: u64,
    /// Saved R9.
    pub r9: u64,
    /// Saved R8.
    pub r8: u64,
    /// Saved accumulator (RAX).
    pub ax: u64,
    /// Saved counter register (RCX).
    pub cx: u64,
    /// Saved data register (RDX).
    pub dx: u64,
    /// Saved source index (RSI).
    pub si: u64,
    /// Saved destination index (RDI).
    pub di: u64,
    /// Original syscall number before any return-value overwrite.
    pub orig_ax: u64,
    /// Saved instruction pointer (RIP).
    pub ip: u64,
    /// Saved code-segment selector.
    pub cs: u64,
    /// Saved RFLAGS value.
    pub flags: u64,
    /// Saved stack pointer (RSP).
    pub sp: u64,
    /// Saved stack-segment selector.
    pub ss: u64,
}

impl LinuxPtRegs {
    /// Encoded size of the Linux x86_64 `struct pt_regs` snapshot.
    pub const BYTE_LEN: usize = 21 * size_of::<u64>();

    /// Encodes the ABI layout without exposing a raw host slice.
    pub fn write_native_bytes(&self, out: &mut [u8; Self::BYTE_LEN]) {
        let fields = [
            self.r15,
            self.r14,
            self.r13,
            self.r12,
            self.bp,
            self.bx,
            self.r11,
            self.r10,
            self.r9,
            self.r8,
            self.ax,
            self.cx,
            self.dx,
            self.si,
            self.di,
            self.orig_ax,
            self.ip,
            self.cs,
            self.flags,
            self.sp,
            self.ss,
        ];
        for (index, field) in fields.into_iter().enumerate() {
            out[index * 8..index * 8 + 8].copy_from_slice(&field.to_ne_bytes());
        }
    }
}

impl UserContext {
    /// Captures the exact x86_64 Linux pt_regs field ordering from this saved
    /// user-return frame. `orig_ax` is supplied by the syscall dispatcher,
    /// because the generic trap frame intentionally stores only current rax.
    pub const fn linux_pt_regs(&self, orig_ax: u64) -> LinuxPtRegs {
        let tf = &self.tf;
        LinuxPtRegs {
            r15: tf.r15,
            r14: tf.r14,
            r13: tf.r13,
            r12: tf.r12,
            bp: tf.rbp,
            bx: tf.rbx,
            r11: tf.r11,
            r10: tf.r10,
            r9: tf.r9,
            r8: tf.r8,
            ax: tf.rax,
            cx: tf.rcx,
            dx: tf.rdx,
            si: tf.rsi,
            di: tf.rdi,
            orig_ax,
            ip: tf.rip,
            cs: tf.cs,
            flags: tf.rflags,
            sp: tf.rsp,
            ss: tf.ss,
        }
    }
    /// Creates a new context with the given entry point, user stack pointer,
    /// and the argument.
    pub fn new(entry: usize, ustack_top: VirtAddr, arg0: usize) -> Self {
        use x86_64::registers::rflags::RFlags;
        Self {
            tf: TrapFrame {
                rdi: arg0 as _,
                rip: entry as _,
                cs: gdt::UCODE64.0 as _,
                rflags: RFlags::INTERRUPT_FLAG.bits(), // IOPL = 0, IF = 1
                rsp: ustack_top.as_usize() as _,
                ss: gdt::UDATA.0 as _,
                ..Default::default()
            },
            kernel_rsp: 0,
            fs_base: 0,
            gs_base: 0,
            ds: 0,
            es: 0,
            fs_selector: 0,
            gs_selector: 0,
            debug_registers: HardwareDebugRegisters::default(),
        }
    }

    /// Gets the TLS area.
    pub const fn tls(&self) -> usize {
        self.fs_base as _
    }

    /// Sets the TLS area.
    pub const fn set_tls(&mut self, tls_area: usize) {
        self.fs_base = tls_area as _;
    }

    /// Enters user space.
    ///
    /// It restores the user registers and jumps to the user entry point
    /// (saved in `rip`).
    ///
    /// This function returns when an exception or syscall occurs.
    pub fn run(&mut self) -> ReturnReason {
        match self.run_with_return_hook(|_| UserReturnHookAction::EnterUser, || {}) {
            UserReturnHookResult::Returned(reason) => reason,
            UserReturnHookResult::Retry | UserReturnHookResult::Fault => {
                unreachable!("the unconditional user-entry hook cannot reject a return")
            }
        }
    }

    /// Runs one user-return attempt with a final-return hook.
    ///
    /// Interrupts are disabled before `hook` is called. If it returns
    /// [`UserReturnHookAction::EnterUser`], this method enters user mode
    /// immediately without reopening interrupts in between; the assembly
    /// path and the subsequent trap classifier preserve the existing entry
    /// semantics. [`UserReturnHookAction::Retry`] and
    /// [`UserReturnHookAction::Fault`] restore interrupts before returning to
    /// the caller, so policy code can perform blocking/faulting work in task
    /// context. The hook runs exactly once; a retry loop belongs to its
    /// scheduler or ABI owner. `before_user_irq_exit` runs only for an IRQ
    /// taken from user mode, after its device handler/EOI and before the
    /// outermost IRQ-exit scheduling callback. It must not block, enable
    /// interrupts, or enter the scheduler.
    pub fn run_with_return_hook(
        &mut self,
        hook: impl FnOnce(&mut Self) -> UserReturnHookAction,
        before_user_irq_exit: impl FnOnce(),
    ) -> UserReturnHookResult {
        extern "C" {
            fn enter_user(uctx: &mut UserContext);
        }

        assert_eq!(self.cs, gdt::UCODE64.0 as _);
        assert_eq!(self.ss, gdt::UDATA.0 as _);

        crate::asm::disable_irqs();

        match hook(self) {
            UserReturnHookAction::Retry => {
                crate::asm::enable_irqs();
                return UserReturnHookResult::Retry;
            }
            UserReturnHookAction::Fault => {
                crate::asm::enable_irqs();
                return UserReturnHookResult::Fault;
            }
            UserReturnHookAction::EnterUser => {}
        }

        let kernel_segments = (DS::get_reg(), ES::get_reg(), FS::get_reg());
        let kernel_gs_selector = GS::get_reg();
        // A shared LDT may have been replaced while this context was parked.
        // Admit only present user data/readable-code descriptors before the
        // assembly performs a privileged segment load.
        self.ds = gdt::sanitize_user_data_selector(self.ds);
        self.es = gdt::sanitize_user_data_selector(self.es);
        self.fs_selector = gdt::sanitize_user_data_selector(self.fs_selector);
        self.gs_selector = gdt::sanitize_user_data_selector(self.gs_selector);
        let kernel_fs_base = read_thread_pointer();
        // enter_user owns both user-base writes, after its FS/GS selector
        // loads. Preloading them here is redundant: MOV FS may replace its
        // base, and the GS path swaps first, loads the selector, then writes
        // the final user base without any intervening GS-relative access.
        // Keep kernel FS/GS intact while the Rust-side debug overlay runs.

        let kernel_debug = self.debug_registers.enabled().then(HardwareDebugRegisters::read);
        if kernel_debug.is_some() { self.debug_registers.install(); }
        unsafe { enter_user(self) };
        let debug_status = if self.vector == 1 { super::asm::read_perf_debug_status() } else { 0 };
        if let Some(image) = kernel_debug { image.install(); }

        self.ds = DS::get_reg().0;
        self.es = ES::get_reg().0;
        self.fs_selector = FS::get_reg().0;
        self.gs_selector = GS::get_reg().0;
        self.gs_base = KernelGsBase::read().as_u64();
        self.fs_base = read_thread_pointer() as _;
        // Assembly has already swapped the kernel GS base back in. SWAPGS
        // doesn't change the selector; two null selectors need no reload.
        // For a non-null selector, preserve the live base across the reload:
        // MOV to GS can replace it. IRQs remain off until GS is whole again.
        if kernel_gs_selector.0 != 0 || self.gs_selector != 0 {
            let kernel_gs_base = GsBase::read();
            // SAFETY: This is the saved kernel selector; restore its base
            // before performing any per-CPU GS-relative access.
            unsafe { GS::set_reg(kernel_gs_selector) };
            GsBase::write(kernel_gs_base);
        }
        unsafe {
            FS::set_reg(kernel_segments.2);
            write_thread_pointer(kernel_fs_base);
            DS::set_reg(kernel_segments.0);
            ES::set_reg(kernel_segments.1);
        };

        let vector = self.vector as u8;

        const PAGE_FAULT_VECTOR: u8 = ExceptionVector::Page as u8;

        let ret = match vector {
            LEGACY_SYSCALL_VECTOR => ReturnReason::Syscall,
            IRQ_VECTOR_START..=IRQ_VECTOR_END => {
                // The same frame-aware IRQ dispatch owns CPL attribution,
                // post-handler observations, and the outermost preemption
                // boundary for both kernel and user interrupts.
                handle_trap!(IRQ, vector as _, &self.tf, before_user_irq_exit);
                ReturnReason::Interrupt
            }
            _ => {
                // Syscalls and IRQs do not consume CR2 or page-fault flags.
                let cr2 = Cr2::read().unwrap().as_u64() as usize;
                let page_fault = if vector == PAGE_FAULT_VECTOR {
                    err_code_to_flags(self.error_code).ok()
                } else {
                    None
                };
                if let Some(flags) = page_fault {
                    ReturnReason::PageFault(va!(cr2), flags)
                } else {
                    let error_code = if vector == 1 {
                        // DR6 is CPU-local; acknowledge it before enabling
                        // IRQs or permitting migration. #DB has no error code.
                        super::asm::acknowledge_perf_debug_status(
                            debug_status & ((1 << 14) | 0x0f),
                        );
                        debug_status
                    } else {
                        self.error_code
                    };
                    ReturnReason::Exception(ExceptionInfo {
                        vector,
                        error_code,
                        cr2,
                        address: self.ip(),
                    })
                }
            }
        };

        crate::asm::enable_irqs();
        UserReturnHookResult::Returned(ret)
    }
}

impl Deref for UserContext {
    type Target = TrapFrame;

    fn deref(&self) -> &Self::Target {
        &self.tf
    }
}

impl DerefMut for UserContext {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.tf
    }
}

/// Information about an exception that occurred in user space.
#[derive(Debug, Clone, Copy)]
pub struct ExceptionInfo {
    /// The exception vector.
    pub vector: u8,
    /// CPU error code, or the captured DR6 reason for #DB (vector 1).
    pub error_code: u64,
    /// The faulting virtual address (if applicable).
    pub cr2: usize,
    /// The instruction address at which the exception was raised.  Unlike
    /// page faults, #CP has no CR2 address; its Linux SIGSEGV ABI uses this.
    pub address: usize,
}

impl ExceptionInfo {
    /// Returns a generalized kind of this exception.
    pub fn kind(&self) -> ExceptionKind {
        match ExceptionVector::try_from(self.vector) {
            Ok(ExceptionVector::Breakpoint) => ExceptionKind::Breakpoint,
            Ok(ExceptionVector::InvalidOpcode) => ExceptionKind::IllegalInstruction,
            _ => ExceptionKind::Other,
        }
    }
}

/// Initializes syscall support and setups the syscall handler.
pub(super) fn init_syscall() {
    extern "C" {
        fn syscall_entry();
    }

    LStar::write(x86_64::VirtAddr::new_truncate(
        syscall_entry as *const () as usize as _,
    ));
    Star::write(gdt::UCODE64, gdt::UDATA, gdt::KCODE64, gdt::KDATA).unwrap();
    SFMask::write(
        RFlags::TRAP_FLAG
            | RFlags::INTERRUPT_FLAG
            | RFlags::DIRECTION_FLAG
            | RFlags::IOPL_LOW
            | RFlags::IOPL_HIGH
            | RFlags::NESTED_TASK
            | RFlags::ALIGNMENT_CHECK,
    ); // TF | IF | DF | IOPL | AC | NT (0x47700)
    unsafe {
        Efer::update(|efer| *efer |= EferFlags::SYSTEM_CALL_EXTENSIONS);
    }
}

#[cfg(test)]
mod selector_layout_tests {
    use super::*;
    #[test]
    fn assembly_user_extra_state_offsets_match_the_context() {
        let size = core::mem::size_of::<TrapFrame>();
        assert_eq!(core::mem::offset_of!(UserContext, kernel_rsp), size);
        assert_eq!(core::mem::offset_of!(UserContext, fs_base), size + 8);
        assert_eq!(core::mem::offset_of!(UserContext, gs_base), size + 16);
        assert_eq!(core::mem::offset_of!(UserContext, ds), size + 24);
        assert_eq!(core::mem::offset_of!(UserContext, es), size + 26);
        assert_eq!(core::mem::offset_of!(UserContext, fs_selector), size + 28);
        assert_eq!(core::mem::offset_of!(UserContext, gs_selector), size + 30);
    }
}
