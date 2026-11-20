use alloc::{boxed::Box, collections::BTreeMap, format, string::String, sync::Arc, vec::Vec};
use core::{
    any::Any,
    ffi::{c_char, c_int},
    fmt::Write as _,
    mem::{MaybeUninit, size_of, size_of_val},
    ptr, slice,
};

use axerrno::{AxError, AxResult, LinuxError};
use axfs::{
    FileBackend, FileFlags, FsContext, OpenOptions, OpenResult, PathwalkComponent, PathwalkPolicy,
};
use axfs_ng_vfs::{
    DirEntry, ExportHandleDecodeMode, FileNode, FsNameBuf, FsPath, FsPathBuf, Location,
    MetadataUpdate, NodePermission, NodeType, PreparedInitialAttributes, Reference,
};
use axio::{Seek, SeekFrom};
use axsync::Mutex;
use axtask::current;
use bitflags::bitflags;
use linux_raw_sys::general::*;
use linux_vfs::{
    LimitKind, Openat2Policy, PathContext as LinuxPathContext, PathContextError, PathLimitError,
    PathLimits, ResolveFlags, TopologyEvent, WalkBudget, WalkError,
};
use tk_linux_cred::{FileOpenAccess, FileOpenOperation};
use tk_linux_signal::Signo;

/// Linux's file-level write hint is inode-scoped, whereas F_GET/SET_RW_HINT
/// lives on one open file description.  Keep the former in one VFS-identity
/// table; no pathname is involved, so hard links naturally share it.
static FILE_RW_HINTS: spin::Lazy<Mutex<BTreeMap<(u64, u64), u64>>> =
    spin::Lazy::new(|| Mutex::new(BTreeMap::new()));

use crate::{
    file::{
        AfAlgSocket, AsyncIoOwner, AsyncIoOwnerType, DescriptionResource, Directory, File,
        FileDescription, FileLike, IoctlContext, NetlinkSocket, PacketSocket, Pipe, ReservedFd,
        Socket, close_file_like, current_fd_table, dnotify, executable,
        flock::{self, RecordLockOwner},
        get_file_description, get_file_like, get_typed_file, inode_flags,
        inotify::{
            WatchKey, notify_exact, notify_parent, notify_parent_with_name,
            wait_current_close_notifications,
        },
        lease, memfd,
        permission::{
            VfsSecurityContext, authorize_file_open, authorize_named_inode_create,
            check_create_permissions_with_vfs_security, check_landlock_truncate_with_vfs_security,
            check_open_permissions_with_vfs_security,
            check_pathwalk_search_permission_with_vfs_security, check_writable_mount,
            initial_named_create_owner_mode_with_security_at,
        },
        pipe::{NamedPipe, PipeEndpoint},
        prepare_file_description_with_open_lease,
        quota::admit_resize,
        reserve_fd_in, resolve_at,
    },
    mm::{UserMemoryCapability, map_usercopy_error},
    pseudofs::{Device, dev::tty},
    syscall::fs::{ctl::validate_pathname, io::check_mandatory_fd_truncate_lock},
    task::{AX_FILE_LIMIT, AsThread, Cred, current_fs_context, ns_capable},
    time::wall_time,
};

/// Exact descriptor-allocation authority captured at open submission.  It is
/// separate from pathname credentials because `files_struct` and RLIMIT_NOFILE
/// can change independently of a mount/credential namespace transition.
#[derive(Clone)]
pub(crate) struct OpenFdSnapshot {
    files: Arc<crate::file::FdTable>,
    nofile_limit: usize,
}

impl OpenFdSnapshot {
    pub(crate) fn new(files: Arc<crate::file::FdTable>, nofile_limit: usize) -> Self {
        Self {
            files,
            nofile_limit: nofile_limit.min(AX_FILE_LIMIT),
        }
    }
    fn reserve_for_open(&self, flags: i32) -> AxResult<ReservedFd> {
        reserve_fd_in(
            self.files.clone(),
            self.nofile_limit,
            flags as u32 & O_CLOEXEC != 0,
        )
    }
    pub(crate) const fn files(&self) -> &Arc<crate::file::FdTable> {
        &self.files
    }
}

/// A pathname syscall already owns its slot before lookup. Other entry
/// points sharing the OFD construction path retain their own reservation
/// point.
enum OpenFdAllocation<'a> {
    Reserved(ReservedFd),
    Deferred(&'a OpenFdSnapshot),
}

impl OpenFdAllocation<'_> {
    fn into_reservation(self, flags: i32) -> AxResult<ReservedFd> {
        match self {
            Self::Reserved(reservation) => Ok(reservation),
            Self::Deferred(snapshot) => snapshot.reserve_for_open(flags),
        }
    }
}

fn current_open_fd_snapshot() -> OpenFdSnapshot {
    let current = current();
    let limit = current.as_thread().proc_data.rlim.read()[RLIMIT_NOFILE].current as usize;
    OpenFdSnapshot::new(current_fd_table(), limit)
}

/// Convert open flags to [`OpenOptions`].
fn flags_to_options(flags: c_int, mode: __kernel_mode_t, (uid, gid): (u32, u32)) -> OpenOptions {
    let flags = flags as u32;
    let mut options = OpenOptions::new();
    options.mode(mode).user(uid, gid);
    if flags & O_PATH != 0 {
        options.path(true);
    } else {
        match flags & 0b11 {
            O_RDONLY => options.read(true),
            O_WRONLY => options.write(true),
            O_RDWR => options.read(true).write(true),
            _ => options.no_data(true),
        };
        // `OpenOptions::append(true)` also grants backend write access. Linux
        // keeps O_APPEND visible in F_GETFL for O_RDONLY and reserved mode-3
        // descriptions but does not turn either writable, so only project
        // append when data writes were actually opened.
        if flags & O_APPEND != 0 && open_has_data_write(flags) {
            options.append(true);
        }
        if flags & O_TRUNC != 0 {
            options.truncate(true);
        }
        if flags & O_CREAT != 0 {
            options.create(true);
            if flags & O_EXCL != 0 {
                options.create_new(true);
            }
        }
        if flags & O_DIRECT != 0 {
            options.direct(true);
        }
        if flags & O_NOATIME != 0 {
            options.no_atime(true);
        }
    }
    if flags & O_DIRECTORY != 0 {
        options.directory(true);
    }
    if flags & O_NOFOLLOW != 0 {
        options.no_follow(true);
    }
    options
}

const fn open_has_data_write(flags: u32) -> bool {
    matches!(flags & O_ACCMODE, O_WRONLY | O_RDWR)
}

/// The open flags a descriptor keeps in `f_flags`.
///
/// fs/open.c:1153-1168 masks `open_how::flags` with `VALID_OPEN_FLAGS`
/// (include/linux/fcntl.h:10-14) and strips `O_CLOEXEC` from `op->open_flag`,
/// and fs/open.c:963 then strips `O_CREAT | O_EXCL | O_NOCTTY | O_TRUNC |
/// __O_REGULAR` in `do_dentry_open()`.  Every other requested bit stays
/// visible in `F_GETFL`, including `O_DIRECTORY`, `O_NOFOLLOW`, `__O_TMPFILE`
/// and `O_EMPTYPATH`.
fn open_status_flags(flags: u32) -> u32 {
    const STRIPPED: u32 = O_CREAT | O_EXCL | O_NOCTTY | O_TRUNC | O_CLOEXEC;
    const VISIBLE: u32 = O_ACCMODE
        | O_APPEND
        | O_NONBLOCK
        | O_NDELAY
        | __O_SYNC
        | O_DSYNC
        | FASYNC
        | O_DIRECT
        | O_LARGEFILE
        | O_DIRECTORY
        | O_NOFOLLOW
        | O_NOATIME
        | O_PATH
        | __O_TMPFILE
        | O_EMPTYPATH;
    flags & VISIBLE & !STRIPPED
}

fn file_open_operation(
    flags: u32,
    created: bool,
    unnamed: bool,
) -> AxResult<Option<FileOpenOperation>> {
    // Linux O_PATH returns from do_dentry_open() before security_file_open.
    // Path traversal still receives per-component inode admission, but there
    // is no ordinary file-open hook operation to normalize here.
    if flags & O_PATH != 0 {
        return Ok(None);
    };
    let access = match flags & O_ACCMODE {
        O_RDONLY => FileOpenAccess::Read,
        O_WRONLY => FileOpenAccess::Write,
        O_RDWR => FileOpenAccess::ReadWrite,
        _ => FileOpenAccess::NoData,
    };
    FileOpenOperation::new(
        access,
        flags & O_APPEND != 0 && access.writes(),
        flags & O_TRUNC != 0,
        created,
        unnamed,
    )
    .map(Some)
    .ok_or(AxError::InvalidInput)
}

/// Linux `setfl()` (fs/fcntl.c) commits
/// `filp->f_flags = (arg & SETFL_MASK) | (filp->f_flags & ~SETFL_MASK)`, so the
/// mutable subset is exactly `SETFL_MASK = O_APPEND | O_NONBLOCK | O_NDELAY |
/// O_DIRECT | O_NOATIME`.  `FASYNC` is deliberately *not* in `SETFL_MASK`:
/// Linux lets `->fasync()` maintain that bit itself.  TheKernel models the
/// fasync registration as an OFD status bit instead, so its effective mutable
/// subset is `SETFL_MASK | FASYNC`.
const FCNTL_SETFL_MUTABLE_FLAGS: u32 = tk_linux_fd::SETFL_MASK | FASYNC;
const _: () = assert!(
    FCNTL_SETFL_MUTABLE_FLAGS & !FASYNC == tk_linux_fd::SETFL_MASK,
    "F_SETFL must mutate Linux's SETFL_MASK plus FASYNC"
);

fn fcntl_allowed_on_path_fd(cmd: u32) -> bool {
    matches!(
        cmd,
        F_DUPFD | F_DUPFD_CLOEXEC | F_DUPFD_QUERY | F_CREATED_QUERY | F_GETFD | F_SETFD | F_GETFL
    )
}

fn validate_async_signal(sig: c_int) -> AxResult<u8> {
    if sig == 0 {
        return Ok(0);
    }
    if sig < 0 || sig > Signo::SIGRT32 as c_int {
        return Err(AxError::InvalidInput);
    }
    Signo::from_repr(sig as u8)
        .map(|_| sig as u8)
        .ok_or(AxError::InvalidInput)
}

fn read_rw_hint(capability: &UserMemoryCapability, arg: usize) -> AxResult<u64> {
    capability
        .read_abi_value(arg as *const u64)
        .map_err(map_usercopy_error)
}

fn write_rw_hint(capability: &UserMemoryCapability, arg: usize, hint: u64) -> AxResult<()> {
    capability
        .write_bytes(arg, &hint.to_ne_bytes())
        .map_err(map_usercopy_error)
}

fn validate_rw_hint(hint: u64) -> AxResult<()> {
    if hint > RWH_WRITE_LIFE_EXTREME as u64 {
        return Err(AxError::InvalidInput);
    }
    Ok(())
}

fn file_rw_hint_key(description: &FileDescription) -> AxResult<(u64, u64)> {
    let stat = description.inner.stat()?;
    Ok((stat.dev, stat.ino))
}

fn sync_async_io_to_file_flags(description: &FileDescription, fd: c_int, flags: u32) {
    let enabled = flags & FASYNC != 0;
    let state = description.async_io_state();
    if let Some(pipe) = description.inner.downcast_ref::<Pipe>() {
        pipe.set_async_io(enabled, state, fd);
    } else if let Some(pipe) = description.inner.downcast_ref::<NamedPipe>() {
        pipe.set_async_io(enabled, state, fd);
    }
}

/// Whether this description's provider accepts an fasync registration.  Linux
/// consults `filp->f_op->fasync`; pipes/FIFOs and every socket family
/// (`sock_ioctl()` routes `FIOASYNC` to `sock_fasync()`,
/// net/socket.c:1254-1258) carry one here.  The registration itself lives on
/// the open file description's `FASYNC` bit; only pipes additionally forward
/// it to a signal-delivery provider, and socket SIGIO delivery is outside the
/// scope of this implementation.
///
/// `path_only` comes from a status snapshot the caller already holds.  `F_SETFL`
/// asks this while the description's status-transition lock is held, and
/// sampling the status again there re-enters that lock.
fn description_supports_fasync(description: &FileDescription, path_only: bool) -> bool {
    !path_only
        && (description.inner.downcast_ref::<Pipe>().is_some()
            || description.inner.downcast_ref::<NamedPipe>().is_some()
            || description.inner.downcast_ref::<Socket>().is_some()
            || description.inner.downcast_ref::<PacketSocket>().is_some()
            || description.inner.downcast_ref::<NetlinkSocket>().is_some()
            || description.inner.downcast_ref::<AfAlgSocket>().is_some())
}

/// Applies `FIOASYNC` through the open file description's `FASYNC` status bit.
///
/// fs/ioctl.c `ioctl_fioasync()`:
///     error = get_user(on, argp);
///     flag = on ? FASYNC : 0;
///     if ((flag ^ filp->f_flags) & FASYNC) {
///             if (filp->f_op->fasync)
///                     error = filp->f_op->fasync(fd, filp, on);
///             else
///                     error = -ENOTTY;
///     }
///     return error < 0 ? error : 0;
///
/// The provider test is deliberately not "the status bit is writable": only the
/// objects whose fasync registration this kernel accepts may publish `FASYNC`,
/// because a registration no provider honours would silently change the
/// descriptor's asynchronous-I/O behaviour.  Pipes/FIFOs and every socket
/// family accept it (Linux routes socket `FIOASYNC` to `sock_fasync()`, which
/// succeeds for any socket); regular files, directories and the remaining
/// objects answer `-ENOTTY`, exactly as Linux's ext4 and `empty_fops` providers
/// do.  Socket registrations are accepted but no SIGIO delivery is wired up.
pub(crate) fn ioctl_fioasync(context: &IoctlContext, fd: c_int, on: bool) -> AxResult<()> {
    let description = context.files().get_description(fd)?;
    let current = description.io_status_snapshot();
    if (current.raw() & FASYNC != 0) == on {
        // Linux consults `->fasync` only when the request changes the bit.
        return Ok(());
    }
    if !description_supports_fasync(&description, current.path_only()) {
        return Err(AxError::NotATty);
    }
    description.transition_status_flags(
        |old| {
            if on {
                old.raw() | FASYNC
            } else {
                old.raw() & !FASYNC
            }
        },
        |_old, new| {
            sync_async_io_to_file_flags(&description, fd, new.raw());
            Ok(())
        },
    )?;
    Ok(())
}

fn trailing_slash_requires_directory(path: &FsPath) -> bool {
    path.as_bytes().len() > 1 && path.as_bytes().last() == Some(&b'/')
}

fn enforce_trailing_slash_directory(path: &FsPath, loc: &Location) -> AxResult<()> {
    if trailing_slash_requires_directory(path) && !loc.is_dir() {
        return Err(AxError::NotADirectory);
    }
    Ok(())
}

fn open_access_mask(flags: c_int) -> u32 {
    if flags as u32 & O_PATH != 0 {
        return 0;
    }
    let mut mask = match flags as u32 & O_ACCMODE {
        O_RDONLY => R_OK,
        O_WRONLY => W_OK,
        _ => R_OK | W_OK,
    };
    if flags as u32 & O_TRUNC != 0 {
        mask |= W_OK;
    }
    mask
}

fn open_requires_writable_mount(flags: c_int) -> bool {
    let flags = flags as u32;
    flags & O_PATH == 0 && (open_has_data_write(flags) || flags & O_TRUNC != 0)
}

