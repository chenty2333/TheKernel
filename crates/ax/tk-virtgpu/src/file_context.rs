// SPDX-License-Identifier: MIT
// Copyright 2026 TheKernel contributors.
//! DRM per-file host context and context-resource associations.

use core::{
    ffi::c_void,
    mem::size_of,
    ptr::{self, NonNull},
};

use axdriver_display::{ContextInit, GpuBatch, GpuFeatures, GpuQueue};
use tk_drm_upstream::{
    drm_device_types::DrmDevice, drm_file_types::DrmFile, drm_gem_types::DrmGemObject,
};
use tk_linux_kapi::{
    config::{EEXIST, EINVAL, EIO, ENODEV, ENOMEM, GFP_KERNEL},
    memory::{kfree, kmalloc},
};

use crate::{
    WAIT_NS, dev_errno,
    device::{DriverState, with_device_engine, with_device_state},
    gem::VirtioGpuObject,
};

#[repr(C)]
struct FilePrivate {
    context_id: u32,
    context_created: bool,
    init: ContextInit,
    initialized: bool,
}

/// Non-owning handle to the private state installed by DRM open. DRM keeps
/// the allocation live through each ioctl or GEM callback, up to postclose.
#[derive(Clone, Copy)]
pub(crate) struct FileContext(NonNull<FilePrivate>);

pub(crate) unsafe extern "C" fn virtgpu_open(_dev: *mut DrmDevice, file: *mut DrmFile) -> i32 {
    if file.is_null() {
        return -EINVAL;
    }
    // SAFETY: Allocates kernel heap memory sized for `FilePrivate` with standard GFP_KERNEL flags.
    // The pointer is checked for null before any dereference.
    let private = unsafe { kmalloc(size_of::<FilePrivate>(), GFP_KERNEL) }.cast::<FilePrivate>();
    if private.is_null() {
        return -ENOMEM;
    }
    // SAFETY: `private` was allocated with `kmalloc` above, verified non-null, and points to uninitialized
    // storage of `size_of::<FilePrivate>()`. `ptr::write` initializes it without reading or dropping old contents.
    // `file` was validated non-null above, and DRM core open guarantees exclusive access to `file->driver_priv`.
    unsafe {
        ptr::write(
            private,
            FilePrivate {
                context_id: 0,
                context_created: false,
                init: ContextInit::default(),
                initialized: false,
            },
        );
        (*file).driver_priv = private.cast();
    }
    0
}

pub(crate) unsafe extern "C" fn virtgpu_postclose(dev: *mut DrmDevice, file: *mut DrmFile) {
    if file.is_null() {
        return;
    }
    // SAFETY: `file` was checked non-null above; `driver_priv` was assigned during `virtgpu_open`
    // and DRM postclose guarantees exclusive access to the closing file.
    let private = unsafe { (*file).driver_priv.cast::<FilePrivate>() };
    if private.is_null() {
        return;
    }
    // SAFETY: `private` was verified non-null and points to the valid `FilePrivate` allocated during
    // open. We safely read the context fields before freeing the allocation.
    let (context_created, context_id) =
        unsafe { ((*private).context_created, (*private).context_id) };
    if context_created {
        // SAFETY: `dev` is a valid DRM device pointer provided by DRM core during postclose.
        // `with_device_engine` synchronizes engine access under its internal lock to submit context destruction.
        let _ = unsafe {
            with_device_engine(dev, |engine, display| {
                if let Ok(fence) = engine.submit(
                    display,
                    GpuQueue::Control,
                    GpuBatch::DestroyContext {
                        context: context_id,
                    },
                ) {
                    let _ = engine.wait(display, fence, WAIT_NS);
                    let _ = engine.reap(fence);
                }
            })
        };
    }
    // SAFETY: `private` was allocated with `kmalloc` in `virtgpu_open` and has not been freed yet;
    // no concurrent access exists during postclose.
    unsafe { kfree(private.cast::<c_void>()) };
    // SAFETY: `file` was verified non-null; clear `driver_priv` to avoid dangling references.
    unsafe { (*file).driver_priv = ptr::null_mut() };
}

