use alloc::{boxed::Box, borrow::Cow, sync::Arc, vec::Vec};
use core::ffi::{c_int, c_ulong, c_void};

use axerrno::{AxError, AxResult};
use axfs_ng_vfs::{
    DeviceId, Filesystem, FsPath, FsPathBuf, Location, MetadataCapabilities, Timestamp, WritebackErrorState,
};
use axio::prelude::*;
use axpoll::Pollable;
use axsync::Mutex;
use axtask::{AxTaskRef, current};
use downcast_rs::{DowncastSync, impl_downcast};
use kspin::SpinNoIrq;
use linux_raw_sys::general::{
    RLIMIT_NOFILE, S_IFDIR, S_IFIFO, S_IFMT, S_IFREG, S_IFSOCK, STATX_BASIC_STATS,
    STATX_BTIME, STATX_DIOALIGN, STATX_MNT_ID, stat, statx, statx_timestamp,
};
use tk_linux_io_uring::{IssuedRequest, RequestId, TerminalCause};

use super::{
    FileHandle, OfdIoStatus, add_file_like, current_fd_table, fd_table::FdTable, get_typed_file,
};
pub use crate::mm::SharedPages;
use crate::mm::{DeferredMappingFinalizer, MappingFinalizer};
use tk_linux_kapi::{
    mm::{VmAreaStruct, VmFault, VmOperationsStruct},
    types::Page,
};

/// LinuxKPI VM operations bound to one `SharedPages` backing for deferred
/// framebuffer I/O. This is deliberately narrower than a general VMA hook:
/// it is for shared 4 KiB framebuffer/GEM pages whose fault callback returns
/// the same physical page that the core shared backing owns.
///
/// The fault and `page_mkwrite` callbacks run from `FaultSession` outside the
/// owning address-space lock. `owner` keeps every pointer reachable from the
/// VMA file/private data and operation table alive. The binding is cloned by
/// existing backend split/fork operations; final close runs once after the
/// last fragment is retired.
pub struct SharedMmapOps {
    pages: Arc<SharedPages>,
    vm_ops: *const VmOperationsStruct,
    vm_mm: *mut c_void,
    vm_file: *mut tk_linux_kapi::types::File,
    vm_private_data: *mut c_void,
    mapping: *mut c_void,
    vm_flags: c_ulong,
    template_pgoff: c_ulong,
    _cleanup: DeferredMappingFinalizer,
    /// One LinuxKPI page reference per backing page that has faulted. The
    /// SharedPages lease pins the physical frame; these references additionally
    /// keep `struct page` identities cached by fbdev valid until final close.
    page_refs: Arc<SpinNoIrq<Vec<usize>>>,
}

// SAFETY: the cleanup finalizer pins raw file/context pointers through the
// last callback and the cached page-reference vector is spinlock protected.
unsafe impl Send for SharedMmapOps {}
// SAFETY: callbacks may run concurrently and serialize their own state; all
// mutable page-reference metadata is protected by `page_refs`.
unsafe impl Sync for SharedMmapOps {}

struct SharedMmapCleanup {
    vm_ops: *const VmOperationsStruct,
    vm_file: *mut tk_linux_kapi::types::File,
    vm_mm: *mut c_void,
    vm_private_data: *mut c_void,
    vm_flags: c_ulong,
    template_start: c_ulong,
    template_end: c_ulong,
    template_pgoff: c_ulong,
    owner: Arc<dyn core::any::Any + Send + Sync>,
    page_refs: Arc<SpinNoIrq<Vec<usize>>>,
}

// SAFETY: the callback table is immutable and cached page refs are protected
// by a spinlock; finalization runs once in task context.
unsafe impl Send for SharedMmapCleanup {}
// SAFETY: `SharedMmapCleanup` accesses the immutable callback table and protects cached page
// references behind a spinlock. Concurrent read-only references across threads cannot cause data races.
unsafe impl Sync for SharedMmapCleanup {}

impl MappingFinalizer for SharedMmapCleanup {
    fn as_any(&self) -> &dyn core::any::Any {
        self
    }

    fn finalize(self: Box<Self>) {
        let mut vma = VmAreaStruct::empty();
        vma.vm_start = self.template_start;
        vma.vm_end = self.template_end;
        vma.vm_mm = self.vm_mm;
        // SAFETY: `self.vm_flags` contains valid VM flags configured during VMA binding.
        // `vm_get_page_prot` translates these architectural flags into page protection bits.
        vma.vm_page_prot = unsafe { tk_linux_kapi::mm::vm_get_page_prot(self.vm_flags) };
        vma.vm_flags = self.vm_flags;
        vma.vm_ops = self.vm_ops;
        vma.vm_pgoff = self.template_pgoff;
        vma.vm_file = self.vm_file;
        vma.vm_private_data = self.vm_private_data;
        // SAFETY: `self.owner` keeps `vm_ops` alive throughout finalization, and `vm_ops` was verified
        // non-null during `from_vma`. Accessing the immutable operations table is safe.
        if let Some(close) = unsafe { (*self.vm_ops).close } {
            // SAFETY: `close` is the provider's VMA close callback, called with a synthesized `vma`
            // matching the template attributes established when the mapping was bound.
            unsafe { close(&mut vma) };
        }
        for page in self.page_refs.lock().drain(..) {
            if page != 0 {
                // SAFETY: `page` represents an acquired reference stored by `retain_fault_page`.
                // Releasing it via `put_page` balances the reference held for the mapping's lifetime.
                unsafe { tk_linux_kapi::shmem::put_page(page as *mut Page) };
            }
        }
        // `owner` stays live across both close and page-reference cleanup and
        // is released when this boxed finalizer returns to the policy worker.
    }
}

