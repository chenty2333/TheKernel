// SPDX-License-Identifier: MIT
// Copyright 2026 TheKernel contributors. See ../../LICENSE-MIT.
//! LinuxKPI file-backed anonymous page cache for the source-order i915 GEM
//! translations.  The target kernel has no swap or tmpfs mount layer, so this
//! module owns zero-filled, page-aligned RAM pages until they are truncated or
//! their last reference is dropped.  Writeback cannot evict them: with no swap
//! device it leaves them dirty and reports the Linux no-swap result instead of
//! pretending that data was written.

#![allow(unsafe_code, non_camel_case_types, non_snake_case)]

use alloc::{
    alloc::{alloc, alloc_zeroed, dealloc},
    collections::BTreeMap,
};
use core::{
    cell::UnsafeCell,
    ffi::{CStr, c_char, c_int, c_long, c_ulong, c_void},
    hint::spin_loop,
    mem::{align_of, offset_of, size_of},
    ptr,
    sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering},
};

use crate::{
    config::{GFP_KERNEL, PAGE_SHIFT, PAGE_SIZE},
    print::{self, CFormatArg, DrmLogLevel},
    types::Page,
};

const ENOMEM: c_int = 12;
const EFAULT: c_int = 14;
const EINVAL: c_int = 22;
const EFBIG: c_int = 27;
const ENOSPC: c_int = 28;
const FMODE_READ: u32 = 1;
const FMODE_WRITE: u32 = 2;
const ITER_SOURCE: u32 = 1;
const WB_SYNC_ALL: c_int = 1;
const AOP_WRITEPAGE_ACTIVATE: c_int = 0x80000;
const MAX_FILE_SIZE: u64 = i64::MAX as u64;
const PAGE_BATCH_SIZE: usize = 15;
const PAGE_MAGIC: u64 = 0x544b_5041_4745_7631;

const PAGE_DIRTY: u32 = 1 << 0;
const PAGE_ACCESSED: u32 = 1 << 1;
const PAGE_UNEVICTABLE: u32 = 1 << 2;
const PAGE_MAPPED: u32 = 1 << 3;
const PAGE_UPTODATE: u32 = 1 << 4;
const PAGE_WRITEBACK: u32 = 1 << 5;
const PAGE_LOCKED: u32 = 1 << 6;

const PAGE_LAYOUT: core::alloc::Layout =
    match core::alloc::Layout::from_size_align(PAGE_SIZE, PAGE_SIZE) {
        Ok(layout) => layout,
        Err(_) => panic!("invalid page allocation layout"),
    };

struct SpinLock<T> {
    held: AtomicBool,
    value: UnsafeCell<T>,
}

unsafe impl<T: Send> Send for SpinLock<T> {}
unsafe impl<T: Send> Sync for SpinLock<T> {}

impl<T> SpinLock<T> {
    const fn new(value: T) -> Self {
        Self {
            held: AtomicBool::new(false),
            value: UnsafeCell::new(value),
        }
    }

    fn lock(&self) -> SpinLockGuard<'_, T> {
        while self
            .held
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            spin_loop();
        }
        SpinLockGuard { lock: self }
    }
}

struct SpinLockGuard<'a, T> {
    lock: &'a SpinLock<T>,
}

impl<T> core::ops::Deref for SpinLockGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        // SAFETY: the guard holds the lock for its lifetime.
        unsafe { &*self.lock.value.get() }
    }
}

impl<T> core::ops::DerefMut for SpinLockGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        // SAFETY: the guard holds the lock for its lifetime.
        unsafe { &mut *self.lock.value.get() }
    }
}

impl<T> Drop for SpinLockGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.held.store(false, Ordering::Release);
    }
}

/// Ordinary page: owns its own `PAGE_LAYOUT` allocation.
const PAGE_KIND_OWNED: u8 = 0;
/// Head subpage of a contiguous `alloc_pages(order > 0)` block; owns `block`.
const PAGE_KIND_COMPOUND_HEAD: u8 = 1;
/// Non-head subpage of a compound block; memory belongs to the head.
const PAGE_KIND_COMPOUND_TAIL: u8 = 2;
/// Pinned frame of another owner (user memory); never freed here.
const PAGE_KIND_FOREIGN: u8 = 3;
/// Largest order accepted by `alloc_pages()` (Linux MAX_PAGE_ORDER on x86_64).
const MAX_PAGE_ORDER: u32 = 10;
/// Linux `___GFP_DIRECT_RECLAIM_BIT` in the wt-dev configuration.
const GFP_DIRECT_RECLAIM: u32 = 1 << 10;

#[repr(C)]
struct PageRecord {
    magic: u64,
    address: *mut u8,
    physical: usize,
    refs: AtomicUsize,
    flags: AtomicU32,
    index: AtomicU64,
    mapping: AtomicPtr<AddressSpace>,
    next_by_page: *mut PageRecord,
    next_by_pfn: *mut PageRecord,
    kind: u8,
    order: u32,
    block: *mut u8,
}

unsafe impl Send for PageRecord {}

/// Both indices contain the same published records, protected by one lock.
/// Buckets provide locality, not a capacity limit: links live in the records,
/// so publication and retirement never allocate under the registry lock.
const REGISTRY_BUCKET_BITS: u32 = 12;
const REGISTRY_BUCKETS: usize = 1 << REGISTRY_BUCKET_BITS;

struct PageIndex<const PFN: bool> {
    heads: [*mut PageRecord; REGISTRY_BUCKETS],
}

impl<const PFN: bool> PageIndex<PFN> {
    const fn new() -> Self {
        Self {
            heads: [ptr::null_mut(); REGISTRY_BUCKETS],
        }
    }

    fn bucket(key: usize) -> usize {
        // Linux hash_64's multiplicative hash. Strip the fixed alignment
        // bits from page identities (PFNs are already frame numbers).
        let value = if PFN {
            key
        } else {
            key / align_of::<PageRecord>()
        };
        ((value as u64).wrapping_mul(0x61c8_8646_80b5_83eb) >> (64 - REGISTRY_BUCKET_BITS)) as usize
    }

    /// The record must be live. Callers never call this on a lookup key.
    unsafe fn key(record: *mut PageRecord) -> usize {
        if PFN {
            unsafe { (*record).physical >> PAGE_SHIFT }
        } else {
            record.addr()
        }
    }

    /// The record must be live, and the caller must serialize access to the
    /// corresponding index for any read or write through the returned link.
    unsafe fn next(record: *mut PageRecord) -> *mut *mut PageRecord {
        if PFN {
            unsafe { ptr::addr_of_mut!((*record).next_by_pfn) }
        } else {
            unsafe { ptr::addr_of_mut!((*record).next_by_page) }
        }
    }

    fn find(&self, key: usize) -> *mut PageRecord {
        let mut record = self.heads[Self::bucket(key)];
        while !record.is_null() {
            record_registry_probe();
            // SAFETY: Only live registered records are linked in a bucket.
            // Compare address keys rather than dereferencing the caller's key.
            unsafe {
                if Self::key(record) == key {
                    return record;
                }
                record = *Self::next(record);
            }
        }
        ptr::null_mut()
    }

    /// Insert a previously unpublished record with a unique key.
    unsafe fn link_new(&mut self, record: *mut PageRecord) {
        // SAFETY: A fresh record has valid storage and neither link is live.
        unsafe {
            let head = &mut self.heads[Self::bucket(Self::key(record))];
            *Self::next(record) = *head;
            *head = record;
        }
    }

    /// Unlink a known-live member using its immutable key.
    unsafe fn unlink(&mut self, record: *mut PageRecord) {
        // SAFETY: Look up the bucket while the record is still live. Walk
        // pointer slots belonging to this index under its exclusive borrow.
        unsafe {
            let mut link = ptr::from_mut(&mut self.heads[Self::bucket(Self::key(record))]);
            loop {
                let current = *link;
                assert!(!current.is_null(), "invalid PageRegistry membership");
                record_registry_probe();
                let next = Self::next(current);
                if current == record {
                    *link = *next;
                    *next = ptr::null_mut();
                    break;
                }
                link = next;
            }
        }
    }
}

struct PageRegistry {
    by_page: PageIndex<false>,
    by_pfn: PageIndex<true>,
    count: usize,
}

unsafe impl Send for PageRegistry {}

impl PageRegistry {
    const fn new() -> Self {
        Self {
            by_page: PageIndex::new(),
            by_pfn: PageIndex::new(),
            count: 0,
        }
    }

    fn find_pfn(&self, pfn: usize) -> *mut PageRecord {
        self.by_pfn.find(pfn)
    }

    /// Publish one fresh record, rejecting conflicting frame identities.
    unsafe fn try_publish(&mut self, record: *mut PageRecord) -> bool {
        let pfn = unsafe { (*record).physical >> PAGE_SHIFT };
        if !self.find_pfn(pfn).is_null() {
            return false;
        }
        // SAFETY: The caller owns the fresh record; no member with this PFN
        // exists and the exclusive registry borrow protects both transitions.
        unsafe { self.publish(record) };
        true
    }

