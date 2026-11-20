use alloc::{boxed::Box, sync::Arc};
use core::ffi::c_int;

use axerrno::{AxError, AxResult};
use axtask::current;
use linux_raw_sys::general::RLIMIT_NOFILE;
pub(crate) use tk_linux_fd::FdTableId;
use tk_linux_fd::{FdLifecycle, FdTableError};

use super::{
    desc::{
        DescriptionResource, DescriptorPublication, FileDescription, FileDescriptionId,
        FileDescriptor, FileHandle, ScmDescriptorCustody,
    },
    executable::ExecutableKey,
    flock,
    types::FileLike,
};
use crate::task::{AX_FILE_LIMIT, AsThread};

pub(crate) type FdTable = tk_linux_fd::ManagedFdTable<KernelFdResources, AX_FILE_LIMIT>;
pub(crate) type ReservedFd = tk_linux_fd::ManagedReservation<KernelFdResources, AX_FILE_LIMIT>;
pub(crate) type PreparedFdPublication =
    tk_linux_fd::ManagedPublication<KernelFdResources, AX_FILE_LIMIT>;
pub(crate) type PreparedCloexec = tk_linux_fd::ManagedCloseOnExec<KernelFdResources, AX_FILE_LIMIT>;
pub(crate) type CloseBatch = tk_linux_fd::ManagedCloseBatch<KernelFdResources>;

pub(crate) fn try_new_process_scope() -> AxResult<scope_local::Scope> {
    scope_local::Scope::try_new().map_err(|_| AxError::NoMemory)
}

/// External OFD/filesystem resources only. Table state, synchronization,
/// publication ordering and all rollback ownership live in tk-linux-fd.
pub(crate) struct KernelFdResources;
impl FdLifecycle for KernelFdResources {
    type Description = FileDescription;
    type DescriptionId = FileDescriptionId;
    type Publication = DescriptorPublication;
    type Closed = FileDescriptor;
    type Detached = super::dnotify::DetachedMark;
    type TableCleanup = Box<super::dnotify::TableCleanupWork>;
    type Custody = ScmDescriptorCustody;
    type File = Arc<dyn FileLike>;
    type Error = AxError;

    fn map_error(error: FdTableError) -> AxError {
        match error {
            FdTableError::BadDescriptor => AxError::BadFileDescriptor,
            FdTableError::TableFull | FdTableError::GenerationExhausted => {
                AxError::TooManyOpenFiles
            }
            FdTableError::Busy => AxError::ResourceBusy,
            FdTableError::NoMemory => AxError::NoMemory,
            FdTableError::Unbounded => AxError::InvalidInput,
            _ => AxError::BadState,
        }
    }
    fn invariant_error(error: FdTableError) {
        error!("fd lifecycle invariant failed: {error:?}");
    }
    fn new_description(file: Self::File) -> AxResult<Arc<FileDescription>> {
        FileDescription::new(file)
    }
    fn description_id(description: &Arc<FileDescription>) -> FileDescriptionId {
        description.id()
    }
    fn begin_publication(description: &Arc<FileDescription>) -> AxResult<DescriptorPublication> {
        description.begin_descriptor_publication()
    }
    fn commit_publication(publication: DescriptorPublication) {
        publication.commit();
    }
    fn mark_open_committed(description: &Arc<FileDescription>) {
        description.mark_open_committed();
    }
    fn descriptor_closed(description: &Arc<FileDescription>) {
        description.descriptor_closed();
    }
    fn flush_on_close(description: &Arc<FileDescription>) {
        description.flush_on_close();
    }
    fn closed(description: Arc<FileDescription>) -> FileDescriptor {
        FileDescriptor { description }
    }
    fn closed_description(closed: &FileDescriptor) -> &Arc<FileDescription> {
        &closed.description
    }
    fn acquire_custody(description: &Arc<FileDescription>) -> ScmDescriptorCustody {
        description.acquire_scm_custody()
    }
    fn prepare_table_cleanup(table: FdTableId) -> AxResult<Self::TableCleanup> {
        super::dnotify::TableCleanupWork::try_new(table)
    }
    fn publish_table_cleanup(cleanup: Self::TableCleanup) {
        super::dnotify::publish_table_cleanup(cleanup);
    }
    fn detach_watch(table: FdTableId, description: FileDescriptionId) -> Option<Self::Detached> {
        super::dnotify::detach_watch(table, description)
    }
    fn release_description_locks(description: &Arc<FileDescription>, table: FdTableId) {
        release_posix_locks_on_close(description, table);
    }
    fn release_table_locks(table: FdTableId) {
        flock::release_posix_owner(table);
    }
    fn collect_cycles() {
        super::scm_rights::collect_scm_rights_cycles();
    }
}

