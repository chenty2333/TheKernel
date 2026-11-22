"""Replay one preselected historical product snapshot per ISO week."""

from __future__ import annotations

import argparse
import base64
import csv
from datetime import datetime, timedelta, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tomllib

REPO = Path(__file__).resolve().parents[2]
TIP = "296040a3eb82f20fc7f51afebc78a3f61f0c34bf"
RETIRED_CAPTURE = "f72dd77dbd7303f9cf3fbc76b2f66a268f4d29ab"
STOPPED_LEGACY_BOOT = "9363a3b160906e36a674e801d28bf0a6261c9e86"
HOLD_ADJACENT_BOOT = "d9fa8f738725336ef6114500d7ac59a8c0f649bf"
# The oldest independently completed full-corpus historical capture. Do not
# assume that an unmeasured ancestor safely runs that corpus after a guest
# stopped in the adjacent week. Such ancestors receive a normal boot only.
EARLIEST_CAPTURE_WEEK = "2026-09-28"
STATE = Path.home() / ".cache/thekernel-targets/refactor-engineering"
ROUND4 = STATE / "round4"
CACHE = ROUND4 / "history-replay"
CARGO_INPUTS = {
    revision: CACHE / bundle
    for bundle, revisions in (
        ("legacy-cargo-2025/attempt-2", ("d9fa8f73", "9363a3b1", "dbbaea9f")),
        ("june-x86-cargo", ("c52dc6f7", "6a11fdb6")),
    )
    for revision in revisions
}
DURABLE = Path.home() / "Documents/TheKernel/abi-results/round4"
OUT = DURABLE / "continuation/history"
TOOL = Path(__file__).resolve()
GUARD = REPO / "tools/dev/host_timing_guard.py"
SPEC = REPO / "abi/linux-x86_64"
WHOLE = ROUND4 / "extended-whole-cohort"
CONTROLS = ROUND4 / "expanded-inputs"
ORACLE = DURABLE / "calibration/extended-435-linux"
ROOTFS = STATE / "abi-work/rootfs.img"
WORKTREES = REPO.parent / "abi-history"
JST = timezone(timedelta(hours=9))
CONTROL_NAMES = ("rt_sigtimedwait", "fd_table", "pwrite64", "fchdir")
MIN_FREE = 20 * (1 << 30)
STAGE_SECONDS = {"build": 900, "boot": 315}
START_MEMORY_KIB = {"build": 12 << 20, "boot": 6 << 20}
ACTIVE_MEMORY_KIB = 4 << 20
COMPANIONS = {
    "thekernel-ax": ("ax", "THEKERNEL_AX_REF"),
    "thekernel-linux-abi": ("linux_abi", "THEKERNEL_LINUX_ABI_REF"),
    "vISA": ("visa", "VISA_REF"),
}
# The two historical snapshots declaring the floating "nightly" alias use the
# first dated nightly pinned by the next selected snapshot (already installed).
FLOATING_NIGHTLY = "nightly-2026-08-23"


def checked(*argv, **kwargs):
    return subprocess.run(argv, check=True, **kwargs)


def git(tree, *args):
    return subprocess.check_output(["git", "-C", tree, *args], text=True).strip()


def sunday_weeks():
    # git log yields first-parent chain order: the first in the bucket is
    # the chain's last snapshot in that calendar week, regardless of author date.
    rows = git(REPO, "log", "--first-parent", "--format=%H %ct", TIP).splitlines()
    return weekly_rows(rows)


def weekly_rows(rows):
    latest = {}
    for row in rows:
        commit, ts = row.split()
        day = datetime.fromtimestamp(int(ts), JST).date()
        monday = day - timedelta(days=day.weekday())
        latest.setdefault(monday, (commit, day.isoformat()))
    result = []
    week = min(latest)
    last = None
    while week <= max(latest):
        selected = week in latest
        if selected:
            last = latest[week]
        assert last is not None
        result.append((week.isoformat(), (week + timedelta(days=6)).isoformat(),
                       last[0], last[1], "selected" if selected else "carried"))
        week += timedelta(days=7)
    return result


FIELDS = ("monday_jst", "sunday_jst", "revision", "committer_day_jst", "selection")


def cohort():
    import io
    result = io.StringIO(newline="")
    writer = csv.writer(result, delimiter="\t", lineterminator="\n")
    writer.writerow(FIELDS)
    writer.writerows(sunday_weeks())
    return result.getvalue()


def lock_cohort():
    OUT.mkdir(parents=True, exist_ok=True, mode=0o700)
    p = OUT / "weekly-cohort.tsv"
    if p.exists():
        if p.read_text() != cohort():
            raise ValueError("immutable weekly selection disagrees")
    else:
        with p.open("x") as stream:
            stream.write(cohort())