fn touch_truncated_metadata(loc: &Location) -> AxResult<()> {
    let now = wall_time();
    loc.update_supported_metadata(MetadataUpdate {
        mtime: Some(now.into()),
        ctime: Some(now.into()),
        ..Default::default()
    })?;
    Ok(())
}

fn invalid_directory_open(flags: c_int) -> bool {
    let flags = flags as u32;
    (flags & O_ACCMODE) != O_RDONLY || (flags & (O_CREAT | O_TRUNC)) != 0
}

fn noatime_allowed(flags: u32, owner_match: bool, fowner_capable: bool) -> bool {
    flags & O_NOATIME == 0 || owner_match || fowner_capable
}

fn enforce_special_open_rules(
    loc: &Location,
    flags: c_int,
    security: &OpenPathSecurityContext,
) -> AxResult {
    let flags = flags as u32;
    let metadata = loc.metadata()?;

    let owner_match = security.credentials().uid().into_raw() == metadata.uid;
    let fowner_capable = ns_capable(
        security.actor(),
        security.filesystem_owner_user_ns(),
        CAP_FOWNER,
    );
    if !noatime_allowed(flags, owner_match, fowner_capable) {
        return Err(AxError::OperationNotPermitted);
    }
    if flags & O_PATH == 0 && metadata.node_type == NodeType::Symlink {
        return Err(AxError::from(LinuxError::ELOOP));
    }
    if flags & O_PATH == 0
        && matches!(
            metadata.node_type,
            NodeType::CharacterDevice | NodeType::BlockDevice
        )
        && crate::mounts::is_nodev(loc)?
    {
        return Err(AxError::PermissionDenied);
    }
    if flags & O_TRUNC != 0 {
        drop(memfd::begin_resize(loc, 0)?);
    }

    Ok(())
}

const OPENAT2_HOW_SIZE: usize = size_of::<open_how>();
/// include/uapi/asm-generic/fcntl.h:95-96.  linux-raw-sys does not export it,
/// and include/linux/fcntl.h:14 lists it in VALID_OPEN_FLAGS.
const O_EMPTYPATH: u32 = 1 << 26;
const OPENAT2_ALLOWED_FLAGS: u64 = (O_ACCMODE
    | O_APPEND
    | FASYNC
    | O_CLOEXEC
    | O_CREAT
    | O_DIRECT
    | O_DIRECTORY
    | O_DSYNC
    | O_EXCL
    | O_LARGEFILE
    | O_NOATIME
    | O_NOCTTY
    | O_NOFOLLOW
    | O_NONBLOCK
    | O_PATH
    | O_SYNC
    | O_TMPFILE
    | O_TRUNC
    | O_EMPTYPATH) as u64;
// fs/open.c:1134 O_PATH_FLAGS carries O_EMPTYPATH as well.
const OPENAT2_PATH_FLAGS: u32 = O_DIRECTORY | O_NOFOLLOW | O_PATH | O_CLOEXEC | O_EMPTYPATH;
const OPENAT2_ALLOWED_RESOLVE: u64 = (RESOLVE_NO_XDEV
    | RESOLVE_NO_MAGICLINKS
    | RESOLVE_NO_SYMLINKS
    | RESOLVE_BENEATH
    | RESOLVE_IN_ROOT
    | RESOLVE_CACHED) as u64;

const OPEN_NAMESPACE_RESOLVE_FLAGS: u64 =
    (RESOLVE_BENEATH | RESOLVE_IN_ROOT | RESOLVE_NO_XDEV) as u64;

const fn open_requires_namespace_operation(flags: u32, resolve: u64) -> bool {
    open_has_data_write(flags)
        || flags & (O_CREAT | __O_TMPFILE | O_TRUNC) != 0
        || resolve & OPEN_NAMESPACE_RESOLVE_FLAGS != 0
}

