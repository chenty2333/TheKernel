# Run one extended-v2 lane

Use this evaluator-only route after the frozen inputs and the daytime handoff
have both been approved. It does not build the corpus or change expectations.
The exact physical `extended-v2/<revision>/freeze/` must already contain
read-only `registry.json`, `errno-standalone.c`, `probe`, and `errno-controls`,
and the successful build's original `.accepted`. The two ELFs are static
x86-64. The runner does not read any participant directories.

Run the Linux root and nobody lanes independently, from the evaluator
worktree, using the pinned Linux 7.2.3 oracle. For example:

```sh
export THEKERNEL_STATE_DIR="$HOME/.cache/thekernel-targets/refactor-engineering"
freeze="$HOME/Documents/TheKernel/abi-results/extended-v2/r01/freeze"
revision="${freeze%/freeze}"
lane=linux-root                         # or linux-nobody
export THEKERNEL_LOCAL_LANE="v2-$lane"
receipt="$THEKERNEL_STATE_DIR/round4/extended-v2/r01-$lane.accepted"
set -C                                 # refuse old raw output paths
python3 -B tools/dev/host_timing_guard.py --budget-seconds 360 --accept "$receipt" \
  python3 -B abi/extended-v2/run_lane.py "$lane" --freeze "$freeze" \
    >"$revision/$lane.guard.stdout" 2>"$revision/$lane.guard.stderr"
rc=$?
printf '%s\n' "$rc" >"$revision/$lane.guard.exit"
if test "$rc" -eq 0; then
  cp -n -- "$receipt" "$revision/$lane/.accepted"
fi
```

Do not queue, wait for availability, or automatically retry if the guard
refuses or interrupts a run. Manual retries require a different set of guard
output and receipt paths and an explicit `--attempt N` for the runner's own
output directory. Preserve any invalid capture separately. The existing
`run_reference.py:shell_guest` clones private writable disks under the cache;
this tool changes only the guest transport framing and credentials.

The main `stdout`, `stderr` and `exit` are from the frozen probe, not the
nominal controls or the runner. The controls have a separate `controls.*`
triplet, and both executables have separate actual `identity` proofs. The
loader checks real/effective/saved UID/GID and the sole supplementary group
before executing either ELF (0 or 65534). Their working directories are
separate. `console.log` is retained unchanged. A Linux `calibrate.exit=1`
is an observed disagreement, not an infrastructure failure: raw capture and
`calibrate.stdout`, `.stderr` and `.exit` remain available for triage. A failed
identity, missing framing, or failed nominal control is not accepted even
if some raw output exists.

Only after the evaluator approves the Linux calibration, invoke
`thekernel-root` or `thekernel-nobody` with the same frozen directory and add
`--product /absolute/private/cache/directory` containing the selected
`kernel-x86_64` and `kernel-x86_64-drive.esp`. The runner captures and validates
raw TheKernel output; it does not score it against unadjudicated Linux rows.

For a product lane, the 1 GiB shell ELF/ESP pair lives in its own product
directory; its parent must contain the actual successful build's
`build.accepted` receipt. The standalone guest programs, registry,
prerequisite manifest and ordinary numeric comparison do not need this
project's boot tools or a product checkout. Host-specific launch adapters
verify the pinned guest, its identity and the input transport separately.