def controls_passed(path):
    expected = "".join(f"ERRNO_CONTROL {name} pass\n" for name in CONTROL_NAMES)
    return (path / "controls.exit").read_bytes() == b"0\n" and (
        (path / "controls.stdout").read_bytes() == (expected + "ERRNO_CONTROLS_COMPLETE\n").encode()
    )


def verify_frozen():
    if not all(p.is_file() for p in (WHOLE / ".accepted", CONTROLS / ".accepted", ORACLE / "timing.accepted")):
        raise ValueError("frozen compilation and oracle receipts are required")
    a = (WHOLE / "registry.json").read_bytes()
    b = (ORACLE / "registry.json").read_bytes()
    cal = json.loads((ORACLE / "classification.stdout").read_bytes())
    if (a != b or len(json.loads(a)["cases"]) != 435
            or (cal["observations"], cal["agree"], cal["disagreements"]) != (435, 435, [])):
        raise ValueError("oracle did not calibrate this exact 435-case cohort")
    if not controls_passed(ORACLE) or (ORACLE / "exit").read_bytes() != b"0\n":
        raise ValueError("frozen Linux reference controls or exit did not pass")


def paths(revision, attempt=1):
    short = revision[:12]
    tree, cache, output = WORKTREES / short, CACHE / short, OUT / short
    if attempt > 1:
        suffix = f"attempt-{attempt}"
        tree, cache, output = (WORKTREES / f"{short}-{suffix}", cache / suffix, output / suffix)
    return tree, cache, output


class Deferred(RuntimeError):
    """Admission failed without starting further host work."""


def available_memory():
    memory = re.search(r"^MemAvailable:\s+([0-9]+) kB$",
                       Path("/proc/meminfo").read_text(), re.MULTILINE)
    return int(memory[1]) if memory else 0


def admit(stage, *, whole=False):
    now = datetime.now(JST)
    close = now.replace(hour=21, minute=58, second=0, microsecond=0)
    seconds = sum(STAGE_SECONDS.values()) + 10 if whole else STAGE_SECONDS[stage] + 5
    if now.hour < 10 or (close - now).total_seconds() < seconds:
        raise Deferred("insufficient daytime window for this attempt")
    if available_memory() < START_MEMORY_KIB[stage]:
        raise Deferred(f"insufficient host memory before {stage}")
    status = subprocess.run([sys.executable, "-I", "-B", GUARD, "--status"], capture_output=True, text=True)
    if status.returncode:
        raise Deferred(status.stderr.strip() or "timing guard deferred admission")


def run_stage(revision, stage, attempt):
    _, cache, output = paths(revision, attempt)
    receipt = cache / f"{stage}.accepted"
    assert cache.is_dir() and output.is_dir()
    with (output / f"{stage}.stdout").open("xb") as out, (output / f"{stage}.stderr").open("xb") as err:
        proc = subprocess.Popen(
            [sys.executable, "-I", "-B", GUARD, "--budget-seconds", str(STAGE_SECONDS[stage]),
             "--accept", receipt, sys.executable, "-I", "-B", TOOL,
             "--inner", stage, "--attempt", str(attempt), revision],
            env={**os.environ, "THEKERNEL_STATE_DIR": str(STATE), "THEKERNEL_LOCAL_LANE": "history-replay"},
            stdout=out, stderr=err,
        )
        try:
            while True:
                try:
                    rc = proc.wait(timeout=2)
                    break
                except subprocess.TimeoutExpired:
                    if available_memory() < ACTIVE_MEMORY_KIB:
                        (output / f"{stage}.stop-reason").write_text("insufficient host memory\n")
                        proc.terminate()
                        rc = proc.wait()
                        break
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait()
    (output / f"{stage}.exit").write_text(f"{rc}\n")
    if rc == 0:
        shutil.copyfile(receipt, output / receipt.name)
    return rc


