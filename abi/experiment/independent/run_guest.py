"""Run the private frozen ordinary-ABI specimen and preserve its physical transcript."""

import argparse
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile

from .bank import read_bank
from .physical import directory_fd, read_regular
from .recordio import (
    ATTEMPT, MAX_SERIAL_BYTES, SLOT, check_linux_boot, subject_marker, write_records,
)

HERE = Path(__file__).parent
GUARD = HERE.parents[2] / "tools/dev/host_timing_guard.py"
OVMF = Path("/usr/share/edk2/ovmf")
MAX_ELF_BYTES = 4 * 1024 * 1024
TIMEOUT = 90


def qemu_path(path):
    text = str(path)
    if not text or any(c in text for c in ",\r\n"):
        raise ValueError("unsupported QEMU path")
    return text


def private_clone(source, dest):
    subprocess.run(["/usr/bin/cp", "--reflink=always", "--", str(source), str(dest)],
                   check=True)
    dest.chmod(0o600)


def linux_payload(work, payload, bzimage):
    root = work / "initramfs"
    root.mkdir()
    for name in ("dev", "work"):
        (root / name).mkdir()
    (root / "evaluator").write_bytes(payload)
    (root / "evaluator").chmod(0o500)
    subprocess.run(
        ["/usr/bin/gcc", "-std=c17", "-Wall", "-Wextra", "-Werror", "-O2", "-static",
         "-fno-pie", "-no-pie", str(HERE / "linux_init.c"), "-o", str(root / "init")],
        check=True,
    )
    initrd = work / "initramfs.cpio"
    with initrd.open("xb") as archive:
        subprocess.run(["/usr/bin/cpio", "--quiet", "-o", "-H", "newc", "--owner=0:0"],
                       input=b"dev\nwork\ninit\nevaluator\n", stdout=archive, cwd=root, check=True)
    return ["-kernel", str(bzimage), "-initrd", str(initrd), "-append",
            "console=ttyS0 rdinit=/init panic=1 loglevel=6"]


def thekernel_payload(work, payload, esp_source, rootfs_source, *, kernel_source=None, binding=None):
    esp, rootfs, vars_image = (work / name for name in ("boot.esp", "rootfs.ext4", "vars.fd"))
    if kernel_source is not None:
        from tools.qemu_runner.boot_artifacts import validate_thekernel_esp_kernel

        for source in (kernel_source, esp_source):
            if source.resolve(strict=True) != source or not source.is_file():
                raise ValueError("subject kernel and ESP must be physical files")
        kernel = work / "kernel-x86_64"
        private_clone(kernel_source, kernel)
        private_clone(esp_source, esp)
        validate_thekernel_esp_kernel(kernel, esp)
    else:
        private_clone(esp_source, esp)
    private_clone(rootfs_source, rootfs)
    shutil.copyfile(OVMF / "OVMF_VARS.fd", vars_image)
    (work / "evaluator").write_bytes(payload)
    init = (HERE / "thekernel-init.sh").read_bytes()
    if binding is not None:
        for phase, command in (
            ("BEGIN", b"/abi-independent-specimen || status=$?"),
            ("END", b"exec /bin/busybox poweroff -f"),
        ):
            anchor = command + b"\n"
            if init.count(anchor) != 1:
                raise ValueError("unexpected subject carrier template")
            marker = subject_marker(phase, binding["slot"], binding["attempt"], binding["run_id"])
            init = init.replace(anchor, b"printf '%s\\n' '" + marker + b"'\n" + anchor)
    (work / "shell-init.sh").write_bytes(init)
    edits = work / "debugfs.commands"
    edits.write_text(
        "rm /etc/thekernel/shell-init.sh\n"
        "write shell-init.sh /etc/thekernel/shell-init.sh\n"
        "sif /etc/thekernel/shell-init.sh mode 0100755\n"
        "write evaluator /abi-independent-specimen\n"
        "sif /abi-independent-specimen mode 0100755\n"
        "dump /abi-independent-specimen evaluator.back\n"
        "dump /etc/thekernel/shell-init.sh init.back\n",
        encoding="ascii",
    )
    subprocess.run(["/usr/sbin/debugfs", "-w", "-f", edits.name, rootfs.name],
                   check=True, cwd=work)
    if ((work / "evaluator.back").read_bytes() != payload
            or (work / "init.back").read_bytes() != init):
        raise ValueError("exact private specimen or carrier bytes did not reach rootfs")
    return [
        "-drive", f"if=pflash,format=raw,readonly=on,aio=threads,file={OVMF / 'OVMF_CODE.fd'}",
        "-drive", f"if=pflash,format=raw,aio=threads,file={qemu_path(vars_image)}",
        "-drive", f"file={qemu_path(esp)},if=ide,format=raw,aio=threads",
        "-drive", f"file={qemu_path(rootfs)},if=none,format=raw,id=rootfs,aio=threads",
        "-device", "virtio-blk-pci,drive=rootfs",
        "-device", "virtio-vga",
        "-object", "rng-random,filename=/dev/urandom,id=rng0",
        "-device", "virtio-rng-pci,rng=rng0",
    ]


