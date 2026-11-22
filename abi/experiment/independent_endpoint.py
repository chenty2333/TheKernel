"""Custodian-only second endpoint; never reads proposed verdicts or the errno spec."""
from official_join import input_pair, read_json
from score import rank_sum, require
from study_settings import protected_file


DENOMINATOR = 128
UNAVAILABLE = (ValueError, OSError, TypeError, KeyError, RuntimeError, UnicodeError)


def compare(private, roster, submissions, directories, *, read_values=None):
    """Join complete reference/candidate captures to the same selected trial attempts.

    Called only after official_join.validate checks the ten slots, interventions,
    dispositions and build identities. Do not use a failed boot or an incomplete
    capture as a substitute for measured disagrees.
    """
    bank = private / "bank.json"
    reference_error = None
    try:
        protected_file(bank)
        if read_values is None:
            from independent.recordio import read_values
        reference = read_values(private / "linux", bank)
        require(len(reference) == DENOMINATOR, "wrong Linux input count")
    except UNAVAILABLE as exc:
        reference_error = str(exc)
    arms = {"A": [], "C": []}
    rows = {}
    for slot, arm in sorted(roster.items()):
        n = None
        try:
            require(reference_error is None, "Linux reference unavailable")
            require(submissions[slot]["evaluation"] == "evaluated", "candidate not measured")
            directory = directories[slot]
            target = directory / "independent"
            pair = input_pair(read_json(directory / "build-inputs.json"), slot, directory.parent.name)
            require(read_json(target / "artifact-inputs.json") == pair,
                    "independent carrier not bound to the candidate build")
            values = read_values(target, bank)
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
