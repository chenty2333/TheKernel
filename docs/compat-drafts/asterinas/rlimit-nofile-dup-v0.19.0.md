# Asterinas v0.19.0: `dup()` ignores the soft descriptor limit

**Captured.** In the installed x86-64 v0.19.0 guest, the fixed `fd_table`
control successfully requested a soft `RLIMIT_NOFILE` of at most 32, leaving
the hard limit unchanged. It reported `fd limit not enforced`, a diagnostic
reached only after 33 consecutive successful `dup(STDOUT_FILENO)` calls
without closing those duplicates. The capture did not record the returned
descriptor numbers or read back the lowered limit. The separate fixture
stopped at `ERRNO_SETUP_ERROR eventfd:FULL_TABLE`; it did not observe an
`eventfd()` result. The capture is excluded from the errno comparison.

The separately repeated [fixed-435 diagnostic](continuation-fixed-435-v0.19.0.md)
again passed the Linux control and failed the Asterinas control with the
same diagnostic. All 55 fixtures that require the same full-table setup
stopped before the tested syscall. The [triage lists all 55 labels
individually](errno-triage-435-v0.19.0.md#descriptor-table-control--55-not-executed).
That prerequisite is specific to the soft-limit fill. The other three
controls passed in this capture; ordinary FD operations that did not need a
full table were not blocked by this failure in the separate prerequisite
readout. No target syscall errno was observed for any of the 55 rows, and
there is no basis to infer the behavior of their tested syscalls at a full
table.

**Release source.** [The rlimit setter][set] updates [the stored limit][store].
But [`sys_dup()`][dup] calls [`FileTable::dup_ceil()`][ceil], which selects
and installs the lowest available descriptor without checking that limit.
The underlying [slot insertion][put] grows the table when needed. Linux 7.2.3
instead has [`dup()`][linux-dup] reserve a descriptor using the
[soft limit][linux-limit] and return [`EMFILE`][linux-full] when the
first free number reaches it.

**Ordinary consequence.** The fixed descriptor-exhaustion control could not
establish a full table. A program using a soft limit to bound ordinary
descriptor duplication can miss its expected `EMFILE` handling path;
no separate application consequence was demonstrated.

[set]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/prlimit64.rs#L79-L90
[store]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/process/rlimit.rs#L141-L172
[dup]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/dup.rs#L10-L19
[ceil]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/fs/file/file_table.rs#L127-L154
[put]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/libs/aster-util/src/slot_vec.rs#L79-L92
[linux-dup]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/file.c?h=v7.2.3#n1481
[linux-limit]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/file.c?h=v7.2.3#n614
[linux-full]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/file.c?h=v7.2.3#n590
