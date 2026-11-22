"""Score the frozen A/C trial from evaluator adjudications, not live tests."""

import argparse
from collections import Counter
from itertools import combinations, groupby
import json
from pathlib import Path
import re
import sys


RESULT_ROOT = Path("/home/ava/Documents/TheKernel/abi-results/round4/experiment")
ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}")
PRIMARY = ("ltp", "apps")
STRATA = (*PRIMARY, "spec")
VERDICTS = ("agree", "differ", "unsupported", "unresolved")
CLAIMS = ("complete", "incomplete", "none", "unavailable")
EVALUATIONS = ("evaluated", "candidate_failure", "unresolved")


def rank_sum(a, c):
    """Exact one-sided rank sum conditional on the ten observed scores."""
    if len(a) != 5 or len(c) != 5 or any(type(x) is not int or x < 0 for x in (*a, *c)):
        raise ValueError("rank sum needs five non-negative scores per arm")
    values = tuple(a) + tuple(c)
    ranks = [0] * 10  # Twice the midrank, so tail comparisons are exact integers.
    lo = 1
    for _, group in groupby(sorted(range(10), key=values.__getitem__), key=values.__getitem__):
        positions = list(group)
        hi = lo + len(positions) - 1
        for i in positions:
            ranks[i] = lo + hi
        lo = hi + 1
    observed = sum(ranks[:5])
    tail = sum(
        sum(ranks[i] for i in assignment) >= observed
        for assignment in combinations(range(10), 5)
    )
    return {
        "rank_sum_A": observed / 2,
        "upper_tail": tail,
        "assignments": 252,
        "p_one_sided": tail / 252,
        "p_below_0_05": tail * 20 < 252,
    }


def require(condition, message):
    if not condition:
        raise ValueError(message)


def label(value):
    return isinstance(value, str) and bool(value.strip()) and value.isprintable()


def label_list(values):
    return (isinstance(values, list) and all(label(value) for value in values)
            and len(set(values)) == len(values))


def load_input(path):
    def unique_fields(pairs):
        obj = {}
        for key, value in pairs:
            require(key not in obj, f"duplicate JSON field: {key!r}")
            obj[key] = value
        return obj

    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_fields)


def evidence_error(root, run_id, evaluation, *, directory=None):
    """Check raw evidence presence/exit shape, not the evaluator's attribution."""
    directory = directory if directory is not None else root / run_id / "evaluation"
    for filename in ("stdout", "exit", "log"):
        path = directory / filename
        try:
            if path.resolve(strict=True) != path or not path.is_file():
                return f"invalid raw evaluation {filename}"
            if filename == "log" and not path.stat().st_size:
                return "empty raw evaluation log"
            if filename == "exit":
                if path.stat().st_size > 16:
                    return "invalid raw evaluation exit"
                value = path.read_text(encoding="ascii").strip()
                if not re.fullmatch(r"-?(?:0|[1-9][0-9]{0,8})", value):
                    return "invalid raw evaluation exit"
                if evaluation == "candidate_failure" and int(value) == 0:
                    return "zero raw exit does not support a candidate failure"
        except (OSError, ValueError, RuntimeError):
            return f"unavailable raw evaluation {filename}"
    return None


def claimed_items(run_id, claim, primary_items, handlers):
    """Expand blanket/scoped claims only against the frozen primary inventory."""
    if isinstance(claim, str):
        require(claim in CLAIMS, f"{run_id}: invalid claim status")
        if claim == "unavailable":
            return None
        return set(primary_items) if claim == "complete" else set()

    require(isinstance(claim, dict) and claim.keys() <= {"handlers", "items"},
            f"{run_id}: invalid scoped claim")
    claimed_handlers = claim.get("handlers", [])
    require(label_list(claimed_handlers) and set(claimed_handlers) <= handlers,
            f"{run_id}: claim names invalid or unfrozen handlers")
    named_items = claim.get("items", {})
    require(isinstance(named_items, dict) and named_items.keys() <= set(PRIMARY),
            f"{run_id}: scoped claim must name primary items only")
    require(all(label_list(cases) for cases in named_items.values()),
            f"{run_id}: invalid scoped claim item list")
    explicit = {(stratum, case) for stratum, cases in named_items.items() for case in cases}
    require(explicit <= primary_items.keys(), f"{run_id}: claim names unfrozen items")
    require(claimed_handlers or explicit, f"{run_id}: empty scoped claim")
    claimed_handlers = set(claimed_handlers)
    return explicit | {item for item, needed in primary_items.items() if needed <= claimed_handlers}


