// SPDX-License-Identifier: GPL-2.0-only
// Copyright 2026 TheKernel contributors.
//! LinuxKPI dma-fence core: Linux 7.2.3 `drivers/dma-buf/dma-fence.c` and
//! `include/linux/dma-fence.h`. Fence containers live in `dma_fence_array` and
//! `dma_fence_chain`; reservation objects live in `dma_resv`.
//!
//! The `dma_fence_*` C ABI is defined here once, so i915 and the kernel link
//! the same symbols.

#![allow(unsafe_code)]

use core::{
    ffi::{c_char, c_int, c_long, c_ulong, c_void},
    mem::ManuallyDrop,
    ptr,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
    time::Duration,
};

use crate::{
    config::{EINVAL, ENOENT, MAX_SCHEDULE_TIMEOUT},
    list::{INIT_LIST_HEAD, list_add_tail, list_del_init, list_empty, list_splice_init},
    locks::{spin_lock_irqsave_raw, spin_unlock_irqrestore_raw},
    memory::{kref_get_unless_zero, kref_init, kref_put},
    primitives::ktime_get,
    types::{
        DmaFence, DmaFenceCb, DmaFenceLock, DmaFenceOps, DmaFenceTimestamp, Kref, ListHead,
        RcuHead, Spinlock,
    },
    wait::wait_until,
};

/// `enum dma_fence_flag_bits` (include/linux/dma-fence.h).
pub const DMA_FENCE_FLAG_INLINE_LOCK_BIT: u32 = 1;
pub const DMA_FENCE_FLAG_SIGNALED_BIT: u32 = 3;
pub const DMA_FENCE_FLAG_TIMESTAMP_BIT: u32 = 4;
pub const DMA_FENCE_FLAG_ENABLE_SIGNAL_BIT: u32 = 5;
pub const DMA_FENCE_FLAG_USER_BITS: u32 = 6;

// Linux driver-name and timeline-name strings of the generic fence ops.
static DRIVER_NAME: &[u8] = b"dma-fence\0";
static WORK_NAME: &[u8] = b"work\0";
static DMA_FENCE_WAITERS: axtask::WaitQueue = axtask::WaitQueue::new();

/// Wake generic dma-fence default waiters after a source fence is signaled.
pub fn wake_dma_fence_waiters() {
    DMA_FENCE_WAITERS.notify_all(false);
}

/// Linux `dma_fence_default_wait()`: wait on the source signaled flag, honor
/// interruptible waits, and return remaining jiffies (or Linux's timeout /
/// restart error value). The source callback list is woken by the shared
/// dma-fence signal path; spurious notifications always recheck the flag.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_default_wait(
    fence: *mut DmaFence,
    interruptible: bool,
    timeout: c_long,
) -> c_long {
    if fence.is_null() {
        return -(crate::config::EINVAL as c_long);
    }
    // SAFETY: the caller's live fence reference is retained for the wait.
    let signaled = || unsafe { dma_fence_is_signaled(fence) };
    if signaled() {
        // Linux reports at least one remaining jiffy when a zero-timeout probe
        // finds an already-completed fence.
        return if timeout != 0 { timeout } else { 1 };
    }
    if interruptible && unsafe { crate::signal::signal_pending_state(1, current_task_ptr()) } {
        return -512; // -ERESTARTSYS
    }
    if timeout == 0 {
        return 0;
    }

    // Arm driver completion before parking so a fence that becomes signaled
    // between the check above and the wait cannot sleep forever.
    unsafe { dma_fence_enable_sw_signaling(fence) };

    let start = axhal::time::monotonic_time_nanos();
    let result = if timeout == crate::config::MAX_SCHEDULE_TIMEOUT as c_long {
        if interruptible {
            DMA_FENCE_WAITERS.wait_until_interruptible(signaled)
        } else {
            DMA_FENCE_WAITERS.wait_until(signaled)
        }
        .map(|_| false)
    } else {
        let ticks = timeout.max(0) as u64;
        let hz = u64::from(crate::config::CONFIG_HZ);
        let duration = Duration::from_secs(ticks / hz)
            .saturating_add(Duration::from_nanos((ticks % hz) * 1_000_000_000 / hz));
        if interruptible {
            DMA_FENCE_WAITERS.wait_timeout_until_interruptible(duration, signaled)
        } else {
            DMA_FENCE_WAITERS.wait_timeout_until(duration, signaled)
        }
    };

    match result {
        // The Linux wait-queue API returns false when its condition wins and
        // true when the deadline expires.
        Ok(true) => 0,
        Ok(false) if signaled() => {
            let elapsed = axhal::time::monotonic_time_nanos().saturating_sub(start);
            let elapsed_ticks =
                elapsed.saturating_mul(u64::from(crate::config::CONFIG_HZ)) / 1_000_000_000;
            timeout.saturating_sub(elapsed_ticks as c_long).max(1)
        }
        Ok(false) => 0,
        Err(axtask::WaitError::Interrupted) => -512, // -ERESTARTSYS
        Err(_) => -(crate::config::EIO as c_long),
    }
}

