# tk-linux-rseq

`tk-linux-rseq` is a `no_std`, `forbid(unsafe_code)` policy leaf for
the Linux 7.2.3 normal (non-debug) restartable-sequence path. It provides:

- ABI-compatible 32-byte, 32-byte-aligned `RseqArea` and
  `RseqCriticalSection` values with compile-time layout assertions;
- descriptor-pointer admission under an explicit exclusive user limit,
  a 24-byte normal-path read plan that excludes the version/flags header,
  and conditional abort-target/signature-address validation;
- Linux CPU-ID sentinel decoding and equality checks;
- a one-registration lifecycle with non-wrapping epoch reservations;
- a thread-scoped preempt/signal/migrate event mask with non-wrapping resume
  revisions; and
- the pure `RestartDecision::{NoActive, ClearOnly, Abort}` restart gate.

The normal path follows `include/linux/rseq_entry.h:rseq_update_user_cs` in
Linux 7.2.3. It ignores descriptor version/flags and area flags, tests interval
membership with unsigned wrapping `ip - start_ip < post_commit_offset`, and
checks the abort target only for an actual abort. It does not add the optional
Linux debug path's checks for version, overflow, non-user start/end addresses,
or an abort target inside the critical section. The abort target must still
be below the exclusive user limit, at least four, and preceded by the matching
registration signature. Those security checks are never bypassed.

The optional rseq slice extension remains disabled. Accepting
`RSEQ_FLAG_SLICE_EXT_DEFAULT_ON` during registration does not advertise or
grant an extension. There is no speculative grant state machine here: real
support would require pre-reschedule IRQ admission, bounded CPU-local timer
expiry, syscall-entry revocation, and yield-result publication together. The
current adapter only observes scheduler switches and performs the normal
final return/signal restart gate. Disabled-profile `prctl` and slice-yield
results must not be reported as successful grant/revoke/expiry coverage.

## Side-effect contract

The crate never performs `rseq(2)`, usercopy, signature-word reads, IP/area
writes, IRQ masking, scheduling, or task ownership. The embedding kernel must
perform those operations in its final IRQ-disabled gate.

Every operation that can be followed by an external side effect reserves all
fallible epoch/revision transitions first:

1. call `prepare_register`, `prepare_unregister`, `begin_resume`,
   `prepare_fork`, or `prepare_exec`;
2. perform the adapter-side usercopy, area clear, signature read, or register
   update; then
3. call the matching `commit_*`/`on_exec_success` (infallible for the returned
   token), or `cancel_*` when the adapter operation failed. A failed fork must
   call `cancel_fork`.

An event revision raised between the side effect and finalization therefore
cannot strand a successful registration or abort behind a stale-plan error.
Abort reservations consume only the events captured by that abort; events
raised while the adapter is handling it remain pending. The same event
snapshot rules apply to `ClearOnly` and `NoActive`.

## Linux lifecycle distinctions

`fork_child(ForkMode::CloneVm)` models `CLONE_VM`: the child starts with no
registration and no pending events. `fork_child(ForkMode::PrivateVm)` models a
private-VM fork: registration and pending events are inherited. Both child
states advance their epoch and revision without wrapping or resetting them to
zero. When an adapter has an external fork side effect, use
`prepare_fork`/`commit_fork`/`cancel_fork` so child construction cannot fail
after a successful fork. A fork plan is a real parent reservation: lifecycle
operations and event publication are rejected until it is committed or
canceled. Its revision/epoch remain consumed on cancel so a later operation
cannot reuse the failed transaction identity.

Exec uses `prepare_exec` followed by `on_exec_success`; only the successful
commit clears registration and pending events. A failed exec must call
`cancel_exec` and leaves the state intact.

## Restart gate ordering and errno boundaries

When `RseqArea::rseq_cs == 0`, pass `None` for the descriptor: the gate returns
`NoActive` without reading a descriptor. For an active pointer, the adapter
must first check the event mask. With no pending preempt, signal, or migration
event, the gate returns `NoActive`: the adapter publishes the CPU fields but
must not copy the descriptor, read its signature, clear `rseq_cs`, or change
the saved IP. With an event pending, `RseqDescriptorReadPlan` admits the
pointer before usercopy and requests only the three eight-byte fields at
bytes 8..32. This matters when the ignored header lies on an inaccessible
preceding page. The adapter decodes those bytes and classifies the saved IP
using `RseqDescriptor::restart_signature_address`. An IP outside the wrapped
interval is `ClearOnly` without validating the abort target or touching its
signature. For an in-range IP, the adapter reads the word immediately before
an admitted `abort_ip`; only a matching registered signature produces `Abort`.

Descriptor pointer and in-window abort-location errors map to restart
invalid-data (`EINVAL`) classification. The descriptor read plan checks the
pointer but leaves cross-limit/unmapped field spans to adapter usercopy and
its `EFAULT` classification. Abort-signature address underflow is invalid
data, checked before usercopy; an actual signature-word usercopy failure is
an access fault. Signature mismatch is `RestartSignatureMismatch` (restart
`EINVAL`), while registration-signature mismatch remains `EPERM` for
`rseq(2)` unregister/duplicate checks. Both invalid-data and unrecoverable
access errors ultimately use the kernel's fatal rseq return path.

`ThreadRseq`, `RseqRegistrationState`, and every prepare/resume/exec/fork
transaction token are intentionally not `Clone`; copying a pending
reservation would create two possible finalize paths. Use the explicit
`prepare_fork`/`commit_fork`/`cancel_fork` API to obtain a child snapshot.

The crate does not access user memory. Its host tests cover normal-path
classification, exact copy geometry, signature security, and lifecycle
reservations against the pinned source semantics; they are not executions of
a Linux oracle or of the live kernel scheduling path. Optional Linux debug
behavior and live slice grants remain outside this profile.
