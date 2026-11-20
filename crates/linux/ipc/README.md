# Linux IPC ownership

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

The other modules retain their existing narrower scopes: `sysv_sem` owns
semaphore operation/undo state and `sysv_shm` owns shared-memory registry policy.
This extraction does not move scheduler, task, VFS or MM dependencies into IPC.
