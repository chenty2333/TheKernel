//! Linux kexec syscall argument and descriptor admission.

use alloc::vec::Vec;
use core::mem::{MaybeUninit, size_of};

use axerrno::{AxError, AxResult};
use tk_linux_usercopy::{UserMemory, UserMemoryContext, VmPtr};

use crate::{
    file::{File, FileLike, get_typed_file},
    power::kexec::{
        KEXEC_ON_CRASH, KEXEC_SEGMENT_MAX, KexecSegment, LoadTransaction, boot_capable,
        probe_kernel_image, valid_flags,
    },
    task::security::{KernelLoadKind, authorize_kernel_load_data},
};

const KEXEC_FILE_UNLOAD: u64 = 1;
const KEXEC_FILE_ON_CRASH: u64 = 2;
const KEXEC_FILE_NO_INITRAMFS: u64 = 4;
const KEXEC_FILE_DEBUG: u64 = 8;
const KEXEC_FILE_NO_CMA: u64 = 16;
const KEXEC_FILE_FORCE_DTB: u64 = 32;
const KEXEC_FILE_MAX_IMAGE: usize = 512 * 1024 * 1024;

pub fn sys_kexec_load<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    entry: usize,
    n: usize,
    source: *const KexecSegment,
    flags: u64,
) -> AxResult<isize> {
    let actor = boot_capable()?;
    // `SYSCALL_DEFINE4(kexec_load)` runs the `security_kernel_load_data()`
    // LSM hook before `kexec_load_check()` inspects the flags; the kind only
    // depends on the KEXEC_ON_CRASH bit, which needs no validation.
    authorize_kernel_load_data(
        &actor,
        if flags & KEXEC_ON_CRASH != 0 {
            KernelLoadKind::KexecCrashImage
        } else {
            KernelLoadKind::KexecImage
        },
        false,
    )?;
    let crash = valid_flags(flags)?;
    // `kexec_load_check()` caps the segment count after the flag and LSM
    // admission:
    //
    // 	/* Put an artificial cap on the number
    // 	 * of segments passed to kexec_load.
    // 	 */
    // 	if (nr_segments > KEXEC_SEGMENT_MAX)
    // 		return -EINVAL;
    if n > KEXEC_SEGMENT_MAX {
        return Err(AxError::InvalidInput);
    }
    let mut raw = Vec::new();
    raw.try_reserve_exact(n).map_err(|_| AxError::NoMemory)?;
    // This loop is `SYSCALL_DEFINE4(kexec_load)`'s `memdup_array_user()`, which
    // runs before `do_kexec_load()` takes the kexec lock.  A NULL `segments`
    // pointer is not a separate -EINVAL case: the copy faults, so Linux reports
    // -EFAULT for `nr_segments > 0` and never looks at the pointer for zero
    // segments (`memdup_array_user(NULL, 0, ...)` returns ZERO_SIZE_PTR).
    for index in 0..n {
        let address = (source as usize)
            .checked_add(
                index
                    .checked_mul(size_of::<KexecSegment>())
                    .ok_or(AxError::BadAddress)?,
            )
            .ok_or(AxError::BadAddress)?;
        raw.push(
            VmPtr::vm_read(address as *const KexecSegment, memory)
                .map_err(|_| AxError::BadAddress)?,
        );
    }
    // The global load lock is tried only after copying the descriptor array.
    let transaction = LoadTransaction::try_begin()?;
    if n == 0 {
        return transaction.unload(crash).map(|()| 0);
    }
    transaction.load_raw(memory, entry, raw, crash).map(|()| 0)
}

