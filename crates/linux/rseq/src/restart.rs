use crate::{RseqArea, RseqDescriptor, RseqError, RseqEventMask};

/// Pure result of handling one scheduler/signal observation for an rseq area.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RestartDecision {
    /// No restart action is needed: either no descriptor was active or an
    /// in-range descriptor had no pending restart event.
    NoActive,
    /// A descriptor was active but the saved instruction pointer was outside
    /// its critical section; clear the area pointer only.
    ClearOnly,
    /// A descriptor was active and the saved instruction pointer was in its
    /// critical section; clear the pointer and branch to `abort_ip`.
    Abort,
}

/// Classifies one restart observation after the adapter has copied the
/// descriptor and, for an in-window restart, read the signature word
/// immediately before `abort_ip`. Use
/// [`RseqDescriptor::restart_signature_address`] to decide whether to read it.
///
/// `descriptor == None` is the explicit `rseq_cs == 0` path when the area is
/// inactive.  When the area contains a non-zero descriptor address, `None`
/// models an adapter usercopy failure and maps to `EFAULT`.
///
/// A return with no pending scheduler/signal/migration event is a publication
/// point only: it must update CPU fields, but must not inspect the active
/// descriptor, read its signature, clear `rseq_cs`, or alter the saved IP.
/// Once a decision succeeds, [`crate::ThreadRseq::begin_resume`] consumes the
/// event snapshot even for `NoActive` and `ClearOnly`; events published after
/// that snapshot remain pending for the next gate.
pub fn decide_restart(
    area: RseqArea,
    descriptor: Option<RseqDescriptor>,
    instruction_pointer: u64,
    pending_events: RseqEventMask,
    registration_signature: u32,
    abort_signature: u32,
) -> Result<RestartDecision, RseqError> {
    if area.rseq_cs == 0 {
        return Ok(RestartDecision::NoActive);
    }

    // Linux's restart/clear work is event-driven.  In particular, userspace
    // may publish a descriptor while returning from an ordinary syscall or
    // timer tick; that return must not validate its signature or clear the
    // pointer merely because the saved IP happens to be outside the window.
    if pending_events.is_empty() {
        return Ok(RestartDecision::NoActive);
    }

    let descriptor = descriptor.ok_or(RseqError::DescriptorReadFault)?;
    if area.rseq_cs != descriptor.address() {
        return Err(RseqError::ActiveDescriptorMismatch);
    }

    // Linux 7.2.3 include/linux/rseq_entry.h (rseq_update_user_cs):
    // clear a stale pointer outside the window without touching the signature.
    if descriptor.restart_signature_address(instruction_pointer)?.is_none() {
        return Ok(RestartDecision::ClearOnly);
    }
    if abort_signature != registration_signature {
        return Err(RseqError::RestartSignatureMismatch);
    }

    descriptor.validate_restart_flags(area.flags)?;
    Ok(RestartDecision::Abort)
}

/// Explicit name for the final IRQ-disabled restart gate.
pub fn restart_gate(
    area: RseqArea,
    descriptor: Option<RseqDescriptor>,
    instruction_pointer: u64,
    pending_events: RseqEventMask,
    registration_signature: u32,
    abort_signature: u32,
) -> Result<RestartDecision, RseqError> {
    decide_restart(
        area,
        descriptor,
        instruction_pointer,
        pending_events,
        registration_signature,
        abort_signature,
    )
}

impl RseqArea {
    /// Operation-neutral method form of [`decide_restart`].
    pub fn restart_decision(
        self,
        descriptor: Option<RseqDescriptor>,
        instruction_pointer: u64,
        pending_events: RseqEventMask,
        registration_signature: u32,
        abort_signature: u32,
    ) -> Result<RestartDecision, RseqError> {
        decide_restart(
            self,
            descriptor,
            instruction_pointer,
            pending_events,
            registration_signature,
            abort_signature,
        )
    }
}
