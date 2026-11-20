#!/usr/bin/env python3
"""Prepare a private q35-software-desktop disk for paired browser acceptance."""

import argparse
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from tools.product_state import ProductError
from tools.qemu_runner.app_acceptance import RunnerError, prepare_desktop_browser_rootfs


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args()
    try:
        prepare_desktop_browser_rootfs(args.source, args.output)
    except (OSError, ProductError, RunnerError) as error:
        parser.exit(1, f"desktop-browser: {error}\n")
    print(args.output)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
