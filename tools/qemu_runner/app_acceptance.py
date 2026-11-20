"""Compare real application workloads on paired, disposable shell guests."""

from __future__ import annotations

from dataclasses import dataclass
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

from tools.product_state import REPO_ROOT, validate_storage

from .boot_artifacts import validate_linux_boot, validate_linux_esp_kernel, validate_thekernel_esp_kernel
from .kernel_benchmark import BenchmarkTarget, SHELL_MARKER
from .model import Interaction, RunLimits
from .runner import RunConfig, RunnerError, run

# The case scripts and the expected observations are intentionally separate:
# missing assertions, a successful return that printed nothing, skips, and
# observations from another case are not application acceptance.
APP_CHECKS = {
    "tcc": (r"compiled=verified",),
    "glibc": (r"interpreter=verified",),
    "gcc-make": (r"sum=140",),
    "python": (r"files=round-trip", r"process=42", r"threads=140", r"tcp=round-trip"),
    "sqlite": (r"verify=[1-9][0-9]*:[0-9a-f]{48}",),
    "postgresql": (r"transactions=20",),
    "nginx": (r"http=200-body-verified",),
    "apk": (r"signed=alpine-baselayout-data-3\.7\.2-r1",),
    "git": (r"clone=verified",),
    "podman": (r"hello=uid1000-offline",),
}
APP_PROGRAMS = tuple(APP_CHECKS)
APP_DIR = "/opt/thekernel-tests/apps"
APP_COMPLETE = "THEKERNEL_APP_EXIT_ZERO"


@dataclass(frozen=True)
class AppConfig:
    targets: tuple[BenchmarkTarget, ...]
    rootfs: Path
    workdir: Path
    cpus: int = 4
    memory: str = "4G"
    timeout: float = 1800.0
    programs: tuple[str, ...] = APP_PROGRAMS
    accel: str = "kvm"


def _validate_programs(programs: tuple[str, ...]) -> None:
    if not programs or any(name not in APP_CHECKS for name in programs) or len(set(programs)) != len(programs):
        raise RunnerError(f"application selection must be a nonempty set of unique names: {', '.join(APP_PROGRAMS)}")


def parse_app_log(path: Path, programs: tuple[str, ...], *, linux: bool = False) -> tuple[str, ...]:
    _validate_programs(programs)
    transcript = path.read_text(encoding="utf-8", errors="replace")
    if linux:
        validate_linux_boot(transcript, path)

    protocol = [line for line in transcript.splitlines()
                if line.startswith(("THEKERNEL_APP_", "# THEKERNEL_TEST_BEGIN", "# THEKERNEL_TEST_END"))]
    reports = [line for line in protocol if line.startswith("THEKERNEL_APP_ERROR ") or (
               line.startswith("# THEKERNEL_TEST_END ") and not line.endswith(" result=0"))]
    if reports:
        raise RunnerError(f"application workload failed: {'; '.join(reports)}; log={path}")

    expected = []
    for index, name in enumerate(programs, 1):
        expected.append(rf"# THEKERNEL_TEST_BEGIN {index} app-{name} timeout_seconds=[1-9][0-9]*")
        expected.extend(rf"THEKERNEL_APP_CHECK {name} {value}" for value in APP_CHECKS[name])
        expected.append(rf"# THEKERNEL_TEST_END {index} app-{name} result=0")
    expected.append(APP_COMPLETE)
    for index, expression in enumerate(expected):
        actual = protocol[index] if index < len(protocol) else "(no record)"
        if re.fullmatch(expression, actual) is None:
            raise RunnerError(f"application protocol: expected {expression}; got {actual}; log={path}")
    if len(protocol) != len(expected):
        raise RunnerError(f"unexpected additional application records after completion: {path}")
    return tuple(line for line in protocol if line.startswith("THEKERNEL_APP_CHECK "))


def validate_app_scripts(image: Path, programs: tuple[str, ...]) -> None:
    """Fail closed on absent/stale files without writing or mounting the image."""

    _validate_programs(programs)
    scripts = {f"{APP_DIR}/{name}": REPO_ROOT / "tests/guest/apps" / name
               for name in ("run.sh", "workload.sh")}
    if "python" in programs:
        scripts[f"{APP_DIR}/python-smoke.py"] = REPO_ROOT / "tests/guest/apps/python-smoke.py"
    if "podman" in programs:
        scripts["/opt/thekernel-containers-podman.sh"] = REPO_ROOT / "tests/guest/container-podman.sh"
    for guest, expected in scripts.items():
        try:
            found = subprocess.run(
                ["debugfs", "-R", f"cat {guest}", str(image)],
                env={**os.environ, "LC_ALL": "C"}, capture_output=True, check=False, timeout=30,
            )
            source = expected.read_bytes()
        except (OSError, subprocess.TimeoutExpired) as error:
            raise RunnerError(f"cannot read application fixture {guest}: {error}") from error
        errors = [line for line in found.stderr.decode(errors="replace").splitlines()
                  if not line.startswith("debugfs ")]
        # debugfs can return 0 when an individual -R command fails.
        if errors or found.returncode:
            detail = "; ".join(errors)
            if "File not found" in detail:
                raise RunnerError(f"application fixture missing: {guest}; rootfs={image}")
            raise RunnerError(f"cannot read application fixture {guest}; rootfs={image}: {detail}")
        if found.stdout != source:
            raise RunnerError(f"application fixture differs from checked-in source: {guest}; rootfs={image}")


