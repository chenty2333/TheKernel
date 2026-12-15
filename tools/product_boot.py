"""Construct and run a product boot, including shell, desktop and guest tests."""

from __future__ import annotations

import argparse
import os
import shutil
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

from tools import product_build, product_state
from tools.ktap import COMPLETION_MARKER, FAIL_LINE, KtapError, validate_ktap_log
from tools.product_state import REPO_ROOT, Artifacts, ProductError
from tools.qemu_runner import Interaction, RunConfig, RunLimits, RunnerError, run
from tools.qemu_runner.model import QmpCheckpoint, QmpColorBlock, QmpControls, QmpTextCells
from tools.qemu_runner.runner import _validate_output_destinations


SYSTEM_TEST_SHUTDOWN_COMMANDS = "/bin/busybox poweroff -f\nexit\n"


def resolve_run_cpus(max_cpus: int, run_cpus: int | None) -> int:
    """Select the QEMU CPU count within the --smp bound."""

    if run_cpus is None:
        return max_cpus
    if run_cpus < 1 or run_cpus > max_cpus:
        raise ProductError(
            f"--run-cpus must be an integer between 1 and --smp ({max_cpus}): {run_cpus}"
        )
    return run_cpus


@dataclass(frozen=True)
class RunSpec:
    """One product boot: every run_product input as data."""

    accel: str
    timeout: float
    workdir: Path | None
    interactive: bool
    input_after_marker: str | None
    stop_after_marker: str | None
    commands: Path | None
    extra_block: Path | None
    run_cpus: int
    nvme_disk: Path | None = None
    ahci_disk: Path | None = None
    sdhci_disk: Path | None = None
    e1000_model: str | None = None
    e1000_hostfwd_port: int | None = None
    usb_disk: Path | None = None
    usb_boot: bool = False
    input_backend: str = "virtio"
    qemu_debug: str | None = None
    gdb: bool = False
    failure_prefixes: tuple[str, ...] = ()
    # Attribute a kernel crash seen on either captured stream to the case that
    # was running and end the run as a crash, never as the watchdog expiry a
    # dead guest would otherwise produce.  See
    # `tools/qemu_runner/process.py:_KERNEL_CRASH_RE` for what counts.
    detect_kernel_crash: bool = True
    shutdown_after_marker: bool = False
    completion_after_shutdown: str | None = None
    allow_ktap_skips: bool = False
    graphics_profile: str = "headless"
    rootfs: Path | None = None
    rootfs_transport: str = "module"
    qmp_screenshot: Path | None = None
    qmp_screenshot_after_marker: str | None = None
    qmp_screenshot_size: tuple[int, int] | None = None
    qmp_screenshot_color_blocks: tuple[QmpColorBlock, ...] = ()
    qmp_screenshot_text_cells: QmpTextCells | None = None
    qmp_checkpoints: tuple[QmpCheckpoint, ...] = ()
    qmp_timeout_secs: float = 5.0
    graphics_width: int = 800
    graphics_height: int = 600
    audio_device: str = "virtio"
    audio_backend: str | None = None
    kernel_cmdline: str | None = None
    qemu_extra_args: tuple[str, ...] = ()
    kernel_irqchip_split: bool = False
    virtio_modern_only: bool = False
    powerdown_after_marker: str | None = None
    cpu_pm: bool = False


