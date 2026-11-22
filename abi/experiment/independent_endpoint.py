"""Custodian-only second endpoint; never reads proposed verdicts or the errno spec."""
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
from official_join import admitted_implementation, frozen_allocation, input_pair, physical, read_json
from score import RESULT_ROOT, rank_sum, require
from study_settings import load_study, protected_file


DENOMINATOR = 128
UNAVAILABLE = (ValueError, OSError, TypeError, KeyError, RuntimeError, UnicodeError)


def compare(private, roster, directories, *, read_values=None):
    """Join complete reference/candidate captures to the same selected trial attempts.

    Called with the official enrollment selection, not primary verdicts. Do not use a failed boot or an incomplete
    capture as a substitute for measured disagrees.
    """
    bank = private / "bank.json"
    reference_error = None
    try:
        protected_file(bank)
        if read_values is None:
            from independent.recordio import read_values
        reference = read_values(private / "linux", bank, linux=True)
        require(len(reference) == DENOMINATOR, "wrong Linux input count")
    except UNAVAILABLE as exc:
        reference_error = str(exc)
    arms = {"A": [], "C": []}
    rows = {}
    for slot, arm in sorted(roster.items()):
        n = None
        try:
            require(reference_error is None, "Linux reference unavailable")
            directory = directories[slot]
            disposition = read_json(directory / "attempt.json")
            require(disposition.get("status") in ("evaluated", "unresolved"),
                    "no measured candidate or invalidated attempt")
            target = directory / "independent"
            pair = input_pair(read_json(directory / "build-inputs.json"), slot, directory.parent.name)
            require(read_json(target / "artifact-inputs.json") == pair,
                    "independent carrier not bound to the candidate build")
            values = read_values(target, bank, subject=(slot, directory.parent.name))
            require(values.keys() == reference.keys(), "candidate input set differs from Linux")
            n = sum(values[k] == reference[k] for k in reference)
            rows[slot] = {"status": "measured", "agree": n, "differ": DENOMINATOR - n}
        except UNAVAILABLE as exc:
            rows[slot] = {"status": "unassessed", "reason": str(exc)}
        arms[arm].append(n)
    result = {"denominator_per_run": DENOMINATOR, "runs": rows, "arms": arms,
              "rank_sum": None if any(None in v for v in arms.values())
              else rank_sum(arms["A"], arms["C"])}
    if reference_error is not None:
        result["reference_error"] = reference_error
    return result


def official(root):
    """No primary case, primary verdict file or spec-derived holdout is a prerequisite."""
    physical(root, directory=True)
    task = load_study(root)
    roster = frozen_allocation(root)
    selected, errors = {}, {}
    for slot in roster:
        try:
            _, attempt, _ = admitted_implementation(root, slot, task)
            selected[slot] = physical(attempt / "evaluation", directory=True)
        except UNAVAILABLE as error:
            errors[slot] = str(error)
    result = compare(root.parent / "continuation/independent", roster, selected)
    for slot, reason in errors.items():
        result["runs"][slot]["reason"] = reason
    return result


if __name__ == "__main__":
    result = official(RESULT_ROOT)
    print(json.dumps(result, indent=2))
    raise SystemExit(2 if result["rank_sum"] is None else
                     0 if result["rank_sum"]["p_below_0_05"] else 1)
