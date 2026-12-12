//! Synchronized files-table ownership and Linux descriptor lifecycle ordering.
//!
//! This module owns identity, locking, reservations, publication rollback,
//! fork accounting, replacement, close batches, exec and final teardown. Hooks
//! only operate on external OFD/resources; they never implement table policy.
use alloc::{sync::Arc, vec::Vec};
use core::{
    ffi::c_int,
    sync::atomic::{AtomicU64, Ordering},
};

use spin::{Mutex, RwLock};

use crate::{
    CloseBatch as LinuxCloseBatch, DescriptorFlags, FdNumber, FdTable as LinuxFdTable,
    FdTableError, FdTableId, PreparedCloseOnExec as LinuxPreparedCloseOnExec,
    PreparedPublication as LinuxPreparedPublication, ReservationToken,
};

/// Resource operations used by the crate-owned files-table lifecycle.
///
/// Admission and watch detachment may run under the short table lock. They
/// must not block on that table or run arbitrary final resource destruction.
/// Returned watch owners and closed descriptions are destroyed after unlock.
/// All publication commits and close notifications must be infallible.
pub trait FdLifecycle {
    /// Shared open file description.
    type Description;
    /// Stable OFD identity, independent of a recycled descriptor number.
    type DescriptionId: Copy + Eq;
    /// Fallible admission refunded by Drop unless committed.
    type Publication;
    /// Closed descriptor owner; dropping it releases its retained OFD.
    type Closed;
    /// Detached notification owner, safe to destroy outside the table lock.
    type Detached;
    /// Preallocated final table cleanup owner.
    type TableCleanup;
    /// Queued SCM_RIGHTS publication authority.
    type Custody;
    /// File resource used to construct a new OFD.
    type File;
    /// Host error type.
    type Error;
    /// Maps bounded table errors to the host error domain.
    fn map_error(error: FdTableError) -> Self::Error;
    /// Reports an internal rollback invariant failure.
    fn invariant_error(error: FdTableError);
    /// Constructs an unpublished OFD.
    fn new_description(file: Self::File) -> Result<Arc<Self::Description>, Self::Error>;
    /// Returns a stable OFD identity.
    fn description_id(description: &Arc<Self::Description>) -> Self::DescriptionId;
    /// Reserves one descriptor reference, without publishing it.
    fn begin_publication(
        description: &Arc<Self::Description>,
    ) -> Result<Self::Publication, Self::Error>;
    /// Converts one admitted reference into a visible descriptor reference.
    fn commit_publication(publication: Self::Publication);
    /// Commits pending open-resource ownership before visibility. Must be
    /// idempotent: an install can also publish another alias of an open OFD.
    fn mark_open_committed(description: &Arc<Self::Description>);
    /// Releases exactly one accounted descriptor reference.
    fn descriptor_closed(description: &Arc<Self::Description>);
    /// Runs the per-descriptor file flush outside the table lock.
    fn flush_on_close(description: &Arc<Self::Description>);
    /// Creates a returned closed-descriptor owner, without allocation.
    fn closed(description: Arc<Self::Description>) -> Self::Closed;
    /// Borrows the OFD retained by a returned closed-descriptor owner.
    fn closed_description(closed: &Self::Closed) -> &Arc<Self::Description>;
    /// Acquires queued-right custody while a live table root is locked.
    fn acquire_custody(description: &Arc<Self::Description>) -> Self::Custody;
    /// Admits final table cleanup storage outside the table lock.
    fn prepare_table_cleanup(table: FdTableId) -> Result<Self::TableCleanup, Self::Error>;
    /// Publishes final cleanup without allocating or blocking.
    fn publish_table_cleanup(cleanup: Self::TableCleanup);
    /// Detaches an external notification mark, without destroying it.
    fn detach_watch(table: FdTableId, description: Self::DescriptionId) -> Option<Self::Detached>;
    /// Releases per-inode POSIX lock ownership on descriptor close.
    fn release_description_locks(description: &Arc<Self::Description>, table: FdTableId);
    /// Releases all POSIX locks before final table teardown.
    fn release_table_locks(table: FdTableId);
    /// Performs lock-external queued-right cycle collection.
    fn collect_cycles();
}

