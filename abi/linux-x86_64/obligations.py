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


# These shared helper branches have the same construction prerequisite in
# every caller. Match the *exact cited range plus errno*, not "ENOMEM", a
# substring of a condition, or a guessed failure mode in another provider.
ORIGIN_REQUIREMENTS = {
    ("fs/namei.c:187-189", "ENOMEM"): ("allocation-failure", "The initial filename object must fail to allocate before pathname import."),
    ("fs/namei.c:164-166", "ENOMEM"): ("allocation-failure", "A long filename must reach getname_long and its PATH_MAX allocation must fail; a long input alone does not exercise that failure."),
    ("fs/namei.c:1806-1808", "ENOMEM"): ("allocation-failure", "Lookup must reach d_alloc and fail that dentry allocation."),
    ("fs/file.c:215-242", "ENOMEM"): ("allocation-failure", "FD-table growth must reach and fail a table, array, or bitmap allocation. A process fd limit selects EMFILE instead."),
    ("fs/file_table.c:262-264", "ENOMEM"): ("allocation-failure", "The filp_cache allocation, after file-count admission, must fail."),
    ("fs/file_table.c:407-409", "ENOMEM"): ("allocation-failure", "Pseudo-file creation must fail its pseudo-dentry allocation."),
    ("fs/file_table.c:402-409", "ENOMEM"): ("allocation-failure", "The non-directory pseudo inode must reach a failing pseudo-dentry allocation."),
    ("lib/iov_iter.c:1320-1323", "ENOMEM"): ("allocation-failure", "More than the inline capacity but no more than UIO_MAXIOV segments must reach a failing iovec allocation."),
    ("security/security.c:164-174", "ENOMEM"): ("allocation-failure", "The configured nonempty file-security cache must fail the blob allocation; an arbitrary permission denial is not this condition."),
    ("mm/util.c:221-223", "ENOMEM"): ("allocation-failure", "memdup_user storage allocation must fail before copy; supplying a bad address tests another check."),
    ("mm/util.c:247-250", "ENOMEM"): ("allocation-failure", "vmemdup_user must fail its allocated buffer, not the subsequent user copy."),
    ("fs/xattr.c:797-802", "ENOMEM"): ("allocation-failure", "A nonzero output length requires a failing bounded scratch allocation; excessive length is capped and does not imply failure."),
    ("fs/xattr.c:933-938", "ENOMEM"): ("allocation-failure", "A nonzero attribute-list buffer requires an independently failed allocation."),
    ("fs/select.c:158-171", "ENOMEM"): ("allocation-failure", "Poll must run out of inline entries and fail to allocate the next waiter page; a normal set of ready descriptors cannot force this."),
    ("kernel/auditsc.c:2648-2657", "ENOMEM"): ("allocation-failure", "Active syscall auditing must need sockaddr storage and its allocation must fail."),
    ("net/socket.c:297-301", "ENOMEM"): ("allocation-failure", "A nonempty address copy must encounter a failing audit_sockaddr allocation (kernel/auditsc.c:2652-2656)."),
    ("fs/file_table.c:252-282", "ENFILE"): ("system-resource", "The system-wide file-max check must hold without the privileged exemption; a private RLIMIT_NOFILE fixture tests a different condition."),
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
    elif (prerequisite := ORIGIN_REQUIREMENTS.get((check["source"], check["errno"]))) is not None:
        kind, detail = prerequisite
        reason = {"kind": kind, "source": check["source"], "detail": detail,
                  "scope": "not reproducible by the ordinary deterministic fixture"}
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
