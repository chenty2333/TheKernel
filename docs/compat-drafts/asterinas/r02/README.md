# Asterinas v0.19.0: r02 ordinary errno triage

Local draft from the **existing** native x86-64 capture. No new runs,
cross-release extrapolation, or external report. The [row index][rows] records
all 188 differences in frozen order: exact label, both 1-based raw
`stdout` line numbers, both `rc`/`errno` pairs, frozen setup and named controls,
and the adjudication (or pending group). This is a separate denominator from
[r01][r01] and the [435-case diagnostic][old]; it does not retroactively change
either result.

## What was observed

Linux 7.2.3 calibrated **1036/1036** both as root and as nobody, with 4/4
independent controls in each lane. The numeric comparison here is **root vs
root** (UID/GID and sole supplementary group all 0). The installed Asterinas
v0.19.0 lane completed all label records including the setup markers, with
`rt_sigtimedwait`, `pwrite64`, and `fchdir` controls passing and `fd_table`
failing. The strict all-controls policy therefore did **not** pass.

| Raw outcome | r02 rows |
|---|---:|
| Same errno, or success on both sides | 755 |
| Different errno, or success on only one side | 188 |
| No target call/result: descriptor-table construction | 55 |
| No target call/result: other construction | 38 |
| **Frozen total** | **1036** |

There are 943 numeric pairs. Successful return values are retained in the
index, but differences in successful returned resource numbers are not errno
mismatches. The 188 rows are not 188 distinct implementation defects.
Every recorded numeric pair passed any **named** control it depended on.
Among the differences, 84 named the two passing path controls
`pwrite64,fchdir`; 104 named no separate control. A value of `none` means
no independent control was declared for that input, not independent
validation of all of its implied resource properties. Where setup is named
separately, it is the fixture's own checked construction/cleanup.

## Graded source readout of the 188 differences

| Row classification | Rows | Meaning |
|---|---:|---|
| `tier1-prior` | 5 | Same single-condition row and errno outcome as in the earlier source review. |
| `tier1-r02` | 2 | Ordinary single-condition rejection differs; both release paths explain the outcome. |
| `tier2-prior` | 24 | Same reported-error order row and errno pair as in the earlier source review. |
| `tier2-r02` | 23 | Two separately agreeing rejections; matching frozen arguments and the return paths explain the changed reported error. |
| `tier3-profiled` | 19 | Exact previously profiled labels in the five known missing native entries. |
| `tier3-same-profiled-entry` | 2 | New r02 labels for a previously profiled native entry; not counted among the old 19 exact labels. |
| `tier3-prior-ipc` | 1 | Direct native creation call whose absence was independently checked in the LTP draft. |
| `tier3-new-dispatch-review` | 50 | Exact direct calls newly checked against the pinned native registration table. |
| `pending` | 62 | Only a numeric difference is established; no new release-cause claim. |

Thus the numeric subset is **755 same / 54 source-explained errno semantics
/ 72 exact native dispatch gaps / 62 pending**. The 93 unavailable rows stay
outside that subset. Tier 2 is about which error is **reported**; Linux can
have fetched the pathname and formed an error before returning a different
one. It is not a claim about the timing of each userspace access.

### Exact native dispatch gaps

**Raw observed `ENOSYS`: 72. Previously profiled coverage: 19 exact rows.**
The former is a measurement; the latter is a historical classification.
For this particular capture, all 72 also have separate dispatch proof. Each
affected fixture has one direct native `syscall` invocation; its
number (literal or `SYS_*` in the frozen C) was checked against the
[Linux 7.2.3 x86-64 table][linux-native]. The 16 distinct numbers were each
absent from the [full Asterinas v0.19.0 native x86 registration][ast-native];
the [unmatched branch][ast-fallback] returns `ENOSYS` without entering an
argument handler. This classification is not an inference from the errno
alone. It neither assesses adjacent calls nor implies anything about libc
fallbacks, vDSO paths, or other architectures.

| Exact missing entry | Native no. | r02 `ENOSYS` rows | Scope of proof |
|---|---:|---:|---|
| `times` | 100 | 1 | [Previously profiled][old-profile] |
| `sched_rr_get_interval` | 148 | 5 | [Previously profiled][old-profile] |
| `timer_getoverrun` | 225 | 1 | [Previously profiled][old-profile] |
| `clock_getres` | 229 | 5 | [Previously profiled][old-profile] 3; CPU-target and dynamic-descriptor labels add 2 in r02 |
| `cachestat` | 451 | 9 | [Previously profiled][old-profile] |
| `shmget` | 29 | 1 | [Prior IPC creation source review][ltp-ipc]; here an actual direct r02 call, not a setup error |
| `mincore` | 27 | 1 | [Newly checked native registration][ast-native] |
| `sysfs` | 139 | 3 | [Newly checked native registration][ast-native] |
| `readahead` | 187 | 5 | [Newly checked native registration][ast-native] |
| `get_mempolicy` | 239 | 4 | [Newly checked native registration][ast-native] |
| `get_robust_list` | 274 | 1 | [Newly checked native registration][ast-native] |
| `sync_file_range` | 277 | 8 | [Newly checked native registration][ast-native] |
| `recvmmsg` | 299 | 13 | [Newly checked native registration][ast-native] |
| `clock_adjtime` | 305 | 3 | [Newly checked native registration][ast-native] |
| `membarrier` | 324 | 2 | [Newly checked native registration][ast-native] |
| `file_getattr` | 468 | 10 | [Newly checked native registration][ast-native] |