impl SharedMmapOps {
    /// Bind the operations installed by `fb_deferred_io_mmap()` to real
    /// shared-page backing. The mmap callback must have acquired the one VMA
    /// reference that its `close` callback releases.
    ///
    /// # Safety
    /// `vma` must be live and initialized by the provider's mmap callback.
    /// `owner` must keep `vm_file`, `vm_private_data`, and `vm_ops` valid until
    /// this binding is dropped. The callback's page references must identify
    /// pages in `pages` at the same backing offsets.
    pub unsafe fn from_vma(
        pages: Arc<SharedPages>,
        vma: &VmAreaStruct,
        owner: Arc<dyn core::any::Any + Send + Sync>,
    ) -> AxResult<Arc<Self>> {
        if !pages.is_fixed()
            || pages.page_size() != axhal::paging::PageSize::Size4K
            || vma.vm_ops.is_null()
            || vma.vm_file.is_null()
            // SAFETY: `vma.vm_file` was checked non-null above, and caller guarantees `vma` is live
            // and initialized by the provider's mmap callback.
            || unsafe { (*vma.vm_file).f_mapping.is_null() }
        {
            return Err(AxError::InvalidInput);
        }
        // SAFETY: `vma.vm_ops` was verified non-null above, and caller guarantees `owner` keeps
        // `vm_ops` valid and pinned for the duration of the binding.
        let vm_ops = unsafe { &*vma.vm_ops };
        if vma.vm_flags & tk_linux_kapi::mm::VM_SHARED == 0
            || vm_ops.fault.is_none()
            || (vm_ops.page_mkwrite.is_none() && vm_ops.pfn_mkwrite.is_none())
            || vm_ops.close.is_none()
        {
            return Err(AxError::OperationNotSupported);
        }
        let mut page_refs = Vec::new();
        page_refs
            .try_reserve_exact(pages.len())
            .map_err(|_| AxError::NoMemory)?;
        page_refs.resize(pages.len(), 0);
        let page_refs = Arc::try_new(SpinNoIrq::new(page_refs)).map_err(|_| AxError::NoMemory)?;
        let finalizer: Box<dyn MappingFinalizer> = Box::try_new(SharedMmapCleanup {
            vm_ops: vma.vm_ops,
            vm_file: vma.vm_file,
            vm_mm: vma.vm_mm,
            vm_private_data: vma.vm_private_data,
            vm_flags: vma.vm_flags,
            template_start: vma.vm_start,
            template_end: vma.vm_end,
            template_pgoff: vma.vm_pgoff,
            owner,
            page_refs: page_refs.clone(),
        })
        .map_err(|_| AxError::NoMemory)?;
        let cleanup = DeferredMappingFinalizer::try_new(finalizer)?;
        Arc::try_new(Self {
            pages,
            vm_ops: vma.vm_ops,
            vm_mm: vma.vm_mm,
            vm_file: vma.vm_file,
            vm_private_data: vma.vm_private_data,
            // SAFETY: `vma.vm_file` was verified non-null above, and caller ensures `vma` and its
            // file structure remain live during `from_vma`.
            mapping: unsafe { (*vma.vm_file).f_mapping },
            vm_flags: vma.vm_flags,
            template_pgoff: vma.vm_pgoff,
            _cleanup: cleanup,
            page_refs,
        })
        .map_err(|_| AxError::NoMemory)
    }

    pub fn pages(&self) -> &Arc<SharedPages> {
        &self.pages
    }

    /// Stable `file->f_mapping` identity supplied by the provider. It is used
    /// only for equality while walking SharedPages aliases; it is never
    /// dereferenced by the core MM.
    pub const fn mapping_cookie(&self) -> *mut c_void {
        self.mapping
    }

    pub(crate) const fn template_pgoff(&self) -> c_ulong {
        self.template_pgoff
    }

    pub const fn vm_flags(&self) -> c_ulong {
        self.vm_flags
    }

    /// Checks that a callback's VMA still identifies this exact binding.
    ///
    /// # Safety
    /// `vma` and its `vm_file` pointer must remain live for the check.
    pub(crate) unsafe fn matches_vma(&self, vma: &VmAreaStruct) -> bool {
        if vma.vm_file.is_null() {
            return false;
        }
        let access_flags = tk_linux_kapi::mm::VM_READ
            | tk_linux_kapi::mm::VM_WRITE
            | tk_linux_kapi::mm::VM_EXEC;
        vma.vm_ops == self.vm_ops
            && vma.vm_mm == self.vm_mm
            && vma.vm_private_data == self.vm_private_data
            // SAFETY: `vma.vm_file` was checked non-null above, and caller guarantees `vma` and its
            // `vm_file` pointer remain live for the check.
            && unsafe { (*vma.vm_file).f_mapping == self.mapping }
            && (vma.vm_flags & !access_flags) == (self.vm_flags & !access_flags)
    }

    pub(crate) fn vm_area(
        &self,
        start: c_ulong,
        end: c_ulong,
        pgoff: c_ulong,
        vm_flags: c_ulong,
    ) -> VmAreaStruct {
        let mut vma = VmAreaStruct::empty();
        vma.vm_start = start;
        vma.vm_end = end;
        vma.vm_mm = self.vm_mm;
        let access_flags = tk_linux_kapi::mm::VM_READ
            | tk_linux_kapi::mm::VM_WRITE
            | tk_linux_kapi::mm::VM_EXEC;
        vma.vm_flags = (vm_flags & access_flags) | (self.vm_flags & !access_flags);
        // SAFETY: `vma.vm_flags` is a valid combination of VM access and attribute flags.
        // `vm_get_page_prot` translates architectural VM flags into page protections.
        vma.vm_page_prot = unsafe { tk_linux_kapi::mm::vm_get_page_prot(vma.vm_flags) };
        vma.vm_ops = self.vm_ops;
        vma.vm_pgoff = pgoff;
        vma.vm_file = self.vm_file;
        vma.vm_private_data = self.vm_private_data;
        vma
    }

    pub(crate) unsafe fn call_fault(&self, fault: &mut VmFault) -> u32 {
        // SAFETY: `self.vm_ops` is kept alive by `owner` via `self._cleanup`. Accessing the
        // immutable `fault` function pointer from the driver's ops table is safe.
        let Some(callback) = (unsafe { (*self.vm_ops).fault }) else {
            return tk_linux_kapi::mm::VM_FAULT_SIGBUS;
        };
        // SAFETY: Caller guarantees `fault` is a live, properly initialized `VmFault` descriptor.
        // `callback` is the driver's registered fault handler invoked in accordance with Linux VM conventions.
        unsafe { callback(fault) }
    }

    pub(crate) unsafe fn call_page_mkwrite(&self, fault: &mut VmFault) -> u32 {
        // SAFETY: `self.vm_ops` is kept alive by `owner` via `self._cleanup`. Accessing the
        // immutable `page_mkwrite` function pointer from the driver's ops table is safe.
        let Some(callback) = (unsafe { (*self.vm_ops).page_mkwrite }) else {
            return tk_linux_kapi::mm::VM_FAULT_SIGBUS;
        };
        // SAFETY: Caller guarantees `fault` is a live, properly initialized `VmFault` descriptor.
        // `callback` is the driver's registered page_mkwrite handler invoked with VMA write context.
        unsafe { callback(fault) }
    }

    pub(crate) unsafe fn call_pfn_mkwrite(&self, fault: &mut VmFault) -> u32 {
        // SAFETY: `self.vm_ops` is kept alive by `owner` via `self._cleanup`. Accessing the
        // immutable `pfn_mkwrite` function pointer from the driver's ops table is safe.
        let Some(callback) = (unsafe { (*self.vm_ops).pfn_mkwrite }) else {
            return tk_linux_kapi::mm::VM_FAULT_SIGBUS;
        };
        // SAFETY: Caller guarantees `fault` is a live, properly initialized `VmFault` descriptor.
        // `callback` is the driver's registered pfn_mkwrite handler.
        unsafe { callback(fault) }
    }

