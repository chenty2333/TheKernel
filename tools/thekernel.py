#!/usr/bin/env python3
"""Direct product build, boot, and system-test entry point for TheKernel."""

from __future__ import annotations

import argparse
import math
import os
import sys
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[1]
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

from tools import product_boot, product_build, product_graphics, product_state, product_suites
from tools.product_state import MACHINE_PROFILES, TOOL_PAYLOADS, ProductError
from tools.qemu_runner import ProcessError, RunnerError
from tools.qemu_runner.kernel_benchmark import BENCHMARK_SUITES
from tools.qemu_runner.profiles import BENCHMARK_FAULTS, BENCHMARK_PROFILES, GRAPHICS_PROFILES
from tools.verification import verify_cmd


def positive_timeout(value: str) -> float:
    try:
        timeout = float(value)
    except ValueError as error:
        raise argparse.ArgumentTypeError("timeout must be a number") from error
    if timeout <= 0 or not math.isfinite(timeout):
        raise argparse.ArgumentTypeError("timeout must be a positive finite number")
    return timeout


def add_variant_arguments(parser: argparse.ArgumentParser, *, profiles: bool = True) -> None:
    parser.add_argument("--usb-dbc", action="store_true",
                        help="opt-in xHCI USB debug console (hardware unverified; QEMU has no DbC)")
    parser.add_argument("--smp", type=int, default=4)
    parser.add_argument("--memory", default="1G")
    parser.add_argument("--asid-fast-switch", action="store_true")
    parser.add_argument("--rseq-slice-extension", action="store_true",
                        help="use the native rseq slice-extension variant in separate artifact paths; "
                             "test --suite abi selects its enabled compatibility lane")
    parser.add_argument("--m5-candidate", action="store_true",
                        help="build or validate the experimental scheduler/I/O candidate in separate artifact paths")
    parser.add_argument("--io-submit-batch", action="store_true",
                        help="enable the experimental I/O submission batch independently in separate artifact paths")
    parser.add_argument("--io-notify-fastpath", action="store_true",
                        help="enable the experimental no-mark fanotify permission fast path in separate artifact paths")
    parser.add_argument("--net-rtl8125", action="store_true", help="build the unverified RTL8125B/BG polling driver")
    parser.add_argument("--net-rtl8168", action="store_true", help="build the unverified RTL8168H family driver")
    parser.add_argument("--net-igc", action="store_true",
                        help="build the Intel i225/i226 (igc) NIC probe into the product kernel; "
                             "no QEMU machine has this device, so a boot exercises the "
                             "'no supported device present' verdict and nothing else")
    parser.add_argument(
        "--platform",
        choices=tuple(sorted(MACHINE_PROFILES)),
        default="q35-uefi",
        help="machine profile to build or boot; it selects the configuration file "
             "and the compile-time CPU admission limit, not the QEMU machine",
    )
    parser.add_argument(
        "--toolchain",
        choices=TOOL_PAYLOADS,
        default=argparse.SUPPRESS,
        help="guest tool payload to build into the image; `none` is the baseline "
             "image, `tcc` adds a native C compiler and its musl sysroot, `nested` "
             "is `tcc` plus a static system emulator and the image it boots, "
             "`glibc` adds a dynamic loader, shared libc and a dynamic smoke "
             "program, and `gcc` is `glibc` plus a real distribution C compiler.  "
             "The default follows THEKERNEL_TOOLCHAIN, and passing the flag wins "
             "over it",
    )
    if profiles:
        parser.add_argument(
            "--profile",
            choices=("system", "shell"),
            default="system",
        )