fn current_task_ptr() -> *mut c_void {
    axhal::percpu::current_task_ptr::<()>().cast_mut().cast()
}

/// `dma_fence_get()` requires the caller to already own a live fence
/// reference. Null remains interoperable with null request/fence pointers.
#[unsafe(no_mangle)]
pub extern "C" fn dma_fence_get(fence: *mut DmaFence) -> *mut DmaFence {
    if fence.is_null() {
        return fence;
    }
    let got = unsafe { crate::memory::refcount_inc_not_zero(&(*fence).refcount.refcount) };
    assert!(got, "dma_fence_get requires an owned live fence reference");
    fence
}

/// `dma_fence_get_rcu()` is called inside the caller's RCU read-side section;
/// it returns null if the final reference has already been dropped.
pub fn dma_fence_get_rcu(fence: *mut DmaFence) -> *mut DmaFence {
    if fence.is_null() {
        return fence;
    }
    unsafe {
        if kref_get_unless_zero(&(*fence).refcount) {
            fence
        } else {
            core::ptr::null_mut()
        }
    }
}

/// `dma_fence_put()` is the header-inline `kref_put(..., dma_fence_release)`
/// operation. It dispatches the optional source ops release callback or
/// reclaims through the `dma_fence_free()` RCU path when none is supplied.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_put(fence: *mut DmaFence) {
    if fence.is_null() {
        return;
    }
    unsafe {
        kref_put(&mut (*fence).refcount, dma_fence_release_i915);
    }
}

unsafe extern "C" fn dma_fence_release_i915(refcount: *mut Kref) {
    if refcount.is_null() {
        return;
    }
    let fence = unsafe {
        refcount
            .cast::<u8>()
            .sub(core::mem::offset_of!(DmaFence, refcount))
            .cast::<DmaFence>()
    };
    crate::rcu::rcu_read_lock();
    let ops = unsafe { core::ptr::read_volatile(core::ptr::addr_of!((*fence).ops)) }
        .cast::<DmaFenceOps>();
    match if ops.is_null() {
        None
    } else {
        unsafe { (*ops).release }
    } {
        Some(release) => unsafe { release(fence) },
        None => {
            let head =
                unsafe { core::ptr::addr_of_mut!((*fence).timestamp_union.rcu).cast::<RcuHead>() };
            crate::rcu::call_rcu(head, dma_fence_free_rcu);
        }
    }
    crate::rcu::rcu_read_unlock();
}

unsafe extern "C" fn dma_fence_free_rcu(head: *mut RcuHead) {
    if head.is_null() {
        return;
    }
    let fence = unsafe {
        head.cast::<u8>()
            .sub(core::mem::offset_of!(DmaFence, timestamp_union))
            .cast::<DmaFence>()
    };
    unsafe { crate::memory::kfree(fence) };
}

/// Linux `dma_fence_set_deadline()`: propagate an absolute monotonic deadline
/// through every member of a fence chain and into the signaler's driver hook.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_set_deadline(fence: *mut DmaFence, deadline: i64) {
    if fence.is_null() {
        return;
    }
    let ops = unsafe { (*fence).ops.cast::<DmaFenceOps>() };
    if !ops.is_null() {
        if let Some(set_deadline) = unsafe { (*ops).set_deadline } {
            unsafe { set_deadline(fence, deadline) };
        }
    }
}

/// The spinlock protecting `fence`: the inline lock when the fence says so,
/// otherwise the external lock it was initialised with.
#[inline]
unsafe fn fence_spinlock(fence: *mut DmaFence) -> *mut Spinlock {
    // Flags are updated atomically after initialization, so inspect the lock
    // selector through the same atomic view even though it is immutable.
    // SAFETY: `fence` is live and the flags word is naturally aligned.
    let flags = unsafe {
        AtomicUsize::from_ptr(ptr::addr_of_mut!((*fence).flags).cast()).load(Ordering::Acquire)
    };
    if flags & (1 << DMA_FENCE_FLAG_INLINE_LOCK_BIT) != 0 {
        // SAFETY: the inline flag selects the initialized union member.
        unsafe { core::ptr::addr_of_mut!((*fence).lock).cast::<Spinlock>() }
    } else {
        // SAFETY: the external lock is valid for the fence lifetime by init.
        unsafe { (*fence).lock.extern_lock }
    }
}

/// Linux `dma_fence_spinlock()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_spinlock(fence: *mut DmaFence) -> *mut Spinlock {
    assert!(!fence.is_null());
    unsafe { fence_spinlock(fence) }
}