def run_snapshot(revision, attempt):
    if revision in (RETIRED_CAPTURE, STOPPED_LEGACY_BOOT):
        raise Deferred("historical capture retired; no repeat")
    admit("build", whole=True)
    _, cache, output = paths(revision, attempt)
    if output.exists():
        return "existing"
    if shutil.disk_usage(STATE).free < MIN_FREE:
        raise ValueError("history replay storage reserve below 20 GiB")
    cache.mkdir(parents=True, mode=0o700)
    output.mkdir(mode=0o700)
    (output / "revision").write_text(revision + "\n")
    rc = run_stage(revision, "build", attempt)
    if rc == 0:
        if revision == HOLD_ADJACENT_BOOT:
            verdict = "build-only-boot-held"
        elif (output / "boot-transport").read_text().strip() == "no-safe-shell":
            verdict = "build-only-no-shell"
        else:
            try:
                admit("boot")
            except Deferred as error:
                (output / "boot.stop-reason").write_text(str(error) + "\n")
                verdict = "deferred-before-boot"
            else:
                rc = run_stage(revision, "boot", attempt)
                if rc == 0:
                    verdict = (output / "outcome").read_text().strip()
                else:
                    verdict = stopped_stage(output, "boot", rc) or {
                        35: "capture-failed", 37: "build-only-boot-held"
                    }.get(rc, "boot-failed")
    else:
        verdict = stopped_stage(output, "build", rc) or {
            33: "toolchain-unavailable", 34: "build-entrypoint-unavailable",
            36: "source-dependency-unavailable",
        }.get(rc, classify_build_failure(output))
    (output / "status").write_text(verdict + "\n")
    return verdict


def stopped_stage(output, stage, rc):
    stderr = (output / f"{stage}.stderr").read_text(errors="replace")
    if (output / f"{stage}.stop-reason").is_file():
        return f"memory-discarded-{stage}"
    if any(line.startswith("deferred:") for line in stderr.splitlines()):
        return f"deferred-before-{stage}"
    if rc == 75:
        if "declared work budget expired" in stderr:
            return f"budget-discarded-{stage}"
        return f"timing-discarded-{stage}"
    if rc in (-15, -2, 130, 143):
        return f"cancelled-{stage}"
    return None


def offline_miss(stderr):
    return any(marker in stderr for marker in (
        "attempting to make an HTTP request, but --offline", "but you are in the offline mode",
        "you're using offline mode (--offline)", "cannot download files because --offline",
    ))


def classify_build_failure(output):
    stderr = (output / "build.stderr").read_text(errors="replace")
    if offline_miss(stderr):
        return "offline-dependency-unavailable"
    if (re.search(r"required input tree missing: \.\./(?:thekernel-|vISA/)", stderr)
            or "PLAT_CONFIG= is not a valid platform configuration file" in stderr):
        return "source-dependency-unavailable"
    if "no usable cross toolchain found for architecture x86_64" in stderr:
        return "native-toolchain-unavailable"
    if (("patch location " in stderr and "does not contain packages matching" in stderr)
            or ("failed to select a version for `thekernel-" in stderr
                and "does not have that feature" in stderr
                and "CI_COMPANION " in (output / "build.stdout").read_text(errors="replace"))):
        return "pinned-source-incompatible"
    return "build-failed"


def next_attempt(revision):
    attempt = 1
    while paths(revision, attempt)[2].exists():
        attempt += 1
    return attempt


def print_report():
    counts = ("observations", "scored_match", "target_difference", "documented_unsupported")
    writer = csv.writer(sys.stdout, delimiter="\t", lineterminator="\n")
    writer.writerow((*FIELDS, "attempt", "boot_transport", "status", *counts))
    for row in sunday_weeks():
        revision = row[2]
        attempt = next_attempt(revision) - 1
        if not attempt:
            writer.writerow((*row, "", "", "unattempted", *("" for _ in counts)))
            continue
        _, _, output = paths(revision, attempt)
        transport = (output / "boot-transport").read_text().strip() if (output / "boot-transport").is_file() else ""
        if not transport and (output / "build.accepted").is_file():
            # Initial attempts used the original, UEFI-only adapter.
            transport = "q35-uefi"
        verdict = (output / "status").read_text().strip() if (output / "status").is_file() else "no-terminal-status"
        if revision in (RETIRED_CAPTURE, STOPPED_LEGACY_BOOT) and verdict == "boot-failed":
            verdict = "guest-stopped"
        if revision == HOLD_ADJACENT_BOOT and verdict == "boot-failed" and (
                (output / "boot.exit").read_text().strip() == "37"):
            verdict = "build-only-boot-held"
        if verdict == "build-failed":
            verdict = classify_build_failure(output)
        scored = {}
        if verdict in ("all-match", "differences", "unscored", "boot-only-safety-hold"):
            if not all((output / f"{phase}.accepted").is_file() for phase in ("build", "boot")):
                raise ValueError(f"missing timing receipts for {revision} attempt {attempt}")
        if verdict in ("all-match", "differences", "unscored"):
            summary = (output / "comparison.stdout").read_text().splitlines()[-1]
            scored = dict(re.findall(r"([a-z_]+)=([0-9]+)", summary))
            if scored.get("observations") != "435":
                raise ValueError(f"comparison did not score the 435-case cohort: {revision}")
        writer.writerow((*row, attempt, transport, verdict, *(scored.get(key, "") for key in counts)))


