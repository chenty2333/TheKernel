# FreeBSD 15.1 continuation

This one-off diagnostic reuses the accepted 435-label corpus in the private
round4 directory. It lifts the frozen fixture blocks through the shared
diagnostic builder, without editing their syscall expressions. It removes
three members of the statically excluded family. Whole-source checks and a
link-time syscall fence cover both static Linux ELFs, including the four
nominal controls. The checks are specific to these frozen inputs and pinned
toolchain; they are not a sandbox or permission to run another corpus.

Use the repository timing guard with `--wait --accept`, a new acceptance
receipt and the private `continuation-freebsd` lane. `prepare.py ROUND4`
produces the two fenced ELFs and the retained/excluded label lists.
`run.py ROUND4 linux` must calibrate every retained case and all four
controls before `run.py ROUND4 freebsd` can execute. The FreeBSD adapter
uses the native first-boot service on the official cloud image, refuses its
optional Linux installation helper, and runs the calibrated binaries without
network access as the guest's unprivileged user. Each run has its own private
disks and directory. Synchronous disk capture retains per-case raw streams
and process statuses independently from the boot console.

A native option rejection before any input executed is an adapter setup
failure, not a target observation. The explicitly authorized
`--after-native-mount-failure` slot is guarded by that exact prior rejection,
a clean QEMU exit and no result files. A guest kernel stop cancels collection,
keeps the original files already written and is never a retry condition.

The filtered run cannot establish compatibility of the full 435-case corpus.
Report raw numeric observations separately from results whose prerequisites
passed. Excluded labels, failed prerequisites, missing observations and
transport errors are not documented unsupported syscalls.