/// Linux `dma_fence_lock_irqsave()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_lock_irqsave(fence: *mut DmaFence, flags: *mut c_ulong) {
    assert!(!fence.is_null() && !flags.is_null());
    unsafe { spin_lock_irqsave_raw(fence_spinlock(fence), &mut *flags) };
}

/// Linux `dma_fence_unlock_irqrestore()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_unlock_irqrestore(fence: *mut DmaFence, flags: c_ulong) {
    assert!(!fence.is_null());
    unsafe { spin_unlock_irqrestore_raw(fence_spinlock(fence), flags) };
}

static DMA_FENCE_CONTEXT_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Linux `dma_fence_context_alloc()`: reserve `num` consecutive context ids
/// and return the first.
#[unsafe(no_mangle)]
pub extern "C" fn dma_fence_context_alloc(num: u32) -> u64 {
    DMA_FENCE_CONTEXT_COUNTER.fetch_add(u64::from(num), Ordering::Relaxed)
}

/// Linux `dma_fence_enable_sw_signaling()`: arm the fence's driver signaling
/// once. When the driver's `enable_signaling` reports the fence already done,
/// the fence is signaled.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_enable_sw_signaling(fence: *mut DmaFence) {
    assert!(!fence.is_null());
    let mut flags = 0;
    unsafe { dma_fence_lock_irqsave(fence, &mut flags) };
    // SAFETY: this function holds the live fence's lock.
    unsafe { enable_signaling_locked(fence) };
    unsafe { dma_fence_unlock_irqrestore(fence, flags) };
}

/// Arm driver callbacks once, returning whether the locked fence is pending.
///
/// # Safety
/// The caller owns a live fence reference and holds its spinlock.
unsafe fn enable_signaling_locked(fence: *mut DmaFence) -> bool {
    let bit = 1usize << DMA_FENCE_FLAG_ENABLE_SIGNAL_BIT;
    // SAFETY: the initialized flags word is aligned and atomically accessed.
    let previous = unsafe {
        AtomicUsize::from_ptr(ptr::addr_of_mut!((*fence).flags).cast())
            .fetch_or(bit, Ordering::AcqRel)
    };
    // SAFETY: the caller retains the live locked fence.
    if unsafe { fence_is_signaled_flag(fence) } {
        return false;
    }
    crate::rcu::rcu_read_lock();
    // SAFETY: the fence is retained, and RCU pins its operations table.
    let ops = unsafe {
        crate::rcu::rcu_dereference(ptr::addr_of!((*fence).ops).cast::<*mut DmaFenceOps>())
    };
    // SAFETY: a non-null operations table remains live within this RCU section.
    let pending = if previous & bit == 0 {
        unsafe { ops.as_ref() }
            .and_then(|ops| ops.enable_signaling)
            // SAFETY: this is the retained fence's enable hook, called with its lock held.
            .is_none_or(|enable| unsafe { enable(fence) })
    } else {
        true
    };
    crate::rcu::rcu_read_unlock();
    if !pending {
        // SAFETY: the caller still holds the fence lock.
        unsafe { dma_fence_signal_locked_inner(fence) };
    }
    pending
}

/// Linux `dma_fence_remove_callback()`: true when `cb` was still queued on the
/// fence (and is now removed), false when it had already run.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_remove_callback(
    fence: *mut DmaFence,
    cb: *mut DmaFenceCb,
) -> bool {
    assert!(!fence.is_null() && !cb.is_null());
    let mut flags = 0;
    unsafe { dma_fence_lock_irqsave(fence, &mut flags) };
    let queued = unsafe { !list_empty(&(*cb).node) };
    if queued {
        unsafe { list_del_init(core::ptr::addr_of_mut!((*cb).node)) };
    }
    unsafe { dma_fence_unlock_irqrestore(fence, flags) };
    queued
}

/// Linux `dma_fence_wait_timeout()`: wait up to `timeout` jiffies for `fence`.
/// Returns the remaining jiffies (at least 1) once signaled, or 0 on timeout.
/// A timeout of `MAX_SCHEDULE_TIMEOUT` waits without bound.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_wait_timeout(
    fence: *mut DmaFence,
    interruptible: bool,
    timeout: c_long,
) -> c_long {
    assert!(!fence.is_null());
    assert!(
        timeout >= 0,
        "dma_fence_wait_timeout() with negative timeout"
    );
    unsafe { dma_fence_enable_sw_signaling(fence) };
    let ops = unsafe { (*fence).ops.cast::<DmaFenceOps>().as_ref() };
    match ops.and_then(|ops| ops.wait) {
        Some(wait) => unsafe { wait(fence, interruptible, timeout) },
        None => unsafe { dma_fence_default_wait(fence, interruptible, timeout) },
    }
}

