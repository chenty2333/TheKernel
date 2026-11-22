"""Guarded evaluator runner for unchanged, privately supplied stock app workloads."""

import argparse
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile

from app_judge import (
    ACCEPTED, ATTEMPT, FRAME_FILES, SLOT, binding_fields, load_anchor, load_calibrated,
    project_cases, report_from_console,
)

SRC = Path(__file__).resolve().parent
REPO = SRC.parents[1]
sys.path.insert(0, str(REPO))
from tools.dev.host_timing_guard import refuse_if_busy
from tools.qemu_runner.boot_artifacts import (
    validate_linux_boot, validate_linux_esp_kernel, validate_thekernel_esp_kernel,
)
from tools.qemu_runner.kernel_benchmark import SHELL_MARKER
from tools.qemu_runner.model import Interaction, RunLimits
from tools.qemu_runner.runner import RunConfig, run

GUEST = "/opt/round4-app-judge"
INIT = "/etc/thekernel/shell-init.sh"
def guard_lane(args):
    # A physical output parent belongs to a single evaluator; two formal
    # attempts never share mutable guests or this mutex.
    return f"app-{args.output.parent.stat().st_ino}"
JOB_SECONDS = "330"
RESULTS = Path.home() / "Documents/TheKernel/abi-results/round4"


def write_json(path, data):
    import json
    with path.open("x") as output:
        json.dump(data, output, sort_keys=True, indent=2)
        output.write("\n")


def edit(root, command):
    process = subprocess.run(["debugfs", "-w", "-R", command, root], check=True, capture_output=True, text=True)
    diagnostics = [line for line in process.stderr.splitlines() if not line.startswith("debugfs ")]
    if diagnostics:
        raise RuntimeError(f"Could not stage evaluator file: {command}: {diagnostics}")


def install(root, source, target, mode):
    edit(root, f"write {source} {target}")
    edit(root, f"set_inode_field {target} mode {mode}")
    captured = subprocess.check_output(["debugfs", "-R", f"cat {target}", root], stderr=subprocess.DEVNULL)
    if captured != source.read_bytes():
        raise RuntimeError(f"Wrong bytes staged for {target}")


def stage_disk(root, args):
    edit(root, f"rm {INIT}")
    install(root, SRC / "guest_evaluator_init.sh", INIT, "0100755")
    edit(root, f"mkdir {GUEST}")
    for name in ("workload.sh", "workload.py"):
        install(root, args.anchor / name, f"{GUEST}/{name}", "0100444")
    install(root, SRC / "app_judge_guest.py", f"{GUEST}/capture.py", "0100444")
    install(root, SRC / "app_trace_start.py", f"{GUEST}/app_trace_start.py", "0100444")
    install(root, args.observer, f"{GUEST}/app_route", "0100555")


