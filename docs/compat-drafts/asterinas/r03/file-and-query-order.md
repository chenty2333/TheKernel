# Asterinas v0.19.0: r03 file I/O and affinity-query follow-up

This source review resolves six labels previously left pending in the
[r03 triage](README.md). It uses only the frozen [r03 recipes][recipes] and
the existing [Linux 7.2.3][linux-out] and [Asterinas v0.19.0][ast-out]
root captures. It does not change the strict all-controls decision:
Asterinas still fails the `fd_table` control. None of the labels below
requires descriptor-table exhaustion. Line numbers refer to both stdout
files. Named errors have `rc=-1`; “0” means `(rc, errno) = (0, 0)`.

| Previously pending label | Lines | Linux / Asterinas | Source classification |
| --- | ---: | --- | --- |
| `sendfile:V2_INPUT_POSITIONED` | 736 | ESPIPE / 0 | Single-condition difference, zero-byte admission only |
| `sendfile:V2_INPUT_POSITIONED_AND_OUTPUT_FD` | 740 | ESPIPE / EBADF | Mixed; positioned-input single already differs |
| `sendfile:V2_INPUT_FD_AND_NEGATIVE_POSITION` | 741 | EBADF / EINVAL | Pure reported-error order |
| `fadvise64:V2_GENERIC_PIPE_AND_GENERIC_GEOMETRY` | 710 | ESPIPE / 0 | Mixed; both constituent singles already differ |
| `fadvise64:V2_GENERIC_PIPE_AND_GENERIC_ADVICE` | 712 | ESPIPE / EINVAL | Mixed; pipe single already differs |
| `sched_getaffinity:V2_CAPACITY_AND_TARGET` | 747 | EINVAL / ESRCH | Pure reported-error order |

This adds **one independent single-condition finding and two independent
order findings** to the source review. The three mixed rows now have
source explanations but add no independent order findings. This note
does not reclassify other rows.

## Zero-byte `sendfile`

The r03 positioned-input single uses the read end of an anonymous pipe,
a writable end of another pipe, an explicit offset of zero, and a byte
count of zero. [Linux's anonymous pipe setup][linux-pipe] uses
[`stream_open`][linux-stream], which clears `FMODE_PREAD`.
[Linux `do_sendfile`][linux-send] checks that flag on the input before
looking up the output and returns ESPIPE. [Asterinas `sys_sendfile`][ast-send]
accepts the provided nonnegative offset, resolves both fd arguments, and
does not check the input's positioned-read capability before
[the transfer loop][ast-send-loop]. With count zero the loop cannot run;
no read or write of file data was established by the success at line 736.

With the output descriptor replaced by the closed descriptor (line 740),
Linux still stops at the pipe input check before the output lookup.
Asterinas reports EBADF at the lookup of the output fd. The output-only
single (737) agrees at EBADF; the positioned-input single (736) already
differs. This is **not** evidence of reversing two implemented checks.

The different pair at line 741 has a closed **input** fd and a negative
explicit offset. The input-fd-only (738) and negative-position-only (739)
observations agree individually at EBADF and EINVAL. Linux
looks up the input before interpreting the imported offset via
[`rw_verify_area`][linux-rw-range]; Asterinas returns EINVAL for the
negative value before either fd lookup. The valid output here is the
same second-pipe write end in all three r03 recipes.

## `fadvise64` on an anonymous pipe

[Linux `vfs_fadvise`][linux-vfs-advice] uses the generic path for the
[anonymous pipe file operations][linux-pipe-fops]. The [generic
helper][linux-gen-advice] rejects a FIFO before checking the signed offset
or dispatching on the advice code. [Asterinas `sys_fadvise64`][ast-advice]
parses the advice before looking up the fd. With a valid fd and a
recognized advice, the wrapper returns success without rejecting the pipe
or the negative offset used here. This does not show actual application of
any cache advice.

The pipe-only (706) and negative-offset-only (707) singles both differ;
their combination (710) therefore cannot isolate any error order.
The advice-only single (708) agrees at EINVAL, but the pipe-only single
(706) already differs. In the combination (712), Asterinas rejects the
unknown advice while Linux reports ESPIPE. That is an explained mixed
result, not an additional pure pipe-versus-advice order finding.

## `sched_getaffinity`: zero capacity and missing thread

Both systems report EINVAL for the zero-capacity self query
(`sched_getaffinity:V2_CAPACITY`, 746) and ESRCH for the same missing
identifier with a sufficient buffer
(`sched_getaffinity:MISSING_PID`, 394); the storage is valid in both
recipes and is not reached in either missing-target path.

The [Linux syscall wrapper][linux-affinity] rejects the zero-byte mask
capacity before [target lookup][linux-affinity-target].
[Asterinas `sys_sched_getaffinity`][ast-affinity] performs the target lookup
first and only then calls [the mask writer][ast-mask-writer], where zero
capacity is rejected. Thus both checks are implemented for this fixture
and their order differs. This concerns length **zero**, not the earlier
nonzero, misaligned-length fixtures.

[recipes]: /home/ava/Documents/TheKernel/abi-results/extended-v2/r03/freeze/errno-standalone.c
[linux-out]: /home/ava/Documents/TheKernel/abi-results/extended-v2/r03/linux-root/stdout
[ast-out]: /home/ava/Documents/TheKernel/abi-results/extended-v2/r03/asterinas-v0.19.0-root/stdout
[linux-pipe]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/pipe.c?h=v7.2.3#n1064
[linux-stream]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/open.c?h=v7.2.3#n1578
[linux-send]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n1303
[linux-rw-range]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/read_write.c?h=v7.2.3#n453
[ast-send]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/sendfile.rs#L17-L105
[ast-send-loop]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/sendfile.rs#L111-L129
[linux-vfs-advice]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/fadvise.c?h=v7.2.3#n179
[linux-pipe-fops]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/fs/pipe.c?h=v7.2.3#n1355
[linux-gen-advice]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/mm/fadvise.c?h=v7.2.3#n31
[ast-advice]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/fadvise64.rs#L19-L55
[linux-affinity]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/sched/syscalls.c?h=v7.2.3#n1307
[linux-affinity-target]: https://git.kernel.org/pub/scm/linux/kernel/git/stable/linux.git/tree/kernel/sched/syscalls.c?h=v7.2.3#n1278
[ast-affinity]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/sched_affinity.rs#L13-L29
[ast-mask-writer]: https://github.com/asterinas/asterinas/blob/v0.19.0/kernel/core/src/syscall/sched_affinity.rs#L95-L104
