// SPDX-License-Identifier: MIT
// Copyright 2026 TheKernel contributors. See ../../LICENSE-MIT.
//! LinuxKPI reservation objects: Linux 7.2.3 `drivers/dma-buf/dma-resv.c` and
//! `include/linux/dma-resv.h`. Each `dma_resv` keeps its fences in a native
//! sidecar; the iterator and wait helpers read it through `dma_resv_iter_next`.

#![allow(unsafe_code)]

use alloc::{
    alloc::{alloc, dealloc},
    vec::Vec,
};
use core::{
    ffi::{c_int, c_long, c_void},
    mem::size_of,
    ptr,
    sync::atomic::{AtomicPtr, Ordering},
};

use crate::{
    config::{EINVAL, ENOMEM},
    dma_fence::{
        dma_fence_context_alloc, dma_fence_get, dma_fence_is_signaled, dma_fence_put,
        dma_fence_wait_timeout,
    },
    dma_fence_array::dma_fence_array_create_owned,
    types::{DmaFence, DmaResv},
};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DmaResvIter {
    obj: *mut DmaResv,
    usage: u32,
    fence: *mut DmaFence,
    fence_usage: u32,
    index: u32,
    fences: *mut c_void,
    num_fences: u32,
    is_restarted: bool,
}

const _: [(); 48] = [(); size_of::<DmaResvIter>()];

impl DmaResvIter {
    fn new(resv: *mut DmaResv, usage: u32) -> Self {
        Self {
            obj: resv,
            usage,
            fence: ptr::null_mut(),
            fence_usage: 0,
            index: 0,
            fences: ptr::null_mut(),
            num_fences: 0,
            is_restarted: false,
        }
    }
}

#[repr(C)]
struct ReservedFence {
    fence: *mut DmaFence,
    usage: u32,
}

struct ReservationState {
    entries: spin::Mutex<Vec<ReservedFence>>,
}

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

unsafe fn reservation_state(
    resv: *mut DmaResv,
    create: bool,
) -> Result<*mut ReservationState, c_int> {
    if resv.is_null() {
        return Err(-EINVAL);
    }
    let slot = unsafe {
        AtomicPtr::from_ptr(ptr::addr_of_mut!((*resv).fences).cast::<*mut ReservationState>())
    };
    let current = slot.load(Ordering::Acquire);
    if !current.is_null() || !create {
        return Ok(current);
    }
    let state = unsafe {
        alloc_object(ReservationState {
            entries: spin::Mutex::new(Vec::new()),
        })
    };
    if state.is_null() {
        return Err(-ENOMEM);
    }
    match slot.compare_exchange(ptr::null_mut(), state, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => Ok(state),
        Err(existing) => {
            unsafe { free_object(state) };
            Ok(existing)
        }
    }
}

/// Reserve capacity in the native reservation list. The backing allocation is
/// real and all later fence insertion paths retain a reference.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_resv_reserve_fences(resv: *mut DmaResv, count: u32) -> c_int {
    let state = match unsafe { reservation_state(resv, true) } {
        Ok(state) => state,
        Err(error) => return error,
    };
    match unsafe { (*state).entries.lock().try_reserve(count as usize) } {
        Ok(()) => 0,
        Err(_) => -ENOMEM,
    }
}

/// Linux `dma_resv_add_fence()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_resv_add_fence(resv: *mut DmaResv, fence: *mut DmaFence, usage: u32) {
    unsafe { dma_resv_add_fence_native(resv, fence, usage) };
}

/// Insert a fence into the reservation and retain its ownership reference.
pub unsafe fn dma_resv_add_fence_native(resv: *mut DmaResv, fence: *mut DmaFence, usage: u32) {
    assert!(!fence.is_null(), "dma_resv_add_fence received a null fence");
    let state = unsafe { reservation_state(resv, true) }
        .unwrap_or_else(|error| panic!("dma_resv_add_fence failed: {error}"));
    let mut entries = unsafe { (*state).entries.lock() };
    // Completed fences no longer constrain a waiter. Reuse a completed slot
    // with the same usage instead of growing the reservation forever; pending
    // fences are never displaced.
    let reusable = entries.iter().position(|entry| {
        entry.usage == usage && unsafe { crate::dma_fence::fence_is_signaled_flag(entry.fence) }
    });
    if let Some(index) = reusable {
        let old = entries[index].fence;
        dma_fence_get(fence);
        entries[index] = ReservedFence { fence, usage };
        drop(entries);
        unsafe { dma_fence_put(old) };
        return;
    }
    if entries.len() == entries.capacity() {
        entries
            .try_reserve(1)
            .expect("dma_resv_add_fence requires successful prior reservation");
    }
    dma_fence_get(fence);
    entries.push(ReservedFence { fence, usage });
    drop(entries);
}

