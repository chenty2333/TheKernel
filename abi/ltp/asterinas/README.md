# Asterinas v0.19.0 carrier for reviewed LTP batches

This adapter requires the independently declared case count and the accepted
upstream LTP 20260529 direct-v1 manifest, build, and matching Linux nobody-v1
result. It does not build or select LTP
cases and does not discard Linux non-PASS cases from execution. Use the
existing `compare_reviewed.py` only after the whole target transport accepts;
that comparison excludes Linux non-PASS cases from its denominator.

The adapter boots an offline private overlay of the installed v0.19.0 image.
It copies the existing Linux evaluator's musl Python interpreter, standard
library, static BusyBox and `guest_reviewed.py` to a private ext2 disk
with the exact Linux-tested ELF files. Like the Linux carrier, the
private backing disk is writable for filesystem housekeeping; the
input mount seen by the tests must report VFS read-only. The original
input manifest and ELF bytes are checked before and after the run. A
separate ext2 volume collects the original streams and exits. The guest
wrapper adapts only outer transport
tools to ext2. The same application launcher owns the exact argv, cwd,
credentials, environment, and 45-second TERM / five-second KILL timeout.
The adapter requires successful guest identity checks, usable /dev/null
and procfs, and provisions /dev/shm as mode 1777 in the private overlay.
It checks sticky mode and write access, and proves uid, gid and the group
list as actually observed by an unprivileged child before launching LTP.

Use one guarded run under the authorized worktree, with an unused private cache
work path, an unused durable output path, and an independent lane/acceptance
receipt. No host packages, host mounts, networking or devices other than
the regular-file guest disks and KVM are needed.

```sh
THEKERNEL_LOCAL_LANE=ltp-asterinas-c \
python3 -B tools/dev/host_timing_guard.py --budget-seconds 4800 --accept "$receipt" \
  nice -n 19 taskset -c 0-3 python3 -B abi/ltp/asterinas/run.py \
  --state "$THEKERNEL_STATE_DIR" --build "$build" --frozen "$frozen" \
  --review "$review" --linux "$accepted_linux" --work "$work" --output "$out" \
  --expected-cases 85
```

Keep the actual guard stdout, stderr, and exit; publish its receipt and
`guard.exit` beside the observations only on an admitted run. If guest setup
or transport fails, retain raw diagnostics and do not assign outcomes to
unexecuted rows or relax prerequisites. A kernel fault stops the owned guest;
this adapter does not investigate or reproduce it.

A v0.19.0 run using the installed guest's default /dev/shm stopped at the
sticky-mode preflight. In the separately provisioned private overlay, mode
1777 worked and the real uid, gid and supplementary-group checks all returned
65534. All 85 child processes returned, but the original transport was
not admitted: the final ext2 input unmount could not write its superblock
with a physically read-only backing disk. A captured process exit does not
replace the transport completion record or prove LTP conformance.

The writable-backing attempt with a read-only VFS mount then completed
both unmounts, but the host needed to reap QEMU after serial EOF rather
than rejecting its still-live process. A follow-on attempt completed all
85 children, both unmounts, real QEMU status 33, and the post-run input
byte comparison. The host still failed closed because the old identity
check expected the OS and release to be adjacent in uname -a, which
includes the host name between them. The parser now checks the proper
fields. The corrected C run was admitted with a fresh receipt; the older
captures remain separate and unadmitted. Its numbered-assertion comparison
uses the shared direct-v1 parser against the original Asterinas driver
stdout (where the child-status lines are recorded), and preserves the
earlier readout.