    pub(crate) fn has_page_mkwrite(&self) -> bool {
        // SAFETY: `self.vm_ops` is kept alive and pinned by `owner` via `self._cleanup`.
        // Reading the immutable callback pointer from the driver's operations table is safe.
        unsafe { (*self.vm_ops).page_mkwrite.is_some() }
    }

    /// Takes ownership of the page reference returned by a fault callback,
    /// caches one stable `struct page` identity per backing index, and returns
    /// a temporary reference for the current callback/PTE commit.
    pub(crate) fn retain_fault_page(
        &self,
        index: usize,
        page: *mut Page,
        expected_paddr: usize,
    ) -> AxResult<SharedMmapPageRef> {
        if page.is_null() || index >= self.pages.len() {
            if !page.is_null() {
                // SAFETY: `page` is a non-null reference returned by the driver's fault callback.
                // Calling `put_page` releases the acquired reference on the error path.
                unsafe { tk_linux_kapi::shmem::put_page(page) };
            }
            return Err(AxError::BadAddress);
        }
        // SAFETY: `page` is non-null and represents a valid `Page` returned by the driver's fault
        // callback. `try_page_to_phys` safely queries its physical address without mutating it.
        if unsafe { tk_linux_kapi::shmem::try_page_to_phys(page) } != Some(expected_paddr) {
            // SAFETY: `page` was returned by the fault callback with an acquired reference.
            // Releasing it via `put_page` balances the reference when address verification fails.
            unsafe { tk_linux_kapi::shmem::put_page(page) };
            return Err(AxError::BadAddress);
        }
        let mut refs = self.page_refs.lock();
        if refs[index] == 0 {
            // Transfer the callback's reference to the VMA lifetime, and take
            // a second one for the in-flight callback/PTE publication.
            refs[index] = page as usize;
            // SAFETY: `page` is a valid `Page` returned by the fault callback and verified to match
            // the expected backing address. `get_page` increments its reference count for the caller.
            unsafe { tk_linux_kapi::shmem::get_page(page) };
            Ok(SharedMmapPageRef(page as usize))
        } else if refs[index] == page as usize {
            // The callback returned a fresh reference to the same registered
            // page; use it now and retain the original until final close.
            Ok(SharedMmapPageRef(page as usize))
        } else {
            // SAFETY: `page` was returned with an acquired reference by the fault callback. Calling
            // `put_page` releases it because `refs[index]` already holds a different registered page.
            unsafe { tk_linux_kapi::shmem::put_page(page) };
            Err(AxError::BadAddress)
        }
    }

    pub(crate) fn cached_page(&self, index: usize) -> Option<SharedMmapPageRef> {
        let refs = self.page_refs.lock();
        let page = *refs.get(index)?;
        if page == 0 {
            return None;
        }
        let page = page as *mut Page;
        // SAFETY: `page` is a valid `Page` pointer previously registered and kept alive in `self.page_refs`.
        // `get_page` increments its reference count to return a new reference to the caller.
        unsafe { tk_linux_kapi::shmem::get_page(page) };
        Some(SharedMmapPageRef(page as usize))
    }
}

/// Temporary LinuxKPI page reference held across a fault callback and PTE
/// installation. The mapping binding separately keeps one page reference
/// alive until final VMA close for fbdev's retained page-ref entries.
pub(crate) struct SharedMmapPageRef(usize);

impl SharedMmapPageRef {
    pub(crate) fn page(&self) -> *mut Page {
        self.0 as *mut Page
    }

    pub(crate) fn paddr(&self) -> usize {
        // SAFETY: `self.page()` is a valid, refcounted `Page` pointer kept alive by `SharedMmapPageRef`.
        // `page_to_phys` safely converts the valid page into its physical address.
        unsafe { tk_linux_kapi::shmem::page_to_phys(self.page()) }
    }
}

impl Drop for SharedMmapPageRef {
    fn drop(&mut self) {
        // SAFETY: `self.page()` holds a reference acquired when `SharedMmapPageRef` was created.
        // Releasing it via `put_page` balances that reference.
        unsafe { tk_linux_kapi::shmem::put_page(self.page()) };
    }
}
use crate::{
    async_operation::AsyncOperation,
    mm::{AddrSpace, UserMemoryCapability},
    task::{AX_FILE_LIMIT, AsThread, Cred, ProcessData, Session},
};

#[derive(Debug, Clone, Copy)]
pub struct Kstat {
    pub dev: u64,
    pub mnt_id: u64,
    pub ino: u64,
    pub nlink: u32,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub blksize: u32,
    pub blocks: u64,
    pub rdev: DeviceId,
    pub attributes: u64,
    pub attributes_mask: u64,
    pub atime: Timestamp,
    pub btime: Timestamp,
    pub metadata_capabilities: MetadataCapabilities,
    pub mtime: Timestamp,
    pub ctime: Timestamp,
}

/// One provider-declared `IORING_OP_URING_CMD` command ABI.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UringCmdManifest {
    command: u32,
    allowed_flags: u32,
    iopoll: bool,
    cancellable: bool,
}

impl UringCmdManifest {
    pub const fn new(command: u32, allowed_flags: u32, iopoll: bool, cancellable: bool) -> Self {
        Self {
            command,
            allowed_flags,
            iopoll,
            cancellable,
        }
    }

    pub const fn command(self) -> u32 {
        self.command
    }
    pub const fn accepts_flags(self, flags: u32) -> bool {
        flags & !self.allowed_flags == 0
    }
    pub const fn iopoll(self) -> bool {
        self.iopoll
    }
    pub const fn cancellable(self) -> bool {
        self.cancellable
    }
}

/// Typed, copied `IORING_OP_URING_CMD` input delivered to an opt-in provider.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UringCmd {
    command: u32,
    flags: u32,
    payload: [u8; 16],
}

/// Single-use provider completion capability for an asynchronous URING_CMD.
/// The provider owns this value after successful submission; dropping it
/// without a completion fails the exact issued request instead of leaking a
/// terminal credit.
#[must_use]
pub struct UringCmdCompletion {
    ring: Arc<super::io_uring::IoUring>,
    issued: Option<IssuedRequest>,
    /// Retains the submission's exact OFD through provider completion.
    _file: Option<super::io_uring::IoUringFileLease>,
    iopoll: bool,
}

impl UringCmdCompletion {
    pub(crate) fn new(
        ring: Arc<super::io_uring::IoUring>,
        issued: IssuedRequest,
        file: Option<super::io_uring::IoUringFileLease>,
        iopoll: bool,
    ) -> Self {
        Self {
            ring,
            issued: Some(issued),
            _file: file,
            iopoll,
        }
    }

    pub fn complete(mut self, result: i32, flags: u32) -> AxResult<()> {
        let issued = self.issued.take().ok_or(AxError::BadState)?;
        self.ring
            .complete_uring_cmd(issued, TerminalCause::Completed, result, flags, self.iopoll)
    }

