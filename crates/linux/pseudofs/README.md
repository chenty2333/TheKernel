# tk-linux-pseudofs

`tk-linux-pseudofs` implements selected Linux procfs and sysfs text formats
for TheKernel's x86_64 profile. It is `no_std`, uses `alloc` for output
buffers, and has no dependency on kernel crates or on a mounted VFS.

| Component | Interface | TheKernel adapter |
| --- | --- | --- |
| `memory` | `meminfo` and `vmstat` snapshots and renderers, including hugetlb pool rows | `kernel/src/pseudofs/{proc_memory,hugetlb}.rs` |
| `task_memory` | `statm`, task status memory block, `smaps` fields and rollup, and VMA flags | `kernel/src/pseudofs/proc_task_memory.rs` |
| `inventory` | `filesystems`, `swaps`, `diskstats` and the sysfs block `stat` rows | `kernel/src/pseudofs/{proc_inventory,proc_swap,block_statistics}.rs` |
| `sysfs` | Exact scalar and choice text codecs used by the MM attributes | `kernel/src/pseudofs/mm_sysfs.rs` |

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

These are the deployed row sets and approximations, not a promise to implement
every Linux build configuration. The calling kernel owns task visibility, file
permissions, path resolution, page-table walks, counter collection, VFS file
operations, and the actual effects of sysfs writes. Parsers return
`Option`; the kernel maps failures to its own VFS errors. Tests pin down
column widths, units, row ordering, raw path escaping, and write boundaries.
