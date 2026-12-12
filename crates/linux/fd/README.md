# tk-linux-fd

`tk-linux-fd` is a `no_std` Linux-visible policy core for descriptor,
open-file-description, retained readiness, and epoll lifecycles. It deliberately
does not obtain a global current task or table, copy userspace memory, or expose
raw generic-driver event bits as Linux ABI values.

Version 0.1.0 provides:

- a synchronized `ManagedFdTable` owning the real files-table identity,
  reservations, publication rollback, fork reference accounting, replacement,
  close/exec cleanup ordering and final teardown; typed resource hooks supply
  file flush, dnotify and POSIX-lock primitives, not table policy;
- a per-OFD `DescriptorLifetime` that admits publications, accounts for
  visible descriptors and queued rights, and retires the publication authority
  once, even when the final release is a rollback. The adapter supplies the
  short lock, provider pre-close and notification source. Final object
  destruction remains separate from descriptor retirement;

- a caller-owned fixed-capacity `FdTable` with separate descriptor-local flags
  and shared OFD handles; alloc-enabled tables reserve their complete slot
  buffer fallibly on the heap, while no-alloc consumers deliberately retain
  inline fixed storage;
- generation-tagged reservation/publication and ABA-safe close operations;
- transactional close-range and close-on-exec batches whose storage is
  admitted before table mutation;
- explicit shared OFD identity/status/async-owner state, with either a
  crate-owned cursor or a zero-sized `ExternalOffset` migration marker for a
  VFS that already owns the single authoritative cursor;
- finite per-owner watch accounting and two-phase aggregate source arming;
- retained registration update/cancel ownership with partial-arm rollback;
- a fixed-capacity epoll interest/ready core with LT, ET, ONESHOT, coalescing,
  lock-external payload preparation, copyout-fault replay, post-copy recheck,
  and stale-generation rejection;
- finite epoll graph, reverse-parent, nesting, cycle, and walk-budget checks;
  and
- an explicit bounded-rescan seam for an unexpected ready-queue invariant
  failure, never periodic scanning or hidden busy polling.

## Layer boundary

Generic wake-source slot ownership belongs in `tk-axpoll`. This crate
owns Linux FD/OFD identity and readiness rules over those source registrations.
The kernel adapter supplies stable handles, external resource operations, source planning,
check-arm-check orchestration, userspace copyout, timeout/signal handling, and
typed error-to-errno mapping. Syscall entry code should only decode arguments,
freeze a context/table snapshot, invoke the adapter, and copy results.

Every epoll mutation is externally serialized. Removed/replaced interests and
subscriptions are returned to the adapter so cancellation, waker destruction,
and file destruction occur outside short IRQ-safe locks. `EpollGraph` and
`EpollCore` publication must be one adapter transaction; if the second
publication fails, the first is rolled back before releasing the graph lock.

Delivery is also an explicit prepare/commit transaction. The IRQ-safe core
selects only a generation-tagged `DeliveryPreparation`; the adapter releases
its core lock, prepares any owned or fallible event payload, and then commits.
Commit revalidates both the interest generation and queue position. A racing
`DEL`, `MOD`, or delivery returns the unpublished payload unchanged, while
serial exhaustion leaves the ready item queued. The convenience
`begin_delivery()` path is intentionally limited to `Copy` user data, so the
core never invokes an arbitrary clone, allocator, callback, or destructor.

`EPOLLEXCLUSIVE` is rejected in 0.1.0. A single-instance core cannot honestly
implement cross-epoll exclusive selection; it will only be admitted after the
source layer supplies that mechanism. io_uring is likewise not claimed, though
stable generations, aggregate subscriptions, cancellation, and MM-pin seams
are intentionally usable by a future implementation.

## Resource and failure contract

All descriptor, interest, ready-item, graph-node, graph-edge, reverse-parent,
source-registration, and graph-walk limits are finite. `usize::MAX` is rejected
where it could accidentally mean “unlimited.” No full registry silently
replaces an owner, no allocation failure mutates visible state, and delivery
serial exhaustion leaves the ready item queued.

Normal ready publication admits one queue item per interest at construction.
If that invariant is nevertheless violated, the event remains in entry state,
`needs_rescan()` becomes true, and the adapter obtains a generation-tagged
`RescanToken` before calling `rescan_ready()` with an explicit work budget.
Cursor and remaining-work state persist across calls; a full queue does not
consume the blocked slot, and a later overflow starts a new generation so old
recovery workers fail stale. The crate never falls back to an unbounded scan
or busy loop.

## Stability

The observable lifetime, rollback, cancellation, bit-filtering, and bounded
resource contracts are the 0.1 API. Internal maps, queue layout, locks,
reclamation strategy, RCU/epoch use, and per-CPU caching are deliberately not
fixed and may evolve during 0.x after profiling.

## SCM_RIGHTS custody

With `alloc`, `ScmRightsGraph` owns the messages, bounded in-flight
descriptor charge, endpoint registration and owner-to-target reachability.
The table issues a `DescriptorCustody` while a read lock proves a live fd.
The token owns one OFD reference and releases its charge on drop. MSG_PEEK
clones the token without looking up the original number or consuming the
message. The kernel binds endpoint keys to transports, handles usercopy
and socket byte limits, and maps admission errors to its ABI. Accept changes the endpoint's owner
without relocating its queued references.

The collector sees pending messages and external OFD references as roots.
One rooted outgoing target does not retain the other targets of a dead
receiver. Swept resources are detached under graph serialization but
destroyed only after the graph and message locks are released. Fallible
message/node allocation uses the workspace's pinned nightly
`allocator_api`; the no-alloc core does not use it.
