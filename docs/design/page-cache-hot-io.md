# Positioned 4 KiB file I/O

The native filesystem workload uses a 64-page ext4 ring and ordinary open
flags, not `O_DIRECT`. File offsets and transfer lengths are page-aligned;
the two C struct buffers are not guaranteed to be page-aligned. The read
timing includes payload verification and the write timing includes mutation
of the payload ticket. A warmed ring does not by itself prove which cache
served the reads. See `tests/guest/tools/kernel-bench-native.h` for the workload.

## Work on the synchronous syscall path

- `sys_pread64` and `sys_pwrite64` validate the descriptor and capture file
  status and actor context. Read also checks fanotify permission before
  calling the I/O path. On ordinary blocking files a 4 KiB transfer is exactly
  large enough to try the resident contiguous user-memory pin and then the
  scatter/gather pin. For a genuinely noncontiguous range, the first attempt
  can walk pages, reserve the virtual range, pin lower owners, and revalidate
  before rejecting its segment count. The second call repeats the preparation.
  If both pins fail, the 4 KiB fallback is below the separate prefault cutoff.
- A pinned operation still copies through kernel-owned bounce storage; it
  does not DMA directly into an ordinary caller buffer. With a cached page,
  the pinned read copies page → bounce under the cache access domain, then
  bounce → user, without making Rust references to shared user memory.
  An aligned range bypass instead calls the provider into a bounce buffer
  without publishing a resident AX page. A provider may satisfy that request
  from lower caches, or reach its block device; a provider request is not a
  count of physical storage commands.
- The positioned pinned write repeats Linux inode-flag admission in the
  fast-path adapter and the pinned write helper, in addition to native
  provider admission. A contiguous-pin miss also repeats the fast-path
  admission prefix before the scatter/gather attempt. These checks straddle
  mutation, seal, and pin domains; eliminating one needs ownership and error
  ordering analysis, not just a common expression.
- An aligned bulk buffered write can still enter the pinned bypass rather
  than update the AX cache. That path serializes against writeback and
  append, invalidates the range before the provider write and again after it,
  and may discard a clean page or write back an older dirty page first. The
  native ext4 provider's aligned overwrite checks inode flags and resolves
  mapped runs. These software paths do not prove that a transfer reached
  physical storage.
- The product enables file times. A nonempty write attempts an `mtime`/`ctime`
  update through `File::flush_times`; an ordinary read only attempts `atime`
  when the mount and timestamp policy require it. That is a metadata update,
  not a per-operation `fsync` or proof of an immediate metadata disk write.
  The data cache hit does not bypass the inode length query or the mount's
  atime policy; the provider counts below are data reads and writes only.

The code paths are in `kernel/src/syscall/fs/io.rs`, `kernel/src/mm/access.rs`,
and `crates/ax/tk-axfs-ng/src/highlevel/file/{backend,cached_file_io,cached_file_fill,pinned,handle_positioned,handle_setup}.rs`.

## One-page demand caching

The aligned bulk bypass is used only for multi-page ranges. A single-page
buffered miss uses the existing page fill, and a single-page buffered
overwrite updates the cached page instead of writing out and discarding an
older copy. This rule is shared by pinned, generic, slice and vectored I/O.
Explicit direct I/O keeps its cache synchronization/invalidation path;
`O_SYNC`, `O_DSYNC` and explicit sync still force ordinary writeback through
their existing completion paths.

The hosted counting-provider regression reproduced two backing read calls
for two consecutive aligned reads of one idle page before this change. It
also reproduced two backing writes *before sync* for one aligned overwrite
of a dirty page: one writeback of the superseded bytes, then the replacement
write. The regression checks bytes and residency as well as provider calls;
the bulk and explicit-direct tests exercise the unchanged exclusion paths.
This is an operation-count diagnosis, not an end-to-end timing result.