    pub fn fail(mut self, error: AxError) -> AxResult<()> {
        let issued = self.issued.take().ok_or(AxError::BadState)?;
        self.ring.complete_uring_cmd(
            issued,
            TerminalCause::PreparationFailed,
            -axerrno::LinuxError::from(error).code(),
            0,
            self.iopoll,
        )
    }
}

impl Drop for UringCmdCompletion {
    fn drop(&mut self) {
        let Some(issued) = self.issued.take() else {
            return;
        };
        let _ = self.ring.complete_uring_cmd(
            issued,
            TerminalCause::PreparationFailed,
            -axerrno::LinuxError::EIO.code(),
            0,
            self.iopoll,
        );
    }
}

impl UringCmd {
    pub const fn new(command: u32, flags: u32, payload: [u8; 16]) -> Self {
        Self {
            command,
            flags,
            payload,
        }
    }

    pub const fn command(self) -> u32 {
        self.command
    }
    pub const fn flags(self) -> u32 {
        self.flags
    }
    pub const fn payload(self) -> [u8; 16] {
        self.payload
    }
}

impl Default for Kstat {
    fn default() -> Self {
        Self {
            dev: 0,
            mnt_id: 0,
            ino: 0,
            nlink: 0,
            mode: 0,
            uid: 0,
            gid: 0,
            size: 0,
            blksize: 4096,
            blocks: 0,
            rdev: DeviceId::default(),
            attributes: 0,
            attributes_mask: 0,
            atime: Timestamp::ZERO,
            btime: Timestamp::ZERO,
            metadata_capabilities: MetadataCapabilities::default(),
            mtime: Timestamp::ZERO,
            ctime: Timestamp::ZERO,
        }
    }
}

impl From<Kstat> for stat {
    fn from(value: Kstat) -> Self {
        // SAFETY: valid for stat
        let mut stat: stat = unsafe { core::mem::zeroed() };
        stat.st_dev = value.dev as _;
        stat.st_ino = value.ino as _;
        stat.st_nlink = value.nlink as _;
        stat.st_mode = value.mode as _;
        stat.st_uid = value.uid as _;
        stat.st_gid = value.gid as _;
        stat.st_size = value.size as _;
        stat.st_blksize = value.blksize as _;
        stat.st_blocks = value.blocks as _;
        stat.st_rdev = value.rdev.0 as _;

        stat.st_atime = value.atime.seconds() as _;
        stat.st_atime_nsec = value.atime.subsec_nanos() as _;
        stat.st_mtime = value.mtime.seconds() as _;
        stat.st_mtime_nsec = value.mtime.subsec_nanos() as _;
        stat.st_ctime = value.ctime.seconds() as _;
        stat.st_ctime_nsec = value.ctime.subsec_nanos() as _;

        stat
    }
}

impl From<Kstat> for statx {
    fn from(value: Kstat) -> Self {
        // SAFETY: valid for statx
        let mut statx: statx = unsafe { core::mem::zeroed() };
        statx.stx_mask = STATX_BASIC_STATS;
        statx.stx_blksize = value.blksize as _;
        statx.stx_attributes = value.attributes;
        statx.stx_attributes_mask = value.attributes_mask;
        statx.stx_nlink = value.nlink as _;
        statx.stx_uid = value.uid as _;
        statx.stx_gid = value.gid as _;
        statx.stx_mode = value.mode as _;
        statx.stx_ino = value.ino as _;
        statx.stx_size = value.size as _;
        statx.stx_blocks = value.blocks as _;
        statx.stx_rdev_major = value.rdev.major();
        statx.stx_rdev_minor = value.rdev.minor();

        fn time_to_statx(time: &Timestamp) -> statx_timestamp {
            statx_timestamp {
                tv_sec: time.seconds() as _,
                tv_nsec: time.subsec_nanos() as _,
                __reserved: 0,
            }
        }
        statx.stx_atime = time_to_statx(&value.atime);
        if value.metadata_capabilities.birth_time {
            statx.stx_mask |= STATX_BTIME;
            statx.stx_btime = time_to_statx(&value.btime);
        }
        statx.stx_ctime = time_to_statx(&value.ctime);
        statx.stx_mtime = time_to_statx(&value.mtime);
        if value.mnt_id != 0 {
            statx.stx_mask |= STATX_MNT_ID;
            statx.stx_mnt_id = value.mnt_id;
        }

        let dev = DeviceId(value.dev);
        statx.stx_dev_major = dev.major();
        statx.stx_dev_minor = dev.minor();
        if let Some(alignment) = value.metadata_capabilities.direct_io_alignment {
            statx.stx_mask |= STATX_DIOALIGN;
            statx.stx_dio_mem_align = alignment.memory;
            statx.stx_dio_offset_align = alignment.offset;
        }

        statx
    }
}

pub trait WriteBuf: Write + IoBuf + IoBufMut {}
impl<T: Write + IoBuf + IoBufMut> WriteBuf for T {}
pub type IoDst<'a> = dyn WriteBuf + 'a;

pub trait ReadBuf: Read + IoBuf {}
impl<T: Read + IoBuf> ReadBuf for T {}
pub type IoSrc<'a> = dyn ReadBuf + 'a;

/// The immutable syscall-entry view carried through one ioctl operation.
///
/// Ioctl leaves must use this object for all caller-dependent state.  In
/// particular, the user-memory capability and files table are selected once
/// at dispatch and are never re-resolved through `current()` or a scope-local
/// fd lookup while an object implementation is running.
pub struct IoctlContext {
    user_memory: UserMemoryCapability,
    caller_task: AxTaskRef,
    caller_cred: Arc<Cred>,
    caller_process: Arc<ProcessData>,
    caller_session: Arc<Session>,
    files: Arc<FdTable>,
}

impl IoctlContext {
    /// Captures the caller object graph and the explicitly selected address
    /// space exactly once at syscall dispatch.
    pub(crate) fn new(aspace: Arc<Mutex<AddrSpace>>) -> Self {
        let caller_task = current().clone();
        let thread = caller_task.as_thread();
        let caller_process = thread.proc_data.clone();
        let caller_session = caller_process.proc.group().session();
        Self {
            user_memory: UserMemoryCapability::new(aspace),
            caller_cred: thread.current_cred(),
            caller_process,
            caller_session,
            caller_task,
            files: current_fd_table(),
        }
    }

    pub(crate) fn user_memory(&self) -> &UserMemoryCapability {
        &self.user_memory
    }

    pub(crate) fn caller_task(&self) -> &AxTaskRef {
        &self.caller_task
    }

    pub(crate) fn caller_cred(&self) -> &Arc<Cred> {
        &self.caller_cred
    }

    pub(crate) fn caller_process(&self) -> &Arc<ProcessData> {
        &self.caller_process
    }

    pub(crate) fn caller_session(&self) -> &Arc<Session> {
        &self.caller_session
    }

