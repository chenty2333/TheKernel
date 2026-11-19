"""Validate the Multiboot2 header of a staged product kernel."""
import argparse
from pathlib import Path
import sys

from tools.qemu_runner.multiboot2 import validate_thekernel_multiboot2_header
from tools.qemu_runner.runner import RunnerError


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kernel", type=Path)
    args = parser.parse_args()
    try:
        validate_thekernel_multiboot2_header(args.kernel)
    except RunnerError as error:
        print(f"{args.kernel}: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