const MAX_FILE_HANDLE_SZ: u32 = 128;
const FILEID_INVALID: i32 = 255;
// include/linux/exportfs.h:185-191.
const FILEID_USER_FLAGS_MASK: i32 = 0xffff_0000u32 as i32;
const FILEID_IS_CONNECTABLE: i32 = 0x0001_0000;
const FILEID_IS_DIR: i32 = 0x0002_0000;
const FILEID_VALID_USER_FLAGS: i32 = FILEID_IS_CONNECTABLE | FILEID_IS_DIR;
const AT_HANDLE_FID: i32 = 0x200;
const AT_HANDLE_MNT_ID_UNIQUE: i32 = 0x1;
const NAME_TO_HANDLE_ALLOWED_FLAGS: i32 =
    (AT_EMPTY_PATH | AT_SYMLINK_FOLLOW) as i32 | AT_HANDLE_FID | AT_HANDLE_MNT_ID_UNIQUE;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LinuxFileHandle {
    handle_bytes: u32,
    handle_type: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HandleDecodeAuthorization {
    Global,
    Superblock,
    MountNamespace,
}

impl HandleDecodeAuthorization {
    const fn decode_mode(self, flags: u32) -> ExportHandleDecodeMode {
        match self {
            Self::Global => ExportHandleDecodeMode::Any,
            Self::Superblock | Self::MountNamespace if flags & O_DIRECTORY != 0 => {
                ExportHandleDecodeMode::DirectoryOnly
            }
            Self::Superblock | Self::MountNamespace => ExportHandleDecodeMode::Any,
        }
    }
}

const fn short_handle_probe_header(required_bytes: u32) -> LinuxFileHandle {
    LinuxFileHandle {
        handle_bytes: required_bytes,
        handle_type: FILEID_INVALID,
    }
}

fn classify_handle_decode_authorization(
    global_dac_search: bool,
    caller_dac_search: bool,
    superblock_admin: bool,
    mount_namespace_admin: bool,
    mount_attached: bool,
    directory_scope: bool,
    flags: u32,
) -> Option<HandleDecodeAuthorization> {
    if global_dac_search {
        return Some(HandleDecodeAuthorization::Global);
    }
    if !caller_dac_search {
        return None;
    }
    if superblock_admin {
        return Some(HandleDecodeAuthorization::Superblock);
    }
    if mount_namespace_admin && mount_attached && directory_scope && flags & O_DIRECTORY != 0 {
        return Some(HandleDecodeAuthorization::MountNamespace);
    }
    None
}

const fn usable_export_handle_bytes(handle_bytes: u32) -> usize {
    (handle_bytes as usize >> 2) * size_of::<u32>()
}

fn validate_openat2_how(how: &open_how) -> AxResult<u32> {
    if how.flags >> 32 != 0
        || how.flags & !OPENAT2_ALLOWED_FLAGS != 0
        || how.resolve & !OPENAT2_ALLOWED_RESOLVE != 0
    {
        return Err(AxError::InvalidInput);
    }
    if how.resolve & RESOLVE_BENEATH as u64 != 0 && how.resolve & RESOLVE_IN_ROOT as u64 != 0 {
        return Err(AxError::InvalidInput);
    }

    let mut flags = how.flags as u32;
    let will_create = flags & (O_CREAT | __O_TMPFILE) != 0;
    if will_create {
        if how.mode & !0o7777 != 0 {
            return Err(AxError::InvalidInput);
        }
    } else if how.mode != 0 {
        return Err(AxError::InvalidInput);
    }

    if flags & (O_DIRECTORY | O_CREAT) == O_DIRECTORY | O_CREAT {
        return Err(AxError::InvalidInput);
    }
    if flags & __O_TMPFILE != 0 && (flags & O_DIRECTORY == 0 || flags & O_ACCMODE == O_RDONLY) {
        return Err(AxError::InvalidInput);
    }
    if flags & O_PATH != 0 && flags & !OPENAT2_PATH_FLAGS != 0 {
        return Err(AxError::InvalidInput);
    }
    if flags & __O_SYNC != 0 {
        flags |= O_DSYNC;
    }
    Ok(flags)
}

fn normalize_legacy_open_flags(flags: i32) -> AxResult<i32> {
    // build_open_how() strips unknown legacy bits before all flag admission.
    let mut flags = flags as u32 & OPENAT2_ALLOWED_FLAGS as u32;

    // Linux masks non-O_PATH status bits for legacy open/openat before
    // interpreting creative flags. In particular O_PATH|O_TMPFILE opens the
    // directory as a path handle instead of attempting anonymous creation.
    if flags & O_PATH != 0 {
        flags &= OPENAT2_PATH_FLAGS;
    }

    if flags & (O_DIRECTORY | O_CREAT) == O_DIRECTORY | O_CREAT {
        return Err(AxError::InvalidInput);
    }
    if flags & __O_TMPFILE != 0
        && (flags & O_TMPFILE != O_TMPFILE || flags & O_CREAT != 0 || flags & O_ACCMODE == O_RDONLY)
    {
        return Err(AxError::InvalidInput);
    }
    if flags & __O_SYNC != 0 {
        flags |= O_DSYNC;
    }

    Ok(flags as i32)
}

fn openat2_dirfd_base(
    files: &Arc<crate::file::FdTable>,
    dirfd: c_int,
    retained_dirfd: Option<&Arc<FileDescription>>,
    path: &FsPath,
) -> AxResult<Location> {
    let description = match retained_dirfd {
        Some(description) => Arc::clone(description),
        None => files.get_description(dirfd)?,
    };
    // An empty name is only admissible with O_EMPTYPATH (checked during
    // copied-input validation), where LOOKUP_EMPTY targets the descriptor
    // itself via `fdget_raw()` (fs/namei.c:2771-2780); it need not name a
    // directory.
    if path.as_bytes().is_empty() {
        if let Some(location) = description.inner.vfs_location() {
            return Ok(location.clone());
        }
    }
    Ok(Directory::from_description(description)?.inner().clone())
}

/// LOOKUP_EMPTY targets an existing inode without constructing a directory
/// pathwalk context. In particular, an ordinary file is a valid empty dirfd.
fn empty_open_location(
    files: &Arc<crate::file::FdTable>,
    fs: &FsContext,
    dirfd: c_int,
    retained_dirfd: Option<&Arc<FileDescription>>,
) -> AxResult<Location> {
    if dirfd == AT_FDCWD {
        Ok(fs.current_dir().clone())
    } else {
        openat2_dirfd_base(files, dirfd, retained_dirfd, FsPath::new(b""))
    }
}

fn openat2_context(
    files: &Arc<crate::file::FdTable>,
    fs_context: &FsContext,
    dirfd: c_int,
    retained_dirfd: Option<&Arc<FileDescription>>,
    path: &FsPath,
    resolve: u64,
) -> AxResult<FsContext> {
    let root = fs_context.root_dir().clone();
    let current_dir = fs_context.current_dir().clone();

    if resolve & (RESOLVE_IN_ROOT | RESOLVE_BENEATH) as u64 != 0 {
        let base = if dirfd == AT_FDCWD {
            current_dir
        } else {
            openat2_dirfd_base(files, dirfd, retained_dirfd, path)?
        };
        return Ok(FsContext::new(base));
    }

    if path.is_absolute() {
        Ok(FsContext::new(root))
    } else {
        let base = if dirfd == AT_FDCWD {
            current_dir
        } else {
            openat2_dirfd_base(files, dirfd, retained_dirfd, path)?
        };
        FsContext::new(root).with_current_dir(base)
    }
}

struct Openat2PathwalkPolicy {
    inner: Openat2Policy,
    budget: WalkBudget,
}

#[derive(Clone)]
struct OpenPathSecurityContext {
    vfs: VfsSecurityContext,
    umask: u32,
    fanotify_actor: crate::file::fanotify::FanotifyEventActor,
    controlling_terminal: Option<Arc<dyn Any + Send + Sync>>,
}

impl OpenPathSecurityContext {
    fn new(actor: Arc<Cred>, umask: u32) -> Self {
        let snapshot = current().as_thread().namespace_credential_fs_snapshot();
        Self::with_execution_actor(
            actor,
            umask,
            snapshot.mount_topology,
            snapshot.landlock_domain,
            snapshot.controlling_terminal,
            crate::file::fanotify::FanotifyEventActor::current(),
        )
    }

    fn with_execution_actor(
        actor: Arc<Cred>,
        umask: u32,
        mount_topology: Arc<crate::mounts::MountTopology>,
        landlock_domain: crate::task::security::LandlockDomain,
        controlling_terminal: Option<Arc<dyn Any + Send + Sync>>,
        fanotify_actor: crate::file::fanotify::FanotifyEventActor,
    ) -> Self {
        Self {
            vfs: VfsSecurityContext::with_execution_authority(
                actor,
                mount_topology,
                landlock_domain,
            ),
            umask,
            fanotify_actor,
            controlling_terminal,
        }
    }

    fn actor(&self) -> &Cred {
        self.vfs.actor()
    }

    fn credentials(&self) -> &crate::task::DacCredentialView {
        self.vfs.credentials()
    }

    fn filesystem_owner_user_ns(&self) -> &Arc<crate::task::UserNamespace> {
        self.vfs.filesystem_owner_user_ns()
    }

    fn vfs_security(&self) -> &VfsSecurityContext {
        &self.vfs
    }

    fn controlling_terminal(&self) -> Option<&Arc<dyn Any + Send + Sync>> {
        self.controlling_terminal.as_ref()
    }

    fn fanotify_actor(&self) -> crate::file::fanotify::FanotifyEventActor {
        self.fanotify_actor
    }
}

fn current_controlling_terminal() -> Option<Arc<dyn Any + Send + Sync>> {
    current()
        .as_thread()
        .proc_data
        .proc
        .group()
        .session()
        .terminal()
}

impl Openat2PathwalkPolicy {
    fn legacy() -> AxResult<Self> {
        Self::from_parts(
            Openat2Policy::new(ResolveFlags::EMPTY),
            PathLimits::LINUX_DEFAULT,
        )
    }

    fn from_parts(inner: Openat2Policy, limits: PathLimits) -> AxResult<Self> {
        Ok(Self {
            inner,
            budget: WalkBudget::new(limits).map_err(|_| AxError::InvalidInput)?,
        })
    }

    fn authorize(&self, event: TopologyEvent<'_, Location>) -> axfs_ng_vfs::VfsResult<()> {
        self.inner
            .authorize(event)
            .map(|_| ())
            .map_err(Self::map_walk_error)
    }

    fn account(result: Result<(), WalkError>) -> axfs_ng_vfs::VfsResult<()> {
        result.map_err(Self::map_walk_error)
    }

    fn map_walk_error(error: WalkError) -> axfs_ng_vfs::VfsError {
        let linux_error = match error {
            WalkError::CrossDevice => LinuxError::EXDEV,
            WalkError::SymbolicLinkLoop => LinuxError::ELOOP,
            WalkError::RetryWithoutCached => LinuxError::EAGAIN,
            WalkError::Limit(PathLimitError {
                kind: LimitKind::PathBytes | LimitKind::ComponentBytes,
                ..
            }) => LinuxError::ENAMETOOLONG,
            WalkError::Limit(_) => LinuxError::ELOOP,
            _ => LinuxError::EINVAL,
        };
        linux_error.into()
    }
}

impl PathwalkPolicy for Openat2PathwalkPolicy {
    fn component(
        &mut self,
        _directory: &Location,
        component: PathwalkComponent<'_>,
    ) -> axfs_ng_vfs::VfsResult<()> {
        let bytes = match component {
            PathwalkComponent::Root | PathwalkComponent::Current => 1,
            PathwalkComponent::Parent => 2,
            PathwalkComponent::Normal(name) => name.len(),
        };
        Self::account(self.budget.component(bytes))
    }

    fn follow_magic_link(
        &mut self,
        link: &Location,
        final_component: bool,
    ) -> axfs_ng_vfs::VfsResult<()> {
        if link.node_type() != NodeType::Symlink {
            Self::account(self.budget.symlink())?;
        }
        self.authorize(TopologyEvent::FollowMagicLink {
            link,
            final_component,
            // axfs currently does not expose the jump target before follow,
            // so NO_XDEV must conservatively reject instead of fake success.
            target_stays_on_mount: false,
        })
    }

    fn follow_symlink(
        &mut self,
        link: &Location,
        final_component: bool,
    ) -> axfs_ng_vfs::VfsResult<()> {
        Self::account(self.budget.symlink())?;
        self.authorize(TopologyEvent::FollowSymlink {
            link,
            final_component,
        })
    }

    fn cross_mount(&mut self, from: &Location, to: &Location) -> axfs_ng_vfs::VfsResult<()> {
        Self::account(self.budget.mount_crossing())?;
        self.authorize(TopologyEvent::CrossMount { from, to })
    }

    fn absolute_root(&mut self, from: &Location, root: &Location) -> axfs_ng_vfs::VfsResult<()> {
        Self::account(self.budget.restart())?;
        // `openat2_context` installs the dirfd as `FsContext::root_dir` for
        // IN_ROOT, so RestartAtOperationRoot is already the walker's action.
        self.authorize(TopologyEvent::AbsoluteRestart { from, root })
    }

    fn escape_root(&mut self, root: &Location) -> axfs_ng_vfs::VfsResult<()> {
        // FsContext clamps `..` at its root; policy still decides whether the
        // scoped operation permits that action.
        self.authorize(TopologyEvent::EscapeRoot { root })
    }
}

struct ExecutableWriteReservation {
    key: Option<executable::ExecutableKey>,
    persistent: bool,
}

impl ExecutableWriteReservation {
    fn acquire(loc: &Location, flags: u32) -> AxResult<Self> {
        let needs_exclusion =
            flags & O_PATH == 0 && (flags & O_TRUNC != 0 || open_has_data_write(flags));
        let key = if needs_exclusion {
            executable::retain_write_open(loc)?
        } else {
            None
        };
        Ok(Self {
            key,
            persistent: flags & O_PATH == 0 && open_has_data_write(flags),
        })
    }

    fn transfer_persistent(&mut self) -> Option<executable::ExecutableKey> {
        self.persistent.then(|| self.key.take()).flatten()
    }
}

impl Drop for ExecutableWriteReservation {
    fn drop(&mut self) {
        executable::release_write_open(self.key.take());
    }
}

fn prepare_open_description(
    result: OpenResult,
    flags: u32,
    created_by_open: bool,
    write_open_key: Option<executable::ExecutableKey>,
    open_lease_admission: lease::OpenLeaseAdmission,
    security: &VfsSecurityContext,
    controlling_terminal: Option<&Arc<dyn Any + Send + Sync>>,
) -> AxResult<Arc<FileDescription>> {
    let mut description_resource: Option<DescriptionResource> = None;
    let f: Arc<dyn FileLike> = match result {
        OpenResult::File(mut file) => {
            if flags & O_PATH == 0 && file.location().metadata()?.node_type == NodeType::Fifo {
                Arc::try_new(crate::file::pipe::NamedPipe::open(
                    file.location().clone(),
                    flags,
                )?)
                .map_err(|_| AxError::NoMemory)?
            } else {
                let mut pty_guard = None;
                let mut device_file = None;
                if flags & O_PATH == 0
                    && let Ok(device) = file.location().entry().downcast::<Device>()
                {
                    if let Some(open) = device.open_description(file.location(), flags)? {
                        let (file, resource) = open.into_parts();
                        description_resource = resource;
                        file
                    } else {
                        let inner = device.inner().as_any();
                        if let Some(ptmx) = inner.downcast_ref::<tty::Ptmx>() {
                            // Opening /dev/ptmx creates a new pseudo-terminal
                            let (master, master_tty, pty_number) =
                                ptmx.create_pty(file.location())?;
                            let pts = file.location().parent().ok_or(AxError::NotFound)?;
                            let pty_name =
                                FsNameBuf::from_vec(try_pty_name(pty_number)?.into_bytes())
                                    .map_err(AxError::from)?;
                            let entry = DirEntry::try_new_file(
                                FileNode::new(master),
                                NodeType::CharacterDevice,
                                Reference::new(Some(pts.entry().clone()), pty_name),
                            )?;
                            let loc = Location::new(file.location().mountpoint().clone(), entry);
                            file = axfs::File::new(FileBackend::Direct(loc), file.flags());
                            pty_guard = master_tty.open_transport_description()?;
                        } else if let Some(pty) = inner.downcast_ref::<tty::PtyDriver>() {
                            if pty.is_locked_pty_slave() {
                                return Err(AxError::Io);
                            }
                            pty_guard = pty.open_transport_description()?;
                        } else if inner.is::<tty::CurrentTty>() {
                            let term = controlling_terminal.ok_or(AxError::NotFound)?;
                            let dev_dir = file.location().parent().ok_or(AxError::NotFound)?;
                            let loc = if let Some(number) =
                                tty::VT_MANAGER.number_for_tty(term.as_ref())
                            {
                                dev_dir.lookup_no_follow(
                                    FsNameBuf::from_vec(format!("tty{number}").into_bytes())
                                        .map_err(AxError::from)?
                                        .as_name(),
                                )?
                            } else if let Some(pts) = term.downcast_ref::<tty::PtyDriver>() {
                                pty_guard = pts.open_transport_description()?;
                                pts.pts_location()?
                            } else {
                                return Err(LinuxError::ENODEV.into());
                            };
                            if let Ok(device) = loc.entry().downcast::<Device>()
                                && let Some(open) = device.open_description(&loc, flags)?
                            {
                                let (opened, resource) = open.into_parts();
                                description_resource = resource;
                                device_file = Some(opened);
                            } else {
                                file = axfs::File::new(FileBackend::Direct(loc), file.flags());
                            }
                        }
                        if let Some(file) = device_file {
                            file
                        } else {
                            let ioctl_allowed = !matches!(
                                file.location().node_type(),
                                NodeType::CharacterDevice | NodeType::BlockDevice
                            ) || security.landlock_allows_access(
                                file.location(),
                                crate::task::security::LANDLOCK_ACCESS_FS_IOCTL_DEV,
                            );
                            let truncate_allowed = security.landlock_allows_access(
                                file.location(),
                                crate::task::security::LANDLOCK_ACCESS_FS_TRUNCATE,
                            );
                            let file = File::with_landlock_permissions(
                                file,
                                ioctl_allowed,
                                truncate_allowed,
                            );
                            if let Some(guard) = pty_guard {
                                description_resource =
                                    Some(Box::try_new(guard).map_err(|_| AxError::NoMemory)?
                                        as DescriptionResource);
                            }
                            Arc::try_new(file).map_err(|_| AxError::NoMemory)?
                        }
                    }
                } else {
                    let ioctl_allowed = !matches!(
                        file.location().node_type(),
                        NodeType::CharacterDevice | NodeType::BlockDevice
                    ) || security.landlock_allows_access(
                        file.location(),
                        crate::task::security::LANDLOCK_ACCESS_FS_IOCTL_DEV,
                    );
                    let truncate_allowed = security.landlock_allows_access(
                        file.location(),
                        crate::task::security::LANDLOCK_ACCESS_FS_TRUNCATE,
                    );
                    Arc::try_new(File::with_landlock_permissions(
                        file,
                        ioctl_allowed,
                        truncate_allowed,
                    ))
                    .map_err(|_| AxError::NoMemory)?
                }
            }
        }
        OpenResult::Dir(dir) => {
            Arc::try_new(Directory::from_opened(dir)).map_err(|_| AxError::NoMemory)?
        }
    };
    if flags & O_NONBLOCK != 0 {
        f.set_nonblocking(true)?;
    }
    prepare_file_description_with_open_lease(
        f,
        open_status_flags(flags),
        flags & O_DIRECTORY != 0,
        write_open_key,
        description_resource,
        open_lease_admission,
        security.actor_arc().clone(),
        security.mount_topology(),
        created_by_open,
    )
}

/// Opens one bootstrap stdio endpoint through the same device-specific OFD
/// construction used by ordinary opens.  Init runs before a current thread
/// exists, so it cannot take the syscall path's credential/lease admission;
/// it nevertheless must retain a device's final-close resource (notably a
/// VT alias's resolved `VtFile`) instead of wrapping the shared node object.
pub(crate) fn open_init_description(
    cx: &FsContext,
    options: &mut OpenOptions,
    path: &FsPath,
    status_flags: u32,
) -> AxResult<Arc<FileDescription>> {
    let file = options.open(cx, path)?.into_file()?;
    let mut resource = None;
    let opened: Arc<dyn FileLike> = if let Ok(device) = file.location().entry().downcast::<Device>()
        && let Some(open) = device.open_description(file.location(), status_flags)?
    {
        let (file, close_resource) = open.into_parts();
        resource = close_resource;
        file
    } else {
        Arc::try_new(File::new(file)).map_err(|_| AxError::NoMemory)?
    };
    if status_flags & O_NONBLOCK != 0 {
        opened.set_nonblocking(true)?;
    }
    crate::file::prepare_file_description_with_resource(opened, status_flags, None, resource)
}

/// Runs a fallible policy admission against the exact resolved location before
/// the generic filesystem open can execute `O_TRUNC` or another open-time
/// side effect. The callback remains mechanism-neutral and is also the seam a
/// lower layer could eventually expose between filesystem open and truncate.
fn open_loc_after_admission<R>(
    options: &OpenOptions,
    loc: Location,
    admission: impl FnOnce(&Location) -> AxResult<()>,
    prepare: impl FnOnce(&Location) -> AxResult<R>,
) -> AxResult<(OpenResult, R)> {
    admission(&loc)?;
    let resource = prepare(&loc)?;
    let result = options.open_loc_deferred_truncate(loc)?;
    Ok((result, resource))
}

fn commit_open_truncate(
    file: &File,
    loc: &Location,
    security: &VfsSecurityContext,
) -> AxResult<()> {
    inode_flags::check_size_change(loc, loc.len()?, 0)?;
    let _memfd_mutation = memfd::begin_resize(loc, 0)?;
    let _privilege_guard = file.begin_content_write_privilege_cleanup(security)?;
    let quota_charge = admit_resize(loc, loc.len()?, 0)?;
    file.inner().commit_deferred_open_truncate()?;
    quota_charge.commit_actual_blocks(loc)?;
    // A post-truncate metadata failure cannot be reported without lying that
    // this destructive open left the inode untouched. Filesystems should
    // update truncate timestamps as part of set_len; retain this compatibility
    // update as best effort.
    if let Err(error) = touch_truncated_metadata(loc) {
        warn!("open truncate metadata update failed: {error}");
    }
    Ok(())
}

fn try_pty_name(number: u32) -> AxResult<String> {
    let mut name = String::new();
    name.try_reserve_exact(10).map_err(|_| AxError::NoMemory)?;
    write!(&mut name, "{number}").map_err(|_| AxError::NoMemory)?;
    Ok(name)
}

fn publish_reserved_open(
    result: OpenResult,
    flags: u32,
    reservation: ReservedFd,
    write_open_key: Option<executable::ExecutableKey>,
    open_lease_admission: lease::OpenLeaseAdmission,
    security: &VfsSecurityContext,
    controlling_terminal: Option<&Arc<dyn Any + Send + Sync>>,
) -> AxResult<i32> {
    let description = prepare_open_description(
        result,
        flags,
        true,
        write_open_key,
        open_lease_admission,
        security,
        controlling_terminal,
    )?;
    reservation.publish(description)
}

fn name_to_handle_resolve_flags(flags: i32) -> u32 {
    let mut resolve_flags = 0;
    if flags & AT_EMPTY_PATH as i32 != 0 {
        resolve_flags |= AT_EMPTY_PATH;
    }
    if flags & AT_SYMLINK_FOLLOW as i32 == 0 {
        resolve_flags |= AT_SYMLINK_NOFOLLOW;
    }
    resolve_flags
}

fn load_user_path(capability: &UserMemoryCapability, path: *const c_char) -> AxResult<FsPathBuf> {
    Ok(FsPathBuf::from_vec(
        capability
            .load_until_nul(path.cast::<u8>())
            .map_err(map_usercopy_error)?,
    ))
}

fn load_open_filename(
    capability: &UserMemoryCapability,
    path: *const c_char,
    flags: i32,
) -> AxResult<FsPathBuf> {
    let name = capability
        .load_until_nul_bounded(path.cast::<u8>(), PATH_MAX as usize)
        .map_err(map_usercopy_error)?;
    if name.is_empty() && flags as u32 & O_EMPTYPATH == 0 {
        return Err(AxError::NotFound);
    }
    Ok(FsPathBuf::from_vec(name))
}

fn reserve_open_filename(
    snapshot: &OpenFdSnapshot,
    filename: AxResult<FsPathBuf>,
    flags: i32,
) -> AxResult<(FsPathBuf, ReservedFd)> {
    // Linux copies the filename first (fs/open.c:1359-1368), but FD_ADD
    // reserves the slot before do_file_open can report a getname error
    // (include/linux/file.h:195-202 and fs/namei.c:4882-4890).
    let reservation = snapshot.reserve_for_open(flags)?;
    Ok((filename?, reservation))
}

pub fn sys_name_to_handle_at(
    capability: UserMemoryCapability,
    dirfd: c_int,
    path: *const c_char,
    handle: *mut u8,
    mount_id: *mut i32,
    flags: i32,
) -> AxResult<isize> {
    if flags & !NAME_TO_HANDLE_ALLOWED_FLAGS != 0 {
        return Err(AxError::InvalidInput);
    }

    let path = load_user_path(&capability, path)?;
    let location = resolve_at(dirfd, Some(&path), name_to_handle_resolve_flags(flags))?
        .into_file()
        .ok_or(AxError::InvalidInput)?;
    let exported = location.mountpoint().encode_export_handle(
        &location,
        if flags & AT_HANDLE_FID != 0 {
            axfs_ng_vfs::ExportHandleMode::Fid
        } else {
            axfs_ng_vfs::ExportHandleMode::Openable
        },
    )?;
    let header = capability
        .read_value(handle.cast::<LinuxFileHandle>())
        .map_err(map_usercopy_error)?;
    if header.handle_bytes > MAX_FILE_HANDLE_SZ {
        return Err(AxError::InvalidInput);
    }
    let unique = flags & AT_HANDLE_MNT_ID_UNIQUE != 0;
    // Linux writes the mount ID before reporting a short handle buffer.
    if unique {
        capability
            .write_bytes(
                mount_id as usize,
                &location.mountpoint().mount_id().to_ne_bytes(),
            )
            .map_err(map_usercopy_error)?;
    } else {
        capability
            .write_bytes(
                mount_id as usize,
                &crate::mounts::legacy_mount_id(location.mountpoint())?.to_ne_bytes(),
            )
            .map_err(map_usercopy_error)?;
    }
    let required_bytes = u32::try_from(exported.bytes.len()).map_err(|_| LinuxError::EOVERFLOW)?;
    if header.handle_bytes < required_bytes {
        // Linux stores exportfs_encode_fh()'s FILEID_INVALID result in the
        // fixed header while reporting the required variable payload size.
        let required_header = short_handle_probe_header(required_bytes);
        let required_header = bytemuck::bytes_of(&required_header);
        capability
            .write_bytes(handle as usize, required_header)
            .map_err(map_usercopy_error)?;
        return Err(LinuxError::EOVERFLOW.into());
    }
    capability
        .write_bytes(handle as usize, &required_bytes.to_ne_bytes())
        .map_err(map_usercopy_error)?;
    capability
        .write_bytes(
            (handle as usize).checked_add(4).ok_or(LinuxError::EFAULT)?,
            &exported.handle_type.to_ne_bytes(),
        )
        .map_err(map_usercopy_error)?;
    capability
        .write_bytes(
            (handle as usize)
                .checked_add(size_of::<LinuxFileHandle>())
                .ok_or(LinuxError::EFAULT)?,
            &exported.bytes,
        )
        .map_err(map_usercopy_error)?;
    Ok(0)
}

pub fn sys_open_by_handle_at(
    capability: UserMemoryCapability,
    mount_fd: c_int,
    handle: *const u8,
    flags: i32,
) -> AxResult<isize> {
    let curr = current();
    let thread = curr.as_thread();
    // fs/fhandle.c:359-368 copies and validates the fixed handle header before
    // get_path_anchor() resolves the mount selector at :370-372, so a faulting
    // or malformed header keeps priority over EBADF and EPERM.
    let handle_addr = handle as usize;
    let header = capability
        .read_value(handle.cast::<LinuxFileHandle>())
        .map_err(map_usercopy_error)?;
    if header.handle_bytes == 0 || header.handle_bytes > MAX_FILE_HANDLE_SZ {
        return Err(AxError::InvalidInput);
    }
    if header.handle_type < 0
        || header.handle_type & FILEID_USER_FLAGS_MASK & !FILEID_VALID_USER_FLAGS != 0
    {
        return Err(AxError::InvalidInput);
    }

    // fs/fhandle.c:170-197 get_path_anchor(): fdget() masks FMODE_PATH, so an
    // O_PATH descriptor is EBADF while AT_FDCWD selects the working directory
    // and every other descriptor is taken as the mount selector.
    let (mount, directory_scope) = if mount_fd == AT_FDCWD {
        (
            Some(current_fs_context().lock().current_dir().clone()),
            true,
        )
    } else {
        let description = crate::file::get_file_description(mount_fd)?;
        if description.is_path_only() {
            return Err(AxError::BadFileDescriptor);
        }
        let selected = description.file_handle();
        if let Some(directory) = selected.downcast_ref::<Directory>() {
            (Some(directory.inner().clone()), true)
        } else if let Some(file) = selected.downcast_ref::<File>() {
            (Some(file.inner().location().clone()), false)
        } else {
            // A descriptor without a filesystem anchor names a filesystem
            // with no export operations. Linux reaches that verdict from
            // exportfs_decode_fh() (fs/exportfs/expfs.c:454-455) after the
            // decode authorities are checked, so it is reported below.
            (None, false)
        }
    };
    // Keep Linux's global, superblock, and mount-namespace decode authorities
    // distinct. The current VFS has one mount namespace and superblock owner
    // domain (the initial user namespace), but the enum preserves the policy
    // boundary as namespace ownership becomes per-mount.
    let selected_superblock_user_ns =
        crate::task::security::initial_user_namespace(thread.current_cred().user_ns());
    let mount_namespace_user_ns = selected_superblock_user_ns.clone();
    let authorization = classify_handle_decode_authorization(
        thread.has_effective_capability(CAP_DAC_READ_SEARCH),
        thread
            .current_cred()
            .has_effective_capability_in_own_user_ns(CAP_DAC_READ_SEARCH),
        ns_capable(
            &thread.current_cred(),
            &selected_superblock_user_ns,
            CAP_SYS_ADMIN,
        ),
        ns_capable(
            &thread.current_cred(),
            &mount_namespace_user_ns,
            CAP_SYS_ADMIN,
        ),
        mount
            .as_ref()
            .is_some_and(|mount| mount.mountpoint().is_attached()),
        directory_scope,
        flags as u32,
    )
    .ok_or(LinuxError::EPERM)?;
    let decode_mode = authorization.decode_mode(flags as u32);
    let relaxed_directory_scope = match authorization {
        HandleDecodeAuthorization::MountNamespace => mount.clone(),
        HandleDecodeAuthorization::Global | HandleDecodeAuthorization::Superblock => None,
    };

    // fs/fhandle.c:387-394 copies the handle body after the decode authorities
    // have been checked, so EPERM precedes EFAULT for a body outside the
    // caller's address space.
    let body_addr = handle_addr
        .checked_add(size_of::<LinuxFileHandle>())
        .ok_or(LinuxError::EFAULT)?;
    let mut body = Vec::<MaybeUninit<u8>>::new();
    body.try_reserve_exact(header.handle_bytes as usize)
        .map_err(|_| LinuxError::ENOMEM)?;
    body.resize(header.handle_bytes as usize, MaybeUninit::uninit());
    capability
        .read_bytes(body_addr, &mut body)
        .map_err(map_usercopy_error)?;
    // SAFETY: `read_bytes` succeeded, so every element of `body` is initialized, and
    // `MaybeUninit<u8>` has the layout of `u8`; the slice borrows `body`.
    let body = unsafe { slice::from_raw_parts(body.as_ptr().cast::<u8>(), body.len()) };
    // exportfs consumes handle words, not arbitrary bytes. Retain the full
    // user copy for fault/bounds behavior, then ignore a 1–3 byte tail.
    let body = &body[..usable_export_handle_bytes(header.handle_bytes)];

    let Some(mount) = mount else {
        return Err(LinuxError::ESTALE.into());
    };
    // fs/fhandle.c:401-408: the user flag bits become decode requirements and
    // are never shown to the filesystem decoder.
    let connectable = header.handle_type & FILEID_IS_CONNECTABLE != 0;
    let directory_only = header.handle_type & FILEID_IS_DIR != 0;
    let handle_type = header.handle_type & !FILEID_USER_FLAGS_MASK;
    let location = mount
        .mountpoint()
        .decode_export_handle(handle_type, body, decode_mode)
        .map_err(map_decode_export_handle_error)?;
    if directory_only && !location.is_dir() {
        return Err(LinuxError::ESTALE.into());
    }
    if connectable
        && !mount
            .mountpoint()
            .export_handle_is_descendant(&mount, &location)
            .map_err(map_decode_export_handle_error)?
    {
        return Err(LinuxError::ESTALE.into());
    }
    // Anonymous decoded references have no parent chain.  Ask the filesystem
    // to verify the stable namespace ancestry from the encoded inode instead.
    if let Some(directory) = relaxed_directory_scope
        && !mount
            .mountpoint()
            .export_handle_is_descendant(&directory, &location)
            .map_err(map_decode_export_handle_error)?
    {
        return Err(LinuxError::ESTALE.into());
    }

    // fs/namei.c:4908-4909: file_open_root()'s do_file_open_root() rejects a
    // symlink root whenever the open carries LOOKUP_OPEN, and build_open_flags()
    // clears that intent only for O_PATH (fs/open.c:1270).  open_by_handle_at()
    // always opens the decoded object as the root of an empty path, so a
    // symlink handle is ELOOP even though no pathname was followed.
    if flags as u32 & O_PATH == 0 && location.metadata()?.node_type == NodeType::Symlink {
        return Err(AxError::from(LinuxError::ELOOP));
    }

    // fs/fhandle.c:451-453 adds O_LARGEFILE, and fs/open.c:1136-1148 masks it
    // away again for an O_PATH description.
    let flags = normalize_legacy_open_flags(flags)?;
    let flags = if flags as u32 & O_PATH == 0 {
        flags | O_LARGEFILE as i32
    } else {
        flags
    };
    let _mount_namespace =
        open_requires_namespace_operation(flags as u32, 0).then(crate::mounts::namespace_operation);

    let task_snapshot = thread.namespace_credential_fs_snapshot();
    let security =
        OpenPathSecurityContext::new(task_snapshot.credential, task_snapshot.fs_snapshot.umask());
    if (flags as u32 & O_TMPFILE) == O_TMPFILE {
        if !location.is_dir() {
            return Err(AxError::NotADirectory);
        }
        let mut fs = FsContext::new(location);
        let mut policy = Openat2PathwalkPolicy::legacy()?;
        return open_tmpfile_in_fs(
            &mut fs,
            FsPath::new(b"."),
            flags,
            0,
            &security,
            OpenFdAllocation::Deferred(&current_open_fd_snapshot()),
            &mut policy,
        );
    }
    open_resolved_location_with_policy(
        FsPath::new(b""),
        location,
        false,
        flags,
        0,
        &security,
        OpenFdAllocation::Deferred(&current_open_fd_snapshot()),
    )
}

fn map_decode_export_handle_error(error: AxError) -> AxError {
    if error == AxError::NoMemory {
        error
    } else {
        LinuxError::ESTALE.into()
    }
}

fn open_in_fs_with_policy<P: PathwalkPolicy + ?Sized>(
    fs: &mut FsContext,
    path: &FsPath,
    flags: i32,
    mode: __kernel_mode_t,
    security: &OpenPathSecurityContext,
    fd_allocation: OpenFdAllocation<'_>,
    policy: &mut P,
) -> AxResult<isize> {
    validate_pathname(path)?;
    debug!("sys_openat <= {path:?} {flags:#o} {mode:#o}");

    let credentials = security.credentials();
    let uid = credentials.uid().into_raw();
    let gid = credentials.gid().into_raw();
    let requested_mode = NodePermission::from_bits_truncate(mode as u16);
    let resolve_options = flags_to_options(flags, requested_mode.bits() as _, (uid, gid));
    let (loc, created) = resolve_options.resolve_location_with_policy(
        fs,
        path,
        &mut |dir| check_pathwalk_search_permission_with_vfs_security(dir, security.vfs_security()),
        &mut |dir, name, create_options| {
            inode_flags::check_content_mutable(dir)?;
            check_create_permissions_with_vfs_security(dir, security.vfs_security())?;
            let parent = dir.metadata()?;
            let (mut final_mode, owner) = initial_named_create_owner_mode_with_security_at(
                dir,
                &parent,
                security.vfs_security(),
                create_options.node_type,
                requested_mode,
                security.umask,
            )?;
            if let Some(default_mode) = crate::file::posix_acl::initial_mode(dir, requested_mode)? {
                final_mode = NodePermission::from_bits_truncate(
                    (final_mode.bits() & !0o777) | (default_mode.bits() & 0o777),
                );
            }
            authorize_named_inode_create(
                dir,
                &parent,
                name,
                create_options.node_type,
                final_mode,
                None,
                security.vfs_security(),
            )?;
            create_options.permission = final_mode;
            create_options.user = Some(owner);
            let (project_id, project_inherit) = inode_flags::prepare_inherited_project_id(
                dir,
                create_options.node_type == NodeType::Directory,
            )?;
            let (access_acl, default_acl) = crate::file::posix_acl::prepare_inherited_default(
                dir,
                create_options.node_type,
                final_mode,
            )?;
            create_options.initial_attributes = PreparedInitialAttributes {
                project_id,
                project_inherit,
                access_acl,
                default_acl,
            };
            Ok(())
        },
        policy,
    )?;

    open_resolved_location_with_policy(path, loc, created, flags, mode, security, fd_allocation)
}

/// Complete the post-lookup open transaction for an already-resolved inode.
///
/// Keeping this separate from pathname resolution is required by
/// `open_by_handle_at`: handle lookup must receive precisely the same FD
/// publication, LSM/fanotify/lease admission, executable-write accounting,
/// truncate, and notification ordering as a pathname open.
fn open_resolved_location_with_policy(
    path: &FsPath,
    loc: Location,
    created: bool,
    flags: i32,
    mode: __kernel_mode_t,
    security: &OpenPathSecurityContext,
    fd_allocation: OpenFdAllocation<'_>,
) -> AxResult<isize> {
    open_resolved_location_with_policy_inner(
        path,
        loc,
        created,
        flags,
        mode,
        security,
        fd_allocation,
        true,
    )
}

fn open_resolved_location_with_policy_inner(
    path: &FsPath,
    loc: Location,
    created: bool,
    flags: i32,
    mode: __kernel_mode_t,
    security: &OpenPathSecurityContext,
    fd_allocation: OpenFdAllocation<'_>,
    check_dac: bool,
) -> AxResult<isize> {
    let credentials = security.credentials();
    let uid = credentials.uid().into_raw();
    let gid = credentials.gid().into_raw();
    let requested_mode = NodePermission::from_bits_truncate(mode as u16);
    let masked_mode =
        NodePermission::from_bits_truncate(requested_mode.bits() & !(security.umask as u16));
    // Keep the FD unpublished until every admission and (when requested)
    // destructive side effect has succeeded.
    let reservation = fd_allocation.into_reservation(flags)?;

    if created {
        if let Some(parent) = loc.parent() {
            if let Err(error) =
                notify_parent_with_name(&parent, Some(&loc), loc.name(), IN_CREATE, loc.is_dir(), 0)
            {
                debug!("open create notification failed: {error}");
            }
        } else {
            warn!("created open entry has no parent: {:?}", loc.name());
        }
    }

    let opened_existing = !created;
    let truncates_regular = opened_existing
        && (flags as u32) & O_TRUNC != 0
        && loc.node_type() == NodeType::RegularFile;
    let open_result = (|| {
        if opened_existing && (flags as u32 & (O_CREAT | O_EXCL)) == (O_CREAT | O_EXCL) {
            return Err(AxError::AlreadyExists);
        }
        enforce_trailing_slash_directory(path, &loc)?;
        enforce_special_open_rules(&loc, flags, security)?;
        if loc.is_dir() && invalid_directory_open(flags) {
            return Err(AxError::IsADirectory);
        }
        if opened_existing {
            if check_dac {
                check_open_permissions_with_vfs_security(
                    &loc,
                    open_access_mask(flags),
                    security.vfs_security(),
                )?;
            }
            if open_requires_writable_mount(flags) {
                check_writable_mount(&loc)?;
            }
            // Do this only after pathname/DAC/mount admission, matching the
            // normal open errno ordering.  A write-capable OFD itself is a
            // forbidden mutation capability for immutable/append-only files;
            // the latter additionally requires O_APPEND even before a write
            // chooses a concrete offset.
            if open_has_data_write(flags as u32) {
                inode_flags::check_write_open(&loc, (flags as u32 & O_APPEND) != 0)?;
            }
            if truncates_regular {
                check_landlock_truncate_with_vfs_security(&loc, security.vfs_security())?;
            }
        }

        let file_open_operation = file_open_operation(flags as u32, created, false)?;

        let mut effective_flags = flags;
        if created {
            // A new regular inode is already empty. Avoid a redundant truncate
            // after namespace publication, and ensure open_loc cannot create a
            // second object or reinterpret the completed exclusive admission.
            effective_flags &= !((O_CREAT | O_EXCL | O_TRUNC) as i32);
        } else if (flags as u32) & O_CREAT != 0 && (flags as u32) & O_EXCL == 0 {
            effective_flags &= !(O_CREAT as i32);
        }

        let options = flags_to_options(effective_flags, masked_mode.bits() as _, (uid, gid));
        // Linux obtains persistent write access (and therefore reports
        // ETXTBSY/ENFILE) before security_file_open. Keep the RAII token live
        // through every later admission and transfer it into the OFD only on
        // success. Read-only O_TRUNC instead takes a transient token after the
        // ordinary hook/fanotify/lease sequence.
        let mut write_open = if open_has_data_write(flags as u32) {
            Some(ExecutableWriteReservation::acquire(&loc, flags as u32)?)
        } else {
            None
        };
        let (result, (late_write_open, lease_admission)) = open_loc_after_admission(
            &options,
            loc.clone(),
            |candidate| {
                let Some(operation) = file_open_operation else {
                    return Ok(());
                };
                authorize_file_open(
                    candidate,
                    security.actor(),
                    credentials,
                    security.filesystem_owner_user_ns(),
                    operation,
                )
            },
            |candidate| {
                // Match Linux's security_file_open -> fanotify open permission
                // -> lease break ordering. None of these fallible operations
                // runs after the filesystem open or truncate side effect.
                if (flags as u32) & O_PATH == 0 {
                    crate::file::fanotify::permission_check_with_actor(
                        candidate,
                        candidate,
                        crate::file::fanotify::FAN_OPEN_PERM,
                        candidate.is_dir(),
                        false,
                        security.fanotify_actor(),
                    )?;
                }
                let lease_admission = lease::admit_open(candidate, flags)?;
                let late_write_open = if write_open.is_none() {
                    Some(ExecutableWriteReservation::acquire(
                        candidate,
                        flags as u32,
                    )?)
                } else {
                    None
                };
                Ok((late_write_open, lease_admission))
            },
        )?;
        if write_open.is_none() {
            write_open = late_write_open;
        }
        let mut write_open = write_open.ok_or(AxError::BadState)?;
        // Construct the complete OFD and reserve its exact table publication
        // before a destructive truncate. Once set_len(0) succeeds, only the
        // infallible Pending -> Visible commit remains.
        let description = prepare_open_description(
            result,
            effective_flags as _,
            created,
            write_open.transfer_persistent(),
            lease_admission,
            security.vfs_security(),
            security.controlling_terminal(),
        )?;
        let publication = reservation.prepare_publication(description.clone())?;
        if truncates_regular {
            crate::mm::check_not_active(&loc)?;
            let _swap_mutation = crate::mm::admit_mutation(&loc)?;
            let status = description.io_status_snapshot();
            check_mandatory_fd_truncate_lock(
                &loc,
                0,
                description.flock_owner(),
                status.nonblocking(),
            )?;
            let file = description
                .inner
                .downcast_ref::<File>()
                .ok_or(AxError::BadState)?;
            commit_open_truncate(file, &loc, security.vfs_security())?;
        }
        let fd = publication.commit() as isize;
        Ok(fd)
    })();
    let fd = open_result?;
    // The open/truncate notifications below remain after the full open
    // transaction so a failed open has no synthetic open residue. On the
    // successful path preserve Linux's relative ordering: the open event
    // precedes truncate mutation notifications.
    if (flags as u32) & O_PATH == 0 {
        if let Err(error) = notify_parent(&loc, IN_OPEN) {
            debug!("open parent notification failed: {error}");
        }
        if let Err(error) = notify_exact(&loc, IN_OPEN) {
            debug!("open notification failed: {error}");
        }
    }
    if truncates_regular && let Err(error) = notify_exact(&loc, IN_MODIFY | IN_ATTRIB) {
        debug!("open truncate notification failed: {error}");
    }

    Ok(fd)
}

/// TIOCGPTPEER holds the exact peer inode, so it needs no pathname walk or
/// DAC recheck (Linux dentry_open). All file-open hooks, mount checks and OFD
/// publication still use the ordinary open transaction.
pub(crate) fn open_pty_peer(
    context: &crate::file::IoctlContext,
    loc: Location,
    flags: u32,
) -> AxResult<usize> {
    let thread = context.caller_task().as_thread();
    let snapshot = thread.namespace_credential_fs_snapshot();
    let security = OpenPathSecurityContext::with_execution_actor(
        context.caller_cred().clone(),
        snapshot.fs_context.lock().umask(),
        snapshot.mount_topology,
        snapshot.landlock_domain,
        snapshot.controlling_terminal,
        crate::file::fanotify::FanotifyEventActor::current(),
    );
    let limit = context.caller_process().rlim.read()[RLIMIT_NOFILE].current as usize;
    let files = OpenFdSnapshot::new(context.files().clone(), limit);
    // dentry_open ignores creation/truncation requests: the exact peer already
    // exists and is a character device. Keep descriptor/status flags intact.
    let flags = flags & !(O_CREAT | O_EXCL | O_TRUNC);
    open_resolved_location_with_policy_inner(
        FsPath::new(b"pty-peer"),
        loc,
        false,
        flags as i32,
        0,
        &security,
        OpenFdAllocation::Deferred(&files),
        false,
    )
    .map(|fd| fd as usize)
}

/// Open or create a file.
/// fd: file descriptor
/// filename: file path to be opened or created
/// flags: open flags
/// mode: see man 7 inode
/// return new file descriptor if succeed, or return -1.
pub(crate) fn openat_inner(
    dirfd: c_int,
    path: &FsPath,
    flags: i32,
    mode: __kernel_mode_t,
) -> AxResult<isize> {
    let flags = normalize_legacy_open_flags(flags)?;
    openat_with_reservation(dirfd, path, flags, mode, None)
}

fn openat_with_reservation(
    dirfd: c_int,
    path: &FsPath,
    flags: i32,
    mode: __kernel_mode_t,
    reservation: Option<ReservedFd>,
) -> AxResult<isize> {
    let curr = current();
    let thread = curr.as_thread();
    let task_snapshot = thread.namespace_credential_fs_snapshot();
    let retained_dirfd = if !path.is_absolute() && dirfd != AT_FDCWD {
        get_file_description(dirfd).ok()
    } else {
        None
    };
    let path_topology = if !path.is_absolute() && dirfd != AT_FDCWD {
        retained_dirfd
            .as_ref()
            .and_then(|description| description.vfs_mount_topology())
            .unwrap_or_else(|| task_snapshot.mount_topology.clone())
    } else {
        task_snapshot.mount_topology.clone()
    };
    let mut security = OpenPathSecurityContext::with_execution_actor(
        task_snapshot.credential,
        task_snapshot.fs_context.lock().umask(),
        path_topology,
        task_snapshot.landlock_domain,
        task_snapshot.controlling_terminal,
        crate::file::fanotify::FanotifyEventActor::current(),
    );
    if let Some(description) = retained_dirfd.as_ref() {
        security.vfs = security
            .vfs
            .clone()
            .with_descriptor_mount_authority(description)?;
    }
    // Named/anonymous creation is a specialized VFS+FD transaction: the FD
    // slot stays private until open construction succeeds, and the namespace
    // guard keeps writable-mount admission stable through inode publication.
    let _mount_namespace =
        open_requires_namespace_operation(flags as u32, 0).then(crate::mounts::namespace_operation);
    let snapshot;
    let fd_allocation = match reservation {
        Some(reservation) => OpenFdAllocation::Reserved(reservation),
        None => {
            snapshot = current_open_fd_snapshot();
            OpenFdAllocation::Deferred(&snapshot)
        }
    };
    let mut policy = Openat2PathwalkPolicy::legacy()?;
    if path.as_bytes().is_empty() && flags as u32 & O_EMPTYPATH != 0 {
        let target = empty_open_location(
            &thread.fd_table(),
            &task_snapshot.fs_snapshot,
            dirfd,
            retained_dirfd.as_ref(),
        )?;
        return open_empty_location(target, flags, mode, &security, fd_allocation, &mut policy);
    }
    crate::file::fs::with_path_fs_at_description(dirfd, path, retained_dirfd.as_ref(), |fs| {
        if (flags as u32 & O_TMPFILE) == O_TMPFILE {
            open_tmpfile_in_fs(fs, path, flags, mode, &security, fd_allocation, &mut policy)
        } else {
            open_in_fs_with_policy(fs, path, flags, mode, &security, fd_allocation, &mut policy)
        }
    })
}

fn open_empty_location<P: PathwalkPolicy + ?Sized>(
    target: Location,
    flags: i32,
    mode: __kernel_mode_t,
    security: &OpenPathSecurityContext,
    fd_allocation: OpenFdAllocation<'_>,
    policy: &mut P,
) -> AxResult<isize> {
    let path = FsPath::new(b"");
    if (flags as u32 & O_TMPFILE) == O_TMPFILE {
        target.check_is_dir()?;
        open_tmpfile_in_fs(
            &mut FsContext::new(target),
            path,
            flags,
            mode,
            security,
            fd_allocation,
            policy,
        )
    } else {
        open_resolved_location_with_policy(
            path,
            target,
            false,
            flags,
            mode,
            security,
            fd_allocation,
        )
    }
}

fn open_tmpfile_in_fs<P: PathwalkPolicy + ?Sized>(
    fs: &mut FsContext,
    path: &FsPath,
    flags: i32,
    mode: __kernel_mode_t,
    security: &OpenPathSecurityContext,
    fd_allocation: OpenFdAllocation<'_>,
    policy: &mut P,
) -> AxResult<isize> {
    if (flags as u32 & O_ACCMODE) == O_RDONLY {
        return Err(AxError::InvalidInput);
    }

    validate_pathname(path)?;
    if path.as_bytes().is_empty() && flags as u32 & O_EMPTYPATH == 0 {
        return Err(AxError::NotFound);
    }
    let credentials = security.credentials();
    let reservation = fd_allocation.into_reservation(flags)?;
    let dir_loc = if path.as_bytes().is_empty() {
        Ok(fs.current_dir().clone())
    } else if flags as u32 & O_NOFOLLOW != 0 {
        fs.resolve_no_follow_with_policy(
            path,
            &mut |dir| {
                check_pathwalk_search_permission_with_vfs_security(dir, security.vfs_security())
            },
            policy,
        )
    } else {
        fs.resolve_with_policy(
            path,
            &mut |dir| {
                check_pathwalk_search_permission_with_vfs_security(dir, security.vfs_security())
            },
            policy,
        )
    }?;
    dir_loc.check_is_dir()?;
    check_create_permissions_with_vfs_security(&dir_loc, security.vfs_security())?;

    let parent_meta = dir_loc.metadata()?;
    let requested_mode = NodePermission::from_bits_truncate(mode as u16);
    let (mut final_mode, owner) = initial_named_create_owner_mode_with_security_at(
        &dir_loc,
        &parent_meta,
        security.vfs_security(),
        NodeType::RegularFile,
        requested_mode,
        security.umask,
    )?;
    if let Some(default_mode) = crate::file::posix_acl::initial_mode(&dir_loc, requested_mode)? {
        final_mode = NodePermission::from_bits_truncate(
            (final_mode.bits() & !0o777) | (default_mode.bits() & 0o777),
        );
    }
    let (project_id, project_inherit) = inode_flags::prepare_inherited_project_id(&dir_loc, false)?;
    let (access_acl, default_acl) = crate::file::posix_acl::prepare_inherited_default(
        &dir_loc,
        NodeType::RegularFile,
        final_mode,
    )?;

    let open_flags = flags as u32 & !(O_TMPFILE | O_DIRECTORY | O_EXCL);
    let options = flags_to_options(
        open_flags as i32,
        final_mode.bits() as __kernel_mode_t,
        owner,
    );
    let loc = options.create_anonymous_location(
        &dir_loc,
        flags as u32 & O_EXCL == 0,
        PreparedInitialAttributes {
            project_id,
            project_inherit,
            access_acl,
            default_acl,
        },
    )?;
    let file_open_operation =
        file_open_operation(open_flags, true, true)?.ok_or(AxError::InvalidInput)?;
    let mut write_open = if open_has_data_write(open_flags) {
        Some(ExecutableWriteReservation::acquire(&loc, open_flags)?)
    } else {
        None
    };
    let (result, (late_write_open, lease_admission)) = open_loc_after_admission(
        &options,
        loc.clone(),
        |candidate| {
            authorize_file_open(
                candidate,
                security.actor(),
                credentials,
                security.filesystem_owner_user_ns(),
                file_open_operation,
            )
        },
        |candidate| {
            crate::file::fanotify::permission_check_with_actor(
                candidate,
                candidate,
                crate::file::fanotify::FAN_OPEN_PERM,
                false,
                false,
                security.fanotify_actor(),
            )?;
            let lease_admission = lease::admit_open(candidate, open_flags as i32)?;
            let late_write_open = if write_open.is_none() {
                Some(ExecutableWriteReservation::acquire(candidate, open_flags)?)
            } else {
                None
            };
            Ok((late_write_open, lease_admission))
        },
    )?;
    if write_open.is_none() {
        write_open = late_write_open;
    }
    let mut write_open = write_open.ok_or(AxError::BadState)?;
    let fd = publish_reserved_open(
        result,
        open_flags,
        reservation,
        write_open.transfer_persistent(),
        lease_admission,
        security.vfs_security(),
        security.controlling_terminal(),
    )?;
    if let Err(error) = notify_exact(&loc, IN_OPEN) {
        debug!("tmpfile open notification failed: {error}");
    }
    Ok(fd as isize)
}

pub fn sys_openat(
    capability: UserMemoryCapability,
    dirfd: c_int,
    path: *const c_char,
    flags: i32,
    mode: __kernel_mode_t,
) -> AxResult<isize> {
    // Native x86_64 open/openat force this bit before O_PATH normalization.
    let flags = normalize_legacy_open_flags(flags | O_LARGEFILE as i32)?;
    let filename = load_open_filename(&capability, path, flags);
    let (path, reservation) = reserve_open_filename(&current_open_fd_snapshot(), filename, flags)?;
    openat_with_reservation(dirfd, &path, flags, mode, Some(reservation))
}

// Linux implements creat(2) as openat(AT_FDCWD, path,
// O_CREAT|O_WRONLY|O_TRUNC|O_LARGEFILE, mode) when the native architecture
// uses 64-bit off_t.  Keep the kernel-visible O_LARGEFILE bit even though
// glibc exposes it as zero to x86_64 applications.
#[cfg(target_arch = "x86_64")]
const CREAT_OPEN_FLAGS: i32 = (O_CREAT | O_WRONLY | O_TRUNC | O_LARGEFILE) as i32;

#[cfg(target_arch = "x86_64")]
pub fn sys_creat(
    capability: UserMemoryCapability,
    path: *const c_char,
    mode: __kernel_mode_t,
) -> AxResult<isize> {
    sys_openat(capability, AT_FDCWD as _, path, CREAT_OPEN_FLAGS, mode)
}

pub fn sys_openat2(
    capability: UserMemoryCapability,
    dirfd: c_int,
    path: *const c_char,
    how_ptr: *const u8,
    size: usize,
) -> AxResult<isize> {
    let (how, flags) = copy_openat2_how(&capability, how_ptr, size)?;
    // fs/open.c:1413-1415: O_LARGEFILE is only added for a non-O_PATH
    // openat2 and only by the syscall entry, not by do_sys_openat2 itself.
    let flags = if how.flags & O_PATH as u64 == 0 {
        flags | O_LARGEFILE as i32
    } else {
        flags
    };
    let filename = load_open_filename(&capability, path, flags);
    let fd_snapshot = current_open_fd_snapshot();
    let (path, reservation) = reserve_open_filename(&fd_snapshot, filename, flags)?;
    let task_snapshot = current().as_thread().namespace_credential_fs_snapshot();
    openat2_copied(
        &fd_snapshot,
        OpenFdAllocation::Reserved(reservation),
        &task_snapshot,
        dirfd,
        None,
        crate::file::fanotify::FanotifyEventActor::current(),
        path,
        how,
        flags,
    )
}

/// Performs the complete OPENAT2 user ABI copy/validation phase.  io_uring
/// calls this while admitting an SQE and retains only the returned owned path
/// and validated structure for a later worker.
pub(crate) fn copy_openat2_input(
    capability: &UserMemoryCapability,
    path: *const c_char,
    how_ptr: *const u8,
    size: usize,
) -> AxResult<(FsPathBuf, open_how, i32)> {
    let (how, flags) = copy_openat2_how(capability, how_ptr, size)?;
    let path = load_user_path(capability, path)?;
    Ok((path, how, flags))
}

fn copy_openat2_how(
    capability: &UserMemoryCapability,
    how_ptr: *const u8,
    size: usize,
) -> AxResult<(open_how, i32)> {
    if size < OPENAT2_HOW_SIZE {
        return Err(AxError::InvalidInput);
    }
    if size > 4096 {
        return Err(AxError::from(LinuxError::E2BIG));
    }
    let mut raw = [0u8; 4096];
    let how_addr = how_ptr as usize;
    // include/linux/uaccess.h:392-415 copy_struct_from_user() validates the
    // zeroed tail through check_zeroed_user() BEFORE copying the
    // interoperable head, so a non-zero tail reports E2BIG even when the
    // head is unreadable and a faulting tail reports EFAULT.
    if size > OPENAT2_HOW_SIZE {
        let tail_addr = how_addr
            .checked_add(OPENAT2_HOW_SIZE)
            .ok_or(LinuxError::EFAULT)?;
        capability
            .read_into(tail_addr as *const u8, &mut raw[OPENAT2_HOW_SIZE..size])
            .map_err(map_usercopy_error)?;
        if raw[OPENAT2_HOW_SIZE..size].iter().any(|&byte| byte != 0) {
            return Err(AxError::from(LinuxError::E2BIG));
        }
    }
    capability
        .read_into(how_addr as *const u8, &mut raw[..OPENAT2_HOW_SIZE])
        .map_err(map_usercopy_error)?;
    let how: open_how = tk_linux_usercopy::abi_read_unaligned(&raw[..OPENAT2_HOW_SIZE]);
    let flags = validate_openat2_how(&how)? as i32;
    let resolve_cached = how.resolve & RESOLVE_CACHED as u64 != 0;
    if resolve_cached && flags as u32 & (O_TRUNC | O_CREAT | __O_TMPFILE) != 0 {
        return Err(AxError::from(LinuxError::EAGAIN));
    }

    Ok((how, flags))
}

/// Checks pathname properties which precede dirfd resolution in Linux's
/// openat2 ordering.  io_uring runs this after copying the ABI input but
/// before retaining a dirfd, so its admission errors match the syscall path.
pub(crate) fn validate_openat2_copied_path(path: &FsPath, how: &open_how) -> AxResult {
    // fs/namei.c:202-206: a zero-length name is only admissible when
    // O_EMPTYPATH raised LOOKUP_EMPTY (fs/open.c:1283-1284).
    if path.as_bytes().is_empty() && how.flags & O_EMPTYPATH as u64 == 0 {
        return Err(AxError::NotFound);
    }
    if how.resolve & RESOLVE_BENEATH as u64 != 0 && path.is_absolute() {
        return Err(AxError::from(LinuxError::EXDEV));
    }
    Ok(())
}

/// Copied-input open core. Every authority affecting pathwalk is explicit so
/// an io_uring worker never samples its own task state.
pub(crate) fn openat2_copied_with_snapshot(
    fd_snapshot: &OpenFdSnapshot,
    task_snapshot: &crate::task::NamespaceCredentialFsSnapshot,
    dirfd: c_int,
    retained_dirfd: Option<&Arc<FileDescription>>,
    fanotify_actor: crate::file::fanotify::FanotifyEventActor,
    path: FsPathBuf,
    how: open_how,
    flags: i32,
) -> AxResult<isize> {
    openat2_copied(
        fd_snapshot,
        OpenFdAllocation::Deferred(fd_snapshot),
        task_snapshot,
        dirfd,
        retained_dirfd,
        fanotify_actor,
        path,
        how,
        flags,
    )
}

fn openat2_copied(
    fd_snapshot: &OpenFdSnapshot,
    fd_allocation: OpenFdAllocation<'_>,
    task_snapshot: &crate::task::NamespaceCredentialFsSnapshot,
    dirfd: c_int,
    retained_dirfd: Option<&Arc<FileDescription>>,
    fanotify_actor: crate::file::fanotify::FanotifyEventActor,
    path: FsPathBuf,
    how: open_how,
    flags: i32,
) -> AxResult<isize> {
    validate_openat2_copied_path(&path, &how)?;
    // RESOLVE_CACHED is a restriction on *how* the walk may complete, not a
    // request to fail unconditionally.  `FsContext` resolves from the live
    // dentry/inode topology and its normal component walk is therefore the
    // cache-hit path.  Operations which would require namespace mutation
    // (creation, truncation, tmpfile) were rejected above with EAGAIN.  Keep
    // the flag in the Linux policy below so a walker which has to restart or
    // follow a non-cached topology edge returns RetryWithoutCached/EAGAIN.
    let path_topology = if !path.is_absolute() && dirfd != AT_FDCWD {
        retained_dirfd
            .cloned()
            .or_else(|| fd_snapshot.files().get_description(dirfd).ok())
            .and_then(|description| description.vfs_mount_topology())
            .unwrap_or_else(|| task_snapshot.mount_topology.clone())
    } else {
        task_snapshot.mount_topology.clone()
    };
    let mut security = OpenPathSecurityContext::with_execution_actor(
        task_snapshot.credential.clone(),
        task_snapshot.fs_snapshot.umask(),
        path_topology,
        task_snapshot.landlock_domain.clone(),
        task_snapshot.controlling_terminal.clone(),
        fanotify_actor,
    );
    if (!path.is_absolute() || how.resolve & RESOLVE_IN_ROOT as u64 != 0)
        && let Some(description) = retained_dirfd
    {
        security.vfs = security.vfs.with_descriptor_mount_authority(description)?;
    }
    // Use one guard for both scoped pathwalk and creation. Combining the
    // predicates before acquisition avoids recursively locking the non-
    // reentrant namespace mutex when openat2 requests both.
    let mount_namespace = open_requires_namespace_operation(flags as u32, how.resolve)
        .then(crate::mounts::namespace_operation);
    if path.as_bytes().is_empty() {
        let target = empty_open_location(
            fd_snapshot.files(), &task_snapshot.fs_snapshot, dirfd, retained_dirfd,
        )?;
        let mut policy = Openat2PathwalkPolicy::from_parts(
            Openat2Policy::new(ResolveFlags::from_bits(how.resolve).map_err(|_| AxError::InvalidInput)?),
            PathLimits::LINUX_DEFAULT,
        )?;
        return open_empty_location(target, flags, how.mode as __kernel_mode_t,
            &security, fd_allocation, &mut policy);
    }
    let mut fs = openat2_context(
        fd_snapshot.files(),
        &task_snapshot.fs_snapshot,
        dirfd,
        retained_dirfd,
        &path,
        how.resolve,
    )?;
    let context = LinuxPathContext::new(
        security,
        mount_namespace,
        fs.root_dir().clone(),
        fs.current_dir().clone(),
        how.resolve,
        (),
        PathLimits::LINUX_DEFAULT,
    )
    .map_err(|error| match error {
        PathContextError::Resolve(_) | PathContextError::Limits(_) => AxError::InvalidInput,
        _ => AxError::InvalidInput,
    })?;
    let mut policy =
        Openat2PathwalkPolicy::from_parts(*context.resolve_policy(), context.limits())?;
    if (flags as u32 & O_TMPFILE) == O_TMPFILE {
        open_tmpfile_in_fs(
            &mut fs,
            &path,
            flags,
            how.mode as __kernel_mode_t,
            context.credentials(),
            fd_allocation,
            &mut policy,
        )
    } else {
        open_in_fs_with_policy(
            &mut fs,
            &path,
            flags,
            how.mode as __kernel_mode_t,
            context.credentials(),
            fd_allocation,
            &mut policy,
        )
    }
}

/// Open a file by `filename` and insert it into the file descriptor table.
///
/// Return its index in the file table (`fd`). Return `EMFILE` if it already
/// has the maximum number of files open.
#[cfg(target_arch = "x86_64")]
pub fn sys_open(
    capability: UserMemoryCapability,
    path: *const c_char,
    flags: i32,
    mode: __kernel_mode_t,
) -> AxResult<isize> {
    sys_openat(capability, AT_FDCWD as _, path, flags, mode)
}

pub fn sys_close(fd: c_int) -> AxResult<isize> {
    debug!("sys_close <= {fd}");
    close_file_like(fd)?;
    wait_current_close_notifications();
    Ok(0)
}

bitflags! {
    #[derive(Debug, Clone, Copy)]
    struct CloseRangeFlags: u32 {
        const UNSHARE = 1 << 1;
        const CLOEXEC = 1 << 2;
    }
}

pub fn sys_close_range(first: u32, last: u32, flags: u32) -> AxResult<isize> {
    let flags = CloseRangeFlags::from_bits(flags).ok_or(AxError::InvalidInput)?;
    if last < first {
        return Err(AxError::InvalidInput);
    }
    debug!("sys_close_range <= fds: [{first}, {last}], flags: {flags:?}");
    let curr = current();
    let thread = curr.as_thread();
    let private = if flags.contains(CloseRangeFlags::UNSHARE) {
        thread.try_clone_fd_table_if_shared()?
    } else {
        None
    };
    let table = private.as_ref().map_or_else(|| thread.fd_table(), |slot| slot.files().clone());
    let cloexec = flags.contains(CloseRangeFlags::CLOEXEC);
    if cloexec {
        table.mark_cloexec_range(first, last);
    } else {
        table.close_range(first, last);
    }
    // No observer should see the new private table before the operation
    // finishes. This also keeps shared-table peers entirely out of the close.
    if let Some(private) = private {
        drop(thread.replace_fd_table(private));
    }
    if !cloexec {
        wait_current_close_notifications();
    }

    Ok(0)
}

fn dup_fd(old_fd: c_int, cloexec: bool) -> AxResult<isize> {
    let description = get_file_description(old_fd)?;
    dup_fd_at_least(description, 0, cloexec)
}

fn dup_fd_at_least(
    description: Arc<crate::file::FileDescription>,
    min_fd: c_int,
    cloexec: bool,
) -> AxResult<isize> {
    if min_fd < 0 {
        return Err(AxError::InvalidInput);
    }

    let max_nofile = current().as_thread().proc_data.rlim.read()[RLIMIT_NOFILE].current as usize;
    let min_fd = min_fd as usize;
    if min_fd >= max_nofile {
        return Err(AxError::InvalidInput);
    }

    let upper_bound = max_nofile.min(AX_FILE_LIMIT);
    current_fd_table()
        .add_at_least(description, min_fd, upper_bound, cloexec)
        .map(|fd| fd as isize)
}

fn validate_flock(lock: &flock64) -> AxResult<()> {
    match lock.l_whence as i32 {
        0..=2 => Ok(()),
        _ => Err(AxError::InvalidInput),
    }
}

fn read_user_flock64(
    capability: &UserMemoryCapability,
    address: usize,
) -> AxResult<(flock64, [u8; size_of::<flock64>()])> {
    let mut raw = [0u8; size_of::<flock64>()];
    capability
        .read_into(address as *const u8, &mut raw)
        .map_err(map_usercopy_error)?;
    let lock: flock64 = tk_linux_usercopy::abi_read_unaligned(&raw);
    Ok((lock, raw))
}

fn flock64_bytes(
    lock: &flock64,
    mut raw: [u8; size_of::<flock64>()],
) -> [u8; size_of::<flock64>()] {
    let type_offset = core::mem::offset_of!(flock64, l_type);
    raw[type_offset..type_offset + size_of_val(&lock.l_type)]
        .copy_from_slice(&lock.l_type.to_ne_bytes());
    let whence_offset = core::mem::offset_of!(flock64, l_whence);
    raw[whence_offset..whence_offset + size_of_val(&lock.l_whence)]
        .copy_from_slice(&lock.l_whence.to_ne_bytes());
    let start_offset = core::mem::offset_of!(flock64, l_start);
    raw[start_offset..start_offset + size_of_val(&lock.l_start)]
        .copy_from_slice(&lock.l_start.to_ne_bytes());
    let len_offset = core::mem::offset_of!(flock64, l_len);
    raw[len_offset..len_offset + size_of_val(&lock.l_len)]
        .copy_from_slice(&lock.l_len.to_ne_bytes());
    let pid_offset = core::mem::offset_of!(flock64, l_pid);
    raw[pid_offset..pid_offset + size_of_val(&lock.l_pid)]
        .copy_from_slice(&lock.l_pid.to_ne_bytes());
    raw
}

fn f_owner_ex_bytes(owner: &f_owner_ex) -> [u8; size_of::<f_owner_ex>()] {
    let mut raw = [0u8; size_of::<f_owner_ex>()];
    let type_offset = core::mem::offset_of!(f_owner_ex, type_);
    raw[type_offset..type_offset + size_of_val(&owner.type_)]
        .copy_from_slice(&owner.type_.to_ne_bytes());
    let pid_offset = core::mem::offset_of!(f_owner_ex, pid);
    raw[pid_offset..pid_offset + size_of_val(&owner.pid)].copy_from_slice(&owner.pid.to_ne_bytes());
    raw
}

fn validate_getlk_type(lock: &flock64) -> AxResult<()> {
    match lock.l_type {
        ty if ty == F_RDLCK as i16 || ty == F_WRLCK as i16 => Ok(()),
        _ => Err(AxError::InvalidInput),
    }
}

fn validate_ofd_lock_pid(lock: &flock64) -> AxResult<()> {
    if lock.l_pid != 0 {
        return Err(AxError::InvalidInput);
    }
    Ok(())
}

fn validate_record_lock_access(
    description: &crate::file::FileDescription,
    lock: &flock64,
) -> AxResult<()> {
    let flags = description.status_flags();
    if record_lock_access_allowed(flags, lock.l_type) {
        Ok(())
    } else {
        Err(AxError::BadFileDescriptor)
    }
}

fn record_lock_access_allowed(flags: u32, lock_type: i16) -> bool {
    if flags & O_PATH != 0 {
        return lock_type != F_RDLCK as i16 && lock_type != F_WRLCK as i16;
    }
    match lock_type {
        ty if ty == F_RDLCK as i16 => {
            matches!(flags & O_ACCMODE, O_RDONLY | O_RDWR)
        }
        ty if ty == F_WRLCK as i16 => {
            matches!(flags & O_ACCMODE, O_WRONLY | O_RDWR)
        }
        _ => true,
    }
}

fn record_lock_current_offset(
    description: &crate::file::FileDescription,
    lock: &flock64,
) -> AxResult<u64> {
    if lock.l_whence as u32 != SEEK_CUR {
        return Ok(0);
    }

    let Some(file) = description.inner.as_ref().downcast_ref::<File>() else {
        return Ok(0);
    };
    let mut inner = file.inner();
    inner.seek(SeekFrom::Current(0))
}

pub fn sys_dup(old_fd: c_int) -> AxResult<isize> {
    debug!("sys_dup <= {old_fd}");
    dup_fd(old_fd, false)
}

#[cfg(target_arch = "x86_64")]
pub fn sys_dup2(old_fd: c_int, new_fd: c_int) -> AxResult<isize> {
    if old_fd == new_fd {
        get_file_like(new_fd)?;
        return Ok(new_fd as _);
    }
    sys_dup3(old_fd, new_fd, 0)
}

bitflags::bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Dup3Flags: c_int {
        const O_CLOEXEC = O_CLOEXEC as _; // Close on exec
    }
}

