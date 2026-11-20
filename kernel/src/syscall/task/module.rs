//! Linux module syscall authority and native argument admission.

use core::ffi::c_char;

use axerrno::{AxError, AxResult, LinuxError};
use axtask::current;
use linux_raw_sys::general::{CAP_SYS_MODULE, O_ACCMODE, O_WRONLY};
use tk_linux_usercopy::{
    UserCopyError, UserMemory, UserMemoryContext, vm_load, vm_load_until_nul_bounded,
};

use crate::{
    file::{File, get_typed_file},
    mm::map_usercopy_error,
    modules::{
        self, ELF_EHDR_SIZE, MAX, MODULE_INIT_COMPRESSED_FILE, MODULE_INIT_IGNORE_MODVERSIONS,
        MODULE_INIT_IGNORE_VERMAGIC, NAMEMAX,
    },
    task::AsThread,
};

fn cap() -> bool {
    current()
        .as_thread()
        .has_effective_capability(CAP_SYS_MODULE)
}

pub fn sys_init_module<Mm: UserMemory + ?Sized>(
    m: &mut UserMemoryContext<'_, Mm>,
    p: *const u8,
    n: usize,
    a: *const c_char,
) -> AxResult<isize> {
    if !cap() {
        return Err(AxError::OperationNotPermitted);
    }
    // kernel/module/main.c `copy_module_from_user()`:
    //
    // 	info->len = len;
    // 	if (info->len < sizeof(*(info->hdr)))
    // 		return -ENOEXEC;
    //
    // `sizeof(Elf_Ehdr)` is 64 on x86_64, so any image shorter than a full ELF
    // header -- including a zero length -- is -ENOEXEC, not -EINVAL.
    if n < ELF_EHDR_SIZE {
        return Err(LinuxError::ENOEXEC.into());
    }
    // Linux imposes no upper bound here: an over-large image simply fails to
    // allocate in `__vmalloc()`, which is -ENOMEM.  Report the same errno
    // instead of inventing -EINVAL for the allocation TheKernel refuses.
    if n > MAX {
        return Err(AxError::NoMemory);
    }
    // kernel/module/main.c `load_module()` copies `uargs` only at
    // `mod->args = strndup_user(uargs, ~0UL >> 1);`, i.e. after the image has
    // been read *and* validated.  The NULL/invalid-pointer -EFAULT is therefore
    // not the second thing init_module checks; the image read comes first
    // (`copy_module_from_user()`), and a malformed image reports its own errno
    // before the parameter string is touched.
    let image = vm_load(m, p, n).map_err(map_usercopy_error)?;
    modules::load_bytes(&image, m, a)
}

pub fn sys_finit_module<Mm: UserMemory + ?Sized>(
    m: &mut UserMemoryContext<'_, Mm>,
    fd: i32,
    a: *const c_char,
    fl: u32,
) -> AxResult<isize> {
    if !cap() {
        return Err(AxError::OperationNotPermitted);
    }
    // kernel/module/main.c `SYSCALL_DEFINE3(finit_module, ...)`, in order:
    //
    // 	int err = may_init_module();
    // 	if (err)
    // 		return err;
    // 	if (flags & ~(MODULE_INIT_IGNORE_MODVERSIONS
    // 		      |MODULE_INIT_IGNORE_VERMAGIC
    // 		      |MODULE_INIT_COMPRESSED_FILE))
    // 		return -EINVAL;
    // 	CLASS(fd, f)(fd);
    // 	if (fd_empty(f))
    // 		return -EBADF;
    // 	return idempotent_init_module(fd_file(f), uargs, flags);
    //
    // so the descriptor is admitted *before* the parameter string is read, not
    // after (the previous order reported the parameter's -EFAULT where Linux
    // reports the descriptor's -EBADF).
    if fl
        & !(MODULE_INIT_IGNORE_MODVERSIONS
            | MODULE_INIT_IGNORE_VERMAGIC
            | MODULE_INIT_COMPRESSED_FILE)
        != 0
    {
        return Err(AxError::InvalidInput);
    }
    let f = get_typed_file::<File>(fd)?;
    f.check_io_access()?;
    if f.status_flags() & O_ACCMODE == O_WRONLY {
        return Err(AxError::BadFileDescriptor);
    }
    modules::load_file(f, fl, m, a)
}

pub fn sys_delete_module<Mm: UserMemory + ?Sized>(
    m: &mut UserMemoryContext<'_, Mm>,
    p: *const c_char,
    fl: u32,
) -> AxResult<isize> {
    if !cap() {
        return Err(AxError::OperationNotPermitted);
    }
    // kernel/module/main.c `SYSCALL_DEFINE2(delete_module, ...)` has no flag
    // table at all: `flags` is passed straight to `try_force_unload()` /
    // `try_stop_module()`, where only `O_TRUNC` (and only under
    // CONFIG_MODULE_FORCE_UNLOAD) has any meaning.  Every other bit is ignored,
    // so there is no -EINVAL for stray flag bits.  TheKernel used to reject
    // bits outside `O_NONBLOCK | O_TRUNC` with -EINVAL and to consult
    // `O_NONBLOCK` when choosing between -EAGAIN and -EBUSY; Linux never reads
    // O_NONBLOCK here and reports -EWOULDBLOCK for both the "other modules
    // depend on us" and the "module is still in use" cases, regardless of the
    // flag word.  Without CONFIG_MODULE_FORCE_UNLOAD the helper is a constant:
    //
    // 	static inline int try_force_unload(unsigned int flags)
    // 	{
    // 		return 0;
    // 	}
    //
    // (kernel/module/main.c:750-753), so `O_TRUNC` forces nothing and the flag
    // word has no reader at all.  TheKernel used to let `O_TRUNC` unload a
    // module that has no exit function; the real forced path also has to taint
    // the kernel with TAINT_FORCED_RMMOD, which TheKernel cannot record.
    let _ = fl;
    // 	len = strncpy_from_user(name, name_user, MODULE_NAME_LEN);
    // 	if (len == 0 || len == MODULE_NAME_LEN)
    // 		return -ENOENT;
    // 	if (len < 0)
    // 		return len;
    //
    // `MODULE_NAME_LEN` is `64 - sizeof(unsigned long)` == 56 on x86_64
    // (include/linux/moduleparam.h) and `strncpy_from_user()` reports the count
    // itself when no NUL fits inside that window, so an over-long name is
    // -ENOENT -- never -ENAMETOOLONG, which is the errno a bounded scan would
    // otherwise produce.
    let raw = match vm_load_until_nul_bounded(m, p.cast(), NAMEMAX + 1) {
        Err(UserCopyError::TooLong) => return Err(LinuxError::ENOENT.into()),
        other => other.map_err(map_usercopy_error)?,
    };
    if raw.is_empty() || raw.len() >= NAMEMAX {
        return Err(LinuxError::ENOENT.into());
    }
    // 	mod = find_module(name);
    // 	if (!mod) {
    // 		ret = -ENOENT;
    // 		goto out;
    // 	}
    //
    // `find_module()` compares the copied bytes, so a name that is not valid
    // UTF-8 is simply not a loaded module's name: TheKernel module names are
    // UTF-8 by construction (the loader re-validates `name=`), so the answer is
    // -ENOENT and not -EILSEQ.
    let n = match core::str::from_utf8(&raw) {
        Ok(name) => name,
        Err(_) => return Err(LinuxError::ENOENT.into()),
    };
    modules::unload(n)
}