/// Iterate reservation fences with Linux's usage ordering and a live cursor
/// reference, released by the caller after iteration.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_resv_iter_next(cursor: *mut DmaResvIter) -> *mut DmaFence {
    if cursor.is_null() {
        return ptr::null_mut();
    }
    let state = match unsafe { reservation_state((*cursor).obj, false) } {
        Ok(state) if !state.is_null() => state,
        _ => return ptr::null_mut(),
    };
    let entries = unsafe { (*state).entries.lock() };
    let usage = unsafe { (*cursor).usage };
    let start = unsafe { (*cursor).index as usize };
    let next = entries
        .iter()
        .enumerate()
        .skip(start)
        .find(|(_, entry)| entry.usage <= usage);
    let Some((index, entry)) = next else {
        return ptr::null_mut();
    };
    let new_fence = dma_fence_get(entry.fence);
    let old_fence = unsafe { (*cursor).fence };
    if !old_fence.is_null() {
        unsafe { dma_fence_put(old_fence) };
    }
    unsafe {
        (*cursor).fence = new_fence;
        (*cursor).fence_usage = entry.usage;
        (*cursor).index = index.saturating_add(1) as u32;
        (*cursor).fences = state.cast();
        (*cursor).num_fences = entries.len() as u32;
        (*cursor).is_restarted = false;
    }
    new_fence
}

/// Tear down the reservation sidecar and release all retained fence refs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_resv_fini(resv: *mut DmaResv) {
    if resv.is_null() {
        return;
    }
    let state = unsafe {
        AtomicPtr::from_ptr(ptr::addr_of_mut!((*resv).fences).cast::<*mut ReservationState>())
            .swap(ptr::null_mut(), Ordering::AcqRel)
    };
    if state.is_null() {
        return;
    }
    for entry in unsafe { (*state).entries.lock() }.iter() {
        unsafe { dma_fence_put(entry.fence) };
    }
    unsafe { free_object(state) };
}

/// Initialize a reservation sidecar when a framework owner initializes its
/// `dma_resv` record, including its native WW mutex.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_resv_init(resv: *mut DmaResv) {
    if resv.is_null() {
        return;
    }
    unsafe {
        crate::mutex::mutex_init(ptr::addr_of_mut!((*resv).lock.base));
        (*resv).lock.ctx = ptr::null_mut();
    }
    let slot = unsafe {
        AtomicPtr::from_ptr(ptr::addr_of_mut!((*resv).fences).cast::<*mut ReservationState>())
    };
    slot.store(ptr::null_mut(), Ordering::Release);
}

/// Release the reference the reservation cursor holds on its current fence.
unsafe fn resv_iter_end(cursor: &mut DmaResvIter) {
    if !cursor.fence.is_null() {
        unsafe { dma_fence_put(cursor.fence) };
        cursor.fence = core::ptr::null_mut();
    }
}

/// Linux `dma_resv_test_signaled()`: true when every fence at or below
/// `usage` has signaled.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_resv_test_signaled(resv: *mut c_void, usage: c_int) -> bool {
    assert!(!resv.is_null());
    let mut cursor = DmaResvIter::new(resv.cast(), usage as u32);
    let mut all = true;
    loop {
        // The cursor keeps the returned fence referenced until the next step.
        let fence = unsafe { dma_resv_iter_next(&mut cursor) };
        if fence.is_null() {
            break;
        }
        if !unsafe { dma_fence_is_signaled(fence) } {
            all = false;
            break;
        }
    }
    unsafe { resv_iter_end(&mut cursor) };
    all
}