impl FileContext {
    /// # Safety
    ///
    /// A non-null `file` must be a live DRM file. The returned handle may not
    /// outlive that file's driver-private allocation.
    pub(crate) unsafe fn from_file(file: *mut DrmFile) -> Result<Self, i32> {
        if file.is_null() {
            return Err(-EINVAL);
        }
        // SAFETY: The caller guarantees a live DRM file; DRM keeps its
        // driver_priv stable from open to postclose.
        NonNull::new(unsafe { (*file).driver_priv.cast::<FilePrivate>() })
            .map(Self)
            .ok_or(-ENODEV)
    }

    /// # Safety
    ///
    /// The private state must be live and the context already created, with
    /// its creation synchronized with this read.
    pub(crate) unsafe fn id(self) -> u32 {
        // SAFETY: The caller guarantees liveness and synchronization.
        unsafe { (*self.0.as_ptr()).context_id }
    }

    /// # Safety
    ///
    /// The private state must be live and its device state lock held.
    pub(crate) unsafe fn rings_locked(self) -> u32 {
        // SAFETY: The device state lock serializes access to context init.
        unsafe { (*self.0.as_ptr()).init.num_rings.max(1) }
    }

    unsafe fn is_created(self) -> bool {
        // SAFETY: The caller guarantees the private state is live and the
        // context state can be read at this call site.
        unsafe { (*self.0.as_ptr()).context_created }
    }

    /// # Safety
    ///
    /// The private state must be live and belong to `dev`, which must be a
    /// live DRM device or null.
    pub(crate) unsafe fn ensure(self, dev: *mut DrmDevice) -> i32 {
        // SAFETY: The caller guarantees both pointers are valid for this
        // operation; with_device_state takes the lock before ensure_locked.
        let result = unsafe { with_device_state(dev, |state| self.ensure_locked(state)) };
        result.map_or(-ENODEV, |result| result.err().unwrap_or(0))
    }

    /// # Safety
    ///
    /// The private state must be live and belong to the device whose state
    /// lock is held by the caller.
    pub(crate) unsafe fn ensure_locked(self, state: &mut DriverState) -> Result<(), i32> {
        let private = self.0.as_ptr();
        // SAFETY: The caller guarantees liveness and holds the state lock.
        if unsafe { self.is_created() } {
            return Ok(());
        }
        let name = b"thekernel".to_vec();
        // SAFETY: The caller holds the state lock while reading context init.
        let init = unsafe {
            if (*private).initialized {
                (*private).init
            } else {
                ContextInit::default()
            }
        };
        let fence = state
            .engine
            .submit(
                &mut *state.display,
                GpuQueue::Control,
                GpuBatch::CreateContext { name, init },
            )
            .map_err(dev_errno)?;
        let snapshot = state
            .engine
            .wait(&mut *state.display, fence, WAIT_NS)
            .map_err(dev_errno)?;
        let id = snapshot.context_id.ok_or(-EIO)?;
        let _ = state.engine.reap(fence);
        // SAFETY: Publish the created context in the live file-private state
        // while holding the device state lock.
        unsafe {
            (*private).context_id = id;
            (*private).context_created = true;
        }
        Ok(())
    }

    /// # Safety
    ///
    /// The private state must be live and belong to `dev`, which must be a
    /// live DRM device or null.
    pub(crate) unsafe fn initialize(self, dev: *mut DrmDevice, init: ContextInit) -> i32 {
        let private = self.0.as_ptr();
        // SAFETY: The caller guarantees liveness. with_device_state locks
        // the context check, parameter update and creation attempt together.
        let result = unsafe {
            with_device_state(dev, |state| {
                if self.is_created() {
                    return Err(-EEXIST);
                }
                (*private).init = init;
                (*private).initialized = true;
                if let Err(error) = self.ensure_locked(state) {
                    (*private).init = ContextInit::default();
                    (*private).initialized = false;
                    return Err(error);
                }
                Ok(())
            })
        };
        result.map_or(-ENODEV, |result| result.err().unwrap_or(0))
    }