def supports_direct_x86(manifest, qemu_make):
    if not {"qemu", "smp"} <= set(manifest.get("features", {})):
        return False
    return any(
        re.match(r"^qemu_args-x86_64\s*:=", line) and "-kernel $(OUT_ELF)" in line
        for line in qemu_make.replace("\\\n", " ").splitlines()
    )


def supports_direct_shell(manifest, qemu_make):
    return "boot-shell" in manifest.get("features", {}) and supports_direct_x86(manifest, qemu_make)


def allow_capture(revision):
    return revision != RETIRED_CAPTURE and any(
        week >= EARLIEST_CAPTURE_WEEK and chosen == revision and kind == "selected"
        for week, _, chosen, _, kind in sunday_weeks()
    )


def sibling_refs(names, config, workflow):
    pins = {}
    for name in names:
        key, env = COMPANIONS[name]
        if config:
            source = tomllib.loads(config)["source"][key]
            if source["path"] != name or source["repository"] != f"chenty2333/{name}":
                raise ValueError(f"companion source is not the checked-in {name} CI input")
            values = {source["ref"]}
        else:
            values = set(re.findall(rf"^[ \t]+{env}:[ \t]*([0-9a-f]{{40}})$", workflow, re.MULTILINE))
            values.update(re.findall(rf"repository: chenty2333/{name}\n[ \t]+ref: ([0-9a-f]{{40}})", workflow))
        if len(values) != 1 or not re.fullmatch(r"[0-9a-f]{40}", next(iter(values), "")):
            raise ValueError(f"no unambiguous historical CI revision for {name}")
        pins[name] = values.pop()
    return pins


def stage_siblings(tree, checkout_root, names):
    config = tree / "config/source-combination.toml"
    workflow = tree / ".github/workflows/ci.yml"
    refs = sibling_refs(names, config.read_text() if config.is_file() else "",
                        workflow.read_text() if workflow.is_file() else "")
    for name, pin in refs.items():
        source = Path.home() / "Desktop" / name
        if git(source, "rev-parse", "--verify", pin + "^{commit}") != pin:
            raise ValueError(f"pinned local companion revision unavailable: {name}")
        target = checkout_root / name
        target.mkdir()
        print(f"CI_COMPANION {name} {pin}", flush=True)
        # Stream only the immutable selected tree; no tracking ref or worktree
        # in the original companion repository is changed.
        with subprocess.Popen(["git", "-C", source, "archive", pin], stdout=subprocess.PIPE) as archive:
            checked("tar", "-x", "--no-same-owner", "-C", target, stdin=archive.stdout)
            if archive.wait():
                raise ValueError(f"failed to materialize pinned companion source: {name}")


def direct_platform_config(tree, product):
    # These older Makefiles ask cargo-axplat to find this default package.
    # Recover the exact same config from the existing locked crate when the
    # historical resolver cannot enumerate its workspace on the current host.
    name = "axplat-x86-pc"
    lock = tomllib.loads((tree / "Cargo.lock").read_text())
    packages = [pkg for pkg in lock["package"] if pkg["name"] == name]
    if len(packages) != 1 or packages[0].get("source") != "registry+https://github.com/rust-lang/crates.io-index":
        raise ValueError("no uniquely locked registry package for the historical x86 platform")
    pkg = packages[0]
    stem = f"{name}-{pkg['version']}"
    root = Path.home() / ".cargo/registry/cache"
    for archive in sorted(root.glob(f"index.crates.io-*/{stem}.crate")):
        with archive.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != pkg.get("checksum"):
                continue
        with tarfile.open(archive, "r:gz") as contents:
            member = contents.getmember(f"{stem}/axconfig.toml")
            if not member.isfile() or member.size > 64 * 1024:
                raise ValueError("invalid locked x86 platform config member")
            with contents.extractfile(member) as stream:
                data = stream.read()
        config = tomllib.loads(data.decode("utf-8"))
        if (config.get("package"), config.get("arch"), config.get("platform")) != (name, "x86_64", "x86-pc"):
            raise ValueError("locked config does not describe the selected x86 platform")
        path = product / "locked-x86-platform.toml"
        path.write_bytes(data)
        return path
    raise ValueError("locked x86 platform archive is absent from the offline cache")


