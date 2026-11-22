# x86-64 v0.19.0: IPC object creation versus later operations

**Local draft only.** In the matched 11-case LTP 20260529 IPC group, Linux
7.2.3 passed all eleven cases. Asterinas reported one PASS, two FAIL and
eight BROK. `msgget01` observed ENOSYS at queue creation. Six other programs
failed while setting up a SysV queue, one while opening a POSIX queue and one
while obtaining shared memory. They are not evidence of defects in the
later operations those eight programs never reached. `semctl07` passed; the
separate `semop01` EINVAL is not attributed to missing queue creation.

**Source:** the [v0.19.0 native x86 table](https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/arch/x86.rs)
does not register `msgget`, `mq_open`, or `shmget`. The
[unmatched syscall branch](https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/mod.rs#L317-L337)
returns ENOSYS. Treat these as missing native interfaces in this release;
do not infer from an LTP BROK alone that an entire subsystem is unsupported.

**Ordinary consequence (inferred, not a new guest run):** in its SysV queue
creation mode, [util-linux ipcmk](https://github.com/util-linux/util-linux/blob/v2.41/sys-utils/ipcmk.c)
uses `msgget`; on the measured native ABI that step cannot create the queue.
The independent observation here is `msgget01`, not an executed ipcmk test.

Original streams, exits, controls, and four-target comparison:
`/home/ava/Documents/TheKernel/abi-results/round4/continuation/ltp-ipc-l-day17/`.