def write_json(path, value):
    with path.open("x", encoding="ascii") as out:
        json.dump(value, out, sort_keys=True)
        out.write("\n")


def run_worker(args):
    if os.environ.get("ROUND4_GUARD_PID") != str(os.getppid()):
        raise ValueError("worker must be the direct child of host_timing_guard.py")
    read_bank(args.bank)
    payload = read_regular(args.bank.with_name("evaluator"), MAX_ELF_BYTES, read_only=True)
    if not payload.startswith(b"\x7fELF\x02\x01"):
        raise ValueError("frozen specimen is not a little-endian ELF64")
    binding = ({"slot": args.slot, "attempt": args.attempt, "run_id": secrets.token_hex(16)}
               if args.kernel else None)
    stdout = args.output / "raw_serial.log"
    # Original physical output directory was reserved by launch() before guard.
    with stdout.open("xb"), (args.output / "qemu.stderr").open("xb") as errors:
        command = [
            "/usr/bin/qemu-system-x86_64", "-machine", "q35,max-ram-below-4g=2G,accel=kvm",
            "-cpu", "host,+invtsc", "-smp", "1", "-m", "1024M", "-nodefaults",
            "-display", "none", "-monitor", "none", "-serial", f"file:{qemu_path(stdout)}",
            "-nic", "none", "-no-reboot",
        ]
        if args.linux:
            command.extend(linux_payload(args.worker, payload, args.linux))
        else:
            command.extend(thekernel_payload(args.worker, payload, args.esp, args.rootfs,
                                             kernel_source=args.kernel, binding=binding))
            if binding is not None:
                write_json(args.output / "artifact-inputs.json",
                           {"kernel": str(args.kernel), "esp": str(args.esp)})
                write_json(args.output / "subject-binding.json", binding)
        try:
            code = subprocess.run(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                  stderr=errors, timeout=TIMEOUT, cwd=args.worker).returncode
        except subprocess.TimeoutExpired:
            code = 124
    with (args.output / "qemu.exit").open("x", encoding="ascii") as result:
        result.write(f"{code}\n")
    if code != 0:
        return 1
    if args.linux:
        check_linux_boot(read_regular(stdout, MAX_SERIAL_BYTES).splitlines())
    return 0


def launch(args):
    state = Path(os.environ["THEKERNEL_STATE_DIR"]).absolute()
    scratch = state / "round4" / "independent"
    scratch.mkdir(mode=0o700, parents=True, exist_ok=True)
    args.output.mkdir(mode=0o700, exist_ok=True)
    # Do not accept a symlinked output directory or overwrite an earlier path.
    with directory_fd(args.output):
        with (args.output / "guard.log").open("xb") as out, \
                tempfile.TemporaryDirectory(dir=scratch, prefix="guest-") as stage:
            work = Path(stage)
            receipt = work / ".accepted"
            env = dict(os.environ, THEKERNEL_LOCAL_LANE="independent-" + secrets.token_hex(6),
                       TMPDIR=stage, PYTHONDONTWRITEBYTECODE="1")
            command = [sys.executable, str(GUARD), "--budget-seconds", "200", "--accept", str(receipt),
                       sys.executable, "-m", "abi.experiment.independent.run_guest",
                       str(args.bank), str(args.output), "--worker", stage]
            if args.linux:
                command.extend(("--linux", str(args.linux)))
            else:
                command.extend(("--esp", str(args.esp), "--rootfs", str(args.rootfs)))
                if args.kernel:
                    command.extend(("--kernel", str(args.kernel), "--slot", args.slot,
                                    "--attempt", args.attempt))
            status = subprocess.run(command, stdout=out, stderr=subprocess.STDOUT, env=env).returncode
            with (args.output / "guard.exit").open("x", encoding="ascii") as output:
                output.write(f"{status}\n")
            if status:
                return status if status > 0 else 1
            with (args.output / ".accepted").open("xb") as output:
                output.write(read_regular(receipt, 64))
    write_records(args.output, args.bank,
                  subject=(args.slot, args.attempt) if args.kernel else None,
                  linux=args.linux is not None)
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bank", type=lambda path: Path(path).absolute())
    parser.add_argument("output", type=lambda path: Path(path).absolute())
    modes = parser.add_mutually_exclusive_group(required=True)
    modes.add_argument("--linux", type=lambda path: Path(path).absolute())
    modes.add_argument("--esp", type=lambda path: Path(path).absolute())
    parser.add_argument("--rootfs", type=lambda path: Path(path).absolute())
    parser.add_argument("--kernel", type=lambda path: Path(path).absolute())
    parser.add_argument("--slot")
    parser.add_argument("--attempt")
    parser.add_argument("--worker", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if bool(args.esp) != bool(args.rootfs):
        parser.error("--esp and --rootfs must be paired")
    if any(value is not None for value in (args.kernel, args.slot, args.attempt)):
        if (not args.esp or not args.kernel or not SLOT.fullmatch(args.slot or "")
                or not ATTEMPT.fullmatch(args.attempt or "")):
            parser.error("subject mode requires --esp/--rootfs, --kernel, --slot and --attempt")
    return run_worker(args) if args.worker else launch(args)


if __name__ == "__main__":
    raise SystemExit(main())
