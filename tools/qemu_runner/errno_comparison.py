"""Validate and attribute complete errno observations against the Linux oracle."""

from collections import Counter
from pathlib import Path
import re
from typing import Mapping

from .boot_artifacts import validate_linux_boot
from .runner import RunnerError

BEGIN = re.compile(r"# THEKERNEL_TEST_BEGIN ([1-9][0-9]*) abi-errno-priority timeout_seconds=[1-9][0-9]*")
END = re.compile(r"# THEKERNEL_TEST_END ([1-9][0-9]*) abi-errno-priority result=([01])")
OBSERVATION = re.compile(r"THEKERNEL_ERRNO_OBS ([a-z0-9_]+:[A-Z0-9_]+) expected=([0-9]{1,4}) observed=([0-9]{1,4})")
COMPLETE = "THEKERNEL_ERRNO_COMPLETE"
SUCCESS = "THEKERNEL_ERRNO_PRIORITY_OK"


def observations(path: Path, expected: Mapping[str, int]) -> dict[str, int]:
    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    starts = [(i, m) for i, line in enumerate(lines) if (m := BEGIN.fullmatch(line))]
    ends = [(i, m) for i, line in enumerate(lines) if (m := END.fullmatch(line))]
    if len(starts) != 1 or len(ends) != 1:
        raise RunnerError("no complete, unique errno-priority program interval")
    (start, begin), (end, finish) = starts[0], ends[0]
    if start >= end or begin[1] != finish[1]:
        raise RunnerError("misordered errno-priority program interval")
    if lines.count(COMPLETE) != 1 or not start < lines.index(COMPLETE) < end:
        raise RunnerError("incomplete priority observations")
    complete = lines.index(COMPLETE)

    rows = {}
    for i, line in enumerate(lines):
        if not line.startswith("THEKERNEL_ERRNO_OBS"):
            continue
        match = OBSERVATION.fullmatch(line)
        if not start < i < complete:
            raise RunnerError("priority observation outside its completed interval")
        if not match or match[1] in rows:
            raise RunnerError("malformed or duplicate priority observation")
        if int(match[2]) != expected.get(match[1]):
            raise RunnerError(f"{match[1]}: fixture expectation differs from the errno model")
        actual = int(match[3])
        if actual > 4095:  # x86-64 Linux's MAX_ERRNO, including an observation of success (0)
            raise RunnerError("priority observation is not a native result")
        rows[match[1]] = actual
    if rows.keys() != expected.keys():
        raise RunnerError("priority observation set differs from the registry")

    passed = all(rows[label] == errno for label, errno in expected.items())
    successes = [i for i, line in enumerate(lines) if line == SUCCESS]
    if (finish[2] == "0") != passed or len(successes) != int(passed) or (
        passed and not complete < successes[0] < end
    ):
        raise RunnerError("priority exit or completion contradicts numeric observations")

    case_results = {}
    records = Counter()
    for label, observed in rows.items():
        syscall, marker = label.split(":")
        case = f"priority-{syscall}.raw-differential"
        matches = observed == expected[label]
        case_results[case] = case_results.get(case, True) and matches
        if matches:
            records[f"THEKERNEL_ABI_ASSERT {case} {marker} pass"] += 1
    for case, passed in case_results.items():
        records[f"THEKERNEL_ABI_CASE {case}"] += 1
        records[f"THEKERNEL_ABI_RESULT {case} {'pass' if passed else 'fail'}"] += 1
    if records != Counter(line for line in lines[start + 1:complete] if line.startswith("THEKERNEL_ABI_")):
        raise RunnerError("priority case records contradict numeric observations")
    if any(line.startswith("THEKERNEL_ABI_") for line in lines[complete + 1:end]):
        raise RunnerError("priority case record follows completion")
    return rows


def compare(product: Path, reference: Path, expected: Mapping[str, int]) -> tuple[list[str], list[str]]:
    validate_linux_boot(reference.read_text(encoding="utf-8", errors="replace"), reference)
    oracle, candidate = observations(reference, expected), observations(product, expected)
    kernel_errors, contract_errors = [], []
    for label in sorted(expected):
        linux, actual = oracle[label], candidate[label]
        if expected[label] != linux:
            contract_errors.append(f"{label} expected={expected[label]} linux={linux}")
        if actual != linux:
            kernel_errors.append(f"{label} product={actual} linux={linux}")
    return kernel_errors, contract_errors
