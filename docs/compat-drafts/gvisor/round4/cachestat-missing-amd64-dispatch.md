# gVisor release-20261116.0: no amd64 `cachestat` handler

Local functionality draft; not submitted. This is from the separate
**435-observation** Linux 7.2.3 / runsc comparison, not the frozen 423-case
run. The same native x86-64 fixture completed on both sides with all four
controls passing. All nine `cachestat` inputs returned `-1` /
ENOSYS (38) under runsc. Linux returned `-1` with the errors below. All
three added `getcwd` observations matched.

| `cachestat:` label suffixes | Linux errno |
| --- | ---: |
| `MISSING_FD`, `MISSING_FD_AND_UNREADABLE_CACHE_RANGE`, `MISSING_FD_AND_NONZERO_CACHE_FLAGS`, `MISSING_FD_AND_UNWRITABLE_CACHESTAT` | EBADF (9) |
| `UNREADABLE_CACHE_RANGE`, `UNWRITABLE_CACHESTAT`, `UNREADABLE_CACHE_RANGE_AND_NONZERO_CACHE_FLAGS` | EFAULT (14) |
| `NONZERO_CACHE_FLAGS`, `NONZERO_CACHE_FLAGS_AND_UNWRITABLE_CACHESTAT` | EINVAL (22) |

**Release source:** Linux assigns [amd64 number 451][linux-number] to
`cachestat`. The release's [gVisor AMD64 dispatch table][amd64] has no 451
entry. [Lookup][lookup] supplies no handler for that number,
[dispatch calls `Missing`][dispatch], and [the AMD64 fallback][missing]
returns ENOSYS. The release source establishes that this call is
unimplemented, rather than showing a different order of validation in a
`cachestat` handler.

**Ordinary consequence:** A Linux tool cannot obtain
[file-range page-cache statistics][stats] through this syscall in the tested
release. The fixture measured error paths, not a valid request or stock tool
behavior; no application fallback or failure was demonstrated. Raw results
are in the round-4 `calibration/extended-435-linux` and
`targets/extended-435-gvisor-file` directories.

[linux-number]: https://github.com/gregkh/linux/blob/v7.2.3/arch/x86/entry/syscalls/syscall_64.tbl#L378
[stats]: https://github.com/gregkh/linux/blob/v7.2.3/mm/filemap.c#L4719-L4737
[amd64]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L374-L392
[lookup]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/kernel/syscalls.go#L417-L435
[dispatch]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/kernel/task_syscall.go#L136-L146
[missing]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/linux64.go#L398-L401