pub fn sys_dup3(old_fd: c_int, new_fd: c_int, flags: c_int) -> AxResult<isize> {
    let flags = Dup3Flags::from_bits(flags).ok_or(AxError::InvalidInput)?;
    debug!("sys_dup3 <= old_fd: {old_fd}, new_fd: {new_fd}, flags: {flags:?}");

    if old_fd == new_fd {
        return Err(AxError::InvalidInput);
    }

    let max_nofile = current().as_thread().proc_data.rlim.read()[RLIMIT_NOFILE].current as usize;
    if new_fd < 0 || new_fd as usize >= max_nofile.min(AX_FILE_LIMIT) {
        return Err(AxError::BadFileDescriptor);
    }
    drop(current_fd_table().dup_replace(old_fd, new_fd, flags.contains(Dup3Flags::O_CLOEXEC))?);
    wait_current_close_notifications();

    Ok(new_fd as _)
}

pub fn sys_fcntl(
    capability: UserMemoryCapability,
    fd: c_int,
    cmd: c_int,
    arg: usize,
) -> AxResult<isize> {
    debug!("sys_fcntl <= fd: {fd} cmd: {cmd} arg: {arg}");
    let cmd = cmd as u32;

    if !fcntl_allowed_on_path_fd(cmd) {
        let description = get_file_description(fd)?;
        if description.status_flags() & O_PATH != 0 {
            return Err(AxError::BadFileDescriptor);
        }
    }

    match cmd {
        F_DUPFD => {
            let description = get_file_description(fd)?;
            dup_fd_at_least(description, arg as c_int, false)
        }
        F_DUPFD_CLOEXEC => {
            let description = get_file_description(fd)?;
            dup_fd_at_least(description, arg as c_int, true)
        }
        F_DUPFD_QUERY => {
            let description = get_file_description(fd)?;
            let peer = get_file_description(arg as c_int)?;
            Ok(Arc::ptr_eq(&description, &peer) as isize)
        }
        F_CREATED_QUERY => {
            let description = get_file_description(fd)?;
            Ok(description.created_by_open() as isize)
        }
        F_SETLK | F_SETLKW | F_OFD_SETLK | F_OFD_SETLKW => {
            let description = get_file_description(fd)?;
            let stat = description.inner.stat()?;
            let (lock, _) = read_user_flock64(&capability, arg)?;
            validate_flock(&lock)?;
            if matches!(cmd, F_OFD_SETLK | F_OFD_SETLKW) {
                validate_ofd_lock_pid(&lock)?;
            }
            validate_record_lock_access(&description, &lock)?;
            let current_offset = record_lock_current_offset(&description, &lock)?;
            let owner = match cmd {
                F_OFD_SETLK | F_OFD_SETLKW => RecordLockOwner::Ofd(description.flock_owner()),
                _ => RecordLockOwner::Posix(current_fd_table().id()),
            };
            flock::set_record_lock(
                (stat.dev, stat.ino),
                owner,
                current().as_thread().proc_data.proc.pid(),
                stat.size,
                current_offset,
                &lock,
                matches!(cmd, F_SETLKW | F_OFD_SETLKW),
            )?;
            Ok(0)
        }
        F_GETLK | F_OFD_GETLK => {
            let description = get_file_description(fd)?;
            let stat = description.inner.stat()?;
            let (mut lock, original) = read_user_flock64(&capability, arg)?;
            validate_flock(&lock)?;
            validate_getlk_type(&lock)?;
            if cmd == F_OFD_GETLK {
                validate_ofd_lock_pid(&lock)?;
            }
            let current_offset = record_lock_current_offset(&description, &lock)?;
            let owner = if cmd == F_OFD_GETLK {
                RecordLockOwner::Ofd(description.flock_owner())
            } else {
                RecordLockOwner::Posix(current_fd_table().id())
            };
            flock::get_record_lock(
                (stat.dev, stat.ino),
                owner,
                stat.size,
                current_offset,
                &mut lock,
            )?;
            let result = flock64_bytes(&lock, original);
            capability
                .write_bytes(arg, &result)
                .map_err(map_usercopy_error)?;
            Ok(0)
        }
        F_SETLEASE => {
            let file = File::from_fd(fd)?;
            lease::set_lease(file.as_ref(), file.open_file_description_key(), arg as i32)?;
            Ok(0)
        }
        F_GETLEASE => {
            let file = File::from_fd(fd)?;
            Ok(lease::get_lease(file.as_ref()) as isize)
        }
        F_SETOWN => {
            let description = get_file_description(fd)?;
            let owner = arg as c_int;
            let (kind, visible_pid) = if owner < 0 {
                (
                    AsyncIoOwnerType::Pgrp,
                    owner.checked_neg().ok_or(AxError::InvalidInput)? as u32,
                )
            } else {
                (AsyncIoOwnerType::Pid, owner as u32)
            };
            let namespace = current().as_thread().pid_ns();
            let owner = AsyncIoOwner::from_visible_pid(&namespace, kind, visible_pid)?;
            description.set_async_io_owner(owner);
            sync_async_io_to_file_flags(&description, fd, description.io_status_snapshot().raw());
            Ok(0)
        }
        F_GETOWN => {
            let description = get_file_description(fd)?;
            let owner = description.async_io_state().owner;
            let namespace = current().as_thread().pid_ns();
            let pid = owner.visible_pid(&namespace) as isize;
            Ok(match owner.owner_type() {
                AsyncIoOwnerType::Tid | AsyncIoOwnerType::Pid => pid,
                AsyncIoOwnerType::Pgrp => -pid,
            })
        }
        F_SETOWN_EX => {
            let description = get_file_description(fd)?;
            let owner = capability
                .read_abi_value(arg as *const f_owner_ex)
                .map_err(map_usercopy_error)?;
            let kind = match owner.type_ as u32 {
                F_OWNER_TID => AsyncIoOwnerType::Tid,
                F_OWNER_PID => AsyncIoOwnerType::Pid,
                F_OWNER_PGRP => AsyncIoOwnerType::Pgrp,
                _ => return Err(AxError::InvalidInput),
            };
            let visible_pid = u32::try_from(owner.pid).map_err(|_| AxError::NoSuchProcess)?;
            let namespace = current().as_thread().pid_ns();
            let owner = AsyncIoOwner::from_visible_pid(&namespace, kind, visible_pid)?;
            description.set_async_io_owner(owner);
            sync_async_io_to_file_flags(&description, fd, description.io_status_snapshot().raw());
            Ok(0)
        }
        F_GETOWN_EX => {
            let description = get_file_description(fd)?;
            let state_owner = description.async_io_state().owner;
            let namespace = current().as_thread().pid_ns();
            let owner = f_owner_ex {
                type_: match state_owner.owner_type() {
                    AsyncIoOwnerType::Tid => F_OWNER_TID as _,
                    AsyncIoOwnerType::Pid => F_OWNER_PID as _,
                    AsyncIoOwnerType::Pgrp => F_OWNER_PGRP as _,
                },
                pid: state_owner.visible_pid(&namespace) as _,
            };
            let owner_bytes = f_owner_ex_bytes(&owner);
            capability
                .write_bytes(arg, &owner_bytes)
                .map_err(map_usercopy_error)?;
            Ok(0)
        }
        F_SETSIG => {
            let description = get_file_description(fd)?;
            description.set_async_io_signal(validate_async_signal(arg as c_int)?);
            sync_async_io_to_file_flags(&description, fd, description.io_status_snapshot().raw());
            Ok(0)
        }
        F_GETSIG => {
            let description = get_file_description(fd)?;
            Ok(description.async_io_state().signal as isize)
        }
        F_GET_RW_HINT => {
            let description = get_file_description(fd)?;
            write_rw_hint(&capability, arg, description.rw_hint())?;
            Ok(0)
        }
        F_SET_RW_HINT => {
            let description = get_file_description(fd)?;
            let hint = read_rw_hint(&capability, arg)?;
            validate_rw_hint(hint)?;
            description.set_rw_hint(hint);
            Ok(0)
        }
        F_GET_FILE_RW_HINT => {
            let description = get_file_description(fd)?;
            let key = file_rw_hint_key(&description)?;
            let hint = FILE_RW_HINTS.lock().get(&key).copied().unwrap_or(0);
            write_rw_hint(&capability, arg, hint)?;
            Ok(0)
        }
        F_SET_FILE_RW_HINT => {
            let description = get_file_description(fd)?;
            let hint = read_rw_hint(&capability, arg)?;
            validate_rw_hint(hint)?;
            let key = file_rw_hint_key(&description)?;
            FILE_RW_HINTS.lock().insert(key, hint);
            Ok(0)
        }
        F_NOTIFY => {
            let raw_mask = dnotify::mask_from_fcntl_arg(arg);
            let description = get_file_description(fd)?;
            let expected = description.id();
            if dnotify::is_remove_mask(raw_mask) {
                let detached = current_fd_table().with_same_description(
                    fd,
                    expected,
                    |table, _, description| Ok(dnotify::detach_watch(table, description.id())),
                )?;
                drop(detached);
                return Ok(0);
            }

            let loc = if let Some(file) = description.inner.downcast_ref::<File>() {
                file.inner().location().clone()
            } else if let Some(dir) = description.inner.downcast_ref::<Directory>() {
                dir.inner().clone()
            } else {
                return Err(AxError::NotADirectory);
            };
            if !loc.is_dir() {
                return Err(AxError::NotADirectory);
            }
            let watch = WatchKey::from_location(&loc)?;
            let mask = dnotify::converted_mask(raw_mask);
            current_fd_table().prepare_dnotify_cleanup()?;
            current_fd_table().with_same_description(fd, expected, |table, fd, description| {
                dnotify::set_watch(table, fd, description, watch, mask)
            })?;
            Ok(0)
        }
        F_SETFL => {
            let description = get_file_description(fd)?;
            let status = description.io_status_snapshot();
            let arg = arg as u32;
            // `S_ISFIFO(inode->i_mode)` in fs/fcntl.c:setfl() covers both
            // anonymous pipes and named FIFOs, because Linux builds both on a
            // `S_IFIFO` inode.
            let is_fifo = PipeEndpoint::from_file(&*description.inner).is_some();
            // `FMODE_CAN_ODIRECT` is granted by `do_dentry_open()` either
            // from the file's own `->open` (e.g. `ext4_file_open()`,
            // fs/ext4/file.c:937) or from `f_mapping->a_ops->direct_IO`
            // (fs/open.c:961-962), so a descriptor backed by a real filesystem
            // inode has it while a pseudo object does not.  `fifo_open()`
            // (fs/pipe.c) grants neither, which is why `open(2)` of a FIFO
            // with O_DIRECT is the one O_DIRECT-on-pipe case that Linux
            // rejects (fs/open.c:966-968).
            let can_odirect = description.inner.vfs_location().is_some();
            // `IS_APPEND(inode)`, from the descriptor's own inode view; this is
            // the same attribute word statx publishes.
            let stat = description.inner.stat()?;
            let append_only = stat.attributes & u64::from(STATX_ATTR_APPEND) != 0;
            // `inode_owner_or_capable(file_mnt_idmap(filp), inode)` against the
            // mount view this exact open file description was created under.
            // The owner comes from the descriptor's inode (`stat(2)` applies
            // the same mount-idmap projection as `i_uid_into_vfsuid()`), not
            // from a VFS location: anonymous objects (eventfd, timerfd,
            // signalfd, epoll, inotify, sockets, ...) keep no location but are
            // still root-owned inodes on Linux, and `setfl()`
            // (fs/fcntl.c:39-54) asks about the inode, so refusing them here
            // denied the whole CAP_FOWNER class a legal `O_NOATIME` set.
            let noatime_owner_or_capable = arg & O_NOATIME != 0
                && inode_flags::owner_or_capable_uid(
                    stat.uid,
                    &VfsSecurityContext::new(current().as_thread().current_cred()),
                    description.vfs_mount_idmap().as_deref(),
                );
            let supports_fasync = description_supports_fasync(&description, status.path_only());
            description.transition_status_flags(
                |old| {
                    // Without ->fasync Linux silently preserves its old bit.
                    let async_flags = if supports_fasync { arg } else { old.raw() } & FASYNC;
                    (old.raw() & !FCNTL_SETFL_MUTABLE_FLAGS)
                        | (arg & tk_linux_fd::SETFL_MASK)
                        | async_flags
                },
                |old, new| {
                    // Authorize the exact transition under the status lock.
                    // A racing clear must not turn an unprivileged retention
                    // of O_NOATIME into an unchecked enable.
                    tk_linux_fd::plan_setfl(
                        arg,
                        old.raw(),
                        append_only,
                        noatime_owner_or_capable,
                        can_odirect,
                        is_fifo,
                    )
                    .map_err(|error| match error {
                        tk_linux_fd::SetFlError::NotPermitted => AxError::OperationNotPermitted,
                        tk_linux_fd::SetFlError::InvalidInput => AxError::InvalidInput,
                    })?;
                    if old.nonblocking() != new.nonblocking() {
                        description.inner.set_nonblocking(new.nonblocking())?;
                    }
                    if supports_fasync {
                        sync_async_io_to_file_flags(&description, fd, new.raw());
                    }
                    Ok(())
                },
            )?;
            Ok(0)
        }
        F_GETFL => {
            let description = get_file_description(fd)?;
            Ok(description.io_status_snapshot().raw() as _)
        }
        F_GETFD => {
            let cloexec = current_fd_table().get_cloexec(fd)?;
            Ok(if cloexec { FD_CLOEXEC as _ } else { 0 })
        }
        F_SETFD => {
            let cloexec = arg & FD_CLOEXEC as usize != 0;
            current_fd_table().set_cloexec(fd, cloexec)?;
            Ok(0)
        }
        F_GETPIPE_SZ => {
            let file = get_file_like(fd)?;
            let pipe = PipeEndpoint::from_file(&*file).ok_or(AxError::BadFileDescriptor)?;
            Ok(pipe.capacity() as _)
        }
        F_SETPIPE_SZ => {
            let file = get_file_like(fd)?;
            let pipe = PipeEndpoint::from_file(&*file).ok_or(AxError::BadFileDescriptor)?;
            Ok(pipe.resize(arg)? as _)
        }
        F_ADD_SEALS => {
            let file = get_typed_file::<File>(fd)?;
            memfd::add_seals(
                file.inner().location(),
                file.inner().flags().contains(FileFlags::WRITE),
                arg as u32,
            )?;
            Ok(0)
        }
        F_GET_SEALS => Ok(memfd::get_seals(get_typed_file::<File>(fd)?.inner().location())? as _),
        _ => Err(AxError::InvalidInput),
    }
}