static NEXT_FD_TABLE_ID: AtomicU64 = AtomicU64::new(1);
fn allocate_fd_table_id() -> Result<FdTableId, FdTableError> {
    let raw = NEXT_FD_TABLE_ID
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
            next.checked_add(1)
        })
        .map_err(|_| FdTableError::GenerationExhausted)?;
    FdTableId::new(raw).ok_or(FdTableError::StaleToken)
}
fn descriptor_flags(cloexec: bool) -> DescriptorFlags {
    if cloexec {
        DescriptorFlags::CLOSE_ON_EXEC
    } else {
        DescriptorFlags::EMPTY
    }
}
fn fd_number<B: FdLifecycle>(fd: c_int) -> Result<FdNumber, B::Error> {
    FdNumber::from_i32(fd).ok_or_else(|| B::map_error(FdTableError::BadDescriptor))
}

/// Linux `files_struct` equivalent.
///
/// Its stable identity is shared by `CLONE_FILES` and replaced by ordinary
/// fork/unshare.  Keeping the entries lock inside this type also gives fd
/// lifecycle observers one place to linearize against close and replace.
pub struct ManagedFdTable<B: FdLifecycle, const N: usize> {
    id: FdTableId,
    dnotify_cleanup: Mutex<Option<B::TableCleanup>>,
    entries: RwLock<LinuxFdTable<Arc<B::Description>, N>>,
}

/// Where to publish a retained open file description.
#[derive(Clone, Copy)]
pub enum InstallTarget {
    /// Choose the lowest free number in a half-open range.
    Lowest {
        /// First eligible number.
        minimum: usize,
        /// Exclusive upper bound.
        limit: usize,
    },
    /// Replace the current binding without an intervening vacancy.
    Exact(FdNumber),
}

/// A failed admission refund and a displaced descriptor can both re-enter
/// the caller. Never run either while the caller still holds its own gate.
enum InstallCleanup<'a, B: FdLifecycle, const N: usize> {
    None,
    Refund(B::Publication),
    Displaced {
        table: &'a ManagedFdTable<B, N>,
        watch: Option<B::Detached>,
        description: Option<Arc<B::Description>>,
    },
}

impl<B: FdLifecycle, const N: usize> Drop for InstallCleanup<'_, B, N> {
    fn drop(&mut self) {
        if let Self::Displaced {
            table,
            watch,
            description,
        } = self
        {
            drop(watch.take());
            if let Some(description) = description.take() {
                let removed = B::closed(description);
                table.finish_close(&removed);
            }
        }
        // Refund drops its uncommitted publication here.
    }
}

/// Linux-style fd-number reservation. The slot is unavailable to concurrent
/// open/dup operations but remains invisible to lookup until the caller has
/// finished constructing the open file description and publishes it.
pub struct ManagedReservation<B: FdLifecycle, const N: usize> {
    table: Arc<ManagedFdTable<B, N>>,
    fd: c_int,
    reservation: Option<ReservationToken>,
}

/// Fully prepared publication of one exact descriptor into one exact table.
///
/// All fallible admission, allocation, and table validation is complete before
/// this value is returned. The final commit does not accept a caller-selected
/// table and performs only exact descriptor accounting followed by the core
/// visibility linearization.
#[must_use = "a prepared fd publication must be committed or rolled back"]
pub struct ManagedPublication<B: FdLifecycle, const N: usize> {
    table: Arc<ManagedFdTable<B, N>>,
    fd: c_int,
    description: Arc<B::Description>,
    table_publication: Option<LinuxPreparedPublication>,
    descriptor_publication: Option<B::Publication>,
}

/// Fallibly reserved storage for descriptors detached under one table lock.
/// Keeping the allocation outside the lock prevents allocator re-entry and
/// makes every subsequent push infallible for the fixed fd-table ceiling.
pub struct ManagedCloseBatch<B: FdLifecycle> {
    table_entries: Option<LinuxCloseBatch<Arc<B::Description>>>,
    descriptors: Vec<B::Closed>,
    dnotify: Vec<B::Detached>,
}

/// Full-capacity close-on-exec ownership bound to one exact files table.
///
/// Preparation reserves storage for every possible descriptor and every
/// lock-external cleanup owner. Commit therefore remains valid even if a flag
/// or descriptor changes before exec reaches its serialized table transition.
#[must_use = "prepared close-on-exec ownership should be committed or dropped"]
pub struct ManagedCloseOnExec<B: FdLifecycle, const N: usize> {
    table: Arc<ManagedFdTable<B, N>>,
    table_entries: LinuxPreparedCloseOnExec<Arc<B::Description>, N>,
    descriptors: Vec<B::Closed>,
    dnotify: Vec<B::Detached>,
}

