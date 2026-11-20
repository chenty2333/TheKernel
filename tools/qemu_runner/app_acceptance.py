"""Compare real application workloads on paired, disposable guests."""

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
from .model import Interaction, QmpCheckpoint, QmpColorBlock, QmpControls, RunLimits
from .process import ProcessError
from .runner import RunConfig, RunnerError, _validate_output_destinations, run
from .screenshot import validate_screendump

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
BROWSER_FRAME = "THEKERNEL_MINIBROWSER_FRAME_READY wayland=weston http=localhost javascript=140"
BROWSER_FAILURE = "THEKERNEL_MINIBROWSER_SMOKE_FAIL"
DESKTOP_FLAVOR = b"q35-software-desktop\n"
DESKTOP_SIZE = (800, 600)
# The document sets this background only after its layout/animation callback
# gets the correct HTTP proof response. It covers the center of its 800x600
# window without relying on fonts, theme, or exact toolbar geometry.
DESKTOP_PIXELS = (QmpColorBlock(380, 280, 40, 40, (20, 173, 105)),)
DESKTOP_DEFAULTS = b"WESTON_HOME_MOUNT=\n"
DESKTOP_SOURCES = {
    "/etc/init.d/S99thekernel-minibrowser-smoke": "tests/guest/apps/minibrowser-init.sh",
    "/usr/local/bin/thekernel-minibrowser-smoke.py": "tests/guest/apps/minibrowser-smoke.py",
    "/usr/local/bin/graphics-session": "config/graphics/overlay/common/usr/local/bin/graphics-session",
    "/usr/local/bin/thekernel-desktop-app": (
        "config/graphics/overlay/q35-software-desktop/usr/local/bin/thekernel-desktop-app"
    ),
}
DESKTOP_EXECUTABLES = (
    "/usr/bin/weston", "/usr/bin/dbus-run-session", "/usr/bin/bwrap", "/usr/bin/python3.14",
    "/usr/libexec/webkit2gtk-4.1/MiniBrowser", "/usr/libexec/webkit2gtk-4.1/WebKitWebProcess",
    "/usr/libexec/webkit2gtk-4.1/WebKitNetworkProcess", "/etc/init.d/S80weston",
    "/usr/local/bin/q35-virgl-render-oracle",
)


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


def _copy_image(source: Path, destination: Path, *, reflink_only: bool = False) -> None:
    # Preserve sparse regions and use copy-on-write clones on supporting host
    # filesystems. The writable guest drive is never the original or the base.
    copy_options = ["--reflink=always"] if reflink_only else ["--reflink=auto", "--sparse=always"]
    try:
        subprocess.run(
            ["cp", *copy_options, "--", str(source), str(destination)],
            check=True, capture_output=True, text=True,
        )
        # A prepared source may be intentionally read-only; QEMU opens only
        # its disposable copy as a writable drive.
        destination.chmod(0o600)
    except subprocess.CalledProcessError as error:
        raise RunnerError(f"cannot copy application rootfs: {error.stderr.strip()}") from error
    except OSError as error:
        raise RunnerError(f"cannot copy application rootfs: {error}") from error


def _desktop_debugfs(image: Path, command: str, *, write: bool = False) -> bytes:
    try:
        result = subprocess.run(["debugfs", *(("-w",) if write else ()), "-R", command, image],
                                capture_output=True, check=False, timeout=30,
                                env={**os.environ, "LC_ALL": "C"})
    except (OSError, subprocess.TimeoutExpired) as error:
        raise RunnerError(f"cannot inspect desktop rootfs: {command}: {error}") from error
    errors = [line for line in result.stderr.decode(errors="replace").splitlines()
              if not line.startswith("debugfs ")]
    if result.returncode or errors:
        raise RunnerError(f"desktop rootfs {image}: {command}: {'; '.join(errors)}")
    return result.stdout


def _validate_desktop_payload(image: Path) -> None:
    if _desktop_debugfs(image, "cat /etc/thekernel-graphics-flavor") != DESKTOP_FLAVOR:
        raise RunnerError("desktop browser requires a q35-software-desktop graphics rootfs")
    for name in DESKTOP_EXECUTABLES:
        entry = _desktop_debugfs(image, f"stat {name}")
        mode = re.search(rb"Type: regular\s+Mode:\s+([0-7]+)", entry)
        if not mode or not int(mode[1], 8) & 0o111:
            raise RunnerError(f"desktop rootfs requires an executable {name}")
    if b'Fast link dest: "../libexec/webkit2gtk-4.1/MiniBrowser"' not in _desktop_debugfs(
            image, "stat /usr/bin/MiniBrowser"):
        raise RunnerError("desktop /usr/bin/MiniBrowser is not the WebKitGTK launcher link")


def validate_desktop_browser_rootfs(image: Path) -> None:
    _validate_desktop_payload(image)
    if _desktop_debugfs(image, "cat /etc/default/weston") != DESKTOP_DEFAULTS:
        raise RunnerError("desktop browser rootfs must use its disposable private home")
    for guest, source in DESKTOP_SOURCES.items():
        if _desktop_debugfs(image, f"cat {guest}") != (REPO_ROOT / source).read_bytes():
            raise RunnerError(f"desktop browser fixture differs from checked-in source: {guest}")


