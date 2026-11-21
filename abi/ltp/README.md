# LTP result accounting

`compare.py` reads existing [LTP 20260529][ltp] results from the
[Kirk v4.2.0][kirk] JSON exporter. It does not fetch, install or execute LTP,
select tests, or start a guest. Until both guest reports exist, this is only an
accounting tool, not evidence that any LTP cases ran or passed.

## Inputs

Use a manifest prepared from the reviewed case inventory **before** looking at
either result. It describes one suite and one invocation per unique case name.
Use the exact name, command, and argument strings reported by Kirk, including
any argument quoting retained by the runner. An illustrative manifest (not a
runnable suite):

```json
{
  "ltp_release": "20260529",
  "kirk_version": "v4.2.0",
  "suite": "reviewed-example",
  "cases": [
    {"name": "case-a", "command": "example", "arguments": []},
    {"name": "case-b", "command": "example", "arguments": ["-n", "2"]}
  ]
}
```

Supply separate original x86_64 Kirk JSON exports, one per guest and suite.
The export does not attest its suite, release, or binary identity. The caller
must know both reports came from the pinned artifacts and same workload; the
tool checks inventory, invocation and report consistency, not executable
identity, guest configuration or run provenance. Keep guest userspace,
credentials, relevant filesystem/device prerequisites and time budgets matched.
Do not regenerate the manifest from observed PASS rows, concatenate reports,
or edit the runner's verdicts to fill missing cases.

```sh
python3 abi/ltp/compare.py manifest.json linux.json thekernel.json
```

Output is JSON on stdout, with original input paths and zero-based indexes into
each export's `results` array. The source files are read-only. The output keeps
Kirk's status, return code, duration and sub-result counters, while the raw
logs remain in the original files.

## Interpreting the report

- The **planned** count is the exact manifest inventory. Each planned case
  appears once, in manifest order. Duplicate or unexpected case records,
  mismatched invocations, or malformed required fields invalidate the input.
- The two lane summaries count distinct **cases**, not LTP sub-results. They
  distinguish PASS, FAIL, BROK, CONF, WARN and TIMEOUT. A raw PASS with no
  positive pass count is BROK; negative return codes or reported broken
  sub-results are also BROK unless there is explicit timeout evidence.
  Reported fails/warnings prevent PASS. A successful process that both passed and skipped
  subcases is PARTIAL. These are Kirk-derived counts: for legacy programs Kirk may synthesize
  one pass for a silent successful exit. Its JSON lacks scheduler taint events; an all-PASS
  import cannot establish that the guest was untainted or never rebooted.
- Kirk's [scheduler][scheduler] gives a per-test timeout, guest panic and
  guest timeout the same return code `-1`; the [LTP adapter][adapter] exports
  it as BROK. With no corroboration the tool leaves it BROK, not TIMEOUT.
  When the **same run's** Kirk log unambiguously attributes a scheduler timeout
  to a case with return code `-1`, add `--linux-timeout NAME` or
  `--target-timeout NAME` (repeatable). The pinned [C][c-timer] and
  [shell][shell-timer] timer messages are recognized directly as exact log
  lines, even when the process emitted partial PASS output first.
- **MISSING** means no export row, not evidence of execution or lack of
  implementation. **UNEXECUTED** denotes Kirk's suite-timeout placeholder:
  zero-duration CONF, empty log, return code 32 and exactly one skip with no
  other sub-results. Neither state counts as CONF or as a pass.
- Every observed Linux non-PASS is listed in `linux_exclusions`. A missing or
  unexecuted Linux case makes the comparative denominator unavailable
  (`comparison: null`); invalid source data is rejected instead. Otherwise
  the denominator is exactly the Linux PASS count. Only these same case
  invocations contribute target outcomes to `comparison`, where missing or
  unexecuted target records still occupy their planned position. The tool
  separately reports complete lane inventories and complete eligible pairs:
  a missing target record for a Linux exclusion affects the former, not the
  latter. A target non-PASS is an outcome to investigate, not by itself a
  kernel regression or evidence an ABI is unsupported.

Exit status: **0** for complete inventories with at least one eligible case
and all eligible target outcomes PASS; **1** for complete inventories with
eligible target non-PASS results; **2** for incomplete or invalid data, or no
eligible comparison. The comparison applies only to the selected LTP cases;
it does not replace the repository's targeted ABI contracts.

The fixture-only accounting tests can be run with
`python3 -B -m unittest discover -s abi/ltp -p 'test_*.py'`.

[ltp]: https://github.com/linux-test-project/ltp/releases/tag/20260529
[kirk]: https://github.com/linux-test-project/kirk/blob/v4.2.0/libkirk/export.py
[scheduler]: https://github.com/linux-test-project/kirk/blob/v4.2.0/libkirk/scheduler.py
[adapter]: https://github.com/linux-test-project/kirk/blob/v4.2.0/libkirk/ltp.py
[c-timer]: https://github.com/linux-test-project/ltp/blob/20260529/lib/tst_test.c
[shell-timer]: https://github.com/linux-test-project/ltp/blob/20260529/testcases/lib/tst_timeout_kill.c

The ordinary case comparator accepts a caller-provided manifest. To make a
**whole syscall suite inventory** claim, supply `--syscalls-inventory` with
the untouched `runtest/syscalls` from the guest's verified release. This
checks all 1,506 names and their commands/arguments; it does not run them.
Missing either the baseline version declaration or a clean comparison is
not a pass. A mixture of passed and skipped subcases under a successful
Kirk exit is reported as PARTIAL, not silently counted as a full PASS.

### A concrete difference in what the suites specify

The generated `truncate:NONREGULAR_PATH` observation calls pathname
`truncate` on `/dev/null`. Linux 7.2.3 returns EINVAL; the original TheKernel
returned success, and commit `31259e91` changed its pathname type check.
This is not the same case as truncating a directory (EISDIR). In the pinned
[LTP syscall inventory](https://github.com/linux-test-project/ltp/blob/20260529/runtest/syscalls#L1662-L1665)
the four named pathname-truncate invocations are the normal and large-file
versions of two programs. [truncate02](https://github.com/linux-test-project/ltp/blob/20260529/testcases/kernel/syscalls/truncate/truncate02.c#L29-L88)
checks the length, data and offset of a regular file;
[truncate03](https://github.com/linux-test-project/ltp/blob/20260529/testcases/kernel/syscalls/truncate/truncate03.c#L54-L68)
includes a directory and several other error inputs, but no character device.
Thus the specific special-file input is absent from those named LTP cases
by source inspection. This is **not** a result for the complete LTP suite,
a claim that unrelated programs never call truncate, or evidence that a test
not run passed.
