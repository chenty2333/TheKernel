# Blind attempt evaluator

Run from the trusted checkout with the approved, matched physical candidate
pair. The evaluator takes only an opaque slot and attempt number, plus the
kernel and ESP. It does not read treatment assignments, implementation
reports or model files, and never writes an accepted-attempt locator.

```sh
python3 -B abi/experiment/evaluate_attempt.py --slot "$opaque" --attempt 001 \
  --kernel "$candidate/kernel-x86_64" --esp "$candidate/kernel-x86_64-drive.esp"
```

Add `--with-spec` to capture the existing optional secondary holdout.
`--dry-run` requires a fresh opaque control directory and writes only
under `round4/continuation/evaluator/`, never in a formal slot. Actual
candidate attempts must already exist; any existing evaluation is refused.
Run outside a timing guard: each existing lane owns its own
`host_timing_guard.py --wait`, receipt and private guest storage.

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