/// Get a file-like object by `fd`.
pub fn get_file_like(fd: c_int) -> AxResult<FileHandle<dyn FileLike>> {
    let description = get_file_description(fd)?;
    Ok(FileHandle {
        file: description.inner.clone(),
        description,
    })
}

/// Returns the files table selected by the current thread.
///
/// Syscall entry points that need a stable object graph snapshot must clone
/// this once and carry it through the operation instead of resolving the
/// task-local slot again in a leaf object.
pub(crate) fn current_fd_table() -> Arc<FdTable> {
    current().as_thread().fd_table()
}

pub fn get_typed_file<T>(fd: c_int) -> AxResult<FileHandle<T>>
where
    T: FileLike + 'static,
{
    let description = get_file_description(fd)?;
    let inner = description
        .inner
        .clone()
        .downcast_arc()
        .map_err(|_| AxError::InvalidInput)?;
    Ok(FileHandle {
        description,
        file: inner,
    })
}

/// Get an open file description by `fd`.
pub fn get_file_description(fd: c_int) -> AxResult<Arc<FileDescription>> {
    current_fd_table().get_description(fd)
}

/// Linux fdget() (not fdget_raw): retain the OFD and reject O_PATH before
/// the caller examines the provider or performs a command-specific check.
pub(crate) fn get_nonpath_description(fd: c_int) -> AxResult<Arc<FileDescription>> {
    let description = get_file_description(fd)?;
    if description.is_path_only() {
        return Err(AxError::BadFileDescriptor);
    }
    Ok(description)
}

/// Capture an fd as a republishable SCM_RIGHTS queue right.
pub(crate) fn get_file_description_for_scm(fd: c_int) -> AxResult<ScmDescriptorCustody> {
    current_fd_table().get_description_for_scm(fd)
}

/// Add an open file description to the file descriptor table.
pub fn add_file_description(description: Arc<FileDescription>, cloexec: bool) -> AxResult<c_int> {
    let max_nofile = current().as_thread().proc_data.rlim.read()[RLIMIT_NOFILE]
        .current
        .min(AX_FILE_LIMIT as u64) as usize;
    current_fd_table().add_at_least(description, 0, max_nofile, cloexec)
}