    /// Publish a fresh record with a unique PFN. Its allocator already
    /// guarantees its address is distinct from all other live records.
    unsafe fn publish(&mut self, record: *mut PageRecord) {
        // SAFETY: The caller owns the record and has checked PFN uniqueness
        // under this same lock. Both indices are invisible until unlock.
        unsafe {
            self.by_page.link_new(record);
            self.by_pfn.link_new(record);
        }
        self.count += 1;
    }

    /// Retire a live member from both indices before freeing its memory.
    unsafe fn unlink(&mut self, record: *mut PageRecord) {
        // SAFETY: This is a known member, still live throughout both unlinks.
        unsafe {
            self.by_page.unlink(record);
            self.by_pfn.unlink(record);
        }
        self.count -= 1;
    }
}

static PAGE_REGISTRY: SpinLock<PageRegistry> = SpinLock::new(PageRegistry::new());

#[cfg(test)]
std::thread_local! {
    static REGISTRY_PROBES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

#[inline]
fn record_registry_probe() {
    #[cfg(test)]
    REGISTRY_PROBES.set(REGISTRY_PROBES.get() + 1);
}

/// Linux `struct folio` uses `struct page` as its first member.  This target
/// keeps both as opaque pointer identities; `page_folio()` is therefore an
/// address-preserving conversion, while storage and accounting live in the
/// registered `PageRecord`.
#[repr(C)]
pub struct Folio {
    _opaque: [u8; 0],
}

/// The in-memory address-space state used by the anonymous shmem cache.
#[repr(C)]
pub struct AddressSpace {
    pages: SpinLock<BTreeMap<u64, usize>>,
    gfp_mask: AtomicU32,
    unevictable: AtomicBool,
    host: AtomicPtr<Inode>,
    writeback_index: AtomicU64,
}

impl AddressSpace {
    fn new() -> Self {
        Self {
            pages: SpinLock::new(BTreeMap::new()),
            gfp_mask: AtomicU32::new(GFP_KERNEL),
            unevictable: AtomicBool::new(false),
            host: AtomicPtr::new(ptr::null_mut()),
            writeback_index: AtomicU64::new(0),
        }
    }
}

/// Minimal inode owner for a LinuxKPI anonymous shmem file.
#[repr(C)]
pub struct Inode {
    pub mapping: *mut AddressSpace,
    pub size: AtomicU64,
    pub name: [u8; 32],
}

unsafe impl Send for Inode {}

/// Linux `struct file` prefix consumed by the i915 GEM transcription.
#[repr(C)]
pub struct File {
    pub _f_lock: [u8; 4],
    pub f_mode: u32,
    pub f_op: *const FileOperations,
    pub f_mapping: *mut AddressSpace,
    pub _private_data: *mut c_void,
    pub f_inode: *mut Inode,
    pub f_flags: u32,
    pub f_iocb_flags: u32,
    refs: AtomicUsize,
    name: [u8; 32],
}

unsafe impl Send for File {}

/// Linux `struct file_operations` prefix through `release` (v7.2.3 field
/// order, x86_64 offsets). Fields between `write_iter` and `release` that this
/// kernel never dispatches are kept as opaque pointer-sized slots so that
/// `release` sits at its Linux offset (120), matching the i915 GEM tables.
#[repr(C)]
pub struct FileOperations {
    pub owner: *mut c_void,
    pub fop_flags: u32,
    pub _pad: u32,
    pub _llseek: *const c_void,
    pub _read: *const c_void,
    pub _write: *const c_void,
    pub _read_iter: *const c_void,
    pub write_iter: Option<unsafe extern "C" fn(*mut Kiocb, *mut IovIter) -> isize>,
    pub _iopoll: *const c_void,
    pub _iterate_shared: *const c_void,
    pub _poll: *const c_void,
    pub _unlocked_ioctl: *const c_void,
    pub _compat_ioctl: *const c_void,
    pub _mmap: *const c_void,
    pub _open: *const c_void,
    pub _flush: *const c_void,
    /// Linux `->release(inode, file)`, run by the final `fput()`.
    pub release: Option<unsafe extern "C" fn(*mut Inode, *mut File) -> c_int>,
}

const _: [(); 120] = [(); offset_of!(FileOperations, release)];

impl FileOperations {
    /// A file table with every operation absent. Tables that define one
    /// operation spread this and set the field they need.
    pub const fn empty() -> Self {
        Self {
            owner: core::ptr::null_mut(),
            fop_flags: 0,
            _pad: 0,
            _llseek: core::ptr::null(),
            _read: core::ptr::null(),
            _write: core::ptr::null(),
            _read_iter: core::ptr::null(),
            write_iter: None,
            _iopoll: core::ptr::null(),
            _iterate_shared: core::ptr::null(),
            _poll: core::ptr::null(),
            _unlocked_ioctl: core::ptr::null(),
            _compat_ioctl: core::ptr::null(),
            _mmap: core::ptr::null(),
            _open: core::ptr::null(),
            _flush: core::ptr::null(),
            release: None,
        }
    }
}

unsafe impl Sync for FileOperations {}

/// Source-compatible writeback batch prefix.
#[repr(C)]
pub struct FolioBatch {
    pub nr: u8,
    pub i: u8,
    pub percpu_pvec_drained: bool,
    pub _pad: [u8; 5],
    pub folios: [*mut Folio; PAGE_BATCH_SIZE],
}

/// Fields of Linux `struct writeback_control` used by this i915 path.
#[repr(C)]
pub struct WritebackControl {
    pub nr_to_write: c_long,
    pub pages_skipped: c_long,
    pub range_start: u64,
    pub range_end: u64,
    pub sync_mode: c_int,
    pub _flags: u32,
    pub fbatch: FolioBatch,
    pub index: u64,
    pub saved_err: c_int,
    pub _cgroup_writeback: [u8; 64],
}

/// The `kiocb` prefix initialized by the synchronous i915 pwrite path.
#[repr(C)]
pub struct Kiocb {
    pub ki_filp: *mut File,
    pub ki_pos: i64,
    pub ki_complete: Option<unsafe extern "C" fn(*mut Kiocb, c_long)>,
    pub private: *mut c_void,
    pub ki_flags: c_int,
    pub ki_ioprio: u16,
    pub ki_write_stream: u8,
    pub _pad: u8,
    pub ki_waitq: *mut c_void,
}

/// Linux `iov_iter` storage used for an ubuf iterator.  The shape matches the
/// existing source prefix; the first four words carry the LinuxKPI state.
#[repr(C)]
pub struct IovIter {
    pub _opaque: [usize; 8],
}

/// Opaque vfsmount pointer accepted by shmem_file_setup_with_mnt().
#[repr(C)]
pub struct VfsMount {
    _opaque: [u8; 0],
}

const _: [(); 8] = [(); offset_of!(File, f_op)];
const _: [(); 16] = [(); offset_of!(File, f_mapping)];
const _: [(); 40] = [(); offset_of!(File, f_flags)];
const _: [(); 48] = [(); offset_of!(FileOperations, write_iter)];
const _: [(); 128] = [(); size_of::<FolioBatch>()];

static FILE_OPERATIONS: FileOperations = FileOperations {
    write_iter: Some(shmem_write_iter),
    ..FileOperations::empty()
};

unsafe fn alloc_object<T>(value: T) -> *mut T {
    let layout = core::alloc::Layout::new::<T>();
    let object = unsafe { alloc(layout) }.cast::<T>();
    if object.is_null() {
        return ptr::null_mut();
    }
    unsafe { object.write(value) };
    object
}

unsafe fn free_object<T>(object: *mut T) {
    if object.is_null() {
        return;
    }
    unsafe {
        ptr::drop_in_place(object);
        dealloc(object.cast(), core::alloc::Layout::new::<T>());
    }
}

fn phys_addr(address: *mut u8) -> usize {
    #[cfg(target_os = "none")]
    {
        axhal::mem::virt_to_phys((address as usize).into()).as_usize()
    }
    #[cfg(not(target_os = "none"))]
    {
        // Host-only unit models have no target page tables.  The pointer is
        // used only as an identity within that model, never as hardware PFN
        // evidence.
        address as usize
    }
}

unsafe fn alloc_page(mapping: *mut AddressSpace, index: u64) -> *mut Page {
    let address = unsafe { alloc_zeroed(PAGE_LAYOUT) };
    if address.is_null() {
        return ptr::null_mut();
    }

    let physical = phys_addr(address);
    let record = unsafe {
        alloc_object(PageRecord {
            magic: PAGE_MAGIC,
            address,
            physical,
            refs: AtomicUsize::new(1), // address_space cache reference
            flags: AtomicU32::new(PAGE_UPTODATE),
            index: AtomicU64::new(index),
            mapping: AtomicPtr::new(mapping),
            next_by_page: ptr::null_mut(),
            next_by_pfn: ptr::null_mut(),
            kind: PAGE_KIND_OWNED,
            order: 0,
            block: ptr::null_mut(),
        })
    };
    if record.is_null() {
        unsafe { dealloc(address, PAGE_LAYOUT) };
        return ptr::null_mut();
    }

    {
        let mut registry = PAGE_REGISTRY.lock();
        // SAFETY: The caller owns this fresh record.
        if !unsafe { registry.try_publish(record) } {
            drop(registry);
            unsafe {
                dealloc(address, PAGE_LAYOUT);
                free_object(record);
            }
            return ptr::null_mut();
        }
    }
    record.cast::<Page>()
}

fn find_record(registry: &PageRegistry, page: *const Page) -> *mut PageRecord {
    registry.by_page.find(page.addr())
}

/// Try to resolve a page identity registered by the LinuxKPI shmem allocator.
pub unsafe fn try_page_to_phys(page: *const Page) -> Option<usize> {
    let registry = PAGE_REGISTRY.lock();
    let record = find_record(&registry, page);
    if record.is_null() {
        None
    } else {
        Some(unsafe { (*record).physical })
    }
}

/// Bridge called by `linux::page::page_to_pfn` and the scatterlist iterator.
pub unsafe fn page_to_phys(page: *const Page) -> usize {
    unsafe { try_page_to_phys(page) }.expect("page_to_phys received an unregistered Page")
}

/// Bridge called by the source-derived PFN-to-page path.
/// Returns a borrowed identity: the caller must already keep the frame
/// registered. Use `pin_physical_frame` when a new reference is needed.
pub fn pfn_to_page(pfn: c_ulong) -> *mut Page {
    PAGE_REGISTRY.lock().find_pfn(pfn as usize).cast()
}

/// Bridge called by `linux::highmem::kmap_local_page`.
pub unsafe fn page_address(page: *mut Page) -> *mut c_void {
    let registry = PAGE_REGISTRY.lock();
    let record = find_record(&registry, page);
    assert!(
        !record.is_null(),
        "page_address received an unregistered Page"
    );
    unsafe { (*record).address.cast() }
}

/// Increment the Linux page reference count.
pub unsafe fn get_page(page: *mut Page) {
    let registry = PAGE_REGISTRY.lock();
    let record = find_record(&registry, page);
    assert!(!record.is_null(), "get_page received an unregistered Page");
    // SAFETY: A successful lookup holds this record live under the lock.
    unsafe { retain_registered_record(record) };
}

/// Take a reference to a live record while holding the registry lock.
unsafe fn retain_registered_record(record: *mut PageRecord) {
    let refs = unsafe { &(*record).refs };
    let old = refs.load(Ordering::Relaxed);
    assert!(
        old != 0 && old != usize::MAX,
        "invalid page reference count"
    );
    refs.store(old + 1, Ordering::Relaxed);
}

/// Increment a folio reference; folio and page have the same identity here.
pub unsafe fn folio_get(folio: *mut Folio) {
    unsafe { get_page(folio.cast()) };
}

/// Decrement a Linux page reference and free backing storage on the last put.
/// # Safety
/// The caller must own the reference it returns. For a compound member,
/// this must be an extra pin or `get_page` reference, not the allocation's
/// own reference (which is released by `free_pages` for the whole block).
pub unsafe fn put_page(page: *mut Page) {
    if page.is_null() {
        return;
    }
    let record = {
        let mut registry = PAGE_REGISTRY.lock();
        let record = find_record(&registry, page);
        assert!(!record.is_null(), "put_page received an unregistered Page");
        let kind = unsafe { (*record).kind };
        // All ref transitions are serialized by this lock. Keep the base
        // reference of every compound subpage with the allocation owner:
        // callers may return extra get_page/pin_physical_frame references.
        let refs = unsafe { &(*record).refs };
        let old = refs.load(Ordering::Relaxed);
        assert!(old != 0, "page reference underflow");
        assert!(
            old > 1 || kind == PAGE_KIND_OWNED || kind == PAGE_KIND_FOREIGN,
            "the allocation reference of a compound page belongs to __free_pages"
        );
        refs.store(old - 1, Ordering::Relaxed);
        if old > 1 {
            return;
        }
        // SAFETY: Unlink on the last reference before releasing the lock.
        unsafe { registry.unlink(record) };
        record
    };
    let kind = unsafe { (*record).kind };
    unsafe {
        (*record).magic = 0;
        // A foreign record only describes frames owned by another subsystem.
        if kind == PAGE_KIND_OWNED {
            dealloc((*record).address, PAGE_LAYOUT);
        }
        free_object(record);
    }
}

/// Linux `alloc_pages(gfp, order)`: returns `2^order` physically contiguous,
/// zeroed pages. Non-reclaiming allocations fail closed, as the global
/// allocator cannot honour them. Returns NULL when the block is not
/// physically contiguous, so the caller can fall back to a smaller order.
pub unsafe fn alloc_pages(gfp: u32, order: u32) -> *mut Page {
    if gfp & GFP_DIRECT_RECLAIM == 0 || order > MAX_PAGE_ORDER {
        return ptr::null_mut();
    }
    if order == 0 {
        return unsafe { alloc_page(ptr::null_mut(), 0) };
    }
    let count = 1usize << order;
    let bytes = PAGE_SIZE << order;
    let Ok(layout) = core::alloc::Layout::from_size_align(bytes, PAGE_SIZE) else {
        return ptr::null_mut();
    };
    let mut records = alloc::vec::Vec::new();
    if records.try_reserve_exact(count).is_err() {
        return ptr::null_mut();
    }
    let block = unsafe { alloc_zeroed(layout) };
    if block.is_null() {
        return ptr::null_mut();
    }
    let base_physical = phys_addr(block);
    let contiguous = (0..count).all(|index| {
        phys_addr(unsafe { block.add(index * PAGE_SIZE) }) == base_physical + index * PAGE_SIZE
    });
    if !contiguous {
        unsafe { dealloc(block, layout) };
        return ptr::null_mut();
    }

    for index in 0..count {
        let record = unsafe {
            alloc_object(PageRecord {
                magic: PAGE_MAGIC,
                address: block.add(index * PAGE_SIZE),
                physical: base_physical + index * PAGE_SIZE,
                refs: AtomicUsize::new(1),
                flags: AtomicU32::new(PAGE_UPTODATE),
                index: AtomicU64::new(index as u64),
                mapping: AtomicPtr::new(ptr::null_mut()),
                next_by_page: ptr::null_mut(),
                next_by_pfn: ptr::null_mut(),
                kind: if index == 0 {
                    PAGE_KIND_COMPOUND_HEAD
                } else {
                    PAGE_KIND_COMPOUND_TAIL
                },
                order: if index == 0 { order } else { 0 },
                block: if index == 0 { block } else { ptr::null_mut() },
            })
        };
        if record.is_null() {
            for created in records {
                unsafe { free_object(created) };
            }
            unsafe { dealloc(block, layout) };
            return ptr::null_mut();
        }
        records.push(record);
    }

    let mut registry = PAGE_REGISTRY.lock();
    let duplicate = records.iter().any(|record| {
        let pfn = unsafe { (**record).physical >> PAGE_SHIFT };
        !registry.find_pfn(pfn).is_null()
    });
    if duplicate {
        drop(registry);
        for record in records {
            unsafe { free_object(record) };
        }
        unsafe { dealloc(block, layout) };
        return ptr::null_mut();
    }
    for &record in &records {
        // SAFETY: All PFNs were checked under this lock and the allocation
        // produces distinct records for contiguous frames.
        unsafe { registry.publish(record) };
    }
    drop(registry);
    records[0].cast::<Page>()
}

/// Linux `__free_pages(page, order)`. The page must be the head returned by
/// [`alloc_pages`] with no outstanding references besides the allocation's
/// own; the whole block is released together.
///
/// # Safety
/// `page` must be a live page from [`alloc_pages`] with the same `order`.
pub unsafe fn free_pages(page: *mut Page, order: u32) {
    if page.is_null() {
        return;
    }
    if order == 0 {
        unsafe { put_page(page) };
        return;
    }
    let (block, mut retired) = {
        let mut registry = PAGE_REGISTRY.lock();
        let head = find_record(&registry, page);
        assert!(
            !head.is_null(),
            "__free_pages received an unregistered Page"
        );
        assert!(
            unsafe { (*head).kind == PAGE_KIND_COMPOUND_HEAD && (*head).order == order },
            "__free_pages order does not match the allocation"
        );
        let block = unsafe { (*head).block };
        let head_pfn = unsafe { (*head).physical >> PAGE_SHIFT };
        let count = 1usize << order;
        // Preflight the entire contiguous block with the same lock held
        // through unlink, including tails. No new pin can race this check.
        for index in 0..count {
            let record = registry.find_pfn(head_pfn + index);
            assert!(
                !record.is_null(),
                "compound page subpage missing from registry"
            );
            assert!(
                if index == 0 {
                    record == head
                } else {
                    unsafe { (*record).kind == PAGE_KIND_COMPOUND_TAIL }
                },
                "invalid compound page member"
            );
            assert_eq!(
                unsafe { (*record).refs.load(Ordering::Relaxed) },
                1,
                "__free_pages on a referenced compound page"
            );
        }
        let mut retired = ptr::null_mut();
        for index in 0..count {
            let record = registry.find_pfn(head_pfn + index);
            // SAFETY: Preflight established this member is live and has no
            // other reference. The page link can be repurposed after unlink.
            unsafe {
                registry.unlink(record);
                (*record).next_by_page = retired;
            }
            retired = record;
        }
        (block, retired)
    };
    let layout = core::alloc::Layout::from_size_align(PAGE_SIZE << order, PAGE_SIZE)
        .expect("compound page layout");
    unsafe {
        dealloc(block, layout);
        while !retired.is_null() {
            let next = (*retired).next_by_page;
            (*retired).magic = 0;
            free_object(retired);
            retired = next;
        }
    }
}

/// Return the registered page for a physical frame, taking one reference. A
/// frame that has no record yet becomes a `FOREIGN` record for the duration of
/// the pin; the frame itself stays owned by its original allocator.
/// # Safety
/// The caller must keep the physical frame allocated while acquiring a pin
/// and throughout the pin's lifetime when the frame is externally owned.
pub unsafe fn pin_physical_frame(physical: usize) -> *mut Page {
    let frame = physical & !(PAGE_SIZE - 1);
    let pfn = frame >> PAGE_SHIFT;
    {
        let registry = PAGE_REGISTRY.lock();
        let current = registry.find_pfn(pfn);
        if !current.is_null() {
            // SAFETY: The index lock protects this registry-owned record.
            unsafe { retain_registered_record(current) };
            return current.cast::<Page>();
        }
    }
    let address = direct_map_address(frame);
    if address.is_null() {
        return ptr::null_mut();
    }
    let record = unsafe {
        alloc_object(PageRecord {
            magic: PAGE_MAGIC,
            address,
            physical: frame,
            refs: AtomicUsize::new(1),
            flags: AtomicU32::new(PAGE_UPTODATE),
            index: AtomicU64::new(0),
            mapping: AtomicPtr::new(ptr::null_mut()),
            next_by_page: ptr::null_mut(),
            next_by_pfn: ptr::null_mut(),
            kind: PAGE_KIND_FOREIGN,
            order: 0,
            block: ptr::null_mut(),
        })
    };
    if record.is_null() {
        return ptr::null_mut();
    }
    let mut registry = PAGE_REGISTRY.lock();
    let current = registry.find_pfn(pfn);
    if !current.is_null() {
        // Lost a race with another pin of the same frame; use that record.
        // SAFETY: The existing member and its reference are locked.
        unsafe { retain_registered_record(current) };
        drop(registry);
        unsafe { free_object(record) };
        return current.cast::<Page>();
    }
    // SAFETY: Fresh record with a unique PFN, checked under this lock.
    unsafe { registry.publish(record) };
    record.cast::<Page>()
}

/// Kernel direct-map alias of a physical frame.
fn direct_map_address(physical: usize) -> *mut u8 {
    #[cfg(target_os = "none")]
    {
        use memory_addr::PhysAddr;
        axhal::mem::phys_to_virt(PhysAddr::from_usize(physical)).as_usize() as *mut u8
    }
    #[cfg(not(target_os = "none"))]
    {
        physical as *mut u8
    }
}

/// Decrement a folio reference; folio and page have the same identity here.
pub unsafe fn folio_put(folio: *mut Folio) {
    unsafe { put_page(folio.cast()) };
}

/// Linux `page_folio()` for the registered base-page folios used here.
pub unsafe fn page_folio(page: *mut Page) -> *mut Folio {
    if page.is_null() {
        return ptr::null_mut();
    }
    let registry = PAGE_REGISTRY.lock();
    assert!(
        !find_record(&registry, page).is_null(),
        "page_folio received an unregistered Page"
    );
    page.cast()
}

/// Linux page lock used by userptr's notifier-safe invalidation path.
pub unsafe fn trylock_page(page: *mut Page) -> bool {
    let registry = PAGE_REGISTRY.lock();
    let record = find_record(&registry, page);
    if record.is_null() {
        return false;
    }
    unsafe { (*record).flags.fetch_or(PAGE_LOCKED, Ordering::Acquire) & PAGE_LOCKED == 0 }
}

/// Unlock a page locked by `trylock_page` or writeback iteration.
pub unsafe fn unlock_page(page: *mut Page) {
    let registry = PAGE_REGISTRY.lock();
    let record = find_record(&registry, page);
    assert!(
        !record.is_null(),
        "unlock_page received an unregistered Page"
    );
    let old = unsafe { (*record).flags.fetch_and(!PAGE_LOCKED, Ordering::Release) };
    assert!(old & PAGE_LOCKED != 0, "unlock_page on an unlocked page");
}

/// Acquire the registered page's Linux page lock, spinning until it is held.
///
/// # Safety
/// `page` must be a live page reference from this module's page registry.
pub unsafe fn lock_page(page: *mut Page) {
    while !unsafe { trylock_page(page) } {
        spin_loop();
    }
}

/// Linux `folio_batch_init()`.
pub fn folio_batch_init(batch: &mut FolioBatch) {
    batch.nr = 0;
    batch.i = 0;
    batch.percpu_pvec_drained = false;
}

/// Linux `folio_batch_add()`; returns remaining slots.
pub fn folio_batch_add(batch: &mut FolioBatch, folio: *mut Folio) -> u32 {
    if folio.is_null() || batch.nr as usize >= PAGE_BATCH_SIZE {
        return 0;
    }
    batch.folios[batch.nr as usize] = folio;
    batch.nr += 1;
    (PAGE_BATCH_SIZE - batch.nr as usize) as u32
}

/// Release page references held by a batch.
pub unsafe fn __folio_batch_release(batch: *mut FolioBatch) {
    if batch.is_null() {
        return;
    }
    let nr = unsafe { (*batch).nr as usize }.min(PAGE_BATCH_SIZE);
    for index in 0..nr {
        let folio = unsafe { (*batch).folios[index] };
        if !folio.is_null() {
            let locked = {
                let registry = PAGE_REGISTRY.lock();
                let record = find_record(&registry, folio.cast());
                !record.is_null()
                    && unsafe { (*record).flags.load(Ordering::Acquire) & PAGE_LOCKED != 0 }
            };
            if locked {
                unsafe { unlock_page(folio.cast()) };
            }
            unsafe { folio_put(folio) };
            unsafe { (*batch).folios[index] = ptr::null_mut() };
        }
    }
    unsafe {
        (*batch).nr = 0;
        (*batch).i = 0;
        (*batch).percpu_pvec_drained = true;
    }
}

/// TheKernel has no reclaim LRU; this pass records the mapping's unevictable
/// state on each page rather than pretending to move pages between lists.
pub unsafe fn check_move_unevictable_folios(batch: *mut FolioBatch) {
    if batch.is_null() {
        return;
    }
    let nr = unsafe { (*batch).nr as usize }.min(PAGE_BATCH_SIZE);
    for index in 0..nr {
        let folio = unsafe { (*batch).folios[index] };
        let registry = PAGE_REGISTRY.lock();
        let record = find_record(&registry, folio.cast());
        if record.is_null() {
            continue;
        }
        let mapping = unsafe { (*record).mapping.load(Ordering::Acquire) };
        if !mapping.is_null() && unsafe { (*mapping).unevictable.load(Ordering::Acquire) } {
            unsafe { (*record).flags.fetch_or(PAGE_UNEVICTABLE, Ordering::AcqRel) };
        } else {
            unsafe {
                (*record)
                    .flags
                    .fetch_and(!PAGE_UNEVICTABLE, Ordering::AcqRel)
            };
        }
    }
}

/// Linux `mapping_set_unevictable()`.
pub unsafe fn mapping_set_unevictable(mapping: *mut AddressSpace) {
    if mapping.is_null() {
        return;
    }
    unsafe { (*mapping).unevictable.store(true, Ordering::Release) };
    {
        let pages = unsafe { (*mapping).pages.lock() };
        for page in pages.values().copied() {
            let registry = PAGE_REGISTRY.lock();
            let record = find_record(&registry, page as *const Page);
            if !record.is_null() {
                unsafe { (*record).flags.fetch_or(PAGE_UNEVICTABLE, Ordering::AcqRel) };
            }
        }
    }
}

/// Linux `mapping_clear_unevictable()`.
pub unsafe fn mapping_clear_unevictable(mapping: *mut AddressSpace) {
    if mapping.is_null() {
        return;
    }
    unsafe { (*mapping).unevictable.store(false, Ordering::Release) };
    {
        let pages = unsafe { (*mapping).pages.lock() };
        for page in pages.values().copied() {
            let registry = PAGE_REGISTRY.lock();
            let record = find_record(&registry, page as *const Page);
            if !record.is_null() {
                unsafe {
                    (*record)
                        .flags
                        .fetch_and(!PAGE_UNEVICTABLE, Ordering::AcqRel)
                };
            }
        }
    }
}

/// Linux `mapping_gfp_mask()`.
pub unsafe fn mapping_gfp_mask(mapping: *const AddressSpace) -> u32 {
    if mapping.is_null() {
        return GFP_KERNEL;
    }
    unsafe { (*mapping).gfp_mask.load(Ordering::Acquire) }
}

/// Linux `mapping_gfp_constraint()`.
pub unsafe fn mapping_gfp_constraint(mapping: *const AddressSpace, mask: u32) -> u32 {
    unsafe { mapping_gfp_mask(mapping) & mask }
}

/// Linux `mapping_set_gfp_mask()`.
pub unsafe fn mapping_set_gfp_mask(mapping: *mut AddressSpace, mask: u32) {
    if !mapping.is_null() {
        unsafe { (*mapping).gfp_mask.store(mask, Ordering::Release) };
    }
}

/// Linux `folio_mark_dirty()` for an anonymous page-cache folio.
pub unsafe fn folio_mark_dirty(folio: *mut Folio) -> bool {
    let registry = PAGE_REGISTRY.lock();
    let record = find_record(&registry, folio.cast());
    assert!(
        !record.is_null(),
        "folio_mark_dirty received an unregistered folio"
    );
    unsafe { (*record).flags.fetch_or(PAGE_DIRTY, Ordering::AcqRel) & PAGE_DIRTY == 0 }
}

/// Linux `folio_mark_accessed()`.
pub unsafe fn folio_mark_accessed(folio: *mut Folio) {
    let registry = PAGE_REGISTRY.lock();
    let record = find_record(&registry, folio.cast());
    assert!(
        !record.is_null(),
        "folio_mark_accessed received an unregistered folio"
    );
    unsafe { (*record).flags.fetch_or(PAGE_ACCESSED, Ordering::Relaxed) };
}

/// Linux highmem API: account an access to a page-cache page.
pub unsafe fn mark_page_accessed(page: *mut Page) {
    let folio = unsafe { page_folio(page) };
    if !folio.is_null() {
        unsafe { folio_mark_accessed(folio) };
    }
}

/// Linux `folio_nr_pages()`; this KPI currently allocates order-0 pages only.
pub unsafe fn folio_nr_pages(folio: *const Folio) -> usize {
    let registry = PAGE_REGISTRY.lock();
    assert!(
        !find_record(&registry, folio.cast()).is_null(),
        "folio_nr_pages received an unregistered folio"
    );
    1
}

/// Linux `folio_mapped()` for this mapping implementation.  There is no
/// userspace mmap path in this KPI yet, so only explicit map-count updates can
/// report a folio mapped.
pub unsafe fn folio_mapped(folio: *const Folio) -> bool {
    let registry = PAGE_REGISTRY.lock();
    let record = find_record(&registry, folio.cast());
    !record.is_null() && unsafe { (*record).flags.load(Ordering::Acquire) & PAGE_MAPPED != 0 }
}

/// Mark a page as mapped/unmapped for future address-space integrations.
pub unsafe fn set_folio_mapped(folio: *mut Folio, mapped: bool) {
    let registry = PAGE_REGISTRY.lock();
    let record = find_record(&registry, folio.cast());
    assert!(
        !record.is_null(),
        "set_folio_mapped received an unregistered folio"
    );
    if mapped {
        unsafe { (*record).flags.fetch_or(PAGE_MAPPED, Ordering::AcqRel) };
    } else {
        unsafe { (*record).flags.fetch_and(!PAGE_MAPPED, Ordering::AcqRel) };
    }
}

fn err_ptr<T>(error: c_int) -> *mut T {
    crate::config::ERR_PTR(error)
}

fn copy_file_name(name: *const c_char) -> [u8; 32] {
    let mut result = [0; 32];
    if !name.is_null() {
        // All callers pass a valid NUL-terminated kernel string.
        let bytes = unsafe { CStr::from_ptr(name) }.to_bytes();
        let count = bytes.len().min(result.len() - 1);
        result[..count].copy_from_slice(&bytes[..count]);
    }
    result
}

unsafe fn cleanup_mapping(mapping: *mut AddressSpace) {
    if mapping.is_null() {
        return;
    }
    loop {
        let page = {
            let mut pages = unsafe { (*mapping).pages.lock() };
            let Some((&index, &page)) = pages.first_key_value() else {
                break;
            };
            pages.remove(&index);
            page as *mut Page
        };
        {
            let registry = PAGE_REGISTRY.lock();
            let record = find_record(&registry, page);
            if !record.is_null() {
                unsafe { (*record).mapping.store(ptr::null_mut(), Ordering::Release) };
            }
        }
        unsafe { put_page(page) };
    }
    unsafe { free_object(mapping) };
}

unsafe fn setup_file(name: *const c_char, size: u64) -> *mut File {
    if name.is_null() || size > MAX_FILE_SIZE {
        return err_ptr(-EINVAL);
    }
    let name = copy_file_name(name);
    let mapping = unsafe { alloc_object(AddressSpace::new()) };
    if mapping.is_null() {
        return err_ptr(-ENOMEM);
    }
    let inode = unsafe {
        alloc_object(Inode {
            mapping,
            size: AtomicU64::new(size),
            name,
        })
    };
    if inode.is_null() {
        unsafe { cleanup_mapping(mapping) };
        return err_ptr(-ENOMEM);
    }
    unsafe { (*mapping).host.store(inode, Ordering::Release) };
    let file = unsafe {
        alloc_object(File {
            _f_lock: [0; 4],
            f_mode: FMODE_READ | FMODE_WRITE,
            f_op: &FILE_OPERATIONS,
            f_mapping: mapping,
            _private_data: ptr::null_mut(),
            f_inode: inode,
            f_flags: 0,
            f_iocb_flags: 0,
            refs: AtomicUsize::new(1),
            name,
        })
    };
    if file.is_null() {
        unsafe {
            free_object(inode);
            cleanup_mapping(mapping);
        }
        return err_ptr(-ENOMEM);
    }
    file
}

/// Create a zero-filled, file-backed anonymous LinuxKPI shmem object.
pub unsafe fn shmem_file_setup(name: *const c_char, size: u64, _flags: c_ulong) -> *mut File {
    unsafe { setup_file(name, size) }
}

/// The target has no tmpfs mount layer; a caller-supplied mount does not alter
/// the semantics of this anonymous page-cache owner.
pub unsafe fn shmem_file_setup_with_mnt(
    _mnt: *mut VfsMount,
    name: *const c_char,
    size: u64,
    flags: c_ulong,
) -> *mut File {
    unsafe { shmem_file_setup(name, size, flags) }
}

/// Acquire a reference to a LinuxKPI shmem file for a VMA or other owner.
pub unsafe fn get_file_file(file: *mut File) -> *mut File {
    if file.is_null() || crate::config::IS_ERR(file) {
        return file;
    }
    let old = unsafe { (*file).refs.fetch_add(1, Ordering::Relaxed) };
    assert!(
        old != 0 && old != usize::MAX,
        "invalid file reference count"
    );
    file
}

/// Drop a shmem file reference and release its cache on the final put.
pub unsafe fn fput_file(file: *mut File) {
    if file.is_null() || crate::config::IS_ERR(file) {
        return;
    }
    let old = unsafe { (*file).refs.fetch_sub(1, Ordering::AcqRel) };
    assert!(old != 0, "file reference underflow");
    if old != 1 {
        return;
    }
    let mapping = unsafe { (*file).f_mapping };
    let inode = unsafe { (*file).f_inode };
    // Linux `__fput()`: the last reference runs `f_op->release` before the
    // file is freed.
    let f_op = unsafe { (*file).f_op };
    if let Some(release) = unsafe { f_op.as_ref() }.and_then(|ops| ops.release) {
        // The result of `->release` is ignored by `__fput()` as well.
        unsafe { release(inode, file) };
    }
    unsafe {
        cleanup_mapping(mapping);
        free_object(inode);
        free_object(file);
    }
}

/// Take one more reference to `file` (Linux `get_file()`).
///
/// # Safety
/// `file` must be a live file.
pub unsafe fn fget_file(file: *mut File) -> *mut File {
    unsafe { (*file).refs.fetch_add(1, Ordering::AcqRel) };
    file
}

/// Linux-compatible `fput(void *)` wrapper for callers that keep the original
/// opaque file-pointer type.
pub unsafe fn fput(file: *mut c_void) {
    unsafe { fput_file(file.cast()) };
}

/// Return the inode size for a LinuxKPI shmem file through its page-cache
/// mapping. This is the Rust-side equivalent of `file->f_mapping->host->i_size`.
pub unsafe fn file_size(file: *mut File) -> u64 {
    assert!(!file.is_null());
    let mapping = unsafe { (*file).f_mapping };
    assert!(!mapping.is_null());
    let inode = unsafe { (*mapping).host.load(Ordering::Acquire) };
    assert!(!inode.is_null());
    unsafe { (*inode).size.load(Ordering::Acquire) }
}

/// Return the page-cache folio at @index, creating a zeroed page on a miss.
pub unsafe fn shmem_read_folio_gfp(
    mapping: *mut AddressSpace,
    index: c_ulong,
    _gfp: u32,
) -> *mut Folio {
    if mapping.is_null() {
        return err_ptr(-EINVAL);
    }
    let index = index as u64;
    let inode = unsafe { (*mapping).host.load(Ordering::Acquire) };
    if inode.is_null() {
        return err_ptr(-EINVAL);
    }
    let size = unsafe { (*inode).size.load(Ordering::Acquire) };
    let Some(page_start) = index.checked_mul(PAGE_SIZE as u64) else {
        return err_ptr(-EFBIG);
    };
    if page_start >= size {
        return err_ptr(-EINVAL);
    }

    let page = {
        let mut pages = unsafe { (*mapping).pages.lock() };
        let page = if let Some(page) = pages.get(&index).copied() {
            page as *mut Page
        } else {
            let page = unsafe { alloc_page(mapping, index) };
            if page.is_null() {
                return err_ptr(-ENOMEM);
            }
            pages.insert(index, page as usize);
            page
        };
        // Take the caller's reference before releasing the mapping lock so a
        // concurrent truncate cannot remove the cache reference first.
        unsafe { get_page(page) };
        page
    };
    unsafe { lock_page(page) };
    unsafe { unlock_page(page) };
    page.cast::<Folio>()
}

/// Linux `shmem_read_mapping_page_gfp()` page-returning wrapper.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shmem_read_mapping_page_gfp(
    mapping: *mut AddressSpace,
    index: c_ulong,
    gfp: u32,
) -> *mut Page {
    if mapping.is_null() {
        return crate::config::ERR_PTR(-EINVAL);
    }
    unsafe { shmem_read_folio_gfp(mapping, index, gfp) }.cast()
}

