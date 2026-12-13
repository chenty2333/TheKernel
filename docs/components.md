# Components and ownership

A crate boundary tells you what can be built independently, not who can
change an object. To find the owner, follow **creation, publication,
failure and final release**.

## From boot to the first syscall

[Boot](../kernel/src/main.rs) selects the initial command. [Kernel entry](../kernel/src/entry.rs)
assembles the runtime, root mount, credentials, namespaces and first user
task. When that task makes a system call, the [syscall entry](../kernel/src/syscall/mod.rs)
coordinates filtering, dispatch, restart and return.

## When does a file descriptor become visible?

1. [Dispatch](../kernel/src/syscall/dispatch.rs) routes both `pipe` and
   `pipe2` to [`sys_pipe2`](../kernel/src/syscall/fs/pipe.rs). It reserves
   a descriptor number for each end. Other threads sharing the table can
   neither allocate those numbers nor look up the pipe through them.
2. The [kernel adapter](../kernel/src/file/fd_table.rs) specializes
   [`ManagedFdTable`](../crates/linux/fd/src/managed.rs) with
   `KernelFdResources`. The adapter supplies the file objects; the table
   owns synchronization, reservations and rollback.
3. `copy_then_install` copies both numbers to userspace before committing
   either descriptor. If the copy fails, dropping the two pending
   publications returns the slots. After a successful install, closing
   a descriptor removes the binding. A duplicate or an in-flight rights
   transfer can still keep the open file description alive.

A leaked slot after a failed copy points to the table. A descriptor visible
before the copy finishes points to the order of operations in the handler.

The [table tests](../crates/linux/fd/src/managed/tests.rs) check that a
dropped reservation frees the exact slot. The test beside `copy_then_install`
checks visibility **during** the copy and after a fault. The
[guest test](../tests/guest/portable/errno-priority-differential.c) checks
a different question: does an unwritable output buffer produce `EFAULT`,
and does `EMFILE` take precedence when the table is also full?
See [testing](testing.md) for the host and paired guest commands.

## Other boundaries worth tracing

| State | Component | What still needs the kernel |
| --- | --- | --- |
| Address space | [MM](../crates/linux/mm/src/lib.rs): VMA topology, lineage, transaction tokens | [Mappings](../kernel/src/mm/aspace/), faults, file backends and [TLB synchronization](../kernel/src/mm/tlb.rs) |
| Process | [Process domain](../crates/linux/process/src/lib.rs): PID bindings, parents, reaping and wait state | [Task integration](../kernel/src/task/): execution, scheduling, ptrace and exit ordering |
| Paths and pseudo-files | [VFS](../crates/linux/vfs/src/context.rs): operation inputs and resolution policy; [pseudo-files](../crates/linux/pseudofs/): nodes and caches | [Mounts](../kernel/src/mounts.rs), live data and permission checks |
| IPC | [IPC](../crates/linux/ipc/src/lib.rs): SysV registries, queue transitions, real-user accounting and semaphore transactions | Usercopy, blocking, attachments and POSIX queue integration |
| Async I/O | [AIO](../crates/linux/aio/src/context.rs): request and completion credits; [io_uring](../crates/linux/io-uring/): task bindings, pin charges and submissions | [Execution](../kernel/src/file/io_uring/), provider callbacks, actual page pins and usercopy |
| Waiting and delivery | [Futex](../crates/linux/futex/src/waiter.rs): waiter ownership and wake arbitration; [signals](../crates/linux/signal/src/api/thread.rs): exact pending record and handler delivery | Queue locks, scheduler actions, FP state and user return |
| Netlink | [Port table](../crates/linux/net/src/ports.rs): namespace-scoped reservation and release | [Socket](../kernel/src/file/netlink/mod.rs) lifetime, permissions and transport |

## Cross-component lifetimes

The [IPC adapter](../kernel/src/ipc/mod.rs) connects the syscall dispatcher,
[mqueuefs](../kernel/src/pseudofs/mqueue.rs) and task teardown to the same
namespace. [POSIX queue state](../crates/linux/ipc/src/mqueue.rs) retains
its charge across unlink. A charge pins only its resource ledger: pinning
the namespace would create a cycle through the name table. A new queue
with the old name must survive rollback of an older open.

[ProcessIpc](../kernel/src/ipc/process.rs) tracks the namespaces where a
process attached shared memory or installed a notification, independently
of later namespace switches. Fork rebinds live SHM leases in the private
child image before publishing them. CLONE_VM shares leases instead.
On [final exit](../kernel/src/task/ops.rs), `ProcessIpc::retire` runs before
`publish_final_process_exit`: once wait returns, the parent can inspect
attachment counts. Page reclamation still waits for mapping retirement.

[MountTree](../crates/linux/mount/src/tree.rs) pairs a namespace's retained
root and records in one generation. The [mount adapter](../kernel/src/mounts.rs)
captures a revision before releasing the lock to validate a replacement.
A successful commit swaps both together. A stale commit returns the
unpublished tree; either outcome releases VFS owners outside the lock.

A registered ring index is not an FD number. [The thread](../kernel/src/task/thread.rs)
retains the exact file handle, so closing and reusing the original FD cannot
retarget an index. A failed registration copyout withdraws only that index,
not a prefix already returned to userspace. Exec and exit detach the table;
they do not wait for the scheduler to drop its last reference to the task.

## Dependencies and tests

The [Cargo layer policy](../tools/ci/check_cargo_dependency_layers.py)
allows mechanism crates to use mechanisms. Platform and Linux ABI crates
can each use their own layer and mechanisms, **not each other**. Integration
can combine them. Inside the kernel, [module checks](../tools/ci/check_kernel_module_edges.py)
track imports and inline paths separately. The [baseline](../config/kernel-module-edges.toml)
records existing edges, not a guarantee of acyclicity or lock safety.

For a change, identify which operation makes the state visible and which
failure can still undo it. Exercise that transition in the owner with
`make test PACKAGE=…`. Use [guest tests](testing.md) for the point at
which another task can observe it. A host-only test cannot establish an
SMP ordering guarantee.