def add_run_arguments(parser: argparse.ArgumentParser, *, build_by_default: bool = True) -> None:
    add_variant_arguments(parser)
    parser.add_argument(
        "--run-cpus",
        type=int,
        help="boot the --smp artifact with this many QEMU CPUs (1 through --smp)",
    )
    build_options = parser.add_mutually_exclusive_group()
    build_options.add_argument(
        "--no-build",
        action="store_true",
        help="boot existing kernel, ESP, and rootfs artifacts without rebuilding",
    )
    if not build_by_default:
        build_options.add_argument(
            "--build",
            dest="no_build",
            action="store_false",
            help="build or update the kernel and desktop images before booting",
        )
    parser.set_defaults(no_build=not build_by_default)
    parser.add_argument("--accel", choices=("tcg", "kvm"), default="tcg")
    parser.add_argument("--timeout", type=positive_timeout, default=300.0)
    parser.add_argument("--workdir")
    parser.add_argument("--qemu-debug", help="QEMU -d categories; write workdir/qemu-debug.log")
    parser.add_argument(
        "--vtd-q35",
        action="store_true",
        help="run the QEMU VT-d acceptance topology: q35 split irqchip and intel-iommu,intremap=on",
    )
    parser.add_argument(
        "--virtio-modern-only",
        action="store_true",
        help="use modern-only VirtIO PCI devices without adding an IOMMU device",
    )
    parser.add_argument("--gdb", action="store_true",
                        help="serve workdir/gdb.sock; pause on guest shutdown/reboot/panic for inspection")
    parser.add_argument("--rootfs-transport", choices=("module", "drive"), default="module")
    parser.add_argument("--kernel-cmdline", help="append literal kernel arguments to a per-run GRUB config")
    parser.add_argument("--cpu-pm", action="store_true", help="KVM: pass HLT/MWAIT power management to the guest")
    parser.add_argument("--powerdown-after-marker", help="inject the ACPI power button with QMP after a guest marker")
    parser.add_argument("--allow-reboot", action="store_true", help="allow real VM reboots for watchdog/reset tests")
    parser.add_argument("--interactive", action="store_true")
    parser.add_argument("--width", type=int, default=800, help="guest display width in pixels")
    parser.add_argument("--height", type=int, default=600, help="guest display height in pixels")
    parser.add_argument("--audio-device", choices=("virtio", "hda"), default="virtio", help="select the appended playback controller")
    parser.add_argument("--audio-backend", choices=("pa", "wav"),
                        help="attach VirtIO playback through host PulseAudio or workdir/audio.wav")
    parser.add_argument(
        "--graphics-profile",
        choices=tuple(GRAPHICS_PROFILES),
        default="headless",
        help="select the explicit QEMU display and virtio-gpu topology",
    )
    parser.add_argument("--commands", help="forward this command file to the guest in this process")
    parser.add_argument("--input-after-marker")
    parser.add_argument("--stop-after-marker")
    parser.add_argument("--extra-block")
    parser.add_argument("--nvme-disk", help="attach a disposable image as NVMe; guest writes remain disabled by default")
    parser.add_argument("--ahci-disk", help="attach a disposable image to QEMU ich9-ahci as ide-hd")
    parser.add_argument("--sdhci-disk", help="attach a disposable image to QEMU sdhci-pci as sd-card")
    parser.add_argument("--e1000-model", choices=("e1000", "e1000e", "igb"), help="attach one QEMU Intel Ethernet model to the user network")
    parser.add_argument("--e1000-tcp-port", type=int, help="forward this loopback host TCP port to guest e1000 TCP port 8080")
    parser.add_argument("--usb-boot", action="store_true", help="boot solely from --usb-disk (ESP and rootfs on USB); no SATA or VirtIO root")
    parser.add_argument("--usb-disk", help="attach an existing writable image as USB mass storage")
    parser.add_argument("--input-backend", choices=("virtio", "usb"), default="virtio",
                        help="select VirtIO input or xHCI USB keyboard and mouse")
    parser.add_argument(
        "--rootfs",
        help="boot this existing rootfs image instead of the standard generated rootfs",
    )


def add_graphics_smoke_arguments(parser: argparse.ArgumentParser) -> None:
    add_variant_arguments(parser)
    parser.add_argument("--rootfs", help="existing graphics rootfs.ext2 image")
    parser.add_argument("--flavor", choices=product_graphics.graphics_smoke_flavors(), default="headless-abi-smoke")
    parser.add_argument("--screenshot", help="QMP screendump PPM output path")
    parser.add_argument("--accel", choices=("tcg", "kvm"), default="tcg")
    parser.add_argument(
        "--timeout",
        type=positive_timeout,
        default=None,
        help="whole-run timeout in seconds; the default is 300, or 900 for the "
             "guest suite when the `nested` or `gcc` toolchain payload is "
             "selected, because their longest cases exceed 300.  An explicit "
             "value always wins",
    )
    parser.add_argument("--workdir")
    parser.add_argument(
        "--no-build",
        action="store_true",
        help="boot existing kernel and ESP artifacts without rebuilding them",
    )
    parser.add_argument(
        "--graphics-profile",
        choices=tuple(GRAPHICS_PROFILES),
        default="headless",
        help="QEMU display topology; headless uses QMP screendump without a host window",
    )


def add_benchmark_arguments(parser: argparse.ArgumentParser) -> None:
    add_variant_arguments(parser, profiles=False)
    parser.add_argument("--rootfs", help="prepared shell rootfs image; apps needs apps-dev assets (graphics needs q35-graphics-benchmark)")
    parser.add_argument("--accel", choices=("kvm",), default="kvm")
    parser.add_argument("--timeout", type=positive_timeout, default=1800.0)
    parser.add_argument("--fault", choices=tuple(sorted(BENCHMARK_FAULTS)))
    parser.add_argument("--workdir")
    parser.add_argument("--linux-oracle-log")
    parser.add_argument(
        "--graphics-profile",
        choices=BENCHMARK_PROFILES,
        default="virgl-interactive",
    )