def run_guest(args, work):
    if (os.environ.get("ROUND4_GUARD_PID") != str(os.getppid())
            or os.environ.get("THEKERNEL_LOCAL_LANE") != guard_lane(args)):
        raise RuntimeError("App VM runner must be a direct child of its timing guard")
    refuse_if_busy()
    binding = None
    if args.target == "linux":
        anchor, py = load_anchor(args.anchor)
    else:
        anchor, py = load_calibrated(args.anchor, args.linux_anchor)
        binding = {"slot": args.slot, "attempt": args.attempt, "nonce": secrets.token_hex(16)}
    if args.observer_receipt.read_bytes() != ACCEPTED:
        raise RuntimeError("App observer not built through accepted host timing guard")
    current = args.output
    current.mkdir(mode=0o700)
    write_json(current / "artifact-inputs.json", {"kernel": str(args.kernel), "esp": str(args.esp)})
    boot_commands = current / "commands"
    suffix = ""
    if binding is not None:
        suffix = " " + " ".join(binding_fields(binding, (args.slot, args.attempt)))
        write_json(current / "subject-binding.json", binding)
    with boot_commands.open("x") as f:
        f.write(f"/usr/bin/python3 -IB {GUEST}/capture.py{suffix}\n/bin/busybox poweroff -f\nexit\n")
    console_path = current / "console.log"
    with tempfile.TemporaryDirectory(prefix="real-apps-", dir=work / "scratch") as temp:
        guest = Path(temp)
        disk, kernel, esp = (guest / name for name in ("disk.ext4", "kernel", "boot.esp"))
        for src, dst in ((args.rootfs, disk), (args.kernel, kernel), (args.esp, esp)):
            subprocess.run(["cp", "--reflink=always", "--", src, dst], check=True)
            dst.chmod(0o600)
        stage_disk(disk, args)
        if args.target == "linux":
            validate_linux_esp_kernel(kernel, esp)
        else:
            validate_thekernel_esp_kernel(kernel, esp)
        refuse_if_busy()
        result = run(RunConfig(
            arch="x86_64", kernel=kernel, esp=esp, rootfs=disk, rootfs_mode="rw",
            workdir=current, log_path=console_path, input_path=boot_commands,
            limits=RunLimits(total_timeout_secs=210),
            interaction=Interaction(interactive=True, input_after_marker=SHELL_MARKER,
                                    input_line_after_marker=SHELL_MARKER),
            memory="1G", cpus=2, accel="kvm", graphics_profile="headless",
        ))
    console = console_path.read_bytes()
    valid = result.guest_clean_shutdown and not result.error_message and not result.runner_termination_reason
    if args.target == "linux":
        try:
            validate_linux_boot(console.decode(errors="replace").replace("\r", ""), console_path)
        except ValueError:
            valid = False
    else:
        valid = valid and b"THEKERNEL_PLATFORM_SERVICES_READY" in console
    frames, report = report_from_console(console, anchor, py, bool(valid), binding)
    for case, files in frames.items():
        leaf = current / case
        leaf.mkdir()
        for field, data in files.items():
            (leaf / FRAME_FILES[field]).write_bytes(data)
    write_json(current / "observations.json", report)
    write_json(current / "cases.provisional.json", project_cases(report))
    if not all(report[key] for key in ("guest_valid", "python_identified", "guest_protocol_complete")):
        raise RuntimeError(f"Unaccepted raw app capture: {result}")
    if args.target == "linux" and set(project_cases(report).values()) != {"agree"}:
        raise RuntimeError("Updated route collector failed to match the frozen Linux app anchor")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=("thekernel", "linux"), required=True)
    for label in ("kernel", "esp", "rootfs", "anchor", "observer", "observer-receipt", "output", "receipt"):
        parser.add_argument("--" + label, type=Path, required=True)
    parser.add_argument("--linux-anchor", type=Path)
    parser.add_argument("--slot")
    parser.add_argument("--attempt")
    parser.add_argument("--guard-child", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.target == "thekernel":
        if (args.linux_anchor is None or not SLOT.fullmatch(args.slot or "")
                or not ATTEMPT.fullmatch(args.attempt or "")):
            parser.error("TheKernel evaluation needs a current Linux anchor and opaque slot/attempt")
        args.linux_anchor = args.linux_anchor.resolve(strict=True)
    elif any((args.linux_anchor, args.slot, args.attempt)):
        parser.error("Linux calibration is not a subject capture")
    host_state = Path(os.environ["THEKERNEL_STATE_DIR"]).resolve(strict=True)
    work = host_state / "round4"
    args.output = args.output.resolve()
    args.receipt = args.receipt.resolve()
    permitted = (RESULTS / "experiment", RESULTS / "continuation/app-judge")
    if (not any(args.output.is_relative_to(p) and args.output != p for p in permitted)
            or args.output.exists() or not args.output.parent.is_dir()
            or not args.receipt.is_relative_to(work) or args.receipt.exists()):
        parser.error("Use new evaluator output and receipt paths in the private trees")
    for key in ("kernel", "esp", "rootfs", "anchor", "observer", "observer_receipt"):
        setattr(args, key, getattr(args, key).resolve(strict=True))
    os.umask(0o077)
    if args.guard_child:
        run_guest(args, work)
        return 0
    if not (Path.home() / ".cache/host-timing").is_dir():
        parser.error("The live OS/12 timing directory is missing")
    command = [sys.executable, "-B", REPO / "tools/dev/host_timing_guard.py",
               "--budget-seconds", JOB_SECONDS, "--accept", args.receipt,
               sys.executable, "-B", Path(__file__).resolve(), "--guard-child", *sys.argv[1:]]
    with tempfile.TemporaryDirectory(prefix="app-guard-", dir=work / "scratch") as tmp:
        scratch = Path(tmp)
        with (scratch / "stdout").open("xb") as out, (scratch / "stderr").open("xb") as err:
            rc = subprocess.run(command, stdout=out, stderr=err,
                                env={**os.environ, "THEKERNEL_LOCAL_LANE": guard_lane(args)}).returncode
        args.output.mkdir(exist_ok=True)
        for label in ("stdout", "stderr"):
            with (scratch / label).open("rb") as source, (args.output / f"guard.{label}").open("xb") as out:
                shutil.copyfileobj(source, out)
    (args.output / "guard.exit").write_text(f"{rc}\n")
    if rc == 0 and args.receipt.is_file() and args.receipt.read_bytes() == ACCEPTED:
        (args.output / "cases.provisional.json").rename(args.output / "cases.json")
        with (args.output / ".accepted").open("xb") as out:
            out.write(args.receipt.read_bytes())
        print(f"App judge accepted: {args.output}")
        return 0
    print(f"App judge unscored (guard exit {rc}): {args.output}")
    return rc or 1


if __name__ == "__main__":
    raise SystemExit(main())
