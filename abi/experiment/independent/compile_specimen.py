"""Build the one read-only ELF for the evaluator's private bank."""

import argparse
import os
from pathlib import Path
import subprocess

from .bank import header, read_bank


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bank", type=Path)
    parser.add_argument("private_build_dir", type=Path)
    args = parser.parse_args()
    if "ROUND4_GUARD_PID" not in os.environ:
        raise SystemExit("must run under host_timing_guard.py")
    bank = read_bank(args.bank)
    executable = args.bank.with_name("evaluator")
    if executable.exists():
        raise FileExistsError(executable)

    args.private_build_dir.mkdir(mode=0o700)
    (args.private_build_dir / "bank_generated.h").write_text(header(bank), encoding="ascii")
    staged = args.private_build_dir / "evaluator"
    subprocess.run(
        ["/usr/bin/gcc", "-std=c17", "-Wall", "-Wextra", "-Werror", "-O2", "-static",
         "-fno-pie", "-no-pie", "-I", str(args.private_build_dir),
         str(Path(__file__).with_name("specimen.c")), "-o", str(staged)],
        check=True,
    )
    with executable.open("xb") as dst:
        dst.write(staged.read_bytes())
    executable.chmod(0o500)


if __name__ == "__main__":
    main()