/// Linux `dma_resv_wait_timeout()`: wait for every fence at or below `usage`.
/// Returns the remaining jiffies (at least 1), or 0 when the wait timed out.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_resv_wait_timeout(
    resv: *mut c_void,
    usage: c_int,
    intr: bool,
    timeout: c_long,
) -> c_long {
    assert!(!resv.is_null());
    let mut cursor = DmaResvIter::new(resv.cast(), usage as u32);
    let mut remaining = timeout;
    // A zero-timeout probe still reports one jiffy when every fence is already
    // complete; keep passing the original zero budget to pending fences so the
    // probe cannot block.
    let mut ret = if timeout != 0 { timeout } else { 1 };
    loop {
        let fence = unsafe { dma_resv_iter_next(&mut cursor) };
        if fence.is_null() {
            break;
        }
        ret = unsafe { dma_fence_wait_timeout(fence, intr, remaining) };
        if ret <= 0 {
            break;
        }
        if timeout != 0 {
            remaining = ret;
        }
    }
    unsafe { resv_iter_end(&mut cursor) };
    ret
}

/// Linux `dma_resv_get_singleton()`: one fence that stands for every fence at
/// or below `usage`. No fence gives NULL, one fence is returned by reference,
/// and several are gathered into a fence array that signals when all do.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn dma_resv_get_singleton(
    resv: *mut c_void,
    usage: c_int,
    fence_out: *mut *mut DmaFence,
) -> c_int {
    assert!(!resv.is_null() && !fence_out.is_null());
    // SAFETY: `fence_out` is writable per this function's caller contract; on
    // every error path the output must not retain an unrelated stale pointer.
    unsafe { *fence_out = ptr::null_mut() };
    let mut cursor = DmaResvIter::new(resv.cast(), usage as u32);
    // Every gathered fence takes its own reference; the cursor's reference is
    // released once iteration ends.
    let mut fences: alloc::vec::Vec<*mut DmaFence> = alloc::vec::Vec::new();
    loop {
        let fence = unsafe { dma_resv_iter_next(&mut cursor) };
        if fence.is_null() {
            break;
        }
        if fences.try_reserve(1).is_err() {
            // SAFETY: release the cursor's current reference before returning.
            unsafe { resv_iter_end(&mut cursor) };
            for owned in fences.drain(..) {
                // SAFETY: each element is a reference retained by this call.
                unsafe { dma_fence_put(owned) };
            }
            return -ENOMEM;
        }
        fences.push(unsafe { dma_fence_get(fence) });
    }
    unsafe { resv_iter_end(&mut cursor) };
    let needs_array = fences.len() > 1;
    let result = match fences.len() {
        0 => core::ptr::null_mut(),
        1 => fences[0],
        _ => unsafe {
            dma_fence_array_create_owned(fences, dma_fence_context_alloc(1), 1).cast::<DmaFence>()
        },
    };
    if needs_array && result.is_null() {
        return -ENOMEM;
    }
    unsafe { *fence_out = result };
    0
}

#[cfg(test)]
mod tests {
    use alloc::boxed::Box;
    use core::sync::atomic::AtomicUsize;

    use super::*;
    use crate::{
        config::ENOENT,
        dma_fence::{
            dma_fence_add_callback, dma_fence_init, dma_fence_is_signaled, dma_fence_signal,
        },
        locks::spin_lock_init,
        types::{DmaFenceCb, DmaFenceOps, Spinlock},
    };
    const DMA_RESV_USAGE_KERNEL: u32 = 0;
    static CALLBACKS: AtomicUsize = AtomicUsize::new(0);
    static TEST_OPS: DmaFenceOps = DmaFenceOps {
        get_driver_name: None,
        get_timeline_name: None,
        enable_signaling: None,
        signaled: None,
        wait: None,
        release: None,
        set_deadline: None,
    };

    fn leaked_fence(context: u64, seqno: u64) -> *mut DmaFence {
        // SAFETY: dma_fence_init initializes the C-layout record before use.
        let fence = Box::leak(Box::new(unsafe { core::mem::zeroed::<DmaFence>() }));
        let lock = Box::leak(Box::new(Spinlock::new()));
        spin_lock_init(lock);
        // SAFETY: the leaked fence and lock remain live, and TEST_OPS is static.
        unsafe { dma_fence_init(fence, ptr::addr_of!(TEST_OPS), lock, context, seqno) };
        fence as *mut DmaFence
    }

