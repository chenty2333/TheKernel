# Fixed-435 fixture prerequisite diagnostics

This is a distinct diagnostic lane, not official ABI conformance. It lifts the
435 accepted standalone blocks and the four original positive controls unchanged
into the existing isolated driver. No syscall, input, ordering, setup, expected
errno, cleanup, or control is replaced. Recalibrate all 435 cases and run all four
controls on Linux 7.2.3 first, then run the same two static binaries on the target
with private guest disks and the same credentials. Previous runs of the original
423 inputs or of the 435 monolith cannot calibrate this lane.

`fixtures.tsv` freezes each ordered label's control obligations and any
setup/cleanup recipe beyond the descriptor-state step (recorded separately as
the `fd_table` obligation when nontrivial). The program verifies the accepted corpus bytes against the
canonical rendered C, controls and registry, then verifies the table against the
actual fixture blocks before emitting C. There is no label filtering in the
driver or table. The fixed obligations are:

- `fd_table`: only the 55 actual `prepare_fds(1)` exhaustion recipes. The
  unconditional `prepare_fds(0)` in the other 380 cases is a no-op.
  Normal descriptor operations do not require an exhausted descriptor table
  or a working `RLIMIT_NOFILE` ceiling.
- `rt_sigtimedwait`: 7 recipes that prepare and restore a pending blocked signal.
- `pwrite64`: 12 positioned-I/O or private-pipe recipes, since the original
  combined control checks both. No sub-check is counted as a separate pass.
- `fchdir`: 5 recipes testing the directory change or requiring it for cleanup.
- The other 356 have no additional obligation from these four controls; their
  own setup and cleanup must still succeed. A positive control cannot repair a
  failed actual setup, turn a signal into an errno, or explain a mismatch.

From the worktree root, use the already accepted frozen 435 C/registry, original
control C, and the corresponding original spec, not a current regenerated
inventory. For real executions wrap each build, test, VM, and readout in its own
`tools/dev/host_timing_guard.py --budget-seconds 900 --accept NEW_RECEIPT ...` command, with
`THEKERNEL_STATE_DIR` and an independent `THEKERNEL_LOCAL_LANE`.

```sh
python3 -B abi/diagnostic/prerequisites/prereq.py prepare \
  --frozen-inputs "$frozen" --control-source "$original_control_c" \
  --spec "$frozen_spec" --output "$new_source_dir"
```

Build `fixtures.c` and `controls.c` once as the static native x86-64 binaries.
Use the capture procedure of [the isolated driver](../README.md); put both
`.exit` files alongside their `cases/` and `controls/` directories. Preserve actual
stdout/stderr/status bytes even when a positive control exits 1.

```sh
# Require this full Linux calibration to pass before booting the target.
python3 -B abi/diagnostic/prerequisites/prereq.py read \
  --registry "$frozen/registry.json" --linux "$linux_results"
python3 -B abi/diagnostic/prerequisites/prereq.py read \
  --registry "$frozen/registry.json" --linux "$linux_results" --target "$target_results"
```

The second command yields one row per fixture with both the existing strict
verdict on these **same captures** and the new prerequisite-scoped classification.
A row qualifies for its numeric comparison only if Linux calibrated fully,
the target produced a valid numeric result, and its frozen control obligations
passed. Otherwise it remains blocked, unexercised, or invalid as appropriate.
Neither raw equality nor a qualified numeric match is an official pass; even
`ENOSYS` remains a numeric outcome in this lane. The original strict
`../read.py` is unchanged. A readout exit of 0 means a report was produced from a
calibrated Linux capture, not that the target passed; exit 2 rejects
uncalibrated or malformed inputs.