/// Linux `shmem_read_mapping_page()` with the mapping's allocation mask.
pub unsafe fn shmem_read_mapping_page(mapping: *mut AddressSpace, index: c_ulong) -> *mut Page {
    let gfp = unsafe { mapping_gfp_mask(mapping) };
    unsafe { shmem_read_mapping_page_gfp(mapping, index, gfp) }
}

/// Drop all page-cache entries in the inclusive byte range.  The GEM caller
/// uses [0, -1], which releases every cached page while preserving file size.
pub unsafe fn shmem_truncate_range(inode: *mut Inode, start: i64, end: i64) {
    if inode.is_null() {
        return;
    }
    let mapping = unsafe { (*inode).mapping };
    if mapping.is_null() || start < 0 {
        return;
    }
    let first = (start as u64) >> PAGE_SHIFT;
    let last = if end < 0 {
        u64::MAX
    } else {
        (end as u64) >> PAGE_SHIFT
    };
    if first > last {
        return;
    }
    loop {
        let page = {
            let mut pages = unsafe { (*mapping).pages.lock() };
            let key = pages.range(first..=last).next().map(|(index, _)| *index);
            key.and_then(|index| pages.remove(&index))
                .map(|page| page as *mut Page)
        };
        let Some(page) = page else {
            break;
        };
        {
            let registry = PAGE_REGISTRY.lock();
            let record = find_record(&registry, page);
            if !record.is_null() {
                unsafe { (*record).mapping.store(ptr::null_mut(), Ordering::Release) };
            }
        }
        unsafe { put_page(page) };
    }
}

