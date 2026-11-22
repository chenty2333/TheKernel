# Ordinary LTP ownership profiles

Only the 31 guest-root and six separate guest-nobody entries in the adjacent
ownership reviews are admitted. They are direct, no-argument invocations of
LTP 20260529. The freezer verifies each reviewed C file, pinned version and
suite index against the accepted Linux build seed before admitting the
manifest. It rejects aliases, CVE membership or source hints, duplicate names,
and unreviewed files. Never execute these ELFs on the host.

Run after the host has been handed over, from this worktree:

```sh
/bin/sh abi/ltp/ownership/drive.sh NEW_BATCH
```

To reuse a previously admitted ELF build without rebuilding the cases, give
its batch as the second argument. The runner requires byte-identical reviewed
manifests and checks the staged ELF/carrier bytes across all lanes. There is no
wait queue or automatic retry: each guarded build, boot, or readout has its
own bounded admission. Guest boots require at least 10 GiB host available
memory both at setup and just before launch. No host privileges are used.
The driver allows only Linux 7.2.3, the fixed TheKernel product, and gVisor in
its private Linux guest. All use network-disabled QEMU and private disks.

The native and gVisor carriers start each ELF with the exact per-profile
guest UID, GID, supplementary group list, environment and no-argument
invocation. The same preflight checks all four UID/GID fields and queries
the supplementary list directly; an absent textual Groups field is not a
credential mismatch. gVisor additionally restricts the root sandbox to the
ownership-related capabilities. A missing profile marker invalidates the
capture as setup, not a kernel verdict.

Durable output is in
`~/Documents/TheKernel/abi-results/round4/continuation/ltp/ownership/NEW_BATCH/`.
There is a separate baseline and comparison for each profile. Raw per-case
stdout, stderr, exit and timing remain next to the guard and console logs.
Only Linux-passing rows enter a paired comparison. Old aborted or invalid
captures are kept separate; no case from another batch fills a missing row.

## Asterinas

With the separately admitted Asterinas v0.19.0 image and the verified
three-target baseline, use `asterinas.py PROFILE preflight --batch NEW_BATCH`
under the host timing guard (1020-second whole-job budget). The calibration
copies the exact account tables only to normal writable files in a private
guest overlay; it never remounts or alters account policy. It confirms
writable ordinary scratch and the same credential preflight without staging
any LTP ELF. If that phase and its guard accept, publish the observed
`guard.exit` and actual receipt beside its raw data, then invoke
`asterinas.py PROFILE cases --batch NEW_BATCH` under a fresh guard. Stop on
guest kernel fault and do not convert missing setup into a case result.

The accepted boot/capture transport uses a private fresh overlay every time,
network off, and mounts the verified input volume VFS read-only. The same
accepted static group reader and unchanged case ELFs are checked on either
side of the boot. The two phases are separate at
`ownership/NEW_BATCH/PROFILE/{preflight,cases}/`. Compare completed case
captures against the matching Linux profile, never against the other profile.
