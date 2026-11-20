"""Attribute completed priority observations against the pinned Linux guest."""
from pathlib import Path
import re

from .boot_artifacts import validate_linux_boot
from .runner import RunnerError


def observations(path: Path, labels: set[str]) -> dict[str, tuple[int, int]]:
    text = path.read_text(errors="replace").splitlines()
    start = [i for i, line in enumerate(text) if re.fullmatch(
        r"# THEKERNEL_TEST_BEGIN [1-9]\d* abi-errno-priority timeout_seconds=[1-9]\d*", line)]
    end = [i for i, line in enumerate(text) if re.fullmatch(
        r"# THEKERNEL_TEST_END [1-9]\d* abi-errno-priority result=[01]", line)]
    if len(start) != 1 or len(end) != 1 or text[start[0]].split()[2] != text[end[0]].split()[2]:
        raise RunnerError("no complete, unique errno-priority program interval")
    lines = text[start[0]+1:end[0]]
    if lines.count("THEKERNEL_ERRNO_COMPLETE") != 1:
        raise RunnerError("incomplete priority observations")
    rows = {}
    for line in lines[:lines.index("THEKERNEL_ERRNO_COMPLETE")]:
        if not line.startswith("THEKERNEL_ERRNO_OBS"):
            continue
        m = re.fullmatch(r"THEKERNEL_ERRNO_OBS ([a-z0-9_]+:[A-Z0-9_]+) expected=(\d+) observed=(\d+)", line)
        if not m or m[1] in rows:
            raise RunnerError("malformed or duplicate priority observation")
        rows[m[1]] = int(m[2]), int(m[3])
    if rows.keys() != labels:
        raise RunnerError("priority observation set differs from the registry")
    return rows


def compare(product, reference, labels):
    validate_linux_boot(reference.read_text(errors="replace"), reference)
    oracle, candidate = observations(reference, labels), observations(product, labels)
    kernel_errors, contract_errors = [], []
    for label in sorted(labels):
        expected, linux = oracle[label]
        schema, actual = candidate[label]
        if expected != schema:
            raise RunnerError(f"{label}: guests disagree on fixture expectation")
        if expected != linux:
            contract_errors.append(f"{label} expected={expected} linux={linux}")
        if actual != linux:
            kernel_errors.append(f"{label} product={actual} linux={linux}")
    return kernel_errors, contract_errors
