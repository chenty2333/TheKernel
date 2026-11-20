# tk-linux-vfs

`tk-linux-vfs` is the Linux-visible policy layer between a generic VFS
walker and thin syscall entry code. It provides:

- an immutable, explicit `PathContext` with credential, namespace, root, cwd,
  security-hook, resolve-policy, and resource-limit snapshots;
- strict `openat2()` resolve-flag validation and typed topology decisions;
- bounded component, symlink, restart, mount-crossing, and retry accounting;
- Linux `generic_permission()`-style DAC and capability fallback;
- protected-hardlink source safety with explicit own-user-namespace mapping
  and capability facts;
- sticky-directory and SGID/umask create policy;
- move-only, exact-snapshot `chmod`/`chown` plans that preserve UID/GID
  omission across the inode-hook boundary and produce backend-ready committed
  facts;
- native FIEMAP request preparation, bounded extent streaming, count-only
  queries, and successful-copy prefix accounting;
- atomic quota admission across user, group, and project owners, with checked
  byte/inode counters, explicit grace time, rollback, and settlement against
  actual allocation; and
- an RAII mutation transaction that revalidates, runs final policy admission,
  publishes at most once, and rolls every prepared failure back.

The crate is `no_std` and owns no filesystem
tree. It does not call `current()`, read a global cwd/root, translate errno, or
perform a second textual-prefix permission walk. A consumer connects the
types to the topology events and stable handles produced by its generic VFS.

## Boundary

The generic VFS remains responsible for actual component lookup, symlink and
mount traversal, cache revalidation, object lifetime, filesystem I/O, and
atomic publication primitives. This crate decides Linux-visible admission and
scoping over those mechanisms. Syscalls should only decode user ABI values,
resolve `dirfd` to a retained start handle, construct one context, invoke the
adapter, and map typed errors to errno.

POSIX ACL evaluation, idmapped-mount translation, LSM hook implementations,
and read-only/noexec mount state remain explicit adjacent stages. Version
0.1.0 exposes the seams needed to add them without making a hidden global or a
particular RCU/cache algorithm part of the contract.

The setattr plans do not dispatch hooks or remove privilege xattrs. A kernel
adapter derives its typed hook proposal from the plan, runs the hook, consumes
the same plan for owner/capability/SGID authorization, and performs killpriv
and publication through filesystem-specific mechanisms.

Quota accounting operates on caller-supplied records and time. The kernel
selects enabled owners, holds the quota-provider lock while reading and
publishing records, and owns mount and quota-file discovery, persistence,
administrative commands, and the decision to commit or roll back after a VFS
mutation.

FIEMAP takes owned extent batches from an unlocked filesystem provider. The
Linux layer owns the continuation cursor, retained extent limit, one-shot
`SYNC` request, and `LAST` projection. Capacity zero requests one provider
count-only query without an extent array. The kernel still owns capability
lookup, native usercopy, and final header copyback (including fault precedence).
After a later extent copy faults, the header retains the number of earlier
successful copies, as in Linux v7.2.3 `fs/ioctl.c:111–152,199–229`.

## Error mapping

The kernel adapter normally maps:

- `WalkError::CrossDevice` to `EXDEV`;
- `WalkError::SymbolicLinkLoop` to `ELOOP`;
- `WalkError::RetryWithoutCached` to `EAGAIN`;
- path byte/component limits to the corresponding pathname error;
- `DacError::AccessDenied` to `EACCES`;
- `DacError::StickyDenied` and every `SetattrError` variant to `EPERM`;
- `QuotaAccountingError::LimitExceeded` to `EDQUOT`; and
- `QuotaAccountingError::Overflow` to `ENOSPC`.

Unknown or incompatible `openat2()` resolve flags are rejected during context
construction; they are never accepted and ignored.

## Toolchain

The crate uses the root-pinned `nightly-2026-08-23` toolchain
(`rustc 1.100.0-nightly`, commit `c54751567`, dated 2026-08-22).
`rust-version` inherits the workspace's `1.100`; this is not a stable-Rust
compatibility guarantee.
