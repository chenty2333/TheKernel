use alloc::sync::Arc;
use core::ffi::c_int;

use axerrno::{AxError, AxResult, LinuxError};
use bitflags::bitflags;
use linux_raw_sys::general::{O_CLOEXEC, O_DIRECT, O_EXCL, O_NONBLOCK, O_RDONLY, O_WRONLY};
use tk_linux_usercopy::{UserMemory, UserMemoryContext, VmMutPtr};

use crate::{
    file::{FileDescription, FileLike, Pipe, PreparedFdPublication, reserve_fd},
    mm::map_usercopy_error,
};

bitflags! {
    /// Flags for the `pipe2` syscall.
    #[derive(Debug, Clone, Copy, Default)]
    pub struct PipeFlags: u32 {
        /// Create a pipe with close-on-exec flag.
        const CLOEXEC = O_CLOEXEC;
        /// Create a non-blocking pipe.
        const NONBLOCK = O_NONBLOCK;
        /// Request packet mode: writes through the write end become
        /// `PIPE_BUF_FLAG_PACKET` buffers (`fs/pipe.c:507-510`, `:631-634`).
        const DIRECT = O_DIRECT;
        /// `O_NOTIFICATION_PIPE` is an alias of `O_EXCL`
        /// (include/uapi/linux/watch_queue.h), not a distinct bit.
        const NOTIFICATION = O_EXCL;
    }
}

pub fn sys_pipe2<M: UserMemory + ?Sized>(
    memory: &mut UserMemoryContext<'_, M>,
    fds: *mut [c_int; 2],
    flags: u32,
) -> AxResult<isize> {
    // fs/pipe.c `__do_pipe_flags()` validates the flag word before anything
    // else happens:
    //     if (flags & ~(O_CLOEXEC | O_NONBLOCK | O_DIRECT |
    //                   O_NOTIFICATION_PIPE))
    //             return -EINVAL;
    let flags = PipeFlags::from_bits(flags).ok_or(AxError::InvalidInput)?;

    // `create_pipe_files()` calls `watch_queue_init()` for O_NOTIFICATION_PIPE;
    // the CONFIG_WATCH_QUEUE=n stub in include/linux/watch_queue.h is
    //     static inline int watch_queue_init(struct pipe_inode_info *pipe)
    //     {
    //             return -ENOPKG;
    //     }
    // so -ENOPKG is the exact verdict for the selected build.
    let (read_end, write_end) = Pipe::try_new()?;
    if flags.contains(PipeFlags::NOTIFICATION) {
        return Err(LinuxError::ENOPKG.into());
    }

    let cloexec = flags.contains(PipeFlags::CLOEXEC);
    if flags.contains(PipeFlags::NONBLOCK) {
        read_end.set_nonblocking(true)?;
        write_end.set_nonblocking(true)?;
    }
    // `create_pipe_files()` gives the write end `O_WRONLY | (flags &
    // (O_NONBLOCK | O_DIRECT))` and clones the read end with
    // `O_RDONLY | (flags & O_NONBLOCK)` (fs/pipe.c:1042-1056), so O_DIRECT
    // packetizes writes through the write end only and `F_GETFL` never reports
    // it on the read end.
    let mut read_status = O_RDONLY;
    let mut write_status = O_WRONLY;
    if flags.contains(PipeFlags::NONBLOCK) {
        read_status |= O_NONBLOCK;
        write_status |= O_NONBLOCK;
    }
    if flags.contains(PipeFlags::DIRECT) {
        write_status |= O_DIRECT;
    }
    let read = FileDescription::new_with_flags(
        Arc::try_new(read_end).map_err(|_| AxError::NoMemory)?,
        read_status,
    )?;
    let write = FileDescription::new_with_flags(
        Arc::try_new(write_end).map_err(|_| AxError::NoMemory)?,
        write_status,
    )?;
    let read_slot = reserve_fd(cloexec)?;
    let write_slot = reserve_fd(cloexec)?;
    copy_then_install(
        read_slot.prepare_publication(read)?,
        write_slot.prepare_publication(write)?,
        |numbers| VmMutPtr::vm_write(fds, memory, numbers).map_err(map_usercopy_error),
    )?;
    Ok(0)
}

/// Both preparations own invisible slots. A copy fault drops them without an
/// observable close; successful copy is followed only by infallible installs.
fn copy_then_install(
    read: PreparedFdPublication,
    write: PreparedFdPublication,
    copy: impl FnOnce([c_int; 2]) -> AxResult<()>,
) -> AxResult<()> {
    copy([read.fd(), write.fd()])?;
    read.commit();
    write.commit();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file::FdTable;

    #[test]
    fn descriptors_remain_private_during_copyout_and_on_fault() {
        let table = Arc::new(FdTable::new().unwrap());
        for fail in [true, false] {
            let (reader, writer) = Pipe::try_new().unwrap();
            let prepare = |file: Arc<dyn FileLike>, flags| {
                let ofd = FileDescription::new_with_flags(file, flags).unwrap();
                table
                    .reserve(0, 2, true)
                    .unwrap()
                    .prepare_publication(ofd)
                    .unwrap()
            };
            let read = prepare(Arc::new(reader), O_RDONLY);
            let write = prepare(Arc::new(writer), O_WRONLY);
            let result = copy_then_install(read, write, |numbers| {
                assert_eq!(numbers, [0, 1]);
                assert!(table.try_fd_numbers().unwrap().is_empty());
                assert!(numbers.iter().all(|&fd| table.get_description(fd).is_err()));
                if fail {
                    Err(AxError::BadAddress)
                } else {
                    Ok(())
                }
            });
            assert_eq!(result.is_err(), fail);
            assert_eq!(
                table.try_fd_numbers().unwrap().len(),
                if fail { 0 } else { 2 }
            );
        }
    }
}