pub fn sys_flock(fd: c_int, operation: c_int) -> AxResult<isize> {
    debug!("flock <= fd: {fd}, operation: {operation}");

    // Linux ignores the obsolete mandatory-lock bit before decoding or fd lookup.
    if operation & 32 != 0 {
        return Ok(0);
    }
    let locks_data = flock_operation_locks_data(operation)?;
    let description = get_file_description(fd)?;
    let flags = description.status_flags();
    if flags & O_PATH != 0 || (locks_data && flags & O_ACCMODE == O_ACCMODE) {
        return Err(AxError::BadFileDescriptor);
    }
    let stat = description.inner.stat()?;

    crate::file::flock::do_flock((stat.dev, stat.ino), description.flock_owner(), operation)?;
    Ok(0)
}

fn flock_operation_locks_data(operation: c_int) -> AxResult<bool> {
    const LOCK_SH: c_int = 1;
    const LOCK_EX: c_int = 2;
    const LOCK_NB: c_int = 4;
    const LOCK_UN: c_int = 8;

    match operation & !LOCK_NB {
        LOCK_SH | LOCK_EX => Ok(true),
        LOCK_UN => Ok(false),
        _ => Err(AxError::InvalidInput),
    }
}

#[cfg(test)]
mod namespace_operation_tests {
    use core::sync::atomic::{AtomicBool, Ordering};