/// Set up a synchronous `kiocb` for a file write iterator.
pub unsafe fn init_sync_kiocb(kiocb: &mut Kiocb, file: *mut File) {
    kiocb.ki_filp = file;
    kiocb.ki_pos = 0;
    kiocb.ki_complete = None;
    kiocb.private = ptr::null_mut();
    kiocb.ki_flags = if file.is_null() {
        0
    } else {
        unsafe { (*file).f_iocb_flags as c_int }
    };
    kiocb.ki_ioprio = 0;
    kiocb.ki_write_stream = 0;
    kiocb._pad = 0;
    kiocb.ki_waitq = ptr::null_mut();
}

/// Initialize a single-user-buffer iterator.  The backing words are private to
/// this KPI and keep the source-layout size of Linux `struct iov_iter`.
pub unsafe fn iov_iter_ubuf(iter: &mut IovIter, direction: u32, buffer: *mut c_void, count: usize) {
    iter._opaque = [0; 8];
    iter._opaque[0] = direction as usize;
    iter._opaque[1] = buffer as usize;
    iter._opaque[2] = count;
}

unsafe fn write_at(file: *mut File, mut position: u64, data: *const u8, count: usize) -> isize {
    if file.is_null() || unsafe { crate::config::IS_ERR(file) } {
        return -EINVAL as isize;
    }
    let mapping = unsafe { (*file).f_mapping };
    let inode = unsafe { (*file).f_inode };
    let Some(end) = position.checked_add(count as u64) else {
        return -EFBIG as isize;
    };
    if end > MAX_FILE_SIZE || mapping.is_null() || inode.is_null() {
        return -EFBIG as isize;
    }
    if count != 0 && data.is_null() {
        return -EFAULT as isize;
    }
    let mut written = 0usize;
    while written < count {
        let index = (position >> PAGE_SHIFT) as c_ulong;
        let offset = (position as usize) & (PAGE_SIZE - 1);
        let this = (PAGE_SIZE - offset).min(count - written);
        let folio = unsafe { shmem_read_folio_gfp(mapping, index, mapping_gfp_mask(mapping)) };
        if crate::config::IS_ERR(folio) {
            return if written != 0 {
                written as isize
            } else {
                crate::config::PTR_ERR(folio) as isize
            };
        }
        let page = folio.cast::<Page>();
        unsafe { lock_page(page) };
        let target = unsafe { page_address(page).cast::<u8>().add(offset) };
        unsafe { ptr::copy_nonoverlapping(data.add(written), target, this) };
        {
            let registry = PAGE_REGISTRY.lock();
            let record = find_record(&registry, page);
            assert!(!record.is_null(), "write_at lost its page registration");
            unsafe { (*record).flags.fetch_or(PAGE_UPTODATE, Ordering::Release) };
        }
        unsafe { folio_mark_dirty(folio) };
        unsafe { folio_mark_accessed(folio) };
        unsafe { unlock_page(page) };
        unsafe { put_page(page) };
        written += this;
        position += this as u64;
    }
    let size = unsafe { (*inode).size.load(Ordering::Acquire) };
    if end > size {
        unsafe { (*inode).size.store(end, Ordering::Release) };
    }
    written as isize
}