fn read_fd_all(fd: i32) -> AxResult<Vec<u8>> {
    let file = get_typed_file::<File>(fd)?;
    let status = file.io_status_snapshot();
    file.check_io_status(status)?;
    let length = usize::try_from(file.stat()?.size).map_err(|_| AxError::NoMemory)?;
    if length == 0 || length > KEXEC_FILE_MAX_IMAGE {
        return Err(AxError::InvalidInput);
    }
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_| AxError::NoMemory)?;
    // Capacity admission above makes this initialization allocation-free.
    bytes.resize(length, 0);
    file.with_read_credentials(|| {
        let mut output = axio::Cursor::new(bytes.as_mut_slice());
        let mut offset = 0u64;
        while output.position() < length as u64 {
            let read = file.read_at_with_status(status, &mut output, offset)?;
            if read == 0 {
                return Err(AxError::InvalidInput);
            }
            offset = offset
                .checked_add(read as u64)
                .ok_or(AxError::InvalidInput)?;
        }
        Ok(())
    })?;
    Ok(bytes)
}

pub fn sys_kexec_file_load<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    kernel: i32,
    initrd: i32,
    cmdline_len: usize,
    cmdline: *const i8,
    flags: u64,
) -> AxResult<isize> {
    let actor = boot_capable()?;
    if flags
        & !(KEXEC_FILE_UNLOAD
            | KEXEC_FILE_ON_CRASH
            | KEXEC_FILE_NO_INITRAMFS
            | KEXEC_FILE_DEBUG
            | KEXEC_FILE_NO_CMA
            | KEXEC_FILE_FORCE_DTB)
        != 0
    {
        return Err(AxError::InvalidInput);
    }
    // Linux checks the flag vocabulary before trying the global load lock.
    let transaction = LoadTransaction::try_begin()?;
    // The x86_64 product has no flattened-device-tree boot contract.  Treat
    // FORCE_DTB as a recognized, unavailable architecture feature rather
    // than conflating it with an unknown flag.
    if flags & KEXEC_FILE_FORCE_DTB != 0 {
        return Err(AxError::OperationNotSupported);
    }
    let crash = flags & KEXEC_FILE_ON_CRASH != 0;
    authorize_kernel_load_data(
        &actor,
        if crash {
            KernelLoadKind::KexecCrashImage
        } else {
            KernelLoadKind::KexecImage
        },
        true,
    )?;
    if flags & KEXEC_FILE_UNLOAD != 0 {
        return transaction.unload(crash).map(|()| 0);
    }
    // Probe the kernel without reserving destination pages before initrd fd
    // access or command-line import. Linux kimage_file_prepare_segments()
    // does not inspect a NULL command-line pointer until memdup_user(), after
    // reading/probing the kernel and reading any initrd. Keep EBADF or image
    // errors ahead of that eventual EFAULT.
    let kernel_image = read_fd_all(kernel)?;
    probe_kernel_image(&kernel_image)?;
    let initrd_image = if flags & KEXEC_FILE_NO_INITRAMFS == 0 {
        Some(read_fd_all(initrd)?)
    } else {
        None
    };
    // Linux's cmdline_len includes the terminating NUL.  Preserve that exact
    // buffer rather than manufacturing a second terminator.
    let command_len = cmdline_len;
    let mut command_uninit = Vec::new();
    command_uninit
        .try_reserve_exact(command_len)
        .map_err(|_| AxError::NoMemory)?;
    command_uninit.resize_with(command_len, MaybeUninit::uninit);
    if cmdline_len != 0 {
        memory
            .read_bytes(cmdline as usize, &mut command_uninit[..cmdline_len])
            .map_err(|_| AxError::BadAddress)?;
    }
    // SAFETY: `command_len == cmdline_len`, so the buffer is either empty or was completely
    // initialized by `read_bytes`; `MaybeUninit<u8>` and `u8` have the same layout.
    let command = unsafe { core::mem::transmute::<Vec<MaybeUninit<u8>>, Vec<u8>>(command_uninit) };
    if !command.is_empty() && command.last() != Some(&0) {
        return Err(AxError::InvalidInput);
    }
    transaction
        .load_image(&kernel_image, initrd_image.as_deref(), &command, crash)
        .map(|()| 0)
}