impl<B: FdLifecycle> ManagedCloseBatch<B> {
    fn with_capacity(capacity: usize) -> Result<Self, B::Error> {
        let table_entries = LinuxCloseBatch::try_with_capacity(capacity).map_err(B::map_error)?;
        let mut descriptors = Vec::new();
        descriptors
            .try_reserve_exact(capacity)
            .map_err(|_| B::map_error(FdTableError::NoMemory))?;
        let mut dnotify = Vec::new();
        dnotify
            .try_reserve_exact(capacity)
            .map_err(|_| B::map_error(FdTableError::NoMemory))?;
        Ok(Self {
            table_entries: Some(table_entries),
            descriptors,
            dnotify,
        })
    }

    fn finish_dnotify(&mut self) {
        let detached = core::mem::take(&mut self.dnotify);
        drop(detached);
    }

    fn table_entries_mut(&mut self) -> Result<&mut LinuxCloseBatch<Arc<B::Description>>, B::Error> {
        self.table_entries
            .as_mut()
            .ok_or(B::map_error(FdTableError::StaleToken))
    }

    fn finish_table_entries(&mut self) -> Result<(), B::Error> {
        let entries = self
            .table_entries
            .take()
            .ok_or(B::map_error(FdTableError::StaleToken))?;
        for entry in entries.into_entries() {
            let (description, _) = entry.into_parts();
            self.descriptors.push(B::closed(description));
        }
        Ok(())
    }
}

impl<B: FdLifecycle, const N: usize> ManagedReservation<B, N> {
    /// Returns the exact reserved descriptor number.
    pub const fn fd(&self) -> c_int {
        self.fd
    }

    /// Completes every fallible admission needed to publish this exact number.
    pub fn prepare_publication(
        mut self,
        description: Arc<B::Description>,
    ) -> Result<ManagedPublication<B, N>, B::Error> {
        let descriptor_publication = B::begin_publication(&description)?;
        let reservation = self
            .reservation
            .take()
            .ok_or(B::map_error(FdTableError::StaleToken))?;
        // A failed admission can retire the last publishable OFD reference.
        // End the temporary write guard before dropping the descriptor token.
        let prepared = self
            .table
            .entries
            .write()
            .prepare_publication(reservation, description.clone());
        let table_publication = match prepared {
            Ok(publication) => publication,
            Err(error) => {
                self.reservation = Some(error.reservation);
                drop(descriptor_publication);
                return Err(B::map_error(error.error));
            }
        };
        Ok(ManagedPublication {
            table: Arc::clone(&self.table),
            fd: self.fd,
            description,
            table_publication: Some(table_publication),
            descriptor_publication: Some(descriptor_publication),
        })
    }

    /// Publishes the fully constructed description into this reserved number.
    /// Every failure occurs in preparation; final visibility is infallible.
    pub fn publish(self, description: Arc<B::Description>) -> Result<c_int, B::Error> {
        Ok(self.prepare_publication(description)?.commit())
    }
}

impl<B: FdLifecycle, const N: usize> ManagedPublication<B, N> {
    /// Returns the exact reserved descriptor number.
    pub const fn fd(&self) -> c_int {
        self.fd
    }

    /// Makes the exact prepared slot visible. No allocation, table selection,
    /// validation, or fallible operation remains at this point.
    pub fn commit(mut self) -> c_int {
        if let Some(publication) = self.descriptor_publication.take() {
            B::commit_publication(publication);
        }
        B::mark_open_committed(&self.description);
        if let Some(publication) = self.table_publication.take() {
            // The exact table lock makes the Pending -> Visible linearization
            // mutually exclusive with fork snapshots, close-on-exec scans,
            // and every other whole-table operation.
            let entries = self.table.entries.write();
            let _token = publication.commit();
            drop(entries);
        }
        self.fd
    }
}

impl<B: FdLifecycle, const N: usize> Drop for ManagedPublication<B, N> {
    fn drop(&mut self) {
        let Some(publication) = self.table_publication.take() else {
            return;
        };
        let detached = self.table.entries.write().cancel_prepared(publication);
        match detached {
            Ok(entry) => drop(entry),
            Err(error) => {
                B::invariant_error(error.error);
                drop(error.publication);
            }
        }
    }
}

