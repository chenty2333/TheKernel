"""Structured Linux errno report order and the bounded pathname-admission fixtures.

Rows are in *report* order. source locates the check; report_at can locate a
later consumer of its stored result. A named, contiguous unordered group does
not specify a priority among its members. Only checks with a known fixture
participate in executable comparisons. In particular, partial models are not
general specifications for the syscall.
"""
from __future__ import annotations

import argparse
import errno
import re
import tomllib
from itertools import combinations
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LEDGER = ROOT / "config/linux-contracts.toml"
OUTPUT = ROOT / "tests/guest/portable/errno-priority-differential.c"
IDENT = re.compile(r"[a-z][a-z0-9_]*")
LOCATION = re.compile(r"([a-zA-Z0-9_/-]+\.[ch]):([1-9][0-9]*)(?:-([1-9][0-9]*))?")

# Fixed, ordinary conformance scenarios; a fixture never supplies the oracle errno.
# Values are set on the named argument or on the current process's descriptor limit.
FIXTURES = {
    "create_directory": ("flags", None),
    "full_table": ("files", "1"),
    "unreadable_name": ("filename", "(const char *)1"),
    "empty_name": ("filename", '""'),
    "invalid_mode": ("mode", None),
    "invalid_at_flags": ("flags", None),
    "invalid_fd_flags": ("flags", None),
    "wrong_signal_size": ("sizemask", "9"),
    "unreadable_mask": ("user_mask", "(void *)1"),
    "oversize_output_mask": ("sigsetsize", "9"),
    "unwritable_mask": ("uset", "(void *)1"),
    "invalid_who": ("who", "9"),
    "unwritable_usage": ("ru", "(void *)1"),
    "invalid_clock": ("which_clock", "0x7fffffff"),
    "unwritable_resolution": ("tp", "(void *)1"),
}
CALLS = {
    "open": ("filename", "flags", "mode"),
    "openat": ("AT_FDCWD", "filename", "flags", "mode"),
    "creat": ("filename", "mode"),
    "access": ("filename", "mode"),
    "faccessat": ("AT_FDCWD", "filename", "mode"),
    "faccessat2": ("AT_FDCWD", "filename", "mode", "flags"),
    "eventfd2": ("0", "flags"),
    "signalfd": ("-1", "user_mask", "sizemask"),
    "signalfd4": ("-1", "user_mask", "sizemask", "flags"),
    "getrusage": ("who", "ru"),
    "clock_getres": ("which_clock", "tp"),
    "rt_sigpending": ("uset", "sigsetsize"),
}


def validate(ident, model, tree=None, *, source_lengths=None):
    """Validate a model independently of whether executable fixtures exist."""
    def fail(reason):
        raise ValueError(f"{ident}: {reason}")

    if source_lengths is None:
        source_lengths = {}

    def location(value):
        m = LOCATION.fullmatch(value) if isinstance(value, str) else None
        if not m or m[1].startswith("/") or ".." in Path(m[1]).parts:
            fail(f"invalid Linux source location {value!r}")
        start, end = int(m[2]), int(m[3] or m[2])
        if end < start:
            fail(f"reversed source location {value}")
        if tree is not None:
            path = tree / m[1]
            if path not in source_lengths:
                source_lengths[path] = len(path.read_bytes().splitlines())
            if end > source_lengths[path]:
                fail(f"source location outside Linux file {value}")

    if not isinstance(model, dict) or set(model) - {"result_encoding"} != {"scope", "source", "checks"}:
        fail("expected scope, source, checks")
    if "result_encoding" in model and model["result_encoding"] != "zero_extended_i32":
        fail("unsupported result encoding")
    location(model["source"])
    if model["scope"] not in ("entry_subset", "all_reported", "no_errno", "noreturn", "restores_context"):
        fail("invalid scope")
    checks = model["checks"]
    if not isinstance(checks, list) or (not checks) != (model["scope"] in ("no_errno", "noreturn", "restores_context")):
        fail("empty check list requires a verified no_errno or noreturn syscall")
    ids, groups, fixtures = set(), [], set()
    for row in checks:
        required = {"id", "errno", "arg", "when", "source"}
        optional = {"mask", "mask_test", "report_at", "unordered", "fixture"}
        if not isinstance(row, dict) or not required <= row.keys() <= required | optional:
            fail("malformed errno check")
        if not all(isinstance(row[k], str) and row[k].strip() for k in required):
            fail("invalid check field")
        if not IDENT.fullmatch(row["id"]) or row["id"] in ids:
            fail("invalid or duplicate check id")
        ids.add(row["id"])
        if row["errno"] not in errno.errorcode.values() and row["errno"] not in ("EWOULDBLOCK", "EOPNOTSUPP"):
            fail("invalid errno")
        if not IDENT.fullmatch(row["arg"]):
            fail("invalid argument name")
        for k in ("source", "report_at"):
            if k in row:
                location(row[k])
        if "mask" in row or "mask_test" in row:
            if type(row.get("mask")) is not int or not 0 < row["mask"] <= 2**64 - 1 or row.get("mask_test") not in ("all_set", "outside"):
                fail("mask needs a positive bit mask and a mask_test")
        group = row.get("unordered")
        if group is not None and (not isinstance(group, str) or not IDENT.fullmatch(group)):
            fail("invalid unordered group")
        groups.append(group)
        if "fixture" in row:
            fixture = row["fixture"]
            name = ident.removeprefix("linux-")
            if (not isinstance(fixture, str) or "result_encoding" in model or fixture not in FIXTURES or fixture in fixtures or name not in CALLS
                    or (fixture == "create_directory" and row.get("mask_test") != "all_set")
                    or (fixture in ("invalid_mode", "invalid_at_flags", "invalid_fd_flags") and row.get("mask_test") != "outside")
                    or FIXTURES[fixture][0] != row["arg"]
                    or row["arg"] not in (*CALLS[name], "files")):
                fail("fixture does not fit syscall/check")
            fixtures.add(fixture)
    for group in set(groups) - {None}:
        pos = [i for i, g in enumerate(groups) if g == group]
        if len(pos) < 2 or pos[-1] - pos[0] + 1 != len(pos):
            fail("unordered group must contain adjacent alternatives")


