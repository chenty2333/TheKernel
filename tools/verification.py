"""Repository-owned verification tiers; CI only provisions and selects a tier."""
from __future__ import annotations

import os
import ctypes
from contextlib import contextmanager
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import threading
import tomllib
import time
from dataclasses import dataclass

from tools.product_state import (
    Artifacts,
    ProductError,
    Variant,
    REPO_ROOT,
    state_root,
)


@dataclass(frozen=True)
class Stage:
    name: str
    failure: str
    command: tuple[str, ...]
    timeout: int


def plan(tier: str, state: Path) -> list[Stage]:
    cli = (sys.executable, str(REPO_ROOT / "tools/thekernel.py"))
    if tier == "hardware":
        # KVM is required here and nowhere else, so the full portable ABI
        # differential (also KVM-only) belongs in this tier rather than daily.
        # `test --suite abi` runs the static linux-abi gate first and then the
        # two-guest comparison; its timeout covers a cold Linux oracle build
        # plus both boots.  verify_cmd strips THEKERNEL_ABI_PROGRAMS for this
        # tier: a tier run is the whole contract set, while running
        # `test --suite abi` by hand still honors the reproduction filter.
        return [
            Stage("cpu-kvm", "test", (*cli, "test", "--suite", "cpu", "--smp", "4", "--accel", "kvm"), 1800),
            Stage("abi-kvm", "test", (*cli, "test", "--suite", "abi", "--smp", "4", "--accel", "kvm"), 3600),
        ]
    stages = [
        Stage("dependency-layers", "static", (sys.executable, "tools/ci/check_cargo_dependency_layers.py"), 120),
        Stage("kernel-module-edges", "static", (sys.executable, "tools/ci/check_kernel_module_edges.py"), 120),
        Stage("log-surface", "static", (sys.executable, "tools/ci/check_log_surface.py"), 120),
        # Schema, dispatch and test bindings. Only hardware boots both ABI guests.
        Stage("linux-abi", "static", (sys.executable, "tools/ci/linux_abi_gate.py", "all", "--final"), 900),
        Stage("linux-errno-census", "static", (sys.executable, "abi/linux-x86_64/census.py", "--format", "summary"), 120),
        Stage("abi-contracts", "static", (sys.executable, "tools/ci/check_abi_contracts.py"), 120),
        Stage("graphics-config-seatd", "static", ("tools/build/build-graphics-rootfs.sh", "--flavor", "q35-graphics-seatd", "--check"), 120),
        Stage("graphics-config-desktop", "static", ("tools/build/build-graphics-rootfs.sh", "--flavor", "q35-software-desktop", "--check"), 120),
    ]
    if tier == "static":
        return stages

    artifacts = Artifacts(state, Variant(memory="512M"))
    stages += [
        Stage("host", "test", (*cli, "test", "--suite", "host"), 1800),
        Stage("build", "build", (*cli, "build", "--smp", "4", "--memory", "512M"), 1800),
        # Check the staged image and its matching unstripped ELF before boot.
        # Task stacks lack guard pages; a large frame can silently corrupt memory.
        Stage("multiboot2-image", "static",
              (sys.executable, "-m", "tools.ci.check_multiboot2_image", str(artifacts.kernel)), 30),
        Stage("stack-frames", "static",
              (sys.executable, "tools/stack_frames.py", str(artifacts.cargo_elf)), 600),
        Stage("lint", "lint", (*cli, "lint", "--smp", "4", "--memory", "512M"), 1800),
        Stage("guest-tcg", "test", (*cli, "test", "--suite", "guest", "--smp", "4", "--memory", "512M", "--accel", "tcg", "--no-build", "--timeout", "300"), 360),
        # The serial-less acceptance path: the artifacts the build stage just
        # produced, booted on a profile with no virtio-gpu and no serial port,
        # so the firmware framebuffer is the only output the kernel has.  The
        # suite checks the first KTAP line, not the outcome of the system suite.
        Stage("firmware-fbcon", "test", (*cli, "test", "--suite", "fbcon", "--smp", "4",
                                         "--memory", "512M", "--accel", "tcg", "--no-build",
                                         "--timeout", "240",
                                         "--graphics-profile", "firmware-fb",
                                         "--screenshot", str(state / "verify-fbcon/console.ppm"),
                                         "--workdir", str(state / "verify-fbcon/run")), 300),
    ]
    if tier == "full":
        graphics = state / "verify-graphics"
        # Source the maintained build pin rather than duplicating its version.
        pins = dict(line.split("=", 1) for line in (REPO_ROOT / "config/graphics/pins.env").read_text().splitlines()
                    if line and not line.startswith("#") and "=" in line)
        output = graphics / "seatd"
        stages += [
            Stage("graphics-rootfs", "build", ("tools/build/build-graphics-rootfs.sh", "--flavor", "q35-graphics-seatd", "--fetch-buildroot", "--buildroot-dir", str(graphics / ("buildroot-" + pins["BUILDROOT_VERSION"])), "--output", str(output), "--download-dir", str(graphics / "downloads")), 10800),
            Stage("pixman", "test", (*cli, "test", "--suite", "graphics", "--smp", "4", "--accel", "tcg", "--timeout", "300", "--rootfs", str(output / "images/rootfs.ext2"), "--flavor", "q35-graphics-seatd", "--graphics-profile", "headless", "--screenshot", str(graphics / "seatd.ppm"), "--workdir", str(graphics / "run")), 900),
        ]
    return stages