For ordinary callers using these native entries directly, examples of the
coverage gap are inability to request a clock resolution, batch receive
messages with `recvmmsg`, or request range synchronization with
`sync_file_range`. This is inferred from dispatch, not from a valid-input
application run. The number of malformed-input observations on the same
entry does not measure the breadth or frequency of an application impact.

### Existing Tier 1 and Tier 2 groups

In the [earlier source review][old], Tier 1 explains the exact socket
flags/family and affinity-length rows by their call name. Its Tier 2 group
IDs are preserved here: [M: memfd_create][old-m], [S: stat/statx][old-s],
[P: socketpair][old-p], [G: signal calls][old-g], [O: open/openat][old-o],
[L: lseek][old-l], [T: timerfd_settime][old-t], and [N: clock_nanosleep][old-n].
The current index pairs each repeat with its own r02 raw source lines; the
earlier diagnosis is not a substitute for a current observation.

### New Tier 1 and Tier 2 groups

The `matched_single_labels` field identifies the two independently agreeing
constituents of each newly adjudicated order row. For pathname cases, the
recorded overlong string exceeds the pathname-copy limit (not a later leaf
lookup). The source evidence is limited to the frozen calls and inputs.

| Source group | Tier 1 | Tier 2 | Explanation |
|---|---:|---:|---|
| `statx-name` | 0 | 2 | [Linux `do_statx`][linux-statx] rejects the reserved mask or conflicting sync bits before returning the filename error; [Asterinas `sys_statx`][ast-statx] propagates that error first. The old sync-only counterpart uses a different legal request mask; neither legal mask changes the sync predicate. |
| `open-name` | 0 | 2 | The same `O_CREAT\|O_DIRECTORY` predicate as in [group O][old-o] wins before Linux's pathname stage. Asterinas reads the overlong name before checking the flags. The matching flag-only counterparts have a valid pathname. |
| `rename-name` | 0 | 4 | [Linux's common helper][linux-rename] rejects unknown flags first, otherwise propagates the source-name error before consulting the destination. [Asterinas][ast-rename] reads both names before checking flags or interpreting an empty source name. |
| `link-name` | 0 | 5 | [Linux][linux-link] reports invalid flags or the failed source lookup before the destination filename error; [Asterinas][ast-link] reads the destination before flag validation and before interpreting/looking up the source. |
| `link-fd` | 0 | 1 | In the frozen relative-name pair, [Linux][linux-link] looks up the source using its non-directory descriptor first; [Asterinas][ast-link] constructs both path descriptors before lookup. Converting the negative relative destination descriptor [returns `EBADF`][ast-link-fd] before the source can return `ENOTDIR`. |
| `symlink-name` | 0 | 2 | [Linux][linux-symlink] returns the empty target error from the first filename before the output name error. [Asterinas][ast-symlink] reads the output name before rejecting an empty target. |
| `flock` | 0 | 1 | [Linux][linux-flock] translates the command before looking up the descriptor; [Asterinas][ast-flock] obtains the file before translating the command. |
| `fallocate` | 0 | 1 | [Linux][linux-fallocate] resolves the descriptor before the VFS range check; [Asterinas][ast-fallocate] checks the frozen negative offset before looking up the file. |
| `fadvise` | 2 | 1 | [Linux generic advice][linux-fadvise] rejects the pipe or negative range; the [Asterinas handler][ast-fadvise] checks the advice number and descriptor but applies no corresponding type/range check for the frozen valid advice. The separate invalid-advice plus missing-FD case has matching singles: [Linux resolves the descriptor first][linux-fadvise-fd], and Asterinas checks the advice first. |
| `epoll-wait` | 0 | 3 | [Linux's shared wait path][linux-epoll-wait] resolves the descriptor before `maxevents`; [Asterinas][ast-epoll-wait] does the reverse in its shared helper. Time and signal-mask arguments in these three pairs are valid where supplied. |
| `epoll-ctl` | 0 | 1 | [Linux][linux-epoll-ctl] resolves the epoll descriptor and reports `EBADF` before its operation handling; [Asterinas][ast-epoll-ctl] rejects the frozen unknown operation before resolving that descriptor. This does not cover different poll providers or exclusive registration. |
| **Total** | **2** | **23** | |

### Pending groups

The groups are retrieval aids, not suggested root causes. Different
single-condition results cannot be counted as pure order; an unchanged
return alone does not establish the state of the underlying provider.

| Index group | Rows | What is not established |
|---|---:|---|
| `different-single-counterpart` | 6 | A constituent already differs, as in the [prior pending rows][old-pending]. |
| `getdents-provider` | 6 | Returning zero does not distinguish an empty delivery from how the directory visitor/underlying provider handled an error. No matched successful read on the same directory/provider is recorded. |
| `stat-exact-flag-single-unavailable` | 2 | Related to [group S][old-s], but the r02 long-name pairs use an unknown bit different from the older standalone flag. An isolated same-bit, valid-name counterpart is not in this ledger. |
| `vector-io` | 16 | No adjudication of the vector/range/descriptor/provider paths. |
| `socket-operation` | 19 | Socket conversion, buffer handling, and protocol/provider conditions have not been disentangled. |
| `fadvise64-combined-or-provider` | 2 | At least one standalone result already differs; no additional independent order finding. |
| `sendfile-combined-or-provider` | 3 | The positioned-input difference and combined descriptor/range rows are not adjudicated here. |
| `epoll_ctl-combined-or-provider` | 5 | The poll-provider/flag differences and paired outcomes are not adjudicated here. |
| `other-unadjudicated` | 3 | Affinity capacity is not the earlier alignment test; the `mmap` and `timer_create` differences have no cause assigned here. |
| **Total** | **62** | |

## Failed construction is not a target errno

The descriptor-table control's captured stderr says it could not reach a
verified full descriptor table. The 55 dependent rows each show
`fd limit not enforced` and an explicit setup marker, not a target syscall
result. See the [existing descriptor-limit source draft][nofile]. This does
not generalize to FD-independent calls or establish that specific target
syscalls would return a different errno on a verified full table.

Another **38** setup markers carry `prepare v2: Function not implemented`.
The frozen setup paths first need a POSIX queue (29 rows, `mq_open` #240),
a SysV message queue (7, `msgget` #68), or a SysV shared-memory segment
(2, `shmget` #29). All three creation calls are absent in this native
release [as previously reviewed][ltp-ipc]. That explains the setup barrier,
including on seed-dependent rows before any seed operation. The 38 labels
never reached their named target calls: they add **zero** target `ENOSYS`
observations and establish nothing about the later operations.

Originals are under
`/home/ava/Documents/TheKernel/abi-results/extended-v2/r02/`:
`{linux-root,linux-nobody,asterinas-v0.19.0-root}/` contains raw streams,
standalone controls, identities and exits; `freeze/` contains the registry,
predeclared prerequisites and frozen C. The adjacent
`asterinas-v0.19.0-r02-ordinary-differences.tsv` is the same readout as
[the checked-in index][rows], not a substitute for the captures.

[rows]: ordinary-differences.tsv
[r01]: ../errno-triage-extended-r01.md
[old]: ../errno-triage-435-v0.19.0.md
[old-m]: ../errno-triage-435-v0.19.0.md#m-memfd_create
[old-s]: ../errno-triage-435-v0.19.0.md#s-newfstatat-and-statx
[old-p]: ../errno-triage-435-v0.19.0.md#p-socketpair
[old-g]: ../errno-triage-435-v0.19.0.md#g-signals
[old-o]: ../errno-triage-435-v0.19.0.md#o-open-and-openat
[old-l]: ../errno-triage-435-v0.19.0.md#l-lseek
[old-t]: ../errno-triage-435-v0.19.0.md#t-timerfd_settime
[old-n]: ../errno-triage-435-v0.19.0.md#n-clock_nanosleep
[old-pending]: ../errno-triage-435-v0.19.0.md#pending--existing-differences-no-further-attribution
[old-profile]: ../continuation-fixed-435-v0.19.0.md#release-source-confirmed-missing-native-dispatch
[ltp-ipc]: ../ltp-ipc-creation-v0.19.0.md
[nofile]: ../rlimit-nofile-dup-v0.19.0.md
[linux-native]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/arch/x86/entry/syscalls/syscall_64.tbl?h=v7.2.3
[linux-statx]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/stat.c?h=v7.2.3#n744
[linux-rename]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/namei.c?h=v7.2.3#n6125
[linux-link]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/namei.c?h=v7.2.3#n5825
[linux-symlink]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/namei.c?h=v7.2.3#n5675
[linux-flock]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/locks.c?h=v7.2.3#n2298
[linux-fallocate]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n355
[linux-fadvise]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/fadvise.c?h=v7.2.3#n31
[linux-fadvise-fd]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/fadvise.c?h=v7.2.3#n190
[linux-epoll-wait]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/eventpoll.c?h=v7.2.3#n2805
[linux-epoll-ctl]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/eventpoll.c?h=v7.2.3#n2724
[ast-native]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs#L186-L432
[ast-fallback]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/mod.rs#L317-L337
[ast-statx]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/statx.rs#L26-L46
[ast-rename]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/rename.rs#L22-L57
[ast-link]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/link.rs#L20-L52
[ast-link-fd]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/vfs/path/resolver.rs#L891-L922
[ast-symlink]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/symlink.rs#L18-L31
[ast-flock]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/flock.rs#L11-L16
[ast-fallocate]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/fallocate.rs#L24-L47
[ast-fadvise]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/fadvise64.rs#L18-L54
[ast-epoll-wait]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/epoll.rs#L93-L121
[ast-epoll-ctl]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/epoll.rs#L61-L89