unsafe extern "C" fn shmem_write_iter(kiocb: *mut Kiocb, iter: *mut IovIter) -> isize {
    if kiocb.is_null() || iter.is_null() {
        return -EINVAL as isize;
    }
    let state = unsafe { &(*iter)._opaque };
    if state[0] != ITER_SOURCE as usize {
        return -EINVAL as isize;
    }
    let file = unsafe { (*kiocb).ki_filp };
    let position = unsafe { (*kiocb).ki_pos };
    if position < 0 {
        return -EINVAL as isize;
    }
    let result = unsafe { write_at(file, position as u64, state[1] as *const u8, state[2]) };
    if result > 0 {
        unsafe { (*kiocb).ki_pos = (*kiocb).ki_pos.saturating_add(result as i64) };
    }
    result
}

/// Write directly to the anonymous shmem page cache from a kernel buffer.
pub unsafe fn kernel_write(
    file: *mut File,
    data: *const c_void,
    count: usize,
    pos: *mut i64,
) -> isize {
    if pos.is_null() || unsafe { *pos < 0 } || (data.is_null() && count != 0) {
        return -EINVAL as isize;
    }
    let result = unsafe { write_at(file, *pos as u64, data.cast(), count) };
    if result > 0 {
        unsafe { *pos = (*pos).saturating_add(result as i64) };
    }
    result
}