@product_state.isolated_run
def run_product(artifacts: Artifacts, spec: RunSpec) -> int:
    if spec.usb_boot and (spec.usb_disk is None or spec.kernel_cmdline is not None):
        raise ProductError("--usb-boot requires --usb-disk; boot arguments must be embedded in its GRUB config")
    try:
        selected_esp = artifacts.esp_for_rootfs_transport(spec.rootfs_transport)
    except ProductError:
        raise ProductError("the x86 product supports only module or drive rootfs transport") from None
    if not artifacts.kernel.is_file() or not selected_esp.is_file():
        raise ProductError("kernel and ESP are required; run `thekernel.py build` first")
    selected_rootfs = spec.rootfs if spec.rootfs is not None else artifacts.rootfs
    if not selected_rootfs.is_file():
        raise ProductError("rootfs is required; run `thekernel.py build` first")
    if spec.workdir is not None:
        run_dir = spec.workdir.expanduser().resolve()
    else:
        runs_root = artifacts.root / "runs"
        runs_root.mkdir(parents=True, exist_ok=True)
        run_dir = Path(tempfile.mkdtemp(prefix=f"{artifacts.profile}-", dir=runs_root))
        # Each invocation owns its directory; clean removes completed runs.
    product_state.validate_storage(run_dir)
    try:
        run_dir.mkdir(parents=True, exist_ok=True)
    except OSError as error:
        raise ProductError(f"cannot create run directory: {error}") from error
    if spec.kernel_cmdline is not None:
        from tools.kernel_cmdline import append_kernel_cmdline
        copied_esp = run_dir / "kernel-cmdline.esp"
        grub_path = run_dir / "grub-cmdline.cfg"
        protected = (artifacts.kernel, selected_esp, selected_rootfs, *(
            path for path in (spec.nvme_disk, spec.usb_disk, spec.extra_block, spec.commands)
            if path is not None
        ))
        try:
            _validate_output_destinations(
                (("kernel-cmdline ESP", copied_esp), ("kernel-cmdline GRUB config", grub_path)),
                protected_paths=protected,
            )
        except RunnerError as error:
            raise ProductError(str(error)) from error
        grub_source = REPO_ROOT / "config/x86_64" / ("grub.cfg" if spec.rootfs_transport == "module" else "grub-drive.cfg")
        try:
            grub = append_kernel_cmdline(grub_source.read_text(), spec.kernel_cmdline)
        except ValueError as error:
            raise ProductError(str(error)) from error
        grub_path.write_text(grub)
        command = ["bash", str(REPO_ROOT / "tools/build/build-x86-uefi-esp.sh"),
                   "--kernel", str(artifacts.kernel), "--output", str(copied_esp),
                   "--grub-config", str(grub_path)]
        if spec.rootfs_transport == "module":
            command.extend(["--rootfs", str(selected_rootfs)])
        else:
            command.extend(["--mode", "multiboot-drive"])
        product_build.run_checked(command, env=product_build.command_env(artifacts))
        selected_esp = copied_esp
    if spec.gdb:
        print(f"GDB socket: {run_dir / 'gdb.sock'}", file=sys.stderr, flush=True)
    interactive = spec.interactive
    input_after_marker = spec.input_after_marker
    command_path = None
    if spec.shutdown_after_marker:
        if spec.commands is not None or spec.input_after_marker is not None or spec.stop_after_marker is not None:
            raise ProductError("system shutdown-after-marker cannot combine custom marker or command input")
        command_path = run_dir / "system-test-shutdown.commands"
        try:
            command_path.write_text(SYSTEM_TEST_SHUTDOWN_COMMANDS, encoding="utf-8")
        except OSError as error:
            raise ProductError(f"cannot write system-test shutdown command: {error}") from error
        input_after_marker = COMPLETION_MARKER
        interactive = True
    if spec.commands is not None:
        command_path = spec.commands.expanduser().resolve()
        if not command_path.is_file():
            raise ProductError(f"commands file does not exist: {command_path}")
    qmp = QmpControls()
    if spec.qmp_screenshot is not None or spec.qmp_checkpoints or spec.powerdown_after_marker:
        qmp = QmpControls(
            socket=run_dir / "graphics-smoke.qmp",
            screenshot=(spec.qmp_screenshot.expanduser().resolve() if spec.qmp_screenshot else None),
            screenshot_after_marker=(None if spec.qmp_checkpoints else spec.qmp_screenshot_after_marker),
            screenshot_size=(None if spec.qmp_checkpoints else spec.qmp_screenshot_size),
            screenshot_color_blocks=( () if spec.qmp_checkpoints else spec.qmp_screenshot_color_blocks),
            screenshot_text_cells=(None if spec.qmp_checkpoints else spec.qmp_screenshot_text_cells),
            checkpoints=spec.qmp_checkpoints + ((QmpCheckpoint(input_after_marker=spec.powerdown_after_marker, powerdown=True),) if spec.powerdown_after_marker else ()),
            timeout_secs=spec.qmp_timeout_secs,
        )
    result = run(
        RunConfig(
            arch="x86_64",
            cpu_pm=spec.cpu_pm,
            kernel=artifacts.kernel,
            rootfs=(None if spec.usb_boot else selected_rootfs),
            rootfs_transport=spec.rootfs_transport,
            esp=selected_esp,
            extra_block=spec.extra_block.expanduser().resolve() if spec.extra_block else None,
            nvme_disk=spec.nvme_disk.expanduser().resolve() if spec.nvme_disk else None,
            ahci_disk=spec.ahci_disk.expanduser().resolve() if spec.ahci_disk else None,
            sdhci_disk=spec.sdhci_disk.expanduser().resolve() if spec.sdhci_disk else None,
            e1000_model=spec.e1000_model,
            e1000_hostfwd_port=spec.e1000_hostfwd_port,
            usb_disk=spec.usb_disk.expanduser().resolve() if spec.usb_disk else None,
            usb_boot=spec.usb_boot,
            usb_disk_mode=("snapshot" if spec.usb_boot else "rw"),
            input_backend=spec.input_backend,
            input_path=command_path,
            workdir=run_dir,
            log_path=run_dir / "console.log",
            limits=RunLimits(total_timeout_secs=spec.timeout),
            interaction=Interaction(
                interactive=interactive or command_path is not None,
                input_after_marker=input_after_marker,
                input_line_after_marker=("THEKERNEL_SHELL_READY"
                    if spec.commands is not None and artifacts.profile == "shell" else None),
                stop_after_marker=spec.stop_after_marker,
                failure_prefixes=spec.failure_prefixes,
                detect_kernel_crash=spec.detect_kernel_crash,
            ),
            memory=artifacts.variant.memory,
            cpus=spec.run_cpus,
            accel=spec.accel,
            graphics_profile=spec.graphics_profile,
            graphics_width=spec.graphics_width,
            graphics_height=spec.graphics_height,
            audio_backend=spec.audio_backend,
            audio_device=spec.audio_device,
            extra_args=(("-d", spec.qemu_debug, "-D", str(run_dir / "qemu-debug.log"))
                        if spec.qemu_debug else ()) + (
                ("-gdb", f"unix:{run_dir / 'gdb.sock'},server=on,wait=off",
                 "-action", "reboot=shutdown,shutdown=pause,panic=pause") if spec.gdb else ()) + spec.qemu_extra_args,
            qmp=qmp,
            kernel_irqchip_split=spec.kernel_irqchip_split,
            virtio_modern_only=spec.virtio_modern_only,
        ),
    )
    print(f"qemu-runner exit={result.returncode} log={result.log_path} "
          f"diagnostics={result.diagnostic_log_path}", file=sys.stderr)
    if result.error_message is not None:
        print(f"qemu-runner error={result.error_message}", file=sys.stderr)
    if spec.stop_after_marker is not None:
        if result.intentionally_stopped:
            return 0
        print(
            f"thekernel: marker-gated stop/acceptance did not complete: {spec.stop_after_marker}",
            file=sys.stderr,
        )
        return result.returncode if result.returncode != 0 else 1
    if spec.completion_after_shutdown is not None:
        if (not result.guest_clean_shutdown or result.error_message is not None
                or spec.completion_after_shutdown not in result.log_path.read_text(
                    encoding="utf-8", errors="replace").splitlines()):
            print("thekernel: guest did not complete the smoke and shut down cleanly", file=sys.stderr)
            return result.returncode or 1
    if spec.shutdown_after_marker:
        try:
            validate_ktap_log(result.log_path.read_text(encoding="utf-8", errors="replace"),
                              allow_skip=spec.allow_ktap_skips)
        except (KtapError, OSError) as error:
            print(f"thekernel: guest: {error}", file=sys.stderr)
            return result.returncode or 1
        if not result.guest_clean_shutdown or result.error_message is not None:
            print("thekernel: guest did not shut down cleanly", file=sys.stderr)
            return result.returncode or 1
    return result.returncode