def _children() -> set[int]:
    return {int(pid) for pid in Path(f"/proc/self/task/{os.getpid()}/children").read_text().split()}


@contextmanager
def _stage_descendants():
    # QEMU deliberately creates its own session. Linux subreaper adoption
    # keeps those descendants ours even when the stage leader is SIGKILLed.
    libc = ctypes.CDLL(None, use_errno=True)
    previous = ctypes.c_int()
    if libc.prctl(37, ctypes.byref(previous), 0, 0, 0) or libc.prctl(36, 1, 0, 0, 0):
        raise ProductError("verify: supervision: FAIL type=environment cannot enable child subreaper")
    baseline = _children()
    try:
        yield
    finally:
        deadline = time.monotonic() + 5
        try:
            while children := _children() - baseline:
                for pid in children:
                    # A pidfd binds the signal to this child, never a recycled PID.
                    try:
                        descriptor = os.pidfd_open(pid)
                    except ProcessLookupError:
                        continue
                    try:
                        signal.pidfd_send_signal(descriptor, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    finally:
                        os.close(descriptor)
                    try:
                        os.waitpid(pid, os.WNOHANG)
                    except ChildProcessError:
                        pass
                if time.monotonic() >= deadline:
                    raise ProductError("verify: supervision: FAIL type=environment descendants did not exit")
                time.sleep(0.01)
        finally:
            libc.prctl(36, previous.value, 0, 0, 0)


def execute(stage: Stage, env: dict[str, str]) -> None:
    def cancel(signum, _frame):
        raise SystemExit(128 + signum)

    # The stage runs in its own session, so runner cancellation must reach
    # the same cleanup path as a timeout. Preserve the embedding caller's policy.
    with _stage_descendants():
        own_term = (threading.current_thread() is threading.main_thread()
                    and signal.getsignal(signal.SIGTERM) == signal.SIG_DFL)
        if own_term:
            signal.signal(signal.SIGTERM, cancel)
        try:
            _execute(stage, env)
        finally:
            if own_term:
                signal.signal(signal.SIGTERM, signal.SIG_DFL)


def _execute(stage: Stage, env: dict[str, str]) -> None:
    print(f"verify: {stage.name}: START", flush=True)
    try:
        process = subprocess.Popen(stage.command, cwd=REPO_ROOT, env=env, start_new_session=True)
    except OSError as error:
        raise ProductError(f"verify: {stage.name}: FAIL type=environment: {error}") from error
    try:
        code = process.wait(timeout=stage.timeout)
    except (subprocess.TimeoutExpired, KeyboardInterrupt, SystemExit) as error:
        # A timed out Python wrapper can still own Cargo, make, or QEMU.
        # Stop the entire stage before allowing another run to reuse its state.
        try:
            os.killpg(process.pid, signal.SIGTERM)
            process.wait(timeout=5)
        except ProcessLookupError:
            pass
        except subprocess.TimeoutExpired:
            try:
                os.killpg(process.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            # The subreaper also cleans up descendants of a leader that
            # exited promptly on TERM. Never signal a reaped leader's PGID.
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired as stuck:
                raise ProductError(f"verify: {stage.name}: failed to reap killed process") from stuck
        if not isinstance(error, subprocess.TimeoutExpired):
            raise
        raise ProductError(f"verify: {stage.name}: FAIL type=timeout limit={stage.timeout}s") from error
    if code:
        raise ProductError(f"verify: {stage.name}: FAIL type={stage.failure} exit={code}")
    print(f"verify: {stage.name}: PASS", flush=True)


def _query(command: tuple[str, ...], env: dict[str, str]) -> subprocess.CompletedProcess[str]:
    try:
        return subprocess.run(command, cwd=REPO_ROOT, env=env, capture_output=True,
                              text=True, timeout=30)
    except subprocess.TimeoutExpired as error:
        raise ProductError(f"verify: {command[0]} {command[1]}: FAIL type=timeout limit=30s") from error


def environment(tier: str, env: dict[str, str]) -> None:
    execute(Stage("environment-image", "environment", ("dev-env/check-image.sh",), 30), env)
    for command in ("rustup", "cargo", "rustc", "axconfig-gen"):
        if shutil.which(command, path=env.get("PATH")) is None:
            raise ProductError(f"verify: environment: FAIL missing {command}; run tools/dev/setup-toolchain.sh")
    pin = tomllib.loads((REPO_ROOT / "rust-toolchain.toml").read_text())["toolchain"]
    # rustup run without --install never provisions a missing toolchain.
    execute(Stage("environment-toolchain", "environment", ("rustup", "run", pin["channel"], "rustc", "--version"), 30), env)
    for kind, expected in (("component", pin["components"]), ("target", pin["targets"])):
        result = _query(("rustup", kind, "list", "--installed", "--toolchain", pin["channel"]), env)
        installed = result.stdout.splitlines()
        if result.returncode or any(not any(line == item or line.startswith(item + "-") for line in installed) for item in expected):
            raise ProductError(f"verify: environment: FAIL missing pinned {kind}; run tools/dev/setup-toolchain.sh")
    version = _query(("axconfig-gen", "--version"), env)
    if version.returncode or version.stdout.strip() != "axconfig-gen 0.2.1":
        raise ProductError("verify: environment: FAIL requires axconfig-gen 0.2.1; run tools/dev/setup-toolchain.sh")
    if tier == "hardware" and not os.access("/dev/kvm", os.R_OK | os.W_OK):
        raise ProductError("verify: environment: UNAVAILABLE /dev/kvm is not readable and writable")


#: `github.event.before` for a push that *creates* a branch, which names no
#: previous state rather than an unavailable one.
NULL_COMMIT = "0" * 40


def whitespace(env: dict[str, str]) -> None:
    base = env.get("CI_DIFF_BASE", "")
    # A branch-creating push reports the null commit as its "before". There is
    # no previous state to diff against, so the range that carries meaning is
    # the one this branch adds to the default branch; that is also what a pull
    # request would have compared. Falling back keeps the first push to a new
    # branch covered instead of failing it for an environment reason, and keeps
    # a genuinely unavailable commit an error.
    if base.strip("0") == "" and base:
        base = ""
        merge_base = _query(("git", "merge-base", "origin/main", "HEAD"), env)
        if merge_base.returncode == 0:
            base = merge_base.stdout.strip()
        else:
            print("verify: whitespace: no diff base; a branch-creating push has no "
                  "previous state and origin/main is not fetched here", flush=True)
    if base:
        valid = _query(("git", "cat-file", "-e", f"{base}^{{commit}}"), env).returncode == 0
        if not valid:
            raise ProductError("verify: whitespace: FAIL type=environment CI_DIFF_BASE commit is unavailable")
        execute(Stage("whitespace-commits", "static", ("git", "diff", "--check", base, "HEAD", "--"), 30), env)
    for name, options in (("working", ()), ("staged", ("--cached",))):
        execute(Stage(f"whitespace-{name}", "static", ("git", "diff", "--check", *options), 30), env)


def verify_cmd(args) -> int:
    if getattr(args, "list", False):
        # A preview must not need a container, create the state root or take a lock.
        if args.tier != "static":
            print("environment")
        if args.tier != "hardware":
            print("whitespace")
        for stage in plan(args.tier, Path("STATE")):
            print(f"{stage.name} ({stage.timeout}s)")
        return 0
    state = state_root()
    temporary = state / "test-tmp"
    temporary.mkdir(parents=True, exist_ok=True)
    env = {**os.environ, "TMPDIR": str(temporary), "CARGO_BUILD_JOBS": os.environ.get("CARGO_BUILD_JOBS") or "2",
           "BR2_JLEVEL": "2"}
    # The hardware tier runs the full ABI differential.  A caller's
    # THEKERNEL_ABI_PROGRAMS reproduction filter must not silently narrow a
    # tier run; running `test --suite abi` directly still honors it.
    if args.tier == "hardware":
        env.pop("THEKERNEL_ABI_PROGRAMS", None)
    if args.tier != "static":
        environment(args.tier, env)
    if args.tier != "hardware":
        whitespace(env)
    for stage in plan(args.tier, state):
        execute(stage, env)
    print(f"verify: {args.tier}: PASS", flush=True)
    return 0
