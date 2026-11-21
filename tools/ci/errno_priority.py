"""TheKernel guest adapter for the standalone native x86-64 errno generator."""
from __future__ import annotations

import argparse
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "abi/linux-x86_64"))

from generate_errno import ERRNO_SPEC, expected_errnos, generate, load_contracts, scenarios, validate

OUTPUT = ROOT / "tests/guest/portable/errno-priority-differential.c"


def load_expected_errnos():
    return expected_errnos(load_contracts())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true", help="update the checked-in portable C test")
    args = parser.parse_args()
    generated = generate(load_contracts())
    if args.write:
        OUTPUT.write_text(generated, encoding="utf-8")
    elif OUTPUT.read_text(encoding="utf-8") != generated:
        parser.exit(1, "generated errno test is stale; use --write\n")


if __name__ == "__main__":
    main()