    use axfs_ng_vfs::{Mountpoint, NodePermission, NodeType};

    use super::*;
    use crate::pseudofs::tmp::MemoryFs;

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn creat_is_the_x86_64_openat_alias() {
        assert_eq!(
            CREAT_OPEN_FLAGS,
            (O_CREAT | O_WRONLY | O_TRUNC | O_LARGEFILE) as i32
        );
        assert_eq!(O_LARGEFILE, 0o100000);
        assert_ne!(open_status_flags(CREAT_OPEN_FLAGS as u32) & O_LARGEFILE, 0);
    }

    #[test]
    fn creative_open_and_scoped_walk_share_one_namespace_lock_domain() {
        assert!(!open_requires_namespace_operation(O_RDONLY, 0));
        assert!(!open_requires_namespace_operation(O_RDONLY | O_APPEND, 0));
        assert!(!open_requires_namespace_operation(O_ACCMODE, 0));
        assert!(open_requires_namespace_operation(O_WRONLY, 0));
        assert!(open_requires_namespace_operation(O_RDWR, 0));
        assert!(open_requires_namespace_operation(O_CREAT | O_WRONLY, 0));
        assert!(open_requires_namespace_operation(O_TRUNC | O_WRONLY, 0));
        assert!(open_requires_namespace_operation(
            __O_TMPFILE | O_DIRECTORY | O_WRONLY,
            0
        ));

        for resolve in [RESOLVE_BENEATH, RESOLVE_IN_ROOT, RESOLVE_NO_XDEV] {
            assert!(open_requires_namespace_operation(O_RDONLY, resolve as u64));
            assert!(open_requires_namespace_operation(
                O_CREAT | O_WRONLY,
                resolve as u64
            ));
        }
    }