impl<B: FdLifecycle, const N: usize> Drop for ManagedReservation<B, N> {
    fn drop(&mut self) {
        if let Some(reservation) = self.reservation.take()
            && let Err(error) = self.table.entries.write().cancel_reservation(reservation)
        {
            B::invariant_error(error);
        }
    }
}

impl<B: FdLifecycle, const N: usize> ManagedFdTable<B, N> {
    /// Creates an empty files table with a fresh global identity.
    pub fn new() -> Result<Self, B::Error> {
        let id = allocate_fd_table_id().map_err(B::map_error)?;
        Ok(Self {
            id,
            dnotify_cleanup: Mutex::new(None),
            entries: RwLock::new(LinuxFdTable::try_new(id).map_err(B::map_error)?),
        })
    }

    /// Copies visible descriptors into a new table with transactional reference accounting.
    pub fn fork_copy(&self) -> Result<Self, B::Error> {
        let id = allocate_fd_table_id().map_err(B::map_error)?;
        let destination = LinuxFdTable::try_new(id).map_err(B::map_error)?;
        let source = self.entries.read();
        let entries = source.fork_copy_into(destination).map_err(B::map_error)?;
        let mut committed = 0;
        let mut publication_error = None;
        for (_, entry) in entries.iter() {
            let publication = match B::begin_publication(entry.description()) {
                Ok(publication) => publication,
                Err(error) => {
                    publication_error = Some(error);
                    break;
                }
            };
            B::commit_publication(publication);
            committed += 1;
        }
        drop(source);
        if let Some(error) = publication_error {
            for (_, committed_entry) in entries.iter().take(committed) {
                B::descriptor_closed(committed_entry.description());
            }
            return Err(error);
        }
        Ok(Self {
            id,
            dnotify_cleanup: Mutex::new(None),
            entries: RwLock::new(entries),
        })
    }

    /// Returns the stable files-table identity shared by CLONE_FILES.
    pub const fn id(&self) -> FdTableId {
        self.id
    }

    /// Ensures final table teardown can be published without allocating from
    /// `Drop`. Only tables that have attempted to install dnotify state pay for
    /// this preallocated ownership node.
    pub fn prepare_dnotify_cleanup(&self) -> Result<(), B::Error> {
        if self.dnotify_cleanup.lock().is_some() {
            return Ok(());
        }
        let work = B::prepare_table_cleanup(self.id())?;
        let mut slot = self.dnotify_cleanup.lock();
        if slot.is_none() {
            *slot = Some(work);
            return Ok(());
        }
        drop(slot);
        drop(work);
        Ok(())
    }

    /// Revalidates that an fd still names the OFD observed before doing
    /// potentially blocking filesystem metadata work. The callback runs under
    /// only the short table read lock needed to linearize a registry update
    /// against close or replacement.
    pub fn with_same_description<R>(
        &self,
        fd: c_int,
        expected: B::DescriptionId,
        f: impl FnOnce(FdTableId, c_int, &Arc<B::Description>) -> Result<R, B::Error>,
    ) -> Result<R, B::Error> {
        let fd_number = fd_number::<B>(fd)?;
        let id = self.id();
        let entries = self.entries.read();
        let description = entries.get(fd_number).map_err(B::map_error)?.description();
        if B::description_id(description) != expected {
            return Err(B::map_error(FdTableError::BadDescriptor));
        }
        f(id, fd, description)
    }

    /// Publishes at the lowest free descriptor in the requested bounded range.
    pub fn add_at_least(
        &self,
        description: Arc<B::Description>,
        min_fd: usize,
        limit: usize,
        cloexec: bool,
    ) -> Result<c_int, B::Error> {
        let (result, cleanup) = self.install_description(
            &description,
            InstallTarget::Lowest {
                minimum: min_fd,
                limit,
            },
            cloexec,
        );
        drop(cleanup);
        result
    }

