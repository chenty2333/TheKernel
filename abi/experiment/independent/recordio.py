"""Derive independent scores only from admitted, complete physical transcripts."""

import argparse
import re
from pathlib import Path

from .bank import CASE_COUNT, FORMAT, read_bank
from .physical import read_regular

ACCEPTED = "completed without a detected overlap\n"
MAX_SERIAL_BYTES = 8 * 1024 * 1024
CARRIER_PREFIX = b"TK_ABI_INDEPENDENT_CARRIER_V1\t"
FD_SIGNATURES = frozenset({"dup3", "eventfd2", "timerfd_create"})


def _rows(directory, bank):
    directory = Path(directory)
    if (read_regular(directory / "guard.exit", 64) != b"0\n"
            or read_regular(directory / ".accepted", 64) != ACCEPTED.encode("ascii")):
        raise ValueError("invalid guard evidence")
    if read_regular(directory / "qemu.exit", 64) != b"0\n":
        raise ValueError("QEMU did not exit normally")
    bank = read_bank(bank)
    bank_id = bank["bank_id"]
    slots = [(row["id"], row["syscall"]) for row in bank["cases"]]
    raw = read_regular(directory / "raw_serial.log", MAX_SERIAL_BYTES)
    serial = raw.splitlines()
    physical_lines = [(i, line.decode("ascii").split("\t")) for i, line in enumerate(serial)
                      if line.startswith((FORMAT + "\t").encode("ascii"))]
    physical = [fields for _, fields in physical_lines]
    if len(physical) != len(slots) + 2:
        raise ValueError("unexpected frame count")
    framing = [bank_id, str(CASE_COUNT)]
    if physical[0] != [FORMAT, "BEGIN", *framing] or physical[-1] != [FORMAT, "END", *framing]:
        raise ValueError("invalid bank framing")
    carrier = [(i, line) for i, line in enumerate(serial) if line.startswith(CARRIER_PREFIX)]
    if (len(carrier) != 1 or carrier[0][1] != CARRIER_PREFIX + b"EXIT\t0"
            or carrier[0][0] <= physical_lines[-1][0]):
        raise ValueError("carrier did not report specimen exit zero after the frame")

    rows = []
    for expected_slot, fields in zip(slots, physical[1:-1], strict=True):
        _, expected_syscall = expected_slot
        if len(fields) != 6 or fields[1] != "ROW" or tuple(fields[2:4]) != expected_slot:
            raise ValueError(f"invalid slot {expected_slot[0]}")
        _, _, index, syscall, value, diagnostic = fields
        if value.startswith("u:"):
            raise ValueError(f"setup unavailable at {index} ({syscall}): {value}")
        if re.fullmatch(r"r:(0|-?[1-9][0-9]{0,18})", value):
            number = int(value[2:])
            if not -(1 << 63) <= number < (1 << 63):
                raise ValueError(f"out-of-range return at {index}")
            if expected_syscall in FD_SIGNATURES and number >= 0:
                raise ValueError(f"invalid descriptor return at {index}")
        elif not ((value == "fd:ok" and expected_syscall in FD_SIGNATURES)
                  or (value == "fd:wrong" and expected_syscall == "dup3")):
            raise ValueError(f"invalid return at {index}")
        if re.fullmatch(r"[ -~]{1,256}", diagnostic) is None:
            raise ValueError(f"invalid diagnostic at {index}")
        rows.append((index, syscall, value, diagnostic))
    return rows


def read_values(directory, bank):
    """Return case-ID to canonical raw-return token. Derived files are not trusted."""
    return {index: value for index, _, value, _ in _rows(directory, bank)}


def write_records(directory, bank):
    directory = Path(directory)
    rows = _rows(directory, bank)
    for name, header, columns in (
        ("records.tsv", ("case_id", "syscall", "value"), 3),
        ("observations.tsv", ("case_id", "syscall", "value", "diagnostic"), 4),
    ):
        with (directory / name).open("x", encoding="ascii") as out:
            out.write("\t".join(header) + "\n")
            for row in rows:
                out.write("\t".join(row[:columns]) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("bank", type=Path)
    args = parser.parse_args()
    write_records(args.directory, args.bank)


if __name__ == "__main__":
    main()