    #[test]
    fn normalized_file_open_operation_preserves_path_truncate_and_tmpfile_facts() {
        assert!(file_open_operation(O_PATH, false, false).unwrap().is_none());

        let truncate = file_open_operation(O_RDONLY | O_TRUNC, false, false)
            .unwrap()
            .unwrap();
        assert_eq!(truncate.access(), FileOpenAccess::Read);
        assert!(truncate.truncate());

        let read_append = file_open_operation(O_RDONLY | O_APPEND, false, false)
            .unwrap()
            .unwrap();
        assert_eq!(read_append.access(), FileOpenAccess::Read);
        assert!(!read_append.append());

        let unnamed = file_open_operation(O_WRONLY, true, true).unwrap().unwrap();
        assert_eq!(unnamed.access(), FileOpenAccess::Write);
        assert!(unnamed.created());
        assert!(unnamed.unnamed());

        let no_data = file_open_operation(O_ACCMODE, false, false)
            .unwrap()
            .unwrap();
        assert_eq!(no_data.access(), FileOpenAccess::NoData);
        assert!(!no_data.access().reads());
        assert!(!no_data.access().writes());

        let unnamed_no_data = file_open_operation(O_ACCMODE, true, true).unwrap().unwrap();
        assert_eq!(unnamed_no_data.access(), FileOpenAccess::NoData);
        assert!(unnamed_no_data.unnamed());
    }