/// Linux DMA-fence initializer used by request and fence-work records.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_init(
    fence: *mut DmaFence,
    ops: *const DmaFenceOps,
    lock: *mut Spinlock,
    context: u64,
    seqno: u64,
) {
    assert!(!fence.is_null() && !ops.is_null());
    unsafe {
        if lock.is_null() {
            (*fence).lock = DmaFenceLock {
                inline_lock: Spinlock::new(),
            };
            (*fence).flags = 1 << DMA_FENCE_FLAG_INLINE_LOCK_BIT;
        } else {
            (*fence).lock = DmaFenceLock { extern_lock: lock };
            (*fence).flags = 0;
        }
        (*fence).ops = ops.cast();
        (*fence).timestamp_union = DmaFenceTimestamp {
            cb_list: ManuallyDrop::new(ListHead {
                next: ptr::null_mut(),
                prev: ptr::null_mut(),
            }),
        };
        INIT_LIST_HEAD(ptr::addr_of_mut!((*fence).timestamp_union.cb_list).cast());
        (*fence).context = context;
        (*fence).seqno = seqno;
        (*fence).error = 0;
        kref_init(ptr::addr_of_mut!((*fence).refcount));
    }
}

/// Linux `dma_fence_set_error()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_set_error(fence: *mut DmaFence, error: c_int) {
    if !fence.is_null() && error != 0 {
        unsafe { (*fence).error = error };
    }
}

/// Test the Linux signaled flag.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_is_signaled(fence: *mut DmaFence) -> bool {
    if fence.is_null() {
        return false;
    }
    // SAFETY: `fence` was checked non-null and is live per the caller contract.
    if unsafe { fence_is_signaled_flag(fence) } {
        return true;
    }
    // SAFETY: the caller holds the fence reference through the RCU-protected
    // driver callback.
    let done = unsafe { driver_reports_done(fence) };
    if done {
        // SAFETY: the fence is live; the normal signal path publishes the
        // driver's observed completion and wakes callbacks and waiters.
        unsafe { dma_fence_signal(fence) };
    }
    done
}

/// Whether the Linux signaled flag has been published.
///
/// # Safety
/// `fence` must point to a live fence.
pub(crate) unsafe fn fence_is_signaled_flag(fence: *mut DmaFence) -> bool {
    // SAFETY: the live fence contains a naturally aligned flags word.
    unsafe {
        AtomicUsize::from_ptr(ptr::addr_of_mut!((*fence).flags).cast()).load(Ordering::Acquire)
            & (1usize << DMA_FENCE_FLAG_SIGNALED_BIT)
            != 0
    }
}

/// Poll the driver's completion hook while its ops table is RCU-protected.
///
/// # Safety
/// `fence` must point to a live initialized fence.
unsafe fn driver_reports_done(fence: *mut DmaFence) -> bool {
    crate::rcu::rcu_read_lock();
    // SAFETY: the live fence's ops slot is read under RCU, and its table stays
    // valid for this read-side critical section.
    let table = unsafe {
        crate::rcu::rcu_dereference(ptr::addr_of!((*fence).ops).cast::<*mut DmaFenceOps>())
    };
    // SAFETY: the table pointer is null or valid during the RCU section.
    let done = unsafe { table.as_ref() }
        .and_then(|ops| ops.signaled)
        .is_some_and(|signaled| {
            // SAFETY: the fence is live and the ops callback is RCU-protected.
            unsafe { signaled(fence) }
        });
    crate::rcu::rcu_read_unlock();
    done
}

unsafe fn dma_fence_signal_timestamp_locked_inner(fence: *mut DmaFence, timestamp: i64) -> c_int {
    if fence.is_null() {
        return -EINVAL;
    }
    if unsafe {
        AtomicUsize::from_ptr(ptr::addr_of_mut!((*fence).flags).cast()).load(Ordering::Acquire)
            & (1usize << DMA_FENCE_FLAG_SIGNALED_BIT)
            != 0
    } {
        return -EINVAL;
    }
    let mut callback_list = ListHead {
        next: ptr::null_mut(),
        prev: ptr::null_mut(),
    };
    unsafe {
        INIT_LIST_HEAD(&mut callback_list);
        let callbacks = ptr::addr_of_mut!((*fence).timestamp_union.cb_list).cast::<ListHead>();
        list_splice_init(callbacks, &mut callback_list);
        (*fence).timestamp_union.timestamp = timestamp;
        AtomicUsize::from_ptr(ptr::addr_of_mut!((*fence).flags).cast()).fetch_or(
            (1usize << DMA_FENCE_FLAG_SIGNALED_BIT) | (1usize << DMA_FENCE_FLAG_TIMESTAMP_BIT),
            Ordering::Release,
        );
    }
    while !list_empty(&callback_list) {
        let node = callback_list.next;
        unsafe { list_del_init(node) };
        let callback = node.cast::<DmaFenceCb>();
        if let Some(function) = unsafe { (*callback).func } {
            unsafe { function(fence, callback) };
        }
    }
    wake_dma_fence_waiters();
    0
}

