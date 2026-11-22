# Blind attempt evaluator

Run from the trusted checkout with the approved, matched physical candidate
pair. The evaluator takes only an opaque slot and attempt number, plus the
kernel and ESP. It does not read treatment assignments, implementation
reports or model files, and never writes an accepted-attempt locator.

```sh
python3 -B tools/dev/host_timing_guard.py --budget-seconds 1500 python3 -IB abi/experiment/evaluate_attempt.py --slot "$opaque" --attempt 001 \
  --kernel "$candidate/kernel-x86_64" --esp "$candidate/kernel-x86_64-drive.esp"
```

Add `--with-spec` to capture the existing optional secondary holdout.
`--dry-run` requires a fresh opaque control directory and writes only
under `round4/continuation/evaluator/`, never in a formal slot. Actual
candidate attempts must already exist; any existing evaluation is refused.
The input pair must be the exact immutable pair in that slot/attempt's
durable successful candidate build result and original guard receipt.
Run outside a timing guard: each lane owns its own bounded
`host_timing_guard.py` invocation, receipt and private guest storage.
Use an admitted daytime handoff; the coordinator does not wait for a later
handoff or retry a deferred lane.

The coordinator consumes the existing launcher receipts and reparses raw
outputs using the original app/LTP/spec validators. The two primary strata
still contain exactly 11 LTP and seven app units. The independent 128-case
run is preserved at `evaluation/independent/` with its own physical artifact
and attempt binding. It still runs if a primary capture fails. Neither this
channel nor spec adds a primary unit, changes an existing verdict, or is
scored by this coordinator.

`evaluation/{log,stdout,exit,attempt.json,build-inputs.json}` summarizes
actual evaluation. The protected lane directories retain raw output and
their original guard records. `cases.json` contains an accepted primary
projection and optional valid spec verdicts only. Missing or invalid primary
evidence is unresolved, not candidate failure or permission to retry.
Adjudication and accepted-attempt selection remain separate.

For a live slot the outer guard is already owned by `conduct_slot.py`. A
standalone control requires its own bounded daytime supervisor; never queue
the coordinator on the host. All per-guest guards remain in force.
