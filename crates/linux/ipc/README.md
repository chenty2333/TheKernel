# Linux IPC ownership

`mqueue::Names` owns POSIX queue publication, unlink and identity-checked
rollback after failed descriptor installation. A retained `mqueue::Queue`
owns its charge, ordered messages and one-shot registration. It decides when
to serve a waiting receiver directly or refill a freed slot from a blocked
sender. The kernel supplies waiter slots under the queue lock and delivers
wakeups and notifications after unlocking.

`sysv_msg::MessageQueue` owns one SysV message queue's payloads, selection,
capacity, ownership metadata, send/receive metadata and removed state.
A successful destructive receive transfers the payload before usercopy;
`MSG_COPY` returns a snapshot without consuming the message or changing its
receive metadata. Removal makes both send and receive wait predicates ready,
so retained handles can report `EIDRM` instead of remaining blocked.

`sysv_msg::MessageQueues<T>` owns the namespace's key and sequence-checked ID
indexes, allocation cursor, one-shot requested ID, queue ceiling and INFO
aggregation. `T` is the runtime's retained queue handle, not a policy provider.
Publication installs a built object in both indexes together; a stale ID cannot
unpublish its replacement. Enumeration retains index order.

The kernel adapter supplies `Arc<Mutex<…>>`, scheduler wait queues, mapped
credentials, PID/time samples, ABI records, usercopy and syscall error order.
It does not own a second payload list, key/ID map, queue limit, removal flag or
message timestamp. Each namespace lock remains separate from each queue lock;
usercopy happens after the queue lock is dropped. Native ABI padding and PID
namespace rendering exist only at that boundary.

`sysv_sem::SemaphoreSet` owns the complete semaphore array: values, last PIDs,
undo-invalidating generations, operation/change timestamps, owner metadata,
removal and per-cell pending-wait counts. `try_ops()` stages ordered vectors and
commits values, PIDs, shared `SemUndo` adjustments and operation time together;
there is no adapter callback that publishes individual cells. SETVAL/SETALL
invalidate the applicable undo epochs atomically. Final-owner undo checks the
exact set instance as well as the epoch, so ID reuse cannot redirect an old
adjustment. A clamped live adjustment still updates the PID and operation time.

`PendingSemWait` binds one counted wait to the exact set instance and cell.
The runtime returns it under the set lock on success, signal, timeout or removal;
it owns only the scheduler wait queue, not a second counter. Readiness continues
to compare the original live value of the first blocked cell, preserving the
whole-vector retry behavior for repeated operations on one semaphore.
`sysv_sem::SemaphoreSets<T>` owns the key/index maps, sequence allocator and live
INFO statistics. Failed construction publishes neither an ID charge nor a key.
The adapter supplies its existing namespace limits and consumes the one-shot
requested-ID sysctl; these have not moved into the semaphore registry.

`accounting::UserLedger` tracks charged bytes by real UID. SHM_LOCK and
mqueues each use a separate ledger per IPC namespace; a live reservation
keeps only its ledger alive, avoiding a cycle back to the namespace.

`sysv_shm` retains its shared-memory registry-policy scope. No scheduler, task,
VFS or MM dependency is introduced into IPC.