    /// Publish under an outer transaction gate, such as seccomp ADDFD+SEND.
    /// On return the table mutation is complete. Keep the cleanup alive until
    /// the gate is unlocked, **including on error**: a failed admission refund
    /// may itself be the last publication authority after a concurrent close.
    pub fn install_description(
        &self,
        description: &Arc<B::Description>,
        target: InstallTarget,
        cloexec: bool,
    ) -> (Result<c_int, B::Error>, impl Drop + '_) {
        if let InstallTarget::Exact(fd) = target
            && (fd.index() >= N || fd.get() > c_int::MAX as u32)
        {
            return (
                Err(B::map_error(FdTableError::BadDescriptor)),
                InstallCleanup::None,
            );
        }
        let publication = match B::begin_publication(description) {
            Ok(publication) => publication,
            Err(error) => return (Err(error), InstallCleanup::None),
        };
        let mut entries = self.entries.write();
        let flags = descriptor_flags(cloexec);
        let installed = match target {
            InstallTarget::Exact(fd) => entries.replace(fd, description.clone(), flags),
            InstallTarget::Lowest { minimum, limit } => entries
                .reserve(minimum, limit, flags)
                .and_then(|reservation| {
                    entries
                        .publish(reservation, description.clone())
                        .map(|token| (token, None))
                        .map_err(|error| error.error)
                }),
        };
        let (token, removed) = match installed {
            Ok(installed) => installed,
            Err(error) => {
                return (
                    Err(B::map_error(error)),
                    InstallCleanup::Refund(publication),
                );
            }
        };
        B::commit_publication(publication);
        B::mark_open_committed(description);
        let cleanup = if let Some(removed) = removed {
            let (description, _) = removed.into_parts();
            InstallCleanup::Displaced {
                table: self,
                watch: B::detach_watch(self.id, B::description_id(&description)),
                description: Some(description),
            }
        } else {
            InstallCleanup::None
        };
        (Ok(token.fd().get() as c_int), cleanup)
    }

    /// Reserves a number in this exact table, cancelling automatically on Drop.
    pub fn reserve(
        self: &Arc<Self>,
        min_fd: usize,
        limit: usize,
        cloexec: bool,
    ) -> Result<ManagedReservation<B, N>, B::Error> {
        let reservation = self
            .entries
            .write()
            .reserve(min_fd, limit.min(N), descriptor_flags(cloexec))
            .map_err(B::map_error)?;
        Ok(ManagedReservation {
            fd: reservation.fd().get() as c_int,
            table: Arc::clone(self),
            reservation: Some(reservation),
        })
    }

    /// Retains the OFD at a signed descriptor number.
    pub fn get_description(&self, fd: c_int) -> Result<Arc<B::Description>, B::Error> {
        let fd = fd_number::<B>(fd)?;
        self.entries
            .read()
            .get(fd)
            .map(|entry| Arc::clone(entry.description()))
            .map_err(B::map_error)
    }

    /// Takes queued-SCM custody while the source fd-table read lock still
    /// proves a live descriptor root. A concurrent close therefore cannot run
    /// `pre_close` in the gap between SCM fd lookup and queue publication.
    pub fn get_description_for_scm(&self, fd: c_int) -> Result<B::Custody, B::Error> {
        let fd = fd_number::<B>(fd)?;
        let entries = self.entries.read();
        let description = entries
            .get(fd)
            .map(|entry| Arc::clone(entry.description()))
            .map_err(B::map_error)?;
        Ok(B::acquire_custody(&description))
    }

    /// Publishes one file-like object into this exact files table.
    ///
    /// This is the table-bound counterpart of the scope-local convenience
    /// function below and is used by ioctl paths which captured a files
    /// snapshot at syscall entry.
    pub fn add_file_like(
        &self,
        file: B::File,
        cloexec: bool,
        max_nofile: usize,
    ) -> Result<c_int, B::Error> {
        let description = B::new_description(file)?;
        self.add_at_least(description, 0, max_nofile, cloexec)
    }

    /// Retains the OFD at an unsigned descriptor number.
    pub fn get_description_number(&self, fd: u32) -> Result<Arc<B::Description>, B::Error> {
        if fd as usize >= N {
            return Err(B::map_error(FdTableError::BadDescriptor));
        }
        self.entries
            .read()
            .get(FdNumber::new(fd))
            .map(|entry| Arc::clone(entry.description()))
            .map_err(B::map_error)
    }

    /// Produces an ordered, allocation-admitted snapshot for procfs without
    /// exposing the table lock or a second descriptor registry.
    pub fn try_fd_numbers(&self) -> Result<Vec<u32>, B::Error> {
        loop {
            let required = self.entries.read().len();
            let mut numbers = Vec::new();
            numbers
                .try_reserve_exact(required)
                .map_err(|_| B::map_error(FdTableError::NoMemory))?;
            let entries = self.entries.read();
            if entries.len() > numbers.capacity() {
                drop(entries);
                continue;
            }
            numbers.extend(entries.iter().map(|(fd, _)| fd.get()));
            return Ok(numbers);
        }
    }

