"""Inventory generated conditions and precedence pairs in the standalone errno model."""

import argparse
from collections import Counter
from itertools import combinations
import json

from generate_errno import FIXTURES, LINUX_ERRNO, probe_cases, probe_marker
from linux_errno_spec import load_contracts


# Explicit v7.2.3 source review for selected gaps. The exact source location
# ties the reason to the modeled condition, not to an errno or a keyword.
REVIEWED = {
    ("linux-pkey_alloc", "key_exhaustion"): (
        "hardware-profile", "mm/mprotect.c:1012-1016",
        "The exhaustion mask depends on effective OSPKE (arch/x86/include/asm/pkeys.h:10-17,88-97). "
        "The ordinary generator does not match the hardware profile or distinguish disabled keys from exhaustion.",
    ),
    ("linux-sethostname", "capability"): (
        "privilege-profile", "kernel/sys.c:1424-1425",
        "The capability is checked in the user namespace owning the UTS namespace. "
        "The ordinary generator does not establish matched credentials and an isolated UTS context.",
    ),
    ("linux-eventfd2", "context"): (
        "allocation-failure", "fs/eventfd.c:391-393",
        "This is a specific kernel allocation failure before descriptor allocation. "
        "A per-process descriptor limit exercises a different check; this lane does not inject allocator failures.",
    ),
    ("linux-sched_setaffinity", "cpuset_race"): (
        "controlled-race", "kernel/sched/syscalls.c:1163-1187",
        "This branch needs a concurrent cpuset update between checks. "
        "The ordinary generator does not control that interleaving.",
    ),
}


def generated_labels(contracts):
    """Bind exact condition tuples to the labels emitted by the actual generator."""
    labels, seen = {}, set()
    for name, combos in probe_cases(contracts):
        for combo in combos:
            key = (f"linux-{name}", tuple(check["id"] for check in combo))
            label = f"{name}:{probe_marker(combo)}"
            if key in labels or label in seen:
                raise ValueError(f"ambiguous generated case {label}")
            labels[key] = label
            seen.add(label)
    return labels


def condition_row(check, label, result_encoding, reviewed):
    row = dict(check)
    if reviewed:
        kind, source, detail = reviewed
        if label is not None or source != check["source"]:
            raise ValueError(f"stale blocker for {check['id']}")
        reason = {"kind": kind, "source": source, "detail": detail}
    elif label is not None:
        return {**row, "status": "generated", "label": label}
    elif result_encoding is not None:
        reason = {"kind": "result-encoding", "detail": f"The portable errno fixture does not handle {result_encoding}."}
    else:
        reason = {"kind": "not-implemented", "detail": "No single fixture emitted; feasibility not reviewed here."}
    return {**row, "status": "unbound", "reason": reason}


def incompatibility(earlier, later):
    left, right = earlier.get("fixture"), later.get("fixture")
    if left is None or right is None:
        return None
    if earlier["arg"] == later["arg"]:
        return f"The two bound fixtures overwrite the same argument ({earlier['arg']})."
    if left in FIXTURES[right].conflicts or right in FIXTURES[left].conflicts:
        return f"The generator declares the bound fixtures {left} and {right} incompatible."
    return None


def pair_row(earlier, later, label, unbound):
    row = {"earlier": earlier["id"], "later": later["id"]}
    group = earlier.get("unordered")
    if group is not None and later.get("unordered") == group:
        status, detail = "unordered", f"Model group {group} claims no order; a joint result is observation-only."
    elif LINUX_ERRNO[earlier["errno"]] == LINUX_ERRNO[later["errno"]]:
        status, detail = "same-errno", "The two outcomes have the same numeric errno; errno cannot determine priority."
    elif conflict := incompatibility(earlier, later):
        if label is not None:
            raise ValueError(f"generated incompatible pair {label}")
        status, detail = "incompatible", conflict
    elif label is not None:
        return {**row, "status": "generated", "label": label}
    else:
        return {**row, "status": "no-construction", "detail": "No joint case emitted.",
                "unbound": [check["id"] for check in (earlier, later) if check["id"] in unbound]}
    if label is not None:
        row["label"] = label  # Could be emitted for observation, but not as an order assertion.
    return {**row, "status": status, "detail": detail}


def obligations(contracts, *, reviewed=None):
    """Account for every modeled condition and each pair in model order, not execution."""
    labels = generated_labels(contracts)
    blockers = dict(reviewed or {})
    rows = []
    for contract in contracts:
        ident, model = contract["id"], contract["errno_model"]
        checks, encoding = model["checks"], model.get("result_encoding")
        singles = [condition_row(check, labels.pop((ident, (check["id"],)), None), encoding,
                                 blockers.pop((ident, check["id"]), None)) for check in checks]
        unbound = {row["id"] for row in singles if row["status"] == "unbound"}
        pairs = [pair_row(a, b, labels.pop((ident, (a["id"], b["id"])), None), unbound)
                 for a, b in combinations(checks, 2)]
        rows.append({"contract": ident, "scope": model["scope"], "source": model["source"],
                     "conditions": singles, "pairs": pairs})
    if blockers:
        raise ValueError(f"stale blocker references unknown condition {next(iter(blockers))}")
    if labels:
        raise ValueError(f"generated label has no matching condition or pair: {next(iter(labels.values()))}")
    return rows


def summary(rows):
    singles = Counter(r["status"] for row in rows for r in row["conditions"])
    pairs = Counter(r["status"] for row in rows for r in row["pairs"])
    reasons = Counter(r["reason"]["kind"] for row in rows for r in row["conditions"] if r["status"] == "unbound")
    return {"condition_statuses": dict(sorted(singles.items())), "unbound_reasons": dict(sorted(reasons.items())),
            "pair_statuses": dict(sorted(pairs.items()))}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--contract", action="append", help="filter by exact contract id; repeatable")
    parser.add_argument("--summary", action="store_true", help="print status counts instead of rows")
    args = parser.parse_args()
    try:
        rows = obligations(load_contracts(), reviewed=REVIEWED)
        if args.contract:
            selected = set(args.contract)
            if unknown := selected - {row["contract"] for row in rows}:
                raise ValueError(f"unknown contract(s): {', '.join(sorted(unknown))}")
            rows = [row for row in rows if row["contract"] in selected]
    except (OSError, ValueError) as error:
        parser.exit(2, f"generation obligations: {error}\n")
    print(json.dumps(summary(rows) if args.summary else rows, indent=2))


if __name__ == "__main__":
    main()