    pub(crate) fn files(&self) -> &Arc<FdTable> {
        &self.files
    }

    pub(crate) fn get_file_like(&self, fd: c_int) -> AxResult<FileHandle<dyn FileLike>> {
        let description = self.files.get_description(fd)?;
        Ok(FileHandle {
            file: description.inner.clone(),
            description,
        })
    }

    pub(crate) fn add_file_like(&self, file: Arc<dyn FileLike>, cloexec: bool) -> AxResult<c_int> {
        let max_nofile = self.caller_process.rlim.read()[RLIMIT_NOFILE]
            .current
            .min(AX_FILE_LIMIT as u64) as usize;
        self.files.add_file_like(file, cloexec, max_nofile)
    }
}

bitflags::bitflags! {
    /// Access requested for one file-owned mapping.
    ///
    /// This intentionally carries only the portable read/write/execute facts.
    /// Linux UAPI parsing remains in the syscall layer and architecture page
    /// table flags remain in the MM layer.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FileMmapProtection: u8 {
        const READ = 1 << 0;
        const WRITE = 1 << 1;
        const EXECUTE = 1 << 2;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileMmapSharing {
    Shared,
    Private,
}

/// Normalized, copied mmap input presented to a file-like object.
///
/// Construction proves that the byte geometry is nonempty, page aligned, and
/// cannot overflow. A returned plan therefore never has to reinterpret raw
/// userspace arguments while an address-space or page-table lock is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileMmapRequest {
    offset: u64,
    length: usize,
    page_size: usize,
    protection: FileMmapProtection,
    sharing: FileMmapSharing,
}

impl FileMmapRequest {
    pub fn try_new(
        offset: u64,
        length: usize,
        page_size: usize,
        protection: FileMmapProtection,
        sharing: FileMmapSharing,
    ) -> AxResult<Self> {
        if length == 0
            || page_size == 0
            || !page_size.is_power_of_two()
            || !length.is_multiple_of(page_size)
            || !offset.is_multiple_of(page_size as u64)
        {
            return Err(AxError::InvalidInput);
        }
        offset
            .checked_add(u64::try_from(length).map_err(|_| AxError::InvalidInput)?)
            .ok_or(AxError::InvalidInput)?;
        Ok(Self {
            offset,
            length,
            page_size,
            protection,
            sharing,
        })
    }

    pub const fn offset(self) -> u64 {
        self.offset
    }

    pub const fn length(self) -> usize {
        self.length
    }

    pub const fn page_size(self) -> usize {
        self.page_size
    }

    pub const fn protection(self) -> FileMmapProtection {
        self.protection
    }

    pub const fn sharing(self) -> FileMmapSharing {
        self.sharing
    }
}

/// One exact fixed-size region exported by a file-like object.
///
/// Regions are deliberately non-executable and cannot be resized. A file with
/// multiple disjoint regions keeps one value per accepted file offset and
/// returns the first matching prepared plan from [`Self::prepare`].
#[derive(Clone)]
pub struct FixedSharedMmapRegion {
    file_offset: u64,
    pages: Arc<SharedPages>,
    may_protect: FileMmapProtection,
    retain_description: bool,
}

impl FixedSharedMmapRegion {
    pub fn try_new(
        file_offset: u64,
        pages: Arc<SharedPages>,
        may_protect: FileMmapProtection,
    ) -> AxResult<Self> {
        Self::try_new_with_description_retention(file_offset, pages, may_protect, true)
    }

    /// Builds a region whose VMA retains only the exported shared pages, not
    /// the originating open file description. This is for anonymous control
    /// mappings such as io_uring, where the mapped pages remain valid after
    /// final close and retaining the ring would create a cycle through a
    /// registered buffer's address-space pin.
    pub fn try_new_detached(
        file_offset: u64,
        pages: Arc<SharedPages>,
        may_protect: FileMmapProtection,
    ) -> AxResult<Self> {
        Self::try_new_with_description_retention(file_offset, pages, may_protect, false)
    }

    fn try_new_with_description_retention(
        file_offset: u64,
        pages: Arc<SharedPages>,
        may_protect: FileMmapProtection,
        retain_description: bool,
    ) -> AxResult<Self> {
        let length = pages.total_bytes();
        let page_size = pages.page_size() as usize;
        if !pages.is_fixed()
            || (length == 0 && !pages.is_secret())
            || !file_offset.is_multiple_of(page_size as u64)
            || may_protect.contains(FileMmapProtection::EXECUTE)
        {
            return Err(AxError::InvalidInput);
        }
        file_offset
            .checked_add(u64::try_from(length).map_err(|_| AxError::InvalidInput)?)
            .ok_or(AxError::InvalidInput)?;
        Ok(Self {
            file_offset,
            pages,
            may_protect,
            retain_description,
        })
    }

    /// Validates one request and freezes every mapping fact into an owned plan.
    /// A different offset is not an error so an object can probe several
    /// disjoint regions without weakening validation for the selected region.
    pub fn prepare(&self, request: FileMmapRequest) -> AxResult<Option<PreparedFileMmap>> {
        if request.offset < self.file_offset {
            return Ok(None);
        }
        validate_fixed_shared_request(
            self.file_offset,
            self.pages.total_bytes(),
            self.pages.is_secret(),
            self.pages.page_size() as usize,
            self.may_protect,
            request,
        )?;
        Ok(Some(PreparedFileMmap {
            request,
            region_offset: self.file_offset,
            pages: self.pages.clone(),
            may_protect: self.may_protect,
            retain_description: self.retain_description,
            mapping_lifetime: None,
            shared_mmap_ops: None,
            excludes_fork_and_dump: false,
            cpu_cache_flags: axhal::paging::MappingFlags::empty(),
        }))
    }
}

fn validate_fixed_shared_request(
    expected_offset: u64,
    expected_length: usize,
    allow_beyond_end: bool,
    expected_page_size: usize,
    may_protect: FileMmapProtection,
    request: FileMmapRequest,
) -> AxResult {
    let Some(relative) = request.offset.checked_sub(expected_offset) else {
        return Err(AxError::InvalidInput);
    };
    // secretmem follows normal file mmap admission: a shared mapping may
    // extend past i_size.  Its fault handler rejects pages beyond EOF instead
    // of turning mmap itself into EINVAL.  Other fixed control mappings keep
    // their exact exported extent.
    if relative
        .checked_add(request.length as u64)
        .is_none_or(|end| end > expected_length as u64 && !allow_beyond_end)
        || request.page_size != expected_page_size
        || request.sharing != FileMmapSharing::Shared
    {
        return Err(AxError::InvalidInput);
    }
    if request.protection.contains(FileMmapProtection::EXECUTE)
        || !may_protect.contains(request.protection)
    {
        return Err(AxError::PermissionDenied);
    }
    Ok(())
}

