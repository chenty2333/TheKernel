"""Architecture-specific QEMU command construction."""

from __future__ import annotations

from pathlib import Path

from .model import Arch, Drive, DriveMode, GraphicsProfile
from .profiles import GRAPHICS_PROFILES, graphics_device


class CommandError(ValueError):
    """Raised for an invalid QEMU command configuration."""


VALID_DRIVE_MODES = frozenset({"snapshot", "readonly", "rw"})
Q35_MACHINE = "q35,max-ram-below-4g=2G"
# QEMU masks invariant TSC from `-cpu host` because it blocks live migration,
# which these guests never use.  Without it TheKernel falls back to HPET, an
# exiting MMIO read on every clock query, so a VM would measure a clock the
# target hardware does not have.  Both kernels in a comparison get the same.
_ACCEL_CPU_MODELS = {"kvm": "host,+invtsc", "tcg": "max"}
# Linux guests use PAT for graphics memory; QEMU's KVM accelerator must honor
# it for the virgl/Venus paths (QEMU 11.1.2 supports this property).
_KVM_ACCEL_OPTIONS = "kvm,honor-guest-pat=on"
_RUNNER_OWNED_OPTIONS = frozenset({"-accel", "-cpu", "-serial", "-chardev", "-nographic"})


def _escaped_path(path: Path) -> str:
    # QEMU keyval syntax escapes a literal comma as a doubled comma.
    return str(path).replace(",", ",,")


def _validate_extra_args(extra_args: tuple[str, ...]) -> None:
    """Keep runner-owned CPU, accelerator, and serial selections non-overridable."""

    for argument in extra_args:
        option = argument.split("=", 1)[0]
        if option in _RUNNER_OWNED_OPTIONS:
            raise CommandError(f"extra_args must not override runner-owned {option}")


def drive_options(
    path: Path,
    drive_id: str,
    *,
    mode: DriveMode,
) -> str:
    if mode not in VALID_DRIVE_MODES:
        raise CommandError(f"unsupported drive mode: {mode}")
    # Keep the host-side storage policy reproducible.  QEMU's automatic AIO
    # selection can choose io_uring and then fail during setup under otherwise
    # valid locked-memory/resource limits, before the guest even starts.
    options = f"file={_escaped_path(path)},if=none,format=raw,id={drive_id}"
    if mode == "snapshot":
        options += ",snapshot=on"
    elif mode == "readonly":
        options += ",readonly=on"
    options += ",aio=threads"
    return options


def _append_pci_drive(
    command: list[str],
    drive: Drive,
    drive_id: str,
) -> None:
    device = f"virtio-blk-pci,drive={drive_id}"
    command.extend(
        [
            "-drive",
            drive_options(drive.path, drive_id, mode=drive.mode),
            "-device",
            device,
        ]
    )


