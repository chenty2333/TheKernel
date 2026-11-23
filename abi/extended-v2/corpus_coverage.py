"""Join a calibrated extended registry to modeled conditions, not source-site counts."""
from __future__ import annotations

import argparse
import csv
from collections import Counter
import json
from pathlib import Path

from generate import derive, oracle
from calibrate import calibrate
from compare import read_capture, read_registry
from obligations import REVIEWED, condition_row, generated_labels

def join(contracts, registry, bindings):
    baseline = generated_labels(contracts)
    labels = {label: key for key, label in baseline.items()}
    if len(labels) != len(baseline):
        raise ValueError("duplicate baseline label")
    models = {c["id"]: c["errno_model"] for c in contracts}
    for row in bindings:
        label, ids = row["label"], tuple(row["checks"])
        cid = "linux-" + label.split(":")[0]
        checks = {c["id"]: c for c in models[cid]["checks"]}
        selected = [checks[i] for i in ids]
        if label in labels or not (1 <= len(ids) <= 2) or len(set(ids)) != len(ids):
            raise ValueError(f"{label}: duplicate label or invalid check IDs")
        if row["source"] != [c["source"] for c in selected] or row["report_at"] != [
            c.get("report_at",c["source"]) for c in selected
        ] or tuple(k for k in checks if k in ids) != ids:
            raise ValueError(f"{label}: stale source or incorrect report order")
        labels[label] = (cid, ids)
    if labels.keys() != registry.keys() or len(set(labels.values())) != len(labels):
        raise ValueError("require exactly one observation per recorded condition tuple")
    covered = {}
    for label, (cid, ids) in labels.items():
        check = next(c for c in models[cid]["checks"] if c["id"] == ids[0])
        if registry[label].expected_errno != oracle.LINUX_ERRNO[check["errno"]]:
            raise ValueError(f"{label}: registry expectation differs from model")
        covered[cid,ids] = label
    counts = Counter()
    by_contract = []
    for cid, model in models.items():
        old = sum(k[0] == cid and len(k[1]) == 1 for k in baseline)
        singles = 0
        gaps = Counter()
        for check in model["checks"]:
            key = cid,(check["id"],)
            if key in covered:
                singles += 1
            else:
                reason = condition_row(check, None, model.get("result_encoding"),
                                       REVIEWED.get((cid,check["id"])))["reason"]["kind"]
                gaps[reason] += 1
        pairs = sum(k[0] == cid and len(k[1]) == 2 for k in covered)
        conditions = len(model["checks"])
        by_contract.append(dict(contract=cid,scope=model["scope"],conditions=conditions,
                                baseline_singles=old,calibrated_singles=singles,calibrated_pairs=pairs,
                                remaining_not_implemented=gaps["not-implemented"],
                                other_uncovered=conditions-singles-gaps["not-implemented"]))
        counts.update(gaps)
    return by_contract, counts

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("freeze",type=Path)
    p.add_argument("output",type=Path,help="fresh readout directory")
    p.add_argument("--spec",type=Path,default=oracle.ERRNO_SPEC)
    a=p.parse_args()
    cases=read_registry(a.freeze/"registry.json")
    control_lines = [f"ERRNO_CONTROL {name} pass" for name in derive.CONTROL_LABELS]
    for lane,uid in (("linux-root",0),("linux-nobody",65534)):
        d=a.freeze.parent/lane
        if (d/".accepted").read_bytes() != b"completed without a detected overlap\n":
            p.error(f"unaccepted {lane}")
        identity=f"uid={uid} gid={uid} groups={uid}\n"
        if (any((d/name).read_text() != identity for name in ("identity","controls.identity"))
                or (d/"controls.exit").read_text().strip() != "0"
                or (d/"controls.stdout").read_text().splitlines() != [*control_lines, "ERRNO_CONTROLS_COMPLETE"]):
            p.error(f"identity or nominal controls differ in {lane}")
        r=calibrate(cases,read_capture(d/"stdout",int((d/"exit").read_text()),cases),{})
        if (r != json.loads((d/"calibrate.stdout").read_text()) or r["agree"] != len(cases)
                or (d/"calibrate.exit").read_text().strip() != "0"):
            p.error(f"incomplete or inconsistent {lane}")
    rows,gaps=join(oracle.load_contracts(a.spec),cases,json.loads((a.freeze/"bindings.json").read_text()))
    out=a.output
    out.mkdir(mode=0o700,parents=True,exist_ok=False)
    with (out/"by-contract.tsv").open("x") as f:
        w=csv.DictWriter(f,fieldnames=list(rows[0]),delimiter="\t",lineterminator="\n")
        w.writeheader()
        w.writerows(rows)
    summary={"contracts":len(rows),"modeled_conditions":sum(r["conditions"] for r in rows),
             "exercised_native_calls":len({k.split(":")[0] for k in cases}),
             "calibrated_singles":sum(r["calibrated_singles"] for r in rows),
             "calibrated_pairs":sum(r["calibrated_pairs"] for r in rows),
             "inputs":len(cases),"remaining_singles_by_reason":dict(sorted(gaps.items()))}
    (out/"summary.json").write_text(json.dumps(summary,indent=2)+"\n")
    print(json.dumps(summary))

if __name__=="__main__":
    main()
