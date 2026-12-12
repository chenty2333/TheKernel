//! IRQ-safe stack listeners shared by blocking synchronization primitives.

use core::{future::Future, mem::ManuallyDrop, pin::Pin};

use event_listener::{__private::StackSlot, Event};
use kernel_guard::NoPreemptIrqSave;
use kspin::SpinNoIrqGuard;

/// A stack-listener event whose list can also be notified from IRQ context.
///
/// The backend initializes its shared storage lazily. Paths that cannot
/// allocate must ensure a slot has been constructed before notifying.
#[derive(Default)]
pub struct IrqSafeEvent {
    event: Event,
}

impl IrqSafeEvent {
    /// Creates an empty event.
    pub const fn new() -> Self {
        Self {
            event: Event::new(),
        }
    }

    /// Pin this slot, then call [`IrqSafeListenerSlot::listen`] before
    /// checking the condition whose changes the event announces.
    pub fn slot(&self) -> IrqSafeListenerSlot<'_> {
        let _guard = NoPreemptIrqSave::new();
        IrqSafeListenerSlot {
            slot: ManuallyDrop::new(StackSlot::new(&self.event)),
        }
    }

    /// Notify up to `count` listeners, excluding local IRQs and preemption.
    pub fn notify(&self, count: usize) -> usize {
        let _guard = NoPreemptIrqSave::new();
        self.event.notify(count)
    }

    /// Notify while the caller's IRQ-safe protocol lock still protects
    /// handoff. The guard proves IRQ exclusion without nesting another one.
    pub fn notify_locked<T>(&self, count: usize, _guard: &SpinNoIrqGuard<'_, T>) -> usize {
        self.event.notify(count)
    }
}

// The no_std Event backend uses a plain spinlock, including during listener
// insertion/removal. An IRQ may notify this same queue, so every operation
// touching its listener list must exclude local IRQs and preemption. Keep
// ownership of the pinned slot here so cancellation also removes it guarded.
/// Owns a stack listener with IRQ-safe registration, polling and destruction.
pub struct IrqSafeListenerSlot<'ev> {
    slot: ManuallyDrop<StackSlot<'ev, ()>>,
}

impl IrqSafeListenerSlot<'_> {
    /// Registers a listener whose polling excludes local IRQs and preemption.
    pub fn listen(self: Pin<&mut Self>) -> impl Future<Output = ()> + Unpin + '_ {
        let _guard = NoPreemptIrqSave::new();
        // SAFETY: the slot is structurally pinned with this owner and is never
        // moved again, including during its guarded in-place destruction.
        let mut listener =
            unsafe { Pin::new_unchecked(&mut *self.get_unchecked_mut().slot) }.listen();
        core::future::poll_fn(move |cx| {
            let _guard = NoPreemptIrqSave::new();
            Pin::new(&mut listener).poll(cx)
        })
    }
}

impl Drop for IrqSafeListenerSlot<'_> {
    fn drop(&mut self) {
        let _guard = NoPreemptIrqSave::new();
        // SAFETY: this is the sole destruction of the slot; ManuallyDrop keeps
        // its listener removal inside the IRQ exclusion boundary.
        unsafe { ManuallyDrop::drop(&mut self.slot) };
    }
}

#[cfg(test)]
mod tests {
    use core::task::{Context, Waker};

    use super::*;

    #[test]
    fn notification_between_registration_and_first_poll_is_retained() {
        let event = IrqSafeEvent::new();
        let mut slot = core::pin::pin!(event.slot());
        let mut listener = slot.as_mut().listen();
        // The alarm worker inspects its queue and prepares a deadline here,
        // before block_on has installed any waker.
        assert_eq!(event.notify(1), 1);
        let mut cx = Context::from_waker(Waker::noop());
        assert!(Pin::new(&mut listener).poll(&mut cx).is_ready());
    }
}