    static WAIT_CALLS: AtomicUsize = AtomicUsize::new(0);
    static WAIT_TIMEOUT_0: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(-1);
    static WAIT_TIMEOUT_1: core::sync::atomic::AtomicI64 = core::sync::atomic::AtomicI64::new(-1);

    unsafe extern "C" fn scripted_wait(
        fence: *mut DmaFence,
        _intr: bool,
        timeout: c_long,
    ) -> c_long {
        match WAIT_CALLS.fetch_add(1, Ordering::Relaxed) {
            0 => WAIT_TIMEOUT_0.store(timeout, Ordering::Relaxed),
            1 => WAIT_TIMEOUT_1.store(timeout, Ordering::Relaxed),
            _ => {}
        }
        match unsafe { (*fence).seqno } {
            1 => {
                unsafe { dma_fence_signal(fence) };
                7
            }
            2 => {
                unsafe { dma_fence_signal(fence) };
                3
            }
            3 => -512,
            4 => 0,
            _ => unreachable!("unexpected scripted reservation fence"),
        }
    }

    static SCRIPTED_WAIT_OPS: DmaFenceOps = DmaFenceOps {
        get_driver_name: None,
        get_timeline_name: None,
        enable_signaling: None,
        signaled: None,
        wait: Some(scripted_wait),
        release: None,
        set_deadline: None,
    };

    fn reset_wait_state() {
        WAIT_CALLS.store(0, Ordering::Relaxed);
        WAIT_TIMEOUT_0.store(-1, Ordering::Relaxed);
        WAIT_TIMEOUT_1.store(-1, Ordering::Relaxed);
    }

    fn leaked_scripted_fence(context: u64, seqno: u64) -> *mut DmaFence {
        // SAFETY: dma_fence_init initializes the C-layout record before use.
        let fence = Box::leak(Box::new(unsafe { core::mem::zeroed::<DmaFence>() }));
        let lock = Box::leak(Box::new(Spinlock::new()));
        spin_lock_init(lock);
        // SAFETY: the leaked fence and lock remain live, and the scripted ops
        // table is static.
        unsafe {
            dma_fence_init(
                fence,
                ptr::addr_of!(SCRIPTED_WAIT_OPS),
                lock,
                context,
                seqno,
            )
        };
        fence
    }

    unsafe extern "C" fn completed(_: *mut DmaFence, _: *mut DmaFenceCb) {
        CALLBACKS.fetch_add(1, Ordering::Relaxed);
    }

    #[test]
    fn fence_callbacks_and_reservation_references_have_real_lifetimes() {
        unsafe {
            let mut fence: DmaFence = core::mem::zeroed();
            let mut lock: Spinlock = core::mem::zeroed();
            let ops: DmaFenceOps = core::mem::zeroed();
            spin_lock_init(&mut lock);
            dma_fence_init(&mut fence, &ops, &mut lock, 1, 2);
            let mut callback: DmaFenceCb = core::mem::zeroed();
            assert_eq!(
                dma_fence_add_callback(&mut fence, &mut callback, completed),
                0
            );
            assert!(!dma_fence_is_signaled(&mut fence));
            dma_fence_signal(&mut fence);
            dma_fence_signal(&mut fence);
            assert!(dma_fence_is_signaled(&mut fence));
            assert_eq!(CALLBACKS.load(Ordering::Relaxed), 1);
            assert_eq!(
                dma_fence_add_callback(&mut fence, &mut callback, completed),
                -ENOENT
            );
            // Also exercises the empty callback list and timestamp union switch.
            let mut empty: DmaFence = core::mem::zeroed();
            dma_fence_init(&mut empty, &ops, &mut lock, 1, 3);
            dma_fence_signal(&mut empty);
            let mut resv: DmaResv = core::mem::zeroed();
            dma_resv_init(&mut resv);
            assert_eq!(dma_resv_reserve_fences(&mut resv, 1), 0);
            dma_resv_add_fence_native(&mut resv, &mut fence, DMA_RESV_USAGE_KERNEL);
            let mut cursor: DmaResvIter = core::mem::zeroed();
            cursor.obj = &mut resv;
            cursor.usage = DMA_RESV_USAGE_KERNEL;
            assert_eq!(dma_resv_iter_next(&mut cursor), &mut fence as *mut _);
            assert!(dma_resv_iter_next(&mut cursor).is_null());
            dma_fence_put(cursor.fence);
            dma_resv_fini(&mut resv);
            assert_eq!(crate::memory::atomic_read(&fence.refcount.refcount.refs), 1);
        }
    }

