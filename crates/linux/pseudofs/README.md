# tk-linux-pseudofs

`tk-linux-pseudofs` provides the live VFS nodes and selected Linux procfs and
sysfs contracts used by TheKernel's x86_64 profile. It is `no_std` with
`alloc`; it depends on the axfs VFS and neutral readiness mechanisms, not
the product kernel, scheduler, HAL or syscall layer.

| Component | Interface | TheKernel adapter |
| --- | --- | --- |
| `vfs` | Simple filesystem, inode state, directory entry lookup and iteration, bounded generated value files | `kernel/src/pseudofs/mod.rs` and live directory/file providers |
| `memory` | `meminfo` and `vmstat` snapshots and renderers, including hugetlb pool rows | `kernel/src/pseudofs/{proc_memory,hugetlb}.rs` |
| `task_memory` | `statm`, task status memory block, `smaps` fields and rollup, and VMA flags | `kernel/src/pseudofs/proc_task_memory.rs` |
| `inventory` | `filesystems`, `swaps`, `diskstats` and the sysfs block `stat` rows | `kernel/src/pseudofs/{proc_inventory,proc_swap,block_statistics}.rs` |
| `mm_sysfs` | Complete MM attribute catalog, directory lookup/iteration, modes, formatting and write admission over `MmProvider` | `kernel/src/pseudofs/mm_sysfs.rs` |
| `sysfs` | Scalar and choice codecs used by the attribute component | No direct kernel binding |

Callers collect observations and pass typed values in the units documented on
each snapshot. For example, `MeminfoSnapshot` and `TaskMemSnapshot` use kB,
`Statm` uses base pages, and `MemSizeStats` uses bytes until rendered.
`SwapEntry` takes raw path bytes and preserves non-UTF-8 names.

```rust
use tk_linux_pseudofs::task_memory::{Statm, render_statm};

assert_eq!(
    render_statm(&Statm { size: 7, resident: 2, ..Statm::default() }),
    "7 2 0 0 0 0 0\n",
);
```

## Live VFS nodes

`vfs::SimpleFs` creates an axfs VFS filesystem. `DirMapping` and
`SimpleDirOps` supply the names and live children; the same `SimpleDir`
implementation handles lookup, directory iteration, dentry cache policy and
retained inode identity for procfs and sysfs. It is also reused by devfs,
tracefs and other pseudo-filesystems. Named create and unlink are disabled
unless the directory provider implements them.

`SimpleFile` takes `SimpleFileOps` for live contents and effects. Lookup and
stat do not render contents; read observes the provider and copies only the
requested window. Positioned write and append each submit one whole value,
limited to 4095 bytes, while truncate never synthesizes a value. Custom
providers can use `SimpleFsNode` for inode state instead when their VFS
semantics require another node implementation.

`vfs::Runtime` supplies the low-level mutex and wall clock for inode state.
TheKernel uses its existing sleeping mutex and wall clock; tests use a spin
mutex and deterministic time and exercise the actual VFS nodes without a
running kernel. The embedding kernel still owns filesystem registration,
mounts, task and namespace visibility, access checks, and live providers.
There is no global provider registration or callback into syscall dispatch.

## Provider-backed MM attribute tree

`mm_sysfs::MmSysfs<P>` owns `/sys/kernel/mm` discovery: the transparent-hugepage
attributes, khugepaged controls, and the hugetlb pool directories supplied by
`P: MmProvider`. `entries` and single-component `lookup` share the same catalog;
`Node::mode` supplies directory/RO/RW permissions. Lookup does not interpret
slashes, `.` or `..`. There is no global registry or VFS dependency.

The provider has three operations: enumerate stable pool names, read a typed
`Attribute`, and apply an admitted write. It owns synchronization and live
state. The component does **not** retain a copy of any knob value: each read
observes the provider again. Choices are numeric indices in the documented
Linux ordering, flags are 0/1, timers are milliseconds, and pool counters are
pages. The caller supplies the architecture's maximum khugepaged PTE count
(511 for x86_64's 2 MiB PMD pages).

Writes reject absent pools and read-only attributes before parsing. Syntax,
choice membership, numeric overflow, PTE bounds, and nonzero `pages_to_scan`
are checked before any provider effect. `WriteError` distinguishes these
admission failures from a provider failure. Accepted pool-resize requests do
not imply that allocation succeeded: subsequent reads report actual provider
state. TheKernel preserves its empty-pool behavior rather than synthesizing
successful allocations.

The kernel adapter constructs `vfs` nodes by iterating this catalog and binds
keys to the existing THP and hugetlb atomics. It alone handles VFS ownership,
actor permission checks, file-operation limits and actual allocator/worker
effects. No scheduler, address space, credential, or VFS types cross into the
MM attribute catalog. Hosted tests navigate the real catalog, perform writes against a
stateful provider, and check readback, rejected writes, read-only admission,
provider errors, and absent pools.

These are the deployed row sets and approximations, not a promise to implement
every Linux configuration. The calling kernel still owns task visibility,
path traversal policy, page-table walks, and counter collection.
The scalar codecs return `Option`; the tree provides structured errors which
the kernel maps to its VFS errors. The remaining tests cover column widths,
units, row ordering, raw path escaping, and write boundaries.