def build_qemu_command(
    *,
    arch: Arch,
    kernel: Path,
    rootfs: Drive | None,
    extra_block: Drive | None = None,
    nvme_disk: Drive | None = None,
    ahci_disk: Drive | None = None,
    sdhci_disk: Drive | None = None,
    e1000_model: str | None = None,
    e1000_hostfwd_port: int | None = None,
    usb_disk: Drive | None = None,
    usb_boot: bool = False,
    input_backend: str = "virtio",
    esp: Drive | None = None,
    ovmf_code: Path | None = None,
    ovmf_vars: Path | None = None,
    direct_kernel: bool = False,
    memory: str = "1G",
    cpus: int = 1,
    qemu_binary: str | None = None,
    accel: str | None = None,
    graphics_profile: GraphicsProfile = "headless",
    graphics_width: int = 800,
    graphics_height: int = 600,
    audio_device: str = "virtio",
    audio_backend: str | None = None,
    audio_path: Path | None = None,
    qmp_socket: Path | None = None,
    diagnostic_log_path: Path | None = None,
    extra_args: tuple[str, ...] = (),
    cpu_pm: bool = False,
    kernel_irqchip_split: bool = False,
    virtio_modern_only: bool = False,
) -> tuple[str, ...]:
    """Build the deterministic architecture-specific QEMU topology."""

    if cpus <= 0:
        raise CommandError("CPU count must be positive")
    if not memory:
        raise CommandError("memory size must not be empty")
    if graphics_profile not in GRAPHICS_PROFILES:
        raise CommandError(f"unsupported graphics profile: {graphics_profile}")
    if graphics_width <= 0 or graphics_height <= 0:
        raise CommandError("graphics dimensions must be positive")
    if audio_device not in {"virtio", "hda"}:
        raise CommandError("unsupported audio device")
    if audio_backend not in {None, "pa", "wav"}:
        raise CommandError("unsupported audio backend")
    if (audio_backend == "wav") != (audio_path is not None):
        raise CommandError("WAV audio requires its output path; other backends must not supply one")
    if qmp_socket is not None and (
        not str(qmp_socket) or any(char in str(qmp_socket) for char in ",\n\r")
    ):
        raise CommandError("QMP socket path must be QEMU-safe")
    if input_backend not in {"virtio", "usb"}:
        raise CommandError(f"unsupported input backend: {input_backend}")
    if cpu_pm and accel != "kvm":
        raise CommandError("cpu-pm passthrough requires --accel kvm")
    if kernel_irqchip_split and arch != "x86_64":
        raise CommandError("split kernel irqchip is supported only on x86_64")
    _validate_extra_args(extra_args)
    if usb_boot and (arch != "x86_64" or usb_disk is None or rootfs is not None or direct_kernel):
        raise CommandError("USB boot requires x86 UEFI, USB disk, and no other root drive")
    qemu_argv = [qemu_binary or "qemu-system-x86_64"]
    if arch == "x86_64":
        machine = Q35_MACHINE + (",kernel-irqchip=split" if kernel_irqchip_split else "")
        if direct_kernel:
            command = [
                *qemu_argv,
                "-machine",
                machine,
                "-kernel",
                str(kernel),
                "-m",
                memory,
                "-smp",
                str(cpus),
            ]
        else:
            if esp is None:
                raise CommandError(
                    "x86_64 UEFI boot requires a GPT ESP; pass --esp or use --direct-kernel"
                )
            if ovmf_code is None or ovmf_vars is None:
                raise CommandError(
                    "x86_64 UEFI boot requires OVMF code and writable vars images"
                )
            if esp.mode != "snapshot":
                raise CommandError("x86_64 ESP must use snapshot mode")
            command = [
                *qemu_argv,
                "-machine",
                machine,
                "-drive",
                f"if=pflash,format=raw,readonly=on,aio=threads,file={_escaped_path(ovmf_code)}",
                "-drive",
                f"if=pflash,format=raw,aio=threads,file={_escaped_path(ovmf_vars)}",
                *([] if usb_boot else ["-drive", f"file={_escaped_path(esp.path)},if=ide,format=raw,snapshot=on,aio=threads"]),
                "-m",
                memory,
                "-smp",
                str(cpus),
            ]
        command.extend(
            [
                # q35's defaults include VGA and PS/2 input.  Define the
                # entire guest-visible graphics/input topology instead.
                "-nodefaults",
                "-serial",
                "stdio",
                "-display",
                GRAPHICS_PROFILES[graphics_profile].display,
                "-device",
                graphics_device(graphics_profile, graphics_width, graphics_height),
                "-object",
                "rng-random,filename=/dev/urandom,id=rng0",
                "-device",
                "virtio-rng-pci,rng=rng0",
            ]
        )
        if audio_backend is not None and audio_device == "hda":
            backend = f"{audio_backend},id=hda-audio,out.frequency=48000,out.channels=2,out.format=s16"
            if audio_path is not None:
                backend += f",path={_escaped_path(audio_path)}"
            command.extend(["-audiodev", backend, "-device", "ich9-intel-hda", "-device", "hda-duplex,audiodev=hda-audio"])
        if audio_backend is not None and audio_device == "virtio":
            backend = f"{audio_backend},id=desktop-audio"
            if audio_path is not None:
                backend += f",path={_escaped_path(audio_path)}"
            command.extend(["-audiodev", backend, "-device", "virtio-sound-pci,audiodev=desktop-audio,streams=1"])
        if input_backend == "virtio":
            command.extend([
                "-device",
                "pcie-root-port,id=rp-input-kbd,slot=2,chassis=2",
                "-device",
                "virtio-keyboard-pci,id=input-kbd,bus=rp-input-kbd",
                "-device",
                "pcie-root-port,id=rp-input-mouse,slot=3,chassis=3",
                "-device",
                "virtio-mouse-pci,id=input-mouse,bus=rp-input-mouse",
                "-device",
                "pcie-root-port,id=rp-input-tablet,slot=4,chassis=4",
                "-device",
                "virtio-tablet-pci,id=input-tablet,bus=rp-input-tablet",
            ])
        if input_backend == "usb" or usb_disk is not None:
            command.extend(["-device", "qemu-xhci,id=xhci"])
        if input_backend == "usb":
            command.extend([
                "-device", "usb-kbd,id=input-kbd,bus=xhci.0",
                "-device", "usb-mouse,id=input-mouse,bus=xhci.0",
                "-device", "usb-tablet,id=input-tablet,bus=xhci.0",
            ])
        if usb_disk is not None:
            command.extend([
                "-drive", drive_options(usb_disk.path, "usb-disk", mode=usb_disk.mode),
                "-device", "usb-storage,id=usb-storage,bus=xhci.0,drive=usb-disk" + (",bootindex=1" if usb_boot else ""),
            ])
        if diagnostic_log_path is not None:
            command.extend([
                "-chardev",
                f"file,id=kernel-log,path={_escaped_path(diagnostic_log_path)},append=on",
                "-serial", "chardev:kernel-log",
            ])
        if accel is not None:
            accel_option = _KVM_ACCEL_OPTIONS if accel == "kvm" else accel
            command.extend(["-accel", accel_option])
            cpu_model = _ACCEL_CPU_MODELS.get(accel)
            if cpu_model is not None:
                command.extend(["-cpu", cpu_model])
        if qmp_socket is not None:
            command.extend(["-qmp", f"unix:{qmp_socket},server=on,wait=off"])
        if rootfs is not None:
            _append_pci_drive(command, rootfs, "rootfs")
        command.extend(
            [
                "-no-reboot",
                "-device",
                "virtio-net-pci,netdev=net0",
                "-netdev",
                "user,id=net0",
                "-rtc",
                "base=utc",
            ]
        )
        if nvme_disk is not None:
            command.extend(["-drive", drive_options(nvme_disk.path, "nvme-disk", mode=nvme_disk.mode),
                            "-device", "nvme,drive=nvme-disk,serial=TK-NVME-TEST,max_ioqpairs=4"])
        if ahci_disk is not None:
            command.extend([
                "-device", "ich9-ahci,id=ahci",
                "-drive", drive_options(ahci_disk.path, "ahci-disk", mode=ahci_disk.mode),
                "-device", "ide-hd,drive=ahci-disk,bus=ahci.0",
            ])
        if sdhci_disk is not None:
            command.extend([
                "-device", "sdhci-pci,id=sdhci",
                "-drive", drive_options(sdhci_disk.path, "sd-card-drive", mode=sdhci_disk.mode),
                "-device", "sd-card,drive=sd-card-drive",
            ])
        if e1000_model is not None:
            netdev = "user,id=e1000net0"
            if e1000_hostfwd_port is not None:
                netdev += f",hostfwd=tcp:127.0.0.1:{e1000_hostfwd_port}-:8080"
            command.extend([
                "-netdev", netdev,
                "-device", f"{e1000_model},netdev=e1000net0,mac=52:54:00:00:00:03",
            ])
        if extra_block is not None:
            _append_pci_drive(command, extra_block, "extra")
        if cpu_pm:
            command.extend(("-overcommit", "cpu-pm=on"))
        if extra_args:
            command.extend(extra_args)
        if kernel_irqchip_split:
            # The VT-d topology passes IOVAs through the DMA HAL. Transitional
            # VirtIO PCI devices neither advertise ACCESS_PLATFORM nor support
            # it; use modern-only devices and let them advertise the feature so
            # the guest can negotiate platform DMA addresses.
            for index, option in enumerate(command[:-1]):
                if option == "-device" and command[index + 1].startswith("virtio-"):
                    command[index + 1] += ",disable-legacy=on,iommu_platform=on"
        elif virtio_modern_only:
            # Isolate the modern VirtIO path without adding an IOMMU device or
            # changing the platform DMA addresses returned by an identity HAL.
            for index, option in enumerate(command[:-1]):
                if option == "-device" and command[index + 1].startswith("virtio-"):
                    command[index + 1] += ",disable-legacy=on"
        return tuple(command)

    raise CommandError(f"unsupported architecture: {arch}")
