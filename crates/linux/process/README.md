# tk-linux-process

`tk-linux-process` provides bounded process, thread-group, session, and
zombie lifecycle state without a crate-owned singleton. A kernel explicitly
owns a `ProcessDomain<Z>`; its `ProcessRegistry<Z>` is passed to topology
queries, and independent domains may safely reuse the same PID values.

The generic `Z` is an opaque, caller-defined durable zombie payload retained
by `Arc`. The core never reduces it to a raw UID or a global side table. This
crate does not define Linux wait-status encoding, credential snapshots, CPU
usage, or errno mapping. A Linux ABI adapter can define one immutable payload
containing exactly the state its `wait*`, procfs, accounting, namespace, and
permission paths require.

## Toolchain

The crate uses the root-pinned `nightly-2026-08-23` toolchain
(`rustc 1.100.0-nightly`, commit `c54751567`, dated 2026-08-22).
`rust-version` inherits the workspace's `1.100`; this is not a stable-Rust
compatibility guarantee. It uses `Arc::try_new` through `allocator_api`
so process-object allocation can return `ProcessError::NoMemory`.

```rust
use std::sync::Arc;

use tk_linux_process::{ExitOutcome, ProcessDomain};

#[derive(Clone, Debug, Eq, PartialEq)]
struct LinuxZombie {
    wait_status: i32,
    uid: u32,
}

let domain = ProcessDomain::<LinuxZombie>::try_new().unwrap();
let init = domain.try_new_init(1, None).unwrap();
let child_admission = domain.prepare_fork(&init, 2, Some(17)).unwrap();
let initial_thread = child_admission.prepare_thread(2).unwrap();
let child = child_admission
    .commit_with_thread(initial_thread)
    .unwrap();

assert_eq!(
    domain.exit(
        &child,
        Arc::new(LinuxZombie {
            wait_status: 0,
            uid: 0,
        }),
        drop,
    ),
    Ok(ExitOutcome::BecameZombie),
);
assert!(domain.reap(&child).unwrap());
```

## Consumer migration

A kernel adapter defines aliases such as `Process<LinuxZombieSnapshot>` and
owns one explicitly initialized domain. Historical calls change as follows:

- `Process::try_new_init(...)` becomes `PROCESS_DOMAIN.try_new_init(...)`;
- `parent.prepare_fork(...)` becomes `PROCESS_DOMAIN.prepare_fork(&parent, ...)`;
- live thread admission becomes `PROCESS_DOMAIN.prepare_thread(&process, tid)`;
- an unpublished fork consumes its `ProcessAdmission` into
  `prepare_initial_thread()`, then publishes the type-bound pair with the
  infallible composite `commit()`;
- `process.exit(...)` becomes `PROCESS_DOMAIN.exit(&process, snapshot, ...)`,
  making the durable wait/security snapshot mandatory before zombie state;
- `process.reap()` becomes `PROCESS_DOMAIN.reap(&process)`;
- session/group creation and group moves become domain operations over unique,
  liveness-checked identities;
- final thread removal uses `PROCESS_DOMAIN.exit_thread(...)`; its
  `FinalThread(ProcessExitAdmission)` variant binds membership removal and
  zombie authority in one reversible transaction, while `group_exit(code)`
  records the group code atomically;
- an infallible late thread publication returns `ThreadPublicationOutcome`, so
  an adapter can terminate a reservation that crossed an already-linearized
  group exit before making the task runnable;
- child, process-group, and session snapshots receive
  `PROCESS_DOMAIN.registry()`; and
- the historical `ZombieSnapshot` and `ProcessUsage` fields move into the
  kernel's `LinuxZombieSnapshot`/accounting adapter.

The adapter must serialize runtime-resource construction around fork, but the
crate itself now linearizes process/thread publication with exit. Reserved
thread tokens count as lifecycle ownership, stale process Arcs cannot add a
thread after zombie/reap, and an initial-thread token cannot escape a rolled
back process admission.

Domain capacity now bounds total reserved/live thread memberships across all
processes, not merely each process in isolation. `kspin/smp` is mandatory even
for the unpacked standalone package, and concurrent admission, removal,
reparent, exit, and reap tests exercise the real inter-CPU locks.

Every process, group, session, and thread charge uses checked bounded
admission. Release uses non-wrapping compare/update or checked arithmetic; an
impossible duplicate internal release leaves a zero counter at zero instead
of manufacturing `usize::MAX` capacity. Public lifecycle calls return typed
outcomes for stale, duplicate, exhausted, or non-live state and do not depend
on `panic!`, `expect`, or wrapping arithmetic to enforce registry invariants.
Consuming thread and initial-process composite tokens also expose infallible
commit paths after all fallible admission has completed, so an embedding can
place irreversible runtime publication strictly after core lifecycle commit.

## Runtime lookup indexes

`RuntimeRegistry<W>` indexes weak task/runtime bindings; it does not own the
persistent process identity or the zombie payload. Each embedding supplies a
live/reserved ceiling and synchronization. Reserve lookup keys before
publishing the matching core identity, then commit without allocating, or
release the reservation on rollback. A second thread can match an already
published process runtime by owner identity, and exact-owner removal cannot
unpublish a replacement that reused the same key.

Lookups return an owned pin. Capacity checks and exact-owner comparisons do
not create such a pin, and `append_live_to` never upgrades a weak reference
when the output buffer is full. These operations let consumers keep strong
destructors and stale weak-entry retirement outside their publication locks.

## Namespace-local PID bindings

`PidBindings` owns a PID namespace's two-way numeric translation, exclusive
`pid_max`, cyclic allocation cursor and pending publication credits. A
reservation is finished by the embedding as a local PID, an ancestor
translation, or a rollback. Only the local publication acquires an active
namespace owner, which is reported again when the binding is released.
Closing a namespace prevents new preparations without invalidating the ones
already admitted. Numeric translation alone does not establish task
existence; callers still resolve that through the process domain.

The embedding owns namespace hierarchy, the child reaper, permission
preflight, serialization and the active-owner cascade. Lowering the ceiling
does not invalidate existing translations, and an exhausted first pass
wraps only across the post-reserved range before returning an error.

## Exact task-parent topology

`TaskParentDomain` owns Linux's task-level `real_parent` relations, separately
from the process parent and subreaper selection in `ProcessDomain`. The
embedding supplies one exclusive publication lock, a retained-identity
ceiling, and opaque bindings such as weak runtime and credential references.
Each `TaskParentNode` is an exact allocation identity; a recycled TID cannot
substitute for a retained dead parent. Nodes are charged until their last
strong reference is released, and attached nodes must be kept alive through
their explicit retirement.

A publication guard links a private child, revalidates parent snapshots, or
rebinds children during exit. For process exit, the adapter supplies the
process core's authoritative reaper and selects children in successive
batches. For ordinary task exit, the graph follows retained primary/fallback
identities and adopts every attached child. A dead task retains its live
reaper hop so wait and ptrace readers can resolve old identities without a
PID lookup. The graph samples each child's parent-death signal at the link
change; runtime filtering, credential checks and signal delivery stay with
the embedding and run outside the topology spinlock. Callers release the
outer publication guard before taking it again.