/// Files on x86_64 use large-file offsets by default.
pub fn force_o_largefile() -> bool {
    usize::BITS > 32
}

/// The target has no swap device; writeback retains dirty folios in memory.
pub unsafe fn shmem_writeout(
    folio: *mut Folio,
    _plug: *mut *mut c_void,
    _list: *mut c_void,
) -> c_int {
    if folio.is_null() {
        return -EINVAL;
    }
    unsafe { folio_mark_dirty(folio) };
    // Linux reports AOP_WRITEPAGE_ACTIVATE when shmem cannot allocate swap.
    // This direct writeback caller has no VM writepage wrapper to unlock it.
    let page = folio.cast::<Page>();
    let locked = {
        let registry = PAGE_REGISTRY.lock();
        let record = find_record(&registry, page);
        !record.is_null() && unsafe { (*record).flags.load(Ordering::Acquire) & PAGE_LOCKED != 0 }
    };
    if locked {
        unsafe { unlock_page(page) };
    }
    AOP_WRITEPAGE_ACTIVATE
}

/// Redirty a folio declined by writeback and release the writeback lock.
pub unsafe fn folio_redirty_for_writepage(wbc: *mut WritebackControl, folio: *mut Folio) -> bool {
    if folio.is_null() {
        return false;
    }
    if !wbc.is_null() {
        unsafe { (*wbc).pages_skipped = (*wbc).pages_skipped.saturating_add(1) };
    }
    let changed = unsafe { folio_mark_dirty(folio) };
    let page = folio.cast::<Page>();
    let locked = {
        let registry = PAGE_REGISTRY.lock();
        let record = find_record(&registry, page);
        !record.is_null() && unsafe { (*record).flags.load(Ordering::Acquire) & PAGE_LOCKED != 0 }
    };
    if locked {
        unsafe { unlock_page(page) };
    }
    changed
}

