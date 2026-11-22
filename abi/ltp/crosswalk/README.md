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

[inventory]: https://github.com/linux-test-project/ltp/blob/20260529/runtest/syscalls
[gvisor-seek]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_read_write.go#L541-L555
[gvisor-memfd]: https://github.com/gvisor/gvisor/blob/release-20261116.0/pkg/sentry/syscalls/linux/sys_file.go#L1787-L1810