def scenarios(checks):
    rows = [r for r in checks if "fixture" in r]
    for n in (1, 2):
        for combo in combinations(rows, n):
            if len({r["arg"] for r in combo}) != n:
                continue
            if n == 2 and (getattr(errno, combo[0]["errno"]) == getattr(errno, combo[1]["errno"]) or
                           (combo[0].get("unordered") and combo[0]["unordered"] == combo[1].get("unordered"))):
                continue  # indistinguishable or unspecified, not a precedence test
            yield combo


def probe_cases(contracts):
    for contract in contracts:
        model = contract.get("errno_model")
        if model is None:
            continue
        validate(contract["id"], model)
        cases = list(scenarios(model["checks"]))
        if cases:
            yield contract["id"].removeprefix("linux-"), cases


def probe_marker(combo):
    return "_AND_".join(row["fixture"].upper() for row in combo)


def expected_errnos(contracts):
    """Model expectation for every executable observation, in program order."""
    return {
        f"{name}:{probe_marker(combo)}": getattr(errno, combo[0]["errno"])
        for name, cases in probe_cases(contracts)
        for combo in cases
    }


def generate(contracts):
    out = ['/* Generated by tools/ci/errno_priority.py from config/linux-contracts.toml. */',
           '#include "../errno_priority_fixture.h"', '', 'int main(void) {',
           '    int failed = 0, case_failed;']
    for name, cases in probe_cases(contracts):
        case = f"priority-{name}.raw-differential"
        out.extend(['    case_failed = 0;', f'    puts("THEKERNEL_ABI_CASE {case}");'])
        for combo in cases:
            args = {"filename": '"/dev/null"', "flags": "0", "mode": "0", "files": "0",
                    "user_mask": "scratch", "sizemask": "8", "who": "0", "ru": "scratch",
                    "which_clock": "1", "tp": "scratch", "uset": "scratch", "sigsetsize": "8"}
            for r in combo:
                field, val = FIXTURES[r["fixture"]]
                if r.get("mask_test") == "outside":
                    # First unsupported bit inside this signed int argument.
                    bad = ~r["mask"] & 0x7fffffff
                    if not bad:
                        raise ValueError(f'{name}: no representable invalid bit')
                    val = hex(bad & -bad)
                elif r.get("mask_test") == "all_set":
                    val = hex(r["mask"])
                args[field] = val
            marker = probe_marker(combo)
            expr = ", ".join(args.get(arg, arg) for arg in CALLS[name])
            out.extend([f'    if (prepare_fds({args["files"]})) return 1;',
                        '    errno = 0;',
                        f'    if (check_result("{name}:{marker}", syscall(SYS_{name}, {expr}), {combo[0]["errno"]}, {int(name in ("creat", "openat", "open", "signalfd", "signalfd4", "eventfd2"))}))',
                        '        case_failed = 1;',
                        '    else',
                        f'        puts("THEKERNEL_ABI_ASSERT {case} {marker} pass");',
                        '    if (restore_fds()) return 1;'])
        out.extend(['    if (case_failed) {',
                    f'        puts("THEKERNEL_ABI_RESULT {case} fail");',
                    '        failed = 1;',
                    '    } else',
                    f'        puts("THEKERNEL_ABI_RESULT {case} pass");'])
    out.extend(['    puts("THEKERNEL_ERRNO_COMPLETE");', '    if (failed) return 1;', '    puts("THEKERNEL_ERRNO_PRIORITY_OK");', '    return 0;', '}', ''])
    return "\n".join(out)


def load_expected_errnos():
    return expected_errnos(tomllib.loads(LEDGER.read_text(encoding="utf-8"))["contract"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="update the checked-in portable C test")
    args = parser.parse_args()
    generated = generate(tomllib.loads(LEDGER.read_text())["contract"])
    if args.write:
        OUTPUT.write_text(generated)
    elif OUTPUT.read_text() != generated:
        parser.exit(1, "generated errno test is stale; use --write\n")


if __name__ == "__main__":
    main()