/// Iterate dirty folios in an address_space and lock each page for writeback.
/// The returned page reference is retained in the writeback batch until the
/// next iterator call, matching the Linux writeback_control lifetime.
pub unsafe fn writeback_iter(
    mapping: *mut AddressSpace,
    wbc: *mut WritebackControl,
    previous: *mut Folio,
    error: *mut c_int,
) -> *mut Folio {
    if mapping.is_null() || wbc.is_null() || error.is_null() {
        return ptr::null_mut();
    }
    if previous.is_null() {
        folio_batch_init(unsafe { &mut (*wbc).fbatch });
        unsafe {
            (*wbc).index = (*wbc).range_start >> PAGE_SHIFT;
            (*wbc).saved_err = 0;
            *error = 0;
        }
    } else {
        unsafe { __folio_batch_release(ptr::addr_of_mut!((*wbc).fbatch)) };
        let record = {
            let registry = PAGE_REGISTRY.lock();
            find_record(&registry, previous.cast())
        };
        if !record.is_null() {
            let next = unsafe { (*record).index.load(Ordering::Acquire).saturating_add(1) };
            unsafe { (*wbc).index = (*wbc).index.max(next) };
        }
        unsafe { (*wbc).nr_to_write = (*wbc).nr_to_write.saturating_sub(1) };
        if unsafe { *error != 0 && (*wbc).saved_err == 0 } {
            unsafe { (*wbc).saved_err = *error };
        }
        if unsafe { (*error != 0 && (*wbc).sync_mode != WB_SYNC_ALL) || (*wbc).nr_to_write <= 0 } {
            unsafe { *error = (*wbc).saved_err };
            return ptr::null_mut();
        }
    }

    loop {
        let candidate = {
            let pages = unsafe { (*mapping).pages.lock() };
            let candidate = pages
                .range(unsafe { (*wbc).index }..)
                .find(|(index, page)| {
                    let index = **index;
                    let page = **page as *const Page;
                    (index << PAGE_SHIFT) <= unsafe { (*wbc).range_end } && {
                        let registry = PAGE_REGISTRY.lock();
                        let record = find_record(&registry, page);
                        !record.is_null()
                            && unsafe { (*record).flags.load(Ordering::Acquire) & PAGE_DIRTY != 0 }
                    }
                })
                .map(|(index, page)| (*index, *page as *mut Page));
            if let Some((_, page)) = candidate {
                // Keep the page alive while dropping the address-space lock.
                unsafe { get_page(page) };
            }
            candidate
        };
        let Some((index, page)) = candidate else {
            unsafe { __folio_batch_release(ptr::addr_of_mut!((*wbc).fbatch)) };
            unsafe { *error = (*wbc).saved_err };
            return ptr::null_mut();
        };
        unsafe { (*wbc).index = index.saturating_add(1) };
        unsafe { lock_page(page) };
        let dirty = {
            let registry = PAGE_REGISTRY.lock();
            let record = find_record(&registry, page);
            !record.is_null()
                && unsafe { (*record).flags.load(Ordering::Acquire) & PAGE_DIRTY != 0 }
        };
        if !dirty {
            unsafe { unlock_page(page) };
            unsafe { put_page(page) };
            continue;
        }
        let folio = page.cast::<Folio>();
        folio_batch_add(unsafe { &mut (*wbc).fbatch }, folio);
        return folio;
    }
}

/// Number of available RAM pages on the target, or modeled live pages on a
/// host-only build.
pub fn totalram_pages() -> c_ulong {
    #[cfg(target_os = "none")]
    {
        use axhal::mem::MemRegionFlags;
        let bytes = axhal::mem::memory_regions()
            .filter(|region| region.flags.contains(MemRegionFlags::FREE))
            .fold(0usize, |total, region| total.saturating_add(region.size));
        (bytes / PAGE_SIZE) as c_ulong
    }
    #[cfg(not(target_os = "none"))]
    {
        PAGE_REGISTRY.lock().count as c_ulong
    }
}

/// TheKernel has no kswapd worker; there is no background-reclaim caller.
pub fn current_is_kswapd() -> bool {
    false
}

/// LinuxKPI `dev_warn()` adapter for the one-argument i915 callsite.
pub fn dev_warn<T, A: CFormatArg>(device: *mut T, format: &str, argument: A) {
    let _ = device;
    let args: [&dyn CFormatArg; 1] = [&argument];
    let message = print::format_c_message(format, &args);
    print::drm_log_at(
        DrmLogLevel::Warn,
        "i915 LinuxKPI warning",
        file!(),
        line!(),
        &message,
    );
}

/// Linux `fput(file)` ABI entry.
///
/// # Safety
/// `file` must hold one reference taken by this owner.
#[unsafe(export_name = "fput")]
pub unsafe extern "C" fn fput_c(file: *mut c_void) {
    unsafe { fput(file) };
}

/// Linux `get_file_active(&slot)`: takes a reference on the file currently in
/// `*slot` if it is still live (refcount non-zero), else returns NULL.
///
/// # Safety
/// `slot` must be a valid pointer to a file pointer slot.
#[unsafe(export_name = "get_file_active")]
pub unsafe extern "C" fn get_file_active(slot: *mut *mut File) -> *mut File {
    let file = unsafe { *slot };
    if file.is_null() || crate::config::IS_ERR(file) {
        return ptr::null_mut();
    }
    let refs = unsafe { &(*file).refs };
    let mut current = refs.load(Ordering::Acquire);
    loop {
        if current == 0 {
            return ptr::null_mut();
        }
        match refs.compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => return file,
            Err(observed) => current = observed,
        }
    }
}

/// Linux `alloc_pages(gfp_mask, order)` ABI entry.
///
/// # Safety
/// Follows the Linux allocator contract; release with `__free_pages`.
#[unsafe(export_name = "alloc_pages")]
pub unsafe extern "C" fn alloc_pages_c(gfp_mask: u32, order: u32) -> *mut Page {
    unsafe { alloc_pages(gfp_mask, order) }
}

/// Linux `__free_pages(page, order)` ABI entry.
///
/// # Safety
/// `page` must come from `alloc_pages_c` with the same `order`.
#[unsafe(export_name = "__free_pages")]
pub unsafe extern "C" fn __free_pages_c(page: *mut Page, order: u32) {
    unsafe { free_pages(page, order) };
}

/// Linux `page_address(page)` ABI entry for registered pages.
///
/// # Safety
/// `page` must be a page known to this allocator.
#[unsafe(export_name = "page_address")]
pub unsafe extern "C" fn page_address_c(page: *mut Page) -> *mut c_void {
    unsafe { page_address(page) }
}

/// Linux `mark_page_accessed(page)` ABI entry.
///
/// # Safety
/// `page` must be a page known to this allocator.
#[unsafe(export_name = "mark_page_accessed")]
pub unsafe extern "C" fn mark_page_accessed_c(page: *mut Page) {
    unsafe { mark_page_accessed(page) };
}

/// Linux `unlock_page(page)` ABI entry.
///
/// # Safety
/// `page` must be locked by the caller.
#[unsafe(export_name = "unlock_page")]
pub unsafe extern "C" fn unlock_page_c(page: *mut Page) {
    unsafe { unlock_page(page) };
}

/// Linux `set_page_dirty(page)`: marks the page dirty and reports whether this
/// call changed its state.
///
/// # Safety
/// `page` must be a page known to this allocator.
#[unsafe(export_name = "set_page_dirty")]
pub unsafe extern "C" fn set_page_dirty_c(page: *mut Page) -> bool {
    unsafe { folio_mark_dirty(page.cast()) }
}

/// Linux `get_nr_swap_pages()`. TheKernel has no swap device, so the number of
/// free swap slots is zero by definition.
#[unsafe(export_name = "get_nr_swap_pages")]
pub extern "C" fn get_nr_swap_pages() -> c_long {
    0
}

#[cfg(test)]
mod tests {
    use alloc::{boxed::Box, vec::Vec};

    use super::*;

