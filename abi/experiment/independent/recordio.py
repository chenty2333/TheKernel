"""Derive independent scores only from admitted, complete physical transcripts."""

import argparse
import json
import re
from pathlib import Path

from .bank import CASE_COUNT, FORMAT, read_bank
from .physical import read_regular

ACCEPTED = "completed without a detected overlap\n"
MAX_SERIAL_BYTES = 8 * 1024 * 1024
CARRIER_PREFIX = b"TK_ABI_INDEPENDENT_CARRIER_V1\t"
FD_SIGNATURES = frozenset({"dup3", "eventfd2", "timerfd_create"})


SUBJECT_PREFIX = CARRIER_PREFIX + b"SUBJECT_"
SLOT = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}")
ATTEMPT = re.compile(r"00[1-9]|0[1-9][0-9]|[1-9][0-9][0-9]")
RUN_ID = re.compile(r"[0-9a-f]{32}")
LINUX_RELEASE = re.compile(rb"^(?:\[\s*\d+\.\d+\][ \t]+)?Linux version (\S+)")


def subject_marker(phase, slot, attempt, run_id):
    if (phase not in ("BEGIN", "END") or not SLOT.fullmatch(slot)
            or not ATTEMPT.fullmatch(attempt) or not RUN_ID.fullmatch(run_id)):
        raise ValueError("invalid subject marker")
    return SUBJECT_PREFIX + f"{phase}\t{slot}\t{attempt}\t{run_id}".encode("ascii")


def check_linux_boot(serial, before=None):
    releases = [(i, match[1]) for i, line in enumerate(serial)
                if (match := LINUX_RELEASE.match(line))]
    if (len(releases) != 1 or releases[0][1] != b"7.2.3"
            or (before is not None and releases[0][0] >= before)):
        raise ValueError("capture did not identify exactly one Linux 7.2.3 boot")


def check_subject(directory, serial, subject, frame_start, carrier_exit):
    markers = [(i, line) for i, line in enumerate(serial) if line.startswith(SUBJECT_PREFIX)]
    if subject is None:
        if markers:
            raise ValueError("subject-marked serial is not an unbound control")
        return
    binding = json.loads(read_regular(directory / "subject-binding.json", 4096))
    if (not isinstance(binding, dict) or binding.keys() != {"slot", "attempt", "run_id"}
            or not all(isinstance(value, str) for value in binding.values())
            or (binding["slot"], binding["attempt"]) != subject):
        raise ValueError("invalid subject capture binding")
    slot, attempt = subject
    if (len(markers) != 2 or markers[0][0] >= frame_start or markers[1][0] <= carrier_exit
            or [line for _, line in markers] != [
                subject_marker(phase, slot, attempt, binding["run_id"]) for phase in ("BEGIN", "END")
            ]):
        raise ValueError("subject markers do not bind this physical capture")


def _rows(directory, bank, *, subject=None, linux=False):
    if subject is not None and linux:
        raise ValueError("subject and Linux anchor are distinct capture modes")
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
    carrier = [(i, line) for i, line in enumerate(serial)
               if line.startswith(CARRIER_PREFIX + b"EXIT\t")]
    if (len(carrier) != 1 or carrier[0][1] != CARRIER_PREFIX + b"EXIT\t0"
            or carrier[0][0] <= physical_lines[-1][0]):
        raise ValueError("carrier did not report specimen exit zero after the frame")
    check_subject(directory, serial, subject, physical_lines[0][0], carrier[0][0])
    if linux:
        check_linux_boot(serial, physical_lines[0][0])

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


def read_values(directory, bank, *, subject=None, linux=False):
    """Return case-ID to canonical raw-return token. Derived files are not trusted."""
    return {index: value for index, _, value, _ in
            _rows(directory, bank, subject=subject, linux=linux)}


def write_records(directory, bank, *, subject=None, linux=False):
    directory = Path(directory)
    rows = _rows(directory, bank, subject=subject, linux=linux)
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
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--linux", action="store_true")
    modes.add_argument("--subject", nargs=2, metavar=("SLOT", "ATTEMPT"))
    args = parser.parse_args()
    write_records(args.directory, args.bank,
                  subject=tuple(args.subject) if args.subject else None, linux=args.linux)


if __name__ == "__main__":
    main()