unsafe fn dma_fence_signal_locked_inner(fence: *mut DmaFence) {
    unsafe { dma_fence_signal_timestamp_locked_inner(fence, ktime_get()) };
}

/// Signal a fence with the current timestamp and run completion callbacks.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_signal(fence: *mut DmaFence) {
    unsafe { dma_fence_signal_timestamp(fence, ktime_get()) };
}

/// Signal a fence with an explicit completion timestamp, as the DRM event
/// helper does for page-flip events.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_signal_timestamp(fence: *mut DmaFence, timestamp: i64) -> c_int {
    if fence.is_null() {
        return -EINVAL;
    }
    let mut flags = 0;
    unsafe { fence_lock(fence, &mut flags) };
    let ret = unsafe { dma_fence_signal_timestamp_locked_inner(fence, timestamp) };
    unsafe { fence_unlock(fence, flags) };
    ret
}

/// Locked DMA-fence signal entry point used by the i915 request path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_signal_locked(fence: *mut DmaFence) {
    unsafe { dma_fence_signal_locked_inner(fence) };
}

/// Add a callback or report that the fence has already signaled.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_add_callback(
    fence: *mut DmaFence,
    callback: *mut DmaFenceCb,
    function: unsafe extern "C" fn(*mut DmaFence, *mut DmaFenceCb),
) -> c_int {
    if fence.is_null() || callback.is_null() {
        return -EINVAL;
    }
    let mut flags = 0;
    unsafe { fence_lock(fence, &mut flags) };
    // SAFETY: the callback is unpublished writable storage, and the live
    // fence is locked. Registration must arm composite/driver signaling, not
    // merely append a callback that the hardware will never deliver.
    unsafe { INIT_LIST_HEAD(ptr::addr_of_mut!((*callback).node)) };
    if !unsafe { enable_signaling_locked(fence) } {
        unsafe { fence_unlock(fence, flags) };
        return -ENOENT;
    }
    unsafe {
        (*callback).func = Some(function);
        INIT_LIST_HEAD(ptr::addr_of_mut!((*callback).node));
        list_add_tail(
            ptr::addr_of_mut!((*callback).node),
            ptr::addr_of_mut!((*fence).timestamp_union.cb_list).cast(),
        );
        fence_unlock(fence, flags);
    }
    0
}

/// Synchronous Linux fence wait used by source-order i915 helpers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_wait(fence: *mut DmaFence, intr: bool) -> c_int {
    if fence.is_null() {
        return -EINVAL;
    }
    let ret = unsafe { dma_fence_wait_timeout(fence, intr, MAX_SCHEDULE_TIMEOUT as c_long) };
    if ret > 0 { 0 } else { ret as c_int }
}

/// Resolve the Linux driver-name callback, retaining the stable static result.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_driver_name(fence: *mut DmaFence) -> *const c_char {
    if fence.is_null() {
        return DRIVER_NAME.as_ptr().cast();
    }
    let ops = unsafe { (*fence).ops.cast::<DmaFenceOps>() };
    if ops.is_null() {
        return DRIVER_NAME.as_ptr().cast();
    }
    unsafe {
        (*ops)
            .get_driver_name
            .map_or(DRIVER_NAME.as_ptr().cast(), |get| get(fence))
    }
}

/// Resolve the Linux timeline-name callback.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_timeline_name(fence: *mut DmaFence) -> *const c_char {
    if fence.is_null() {
        return WORK_NAME.as_ptr().cast();
    }
    let ops = unsafe { (*fence).ops.cast::<DmaFenceOps>() };
    if ops.is_null() {
        return WORK_NAME.as_ptr().cast();
    }
    if let Some(get) = unsafe { (*ops).get_timeline_name } {
        unsafe { get(fence) }
    } else {
        WORK_NAME.as_ptr().cast()
    }
}

/// Default Linux `dma_fence_free()` RCU reclamation path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_fence_free(fence: *mut DmaFence) {
    if fence.is_null() {
        return;
    }
    let head = unsafe { ptr::addr_of_mut!((*fence).timestamp_union.rcu).cast::<RcuHead>() };
    crate::rcu::call_rcu(head, dma_fence_free_rcu);
}

/// Linux `dma_fence_get_status_locked()`: 0 while pending, otherwise the
/// fence's error (negative) or 1 when it completed without one.
unsafe fn dma_fence_get_status_locked(fence: *mut DmaFence) -> c_int {
    // SAFETY: this helper is called with a live fence under its lock.
    if !unsafe { fence_is_signaled_flag(fence) } && unsafe { driver_reports_done(fence) } {
        // SAFETY: callers hold this fence's lock, so the locked signal path
        // can publish the driver's observed completion directly.
        unsafe { dma_fence_signal_locked_inner(fence) };
    }
    if !unsafe { fence_is_signaled_flag(fence) } {
        return 0;
    }
    match unsafe { (*fence).error } {
        0 => 1,
        error => error,
    }
}

