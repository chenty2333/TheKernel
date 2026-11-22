"""Select bounded ordinary ABI inputs without consulting any result."""

import argparse
import itertools
import json
import random
import re
import secrets
from pathlib import Path

from .physical import read_regular

FORMAT = "TK_ABI_INDEPENDENT_V1"
SIGNATURES = (
    "pipe2", "readlinkat", "eventfd2", "dup3", "rt_sigpending",
    "getrusage", "timerfd_create", "getitimer",
)
PER_SIGNATURE = 16
CASE_COUNT = PER_SIGNATURE * len(SIGNATURES)

# Linux x86_64 UAPI; checked by static assertions in the specimen.
CLOEXEC, NONBLOCK, DIRECT = 0x80000, 0x800, 0x4000
BAD_FLAGS = (0x400, 0x100, 0x10000)  # O_APPEND, O_NOCTTY, O_DIRECTORY
COMMON = (0, CLOEXEC, NONBLOCK, CLOEXEC | NONBLOCK)
SIZES = (1, 2, 4, 7, 8, 16, 32)


def product(*args):
    return list(itertools.product(*args))


def sample(seed, bank_id):
    # Random.random() is Python's stable documented seeded interface.
    rng = random.Random(seed)

    def choose(count, pool):
        assert len(pool) >= count
        return sorted(pool, key=lambda _: rng.random())[:count]

    def mixed(flags):
        return [base | extra for base, extra in product(flags, BAD_FLAGS)]

    pipe_legal = (*COMMON, *(flag | DIRECT for flag in COMMON))
    event_legal = (*COMMON, *(flag | 1 for flag in COMMON))
    dup_legal = (0, CLOEXEC)

    def selector(valid, invalid):
        return product(valid, (0, 1)) + [
            row for is_null in (0, 1)
            for row in choose(5, product(invalid, (is_null,)))
        ]

    sig_other_sizes = (0, 1, 2, 4, 7, 9, 16)
    sigs = [row for pending in (0, 1) for is_null in (0, 1)
            for row in [(pending, is_null, 8), *choose(
                3, product((pending,), (is_null,), sig_other_sizes)
            )]]
    samples = {
        "pipe2": (
            choose(4, product(pipe_legal, (0,))) + choose(4, product(pipe_legal, (1,)))
            + choose(4, product(mixed(pipe_legal), (0,)))
            + choose(4, product(mixed(pipe_legal), (1,)))
        ),
        "readlinkat": (
            # Directory states: cwd, opened directory, closed descriptor, plain file.
            # Path kinds: link, existing non-link, missing.
            choose(5, product((0, 1), (0,), (0,), SIZES))
            + choose(3, product((0, 1), (0,), (1,), SIZES)
                     + product((0, 1), (0,), (0, 1), (0,)))
            + choose(4, product((0, 1), (1, 2), (0, 1), (0, *SIZES)))
            + choose(4, product((2, 3), (0, 1, 2), (0, 1), (0, *SIZES)))
        ),
        "eventfd2": (
            choose(4, product((0,), event_legal))
            + choose(4, product((1, 2, 5, 16, 127), event_legal))
            + choose(4, product((0,), mixed(event_legal)))
            + choose(4, product((1, 2, 5, 16, 127), mixed(event_legal)))
        ),
        "dup3": (
            # Source: open, known closed, -1; destination: closed, open, same, -1.
            product((0,), (0, 1), dup_legal) + product((0,), (2, 3), dup_legal)
            + choose(4, product((1, 2), (0, 1, 2, 3), dup_legal))
            + choose(4, product((0, 1, 2), (0, 1, 2, 3), mixed(dup_legal)))
        ),
        "rt_sigpending": sigs,
        "getrusage": selector((0, -1, 1), (-8, -4, -3, -2, 2, 3, 4, 7, 8)),
        "timerfd_create": (
            choose(4, product((0, 1, 7), COMMON))
            + choose(4, product((-1, 2, 3, 4, 5, 6, 13), COMMON))
            + choose(4, product((0, 1, 7), mixed(COMMON)))
            + choose(4, product((-1, 2, 3, 4, 5, 6, 13), mixed(COMMON)))
        ),
        "getitimer": selector((0, 1, 2), (-8, -4, -3, -2, -1, 3, 4, 7, 8)),
    }
    cases = []
    for signature in SIGNATURES:
        rows = samples[signature]
        assert len(rows) == len(set(rows)) == PER_SIGNATURE
        for row in rows:  # Keep no-pending rows before the single pending-signal setup.
            cases.append({"id": f"{len(cases):03d}", "syscall": signature, "args": list(row)})
    return {
        "format": FORMAT, "bank_id": bank_id, "seed": f"{seed:032x}",
        "case_count": CASE_COUNT, "cases": cases,
    }


def read_bank(path_or_mapping):
    if isinstance(path_or_mapping, (str, Path)):
        bank = json.loads(read_regular(path_or_mapping, 64 * 1024))
    else:
        bank = path_or_mapping
    if (not isinstance(bank, dict)
            or not re.fullmatch(r"[0-9a-f]{32}", str(bank.get("seed", "")))
            or not re.fullmatch(r"[0-9a-f]{32}", str(bank.get("bank_id", "")))
            or bank != sample(int(bank["seed"], 16), bank["bank_id"])):
        raise ValueError("invalid independent bank selection")
    return bank


def header(bank):
    """Serialize only resolved opaque ID and the fixed-size argument rows for C."""
    lines = [
        f'#define FRAME "{bank["format"]}"',
        f'#define BANK_ID "{bank["bank_id"]}"',
        "static const struct probe cases[] = {",
    ]
    for row in bank["cases"]:
        signature = row["syscall"].upper()
        args = ", ".join(str(arg) for arg in row["args"])
        lines.append(f"    {{ P_{signature}, {{ {args} }} }},")
    return "\n".join([*lines, "};", ""])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("private_bank", type=Path)
    args = parser.parse_args()
    # Exclusive creation also prevents replacing the bank after calibration.
    with args.private_bank.open("x", encoding="ascii") as output:
        json.dump(sample(secrets.randbits(128), secrets.token_hex(16)), output, indent=2)
        output.write("\n")
    args.private_bank.chmod(0o400)


if __name__ == "__main__":
    main()