    #[test]
    fn legacy_path_open_masks_truncate_before_handle_open() {
        let flags = normalize_legacy_open_flags((O_PATH | O_TRUNC | O_CLOEXEC) as i32).unwrap();
        assert_eq!(flags as u32 & O_PATH, O_PATH);
        assert_eq!(flags as u32 & O_CLOEXEC, O_CLOEXEC);
        assert_eq!(flags as u32 & O_TRUNC, 0);
    }

    #[test]
    fn legacy_open_discards_unknown_bits_before_admission() {
        let unknown = (1u32 << 31) | (1u32 << 30) | (1u32 << 25);
        assert_eq!(
            normalize_legacy_open_flags((O_RDONLY | O_CLOEXEC | unknown) as i32),
            Ok(O_CLOEXEC as i32),
        );
        assert_eq!(
            normalize_legacy_open_flags((O_PATH | O_TRUNC | O_EMPTYPATH | unknown) as i32),
            Ok((O_PATH | O_EMPTYPATH) as i32),
        );
    }

    #[test]
    fn captured_openat2_dirfd_survives_numeric_close_and_reuse() {
        let _context = crate::test_support::scheduler_test_context();
        let fs = MemoryFs::new().unwrap();
        let original = Mountpoint::new_root(&fs).root_location();
        let description = FileDescription::new(Arc::new(Directory::new(original.clone()))).unwrap();
        let files = Arc::new(crate::file::FdTable::new().unwrap());
        let fd = files
            .add_at_least(description.clone(), 3, 4, false)
            .unwrap();
        drop(files.close(fd).unwrap());
        // io_uring owns the copied dirfd OFD even after its numeric slot closes.
        let absent = openat2_dirfd_base(&files, fd, Some(&description), FsPath::new(b"child")).unwrap();
        assert!(absent.ptr_eq(&original));
        let other_fs = MemoryFs::new().unwrap();
        let replacement = Mountpoint::new_root(&other_fs).root_location();
        let other = FileDescription::new(Arc::new(Directory::new(replacement.clone()))).unwrap();
        files.add_at_least(other, 3, 4, false).unwrap();
        let captured =
            openat2_dirfd_base(&files, fd, Some(&description), FsPath::new(b"child")).unwrap();
        assert!(captured.ptr_eq(&original));
        let numeric = openat2_dirfd_base(&files, fd, None, FsPath::new(b"child")).unwrap();
        assert!(numeric.ptr_eq(&replacement));
    }

    #[test]
    fn empty_open_target_accepts_regular_file_without_directory_projection() {
        let _context = crate::test_support::scheduler_test_context();
        let fs = MemoryFs::new().unwrap();
        let root = Mountpoint::new_root(&fs).root_location();
        let location = root
            .create(
                axfs_ng_vfs::FsName::new(b"file"),
                NodeType::RegularFile,
                NodePermission::from_bits_truncate(0o600),
            )
            .unwrap();
        let file = flags_to_options(O_RDWR as i32, 0, (0, 0))
            .open_loc(location.clone())
            .unwrap()
            .into_file()
            .unwrap();
        let description = FileDescription::new(Arc::new(File::new(file))).unwrap();
        let files = Arc::new(crate::file::FdTable::new().unwrap());
        let fd = files.add_at_least(description, 3, 4, false).unwrap();
        let context = FsContext::new(root.clone());
        assert!(
            empty_open_location(&files, &context, fd, None)
                .unwrap()
                .ptr_eq(&location)
        );
        assert!(
            empty_open_location(&files, &context, AT_FDCWD, None)
                .unwrap()
                .ptr_eq(&root)
        );
    }

    #[test]
    fn handle_decode_staleness_mapping_preserves_allocation_failure() {
        for error in [
            AxError::NotFound,
            AxError::InvalidInput,
            AxError::OperationNotSupported,
            AxError::Io,
        ] {
            assert_eq!(
                map_decode_export_handle_error(error),
                LinuxError::ESTALE.into()
            );
        }
        assert_eq!(
            map_decode_export_handle_error(AxError::NoMemory),
            AxError::NoMemory
        );
    }

    #[test]
    fn short_handle_probe_reports_fileid_invalid() {
        let header = short_handle_probe_header(24);
        assert_eq!(header.handle_bytes, 24);
        assert_eq!(header.handle_type, FILEID_INVALID);
    }

    #[test]
    fn handle_decode_authorization_keeps_superblock_and_mount_paths_distinct() {
        assert_eq!(
            classify_handle_decode_authorization(false, true, true, false, false, false, 0),
            Some(HandleDecodeAuthorization::Superblock)
        );
        assert_eq!(
            classify_handle_decode_authorization(false, true, false, true, true, true, O_DIRECTORY),
            Some(HandleDecodeAuthorization::MountNamespace)
        );
        assert_eq!(
            classify_handle_decode_authorization(
                false,
                true,
                false,
                true,
                true,
                false,
                O_DIRECTORY
            ),
            None
        );
        assert_eq!(
            classify_handle_decode_authorization(false, true, false, true, true, true, 0),
            None
        );
        assert_eq!(
            classify_handle_decode_authorization(true, false, false, false, false, false, 0),
            Some(HandleDecodeAuthorization::Global)
        );
        assert_eq!(
            classify_handle_decode_authorization(
                false,
                true,
                false,
                true,
                false,
                true,
                O_DIRECTORY
            ),
            None
        );
    }

    #[test]
    fn relaxed_handle_decode_uses_directory_only_mode() {
        assert_eq!(
            HandleDecodeAuthorization::Global.decode_mode(O_DIRECTORY),
            ExportHandleDecodeMode::Any
        );
        assert_eq!(
            HandleDecodeAuthorization::Superblock.decode_mode(O_DIRECTORY),
            ExportHandleDecodeMode::DirectoryOnly
        );
        assert_eq!(
            HandleDecodeAuthorization::MountNamespace.decode_mode(O_TMPFILE),
            ExportHandleDecodeMode::DirectoryOnly
        );
    }

    #[test]
    fn export_handle_decode_uses_complete_dwords_only() {
        assert_eq!(usable_export_handle_bytes(8), 8);
        assert_eq!(usable_export_handle_bytes(9), 8);
        assert_eq!(usable_export_handle_bytes(11), 8);
        assert_eq!(usable_export_handle_bytes(12), 12);
    }

    #[test]
    fn noatime_requires_owner_match_or_namespace_relative_fowner() {
        assert!(noatime_allowed(O_RDONLY, false, false));
        assert!(noatime_allowed(O_NOATIME, true, false));
        assert!(noatime_allowed(O_NOATIME, false, true));
        assert!(!noatime_allowed(O_NOATIME, false, false));
    }

    #[test]
    fn reserved_no_data_mode_cannot_acquire_record_locks() {
        assert!(!record_lock_access_allowed(O_ACCMODE, F_RDLCK as i16));
        assert!(!record_lock_access_allowed(O_ACCMODE, F_WRLCK as i16));
        assert!(record_lock_access_allowed(O_ACCMODE, F_UNLCK as i16));

        assert!(record_lock_access_allowed(O_RDONLY, F_RDLCK as i16));
        assert!(!record_lock_access_allowed(O_RDONLY, F_WRLCK as i16));
        assert!(!record_lock_access_allowed(O_WRONLY, F_RDLCK as i16));
        assert!(record_lock_access_allowed(O_WRONLY, F_WRLCK as i16));
        assert!(record_lock_access_allowed(O_RDWR, F_RDLCK as i16));
        assert!(record_lock_access_allowed(O_RDWR, F_WRLCK as i16));
    }

    #[test]
    fn whole_file_lock_access_distinguishes_no_data_from_path_only() {
        const LOCK_SH: c_int = 1;
        const LOCK_EX: c_int = 2;
        const LOCK_NB: c_int = 4;
        const LOCK_UN: c_int = 8;

        assert_eq!(flock_operation_locks_data(LOCK_SH), Ok(true));
        assert_eq!(flock_operation_locks_data(LOCK_EX | LOCK_NB), Ok(true));
        assert_eq!(flock_operation_locks_data(LOCK_UN), Ok(false));
        assert_eq!(flock_operation_locks_data(0), Err(AxError::InvalidInput));

        let no_data = O_ACCMODE;
        assert!(flock_operation_locks_data(LOCK_SH).unwrap());
        assert_eq!(no_data & O_ACCMODE, O_ACCMODE);
        assert_eq!(O_PATH & O_PATH, O_PATH);
    }

    #[test]
    fn denied_pre_open_admission_cannot_truncate_or_prepare_a_write_lease() {
        let _context = crate::test_support::scheduler_test_context();
        let fs = MemoryFs::new().unwrap();
        let mount = Mountpoint::new_root(&fs);
        let loc = mount
            .root_location()
            .create(
                axfs_ng_vfs::FsName::new(b"deny-before-truncate"),
                NodeType::RegularFile,
                NodePermission::from_bits_truncate(0o600),
            )
            .unwrap();
        let node = loc.entry().as_file().unwrap();
        node.write_at(b"retained", 0).unwrap();

        let options = flags_to_options(O_RDONLY as i32 | O_TRUNC as i32, 0o600, (0, 0));
        let prepared = AtomicBool::new(false);
        let result = open_loc_after_admission(
            &options,
            loc.clone(),
            |_| Err(AxError::PermissionDenied),
            |_| {
                prepared.store(true, Ordering::SeqCst);
                Ok(())
            },
        );

        assert!(matches!(result, Err(AxError::PermissionDenied)));
        assert!(!prepared.load(Ordering::SeqCst));
        assert_eq!(node.len().unwrap(), b"retained".len() as u64);
    }

    #[test]
    fn admitted_open_truncate_revokes_capability_before_size_commit() {
        let _context = crate::test_support::scheduler_test_context();
        executable::init().unwrap();
        let fs = MemoryFs::new().unwrap();
        let mount = Mountpoint::new_root(&fs);
        let loc = mount
            .root_location()
            .create(
                axfs_ng_vfs::FsName::new(b"open-truncate-killpriv"),
                NodeType::RegularFile,
                NodePermission::from_bits_truncate(0o600),
            )
            .unwrap();
        let node = loc.entry().as_file().unwrap();
        node.write_at(b"truncate me", 0).unwrap();
        loc.set_xattr(
            crate::task::SECURITY_CAPABILITY_XATTR_NAME,
            &[1, 2, 3],
            axfs_ng_vfs::XattrSetMode::Upsert,
        )
        .unwrap();

        let options = flags_to_options(O_RDONLY as i32 | O_TRUNC as i32, 0o600, (0, 0));
        let result = options.open_loc_deferred_truncate(loc.clone()).unwrap();
        let file = File::new(result.into_file().unwrap());
        let namespace = crate::task::UserNamespace::try_new_root().unwrap();
        let security = VfsSecurityContext::new(Cred::try_root(namespace).unwrap());
        commit_open_truncate(&file, &loc, &security).unwrap();

        assert_eq!(node.len().unwrap(), 0);
        assert_eq!(
            crate::file::xattr_provider::read_security_capability(&loc).unwrap(),
            None
        );
    }

    #[test]
    fn read_only_append_stays_read_only_below_the_ofd_status_layer() {
        let _context = crate::test_support::scheduler_test_context();
        let fs = MemoryFs::new().unwrap();
        let mount = Mountpoint::new_root(&fs);
        let loc = mount
            .root_location()
            .create(
                axfs_ng_vfs::FsName::new(b"read-only-append"),
                NodeType::RegularFile,
                NodePermission::from_bits_truncate(0o600),
            )
            .unwrap();

        let options = flags_to_options(O_RDONLY as i32 | O_APPEND as i32, 0o600, (0, 0));
        let OpenResult::File(file) = options.open_loc(loc).unwrap() else {
            panic!("regular file opened as a directory");
        };
        assert!(file.flags().contains(FileFlags::READ));
        assert!(!file.flags().contains(FileFlags::WRITE));
        assert!(!file.flags().contains(FileFlags::APPEND));
        assert_ne!(open_status_flags(O_RDONLY | O_APPEND) & O_APPEND, 0);
    }

    #[test]
    fn reserved_no_data_mode_runs_open_without_read_or_write_access() {
        let _context = crate::test_support::scheduler_test_context();
        let fs = MemoryFs::new().unwrap();
        let mount = Mountpoint::new_root(&fs);
        let loc = mount
            .root_location()
            .create(
                axfs_ng_vfs::FsName::new(b"no-data-open"),
                NodeType::RegularFile,
                NodePermission::from_bits_truncate(0o600),
            )
            .unwrap();

        let options = flags_to_options(O_ACCMODE as i32 | O_APPEND as i32, 0o600, (0, 0));
        let OpenResult::File(file) = options.open_loc(loc).unwrap() else {
            panic!("regular file opened as a directory");
        };
        assert!(
            !file.flags().intersects(
                FileFlags::READ | FileFlags::WRITE | FileFlags::APPEND | FileFlags::PATH
            )
        );
        assert_ne!(open_status_flags(O_ACCMODE | O_APPEND) & O_APPEND, 0);
    }
}