def test_cmd(args: argparse.Namespace) -> int:
    if args.suite == "all" and getattr(args, "rseq_slice_extension", False):
        raise ProductError("use test --suite abi --rseq-slice-extension for the enabled compatibility lane")
    if args.suite != "apps" and getattr(args, "accel", None) is None:
        args.accel = "tcg"
    if getattr(args, "kernel_cmdline", None) is not None and args.suite != "fbcon":
        raise ProductError("test --kernel-cmdline is currently supported only for --suite fbcon")
    if getattr(args, "app", None) and args.suite != "apps":
        raise ProductError("test --app requires --suite apps")
    # `fbcon` is deliberately not part of `all`: it asserts on a firmware
    # framebuffer and therefore fixes the graphics profile and the screenshot
    # path, which the other suites select independently.  Run it as
    # `test --suite fbcon --graphics-profile firmware-fb --screenshot OUT.ppm`.
    suites = ("host", "guest", "abi", "graphics", "cpu") if args.suite == "all" else (args.suite,)
    explicit_timeout = args.timeout
    for suite in suites:
        # Resolved per suite rather than once: under `--suite all` the guest
        # suite's larger default must not leak into the others.
        args.timeout = (explicit_timeout if explicit_timeout is not None
                        else product_suites.suite_default_timeout(suite))
        if suite == "host":
            product_suites.host_test_cmd()
        elif suite == "guest":
            result = product_boot.system_test_cmd(args)
            if result:
                return result
        elif suite == "abi":
            product_build.run_checked([sys.executable, "tools/ci/linux_abi_gate.py", "all", "--final"])
            result = product_suites.abi_test_cmd(args)
            if result:
                return result
        elif suite == "apps":
            result = product_suites.apps_test_cmd(args)
            if result:
                return result
        elif suite == "graphics":
            if not args.rootfs or not args.screenshot:
                raise ProductError("graphics suite requires --rootfs and --screenshot")
            result = product_graphics.graphics_smoke_cmd(args)
            if result:
                return result
        elif suite == "fbcon":
            result = product_graphics.fbcon_suite_cmd(args)
            if result:
                return result
        elif suite == "cpu":
            result = product_suites.cpu_test_cmd(args)
            if result:
                return result
    return 0