/// Fully validated and allocation-free-to-bind file mapping plan.
///
/// Its fields are private to prevent a syscall adapter from changing geometry
/// or permissions after the owning [`FileLike`] accepted the request.
pub struct PreparedFileMmap {
    cpu_cache_flags: axhal::paging::MappingFlags,
    request: FileMmapRequest,
    region_offset: u64,
    pages: Arc<SharedPages>,
    may_protect: FileMmapProtection,
    retain_description: bool,
    mapping_lifetime: Option<Arc<dyn core::any::Any + Send + Sync>>,
    shared_mmap_ops: Option<Arc<SharedMmapOps>>,
    excludes_fork_and_dump: bool,
}

impl PreparedFileMmap {
    /// Immutable CPU memory type, distinct from userspace access permissions.
    /// A driver must establish the CPU palette and flush prior cached writes.
    pub(crate) fn with_cpu_cache_flags(mut self, flags: axhal::paging::MappingFlags) -> AxResult<Self> {
        use axhal::paging::MappingFlags as F;
        if flags.bits() & !(F::UNCACHED | F::WRITE_COMBINING).bits() != 0 ||
            flags.contains(F::UNCACHED | F::WRITE_COMBINING) { return Err(AxError::InvalidInput); }
        self.cpu_cache_flags = flags;
        Ok(self)
    }
    pub(crate) const fn cpu_cache_flags(&self) -> axhal::paging::MappingFlags { self.cpu_cache_flags }

    /// The plan and live VMA fragments alone retain this lease. Its Drop must
    /// be safe under the address-space lock (spin-only or deferred cleanup).
    pub(crate) fn with_mapping_lifetime(mut self, lease: Arc<dyn core::any::Any + Send + Sync>) -> Self {
        self.mapping_lifetime = Some(lease);
        self
    }

    /// Attaches the real framebuffer/GEM VM operations to this fixed shared
    /// backing. The callbacks and `SharedPages` must name the same physical
    /// object; PRIVATE mappings and non-4 KiB pages are deliberately refused.
    pub fn with_shared_mmap_ops(mut self, ops: Arc<SharedMmapOps>) -> AxResult<Self> {
        if self.request.sharing != FileMmapSharing::Shared
            || self.request.page_size != axhal::paging::PageSize::Size4K as usize
            || !Arc::ptr_eq(&self.pages, ops.pages())
            || self.shared_mmap_ops.is_some()
        {
            return Err(AxError::InvalidInput);
        }
        self.shared_mmap_ops = Some(ops);
        Ok(self)
    }

    pub(crate) fn take_shared_mmap_ops(&mut self) -> Option<Arc<SharedMmapOps>> {
        self.shared_mmap_ops.take()
    }
    pub(crate) fn with_excluded_fork_and_dump(mut self) -> Self {
        self.excludes_fork_and_dump = true;
        self
    }
    pub(crate) const fn excludes_fork_and_dump(&self) -> bool { self.excludes_fork_and_dump }
    pub(crate) fn take_mapping_lifetime(&mut self) -> Option<Arc<dyn core::any::Any + Send + Sync>> {
        self.mapping_lifetime.take()
    }

    pub(crate) const fn request(&self) -> FileMmapRequest {
        self.request
    }
    pub(crate) const fn region_offset(&self) -> u64 {
        self.region_offset
    }

    pub(crate) const fn pages(&self) -> &Arc<SharedPages> {
        &self.pages
    }

    pub(crate) const fn may_protect(&self) -> FileMmapProtection {
        self.may_protect
    }

    pub(crate) const fn retains_description(&self) -> bool {
        self.retain_description
    }

    pub(crate) fn into_pages(self) -> Arc<SharedPages> {
        self.pages
    }
}

#[allow(dead_code)]
pub trait FileLike: Pollable + DowncastSync {
    /// Linux `filp_close()`'s `->flush` step, run while the closed descriptor
    /// is still retained by its caller.
    ///
    /// `filp_close()` (`fs/open.c`) runs `file->f_op->flush` for `close(2)`,
    /// `close_range(2)`, the descriptor `dup2(2)` replaces, the close-on-exec
    /// sweep an `execve()` performs, and task exit. Unlike
    /// [`Self::final_close`] this is per *descriptor*, not per open file
    /// description, so it also runs while duplicates of the same OFD stay
    /// open. Implementations run in task context and may take the locks the
    /// subsystem's own close path takes.
    fn flush_on_close(&self) {}

    /// Runs at the task-context last-descriptor boundary, before the final
    /// descriptor reference is retired.  Unlike [`Self::final_close`], this
    /// hook may synchronously quiesce hardware owned by another CPU.  It is
    /// deliberately advisory: callers which cannot provide task context skip
    /// it and `final_close` remains the IRQ-safe fail-closed backstop.
    fn pre_close(&self) {}

    /// Runs exactly once when the final owner of an open file description
    /// releases it, while this object is still alive.
    ///
    /// This is not an fd-close hook: duplicated descriptors, forked fd
    /// tables, transferred descriptor owners, and VMA `vm_file` leases share
    /// one invocation. A mapping may therefore defer this notification until
    /// its final split/fork fragment is released. Implementations run in the
    /// context which drops the final OFD and must neither allocate nor block,
    /// sleep, acquire a sleeping lock, submit I/O, or otherwise depend on
    /// task context; in particular, they must remain safe if that context is
    /// an interrupt path.
    fn final_close(&self) {}

    /// Audited Linux access modes and installed data operations for this OFD.
    /// None leaves an unaudited provider's existing admission in place; a
    /// zero status word must never be guessed to mean every anon inode is
    /// read-only. Fixed-mode providers ignore the display flags here.
    fn io_capabilities(&self, _status_flags: u32) -> Option<tk_linux_fd::FileIoCapabilities> {
        None
    }

    fn read(&self, _dst: &mut IoDst) -> AxResult<usize> {
        Err(AxError::InvalidInput)
    }

    fn write(&self, _src: &mut IoSrc) -> AxResult<usize> {
        Err(AxError::InvalidInput)
    }

    /// Executes one read using a frozen, operation-local OFD status.
    ///
    /// `RWF_NOWAIT` is not an O_NONBLOCK mutation. Providers which can honor
    /// it override this hook with one genuinely nonblocking attempt; the
    /// default must not poll and then call legacy `read`, because readiness
    /// can disappear before that call and re-enter a blocking path.
    fn read_with_operation_status(&self, status: OfdIoStatus, dst: &mut IoDst) -> AxResult<usize> {
        if status.rwf_nowait() {
            return Err(AxError::OperationNotSupported);
        }
        self.read(dst)
    }

    /// Write-side counterpart of [`Self::read_with_operation_status`].
    fn write_with_operation_status(&self, status: OfdIoStatus, src: &mut IoSrc) -> AxResult<usize> {
        if status.rwf_nowait() {
            return Err(AxError::OperationNotSupported);
        }
        self.write(src)
    }