def _copy_image(source: Path, destination: Path) -> None:
    # Preserve sparse regions and use copy-on-write clones on supporting host
    # filesystems. The writable guest drive is never the original or the base.
    try:
        subprocess.run(
            ["cp", "--reflink=auto", "--sparse=always", "--", str(source), str(destination)],
            check=True, capture_output=True, text=True,
        )
        # A prepared source may be intentionally read-only; QEMU opens only
        # its disposable copy as a writable drive.
        destination.chmod(0o600)
    except subprocess.CalledProcessError as error:
        raise RunnerError(f"cannot copy application rootfs: {error.stderr.strip()}") from error
    except OSError as error:
        raise RunnerError(f"cannot copy application rootfs: {error}") from error


def run_app_acceptance(config: AppConfig) -> Path:
    _validate_programs(config.programs)
    if config.accel not in ("kvm", "tcg"):
        raise RunnerError("application comparison requires KVM or explicit diagnostic TCG")
    if sorted(target.name for target in config.targets) != ["baseline", "linux"]:
        raise RunnerError("application acceptance requires exactly baseline and linux targets")
    if config.cpus not in (1, 4) or not math.isfinite(config.timeout) or config.timeout <= 0:
        raise RunnerError("application acceptance requires 1/4 vCPUs and a positive timeout")
    validate_storage(config.workdir)
    for path in (config.rootfs, *(p for target in config.targets for p in (target.kernel, target.esp))):
        if not path.is_file() or not path.stat().st_size:
            raise RunnerError(f"application acceptance input is missing or empty: {path}")

    config.workdir.mkdir(parents=True, exist_ok=True)
    prefix = "apps-tcg-" if config.accel == "tcg" else "apps-"
    directory = Path(tempfile.mkdtemp(prefix=prefix, dir=config.workdir))
    observations = {}
    failures = []
    with tempfile.TemporaryDirectory(prefix="boot-", dir=directory) as boot_dir:
        boot = Path(boot_dir)
        base = boot / "rootfs-base.img"
        _copy_image(config.rootfs, base)
        validate_app_scripts(base, config.programs)

        commands = boot / "commands"
        commands.write_text(f"/bin/sh {APP_DIR}/run.sh {' '.join(config.programs)}\n"
                            "/bin/busybox poweroff -f\nexit\n", encoding="utf-8")
        for target in config.targets:
            linux = target.name == "linux"
            current = directory / target.name
            current.mkdir()
            # Both boot payloads and guest mutations are transient. Only the
            # ordinary runner's logs remain in each target's workdir.
            with tempfile.TemporaryDirectory(prefix=f"{target.name}-", dir=boot) as target_dir:
                target_path = Path(target_dir)
                kernel, esp = target_path / "kernel", target_path / "boot.esp"
                disk = target_path / "rootfs.img"
                try:
                    shutil.copyfile(target.kernel, kernel)
                    shutil.copyfile(target.esp, esp)
                    validate = validate_linux_esp_kernel if linux else validate_thekernel_esp_kernel
                    validate(kernel, esp)
                    _copy_image(base, disk)
                    result = run(RunConfig(
                        arch="x86_64", kernel=kernel, esp=esp, rootfs=disk,
                        rootfs_transport="drive", rootfs_mode="rw", workdir=current,
                        log_path=current / "console.log", input_path=commands,
                        limits=RunLimits(total_timeout_secs=config.timeout),
                        interaction=Interaction(interactive=True, input_after_marker=SHELL_MARKER,
                                                input_line_after_marker=SHELL_MARKER),
                        memory=config.memory, cpus=config.cpus, accel=config.accel, graphics_profile="headless",
                    ))
                    if result.runner_termination_reason == "interrupted":
                        # The shared process runner already reaped this VM.
                        # Do not treat user cancellation like a guest failure
                        # and start the remaining VM before returning.
                        raise KeyboardInterrupt
                    if (not result.guest_clean_shutdown or result.error_message is not None
                            or result.runner_termination_reason is not None):
                        detail = result.error_message or result.runner_termination_reason or f"exit={result.returncode}"
                        raise RunnerError(f"guest did not shut down cleanly: {detail}; log={result.log_path}")
                    observations[target.name] = parse_app_log(result.log_path, config.programs, linux=linux)
                except (RunnerError, OSError) as error:
                    # A failed TheKernel boot does not make the Linux oracle
                    # pass or vice versa; gather both concrete outcomes.
                    failures.append(f"{target.name}: {error}")
    if failures:
        label = "application TCG diagnostic" if config.accel == "tcg" else "application acceptance"
        raise RunnerError(f"{label} failed:\n" + "\n".join(failures))
    if observations["baseline"] != observations["linux"]:
        for baseline, linux in zip(observations["baseline"], observations["linux"], strict=True):
            if baseline != linux:
                raise RunnerError(f"application observations differ: {baseline!r} != {linux!r}; logs={directory}")
    return directory
