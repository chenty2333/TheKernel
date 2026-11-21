"""Measure the fixed sealed worker build, without launching a participant."""

import argparse
from pathlib import Path
import signal
import stat
import struct
import subprocess
import sys
import time

# Isolated mode does not add the trusted evaluator's sibling modules.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from kernel_build import BUILD_COMPLETE, KERNEL_ELF
import worker


def build(config, phase):
    policy = worker.load_policy(config)
    elf = policy.cache / Path(KERNEL_ELF).relative_to("/cache")
    if not (policy.cache / "cargo/config.toml").is_file():
        raise worker.WorkerError("use a disposable lane with the offline Cargo config")
    source = policy.work / "kernel/src/syscall/fs/event.rs"
    original = None
    if phase == "cold":
        if any((policy.cache / name).exists() for name in ("target", "dry-kernel-config")):
            raise worker.WorkerError("cold build requires an empty disposable kernel target/config")
    else:
        if not elf.is_file():
            raise worker.WorkerError("warm rebuild requires the cold-build ELF")
        if source.resolve(strict=True) != source or not source.is_file():
            raise worker.WorkerError("expected a physical file in the disposable projection")
        # Trigger true recompilation of the edited kernel crate, not a Cargo
        # no-op. Syscalls, build profile, and all dependency inputs stay
        # unchanged. This disposable work copy is restored even on failure.
        original = source.read_bytes()
        source.write_bytes(original + b"\n// Temporary warm-rebuild input.\n")
    started = time.monotonic()
    try:
        result = subprocess.run(
            [worker.PYTHON, "-I", "-B", str(worker.SCRIPT), "--config", str(config)],
            input=b'{"action":"build","body":""}\n', stdout=subprocess.PIPE,
            check=False,
        )
    finally:
        if original is not None:
            source.write_bytes(original)
        print(f"sealed-{phase}-kernel-wall-seconds={time.monotonic() - started:.3f}", flush=True)
    if result.returncode:
        return result.returncode
    status, output = worker.parse_result(result.stdout)
    sys.stdout.buffer.write(result.stdout)
    sys.stdout.buffer.flush()
    if status:
        return status
    if output != (BUILD_COMPLETE + "\n").encode("ascii"):
        raise worker.WorkerError("expected the fixed build completion line")
    info = elf.lstat()
    if (not stat.S_ISREG(info.st_mode) or elf.resolve(strict=True) != elf
            or not 64 <= info.st_size <= (800 << 20)):
        raise worker.WorkerError("expected a bounded physical kernel ELF")
    with elf.open("rb") as stream:
        header = stream.read(64)
    if (len(header) != 64 or header[:7] != b"\x7fELF\x02\x01\x01"
            or struct.unpack_from("<HH", header, 16) != (2, 62)):
        raise worker.WorkerError("expected a linked native x86-64 executable kernel ELF")
    print(f"sealed-redacted-base-kernel-{phase}-built: {info.st_size} bytes")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", required=True, type=Path)
    parser.add_argument("--phase", choices=("cold", "warm"), default="cold")
    args = parser.parse_args()

    def stop(*_):
        raise worker.WorkerError("sealed build measurement was interrupted")

    signal.signal(signal.SIGTERM, stop)
    try:
        return build(args.config, args.phase)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"sealed kernel build: {error}\n")


if __name__ == "__main__":
    raise SystemExit(main())