    fn stat(&self) -> AxResult<Kstat>;

    /// Returns the concrete VFS object retained by this open file
    /// description.  This is deliberately separate from
    /// [`Self::cachestat_location`]: objects such as named FIFOs have stable
    /// mount/idmap provenance but no page-cache mapping for `cachestat(2)`.
    fn vfs_location(&self) -> Option<&Location> {
        None
    }

    /// Linux cachestat(2) observes an object's page-cache mapping.  Objects
    /// without one behave like an empty mapping.
    fn cachestat(&self, _first_page: u64, _last_page: u64) -> AxResult<axfs::CachedFileCacheStat> {
        Ok(axfs::CachedFileCacheStat::default())
    }

    /// Returns the VFS inode checked by `cachestat(2)`.
    fn cachestat_location(&self) -> Option<&Location> {
        None
    }

    /// Classifies a cachestat mapping without filesystem-name matching.
    fn cachestat_is_hugetlbfs(&self) -> bool {
        false
    }

    /// Updates descriptor-owned timestamps for objects which do not have a VFS
    /// location (for example pipes and sockets).  VFS-backed files are updated
    /// through their inode setattr transaction instead.
    fn update_timestamps(
        &self,
        _atime: Option<Timestamp>,
        _mtime: Option<Timestamp>,
        _ctime: Timestamp,
    ) -> AxResult<()> {
        Err(AxError::OperationNotSupported)
    }

    /// Produces a stable byte pathname for procfs and other kernel adapters.
    ///
    /// Dynamic paths must reserve their storage fallibly and report
    /// `NoMemory`; user-triggered path rendering must never rely on
    /// `format!`, `to_string`, or another abort-on-OOM allocation.
    fn path(&self) -> AxResult<Cow<'_, FsPath>>;

    fn ioctl(&self, _context: &IoctlContext, _cmd: u32, _arg: usize) -> AxResult<usize> {
        Err(AxError::NotATty)
    }

    /// Explicit typed contract for `IORING_OP_URING_CMD`.  The empty default
    /// prevents generic file descriptors from accidentally treating a command
    /// SQE as an ioctl.
    fn uring_cmd_manifest(&self) -> &'static [UringCmdManifest] {
        &[]
    }

    /// Queues a manifest-validated command.  Successful submission transfers
    /// the sole issued completion token to the provider; it must later call
    /// `complete` or `fail` exactly once.
    fn submit_uring_cmd(
        &self,
        _command: UringCmd,
        completion: UringCmdCompletion,
    ) -> Result<(), (AxError, UringCmdCompletion)> {
        Err((AxError::OperationNotSupported, completion))
    }

    /// Non-blocking IOPOLL harvest hook. Providers queue completion tokens in
    /// `submit_uring_cmd`; this hook retires any completed commands without
    /// requiring an interrupt edge.
    fn harvest_uring_cmd(&self) -> AxResult<()> {
        Ok(())
    }

    /// Requests provider-side cancellation after io_uring has won the
    /// terminal credit. Providers must stop queue ownership and drop their
    /// completion token; a late `complete` then cannot publish a second CQE.
    fn cancel_uring_cmd(&self, _request: RequestId) {}

    /// Synchronizes the object's durable state.  This is a capability, rather
    /// than a classification by object kind: regular files, directories, and
    /// sync-capable pseudo/devices opt in explicitly while pipes and sockets
    /// retain Linux's `EINVAL` result.
    fn sync(&self, _data_only: bool) -> AxResult<()> {
        Err(AxError::InvalidInput)
    }

    /// Cooperative cancellation boundary for asynchronous sync providers.
    /// Backends that own a deeper request queue may override this to abort an
    /// in-flight flush; the default still makes cancellation visible before
    /// and after the provider boundary without invalidating its resources.
    fn sync_cancellable(&self, data_only: bool, operation: &AsyncOperation) -> AxResult<()> {
        if operation.cancellation_requested() {
            return Err(axerrno::LinuxError::ECANCELED.into());
        }
        self.sync(data_only)?;
        if operation.cancellation_requested() {
            Err(axerrno::LinuxError::ECANCELED.into())
        } else {
            Ok(())
        }
    }

    /// Non-VFS objects receive a private sequence.  Sync-capable VFS objects
    /// override this with their inode-owned source.
    fn writeback_error_state(&self) -> AxResult<Arc<WritebackErrorState>> {
        Arc::try_new(WritebackErrorState::default()).map_err(|_| AxError::NoMemory)
    }

    /// A filesystem anchor is intentionally independent of ordinary I/O
    /// permission. Even an O_PATH object may carry a mounted filesystem
    /// anchor; this does not bypass the syncfs syscall's fdget admission.
    ///
    /// `None` does not make syncfs fail: such objects have no dirty data and
    /// no backing store, which is exactly the pseudo-superblock (pipefs,
    /// sockfs, pidfs, anon_inodefs) that Linux resolves from the descriptor
    /// and syncs as a no-op.
    fn syncfs_filesystem(&self) -> Option<Filesystem> {
        None
    }

    /// Prepares an object-owned mapping without holding address-space or page
    /// table locks. Implementations must return a plan only after every
    /// fallible allocation and all object-specific validation have completed.
    fn prepare_mmap(&self, _request: FileMmapRequest) -> AxResult<Option<PreparedFileMmap>> {
        Ok(None)
    }

    fn nonblocking(&self) -> bool {
        false
    }

    /// Applies the object-specific part of an `O_NONBLOCK` transition.
    ///
    /// The open-file-description owns the status flag. Implementations whose
    /// I/O semantics do not depend on it must still opt in explicitly instead
    /// of inheriting a silent-success default.
    fn set_nonblocking(&self, nonblocking: bool) -> AxResult;

    fn from_fd(fd: c_int) -> AxResult<FileHandle<Self>>
    where
        Self: Sized + 'static,
    {
        get_typed_file(fd)
    }

    fn add_to_fd_table(self, cloexec: bool) -> AxResult<c_int>
    where
        Self: Sized + 'static,
    {
        add_file_like(Arc::try_new(self).map_err(|_| AxError::NoMemory)?, cloexec)
    }
}
impl_downcast!(sync FileLike);

pub(crate) fn try_owned_path(value: &FsPath) -> AxResult<FsPathBuf> {
    let mut owned = Vec::new();
    owned
        .try_reserve_exact(value.as_bytes().len())
        .map_err(|_| AxError::NoMemory)?;
    owned.extend_from_slice(value.as_bytes());
    Ok(FsPathBuf::from_vec(owned))
}

pub(crate) fn try_path_into_owned(path: Cow<'_, FsPath>) -> AxResult<FsPathBuf> {
    match path {
        Cow::Owned(path) => Ok(path),
        Cow::Borrowed(path) => try_owned_path(path),
    }
}

