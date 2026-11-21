"""Compare two complete, bare x86_64 Linux errno fixture captures."""

import argparse
from collections import Counter
from dataclasses import dataclass, field
import json
from pathlib import Path
import re
import sys


LABEL = r"[a-z][a-z0-9_]*:[A-Z0-9_]+"
PROFILE = re.compile(r"[a-z0-9][a-z0-9_-]*")
OBS = re.compile(rf"ERRNO_OBS ({LABEL}) rc=(-1|0|[1-9][0-9]{{0,18}}) errno=(0|[1-9][0-9]{{0,3}})")
SETUP = re.compile(rf"ERRNO_SETUP_ERROR ({LABEL})")
COMPLETE = "ERRNO_COMPLETE"
LINUX_ENOSYS = 38  # Do not use the comparator host's errno table.
MAX_ERRNO = 4095


@dataclass(frozen=True)
class Absence:
    errno: int
    reason: str


@dataclass(frozen=True)
class Case:
    expected_errno: int | None
    unsupported: dict[str, Absence] = field(default_factory=dict)
    unscored: str | None = None

    def absence(self, profile, observed_errno):
        declaration = self.unsupported.get(profile)
        if declaration is not None and observed_errno == declaration.errno:
            return declaration.reason
        return None


@dataclass(frozen=True)
class Observation:
    rc: int
    errno: int


def unique_pairs(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError(f"duplicate JSON key {key!r}")
        obj[key] = value
    return obj


def reason(value):
    return isinstance(value, str) and bool(value.strip()) and value.isprintable()


def read_registry(path):
    doc = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_pairs)
    if not isinstance(doc, dict) or doc.keys() != {"cases"} or not isinstance(doc["cases"], list) or not doc["cases"]:
        raise ValueError("expected a nonempty cases list")
    cases = {}
    for row in doc["cases"]:
        if not isinstance(row, dict) or not {"label", "expected_errno"} <= row.keys() <= {
            "label", "expected_errno", "unsupported", "unscored", "reference_enosys"
        }:
            raise ValueError("invalid case fields")
        label, expected = row["label"], row["expected_errno"]
        if not isinstance(label, str) or not re.fullmatch(LABEL, label) or label in cases:
            raise ValueError(f"invalid or duplicate case label {label!r}")
        unsupported, unscored = row.get("unsupported", {}), row.get("unscored")
        if not isinstance(unsupported, dict) or any(
            not PROFILE.fullmatch(profile) or not reason(detail) for profile, detail in unsupported.items()
        ):
            raise ValueError(f"{label}: invalid documented unsupported profiles")
        # ENOSYS can be the genuine Linux oracle result for an NI entry or
        # a disabled feature. Preserve the requirement for explicit rationale.
        if (expected == LINUX_ENOSYS) != ("reference_enosys" in row) or (
            "reference_enosys" in row and (not reason(row["reference_enosys"]) or unsupported)
        ):
            raise ValueError(f"{label}: reference ENOSYS needs an explicit Linux condition, not a target exclusion")
        if "unscored" in row:
            if expected is not None or unsupported or not reason(unscored):
                raise ValueError(f"{label}: unscored needs a reason and null expected_errno, without unsupported profiles")
        elif type(expected) is not int or not 0 <= expected <= MAX_ERRNO:
            raise ValueError(f"{label}: expected a supported Linux errno (or zero)")
        cases[label] = Case(expected, {p: Absence(LINUX_ENOSYS, why) for p, why in unsupported.items()}, unscored)
    return cases


def attach_release_profile(cases, path, selected):
    """Add declarations about a named target, without changing Linux expectations."""
    doc = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_pairs)
    if (not isinstance(doc, dict) or set(doc) != {"profile", "unsupported"}
            or not selected or doc["profile"] != selected or not PROFILE.fullmatch(selected)
            or not isinstance(doc["unsupported"], dict) or not doc["unsupported"]):
        raise ValueError("expected a release description matching the selected target profile")
    declared = {}
    for syscall, details in doc["unsupported"].items():
        if (not re.fullmatch(r"[a-z][a-z0-9_]*", syscall) or not isinstance(details, dict)
                or not {"reason", "source"} <= details.keys() <= {"reason", "source", "constant_errno"}
                or not reason(details["reason"]) or not reason(details["source"])):
            raise ValueError(f"{syscall}: invalid unsupported syscall declaration")
        code = details.get("constant_errno", LINUX_ENOSYS)
        if type(code) is not int or not 1 <= code <= MAX_ERRNO:
            raise ValueError(f"{syscall}: the documented stub must return a single positive errno")
        declared[syscall] = Absence(code, f'{details["reason"]} ({details["source"]})')
    result, used = {}, set()
    for label, case in cases.items():
        name = label.split(":", 1)[0]
        if name not in declared or case.unscored is not None or case.expected_errno == LINUX_ENOSYS:
            result[label] = case
            continue
        used.add(name)
        if selected in case.unsupported:
            raise ValueError(f"{label}: conflicting unsupported declarations")
        result[label] = Case(case.expected_errno, {**case.unsupported, selected: declared[name]})
    if used != set(declared):
        raise ValueError(f"unsupported declaration has no scored cases: {sorted(set(declared) - used)}")
    return result