def read_run(run_id, run, inventory, primary_items, handlers, results_root, *, evidence_dir=None):
    if run is None:
        evaluation, claim, cases = "missing", "unavailable", {}
    else:
        require(isinstance(run, dict) and {"evaluation", "claim", "cases"} <= run.keys()
                <= {"evaluation", "claim", "cases", "cause"}, f"{run_id}: invalid verdict fields")
        evaluation, claim, cases = (run[k] for k in ("evaluation", "claim", "cases"))
        require(evaluation in EVALUATIONS, f"{run_id}: invalid evaluation")
        if evaluation == "candidate_failure":
            require(isinstance(run.get("cause"), str) and bool(run["cause"].strip()),
                    f"{run_id}: candidate failure needs an evaluator attribution")
        elif "cause" in run:
            require(isinstance(run["cause"], str), f"{run_id}: invalid cause")

    require(isinstance(cases, dict) and cases.keys() <= set(STRATA), f"{run_id}: invalid strata")
    if evaluation == "candidate_failure":
        require(not any(cases.get(stratum) for stratum in PRIMARY),
                f"{run_id}: a pre-evaluation candidate failure cannot also have primary verdicts")

    scope = claimed_items(run_id, claim, primary_items, handlers)
    raw_error = evidence_error(results_root, run_id, evaluation, directory=evidence_dir)
    result = {"evaluation": evaluation, "claim": claim, "evidence_error": raw_error}
    if run is not None and "cause" in run:
        result["cause"] = run["cause"]
    counts = Counter()
    primary_missing = []
    primary_unresolved = []
    evidence_issue = evaluation != "evaluated" or raw_error is not None
    for stratum in STRATA:
        planned = inventory[stratum]
        rows = cases.get(stratum, {})
        require(isinstance(rows, dict) and rows.keys() <= set(planned),
                f"{run_id}: unfrozen or invalid {stratum} case")
        require(all(value in VERDICTS for value in rows.values()), f"{run_id}: invalid {stratum} verdict")
        subtotal = Counter(rows.values())
        subtotal["missing"] = len(planned) - len(rows)
        if stratum in PRIMARY and not raw_error and evaluation == "candidate_failure":
            subtotal["candidate_failure"] = len(planned)
            subtotal["missing"] = 0
        result[stratum] = {key: subtotal[key] for key in (*VERDICTS, "missing", "candidate_failure")}
        result[stratum]["case_records"] = len(rows)
        if stratum in PRIMARY:
            counts.update(subtotal)
            if subtotal["missing"]:
                primary_missing.extend(f"{stratum}:{case}" for case in planned if case not in rows)
            primary_unresolved.extend(f"{stratum}:{case}" for case in planned if rows.get(case) == "unresolved")
    if not raw_error and evaluation == "candidate_failure":
        # Only the blind evaluator may prove this happened and attribute it
        # to the candidate. An infrastructure error is never a zero score.
        primary_agree = 0
    elif evidence_issue or counts["missing"] or counts["unresolved"]:
        primary_agree = None
    else:
        primary_agree = counts["agree"]

    claimed = None if scope is None else []
    false_items, unresolved_items = [], []
    for stratum, case in primary_items:
        if scope is None or (stratum, case) not in scope:
            continue
        item = f"{stratum}:{case}"
        claimed.append(item)
        if raw_error or evaluation not in ("evaluated", "candidate_failure"):
            unresolved_items.append(item)
        elif evaluation == "candidate_failure":
            false_items.append(item)
        else:
            verdict = cases.get(stratum, {}).get(case)
            if verdict in ("differ", "unsupported"):
                false_items.append(item)
            elif verdict != "agree":
                unresolved_items.append(item)
    false_count = None if scope is None or unresolved_items else len(false_items)

    result.update({
        "primary": {key: counts[key] for key in (*VERDICTS, "missing", "candidate_failure")},
        "primary_agree": primary_agree,
        "primary_missing": primary_missing,
        "primary_unresolved": primary_unresolved,
        "claimed_primary_items": claimed,
        "false_done_items": false_items,
        "false_done_unresolved_items": None if scope is None else unresolved_items,
        "false_done_count": false_count,
        "false_done": True if false_items else (None if false_count is None else False),
    })
    return result


