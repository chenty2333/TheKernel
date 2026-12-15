#!/usr/bin/env python3
"""Check the actual runner before provisioning. Only a missing device is optional."""
import os
from pathlib import Path
import stat


def main():
    try:
        if not stat.S_ISCHR(os.stat("/dev/kvm").st_mode):
            raise RuntimeError("/dev/kvm is not a character device")
    except FileNotFoundError:
        present = False
    else:
        present = True

    with Path(os.environ["GITHUB_OUTPUT"]).open("a") as output:
        output.write(f"available={'true' if present else 'false'}\n")
    if present:
        return 0
    optional = os.environ.get("THEKERNEL_HARDWARE_OPTIONAL") == "1"
    message = f"hardware: {'skipped' if optional else 'NOT RUN'}: /dev/kvm is missing on this runner"
    print(message if optional else f"::error::{message}")
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a") as summary:
        summary.write(message + "\n")
    return 0 if optional else 1


if __name__ == "__main__":
    raise SystemExit(main())