def build(revision, attempt):
    tree, cache, output = paths(revision, attempt)
    manifest_text = git(REPO, "show", revision + ":Cargo.toml")
    siblings = sorted(set(re.findall(r'path\s*=\s*"\.\./([^/"]+)/', manifest_text)) & COMPANIONS.keys())
    WORKTREES.mkdir(mode=0o700, exist_ok=True)
    if siblings:
        checkout_root = tree
        checkout_root.mkdir()
        tree = checkout_root / "TheKernel"
    if not tree.exists():
        checked("git", "-C", REPO, "worktree", "add", "--detach", tree, revision)
    if git(tree, "rev-parse", "HEAD") != revision or git(tree, "status", "--porcelain"):
        raise ValueError("historical checkout is not a clean detached snapshot")
    cli = tree / "tools/thekernel.py"
    make = tree / "Makefile"
    make_shell = make.is_file() and re.search(r"^kernel-x86_64-shell:", make.read_text(), re.MULTILINE)
    # The July lower-level Make runner supported handing an x86 ELF to
    # QEMU -kernel although the public Make wrapper only exposed rv/la.
    # Require the source's boot-shell feature; the older evaluator init
    # otherwise executes workloads unrelated to this fixed cohort.
    manifest = tomllib.loads(manifest_text)
    qemu = tree / "make/qemu.mk"
    qemu_make = qemu.read_text() if qemu.is_file() else ""
    legacy_x86 = supports_direct_x86(manifest, qemu_make)
    legacy_shell = supports_direct_shell(manifest, qemu_make)
    if not (cli.is_file() or make_shell or legacy_x86):
        print("No audited x86 build path in the historical source", file=sys.stderr)
        return 34
    declared = tomllib.loads((tree / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
    tc = FLOATING_NIGHTLY if declared == "nightly" else declared
    env = {
        "HOME": str(Path.home()), "PATH": f"{Path.home()}/.cargo/bin:/usr/local/bin:/usr/bin:/bin",
        "THEKERNEL_STATE_DIR": str(cache / "product"), "CARGO_TARGET_DIR": str(cache / "target"),
        "CARGO_NET_OFFLINE": "true", "CARGO_CACHE_AUTO_CLEAN_FREQUENCY": "never",
        "CARGO_BUILD_JOBS": "2", "RUSTUP_TOOLCHAIN": tc, "AX_LOG": "info",
        "AX_BACKTRACE": "n", "TMPDIR": str(cache / "tmp"), "PYTHONDONTWRITEBYTECODE": "1",
        "LC_ALL": "C.UTF-8",
    }
    private_toolchain = CACHE / "toolchains" / tc
    for candidate in (private_toolchain, *sorted(private_toolchain.glob("attempt-*"))):
        if (candidate / ".accepted").is_file():
            env["RUSTUP_HOME"] = str(candidate / "rustup")
    private_cargo = CARGO_INPUTS.get(revision[:8])
    if private_cargo is not None and (private_cargo / ".accepted").is_file():
        env["CARGO_HOME"] = str(private_cargo / "cargo")
        print("CI_ARCHIVES private lock-verified crates.io source cache", flush=True)
    (cache / "tmp").mkdir()
    (output / "toolchain").write_text(tc + "\n")
    (output / "declared-toolchain").write_text(declared + "\n")
    tc_status = subprocess.run(["rustup", "run", tc, "rustc", "--version"], env=env, cwd=tree).returncode
    if tc_status:
        return 33
    if siblings:
        try:
            stage_siblings(tree, checkout_root, siblings)
        except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as failure:
            print(f"Cannot stage historical companion prerequisites: {failure}", file=sys.stderr)
            return 36
    transport = "q35-uefi"
    if cli.is_file():
        help_text = subprocess.check_output([sys.executable, "-B", cli, "build", "--help"],
                                            cwd=tree, env=env, text=True)
        native_profile = ("--profile", "--memory", "--smp")
        if not all(option in help_text for option in native_profile):
            print("No audited shell profile for this product CLI", file=sys.stderr)
            return 34
        argv = [sys.executable, "-B", cli, "build", "--profile", "shell", "--memory", "1G", "--smp", "4"]
        if "--rootfs-transport" in help_text and "--rootfs" in help_text:
            argv += ["--rootfs", ROOTFS, "--rootfs-transport", "drive"]
            esp_name = "kernel-x86_64-drive.esp"
        elif revision.startswith("b09a4773bec7"):
            # Its shipped GRUB and ESP script leave rootfs on the virtio
            # drive; later CLIs make that transport an explicit option.
            esp_name = "kernel-x86_64.esp"
        else:
            print("No audited drive-type shell ESP for this product CLI", file=sys.stderr)
            return 34
        if "--platform" in help_text:
            argv += ["--platform", "q35-uefi"]
        if "--toolchain" in help_text:
            argv += ["--toolchain", "none"]
        print("BUILD_ARGS", *argv, flush=True)
        checked(*argv, cwd=tree, env=env, timeout=1800)
        candidates = [(esp.with_name("kernel-x86_64"), esp)
                      for esp in (cache / "product").rglob(esp_name)
                      if esp.with_name("kernel-x86_64").is_file()]
    elif make_shell:
        # The native Make recipe's Q35 configuration is 1 GiB, four CPUs.
        argv = ["make", "kernel-x86_64-shell"]
        print("BUILD_ARGS", *argv, flush=True)
        checked(*argv, cwd=tree, env=env, timeout=1800)
        candidates = [(cache / "product/shell/kernel-x86_64", cache / "product/uefi/shell-x86_64.esp")]
    else:
        transport = "q35-bios-direct" if legacy_shell else "no-safe-shell"
        product = cache / "product"
        kernel_dir = product / "kernels"
        kernel_dir.mkdir(parents=True)
        try:
            platform = direct_platform_config(tree, product)
        except (OSError, ValueError, KeyError, tarfile.TarError) as failure:
            print(f"Cannot resolve locked native platform: {failure}", file=sys.stderr)
            return 36
        argv = ["make", "-C", tree / "make", f"A={tree}", "ARCH=x86_64",
                f"STATE_DIR={product}", f"TARGET_DIR={cache / 'target'}",
                f"OUT_DIR={kernel_dir}", f"OUT_CONFIG={product / 'axconfig.toml'}",
                f"PLAT_CONFIG={platform}",
                "MEM=1G", "SMP=4", "BLK=y", "BUS=pci", "NO_AXSTD=y",
                "AX_LIB=axfeat", "verbose=--locked",
                "APP_FEATURES=qemu boot-shell smp" if legacy_shell else "APP_FEATURES=qemu smp"]
        # The archived ext4 build explicitly supports these environment tools.
        # Fedora supplies native x86-64 GNU tools without Debian's triple aliases.
        native_make = (tree / "make/build.mk").read_text()
        build_goal = "build-elf-fast" if re.search(r"^build-elf-fast:", native_make, re.MULTILINE) else "build"
        if build_goal == "build-elf-fast":
            argv.extend(f"{key}=/usr/bin/{binary}" for key, binary in (
                ("CC", "gcc"), ("CXX", "g++"), ("AS", "as"), ("AR", "ar"),
                ("OBJCOPY", "objcopy"), ("OBJDUMP", "objdump"), ("SIZE", "size"),
            ))
        for goal in ("defconfig", build_goal):
            print("BUILD_ARGS", *argv, goal, flush=True)
            checked(*argv, goal, cwd=tree, env=env, timeout=1800)
        candidates = [(kernel, None) for kernel in kernel_dir.glob("*.elf")]
    if len(candidates) != 1 or not all(p is None or p.is_file() for p in candidates[0]):
        raise ValueError("historical build did not yield one known private artifact set")
    (cache / "artifacts.json").write_text(json.dumps([str(p) if p else None for p in candidates[0]]) + "\n")
    (output / "boot-transport").write_text(transport + "\n")
    return 0


def debugfs(image, command):
    proc = subprocess.run(["debugfs", "-w", "-R", command, image], check=True, capture_output=True, text=True)
    if any(line and not line.startswith("debugfs ") for line in proc.stderr.splitlines()):
        raise ValueError(f"rootfs mutation failed: {command}: {proc.stderr}")


def install(image, src, dest):
    debugfs(image, f"write {src} {dest}")
    debugfs(image, f"set_inode_field {dest} mode 0100755")


def guest_script():
    body = """#!/bin/sh
set -eu
capture_dir=$(/bin/busybox mktemp -d /tmp/round4-capture.XXXXXXXX)
private_cwd=$(/bin/busybox mktemp -d /tmp/round4-cwd.XXXXXXXX)
cd "$private_cwd"
"""
    for lane, exe in (("CONTROL", "controls"), ("FIXTURE", "fixture")):
        body += f'''
rc=0
/round4-{exe} >"$capture_dir/{lane}.out" 2>"$capture_dir/{lane}.err" </dev/null || rc=$?
'''
        for key, ext in (("STDOUT", "out"), ("STDERR", "err")):
            body += f'''
echo ROUND4_{lane}_{key}_BEGIN
/bin/busybox base64 "$capture_dir/{lane}.{ext}"
echo ROUND4_{lane}_{key}_END
'''
        body += f"printf 'ROUND4_{lane}_EXIT=%s\\n' \"$rc\"\n"
    return body


def read_frames(console, output):
    lines = console.read_bytes().replace(b"\r", b"").split(b"\n")
    previous = -1
    for lane, prefix in (("CONTROL", "controls."), ("FIXTURE", "")):
        for key in ("STDOUT", "STDERR"):
            begin, end = (f"ROUND4_{lane}_{key}_{x}".encode() for x in ("BEGIN", "END"))
            if not (lines.count(begin) == lines.count(end) == 1
                    and previous < lines.index(begin) < lines.index(end)):
                raise ValueError(f"invalid {lane} {key} transport")
            data = base64.b64decode(b"".join(lines[lines.index(begin) + 1:lines.index(end)]), validate=True)
            (output / f"{prefix}{key.lower()}").write_bytes(data)
            previous = lines.index(end)
        matches = [(i, match) for i, line in enumerate(lines)
                   if (match := re.fullmatch(rb"ROUND4_" + lane.encode() + rb"_EXIT=(0|[1-9][0-9]{0,2})", line))]
        if len(matches) != 1 or matches[0][0] <= previous or int(matches[0][1][1]) > 255:
            raise ValueError(f"invalid {lane} exit transport")
        previous = matches[0][0]
        (output / f"{prefix}exit").write_bytes(matches[0][1][1] + b"\n")


def boot(revision, attempt):
    if revision in (RETIRED_CAPTURE, STOPPED_LEGACY_BOOT):
        raise ValueError("historical capture retired; no repeat")
    if revision == HOLD_ADJACENT_BOOT:
        print("BIOS boot not launched following an adjacent ordinary guest stop.", file=sys.stderr)
        return 37
    sys.path.insert(0, str(REPO))
    from tools.qemu_runner.boot_artifacts import validate_thekernel_esp_kernel
    from tools.qemu_runner.kernel_benchmark import SHELL_MARKER
    from tools.qemu_runner.model import Interaction, RunLimits
    from tools.qemu_runner.runner import RunConfig, run

    _, cache, output = paths(revision, attempt)
    if (output / "boot-transport").read_text().strip() == "no-safe-shell":
        raise ValueError("historical evaluator-only init is not an admitted boot")
    capture = allow_capture(revision)
    if not (cache / "build.accepted").is_file():
        raise ValueError("build not admitted by guard")
    artifact, esp_path = json.loads((cache / "artifacts.json").read_text())
    kernel, esp = Path(artifact), Path(esp_path) if esp_path else None
    if esp is None:
        with kernel.open("rb") as stream:
            header = stream.read(20)
        if (len(header) != 20 or header[:7] != b"\x7fELF\x02\x01\x01"
                or struct.unpack_from("<HH", header, 16) != (2, 62)):
            raise ValueError("historical direct boot did not produce a native x86-64 executable ELF")
    else:
        validate_thekernel_esp_kernel(kernel, esp)
    disk = cache / "guest-rootfs.img"
    checked("cp", "--reflink=always", ROOTFS, disk)
    disk.chmod(0o600)
    marker = SHELL_MARKER
    if esp is None and revision.startswith("dbbaea9ff0ee"):
        # This one embedded boot-shell init names the same existing
        # BusyBox at an older rootfs path and prints a different prompt.
        # Do not add an evaluator support disk or execute its test plan.
        debugfs(disk, "mkdir /musl")
        debugfs(disk, "symlink /musl/busybox /bin/busybox")
        marker = "Entering TheKernel boot shell. Exit the shell to power off."
    command = output / "commands"
    if capture:
        script = cache / "guest.sh"
        script.write_text(guest_script())
        install(disk, WHOLE / "probe", "/round4-fixture")
        install(disk, CONTROLS / "errno-controls", "/round4-controls")
        install(disk, script, "/round4-guest")
    else:
        (output / "probe-policy").write_text("ordinary boot only; no independently qualified capture\n")
    command.write_text(("/bin/busybox sh /round4-guest\n" if capture else "") +
                       "/bin/busybox poweroff -f\nexit\n")
    console = output / "console.log"
    result = run(RunConfig(
        arch="x86_64", kernel=kernel, esp=esp, rootfs=disk, rootfs_transport="drive",
        direct_kernel=esp is None,
        rootfs_mode="rw", workdir=output, log_path=console, input_path=command,
        limits=RunLimits(total_timeout_secs=300), memory="1G", cpus=4,
        accel="kvm", graphics_profile="headless",
        interaction=Interaction(interactive=True, input_after_marker=marker,
                                input_line_after_marker=marker),
    ))
    if not result.guest_clean_shutdown or result.error_message or result.runner_termination_reason:
        raise ValueError(f"guest did not cleanly shut down: {result.error_message or result.runner_termination_reason}")
    if not capture:
        if marker.encode() not in console.read_bytes():
            raise ValueError("ordinary boot did not reach the historical shell marker")
        (output / "outcome").write_text("boot-only-safety-hold\n")
        return 0
    try:
        read_frames(console, output)
    except ValueError as failure:
        print(f"Guest shut down, but capture failed: {failure}", file=sys.stderr)
        return 35
    if not controls_passed(output):
        verdict = "control-failed"
    else:
        with (output / "comparison.stdout").open("xb") as out, (output / "comparison.stderr").open("xb") as err:
            rc = subprocess.run(
                [sys.executable, "-I", "-B", SPEC / "compare.py", "--registry", ORACLE / "registry.json",
                 "--linux-exit", "0", "--target-exit", (output / "exit").read_text().strip(),
                 ORACLE / "stdout", output / "stdout"],
                stdout=out, stderr=err,
            ).returncode
        (output / "comparison.exit").write_text(f"{rc}\n")
        verdict = {0: "all-match", 1: "differences", 2: "observation-invalid",
                   3: "unscored"}.get(rc, "comparator-failed")
    (output / "outcome").write_text(verdict + "\n")
    return 0


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("revisions", nargs="*")
    p.add_argument("--select", action="store_true")
    p.add_argument("--report", action="store_true")
    p.add_argument("--next", action="store_true", help="run just the newest pending selected revision")
    p.add_argument("--retry-discarded", action="store_true",
                   help="allow one fresh attempt after that revision's last interruption")
    p.add_argument("--retry-prerequisite", action="store_true",
                   help="allow one fresh attempt after explicitly repairing a missing prerequisite")
    p.add_argument("--inner", choices=("build", "boot"), help=argparse.SUPPRESS)
    p.add_argument("--attempt", type=int, default=1, help=argparse.SUPPRESS)
    a = p.parse_args()
    os.umask(0o077)
    revisions = [revision for _, _, revision, _, kind in reversed(sunday_weeks()) if kind == "selected"]
    if a.inner:
        if (os.environ.get("ROUND4_GUARD_PID") != str(os.getppid())
                or len(a.revisions) != 1 or a.revisions[0] not in revisions or a.attempt < 1):
            p.error("inner stage requires its direct timing guard and a selected revision")
        return (build if a.inner == "build" else boot)(a.revisions[0], a.attempt)
    lock_cohort()
    if a.select:
        print(cohort(), end="")
        return 0
    if a.report:
        print_report()
        return 0
    verify_frozen()
    if a.revisions:
        resolved = [git(REPO, "rev-parse", "--verify", x + "^{commit}") for x in a.revisions]
        if any(x not in revisions for x in resolved) or len(set(resolved)) != len(resolved):
            p.error("run only distinct selected historical revisions")
        revisions = [x for x in revisions if x in resolved]
    retry = a.retry_discarded or a.retry_prerequisite
    if (len(a.revisions) > 1 or bool(a.revisions) == a.next or (a.next and retry)
            or (a.retry_prerequisite and a.retry_discarded)):
        p.error("choose one explicit revision or --next; retries require an explicit revision")
    pending = []
    for revision in revisions:
        attempt = next_attempt(revision)
        if retry:
            if attempt == 1:
                continue
            previous = paths(revision, attempt - 1)[2] / "status"
            if not previous.is_file():
                continue
            prior = previous.read_text().strip()
            if a.retry_discarded and not prior.startswith(
                    ("timing-discarded-", "cancelled-", "memory-discarded-", "budget-discarded-", "deferred-before-")):
                continue
            if a.retry_prerequisite:
                if prior == "build-failed":
                    prior = classify_build_failure(previous.parent)
                if prior not in ("source-dependency-unavailable", "toolchain-unavailable",
                                  "offline-dependency-unavailable", "native-toolchain-unavailable"):
                    continue
        elif attempt != 1:
            continue
        pending.append((revision, attempt))
    if not pending:
        p.error("no eligible pending attempt")
    revision, attempt = pending[0]
    try:
        verdict = run_snapshot(revision, attempt)
    except Deferred as error:
        print(error, file=sys.stderr)
        return 75
    print(revision, attempt, verdict, flush=True)
    if verdict.startswith(("timing-discarded-", "cancelled-", "memory-discarded-", "budget-discarded-", "deferred-before-")):
        return 75
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