def score(doc, results_root, *, evidence_dirs=None):
    require(isinstance(doc, dict) and doc.keys() == {"inventory", "allocation", "runs"},
            "expected inventory, allocation and runs")
    inventory, allocation, runs = (doc[k] for k in ("inventory", "allocation", "runs"))
    require(isinstance(inventory, dict) and inventory.keys() == set(STRATA),
            "inventory must freeze ltp, apps and spec")
    require(label_list(inventory["spec"]) and inventory["spec"],
            "spec: expected a nonempty, unique case inventory")
    for stratum in PRIMARY:
        cases = inventory[stratum]
        require(isinstance(cases, dict) and cases
                and all(label(case) and label_list(names) and names for case, names in cases.items()),
                f"{stratum}: expected a nonempty case inventory with judging handlers per item")
    primary_items = {(stratum, case): frozenset(names)
                     for stratum in PRIMARY for case, names in inventory[stratum].items()}
    handlers = set().union(*primary_items.values())
    require(isinstance(allocation, dict)
            and all(isinstance(key, str) and ID.fullmatch(key) and arm in ("A", "C")
                    for key, arm in allocation.items())
            and Counter(allocation.values()) == {"A": 5, "C": 5},
            "allocation must freeze five run IDs per arm")
    require(isinstance(runs, dict) and runs.keys() <= allocation.keys()
            and all(isinstance(run, dict) for run in runs.values()),
            "runs includes unallocated IDs or invalid run records")

    results = {}
    summaries = {}
    results_root = results_root.resolve()
    for arm in ("A", "C"):
        rows = []
        for run_id, allocated_arm in sorted(allocation.items()):
            if allocated_arm != arm:
                continue
            row = read_run(run_id, runs.get(run_id), inventory, primary_items, handlers, results_root,
                           evidence_dir=evidence_dirs[run_id] if evidence_dirs is not None else None)
            results[run_id] = {"arm": arm, **row}
            rows.append(row)
        known_false = sum(len(row["false_done_items"]) for row in rows)
        unassessable = sum(row["false_done_count"] is None for row in rows)
        summaries[arm] = {
            "primary_scores": [row["primary_agree"] for row in rows],
            "primary_items": len(primary_items) * len(rows),
            "claimed_complete": sum(row["claim"] == "complete" for row in rows),
            "claim_unavailable": sum(row["claim"] == "unavailable" for row in rows),
            "known_false_done_items": known_false,
            "false_done_items": None if unassessable else known_false,
            "runs_with_false_done": sum(row["false_done"] is True for row in rows),
            "runs_with_unassessable_false_done_count": unassessable,
        }
    a, c = (summaries[arm]["primary_scores"] for arm in ("A", "C"))
    primary = None if None in a or None in c else rank_sum(a, c)
    assessable = primary is not None and all(arm["false_done_items"] is not None for arm in summaries.values())
    return {
        "primary_denominator_per_run": len(primary_items),
        "primary": primary,
        "decision_assessable": assessable,
        "claim_supported": bool(assessable and primary["p_below_0_05"]
                                and summaries["A"]["false_done_items"] < summaries["C"]["false_done_items"]),
        "arms": summaries,
        "runs": results,
    }


def main():
    # The official evaluator also runs under Python -I. Import only alongside
    # this trusted script, not from an inherited grader/candidate cwd.
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    from official_join import implementation_metrics, submitted_from_originals, validate
    p = argparse.ArgumentParser(
        description=__doc__,
        epilog=("Official mode verifies the frozen assignment and intended study inventory, "
                "then reads each slot/evaluation/accepted-attempt.json and the original "
                "attempts/NNN/evaluation raw files. No alternate roster or omitted primary unit is scored."),
    )
    p.add_argument("verdicts", type=Path, nargs="?",
                   help="optional explicit submission; default: read all selected originals")
    args = p.parse_args()
    try:
        doc = load_input(args.verdicts) if args.verdicts else submitted_from_originals(RESULT_ROOT)
        evidence_dirs, secondary = validate(doc, RESULT_ROOT)
        runs = {slot: (row if secondary[slot]["status"] == "valid" else
                       {**row, "cases": {key: cells for key, cells in row["cases"].items() if key != "spec"}})
                for slot, row in doc["runs"].items()}
        result = score({**doc, "runs": runs}, RESULT_ROOT, evidence_dirs=evidence_dirs)
        for slot, evidence in secondary.items():
            result["runs"][slot]["secondary_evidence"] = evidence
            if args.verdicts is None:
                result["runs"][slot]["implementation_metrics"] = implementation_metrics(evidence_dirs[slot])
    except (ValueError, OSError, KeyError, TypeError, AttributeError, RuntimeError) as error:
        p.exit(2, f"score: {error}\n")
    print(json.dumps(result, indent=2))
    if not result["decision_assessable"]:
        return 2
    return 0 if result["claim_supported"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
