# Ordinary LTP versus the 435 errno observations

The population is the **57** `target-difference` rows in the round-4
gVisor `release-20261116.0` adjudication of the 435 native x86-64
observations against Linux 7.2.3. The 14 documented unimplemented-call
observations are not in this denominator. The LTP side is the independently
screened subset of [LTP 20260529's syscall inventory][inventory], not the
complete LTP release, the earlier evaluator's 12 named invocations, or any
security test suite.

## Source and runtime are separate

[`source.tsv`](source.tsv) is keyed by the original `errno_case` label.
It links to the closest relevant release assertions and explains their
relation to the Linux condition. `ltp_cases` lists those named invocations
(separated by semicolons), including unselected source references. The
source review targets the named alternatives for those syscall families
and the frozen ordinary selection; it does not prove that no other upstream
program incidentally calls a syscall.

- **same-predicate**: same syscall, relevant input/state, and expected
  return/error class. Ignore incidental literals only when they satisfy the
  same reviewed predicate and do not change the relevant provider or feature
  selection. A name match, a nearby errno, separate tests for the two sides of a
  precedence case, or a libc wrapper that changes the error is not sufficient.
- **different-context**: a superficially equivalent Linux rejection with a
  materially different provider or flag context. For example, the generated
  `lseek` invalid-whence probe uses `/dev/null` whereas LTP uses a regular
  file; gVisor [dispatches to the descriptor's provider][gvisor-seek].
  The measured `memfd_create` cases carry `MFD_NOEXEC_SEAL`, which gVisor's
  [flag gate][gvisor-memfd] rejects before the bad-name condition LTP tests.
- **different-assertion**: those reviewed alternatives do not assert this
  exact behavior. For precedence disagreements, it takes a single assertion
  with both conditions, not two successful single-fault tests. A nearby
  assertion can be useful in its own right.
- **withheld-source-match**: the pinned source has the same assertion but
  the test is not part of the ordinary comparison. No result is inferred.

A row is **detected** only when the frozen ordinary invocation reports Linux
PASS and gVisor FAIL, the Linux raw log shows the matching assertion passed,
and the gVisor raw log shows that *same assertion* failed. Another subcase
failing in the same file does not count. Missing runs, filtered-out cases,
CONF, BROK, TIMEOUT, partial output, non-PASS baseline and ambiguous failure
location do not establish detection. Same-predicate candidates without
admissible split evidence remain **unconfirmed**; passing the corresponding
assertion on both sides under comparable conditions is not detection.
This is observed behavior, not a claim about a common implementation cause.

## Reading the continuation results

Under `round4/continuation/ltp-crosswalk/`, read the joined
`gvisor-57.tsv`. The raw comparator lines are in
`round4/targets/extended-435-gvisor-adjudicated/stdout`; use
`grep '^target-difference '` to select its population in order.
Join the second whitespace field to `source.tsv`'s `errno_case` exactly.
The original file line and both return/errno pairs are retained in the
joined result. For runtime rows, look up the listed invocation by exact
`case_name` in each accepted lane's `observations.tsv`; these records
point to the original logs. An optional source link does not count as a
substitute for a runtime assertion. The joined TSV annotates only what the
available runs establish.

For LTP-only results, use the **failed assertion**, not the binary name or
its total number of failures. [`ltp-assertions.tsv`](ltp-assertions.tsv)
describes source-level assertion groups in the 48-invocation
`frozen-b-reconciled` selection, including groups that pass or are never
reached. It illustrates the classification; it is not an observed failure
list or an inventory of later expanded plans. A negative Linux return with an expected
errno is **errno-expressible**: it may already have a condition in
[`errno.toml`](../../linux-x86_64/errno.toml) yet no equivalent executable
fixture in the frozen corpus; or it may need a new condition/fixture.
Neither makes it an overlap with these 57 unless the inputs and asserted
report match. Successful return values, outputs and side effects (such as
descriptor flags, directory/symlink content, signal state, file size),
readiness and time bounds are **outside this errno spec**. A nominal
positive call failing with an errno on the target does not convert its Linux
expected-success assertion into an errno contract. Unsupported/setup
outcomes and Linux non-PASS are reported separately, not counted as
LTP-only assertions. This is a distinction between what the current schema
can express and what actually ran, not a claim the contract approach could
never be extended.

`existing-fixture-family` identifies matching conditions in the 435-row
fixture inventory, not necessarily every incidental argument value tested by
LTP. `model-only` refers to a check without a matching generated row for
these conditions; `mixed-fixture-and-model` denotes a group containing both
types. libc probes alone do not establish native syscall attribution.

## A–J raw readout v2

`a_j.py FINAL PREVIOUS ORIGINAL_ADJUDICATION NEW_DIRECTORY` reads the
accepted four-target matrix (`ltp-final-readout-94b0ee95`) and accepted
assertion review (`ltp/four-targets-day17-pinned`), not a guest. Run it
under the daytime host timing guard with a bounded budget. It emits
`invocations.tsv`, physical Linux/gVisor result-line coordinates in
`assertions.tsv`, the 57-row adjudicated crosswalk, and the eligible
gVisor non-PASS lines. Exact probe detection requires the paired original
assertions; a related invocation is not sufficient. Timing pairs share
the recorded request/iteration key, not necessarily the same observed
conditions. `ltp-only-assertions.tsv` omits only the proven overlapping
assertion rows, while `classification.json` distinguishes invocation
counts, assertion counts, overlapping classes and unpaired evidence.
Raw lanes and earlier readouts are unchanged.

For the accepted r01 extended capture, use
`r01.py R01 A_J_READOUT ORIGINAL_435_GENERATED_C NEW_DIRECTORY` under the
same bounded daytime guard. It checks both Linux calibrations, the gVisor
original/profiling records and their actual exits. A comparator exit 1
with verified target differences is an observed result, not an
infrastructure failure. The retained 57 must have unchanged generated
fixture blocks and observed values before the existing assertion matches
can carry over. The added conditions list related A–J raw contexts only;
their predicates and verdicts are separate from the frozen 57. Neither
input readout is modified.

For r02, `r02.py R02 R01_CROSSWALK A_J_READOUT ACCEPTED_PARTIAL NEW_DIRECTORY`
joins the independently accepted partial report and its guard-accepted
capture-only originals. Setup-unavailable inputs have no numeric verdict
and are indexed separately. The r02-only rows do not inherit an exact
match from a similar LTP name or setup-time TCONF; source-only candidates
retain their original context without being counted as detected.

[inventory]: https://github.com/linux-test-project/ltp/blob/20260529/runtest/syscalls
[gvisor-seek]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_read_write.go#L541-L555
[gvisor-memfd]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1787-L1810