    #[test]
    fn completed_reservation_slot_is_reused_without_dropping_pending_fences() {
        let pending = leaked_fence(21, 1);
        let completed = leaked_fence(22, 1);
        let replacement = leaked_fence(23, 1);
        // SAFETY: dma_resv_init initializes this C-layout record before use.
        let mut resv: DmaResv = unsafe { core::mem::zeroed() };
        unsafe {
            dma_resv_init(&mut resv);
            dma_resv_add_fence_native(&mut resv, pending, DMA_RESV_USAGE_KERNEL);
            dma_resv_add_fence_native(&mut resv, completed, DMA_RESV_USAGE_KERNEL);
            dma_fence_signal(completed);
            dma_resv_add_fence_native(&mut resv, replacement, DMA_RESV_USAGE_KERNEL);
        }
        let mut cursor: DmaResvIter = unsafe { core::mem::zeroed() };
        cursor.obj = &mut resv;
        cursor.usage = DMA_RESV_USAGE_KERNEL;
        // SAFETY: the reservation owns references to every returned fence until
        // the cursor advances or is ended.
        unsafe {
            assert_eq!(dma_resv_iter_next(&mut cursor), pending);
            assert_eq!(dma_resv_iter_next(&mut cursor), replacement);
            assert!(dma_resv_iter_next(&mut cursor).is_null());
            resv_iter_end(&mut cursor);
            assert_eq!(
                crate::memory::atomic_read(&(*completed).refcount.refcount.refs),
                1
            );
            dma_resv_fini(&mut resv);
        }
    }

    #[test]
    fn singleton_array_owns_a_kernel_buffer_for_its_members() {
        let _scheduler = crate::test_support::scheduler_context();
        let first = leaked_fence(11, 1);
        let second = leaked_fence(12, 1);
        // SAFETY: dma_resv_init initializes this C-layout record before use.
        let mut resv: DmaResv = unsafe { core::mem::zeroed() };
        // SAFETY: `resv` is fresh writable storage and both member fences are
        // live; the reservation and returned singleton own their references.
        unsafe {
            dma_resv_init(&mut resv);
            dma_resv_add_fence_native(&mut resv, first, DMA_RESV_USAGE_KERNEL);
            dma_resv_add_fence_native(&mut resv, second, DMA_RESV_USAGE_KERNEL);
        }
        let mut singleton = ptr::null_mut();
        // SAFETY: the reservation is live and `singleton` is writable output.
        assert_eq!(
            unsafe {
                dma_resv_get_singleton(
                    (&mut resv as *mut DmaResv).cast(),
                    DMA_RESV_USAGE_KERNEL as c_int,
                    &mut singleton,
                )
            },
            0
        );
        assert!(!singleton.is_null());
        // SAFETY: singleton is a newly created fence array whose member storage
        // remains owned by it after the temporary Vec was dropped.
        unsafe {
            assert_eq!(
                crate::dma_fence_array::dma_fence_array_first(singleton),
                first
            );
            assert_eq!(
                crate::dma_fence_array::dma_fence_array_next(singleton, 1),
                second
            );
            dma_fence_put(singleton);
            dma_resv_fini(&mut resv);
        }
    }

    #[test]
    fn empty_singleton_clears_the_output_pointer() {
        // SAFETY: dma_resv_init initializes this C-layout record before use.
        let mut resv: DmaResv = unsafe { core::mem::zeroed() };
        // SAFETY: `resv` is fresh writable storage.
        unsafe { dma_resv_init(&mut resv) };
        let mut singleton = 1usize as *mut DmaFence;
        // SAFETY: the reservation is live and `singleton` is writable output.
        assert_eq!(
            unsafe {
                dma_resv_get_singleton(
                    (&mut resv as *mut DmaResv).cast(),
                    DMA_RESV_USAGE_KERNEL as c_int,
                    &mut singleton,
                )
            },
            0
        );
        assert!(singleton.is_null());
        // SAFETY: no sidecar allocation was created for the empty reservation.
        unsafe { dma_resv_fini(&mut resv) };
    }

