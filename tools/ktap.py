"""Parse and validate the guest KTAP transcript for product and DUT runs."""

from __future__ import annotations

import re

COMPLETION_MARKER = "# THEKERNEL_SYSTEM_TEST_COMPLETE"

TEST_LINE = re.compile(r"^ok\s+([1-9][0-9]*)\b", re.IGNORECASE)
FAIL_LINE = re.compile(r"^not\s+ok\b", re.IGNORECASE)
PLAN_LINE = re.compile(r"^1\.\.([1-9][0-9]*)\s*$")
SKIP_LINE = re.compile(r"^ok\s+[1-9][0-9]*\b.*\s#\s*SKIP(?:\s|$)", re.IGNORECASE)


class KtapError(ValueError):
    """A KTAP transcript violates a gate."""


def validate_ktap_log(text: str, *, allow_skip: bool = False) -> None:
    """Preview runs may skip a case but must still satisfy the whole plan."""
    plan = None
    records = []
    version = complete = suite_failed = False
    skipped = None
    for raw in text.splitlines():
        line = raw.strip()
        # PID 1 suppresses the success marker on failure. Name the failing
        # case even when the runner has already reported an early VM exit.
        if FAIL_LINE.match(line):
            raise KtapError(f"failing KTAP result: {line}")
        if line == "KTAP version 1":
            version = True
        elif raw == COMPLETION_MARKER:
            complete = True
        elif "KTAP suite failed" in line:
            suite_failed = True
        elif match := PLAN_LINE.match(line):
            if plan is not None:
                raise KtapError("serial output must contain exactly one KTAP plan")
            plan = int(match.group(1))
        elif match := TEST_LINE.match(line):
            records.append(int(match.group(1)))
            if skipped is None and SKIP_LINE.match(line):
                skipped = line

    if not version:
        raise KtapError("serial output does not contain KTAP version 1")
    if suite_failed:
        raise KtapError("serial output reports a KTAP suite failure")
    if skipped and not allow_skip:
        raise KtapError(f"KTAP SKIP result: {skipped}")
    if plan is None:
        raise KtapError("serial output must contain exactly one KTAP plan")
    if len(records) != plan or sorted(records) != list(range(1, plan + 1)):
        raise KtapError("KTAP records do not exactly satisfy the declared plan")
    if not complete:
        raise KtapError("serial output lacks the system-test completion marker")


def clean_shutdown_attested(status_text: str) -> bool:
    """Whether a DUT serial hook attested a normal guest shutdown."""

    return status_text.strip() == "clean"