def read_capture(path, status, cases):
    raw = path.read_bytes()
    if raw and not raw.endswith(b"\n"):
        raise ValueError("protocol-failure: unterminated line")
    try:
        lines = raw.decode("ascii").split("\n")[:-1]
    except UnicodeDecodeError as error:
        raise ValueError("protocol-failure: non-ASCII capture") from error
    rows = {}
    labels = tuple(cases)
    for index, line in enumerate(lines):
        if line == COMPLETE:
            if index != len(lines) - 1:
                raise ValueError("protocol-failure: data after completion")
            if status != 0:
                raise ValueError(f"process-exit: fixture ended with status {status} despite completion")
            if len(rows) != len(labels):
                raise ValueError(f"missing-observations: completion before {labels[len(rows)]}")
            return rows
        if setup := SETUP.fullmatch(line):
            # A failing fixture may stop immediately before or after observing its case.
            adjacent = labels[max(0, len(rows) - 1):len(rows) + 1]
            if setup[1] not in adjacent or index != len(lines) - 1 or status == 0:
                raise ValueError("protocol-failure: inconsistent setup-failure record")
            raise ValueError(f"setup-failure: {setup[1]} (status {status}); check fixture stderr")
        match = OBS.fullmatch(line)
        if not match:
            raise ValueError(f"protocol-failure: malformed record at line {index + 1}")
        label, rc, error = match[1], int(match[2]), int(match[3])
        if label not in cases or label in rows:
            raise ValueError(f"protocol-failure: unknown or duplicate observation {label}")
        if label != labels[len(rows)]:
            raise ValueError(f"protocol-failure: expected {labels[len(rows)]} before {label}")
        if rc > 2**63 - 1 or error > MAX_ERRNO or (rc == -1) != (error != 0):
            raise ValueError(f"protocol-failure: inconsistent native result for {label}")
        rows[label] = Observation(rc, error)
    if status != 0:
        raise ValueError(f"process-exit: fixture ended with status {status} without completion")
    missing = f" starting at {labels[len(rows)]}" if len(rows) != len(labels) else ""
    raise ValueError(f"missing-observations: no completion ({len(rows)}/{len(labels)} records{missing})")


def report(cases, linux, target, profile):
    counts = Counter()
    for label, case in cases.items():
        oracle, actual = linux[label], target[label]
        numbers = (f"linux_rc={oracle.rc} linux_errno={oracle.errno} "
                   f"target_rc={actual.rc} target_errno={actual.errno}")
        if case.unscored is not None:
            counts["unscored"] += 1
            print(f"unscored {label} {numbers}: {case.unscored}")
        elif oracle.errno != case.expected_errno:
            counts["linux_calibration_disagreement"] += 1
            print(f"linux-calibration-disagreement {label} expected_errno={case.expected_errno} "
                  f"linux_rc={oracle.rc} linux_errno={oracle.errno}")
            if oracle.errno != actual.errno:
                counts["uncalibrated_difference"] += 1
                print(f"uncalibrated-difference {label} {numbers}")
        elif oracle.errno == actual.errno:
            counts["scored_match"] += 1
        elif why := case.absence(profile, actual.errno):
            counts["documented_unsupported"] += 1
            print(f"documented-unsupported {label} {numbers} profile={profile}: {why}")
        else:
            counts["target_difference"] += 1
            kind = "target-unexpected-enosys" if actual.errno == LINUX_ENOSYS else "target-difference"
            print(f"{kind} {label} {numbers}")
    keys = ("scored_match", "linux_calibration_disagreement", "target_difference", "uncalibrated_difference",
            "documented_unsupported", "unscored")
    print(f"observations={len(cases)} " + " ".join(f"{key}={counts[key]}" for key in keys))
    if counts["linux_calibration_disagreement"] or counts["target_difference"]:
        return 1
    if counts["documented_unsupported"] or counts["unscored"]:
        return 3
    return 0


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--registry", type=Path, required=True, help="JSON expectations generated with the fixture")
    parser.add_argument("--linux-exit", type=int, required=True, help="captured Linux process exit status")
    parser.add_argument("--target-exit", type=int, required=True, help="captured target process exit status")
    parser.add_argument("--target-profile", help="verified target release/profile")
    parser.add_argument("--profile-file", type=Path,
                        help="optional independent, source-backed release declarations (never Linux expectations)")
    parser.add_argument("linux", type=Path, help="Linux fixture stdout")
    parser.add_argument("target", type=Path, help="target fixture stdout")
    args = parser.parse_args(argv)
    try:
        cases = read_registry(args.registry)
        if args.profile_file:
            cases = attach_release_profile(cases, args.profile_file, args.target_profile)
        if args.target_profile is not None and not any(args.target_profile in case.unsupported for case in cases.values()):
            raise ValueError(f"unknown target profile {args.target_profile!r}")
    except (OSError, ValueError) as error:
        print(f"registry: {error}", file=sys.stderr)
        return 2
    captures = {}
    for side, path, status in (("linux", args.linux, args.linux_exit), ("target", args.target, args.target_exit)):
        try:
            if not 0 <= status <= 255:
                raise ValueError(f"invalid shell exit status {status}")
            captures[side] = read_capture(path, status, cases)
        except OSError as error:
            print(f"{side} capture-error: {error}", file=sys.stderr)
        except ValueError as error:
            print(f"{side} {error}", file=sys.stderr)
    if len(captures) != 2:
        return 2
    return report(cases, captures["linux"], captures["target"], args.target_profile)


if __name__ == "__main__":
    sys.exit(main())