    #[test]
    fn reservation_wait_decrements_budget_and_stops_on_error() {
        // SAFETY: all fences and reservations in this test are either leaked or
        // initialized from writable storage, and every reservation is finalized.
        unsafe {
            let first = leaked_scripted_fence(31, 1);
            let second = leaked_scripted_fence(32, 2);
            let mut resv: DmaResv = core::mem::zeroed();
            dma_resv_init(&mut resv);
            dma_resv_add_fence_native(&mut resv, first, DMA_RESV_USAGE_KERNEL);
            dma_resv_add_fence_native(&mut resv, second, DMA_RESV_USAGE_KERNEL);
            reset_wait_state();
            assert_eq!(
                dma_resv_wait_timeout(
                    (&mut resv as *mut DmaResv).cast(),
                    DMA_RESV_USAGE_KERNEL as c_int,
                    false,
                    10,
                ),
                3
            );
            assert_eq!(WAIT_CALLS.load(Ordering::Relaxed), 2);
            assert_eq!(WAIT_TIMEOUT_0.load(Ordering::Relaxed), 10);
            assert_eq!(WAIT_TIMEOUT_1.load(Ordering::Relaxed), 7);
            dma_resv_fini(&mut resv);
            assert_eq!(
                crate::memory::atomic_read(&(*first).refcount.refcount.refs),
                1
            );
            assert_eq!(
                crate::memory::atomic_read(&(*second).refcount.refcount.refs),
                1
            );

            let interrupted = leaked_scripted_fence(33, 3);
            let untouched = leaked_scripted_fence(34, 1);
            dma_resv_init(&mut resv);
            dma_resv_add_fence_native(&mut resv, interrupted, DMA_RESV_USAGE_KERNEL);
            dma_resv_add_fence_native(&mut resv, untouched, DMA_RESV_USAGE_KERNEL);
            reset_wait_state();
            assert_eq!(
                dma_resv_wait_timeout(
                    (&mut resv as *mut DmaResv).cast(),
                    DMA_RESV_USAGE_KERNEL as c_int,
                    true,
                    20,
                ),
                -512
            );
            assert_eq!(WAIT_CALLS.load(Ordering::Relaxed), 1);
            assert_eq!(WAIT_TIMEOUT_0.load(Ordering::Relaxed), 20);
            assert_eq!(WAIT_TIMEOUT_1.load(Ordering::Relaxed), -1);
            // The interrupted reservation released its cursor reference and did
            // not consume the untouched fence's budget.
            assert_eq!(
                crate::memory::atomic_read(&(*untouched).refcount.refcount.refs),
                2
            );
            dma_resv_fini(&mut resv);
            assert_eq!(
                crate::memory::atomic_read(&(*untouched).refcount.refcount.refs),
                1
            );

            let mut empty: DmaResv = core::mem::zeroed();
            dma_resv_init(&mut empty);
            reset_wait_state();
            assert_eq!(
                dma_resv_wait_timeout(
                    (&mut empty as *mut DmaResv).cast(),
                    DMA_RESV_USAGE_KERNEL as c_int,
                    false,
                    0,
                ),
                1
            );
            dma_resv_fini(&mut empty);

            let complete = leaked_fence(35, 1);
            let pending = leaked_scripted_fence(36, 4);
            dma_fence_signal(complete);
            dma_resv_init(&mut resv);
            dma_resv_add_fence_native(&mut resv, complete, DMA_RESV_USAGE_KERNEL);
            dma_resv_add_fence_native(&mut resv, pending, DMA_RESV_USAGE_KERNEL);
            reset_wait_state();
            assert_eq!(
                dma_resv_wait_timeout(
                    (&mut resv as *mut DmaResv).cast(),
                    DMA_RESV_USAGE_KERNEL as c_int,
                    false,
                    0,
                ),
                0
            );
            assert_eq!(WAIT_CALLS.load(Ordering::Relaxed), 1);
            assert_eq!(WAIT_TIMEOUT_0.load(Ordering::Relaxed), 0);
            dma_resv_fini(&mut resv);
        }
    }
}