    /// Returns the descriptor-local close-on-exec flag.
    pub fn get_cloexec(&self, fd: c_int) -> Result<bool, B::Error> {
        let fd = fd_number::<B>(fd)?;
        self.entries
            .read()
            .get(fd)
            .map(|entry| entry.flags().contains(DescriptorFlags::CLOSE_ON_EXEC))
            .map_err(B::map_error)
    }

    /// Changes the descriptor-local close-on-exec flag.
    pub fn set_cloexec(&self, fd: c_int, cloexec: bool) -> Result<(), B::Error> {
        let fd = fd_number::<B>(fd)?;
        self.entries
            .write()
            .set_close_on_exec(fd, cloexec)
            .map_err(B::map_error)
    }

    /// Marks visible descriptors in the inclusive range close-on-exec.
    pub fn mark_cloexec_range(&self, first: u32, last: u32) {
        self.entries
            .write()
            .mark_close_on_exec_range(FdNumber::new(first), FdNumber::new(last));
    }

    fn finish_close(&self, removed: &B::Closed) {
        let description = B::closed_description(removed);
        B::release_description_locks(description, self.id);
        B::flush_on_close(description);
        B::descriptor_closed(description);
        B::collect_cycles();
    }

    /// Detaches a descriptor and performs its lock-external close lifecycle.
    pub fn close(&self, fd: c_int) -> Result<B::Closed, B::Error> {
        let fd = fd_number::<B>(fd)?;
        let (entry, dnotify) = {
            let mut entries = self.entries.write();
            let entry = entries.close(fd).map_err(B::map_error)?;
            let dnotify = B::detach_watch(self.id, B::description_id(entry.description()));
            (entry, dnotify)
        };
        drop(dnotify);
        let (description, _) = entry.into_parts();
        let removed = B::closed(description);
        self.finish_close(&removed);
        Ok(removed)
    }

    /// Closes only if the number still identifies the expected OFD.
    pub fn close_if_same(&self, fd: c_int, expected: B::DescriptionId) -> Option<B::Closed> {
        let fd = FdNumber::from_i32(fd)?;
        let (entry, dnotify) = {
            let mut entries = self.entries.write();
            if !matches!(
                entries.get(fd),
                Ok(entry) if B::description_id(entry.description()) == expected
            ) {
                return None;
            }
            let entry = entries.close(fd).ok()?;
            let dnotify = B::detach_watch(self.id, B::description_id(entry.description()));
            (entry, dnotify)
        };
        drop(dnotify);
        let (description, _) = entry.into_parts();
        let removed = B::closed(description);
        self.finish_close(&removed);
        Some(removed)
    }

    /// Close a numeric range in ascending order without allocating a table-sized
    /// batch. As in Linux __range_close(), callbacks may use the table between
    /// removals: an fd reused below the cursor must not be closed a second time.
    /// This is deliberately not the atomic close-on-exec detach operation.
    pub fn close_range(&self, mut first: u32, last: u32) {
        while first <= last {
            let (fd, entry, watch) = {
                let mut entries = self.entries.write();
                let Some((fd, entry)) = entries.take_next_in_range(
                    FdNumber::new(first), FdNumber::new(last),
                ) else {
                    break;
                };
                let watch = B::detach_watch(self.id, B::description_id(entry.description()));
                (fd.get(), entry, watch)
            };
            drop(watch);
            let (description, _) = entry.into_parts();
            let closed = B::closed(description);
            self.finish_close(&closed);
            drop(closed);
            let Some(next) = fd.checked_add(1) else { break };
            first = next;
        }
    }

    /// Prepares a table-bound, full-capacity close-on-exec transaction.
    pub fn prepare_cloexec(self: &Arc<Self>) -> Result<ManagedCloseOnExec<B, N>, B::Error> {
        let table_entries = self
            .entries
            .read()
            .prepare_close_on_exec()
            .map_err(B::map_error)?;
        let mut descriptors = Vec::new();
        descriptors
            .try_reserve_exact(N)
            .map_err(|_| B::map_error(FdTableError::NoMemory))?;
        let mut dnotify = Vec::new();
        dnotify
            .try_reserve_exact(N)
            .map_err(|_| B::map_error(FdTableError::NoMemory))?;
        Ok(ManagedCloseOnExec {
            table: Arc::clone(self),
            table_entries,
            descriptors,
            dnotify,
        })
    }