/// Tries to reserve the lowest available fd number. The reservation blocks
/// concurrent open/dup allocation but is intentionally absent from normal fd
/// lookup. `None` is useful to SCM_RIGHTS, where fd exhaustion truncates the
/// ancillary prefix instead of failing the already received payload.
pub(crate) fn try_reserve_fd(cloexec: bool) -> AxResult<Option<ReservedFd>> {
    let fd_table = current_fd_table();
    let limit = current().as_thread().proc_data.rlim.read()[RLIMIT_NOFILE]
        .current
        .min(AX_FILE_LIMIT as u64) as usize;
    match fd_table.reserve(0, limit, cloexec) {
        Ok(reserved) => Ok(Some(reserved)),
        Err(AxError::TooManyOpenFiles) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Reserves the lowest available fd number or reports the process fd limit.
/// Open paths use this before any namespace mutation or truncate operation,
/// matching Linux's `get_unused_fd_flags()` ordering.
pub(crate) fn reserve_fd(cloexec: bool) -> AxResult<ReservedFd> {
    try_reserve_fd(cloexec)?.ok_or(AxError::TooManyOpenFiles)
}

/// Reserves an fd in an explicitly retained files table. Async submitters
/// capture both table and RLIMIT at issue time, so a kernel worker never
/// resolves its own process state while publishing an open result.
pub(crate) fn reserve_fd_in(
    table: Arc<FdTable>,
    limit: usize,
    cloexec: bool,
) -> AxResult<ReservedFd> {
    table.reserve(0, limit, cloexec)
}

/// Add a file to the file descriptor table.
pub fn add_file_like(f: Arc<dyn FileLike>, cloexec: bool) -> AxResult<c_int> {
    add_file_description(FileDescription::new(f)?, cloexec)
}

/// Add a file with initial file status flags to the file descriptor table.
pub fn add_file_like_with_flags(
    f: Arc<dyn FileLike>,
    cloexec: bool,
    status_flags: u32,
) -> AxResult<c_int> {
    add_file_description(FileDescription::new_with_flags(f, status_flags)?, cloexec)
}

/// Fallibly constructs an unpublished OFD with an attached subsystem
/// resource. The resource is released on allocation failure, publish failure,
/// or the final close, and is shared rather than duplicated by `dup`.
pub(crate) fn prepare_file_description_with_resource(
    f: Arc<dyn FileLike>,
    status_flags: u32,
    write_open_key: Option<ExecutableKey>,
    resource: Option<DescriptionResource>,
) -> AxResult<Arc<FileDescription>> {
    FileDescription::new_with_write_open_key_and_resource(f, status_flags, write_open_key, resource)
}

/// Constructs an unpublished OFD which owns the exact lease-open admission
/// acquired before filesystem open. Publication converts that pending record
/// to visible state; final OFD drop queues its task-context release.
pub(crate) fn prepare_file_description_with_open_lease(
    f: Arc<dyn FileLike>,
    status_flags: u32,
    directory_capability: bool,
    write_open_key: Option<ExecutableKey>,
    resource: Option<DescriptionResource>,
    open_lease_admission: super::lease::OpenLeaseAdmission,
    vfs_open_credential: Arc<crate::task::Cred>,
    vfs_mount_topology: Option<Arc<crate::mounts::MountTopology>>,
    created_by_open: bool,
) -> AxResult<Arc<FileDescription>> {
    FileDescription::new_with_open_lease_admission_and_resource(
        f,
        status_flags,
        directory_capability,
        write_open_key,
        resource,
        open_lease_admission,
        vfs_open_credential,
        vfs_mount_topology,
        created_by_open,
    )
}

fn release_posix_locks_on_close(description: &FileDescription, files: FdTableId) {
    if let Ok(stat) = description.inner.stat() {
        flock::release_posix_owner_on_inode(files, (stat.dev, stat.ino));
    }
}

/// Close a file by `fd`.
pub fn close_file_like(fd: c_int) -> AxResult {
    let f = current_fd_table().close(fd)?;
    debug!(
        "close_file_like <= description refs: {}",
        Arc::strong_count(&f.description)
    );
    Ok(())
}

pub(crate) fn close_fd_table(table: &FdTable) -> AxResult<CloseBatch> {
    table.close_all()
}

#[cfg(test)]
mod tests {
    extern crate std;

    use alloc::{borrow::Cow, boxed::Box, sync::Arc, task::Wake};
    use core::{
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        task::{Context, Waker},
    };

    use axpoll::{IoEvents, Pollable};

    use super::*;
    use crate::file::{
        desc::DescriptorCloseRegistrationError, drain_deferred_description_resource_only_for_test,
    };
    struct DropCountingFile {
        drops: Arc<AtomicUsize>,
    }

    struct LockOrderFile {
        lock_inode: (u64, u64),
        locks_released_before_drop: Arc<AtomicBool>,
    }

    struct DropCountingResource(Arc<AtomicUsize>);

    struct CountingWake(AtomicUsize);

    impl Wake for CountingWake {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Drop for DropCountingResource {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Drop for DropCountingFile {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Drop for LockOrderFile {
        fn drop(&mut self) {
            let mut query = linux_raw_sys::general::flock64 {
                l_type: linux_raw_sys::general::F_WRLCK as _,
                l_whence: 0,
                l_start: 0,
                l_len: 0,
                l_pid: 0,
            };
            flock::get_record_lock(
                self.lock_inode,
                flock::RecordLockOwner::Ofd(u64::MAX),
                0,
                0,
                &mut query,
            )
            .unwrap();
            self.locks_released_before_drop.store(
                query.l_type == linux_raw_sys::general::F_UNLCK as i16,
                Ordering::SeqCst,
            );
        }
    }

    impl Pollable for DropCountingFile {
        fn poll(&self) -> IoEvents {
            IoEvents::empty()
        }

        fn register<'a>(
            &'a self,
            _context: &mut Context<'_>,
            _events: IoEvents,
        ) -> Result<axpoll::PollRegistration<'a>, axpoll::PollRegistrationError> {
            axpoll::PollRegistration::empty()
        }
    }

    impl FileLike for DropCountingFile {
        fn stat(&self) -> AxResult<crate::file::Kstat> {
            Err(AxError::InvalidInput)
        }

        fn path(&self) -> AxResult<Cow<'_, axfs_ng_vfs::FsPath>> {
            Ok(Cow::Borrowed(axfs_ng_vfs::FsPath::new(
                b"drop-counting-file",
            )))
        }

        fn set_nonblocking(&self, _nonblocking: bool) -> AxResult {
            Ok(())
        }
    }

    impl Pollable for LockOrderFile {
        fn poll(&self) -> IoEvents {
            IoEvents::empty()
        }

        fn register<'a>(
            &'a self,
            _context: &mut Context<'_>,
            _events: IoEvents,
        ) -> Result<axpoll::PollRegistration<'a>, axpoll::PollRegistrationError> {
            axpoll::PollRegistration::empty()
        }
    }

    impl FileLike for LockOrderFile {
        fn stat(&self) -> AxResult<crate::file::Kstat> {
            Ok(crate::file::Kstat {
                dev: self.lock_inode.0,
                ino: self.lock_inode.1,
                ..Default::default()
            })
        }

        fn path(&self) -> AxResult<Cow<'_, axfs_ng_vfs::FsPath>> {
            Ok(Cow::Borrowed(axfs_ng_vfs::FsPath::new(b"lock-order-file")))
        }

        fn set_nonblocking(&self, _nonblocking: bool) -> AxResult {
            Ok(())
        }
    }

    fn descriptor_for(drops: &Arc<AtomicUsize>) -> FileDescriptor {
        FileDescriptor {
            description: FileDescription::new(Arc::new(DropCountingFile {
                drops: drops.clone(),
            }))
            .unwrap(),
        }
    }

    #[test]
    fn description_resource_is_shared_by_dup_and_released_on_final_close() {
        let file_drops = Arc::new(AtomicUsize::new(0));
        let resource_drops = Arc::new(AtomicUsize::new(0));
        let resource = Box::try_new(DropCountingResource(resource_drops.clone())).unwrap()
            as DescriptionResource;
        let description = FileDescription::new_with_write_open_key_and_resource(
            Arc::new(DropCountingFile {
                drops: file_drops.clone(),
            }),
            0,
            None,
            Some(resource),
        )
        .unwrap();
        description.mark_open_committed();

        let duplicated = description.clone();
        drop(description);
        assert_eq!(resource_drops.load(Ordering::SeqCst), 0);
        assert_eq!(file_drops.load(Ordering::SeqCst), 0);

        drop(duplicated);
        assert_eq!(file_drops.load(Ordering::SeqCst), 1);
        assert_eq!(resource_drops.load(Ordering::SeqCst), 0);
        for _ in 0..64 {
            if resource_drops.load(Ordering::SeqCst) != 0 {
                break;
            }
            // This owner deliberately has no flock, lease, write-open key, or
            // cleanup account. The host harness has no scheduler, so drain
            // only the typed resource this test is responsible for.
            drain_deferred_description_resource_only_for_test();
        }
        assert_eq!(resource_drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn close_fd_table_removes_all_descriptors_and_drops_files() {
        let drops = Arc::new(AtomicUsize::new(0));
        let table = FdTable::new().unwrap();

        table
            .add_at_least(descriptor_for(&drops).description, 0, 1, false)
            .unwrap();
        table
            .add_at_least(descriptor_for(&drops).description, 7, 8, false)
            .unwrap();
        assert_eq!(table.try_fd_numbers().unwrap().len(), 2);

        let closed = close_fd_table(&table).unwrap();

        assert_eq!(table.try_fd_numbers().unwrap().len(), 0);
        assert!(table.get_description(0).is_err());
        assert!(table.get_description(7).is_err());
        drop(closed);
        assert_eq!(drops.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn files_locks_are_released_before_fd_table_drop() {
        let _context = crate::test_support::scheduler_test_context();
        let inode = (u64::MAX - 400, 1);
        let released = Arc::new(AtomicBool::new(false));
        let table = Arc::new(FdTable::new().unwrap());
        let description = FileDescription::new(Arc::new(LockOrderFile {
            lock_inode: inode,
            locks_released_before_drop: released.clone(),
        }))
        .unwrap();
        table.add_at_least(description, 0, 1, false).unwrap();
        let request = linux_raw_sys::general::flock64 {
            l_type: linux_raw_sys::general::F_WRLCK as _,
            l_whence: 0,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        flock::set_record_lock(
            inode,
            flock::RecordLockOwner::Posix(table.id()),
            77,
            0,
            0,
            &request,
            false,
        )
        .unwrap();
        drop(table);
        assert!(released.load(Ordering::SeqCst));
    }

    #[test]
    fn close_uses_the_exact_files_table_not_the_current_tgid() {
        use linux_raw_sys::general::{F_RDLCK, F_UNLCK, F_WRLCK, flock64};
        let _context = crate::test_support::scheduler_test_context();
        let inode = (u64::MAX - 1201, 1);
        let table = Arc::new(FdTable::new().unwrap());
        let description = FileDescription::new(Arc::new(LockOrderFile {
            lock_inode: inode,
            locks_released_before_drop: Arc::new(AtomicBool::new(false)),
        }))
        .unwrap();
        let fd = table.add_at_least(description, 0, 1, false).unwrap();
        let forked = table.fork_copy().unwrap();
        let request = flock64 {
            l_type: F_RDLCK as _,
            l_whence: 0,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        flock::set_record_lock(
            inode,
            flock::RecordLockOwner::Posix(table.id()),
            101,
            0,
            0,
            &request,
            false,
        )
        .unwrap();
        flock::set_record_lock(
            inode,
            flock::RecordLockOwner::Posix(forked.id()),
            202,
            0,
            0,
            &request,
            false,
        )
        .unwrap();
        let peer = table.clone();
        drop(peer.close(fd).unwrap());
        let mut query = flock64 {
            l_type: F_WRLCK as _,
            ..request
        };
        flock::get_record_lock(
            inode,
            flock::RecordLockOwner::Ofd(u64::MAX),
            0,
            0,
            &mut query,
        )
        .unwrap();
        assert_eq!(query.l_pid, 202);
        drop(forked.close(fd).unwrap());
        query.l_type = F_WRLCK as _;
        flock::get_record_lock(
            inode,
            flock::RecordLockOwner::Ofd(u64::MAX),
            0,
            0,
            &mut query,
        )
        .unwrap();
        assert_eq!(query.l_type, F_UNLCK as i16);
    }

    #[test]
    fn fork_copy_gets_new_table_identity_but_shares_descriptions() {
        let drops = Arc::new(AtomicUsize::new(0));
        let source = Arc::new(FdTable::new().unwrap());
        source
            .add_at_least(descriptor_for(&drops).description, 3, 4, false)
            .unwrap();

        let shared = source.clone();
        assert_eq!(source.id(), shared.id());

        let forked = FdTable::fork_copy(&source).unwrap();
        assert_ne!(source.id(), forked.id());
        let source_description = source.get_description(3).unwrap();
        let forked_description = forked.get_description(3).unwrap();
        assert!(Arc::ptr_eq(&source_description, &forked_description));

        drop(source_description);
        drop(forked_description);
        drop(forked);
        drop(shared);
        drop(source);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn last_descriptor_close_is_counted_across_dup_and_fork() {
        let drops = Arc::new(AtomicUsize::new(0));
        let description = descriptor_for(&drops).description;
        let source = FdTable::new().unwrap();
        source
            .add_at_least(description.clone(), 3, 4, false)
            .unwrap();
        source
            .add_at_least(description.clone(), 7, 8, false)
            .unwrap();
        let forked = source.fork_copy().unwrap();
        assert_eq!(description.descriptor_reference_count(), 4);

        let wake = Arc::new(CountingWake(AtomicUsize::new(0)));
        let waker = Waker::from(wake.clone());
        let _registration = description.register_descriptor_close(&waker).unwrap();

        drop(source.close(3).unwrap());
        drop(source.close(7).unwrap());
        assert_eq!(description.descriptor_reference_count(), 2);
        assert_eq!(wake.0.load(Ordering::SeqCst), 0);

        drop(forked);
        assert_eq!(description.descriptor_reference_count(), 0);
        assert_eq!(wake.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            description.register_descriptor_close(&waker).err(),
            Some(DescriptorCloseRegistrationError::Closed)
        );
    }

    #[test]
    fn device_ofds_are_per_open_but_shared_by_dup_fork_and_rights_transfer() {
        let drops = Arc::new(AtomicUsize::new(0));
        let source = FdTable::new().unwrap();
        let receiver = FdTable::new().unwrap();
        let separate_open = FdTable::new().unwrap();

        // These model two successful DeviceOps::open_description calls.  A
        // descriptor duplication, a fork snapshot, and SCM_RIGHTS must reuse
        // the first returned OFD rather than invoke the device factory again.
        let first_open = descriptor_for(&drops).description;
        let second_open = descriptor_for(&drops).description;
        source
            .add_at_least(first_open.clone(), 3, 4, false)
            .unwrap();
        source
            .add_at_least(first_open.clone(), 7, 8, false)
            .unwrap();
        let forked = source.fork_copy().unwrap();
        receiver
            .add_at_least(first_open.clone(), 9, 10, false)
            .unwrap();
        separate_open
            .add_at_least(second_open.clone(), 3, 4, false)
            .unwrap();

        assert!(Arc::ptr_eq(
            &source.get_description(3).unwrap(),
            &first_open
        ));
        assert!(Arc::ptr_eq(
            &source.get_description(7).unwrap(),
            &first_open
        ));
        assert!(Arc::ptr_eq(
            &forked.get_description(3).unwrap(),
            &first_open
        ));
        assert!(Arc::ptr_eq(
            &receiver.get_description(9).unwrap(),
            &first_open
        ));
        assert!(!Arc::ptr_eq(
            &separate_open.get_description(3).unwrap(),
            &first_open
        ));
        assert_eq!(first_open.descriptor_reference_count(), 5);
        assert_eq!(second_open.descriptor_reference_count(), 1);

        drop(source.close(3).unwrap());
        drop(source.close(7).unwrap());
        assert_eq!(first_open.descriptor_reference_count(), 3);
        drop(forked);
        assert_eq!(first_open.descriptor_reference_count(), 1);
        drop(receiver.close(9).unwrap());
        assert_eq!(first_open.descriptor_reference_count(), 0);
        drop(separate_open.close(3).unwrap());
        assert_eq!(second_open.descriptor_reference_count(), 0);

        drop(first_open);
        drop(second_open);
        assert_eq!(drops.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn cloexec_close_keeps_a_shared_device_ofd_and_its_status_flags_alive() {
        use linux_raw_sys::general::O_NONBLOCK;

        let drops = Arc::new(AtomicUsize::new(0));
        let table = Arc::new(FdTable::new().unwrap());
        let description = descriptor_for(&drops).description;
        table.add_at_least(description.clone(), 3, 4, true).unwrap();
        table
            .add_at_least(description.clone(), 7, 8, false)
            .unwrap();

        description
            .transition_status_flags(|old| old.raw() | O_NONBLOCK, |_old, _new| Ok(()))
            .unwrap();
        assert_ne!(
            table.get_description(3).unwrap().status_flags() & O_NONBLOCK,
            0
        );
        assert_ne!(
            table.get_description(7).unwrap().status_flags() & O_NONBLOCK,
            0
        );

        // exec closes only the marked descriptor.  The non-CLOEXEC duplicate
        // still names the same OFD, including its mutable status flags.
        table.prepare_cloexec().unwrap().commit();
        assert!(matches!(
            table.get_description(3),
            Err(AxError::BadFileDescriptor)
        ));
        let surviving = table.get_description(7).unwrap();
        assert!(Arc::ptr_eq(&surviving, &description));
        assert_ne!(surviving.status_flags() & O_NONBLOCK, 0);
        assert_eq!(description.descriptor_reference_count(), 1);

        drop(surviving);
        drop(table.close(7).unwrap());
        assert_eq!(description.descriptor_reference_count(), 0);
    }

    #[test]
    fn republished_ofd_uses_a_fresh_descriptor_close_epoch() {
        let drops = Arc::new(AtomicUsize::new(0));
        let description = descriptor_for(&drops).description;
        let table = FdTable::new().unwrap();
        table
            .add_at_least(description.clone(), 3, 4, false)
            .unwrap();

        let first_wake = Arc::new(CountingWake(AtomicUsize::new(0)));
        let first_waker = Waker::from(first_wake.clone());
        let _first_registration = description.register_descriptor_close(&first_waker).unwrap();
        // A queued SCM_RIGHTS transfer is the only non-fd ownership that can
        // republish this OFD. Capture that authority before the source close.
        let custody = table.get_description_for_scm(3).unwrap();
        drop(table.close(3).unwrap());
        assert_eq!(first_wake.0.load(Ordering::SeqCst), 0);

        // Models delivery of the queued SCM_RIGHTS OFD after the sender
        // closed its descriptor. The transfer custody kept the OFD live.
        table
            .add_at_least(description.clone(), 3, 4, false)
            .unwrap();
        let second_wake = Arc::new(CountingWake(AtomicUsize::new(0)));
        let second_waker = Waker::from(second_wake.clone());
        let _second_registration = description
            .register_descriptor_close(&second_waker)
            .unwrap();
        drop(custody);
        drop(table.close(3).unwrap());

        assert_eq!(first_wake.0.load(Ordering::SeqCst), 1);
        assert_eq!(second_wake.0.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn description_revalidation_rejects_numeric_fd_reuse() {
        let drops = Arc::new(AtomicUsize::new(0));
        let table = FdTable::new().unwrap();
        let first = descriptor_for(&drops);
        let first_id = first.description.id();
        let first_description = first.description.clone();
        let second = descriptor_for(&drops);
        let second_description = second.description.clone();

        table.add_at_least(first.description, 3, 4, false).unwrap();
        let stable_handle = table.get_description(3).unwrap();
        drop(table.close(3).unwrap());
        table.add_at_least(second.description, 3, 4, false).unwrap();

        assert!(Arc::ptr_eq(&stable_handle, &first_description));
        assert!(!Arc::ptr_eq(&stable_handle, &second_description));
        assert_eq!(
            table.with_same_description(3, first_id, |_, _, _| Ok(())),
            Err(AxError::BadFileDescriptor)
        );
    }

    #[test]
    fn fd_reservation_is_invisible_until_publish_and_released_on_drop() {
        let drops = Arc::new(AtomicUsize::new(0));
        let table = Arc::new(FdTable::new().unwrap());
        let first = descriptor_for(&drops);
        let first_description = first.description.clone();
        let second = descriptor_for(&drops);
        let second_description = second.description.clone();

        let token = table.reserve(3, 4, true).unwrap();
        assert!(matches!(
            table.get_description(3),
            Err(AxError::BadFileDescriptor)
        ));
        assert_eq!(
            table.add_at_least(second_description.clone(), 3, 4, false),
            Err(AxError::TooManyOpenFiles)
        );

        assert_eq!(token.publish(first_description.clone()).unwrap(), 3);
        assert!(Arc::ptr_eq(
            &table.get_description(3).unwrap(),
            &first_description
        ));
        assert!(table.get_cloexec(3).unwrap());
        drop(table.close(3).unwrap());
        let unpublished = table.reserve(3, 4, false).unwrap();
        drop(unpublished);

        assert_eq!(
            table.add_at_least(second_description, 3, 4, false).unwrap(),
            3
        );
    }

    fn reserve_test_fd(table: &Arc<FdTable>, cloexec: bool) -> ReservedFd {
        table.reserve(3, 4, cloexec).unwrap()
    }

    #[test]
    fn prepared_fd_drop_refunds_table_and_descriptor_admission() {
        let drops = Arc::new(AtomicUsize::new(0));
        let table = Arc::new(FdTable::new().unwrap());
        let description = descriptor_for(&drops).description;
        let prepared = reserve_test_fd(&table, true)
            .prepare_publication(description.clone())
            .unwrap();

        assert_eq!(prepared.fd(), 3);
        assert_eq!(description.descriptor_reference_count(), 0);
        assert_eq!(description.descriptor_pending_publication_count(), 1);
        assert!(matches!(
            table.get_description(3),
            Err(AxError::BadFileDescriptor)
        ));
        drop(prepared);

        assert_eq!(description.descriptor_reference_count(), 0);
        assert_eq!(description.descriptor_pending_publication_count(), 0);
        let replacement = descriptor_for(&drops).description;
        assert_eq!(
            reserve_test_fd(&table, false).publish(replacement).unwrap(),
            3
        );
    }

    #[test]
    fn prepared_fd_commit_publishes_exact_description_and_cloexec_once() {
        let drops = Arc::new(AtomicUsize::new(0));
        let table = Arc::new(FdTable::new().unwrap());
        let description = descriptor_for(&drops).description;
        let prepared = reserve_test_fd(&table, true)
            .prepare_publication(description.clone())
            .unwrap();

        assert_eq!(prepared.commit(), 3);
        assert!(Arc::ptr_eq(
            &table.get_description(3).unwrap(),
            &description
        ));
        assert!(table.get_cloexec(3).unwrap());
        assert_eq!(description.descriptor_reference_count(), 1);
        assert_eq!(description.descriptor_pending_publication_count(), 0);

        drop(table.close(3).unwrap());
        assert_eq!(description.descriptor_reference_count(), 0);
    }

    #[test]
    fn prepared_fd_rollback_is_bound_to_its_exact_table() {
        let drops = Arc::new(AtomicUsize::new(0));
        let one = Arc::new(FdTable::new().unwrap());
        let two = Arc::new(FdTable::new().unwrap());
        let first = descriptor_for(&drops).description;
        let second = descriptor_for(&drops).description;
        let prepared_one = reserve_test_fd(&one, false)
            .prepare_publication(first.clone())
            .unwrap();
        let prepared_two = reserve_test_fd(&two, false)
            .prepare_publication(second.clone())
            .unwrap();

        drop(prepared_one);
        assert_eq!(prepared_two.commit(), 3);
        assert!(matches!(
            one.get_description(3),
            Err(AxError::BadFileDescriptor)
        ));
        assert!(Arc::ptr_eq(&two.get_description(3).unwrap(), &second));
        assert_eq!(first.descriptor_pending_publication_count(), 0);
        assert_eq!(second.descriptor_reference_count(), 1);
    }

    #[test]
    fn prepared_fd_keeps_slot_busy_until_exact_visibility_commit() {
        let drops = Arc::new(AtomicUsize::new(0));
        let table = Arc::new(FdTable::new().unwrap());
        let description = descriptor_for(&drops).description;
        let prepared = reserve_test_fd(&table, true)
            .prepare_publication(description.clone())
            .unwrap();
        let observer = Arc::clone(&table);

        let blocked = std::thread::spawn(move || observer.reserve(3, 4, false).err())
            .join()
            .unwrap();
        assert_eq!(blocked, Some(AxError::TooManyOpenFiles));
        assert_eq!(prepared.commit(), 3);

        let observed = std::thread::spawn(move || table.get_description(3).unwrap())
            .join()
            .unwrap();
        assert!(Arc::ptr_eq(&observed, &description));
    }

    #[test]
    fn prepared_fd_visibility_orders_open_and_descriptor_commits() {
        use std::sync::Barrier;

        let drops = Arc::new(AtomicUsize::new(0));
        let table = Arc::new(FdTable::new().unwrap());
        let description = descriptor_for(&drops).description;
        let prepared = reserve_test_fd(&table, true)
            .prepare_publication(description.clone())
            .unwrap();
        let start = Arc::new(Barrier::new(2));
        let observer_table = Arc::clone(&table);
        let observer_start = Arc::clone(&start);
        let observer = std::thread::spawn(move || {
            observer_start.wait();
            loop {
                match observer_table.get_description(3) {
                    Ok(observed) => {
                        return (
                            observed.open_committed_for_test(),
                            observed.descriptor_reference_count(),
                        );
                    }
                    Err(AxError::BadFileDescriptor) => std::thread::yield_now(),
                    Err(_) => return (false, 0),
                }
            }
        });

        start.wait();
        assert_eq!(prepared.commit(), 3);
        assert_eq!(observer.join().unwrap(), (true, 1));
    }

    #[test]
    fn prepared_cloexec_full_capacity_covers_later_flags_and_descriptors() {
        let drops = Arc::new(AtomicUsize::new(0));
        let table = Arc::new(FdTable::new().unwrap());
        let first = descriptor_for(&drops).description;
        let second = descriptor_for(&drops).description;
        table.add_at_least(first.clone(), 3, 4, false).unwrap();
        let prepared = table.prepare_cloexec().unwrap();

        table.set_cloexec(3, true).unwrap();
        table.add_at_least(second.clone(), 4, 5, true).unwrap();
        prepared.commit();

        assert!(matches!(
            table.get_description(3),
            Err(AxError::BadFileDescriptor)
        ));
        assert!(matches!(
            table.get_description(4),
            Err(AxError::BadFileDescriptor)
        ));
        assert_eq!(first.descriptor_reference_count(), 0);
        assert_eq!(second.descriptor_reference_count(), 0);
    }
}
