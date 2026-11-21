# Native Linux x86-64 entry-body errno sites

Run against an unmodified Linux v7.2.3 source tree with Python 3.11+:

```sh
python3 abi/linux-x86_64/entry_sites.py --linux /path/to/linux-7.2.3
python3 abi/linux-x86_64/entry_sites.py --linux /path/to/linux-7.2.3 --summary
```

`--spec` selects a standalone errno specification (default `errno.toml`).
The report checks the tree's release fields, then independently joins the
`common` and `64` rows in the real `syscall_64.tbl` to contract IDs. There are
385 table numbers and 369 contract IDs, not 369 numbers: 17 table rows without
a native implementation share `linux-explicit-enosys`, and number 471 has a
separate `linux-rseq-slice-disabled` contract. The table name and symbol stay
separate: for example `stat` selects `sys_newstat`, not `sys_stat`. The 17 NI
rows either lack an entrypoint or explicitly name `sys_ni_syscall`; the x64
dispatcher (`arch/x86/entry/syscall_64.c:34-39`) calls `__x64_sys_ni_syscall`,
from `SYSCALL_DEFINE0(ni_syscall)` in `arch/x86/kernel/process.c:1085-1088`.
Number 471 takes a different route only with `CONFIG_RSEQ_SLICE_EXTENSION`
disabled: its weak stub (`kernel/sys_ni.c:393` and
`arch/x86/include/asm/syscall_wrapper.h:99-103`) calls the plain C
`sys_ni_syscall` in `kernel/sys_ni.c:20-23`. The scan keeps those two
`return -ENOSYS` sites separate; it does not detect a running or compiled
configuration.

Search is bounded to `.c` files cited by any contract or check and the NI files;
these citations guide lookup, not which statements are counted. The scanner
selects the exact native `SYSCALL_DEFINE0`–`SYSCALL_DEFINE6` symbol (or bounded
handwritten `long sys_*` / `long __x64_sys_*` definition). It ignores compat
macros, prototypes, comments, string/character literals, and neighboring
functions. A unique body without unresolved guards provides an `entry_literal_sites`
count of direct `return -E…;` statements only. `unresolved` (with null count)
means no usable body, more than one discovered body, or preprocessor/lexical
ambiguity. Only exact `#if 0`/`#if 1` or single-symbol guards on the native
architecture (`CONFIG_X86_64` set, `CONFIG_X86_32` unset), without `#elif`, can
exclude an inactive branch. No other compiler macros, Kconfig choices, or
build selections are inferred.

Every listed statement has a physical path and line or line span. A check ID
is a **syntactic candidate** only when the statement overlaps that check's
`source` or `report_at` range and the Linux numeric errno agrees. Matching
does not prove the predicate, precedence, reachability, or runtime behavior.
Unknown errno names can be listed but do not generate a check binding.

`full_path_sites` is always null. A delegating wrapper can have zero direct
literal returns while all real checks are in helpers. This report does not
follow helpers, provider calls, returned variables, macros or encoded returns;
it is not a completeness claim and must not be folded into the denominator
of the independently reviewed source census (`census.py`). No guest, build,
or runtime results are read.