/// Linux `dma_fence_get_status()`.
///
/// # Safety
/// `fence` must be a live fence.
pub unsafe fn dma_fence_get_status(fence: *mut DmaFence) -> c_int {
    let mut flags = 0;
    unsafe { fence_lock(fence, &mut flags) };
    let status = unsafe { dma_fence_get_status_locked(fence) };
    unsafe { fence_unlock(fence, flags) };
    status
}

/// Linux `dma_fence_timestamp()` (include/linux/dma-fence.h): the signal time
/// of a signaled fence; `ktime_get()` when asked about a pending one.
///
/// # Safety
/// `fence` must be a live fence.
pub unsafe fn dma_fence_timestamp(fence: *mut DmaFence) -> i64 {
    if !unsafe { dma_fence_is_signaled(fence) } {
        return ktime_get();
    }
    while unsafe {
        AtomicUsize::from_ptr(ptr::addr_of_mut!((*fence).flags).cast()).load(Ordering::Acquire)
            & (1usize << DMA_FENCE_FLAG_TIMESTAMP_BIT)
            == 0
    } {
        core::hint::spin_loop();
    }
    unsafe { (*fence).timestamp_union.timestamp }
}

/// Linux `dma_fence_is_later()` for fences of one ops table: sequence numbers
/// compare with wrap-around. Fences of different ops are never ordered.
///
/// # Safety
/// Both pointers must be live fences.
pub unsafe fn dma_fence_is_later(f1: *mut DmaFence, f2: *mut DmaFence) -> bool {
    if unsafe { (*f1).ops != (*f2).ops } {
        return false;
    }
    unsafe { ((*f1).seqno.wrapping_sub((*f2).seqno) as i64) > 0 }
}

/// Lock shared by the private stub fences: Linux gives each its inline lock,
/// and a stub is signaled at creation so the lock only serves status queries.
struct StubLock(core::cell::UnsafeCell<Spinlock>);
// SAFETY: the Spinlock is only used through the fence lock helpers.
unsafe impl Sync for StubLock {}
static STUB_LOCK: StubLock = StubLock(core::cell::UnsafeCell::new(Spinlock::new()));

unsafe extern "C" fn dma_fence_stub_get_name(_: *mut DmaFence) -> *const c_char {
    c"Unbound".as_ptr()
}

static DMA_FENCE_STUB_OPS: DmaFenceOps = DmaFenceOps {
    get_driver_name: Some(dma_fence_stub_get_name),
    get_timeline_name: Some(dma_fence_stub_get_name),
    enable_signaling: None,
    signaled: None,
    wait: None,
    release: None,
    set_deadline: None,
};

/// Linux `dma_fence_allocate_private_stub()`: a fence already signaled at
/// `timestamp`, not shared with any driver. Null on allocation failure.
///
/// # Safety
/// Returned fences are released with `dma_fence_put` like any other fence.
pub unsafe fn dma_fence_allocate_private_stub(timestamp: i64) -> *mut DmaFence {
    let fence = crate::memory::kzalloc_obj::<DmaFence>();
    if fence.is_null() {
        return ptr::null_mut();
    }
    unsafe {
        dma_fence_init(
            fence,
            ptr::addr_of!(DMA_FENCE_STUB_OPS),
            STUB_LOCK.0.get(),
            0,
            0,
        );
        (*fence).flags |= 1 << DMA_FENCE_FLAG_ENABLE_SIGNAL_BIT;
        // Linux dma_fence_signal_timestamp() with no callbacks queued.
        (*fence).timestamp_union.timestamp = timestamp;
        (*fence).flags |= (1 << DMA_FENCE_FLAG_SIGNALED_BIT) | (1 << DMA_FENCE_FLAG_TIMESTAMP_BIT);
    }
    fence
}

unsafe fn fence_lock(fence: *mut DmaFence, flags: &mut c_ulong) {
    // SAFETY: the live initialized fence's inline-lock flag selects its valid
    // union member, or its external lock remains valid by the init contract.
    let lock = unsafe { fence_spinlock(fence) };
    assert!(!lock.is_null(), "dma fence has no lock");
    unsafe { spin_lock_irqsave_raw(lock, flags) };
}

unsafe fn fence_unlock(fence: *mut DmaFence, flags: c_ulong) {
    // SAFETY: this matches the lock selected by `fence_lock` for this fence.
    let lock = unsafe { fence_spinlock(fence) };
    unsafe { spin_unlock_irqrestore_raw(lock, flags) };
}