    /// Associate a newly created blob with the file's context, if it has one.
    ///
    /// # Safety
    ///
    /// The private state must be live, belong to `dev`, and have its context
    /// state synchronized with this read. `dev` must be a live DRM device.
    pub(crate) unsafe fn attach_blob(self, dev: *mut DrmDevice, resource: u32) -> i32 {
        // SAFETY: The caller guarantees the private state can be read.
        let context = unsafe {
            if !self.is_created() {
                return 0;
            }
            self.id()
        };
        // SAFETY: The caller guarantees dev is live; the helper takes its
        // state lock for submission.
        let result = unsafe {
            with_device_state(dev, |state| {
                ContextResourceOp::Attach.submit_locked(state, context, resource)
            })
        };
        result.map_or(-ENODEV, |result| result.err().unwrap_or(0))
    }

    unsafe fn update_gem_resource(
        self,
        dev: *mut DrmDevice,
        object: *mut DrmGemObject,
        op: ContextResourceOp,
    ) -> i32 {
        // SAFETY: The GEM callback supplies live device, file and object
        // pointers. The context and resource checks stay under device lock.
        let result = unsafe {
            with_device_state(dev, |state| {
                if !self.is_created() {
                    return Ok(());
                }
                let resource = (*object.cast::<VirtioGpuObject>()).resource_id;
                if resource == 0 {
                    return Ok(());
                }
                op.submit_locked(state, self.id(), resource)
            })
        };
        result.map_or(-ENODEV, |result| result.err().unwrap_or(0))
    }
}

enum ContextResourceOp {
    Attach,
    Detach,
}

impl ContextResourceOp {
    fn submit_locked(
        self,
        state: &mut DriverState,
        context: u32,
        resource: u32,
    ) -> Result<(), i32> {
        let batch = match self {
            Self::Attach => GpuBatch::AttachResource { context, resource },
            Self::Detach => GpuBatch::DetachResource { context, resource },
        };
        let fence = state
            .engine
            .submit(&mut *state.display, GpuQueue::Control, batch)
            .map_err(dev_errno)?;
        state
            .engine
            .wait(&mut *state.display, fence, WAIT_NS)
            .map_err(dev_errno)?;
        let _ = state.engine.reap(fence);
        Ok(())
    }
}

pub(crate) unsafe extern "C" fn virtgpu_gem_open(
    object: *mut DrmGemObject,
    file: *mut DrmFile,
) -> i32 {
    if object.is_null() || file.is_null() {
        return -EINVAL;
    }
    // SAFETY: DRM holds the GEM object and file live through the open callback.
    let dev = unsafe { (*object).dev };
    // SAFETY: DRM holds the file and its private state live through this callback.
    let file_context = match unsafe { FileContext::from_file(file) } {
        Ok(private) => private,
        Err(error) => return error,
    };
    // SAFETY: The GEM object's device is live; the helper takes the device lock.
    let Some(features) = (unsafe { with_device_engine(dev, |engine, _| engine.modern_features()) })
    else {
        return -ENODEV;
    };
    // SAFETY: DRM keeps file_context live for this callback. This is the
    // existing unlocked fast-path check; ensure rechecks under the lock.
    let context_created = unsafe { file_context.is_created() };
    if features.contains(GpuFeatures::VIRGL_3D)
        && !features.contains(GpuFeatures::CONTEXT_INIT)
        && !context_created
    {
        // SAFETY: Both the device and file-private state are live.
        let error = unsafe { file_context.ensure(dev) };
        if error != 0 {
            return error;
        }
    }
    // SAFETY: The callback holds the device, file-private and object live.
    unsafe { file_context.update_gem_resource(dev, object, ContextResourceOp::Attach) }
}

pub(crate) unsafe extern "C" fn virtgpu_gem_close(object: *mut DrmGemObject, file: *mut DrmFile) {
    if object.is_null() || file.is_null() {
        return;
    }
    // SAFETY: DRM holds the GEM object live through the close callback.
    let dev = unsafe { (*object).dev };
    // SAFETY: DRM holds the file and its private state live through this callback.
    let file_context = match unsafe { FileContext::from_file(file) } {
        Ok(private) => private,
        Err(_) => return,
    };
    // SAFETY: The callback holds the device, file-private and object live.
    let _ = unsafe { file_context.update_gem_resource(dev, object, ContextResourceOp::Detach) };
}
