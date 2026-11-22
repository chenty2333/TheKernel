# Official join (custodian only)

`python3 -I -B abi/experiment/score.py VERDICTS.json` uses the fixed durable
experiment root, not a caller-provided roster root. The submitted record must
exactly match `_assignment/slots.json` and the pre-enrollment
`_assignment/score-inventory.json`; the latter's 18 primary units must match
`_independent-primary/inventory.json`. Statistics are only computed after
validating all ten slot attempts and all frozen primary items.

For each slot, `evaluation/accepted-attempt.json` is the protected selector
`{"run_id":"<slot>","attempt":"NNN"}`. The selected attempt is the latest
numbered physical directory. Any earlier attempt must have an objective
`evaluation/attempt.json` with `status: infrastructure_invalid` and a nonempty
`reason`; an accepted run may never be replaced by a later attempt. The
selected `attempts/NNN/implementation/summary.json` must identify this run
and exact attempt number, and report that the implementation began. Both
the requested and validated thread model/effort/tier, tool schema, and
budgets must match protected `_protocol/settings-continuation.json`. The actual attempt
`implementation/prompt.txt` must match `_protocol/task.txt` byte for byte.
Declare only claims derived from
its parsed per-handler status; positive handlers are scoped claims, not a
blanket inference from prose.

The selected `attempts/NNN/evaluation/` holds the original aggregate
`stdout`, `exit`, `log` and `attempt.json`. Its disposition must match the
submitted evaluation. A definitive candidate build/boot failure is the
only primary-zero special case: the evaluator attributes it in the actual
attempt disposition (same `reason` as the submitted `cause`), with a real
nonzero exit and no case verdicts. Infrastructure or missing evidence is
never a candidate failure.

For a case-evaluated attempt, `build-inputs.json` contains exactly `kernel`
and `esp` paths from the actual evaluator build. Their normalized absolute
parent contains contiguous `<slot>/NNN` components, with the usual kernel
and ESP filenames; this path binding does not require retaining the build
binaries in the paper dataset. Accepted stratum directories `ltp/`,
`apps/`, and, when judged, `spec/` each record the same pair in
`artifact-inputs.json`, exact timing-guard `.accepted` and original
`guard.exit`, plus the actual guest `console.log` and case files. No
symlinked or missing carrier is accepted.

The LTP case parser re-reads all nominal raw invocations from the selected
attempt using protected, write-closed `_evaluators/ltp_score.py`, not a cache
helper. App case files must match the original guest frames byte-for-byte.
The eight intended secondary IDs come from the frozen score inventory, not
from calibration output. If their Linux calibration is missing or invalid,
every attempt's secondary results are `unassessed`, even if target results
were submitted. With a valid Linux baseline, optional secondary verdicts
must cover all eight IDs and agree with independently captured observations
to be reported as valid. Missing target results are `unassessed`; malformed
or unverified target results are `invalid` with a reason. Their raw records
stay in place. Neither a missing/bad Linux calibration nor a missing/bad
target result changes the primary score, p-value, or false-completion gate. A missing
primary unit cannot lower the denominator. A recorded unresolved primary
unit cannot produce a p-value. The synthetic `score()` Python API is not the
official file-based scoring path.

## Second independent endpoint (amended before the first subject)

The original 18-item endpoint and its false-completion gate are unchanged. The
second endpoint is based on 128 hidden ordinary ABI inputs, 16 per public
signature. The bank, seed, generated specimen and reference captures are for the
custodian only. Selection uses no errno contract, TheKernel implementation,
target outcome, or feedback. Freeze the bank before testing either control;
do not tune it, substitute cases, or drop failures using the observed results.

The unit of inference is **one independent reconstruction**, not a syscall
or an input. Its second score is the number of the 128 normalized return
values/errnos that match the real Linux 7.2.3 capture. Descriptor-allocating
success is normalized; byte counts and errnos are not. Any other observations
are descriptive. Each score needs an accepted and complete collection from
the actual selected attempt, with the same bank/specimen as Linux. Missing
inputs, a failed fixture, a missing guest, or an unbootable candidate are not
128 observed mismatches. An unassessed slot leaves this endpoint without a
p-value. It does not change the original endpoint's handling of attributable
build failures.

Use the exact, tie-aware, one-sided 5-versus-5 rank sum on these ten scores
and report its own p-value and nominal p<0.05 test. Do not pool the two
endpoints, use whichever p is smaller, or change the primary decision based on
the second. The eight spec-derived holdouts never enter either comparison.
Run the known-good and deleted-handler controls before enrolling any slot.

Run `python3 -I -B abi/experiment/independent_endpoint.py` separately from
the 18-item scorer. It shares the protected assignments and verifies the
selected participant, model, prompt, limits and build, but does not accept a
submitted aggregate or open any LTP/app/spec verdicts. Thus an unresolved
18-item carrier cannot invalidate independently measured inputs, and a
missing second-endpoint capture cannot block the 18-item decision.

The custodian starts each complete slot with `conduct_slot.py --ordinal N
--attempt M` only after handoff and with two hours left before the 21:58 JST
cleanup margin. No host-side queue is used. A single time guard covers model
implementation, independent build and private judging; each accepted slot must
carry the corresponding whole-run receipt with start/end on the same JST
date and the same daytime slice. A partial run is never resumed next day.

Once every slot is selected, running the primary scorer without a positional
argument reconstructs the submission directly from frozen per-handler self-
reports and evaluator artifacts. Output also reports each implementation's
actual elapsed time, provider counters, and guarded post-implementation
commit count (missing data is null). These fields do not affect the verdict.