#[cfg(test)]
static PROBE_CALLS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static PROBE_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
unsafe extern "C" fn probe_signaled(_: *mut DmaFence) -> bool {
    PROBE_CALLS.fetch_add(1, Ordering::Relaxed);
    PROBE_READY.load(Ordering::Acquire)
}

#[cfg(test)]
static PROBE_OPS: DmaFenceOps = DmaFenceOps {
    get_driver_name: None,
    get_timeline_name: None,
    enable_signaling: None,
    signaled: Some(probe_signaled),
    wait: None,
    release: None,
    set_deadline: None,
};

#[cfg(test)]
use alloc::boxed::Box;
#[cfg(test)]
static REMAINING_WAIT_CALLS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static REMAINING_WAIT_TIMEOUT: core::sync::atomic::AtomicI64 =
    core::sync::atomic::AtomicI64::new(0);
#[cfg(test)]
static ZERO_WAIT_CALLS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static ZERO_WAIT_TIMEOUT: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(-1);
#[cfg(test)]
static ERROR_WAIT_CALLS: AtomicUsize = AtomicUsize::new(0);
#[cfg(test)]
static ERROR_WAIT_TIMEOUT: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(-1);

#[cfg(test)]
unsafe extern "C" fn remaining_wait(
    fence: *mut DmaFence,
    _interruptible: bool,
    timeout: c_long,
) -> c_long {
    REMAINING_WAIT_CALLS.fetch_add(1, Ordering::Relaxed);
    REMAINING_WAIT_TIMEOUT.store(timeout, Ordering::Relaxed);
    unsafe { dma_fence_signal(fence) };
    3
}

#[cfg(test)]
unsafe extern "C" fn zero_timeout_wait(
    _fence: *mut DmaFence,
    _interruptible: bool,
    timeout: c_long,
) -> c_long {
    ZERO_WAIT_CALLS.fetch_add(1, Ordering::Relaxed);
    ZERO_WAIT_TIMEOUT.store(timeout, Ordering::Relaxed);
    0
}

#[cfg(test)]
unsafe extern "C" fn interrupted_wait(
    _fence: *mut DmaFence,
    _interruptible: bool,
    timeout: c_long,
) -> c_long {
    ERROR_WAIT_CALLS.fetch_add(1, Ordering::Relaxed);
    ERROR_WAIT_TIMEOUT.store(timeout, Ordering::Relaxed);
    -512
}

#[cfg(test)]
static REMAINING_WAIT_OPS: DmaFenceOps = DmaFenceOps {
    get_driver_name: None,
    get_timeline_name: None,
    enable_signaling: None,
    signaled: None,
    wait: Some(remaining_wait),
    release: None,
    set_deadline: None,
};

#[cfg(test)]
static ZERO_WAIT_OPS: DmaFenceOps = DmaFenceOps {
    get_driver_name: None,
    get_timeline_name: None,
    enable_signaling: None,
    signaled: None,
    wait: Some(zero_timeout_wait),
    release: None,
    set_deadline: None,
};

#[cfg(test)]
static ERROR_WAIT_OPS: DmaFenceOps = DmaFenceOps {
    get_driver_name: None,
    get_timeline_name: None,
    enable_signaling: None,
    signaled: None,
    wait: Some(interrupted_wait),
    release: None,
    set_deadline: None,
};

