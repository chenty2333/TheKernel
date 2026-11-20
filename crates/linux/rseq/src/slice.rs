//! Linux 7.2.3 rseq time-slice extension state and user control word.

/// Offset of the V2-only control word (legacy rseq reserves these bytes).
pub const RSEQ_SLICE_CONTROL_OFFSET: usize = 28;
/// The default extension, in monotonic nanoseconds.
pub const RSEQ_SLICE_EXTENSION_NS: u64 = 5_000;
/// The current kernel exposes the extension to optimized V2 user areas.
pub const RSEQ_SLICE_EXT_AVAILABLE: u32 = 1 << 4;
/// The registering task has enabled extension requests.
pub const RSEQ_SLICE_EXT_ENABLED: u32 = 1 << 5;
/// Raw native syscall number, shared by entry work and the dispatcher.
pub const RSEQ_SLICE_YIELD_SYSCALL: usize = 471;

/// Native x86-64 `rseq_slice_ctrl.all`: two one-byte fields and two reserved bytes.
pub struct RseqSliceControl(u32);

impl RseqSliceControl {
    /// Decodes a copied control word.
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    /// Encodes `request=0, granted=1` while preserving both reserved bytes.
    pub const fn grant_word(self) -> Option<u32> {
        if self.0 & 0xff == 0 {
            None
        } else {
            Some((self.0 & 0xffff_0000) | 0x100)
        }
    }
}

/// Thread-local policy. The embedding kernel owns the usercopy, CPU-local
/// timer and scheduler decision. A grant must never survive a switch-out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RseqSliceState {
    enabled: bool,
    deadline: Option<u64>,
    yielded: bool,
    clear_pending: bool,
}

impl RseqSliceState {
    /// Constructs the policy for a new registration (or no registration).
    pub const fn new(enabled: bool) -> Self {
        Self {
            enabled,
            deadline: None,
            yielded: false,
            clear_pending: false,
        }
    }

    /// Whether this task enables extension requests.
    pub const fn enabled(&self) -> bool {
        self.enabled
    }

    /// Commits a validated and copied `prctl(SET)` change.
    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Absolute deadline of the outstanding grant, if any.
    pub const fn deadline(&self) -> Option<u64> {
        self.deadline
    }

    /// A revoked grant must not be exposed on a subsequent user return.
    pub const fn clear_pending(&self) -> bool {
        self.clear_pending
    }

    /// Retires the clear obligation only after userspace was updated.
    pub fn user_cleared(&mut self) {
        self.clear_pending = false;
    }

    /// Records a grant at a pending user IRQ reschedule after copying out the
    /// grant. The caller ensures no active grant and a valid scheduler edge.
    pub fn grant(&mut self, now: u64) -> Option<u64> {
        if !self.enabled || self.deadline.is_some() || self.clear_pending {
            return None;
        }
        let deadline = now.checked_add(RSEQ_SLICE_EXTENSION_NS)?;
        self.deadline = Some(deadline);
        Some(deadline)
    }

    /// Revokes the grant on a switch/invalid final return. Returns whether
    /// the caller still has a user-visible grant to clear.
    pub fn revoke(&mut self) -> bool {
        let granted = self.deadline.take().is_some();
        self.clear_pending |= granted;
        granted
    }

    /// Any syscall with an outstanding grant must reschedule. Only a yield
    /// syscall entering before its expiry publishes a positive result.
    pub fn on_syscall(&mut self, now: u64, yield_call: bool) -> bool {
        let Some(deadline) = self.deadline.take() else {
            return false;
        };
        self.clear_pending = true;
        self.yielded |= yield_call && now < deadline;
        true
    }

    /// Consumes the syscall-entry result for `rseq_slice_yield(2)`.
    pub fn take_yielded(&mut self) -> bool {
        core::mem::take(&mut self.yielded)
    }
}