pub(crate) fn try_path_into_bytes(path: Cow<'_, FsPath>) -> AxResult<Vec<u8>> {
    match path {
        Cow::Owned(path) => Ok(path.into_vec()),
        Cow::Borrowed(path) => {
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(path.as_bytes().len())
                .map_err(|_| AxError::NoMemory)?;
            bytes.extend_from_slice(path.as_bytes());
            Ok(bytes)
        }
    }
}

/// Builds Linux's anonymous inode display form without an infallible format
/// allocation. Twenty decimal digits cover every `u64` inode value.
pub(crate) fn try_pseudo_inode_path(kind: &str, inode: u64) -> AxResult<Cow<'static, FsPath>> {
    let mut path = Vec::new();
    path.try_reserve_exact(kind.len().saturating_add(23))
        .map_err(|_| AxError::NoMemory)?;
    path.extend_from_slice(kind.as_bytes());
    path.extend_from_slice(b":[");

    let mut digits = [0u8; 20];
    let mut start = digits.len();
    let mut remaining = inode;
    loop {
        start -= 1;
        digits[start] = b'0' + (remaining % 10) as u8;
        remaining /= 10;
        if remaining == 0 {
            break;
        }
    }
    for digit in &digits[start..] {
        path.push(*digit);
    }
    path.push(b']');
    Ok(Cow::Owned(FsPathBuf::from_vec(path)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileLikeKind {
    Regular,
    Directory,
    Fifo,
    Socket,
    Other,
}

impl FileLikeKind {
    pub fn from_mode(mode: u32) -> Self {
        match mode & S_IFMT {
            S_IFREG => Self::Regular,
            S_IFDIR => Self::Directory,
            S_IFIFO => Self::Fifo,
            S_IFSOCK => Self::Socket,
            _ => Self::Other,
        }
    }

    pub fn from_file_like(file: &dyn FileLike) -> Self {
        file.stat()
            .map(|stat| Self::from_mode(stat.mode))
            .unwrap_or(Self::Other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mmap_request(
        offset: u64,
        length: usize,
        protection: FileMmapProtection,
        sharing: FileMmapSharing,
    ) -> FileMmapRequest {
        FileMmapRequest::try_new(offset, length, 0x1000, protection, sharing).unwrap()
    }

    #[test]
    fn pseudo_inode_paths_cover_decimal_boundaries_without_formatting() {
        assert_eq!(try_pseudo_inode_path("socket", 0).unwrap().as_bytes(), b"socket:[0]");
        assert_eq!(
            try_pseudo_inode_path("pipe", u64::MAX).unwrap().as_bytes(),
            b"pipe:[18446744073709551615]"
        );
    }

    #[test]
    fn borrowed_and_owned_path_snapshots_keep_exact_bytes() {
        assert_eq!(
            try_path_into_bytes(Cow::Borrowed(axfs_ng_vfs::FsPath::new(b"anon_inode:[eventfd]"))).unwrap(),
            b"anon_inode:[eventfd]"
        );
        assert_eq!(
            try_path_into_owned(Cow::Owned(try_owned_path(axfs_ng_vfs::FsPath::new(b"/tmp/file")).unwrap())).unwrap().as_bytes(),
            b"/tmp/file"
        );
    }

    #[test]
    fn file_mmap_request_rejects_unaligned_and_overflowing_geometry() {
        assert_eq!(
            FileMmapRequest::try_new(
                1,
                0x1000,
                0x1000,
                FileMmapProtection::READ,
                FileMmapSharing::Shared,
            ),
            Err(AxError::InvalidInput)
        );
        assert_eq!(
            FileMmapRequest::try_new(
                0,
                0x1001,
                0x1000,
                FileMmapProtection::READ,
                FileMmapSharing::Shared,
            ),
            Err(AxError::InvalidInput)
        );
        assert_eq!(
            FileMmapRequest::try_new(
                u64::MAX - 0xfff,
                0x2000,
                0x1000,
                FileMmapProtection::READ,
                FileMmapSharing::Shared,
            ),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn fixed_shared_plan_rejects_private_exec_and_out_of_range_requests() {
        let allowed = FileMmapProtection::READ | FileMmapProtection::WRITE;
        let accepted = mmap_request(
            0x20_000,
            0x3000,
            FileMmapProtection::READ | FileMmapProtection::WRITE,
            FileMmapSharing::Shared,
        );
        validate_fixed_shared_request(0x20_000, 0x3000, false, 0x1000, allowed, accepted).unwrap();

        let private = mmap_request(
            0x20_000,
            0x3000,
            FileMmapProtection::READ,
            FileMmapSharing::Private,
        );
        assert_eq!(
            validate_fixed_shared_request(0x20_000, 0x3000, false, 0x1000, allowed, private),
            Err(AxError::InvalidInput)
        );

        let executable = mmap_request(
            0x20_000,
            0x3000,
            FileMmapProtection::READ | FileMmapProtection::EXECUTE,
            FileMmapSharing::Shared,
        );
        assert_eq!(
            validate_fixed_shared_request(0x20_000, 0x3000, false, 0x1000, allowed, executable),
            Err(AxError::PermissionDenied)
        );

        let short = mmap_request(
            0x20_000,
            0x2000,
            FileMmapProtection::READ,
            FileMmapSharing::Shared,
        );
        assert_eq!(
            validate_fixed_shared_request(0x20_000, 0x3000, false, 0x1000, allowed, short),
            Ok(())
        );

        let wrong_offset = mmap_request(
            0x21_000,
            0x3000,
            FileMmapProtection::READ,
            FileMmapSharing::Shared,
        );
        assert_eq!(
            validate_fixed_shared_request(0x20_000, 0x3000, false, 0x1000, allowed, wrong_offset),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn fixed_shared_plan_accepts_the_page_rounded_backing_length() {
        let structure_end = 0x2345usize;
        let backing_length = structure_end.next_multiple_of(0x1000);
        let request = mmap_request(
            0,
            backing_length,
            FileMmapProtection::READ | FileMmapProtection::WRITE,
            FileMmapSharing::Shared,
        );
        validate_fixed_shared_request(
            0,
            backing_length,
            false,
            0x1000,
            FileMmapProtection::READ | FileMmapProtection::WRITE,
            request,
        )
        .unwrap();
        assert_eq!(
            FileMmapRequest::try_new(
                0,
                structure_end,
                0x1000,
                FileMmapProtection::READ,
                FileMmapSharing::Shared,
            ),
            Err(AxError::InvalidInput)
        );
    }

    #[test]
    fn secret_shared_plan_allows_mapping_past_logical_end() {
        let request = mmap_request(
            0x1000,
            0x3000,
            FileMmapProtection::READ | FileMmapProtection::WRITE,
            FileMmapSharing::Shared,
        );
        validate_fixed_shared_request(
            0,
            0x1000,
            true,
            0x1000,
            FileMmapProtection::READ | FileMmapProtection::WRITE,
            request,
        )
        .unwrap();
    }
}