#[cfg(test)]
fn leaked_test_fence(ops: &'static DmaFenceOps, context: u64, seqno: u64) -> *mut DmaFence {
    let fence = Box::leak(Box::new(unsafe { core::mem::zeroed::<DmaFence>() }));
    unsafe { dma_fence_init(fence, ptr::from_ref(ops), ptr::null_mut(), context, seqno) };
    fence
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_external_lock_selects_initialized_inline_lock() {
        // SAFETY: DmaFence is a C record and dma_fence_init initializes every
        // field before the test reads it.
        let mut fence = unsafe { core::mem::zeroed::<DmaFence>() };
        // SAFETY: `fence` is local writable storage, and the static ops table
        // outlives it; a null lock requests the embedded lock.
        unsafe {
            dma_fence_init(
                &mut fence,
                ptr::addr_of!(DMA_FENCE_STUB_OPS),
                ptr::null_mut(),
                0,
                1,
            );
        }
        assert_ne!(
            fence.flags & (1 << DMA_FENCE_FLAG_INLINE_LOCK_BIT),
            0,
            "a null external lock must select the inline lock"
        );
        let inline_lock = ptr::addr_of_mut!(fence.lock.inline_lock);
        // SAFETY: the fence has just been initialized with this inline lock.
        assert_eq!(unsafe { dma_fence_spinlock(&mut fence) }, inline_lock);

        // SAFETY: Spinlock has a naturally aligned 32-bit atomic word, matching
        // the raw lock implementation in `locks.rs`.
        let word = unsafe { core::sync::atomic::AtomicU32::from_ptr(inline_lock.cast::<u32>()) };
        assert_eq!(word.load(Ordering::Acquire), 0);
        let mut flags = 0;
        // SAFETY: the initialized fence has a valid inline lock and `flags` is
        // writable storage for the saved interrupt state.
        unsafe { dma_fence_lock_irqsave(&mut fence, &mut flags) };
        assert_eq!(word.load(Ordering::Acquire), 1);
        // SAFETY: this releases the matching acquisition above.
        unsafe { dma_fence_unlock_irqrestore(&mut fence, flags) };
        assert_eq!(word.load(Ordering::Acquire), 0);
    }

    #[test]
    fn signaled_hook_publishes_completion_through_signal_path() {
        PROBE_CALLS.store(0, Ordering::Relaxed);
        PROBE_READY.store(false, Ordering::Release);
        // SAFETY: dma_fence_init initializes the C-layout record before use.
        let mut fence = unsafe { core::mem::zeroed::<DmaFence>() };
        let mut lock = Spinlock::new();
        crate::locks::spin_lock_init(&mut lock);
        // SAFETY: local fence and lock storage remain valid for this test, and
        // the static ops table outlives the fence.
        unsafe { dma_fence_init(&mut fence, ptr::addr_of!(PROBE_OPS), &mut lock, 1, 3) };

        // SAFETY: the initialized stack fence is live throughout this test.
        assert!(!unsafe { dma_fence_is_signaled(&mut fence) });
        assert_eq!(PROBE_CALLS.load(Ordering::Relaxed), 1);
        PROBE_READY.store(true, Ordering::Release);
        // SAFETY: same live fence; the driver's completion is converted to a
        // normal signal so future checks use the published flag.
        assert!(unsafe { dma_fence_is_signaled(&mut fence) });
        assert_ne!(
            fence.flags & (1 << DMA_FENCE_FLAG_SIGNALED_BIT),
            0,
            "driver-reported completion must be published"
        );
        assert_eq!(PROBE_CALLS.load(Ordering::Relaxed), 2);
        // SAFETY: once signaled, the live fence no longer needs its driver hook.
        assert!(unsafe { dma_fence_is_signaled(&mut fence) });
        assert_eq!(PROBE_CALLS.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn wait_timeout_preserves_wait_results_and_zero_timeout() {
        let signaled = leaked_test_fence(&DMA_FENCE_STUB_OPS, 1, 1);
        // SAFETY: the leaked fence is live and owned by this test.
        unsafe {
            dma_fence_signal(signaled);
            assert_eq!(dma_fence_wait_timeout(signaled, false, 0), 1);
            assert_eq!(dma_fence_wait_timeout(signaled, false, 9), 9);
        }

        REMAINING_WAIT_CALLS.store(0, Ordering::Relaxed);
        REMAINING_WAIT_TIMEOUT.store(0, Ordering::Relaxed);
        let completed = leaked_test_fence(&REMAINING_WAIT_OPS, 2, 2);
        // SAFETY: the scripted callback signals this live fence before returning.
        unsafe {
            assert_eq!(dma_fence_wait_timeout(completed, false, 11), 3);
            assert!(dma_fence_is_signaled(completed));
        }
        assert_eq!(REMAINING_WAIT_CALLS.load(Ordering::Relaxed), 1);
        assert_eq!(REMAINING_WAIT_TIMEOUT.load(Ordering::Relaxed), 11);

        ZERO_WAIT_CALLS.store(0, Ordering::Relaxed);
        ZERO_WAIT_TIMEOUT.store(-1, Ordering::Relaxed);
        let pending = leaked_test_fence(&ZERO_WAIT_OPS, 3, 3);
        // SAFETY: the zero-timeout callback only records the requested budget.
        unsafe { assert_eq!(dma_fence_wait_timeout(pending, false, 0), 0) };
        assert_eq!(ZERO_WAIT_CALLS.load(Ordering::Relaxed), 1);
        assert_eq!(ZERO_WAIT_TIMEOUT.load(Ordering::Relaxed), 0);

        ERROR_WAIT_CALLS.store(0, Ordering::Relaxed);
        ERROR_WAIT_TIMEOUT.store(-1, Ordering::Relaxed);
        let interrupted = leaked_test_fence(&ERROR_WAIT_OPS, 4, 4);
        // SAFETY: the scripted callback returns -ERESTARTSYS without sleeping.
        unsafe { assert_eq!(dma_fence_wait_timeout(interrupted, true, 7), -512) };
        assert_eq!(ERROR_WAIT_CALLS.load(Ordering::Relaxed), 1);
        assert_eq!(ERROR_WAIT_TIMEOUT.load(Ordering::Relaxed), 7);
    }
}