def prepare_desktop_browser_rootfs(source: Path, output: Path) -> None:
    """Stage the paired workload in a private reflink, never the source image."""
    source = source.expanduser().resolve()
    output = output.expanduser().resolve()
    validate_storage(output)
    if not source.is_file() or output.exists():
        raise RunnerError("desktop preparation needs an existing source and a new output image")
    _validate_desktop_payload(source)
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".desktop-browser-", dir=output.parent) as temporary:
        workspace = Path(temporary)
        staging = workspace / "rootfs.ext4"
        _copy_image(source, staging, reflink_only=True)
        # The source desktop's persistent home and audio devices belong to the
        # interactive product, not to a visual correctness test. Keep init,
        # udev, seatd, Weston DRM and the unprivileged desktop launcher.
        _desktop_debugfs(staging, "rm /etc/init.d/S79desktop-home", write=True)
        defaults = workspace / "weston-defaults"
        defaults.write_bytes(DESKTOP_DEFAULTS)
        staged = {guest: REPO_ROOT / name for guest, name in DESKTOP_SOURCES.items()}
        staged["/etc/default/weston"] = defaults
        for guest, path in staged.items():
            try:
                _desktop_debugfs(staging, f"stat {guest}")
            except RunnerError as error:
                if "File not found" not in str(error):
                    raise
            else:
                _desktop_debugfs(staging, f"rm {guest}", write=True)
            if '"' in str(path) or '\n' in str(path):
                raise RunnerError(f"unsupported desktop staging path: {path}")
            _desktop_debugfs(staging, f'write "{path}" {guest}', write=True)
        validate_desktop_browser_rootfs(staging)
        # Publishing with a hard link refuses to overwrite a path another job
        # might have created between the preflight and the completed copy.
        os.link(staging, output)


def run_desktop_browser(config: AppConfig, screenshot: Path) -> Path:
    """Require the same live Weston/WebKitGTK frame on both private guests."""
    if sorted(target.name for target in config.targets) != ["baseline", "linux"]:
        raise RunnerError("desktop browser requires exactly baseline and linux targets")
    if config.cpus not in (1, 4) or config.accel not in ("kvm", "tcg") or not math.isfinite(config.timeout) or config.timeout <= 0:
        raise RunnerError("desktop browser requires KVM or TCG, 1/4 vCPUs and a positive timeout")
    validate_storage(config.workdir)
    screenshot = screenshot.expanduser().resolve()
    peer = screenshot.with_name(screenshot.stem + "-linux" + screenshot.suffix)
    picture_paths = _validate_output_destinations(
        (("baseline", screenshot), ("linux", peer)),
        protected_paths=(config.rootfs, *(p for target in config.targets for p in (target.kernel, target.esp))),
    )
    for path in picture_paths.values():
        validate_storage(path)
    config.workdir.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="desktop-browser-", dir=config.workdir))
    failures = []
    with tempfile.TemporaryDirectory(prefix="boot-", dir=directory) as boot:
        base = Path(boot) / "base.ext4"
        _copy_image(config.rootfs, base)
        validate_desktop_browser_rootfs(base)
        for target in config.targets:
            linux = target.name == "linux"
            current = directory / target.name
            current.mkdir()
            frame = picture_paths[target.name]
            frame.unlink(missing_ok=True)
            disk = Path(boot) / f"{target.name}.ext4"
            qmp_socket = current / "browser.qmp"
            try:
                _copy_image(base, disk)
                validate = validate_linux_esp_kernel if linux else validate_thekernel_esp_kernel
                validate(target.kernel, target.esp)
                result = run(RunConfig(
                    arch="x86_64", kernel=target.kernel, esp=target.esp, rootfs=disk,
                    rootfs_transport="drive", rootfs_mode="rw", workdir=current,
                    log_path=current / "console.log", limits=RunLimits(total_timeout_secs=config.timeout),
                    interaction=Interaction(stop_after_marker=BROWSER_FRAME, failure_prefixes=(BROWSER_FAILURE,)),
                    memory=config.memory, cpus=config.cpus, accel=config.accel, graphics_profile="headless",
                    graphics_width=DESKTOP_SIZE[0], graphics_height=DESKTOP_SIZE[1],
                    qmp=QmpControls(socket=qmp_socket, timeout_secs=config.timeout,
                                    checkpoints=(QmpCheckpoint(
                                        input_after_marker=BROWSER_FRAME, screenshot_after_marker=BROWSER_FRAME,
                                        screenshot=frame, screenshot_size=DESKTOP_SIZE,
                                        screenshot_color_blocks=DESKTOP_PIXELS,
                                    ),)),
                ))
                if result.runner_termination_reason == "interrupted":
                    raise KeyboardInterrupt
                if not result.intentionally_stopped:
                    raise RunnerError(f"no live browser frame: {result.error_message or result.returncode}")
                transcript = result.log_path.read_text(encoding="utf-8", errors="replace")
                if linux:
                    validate_linux_boot(transcript, result.log_path)
                records = [line for line in transcript.splitlines()
                           if line.startswith(("THEKERNEL_MINIBROWSER_FRAME_READY", BROWSER_FAILURE))]
                if records != [BROWSER_FRAME]:
                    raise RunnerError(f"expected exactly one live MiniBrowser proof; got {records}")
                validate_screendump(frame, DESKTOP_SIZE, DESKTOP_PIXELS)
            except (RunnerError, ProcessError, OSError) as error:
                failures.append(f"{target.name}: {error}; log={current / 'console.log'}")
            finally:
                disk.unlink(missing_ok=True)
                # Intentional SIGKILL skips QEMU's socket cleanup. This path
                # is ours alone: current is inside a fresh run directory.
                qmp_socket.unlink(missing_ok=True)
    if failures:
        raise RunnerError("paired desktop browser failed:\n" + "\n".join(failures))
    return directory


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