def prepare_desktop_home(path: Path | None = None) -> Path:
    if path is None:
        data_home = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
        path = data_home / "thekernel" / "desktop" / "home.ext4"
    path = path.expanduser().resolve()
    product_state.validate_storage(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    with product_state.state_lock(path.name, root=path.parent):
        if path.exists():
            if not path.is_file():
                raise ProductError(f"desktop home disk is not a file: {path}")
            return path
        mkfs = shutil.which("mkfs.ext4")
        if mkfs is None:
            raise ProductError("mkfs.ext4 is required to create the desktop home disk")
        with tempfile.NamedTemporaryFile(prefix=".home-", suffix=".ext4", dir=path.parent) as image:
            image.truncate(1024 * 1024 * 1024)
            image.flush()
            product_build.run_checked([mkfs, "-q", "-F", "-L", "thekernel-home", "-O",
                         "^64bit,^metadata_csum_seed,^orphan_file", image.name])
            os.fsync(image.fileno())
            # Publish only the fully formatted image, without replacing data
            # even if an external creator ignored our per-image lock.
            try:
                os.link(image.name, path)
            except FileExistsError:
                if not path.is_file():
                    raise ProductError(f"desktop home disk is not a file: {path}")
    return path


def run_gui_cmd(args: argparse.Namespace) -> int:
    if getattr(args, "width", 1920) <= 0 or getattr(args, "height", 1080) <= 0:
        raise ProductError("--width and --height must be positive")
    if args.extra_block:
        raise ProductError("run-gui reserves the extra disk for persistent home; use --home-disk")
    artifacts = product_build.artifacts_for(args, "system")
    resolve_run_cpus(args.smp, args.run_cpus)
    if not args.rootfs:
        rootfs = artifacts.root / "graphics-desktop" / "images" / "rootfs.ext2"
        if not args.no_build:
            rootfs = product_build.build_desktop_rootfs(artifacts)
        elif not rootfs.is_file():
            raise ProductError(
                f"desktop rootfs is missing: {rootfs}; rebuild it with "
                "make run-gui RUN_ARGS=--build (preserves the desktop home disk); "
                "a cold desktop/WebKit build can take a long time"
            )
        args.rootfs = str(rootfs)
    args.extra_block = str(prepare_desktop_home(Path(args.home_disk) if args.home_disk else None))
    return run_cmd(args)


def run_cmd(args: argparse.Namespace) -> int:
    width, height = getattr(args, "width", 800), getattr(args, "height", 600)
    if width <= 0 or height <= 0:
        raise ProductError("--width and --height must be positive")
    artifacts = product_build.artifacts_for(args)
    run_cpus = resolve_run_cpus(args.smp, args.run_cpus)
    rootfs = Path(args.rootfs).expanduser().resolve() if args.rootfs else None
    if rootfs is not None and not rootfs.is_file():
        raise ProductError(f"rootfs does not exist: {rootfs}")
    if not args.no_build:
        if rootfs is None:
            product_build.build_rootfs(artifacts)
        product_build.build_kernel(artifacts, rootfs=rootfs, rootfs_transport=args.rootfs_transport)
    input_after_marker = args.input_after_marker
    if (
        args.commands
        and input_after_marker is None
        and artifacts.profile == "shell"
    ):
        input_after_marker = "THEKERNEL_SHELL_READY"
    return run_product(
        artifacts,
        RunSpec(
            accel=args.accel,
            timeout=args.timeout,
            qemu_debug=getattr(args, "qemu_debug", None),
            gdb=args.gdb,
            workdir=Path(args.workdir) if args.workdir else None,
            interactive=args.interactive,
            graphics_profile=args.graphics_profile,
            graphics_width=width,
            graphics_height=height,
            audio_backend=getattr(args, "audio_backend", None),
            audio_device=getattr(args, "audio_device", "virtio"),
            cpu_pm=getattr(args, "cpu_pm", False),
            kernel_cmdline=getattr(args, "kernel_cmdline", None),
            powerdown_after_marker=getattr(args,"powerdown_after_marker",None),
            qmp_timeout_secs=args.timeout,
            qemu_extra_args=(
                (("-action", "reboot=reset", "-watchdog-action", "reset")
                 if getattr(args, "allow_reboot", False) else ())
                + (("-device", "intel-iommu,intremap=on")
                   if getattr(args, "vtd_q35", False) else ())
            ),
            kernel_irqchip_split=getattr(args, "vtd_q35", False),
            virtio_modern_only=getattr(args, "virtio_modern_only", False),
            input_after_marker=input_after_marker,
            stop_after_marker=args.stop_after_marker,
            commands=Path(args.commands) if args.commands else None,
            extra_block=Path(args.extra_block) if args.extra_block else None,
            nvme_disk=Path(args.nvme_disk) if args.nvme_disk else None,
            ahci_disk=Path(args.ahci_disk) if getattr(args, "ahci_disk", None) else None,
            sdhci_disk=Path(args.sdhci_disk) if getattr(args, "sdhci_disk", None) else None,
            e1000_model=getattr(args, "e1000_model", None),
            e1000_hostfwd_port=getattr(args, "e1000_tcp_port", None),
            usb_disk=Path(args.usb_disk) if args.usb_disk else None,
            usb_boot=getattr(args,"usb_boot",False),
            input_backend=args.input_backend,
            rootfs=rootfs,
            rootfs_transport=args.rootfs_transport,
            run_cpus=run_cpus,
        ),
    )


def system_test_cmd(args: argparse.Namespace) -> int:
    artifacts = product_build.artifacts_for(args, "system")
    run_cpus = resolve_run_cpus(args.smp, args.run_cpus)
    vtd_q35 = getattr(args, "vtd_q35", False)
    rootfs_transport = "drive" if vtd_q35 else "module"
    if not args.no_build:
        product_build.build_rootfs(artifacts)
        product_build.build_kernel(artifacts, rootfs_transport=rootfs_transport)
    return run_product(
        artifacts,
        RunSpec(
            accel=args.accel,
            cpu_pm=getattr(args, "cpu_pm", False),
            kernel_cmdline=(getattr(args, "guest_kernel_cmdline", None)
                            if getattr(args, "guest_kernel_cmdline", None) is not None
                            else os.environ.get("THEKERNEL_TEST_CMDLINE")),
            timeout=args.timeout,
            qemu_debug=getattr(args, "qemu_debug", None),
            workdir=Path(args.workdir) if args.workdir else None,
            interactive=False,
            graphics_profile="headless",
            input_after_marker=None,
            stop_after_marker=None,
            commands=None,
            extra_block=None,
            shutdown_after_marker=True,
            # The gating lane: a panic in the middle of a case used to spend the
            # case budget and land as `case-timeout`, which sends the next reader
            # hunting a slow test instead of a dead kernel.
            detect_kernel_crash=True,
            allow_ktap_skips=args.allow_skip,
            rootfs_transport=rootfs_transport,
            run_cpus=run_cpus,
            qemu_extra_args=(("-device", "intel-iommu,intremap=on")
                             if vtd_q35 else ()),
            kernel_irqchip_split=vtd_q35,
        ),
    )


def guest_tool_run(args: argparse.Namespace, command: str, marker: str, cpus: int) -> tuple[int, Path]:
    artifacts = product_build.artifacts_for(args, "shell")
    if not args.no_build:
        product_build.build_rootfs(artifacts)
        product_build.build_kernel(artifacts)
    runs = Path(args.workdir).expanduser().resolve() if args.workdir else product_state.state_root() / "runs"
    product_state.validate_storage(runs)
    runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="suite-", dir=runs))
    commands = directory / "commands"
    commands.write_text(f"{command} && echo {marker}\n/bin/busybox poweroff -f\nexit\n", encoding="utf-8")
    result = run_product(artifacts, RunSpec(
        accel="kvm", timeout=args.timeout, workdir=directory, interactive=False,
        input_after_marker="THEKERNEL_SHELL_READY", stop_after_marker=None,
        commands=commands, extra_block=None, run_cpus=cpus,
        qemu_debug=args.qemu_debug))
    log = directory / "console.log"
    if result == 0:
        lines = log.read_text(encoding="utf-8", errors="replace").splitlines()
        if marker not in lines:
            failed = next((line for line in lines if FAIL_LINE.match(line.strip())), None)
            detail = failed or f"missing {marker}"
            raise ProductError(f"guest tool failed ({cpus} vCPU): {detail}; log={log}")
    return result, log