def bench_cmd(args: argparse.Namespace) -> int:
    if (getattr(args, "m5_candidate", False) or getattr(args, "io_submit_batch", False)
            or getattr(args, "io_notify_fastpath", False)):
        raise ProductError("benchmark baseline must use default policies; supply prepared candidate kernel and ESP paths")
    if getattr(args, "io_target", False) and args.suite != "io":
        raise ProductError("--io-target requires --suite io")
    if getattr(args, "io_trace", False) and (not getattr(args, "io_target", False) or args.iterations != 64 or args.trials != 1):
        raise ProductError("--io-trace requires --io-target --iterations 64 --trials 1")
    if args.suite == "graphics":
        if not args.rootfs or not args.workdir or not args.linux_oracle_log:
            raise ProductError("graphics benchmark requires --rootfs, --workdir and --linux-oracle-log")
        return product_graphics.graphics_benchmark_cmd(args)
    return product_suites.kernel_benchmark_cmd(args)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="./tools/thekernel.py")
    sub = parser.add_subparsers(dest="command", required=True)

    verify = sub.add_parser("verify", help="run repository verification (daily, full, hardware)")
    verify.add_argument("--tier", choices=("daily", "full", "hardware"), default="daily")
    verify.set_defaults(func=verify_cmd)

    build = sub.add_parser("build", help="build the x86_64 q35/UEFI kernel and ESP")
    add_variant_arguments(build)
    build.add_argument(
        "--rootfs",
        help="stage this existing rootfs image as the Multiboot2 module instead of building one",
    )
    build.add_argument("--rootfs-transport", choices=("module", "drive"), default="module")
    build.set_defaults(func=product_build.build_cmd)

    lint = sub.add_parser("lint", help="run Clippy for the product kernel configuration")
    add_variant_arguments(lint)
    lint.add_argument("--workspace", action="store_true",
                      help="escalation, not the gate: lint every workspace member on the host "
                           "target instead of the three packages the CI gate covers")
    lint.add_argument("--deny-warnings", action="store_true",
                      help="escalation, not the gate: promote every warning that survives the "
                           "in-code allowances to an error.  The tree does not pass this today; "
                           "no verification tier runs it")
    lint.set_defaults(func=product_build.lint_cmd)

    clean = sub.add_parser("clean", help="remove generated run, output, and cache directories")
    clean.set_defaults(func=product_build.clean_cmd)

    run_parser = sub.add_parser("run", help="build and boot the product image")
    add_run_arguments(run_parser)
    run_parser.set_defaults(func=product_boot.run_cmd)

    gui_parser = sub.add_parser("run-gui", help="boot the existing Weston desktop; use --build to update images")
    add_run_arguments(gui_parser, build_by_default=False)
    gui_parser.add_argument("--home-disk", help="persistent desktop home image (created once if missing)")
    gui_parser.set_defaults(func=product_boot.run_gui_cmd, profile="system", interactive=True,
                            graphics_profile="virgl-interactive", rootfs_transport="drive",
                            width=1920, height=1080, memory="2G", accel="kvm", audio_backend="pa")

    test = sub.add_parser("test", help="run a checked host or guest suite")
    add_graphics_smoke_arguments(test)
    test.add_argument(
        "--suite",
        choices=("host", "guest", "abi", "apps", "graphics", "cpu", "fbcon", "all"),
        required=True,
        help="suite to run; apps requires explicit --accel (TCG is diagnostic only)",
    )
    test.add_argument("--run-cpus", type=int)
    test.add_argument("--kernel-cmdline", help="fbcon only: append literal boot arguments")
    test.add_argument("--guest-kernel-cmdline", help="guest suite: append literal boot arguments")
    test.add_argument("--cpu-pm", action="store_true", help="KVM guest: pass HLT/MWAIT power management through")
    test.add_argument("--allow-skip", action="store_true")
    test.add_argument("--qemu-debug", help="QEMU -d categories; write workdir/qemu-debug.log")
    test.add_argument(
        "--vtd-q35",
        action="store_true",
        help="run the QEMU VT-d acceptance topology: q35 split irqchip and intel-iommu,intremap=on",
    )
    test.add_argument("--gdb", action="store_true",
                      help="graphics smoke: serve workdir/gdb.sock and pause on guest shutdown/reboot/panic")
    test.add_argument("--linux-kernel", help="already built Linux 7.2.3 oracle bzImage for ABI/apps differential")
    test.add_argument("--app", action="append", help="select one application in the apps suite (repeatable)")
    # The usual TCG default must not implicitly select the apps diagnostic.
    test.set_defaults(func=test_cmd, accel=None)
    bench = sub.add_parser("bench", help="run kernel comparison or graphics benchmark experiments")
    add_benchmark_arguments(bench)
    bench.add_argument("--no-build", action="store_true")
    bench.add_argument("--run-cpus", type=int)
    bench.add_argument("--iterations", type=int, default=1000)
    bench.add_argument("--trials", type=int, default=10)
    bench.add_argument("--io-target", action="store_true", help="run only the predeclared 4 KiB random fixed buffered read QD32 target")
    bench.add_argument("--io-trace", action="store_true", help="capture TheKernel measured-phase lifecycle events (target, 64 iterations, one trial)")
    bench.add_argument("--linux-kernel", help="already built Linux 7.2.3 oracle bzImage")
    bench.add_argument("--candidate-kernel")
    bench.add_argument("--candidate-esp")
    bench.add_argument("--host-cpus", help="common QEMU CPU affinity mask, e.g. 0,1,2,3")
    bench.add_argument("--suite", choices=(*BENCHMARK_SUITES, "graphics"), required=True,
                       help="native runs microbench groups; all adds scheduler/io, not apps; apps requires a prepared apps-dev rootfs")
    bench.set_defaults(func=bench_cmd)
    return parser


def main(argv: list[str] | None = None) -> int:
    try:
        args = build_parser().parse_args(argv)
        # The payload selection changes which rootfs image is built and which
        # one the kernel embeds, so the parsed `--toolchain` value is exported
        # before any command resolves artifact paths.  Reading
        # product_state.selected_tool_payload() here instead would just echo the environment
        # back and silently discard the flag.
        os.environ["THEKERNEL_TOOLCHAIN"] = product_state.selected_tool_payload(
            getattr(args, "toolchain", None)
        )
        with product_state.state_lock("activity", shared=args.command != "clean", blocking=args.command != "clean"):
            return int(args.func(args))
    except (ProductError, RunnerError, ProcessError, OSError) as error:
        print(f"thekernel: {error}", file=sys.stderr)
        return 2
    except KeyboardInterrupt:
        return 130


if __name__ == "__main__":
    raise SystemExit(main())