    #[test]
    fn registry_distinguishes_colliding_pfns_and_rejects_duplicates() {
        // Deliberately exercise both a shared bucket and a separate bucket
        // without depending on placement decisions of the host allocator.
        let pfn = 123;
        let bucket = PageIndex::<true>::bucket(pfn);
        let collision = (pfn + 1..)
            .find(|key| PageIndex::<true>::bucket(*key) == bucket)
            .unwrap();
        let other = (pfn + 1..)
            .find(|key| PageIndex::<true>::bucket(*key) != bucket)
            .unwrap();
        let make_record = |pfn| {
            Box::new(PageRecord {
                magic: PAGE_MAGIC,
                address: ptr::null_mut(), // identity-only fixture, never mapped
                physical: pfn << PAGE_SHIFT,
                refs: AtomicUsize::new(1),
                flags: AtomicU32::new(0),
                index: AtomicU64::new(0),
                mapping: AtomicPtr::new(ptr::null_mut()),
                next_by_page: ptr::null_mut(),
                next_by_pfn: ptr::null_mut(),
                kind: PAGE_KIND_FOREIGN,
                order: 0,
                block: ptr::null_mut(),
            })
        };
        let (mut a, mut b, mut c, mut duplicate) = (
            make_record(pfn),
            make_record(collision),
            make_record(other),
            make_record(pfn),
        );
        let (a, b, c, duplicate) = (
            ptr::from_mut(&mut *a),
            ptr::from_mut(&mut *b),
            ptr::from_mut(&mut *c),
            ptr::from_mut(&mut *duplicate),
        );
        let mut registry = PageRegistry::new();
        unsafe {
            assert!(registry.try_publish(a));
            assert!(registry.try_publish(b));
            assert!(registry.try_publish(c));
            assert!(!registry.try_publish(duplicate));
            assert_eq!(registry.count, 3);
            assert_eq!(registry.find_pfn(pfn), a);
            assert_eq!(registry.find_pfn(collision), b);
            assert_eq!(registry.find_pfn(other), c);
            assert!(find_record(&registry, duplicate.cast()).is_null());
            // Remove a non-head collision while the colliding peer remains.
            registry.unlink(a);
            assert!(find_record(&registry, a.cast()).is_null());
            assert!(registry.find_pfn(pfn).is_null());
            assert_eq!(find_record(&registry, b.cast()), b);
            assert_eq!(registry.find_pfn(collision), b);
            registry.unlink(c);
            registry.unlink(b);
        }
        assert_eq!(registry.count, 0);
    }

    #[test]
    fn compound_extra_pin_blocks_whole_free_then_releases_without_partial_removal() {
        const ORDER: u32 = 2;
        unsafe {
            let head = alloc_pages(GFP_DIRECT_RECLAIM, ORDER);
            assert!(!head.is_null());
            let base = try_page_to_phys(head).unwrap();
            let first_pfn = (base >> PAGE_SHIFT) as c_ulong;
            let member_pfns = first_pfn..first_pfn + (1 << ORDER);
            let members: Vec<_> = member_pfns.clone().map(pfn_to_page).collect();
            assert_eq!(members[0], head);
            assert!(members.iter().all(|page| !page.is_null()));
            assert!(std::panic::catch_unwind(|| put_page(head)).is_err());

            let tail = pin_physical_frame(base + 3 * PAGE_SIZE);
            assert_eq!(tail, members[3]);
            assert!(std::panic::catch_unwind(|| free_pages(head, ORDER)).is_err());
            assert!(
                member_pfns
                    .clone()
                    .map(pfn_to_page)
                    .eq(members.iter().copied())
            );
            assert_eq!(try_page_to_phys(tail), Some(base + 3 * PAGE_SIZE));
            put_page(tail);
            free_pages(head, ORDER);
            assert!(member_pfns.map(pfn_to_page).all(|page| page.is_null()));
            assert!(members.iter().all(|&page| try_page_to_phys(page).is_none()));
        }
    }

    #[test]
    fn concurrent_foreign_pins_share_an_identity_and_retire_only_the_record() {
        unsafe {
            let backing = alloc_zeroed(PAGE_LAYOUT);
            assert!(!backing.is_null());
            let frame = phys_addr(backing);
            assert!(try_page_to_phys(backing.cast()).is_none());
            let barrier = std::sync::Barrier::new(2);
            let page = std::thread::scope(|scope| {
                let worker = scope.spawn(|| {
                    barrier.wait();
                    pin_physical_frame(frame).addr()
                });
                barrier.wait();
                let page = pin_physical_frame(frame + 1);
                assert!(!page.is_null());
                assert_eq!(worker.join().unwrap(), page.addr());
                page
            });
            let pfn = (frame >> PAGE_SHIFT) as c_ulong;
            put_page(page);
            assert_eq!(pfn_to_page(pfn), page);
            assert_eq!(try_page_to_phys(page), Some(frame));
            put_page(page);
            assert!(pfn_to_page(pfn).is_null());
            assert!(try_page_to_phys(page).is_none());
            // A foreign pin doesn't take ownership of the RAM allocation.
            backing.write(0x40);
            assert_eq!(backing.read(), 0x40);
            dealloc(backing, PAGE_LAYOUT);
        }
    }

    #[test]
    fn resident_shmem_lookup_work_stays_bounded_per_page() {
        // A small plane and a full 32 MiB-class dumb buffer, without timing
        // assertions. Exercise the actual shmem refs, PFN translation, first
        // CPU-write dirty accounting and retirement used by GEM.
        let work: Vec<_> = [128, 8_100]
            .into_iter()
            .map(|count| {
                REGISTRY_PROBES.set(0);
                unsafe {
                    let file =
                        shmem_file_setup(c"resident-index".as_ptr(), (count * PAGE_SIZE) as u64, 0);
                    assert!(!file.is_null() && !crate::config::IS_ERR(file));
                    let mut mapped = Vec::with_capacity(count);
                    for index in 0..count {
                        let page = shmem_read_mapping_page((*file).f_mapping, index as _);
                        assert!(!page.is_null() && !crate::config::IS_ERR(page));
                        mapped.push(page);
                    }
                    for &page in &mapped {
                        let physical = try_page_to_phys(page).unwrap();
                        let pfn = (physical >> PAGE_SHIFT) as c_ulong;
                        assert_eq!(pfn_to_page(pfn), page);
                        assert_eq!(pin_physical_frame(physical), page);
                        assert!(folio_mark_dirty(page_folio(page)));
                        put_page(page);
                    }
                    fput_file(file);
                    for page in mapped {
                        let pfn = (try_page_to_phys(page).unwrap() >> PAGE_SHIFT) as c_ulong;
                        assert_eq!(pfn_to_page(pfn), page);
                        put_page(page);
                        assert!(pfn_to_page(pfn).is_null());
                        assert_eq!(try_page_to_phys(page), None);
                    }
                }
                (count, REGISTRY_PROBES.get())
            })
            .collect();
        std::eprintln!("shmem registry candidates examined: {work:?}");
        assert!(
            work.iter().all(|&(pages, probes)| probes < pages * 64),
            "{work:?}"
        );
    }

    #[test]
    fn read_mapping_page_rejects_a_null_mapping() {
        // SAFETY: null is deliberately supplied to exercise the C ABI's
        // fail-closed validation before any mapping dereference.
        let page = unsafe { shmem_read_mapping_page_gfp(ptr::null_mut(), 0, GFP_KERNEL) };
        assert!(crate::config::IS_ERR(page));
        assert_eq!(crate::config::PTR_ERR(page), -EINVAL);
    }

    #[test]
    fn file_pages_survive_no_swap_writeback_and_truncate() {
        unsafe {
            let file = shmem_file_setup(c"native-test".as_ptr(), (2 * PAGE_SIZE) as u64, 0);
            assert!(!file.is_null() && (file as isize) > 0);
            let payload = [0xa5u8; 32];
            let mut pos = (PAGE_SIZE - 16) as i64;
            assert_eq!(
                kernel_write(file, payload.as_ptr().cast(), payload.len(), &mut pos),
                32
            );
            assert_eq!(pos, (PAGE_SIZE + 16) as i64);
            let mapping = (*file).f_mapping;
            let folio = shmem_read_folio_gfp(mapping, 0, GFP_KERNEL);
            assert!(!folio.is_null() && (folio as isize) > 0);
            let page = folio.cast::<Page>();
            let addr = page_address(page).cast::<u8>();
            assert_eq!(*addr, 0);
            assert_eq!(*addr.add(PAGE_SIZE - 1), 0xa5);
            assert_eq!(
                shmem_writeout(folio, ptr::null_mut(), ptr::null_mut()),
                AOP_WRITEPAGE_ACTIVATE
            );
            assert_eq!(*addr.add(PAGE_SIZE - 1), 0xa5);
            shmem_truncate_range((*file).f_inode, 0, -1);
            // A caller reference survives removal of the mapping reference.
            assert_eq!(*addr.add(PAGE_SIZE - 1), 0xa5);
            folio_put(folio);
            let fresh = shmem_read_folio_gfp(mapping, 0, GFP_KERNEL);
            assert_eq!(
                *page_address(fresh.cast()).cast::<u8>().add(PAGE_SIZE - 1),
                0
            );
            folio_put(fresh);
            fput_file(file);
        }
    }
}