    /// Closes every visible descriptor after admitting all cleanup storage.
    pub fn close_all(&self) -> Result<ManagedCloseBatch<B>, B::Error> {
        let mut removed = ManagedCloseBatch::with_capacity(N)?;
        {
            let mut entries = self.entries.write();
            entries
                .close_all(removed.table_entries_mut()?)
                .map_err(B::map_error)?;
            for entry in removed
                .table_entries
                .as_ref()
                .ok_or(B::map_error(FdTableError::StaleToken))?
                .entries()
            {
                if let Some(mark) = B::detach_watch(self.id, B::description_id(entry.description()))
                {
                    removed.dnotify.push(mark);
                }
            }
        }
        removed.finish_dnotify();
        removed.finish_table_entries()?;
        for descriptor in &removed.descriptors {
            self.finish_close(descriptor);
        }
        Ok(removed)
    }

    /// Atomically duplicates a live descriptor over the exact target number.
    pub fn dup_replace(
        &self,
        old_fd: c_int,
        new_fd: c_int,
        cloexec: bool,
    ) -> Result<Option<B::Closed>, B::Error> {
        let old_fd = fd_number::<B>(old_fd)?;
        let new_fd = fd_number::<B>(new_fd)?;
        if new_fd.index() >= N {
            return Err(B::map_error(FdTableError::BadDescriptor));
        }
        if old_fd == new_fd {
            self.entries.read().get(old_fd).map_err(B::map_error)?;
            return Ok(None);
        }
        let (entry, dnotify) = {
            let mut entries = self.entries.write();
            let source = Arc::clone(entries.get(old_fd).map_err(B::map_error)?.description());
            let publication = B::begin_publication(&source)?;
            let duplicated = entries.duplicate_replace(old_fd, new_fd, descriptor_flags(cloexec));
            let (_, removed) = match duplicated {
                Ok(result) => result,
                Err(error) => {
                    drop(entries);
                    drop(publication);
                    return Err(B::map_error(error));
                }
            };
            B::commit_publication(publication);
            let dnotify = if let Some(removed) = removed.as_ref() {
                B::detach_watch(self.id, B::description_id(removed.description()))
            } else {
                None
            };
            (removed, dnotify)
        };
        drop(dnotify);
        let removed = entry.map(|entry| {
            let (description, _) = entry.into_parts();
            B::closed(description)
        });
        if let Some(descriptor) = removed.as_ref() {
            self.finish_close(descriptor);
        }
        Ok(removed)
    }
}

impl<B: FdLifecycle, const N: usize> ManagedCloseOnExec<B, N> {
    /// Detaches and finishes all descriptors currently marked close-on-exec.
    /// The exact table lock serializes this commit with descriptor publication,
    /// fork snapshots, flag changes, and other whole-table operations.
    pub fn commit(mut self) {
        let committed = {
            let mut entries = self.table.entries.write();
            let committed = entries.commit_close_on_exec(self.table_entries);
            for entry in committed.entries() {
                if let Some(mark) =
                    B::detach_watch(self.table.id, B::description_id(entry.description()))
                {
                    self.dnotify.push(mark);
                }
            }
            committed
        };
        drop(self.dnotify);
        for entry in committed.into_entries() {
            let (description, _) = entry.into_parts();
            self.descriptors.push(B::closed(description));
        }
        for descriptor in &self.descriptors {
            self.table.finish_close(descriptor);
        }
    }
}

impl<B: FdLifecycle, const N: usize> Drop for ManagedFdTable<B, N> {
    fn drop(&mut self) {
        // Also cover unpublished/test tables with no task slot. Drop the
        // files_struct lock ownership before any final close notifications.
        B::release_table_locks(self.id);
        let entries = self.entries.get_mut();
        for fd in 0..N {
            if let Ok(entry) = entries.close(FdNumber::new(fd as u32)) {
                // `get_mut()` above proves the table lock is unheld (Drop owns
                // the only reference), so `flush_on_close()` may take its own
                // subsystem locks — the mqueue hook locks the queue — without
                // deadlock, exactly like `finish_close()` does for a published
                // table.
                B::flush_on_close(entry.description());
                B::descriptor_closed(entry.description());
                drop(entry);
            }
        }
        if let Some(work) = self.dnotify_cleanup.get_mut().take() {
            B::publish_table_cleanup(work);
        }
    }
}

#[cfg(test)]
mod tests;
