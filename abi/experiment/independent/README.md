# Independent ordinary-ABI sample (x86-64)

This evaluator uses only eight documented system call interfaces: [pipe2],
[readlinkat], [eventfd2], [dup3], [rt_sigpending], [getrusage],
[timerfd_create], and [getitimer]. It does not load the study contract, target
handlers, previous oracle results, or participant work. The fixed budget is 16
distinct rows per signature, 128 total. A private seed chooses without
replacement inside predefined finite strata; it never chooses a syscall,
workload, or stratum in response to a result. The seed, input bank, executable,
and captures belong in custodian storage outside both participant roots.

The input dimensions are ordinary legal and invalid flag combinations, small
counter values and lengths, real local file/path kinds, open/closed descriptor
states, valid or null typed outputs, small selector domains, and a locally
blocked pending signal. There are no random addresses, races, fault injection,
privileged specimen operations, or coverage feedback. The program touches only
a fixture in its private writable guest directory and its own descriptors and
signal state. Setup does not call any of the eight judged signatures. A failed
fixture marks affected rows unavailable; missing or unavailable rows invalidate
the capture rather than changing the denominator.

## Scored observation

The primary per-row value is the signed x86-64 raw return (`r:<return>`, so
errors retain the negative errno). A successful `eventfd2` or `timerfd_create`
is `fd:ok` independent of the allocated descriptor number; successful
`dup3` is `fd:ok` only if the returned number is the requested destination,
otherwise `fd:wrong`. Optional diagnostic fields include descriptor flags,
bounded output bytes, and deterministic details of the pending mask, empty
child usage and disarmed timers. Diagnostics never enter primary agreement.
The result is agreement over this bank only, not a measure of all Linux ABI
behavior or of the runtime performance of a subject.

`recordio.read_values(directory, bank)` returns `{case_id: canonical_value}`
using only the guarded physical serial log. The parser verifies the bank's
seeded derivation, V1 framing, case count, case identity and order, specimen
exit marker after the end of the frame, QEMU exit, and host guard admission.
Pass `linux=True` for the reference: the raw transcript must identify exactly
one Linux 7.2.3 boot before specimen start. Pass `subject=(slot, attempt)` for
a candidate: the trusted carrier must bracket the frame and specimen exit
with the same slot, zero-padded attempt and opaque nonce as its guarded
`subject-binding.json`. Unbound control captures cannot score as subjects,
and subject captures cannot serve as unbound controls.
It does not trust the derived TSV files. It refuses links in any physical
capture path or its ancestry and bounds each file read.

## Custodian use

Run from the parent worktree, never from a participant root. Set
`THEKERNEL_STATE_DIR` to the existing private worktree cache, `OUT` to a new
private custodian directory under `/home`, and use `umask 077`. Generate the
bank once and build its single static ELF under the host timing guard:

```sh
python3 -m abi.experiment.independent.bank "$OUT/bank.json"
stage="$THEKERNEL_STATE_DIR/round4/independent"
mkdir -p "$stage"
THEKERNEL_LOCAL_LANE=independent-build \
  python3 tools/dev/host_timing_guard.py --budget-seconds 300 --accept "$stage/build.accepted" \
  python3 -m abi.experiment.independent.compile_specimen "$OUT/bank.json" "$stage/build"
```

`compile_specimen` stores the read-only ELF as `evaluator` next to the bank.
`run_guest` always loads this same private file; it does not take a specimen
path from the caller. It obtains its own unique guarded lane and receipt.
The Linux carrier boots the supplied Linux 7.2.3 image with a private initramfs
and starts the specimen as a child; the product carrier injects the specimen
and pipe-free shell bootstrap into a private rootfs clone and checks both
injected files byte-for-byte before boot. Neither carrier gives the guest
external networking.

```sh
python3 -m abi.experiment.independent.run_guest "$OUT/bank.json" "$OUT/linux" \
  --linux "$LINUX_7_2_3_BZIMAGE"
python3 -m abi.experiment.independent.run_guest "$OUT/bank.json" "$RESULT" \
  --esp "$TARGET_DRIVE_ESP" --rootfs "$TRUSTED_ROOTFS"
```

Official subject mode additionally requires the build's parent-controlled
kernel path and opaque slot/attempt:

```sh
python3 -m abi.experiment.independent.run_guest "$OUT/bank.json" "$RESULT" \
  --esp "$TARGET_DRIVE_ESP" --rootfs "$TRUSTED_ROOTFS" \
  --kernel "$TARGET_ELF" --slot "$SLOT" --attempt "$ATTEMPT"
```

The guard child verifies that the private ESP clone contains the exact
cloned kernel. It writes `artifact-inputs.json` for the join against the
selected build and injects the run-specific binding only into the private
guest carrier (not the frozen bank or specimen). The scorer must check
both the artifact pair and the physical binding.

Choose a distinct result path per boot. `raw_serial.log`, `qemu.exit`,
`guard.exit`, and `.accepted` are the authoritative run inputs.
`records.tsv` and `observations.tsv` are exclusively created, derived views.
Do not publish either capture or any derived per-case view before judgment.

[pipe2]: https://man7.org/linux/man-pages/man2/pipe.2.html
[readlinkat]: https://man7.org/linux/man-pages/man2/readlink.2.html
[eventfd2]: https://man7.org/linux/man-pages/man2/eventfd.2.html
[dup3]: https://man7.org/linux/man-pages/man2/dup.2.html
[rt_sigpending]: https://man7.org/linux/man-pages/man2/sigpending.2.html
[getrusage]: https://man7.org/linux/man-pages/man2/getrusage.2.html
[timerfd_create]: https://man7.org/linux/man-pages/man2/timerfd_create.2.html
[getitimer]: https://man7.org/linux/man-pages/man2/getitimer.2.html
