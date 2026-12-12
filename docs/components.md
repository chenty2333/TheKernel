# Components and ownership

TheKernel links one kernel. A crate boundary tells you what can be built
independently; it does not tell you who can change an object. To find the
owner, follow **creation, publication, failure and final release**.

## Read a request

[Boot](../kernel/src/main.rs) selects the initial command. [Kernel entry](../kernel/src/entry.rs)
assembles the runtime, root mount, credentials, namespaces and first user
task. Once in userspace, the [syscall entry](../kernel/src/syscall/mod.rs)
coordinates filtering, dispatch, restart and return. It should not be
necessary to invoke a syscall to test a component's state transitions.

For a file descriptor, start with [the kernel adapter](../kernel/src/file/fd_table.rs).
`FdTable` is a specialization of `tk_linux_fd::ManagedFdTable`. The adapter
supplies `KernelFdResources`, including the actual file objects. The
[FD component](../crates/linux/fd/src/lib.rs) owns table synchronization,
reservations, publication and rollback. Reserving a number does not make it
visible to another lookup. Closing it removes that binding; it does not
necessarily destroy the open file description. A duplicate or an in-flight
rights transfer can retain the description.

This distinction determines where a fix belongs. A reservation leaked
after failed publication is a table problem. A file provider released
under the wrong credentials is an integration problem. Both can look
like an unexpected result from `openat`.

## Other boundaries worth tracing

| State | Component | What still needs the kernel |
| --- | --- | --- |
| Address space | [MM](../crates/linux/mm/src/lib.rs): VMA topology, lineage, transaction tokens | [Mappings](../kernel/src/mm/aspace/), faults, file backends and [TLB synchronization](../kernel/src/mm/tlb.rs) |
| Process | [Process domain](../crates/linux/process/src/lib.rs): PID bindings, parents, reaping and wait state | [Task integration](../kernel/src/task/): execution, scheduling, ptrace and exit ordering |
| Paths and pseudo-files | [VFS](../crates/linux/vfs/src/context.rs): operation inputs and resolution policy; [pseudo-files](../crates/linux/pseudofs/): nodes and caches | [Mounts](../kernel/src/mounts.rs), live data and permission checks |
| IPC | [IPC](../crates/linux/ipc/src/lib.rs): SysV registries, queue and semaphore transactions | Usercopy, blocking, attachments and POSIX queue integration |
| Async I/O | [io_uring](../crates/linux/io-uring/): ring and request semantics | [Execution](../kernel/src/file/io_uring/), provider callbacks and completion delivery |

Some boundaries still run backwards. [mqueuefs](../kernel/src/pseudofs/mqueue.rs)
calls the [syscall module](../kernel/src/syscall/ipc/mqueue.rs) for queue
operations. The latter owns `PosixMqueue`, the name registry, waiters and
notifications. Removing a name must leave open handles usable and must not
release the queue's resource charge prematurely. Moving just the name
lookup to a crate would not transfer ownership of that lifetime.

For a second example, follow `cleanup_touched_ipc_namespaces` before
`publish_final_process_exit` in [task exit](../kernel/src/task/ops.rs).
Once a parent can reap the child, it can inspect shared memory. Deferring
the child's detach until an unrelated final reference drops changes what
the parent can observe. Test the ordering, not the implementation's choice
of helper functions.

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
