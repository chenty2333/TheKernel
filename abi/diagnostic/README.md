# Isolated diagnostics for the fixed 423 errno observations

This is a separate lane. It does not change the monolithic comparator, the
frozen `a71326eb` inputs, or the experimental A packets. It cannot repair or
score a run that stopped after a prefix of the original monolith.

Generation first requires byte-for-byte agreement with the accepted original
standalone C and control C, and exact agreement with the frozen registry. It
lifts each ordered observation block verbatim, including the real `syscall(...)`
expression, setup, output and cleanup. The four original control functions are
unchanged and run independently. There are no target-specific input choices.

```sh
r="$HOME/.cache/thekernel-targets/refactor-engineering/round4"
python3 -B abi/diagnostic/derive.py --frozen-inputs "$r/expanded-inputs" \
  --output "$r/diagnostic-src"
```

When a separate build/run is scheduled, build both generated C files once
with the pinned x86-64 Linux toolchain used for the frozen programs. Use the
same static ELF for each program on the original Linux 7.2.3 profile **first**,
then on each target. Use a matched private working directory, credentials,
limits, open stdio descriptors and no extraneous inherited descriptors. In the
guest, choose a new private results directory on a lossless capture medium;
run these two foreground commands once with an outer run watchdog:

```sh
rc=0
./diagnostic-controls "$results/controls" </dev/null || rc=$?
printf '%s\n' "$rc" >"$results/controls.exit"
rc=0
./diagnostic-fixtures "$results/cases" </dev/null || rc=$?
printf '%s\n' "$rc" >"$results/cases.exit"
```

Each program exhausts its fixed table in order. It forks one child per item
and writes `NNNN.stdout`, `NNNN.stderr`, and a parent `status` line containing
the observed exit/signal and raw native wait status. A five-second monotonic
watchdog may kill and reap only its own direct child; testing assumes ordinary
fork/wait/clock and private file transport work on the guest. A case setup
error before its observation is **unexercised**; after its observation it is a
**cleanup error** and not scoreable. Signals, timeout, orphaned or missing
results, inconsistent status, and write or cleanup errors are not observed
errnos. A crash or malformed ledger fails closed. Copy actual capture files
and actual driver exits back, not serialized console transcripts.

```sh
python3 -B abi/diagnostic/read.py --registry "$r/expanded-inputs/registry.json" \
  --linux "$linux_results" --target "$target_results" \
  --linux-cases-exit "$(cat "$linux_results/cases.exit")" \
  --linux-controls-exit "$(cat "$linux_results/controls.exit")" \
  --target-cases-exit "$(cat "$target_results/cases.exit")" \
  --target-controls-exit "$(cat "$target_results/controls.exit")"
```

The isolated Linux run needs all 423 exact expected errnos and all four
passing controls. An older monolithic Linux capture does not calibrate this
lane: a process owns fresh globals, descriptor tables, pending signals and
other resources here. Even after calibration, do not pool results across the
two lanes. Complete diagnostic comparison requires all 423 actual target
observations and all four target controls. Exit 2 rejects completeness
(including failed prerequisites); exit 1 indicates numeric disagreement of
a complete diagnostic capture; exit 3 is complete with only independently
documented target unavailability besides matches. Exit 0 is not a monolithic
ABI pass.

When a target control fails, the only explicitly reviewed partial bindings are
these fixed `read.py` labels: the seven `rt_sigtimedwait` cases need the
pending/blocked-signal control and do not construct a file, directory or
pipe; the two `fchdir` cases need the directory-change and descriptor-table
controls and do not construct a pipe or perform positioned I/O. All other
cases stay raw/unscorable unless all controls pass. These conservative partial
counts are labelled separately; they never waive a failed prerequisite or
remove a case from the denominator. A failed Linux calibration allows no
partial target comparison. If selecting a named independently verified
release, `--target-profile`/`--profile-file` reuse the unchanged profile
reader; an unexercised case is never classified as unsupported.

`raw_numeric_not_validated_coverage` is a separate descriptive table. It
counts numeric agreement or difference whenever both children actually
returned usable numeric results, regardless of controls, and lists every
other row by its real capture state. It is **not** a verified coverage or
conformance score. Missing setup, cleanup failure, and invalid or absent
numeric returns are not matches or unsupported calls.

Offline source/protocol tests: `python3 -B abi/diagnostic/test_diagnostic.py`.
No target runs are implied by generation or those tests.
