"""Product graphics acceptance, benchmark, and firmware framebuffer checks."""

from __future__ import annotations

import argparse
import dataclasses
import re
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path
from typing import Mapping

from tools import product_boot, product_build, product_state
from tools.product_state import REPO_ROOT, Artifacts, ProductError
from tools.qemu_runner import ProcessError, RunnerError
from tools.qemu_runner.console_font import ConsoleFont
from tools.qemu_runner.graphics_benchmark import (
    BENCHMARK_COMPLETE_MARKER,
    benchmark_checkpoints,
    renderer_for_profile,
)
from tools.qemu_runner.graphics_metrics import (
    GraphicsMetricError, enforce_graphics_metrics, parse_graphics_metrics,
)
from tools.qemu_runner.model import QmpCheckpoint, QmpColorBlock, QmpConsoleLine, QmpTextCells
from tools.qemu_runner.runner import _validate_output_destinations
from tools.qemu_runner.screenshot import measure_text_cells


# The firmware framebuffer acceptance suite.
#
# The guest is the ordinary system-test image.  What makes this suite different
# is the display: `firmware-fb` has no virtio-gpu at all, so the only surface
# the kernel can draw on is the one the firmware's GOP left behind -- the same
# configuration as the serial-less N305.  The kernel mirrors its own log ring
# into that console, so the screen shows the boot log with no cooperation from
# userspace, and a screendump of it is the whole acceptance condition.
FBCON_PROFILE = "firmware-fb"
# Exact, ANSI-stripped console lines: the QMP marker gate matches a whole line,
# so the timeout suffix belongs to the marker.  `test_fbcon_marker_is_what_the_
# guest_prints` proves this literal against the guest source on the host, before
# a boot can burn a run discovering the same thing.
FBCON_MARKER = "# THEKERNEL_TEST_BEGIN 1 mounts timeout_seconds=60"
# `report_framebuffer` in crates/ax/tk-axplat-x86-pc/src/boot_info.rs
# prints the mode the kernel accepted from the Multiboot2 tag, on the raw early
# diagnostic channel.  That channel is written before the log ring exists, so
# unlike the later `info!` lines it is always complete in kernel.log even when
# the run is stopped with SIGKILL; the ring-fed diagnostic drain lags the guest
# and its tail is lost.  Reading the geometry from here is what ties the
# screendump to the surface the kernel was handed: a screenshot of any other
# device cannot match, and a declined or absent tag is a distinguishable,
# quotable failure instead of a blank screen.
FBCON_BOOT_FRAMEBUFFER_RE = re.compile(
    r"MB2 framebuffer: addr=(?P<address>0x[0-9a-fA-F]+) "
    r"(?P<width>\d+)x(?P<height>\d+) bpp=(?P<bpp>\d+) pitch=(?P<pitch>\d+)"
)
FBCON_BOOT_FRAMEBUFFER_ANY_RE = re.compile(r"MB2 framebuffer: .*")
# The console is 8x16 cells of exact `0xd0d0d0` ink on exact black, cleared
# before every repaint.  The floors sit well below what a screen of boot log
# holds (measured on a real screendump: 14009 ink pixels across 926 cells, from
# the 9 lines the console had painted at the first test marker) and well above
# what a blank frame or a wrong-stride frame contains, which is the band this
# oracle has to separate.
FBCON_TEXT_CELLS = QmpTextCells(
    cell_width=8,
    cell_height=16,
    ink=(0xD0, 0xD0, 0xD0),
    background=(0, 0, 0),
    min_ink_pixels=4096,
    min_inked_cells=256,
    # The font's own invariant, and the only rule here that sees a render which
    # kept the console's exact colours but painted one pixel off.
    require_clear_cell_borders=True,
)


def fbcon_readable_lines() -> tuple[QmpConsoleLine, ...]:
    """The lines that must be readable on the firmware framebuffer.

    Two of them are the guest's own userspace output and one is the kernel log
    mirror, which is the split that matters: the mirror proves the kernel's log
    reached a serial-less screen, and the KTAP lines prove the ordinary console
    write path did too.  The gate line is asserted as well as gated on, so the
    suite proves the console presented the very bytes whose arrival on the
    serial stream triggered the screendump.

    The font comes from the kernel's generated table, so these expectations are
    rendered exactly as the console renders them and follow it if it changes.
    """

    font = ConsoleFont.load()
    return (
        QmpConsoleLine("guest userspace: KTAP banner", font.cells("KTAP version 1")),
        QmpConsoleLine("guest userspace: the gated marker line",
                       font.cells("# THEKERNEL_TEST_BEGIN 1 mounts")),
        # A record the mirror brought to the screen, which is the half of the
        # proof the two lines above cannot give.  Two things narrow the choice
        # to nearly one line: the gate fires at the first test marker, and the
        # panel holds 50 rows, so the record has to be one of the last the boot
        # says -- `Initialize alarm...` is, and the very first retained record
        # (`Logging is enabled.`) scrolled off long before the gate.  And it has
        # to be a record the default capture level keeps, which rules out every
        # per-operation line: those are `debug` by design, and a suite that
        # waited on one would never settle.
        QmpConsoleLine("kernel log mirror: boot alarm init", font.cells("Initialize alarm")),
    )


def fbcon_text_cells() -> QmpTextCells:
    return dataclasses.replace(FBCON_TEXT_CELLS, expected_lines=fbcon_readable_lines())


def fbcon_artifacts(args: argparse.Namespace) -> Artifacts:
    """Resolve the system artifacts for exactly the requested variant."""

    artifacts = product_build.artifacts_for(args, "system")
    if args.no_build and (not artifacts.kernel.is_file() or not artifacts.esp.is_file()):
        # Artifact paths are keyed by memory size, so a kernel built at a
        # different --memory is not "stale" here -- it is simply absent, and
        # saying which size was wanted is the difference between a one-line fix
        # and an afternoon.
        raise ProductError(
            f"fbcon suite has no {artifacts.variant.name} kernel and ESP to boot "
            f"(missing: {artifacts.kernel if not artifacts.kernel.is_file() else artifacts.esp}); "
            f"build them with the same memory size first: "
            f"thekernel.py build --smp {args.smp} --memory {artifacts.variant.memory.lower()}"
        )
    return artifacts


def fbcon_suite_cmd(args: argparse.Namespace) -> int:
    """Boot the firmware framebuffer profile and assert its log reached the screen."""

    if args.graphics_profile != FBCON_PROFILE:
        raise ProductError(
            f"the fbcon suite requires --graphics-profile {FBCON_PROFILE}: "
            f"it asserts on a firmware framebuffer, and {args.graphics_profile} has none"
        )
    if not args.screenshot:
        raise ProductError("the fbcon suite requires --screenshot OUT.ppm")
    if args.profile != "system":
        # The marker is the system guest's own KTAP output, so a shell guest
        # would never print it and the failure would look like a dead screen.
        raise ProductError(
            f"the fbcon suite boots the system profile, whose KTAP output is the line it "
            f"gates its screendump on; --profile {args.profile} does not print it"
        )
    # This is a glyph correctness gate, not an accelerator benchmark. The
    # guest keeps logging after the marker, so KVM can scroll the expected
    # lines away before QMP captures them. Keep the supported TCG gate rather
    # than accepting a weaker image or silently changing the requested accel.
    if args.accel != "tcg":
        raise ProductError(
            "the fbcon suite requires --accel tcg: KVM can scroll the marker "
            "off screen before capture; use --suite graphics for KVM graphics validation"
        )
    artifacts = fbcon_artifacts(args)
    if not args.no_build:
        product_build.build_rootfs(artifacts)
        product_build.build_kernel(artifacts)
    screenshot = Path(args.screenshot).expanduser().resolve()
    if screenshot.exists():
        # A stale image would satisfy nothing here (the oracle would reject it)
        # but it would hide which run produced the evidence.
        screenshot.unlink()
    runs = Path(args.workdir).expanduser().resolve() if args.workdir else product_state.state_root() / "runs"
    product_state.validate_storage(runs)
    runs.mkdir(parents=True, exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix="fbcon-", dir=runs))
    # The runner's QMP monitor is a unix socket inside the run directory, and a
    # unix socket path is bounded by sun_path (108 bytes here).  A deep
    # --workdir otherwise surfaces as an opaque "QEMU process I/O failed"
    # halfway through a boot, so say what is wrong while it is still a
    # one-word fix.
    monitor = directory / "graphics-smoke.qmp"
    if len(str(monitor)) >= 108:
        raise ProductError(
            f"fbcon run directory leaves no room for the QMP monitor socket: "
            f"{monitor} is {len(str(monitor))} characters and the kernel limit is 107; "
            f"use a shorter --workdir than {runs}"
        )
    try:
        return _run_fbcon_boot(args, artifacts, directory, screenshot)
    except (ProcessError, RunnerError) as error:
        raise ProductError(_fbcon_boot_failure(directory, error)) from error


def _run_fbcon_boot(args: argparse.Namespace, artifacts: Artifacts, directory: Path,
                    screenshot: Path) -> int:
    run_cpus = product_boot.resolve_run_cpus(args.smp, args.run_cpus)
    result = product_boot.run_product(
        artifacts,
        product_boot.RunSpec(
            accel=args.accel,
            kernel_cmdline=getattr(args, "kernel_cmdline", None),
            timeout=args.timeout,
            qemu_debug=getattr(args, "qemu_debug", None),
            workdir=directory,
            interactive=False,
            graphics_profile=FBCON_PROFILE,
            input_after_marker=None,
            # The first KTAP case is the cheapest line that proves the guest
            # reached userspace with the log mirror running; stopping there
            # also keeps this suite clear of the unrelated `sysv-shm` flake.
            stop_after_marker=FBCON_MARKER,
            commands=None,
            extra_block=None,
            rootfs_transport="module",
            run_cpus=run_cpus,
            # This suite stops at the first KTAP line and then reads pixels.  A
            # kernel that died before painting would otherwise surface as a
            # screenshot that never matched, when the honest verdict is a crash.
            detect_kernel_crash=True,
            qmp_screenshot=screenshot,
            qmp_screenshot_after_marker=FBCON_MARKER,
            qmp_screenshot_text_cells=fbcon_text_cells(),
            qmp_timeout_secs=args.timeout,
        ),
    )
    if result:
        return result
    return _check_fbcon_run(directory, screenshot, artifacts)


def _fbcon_boot_failure(directory: Path, error: Exception) -> str:
    """A failed boot, with the kernel's own verdict on the framebuffer attached.

    The pixel oracle can only say that the expected text was not on the screen,
    and there are two unrelated reasons for that: the console never rendered it,
    or the bootloader never handed the kernel a framebuffer to render into.  The
    kernel says which, on the raw early channel, so quote it -- otherwise the
    next person hunts a font bug for an upstream bootloader problem.
    """

    verdict = None
    try:
        kernel_log = (directory / "kernel.log").read_text(encoding="utf-8", errors="replace")
    except OSError:
        kernel_log = ""
    found = FBCON_BOOT_FRAMEBUFFER_ANY_RE.search(kernel_log)
    if found is not None:
        verdict = found.group(0).strip()
    advice = ""
    if verdict is not None and "absent" in verdict:
        advice = ("; the bootloader handed the kernel no framebuffer tag at all, which no "
                  "console, font or repaint change can fix")
    elif verdict is not None and "declined" in verdict:
        advice = ("; the bootloader handed the kernel a framebuffer it could not use, which no "
                  "console, font or repaint change can fix")
    elif verdict is None:
        advice = (f"; the kernel never reported a framebuffer in {directory / 'kernel.log'}, so "
                  f"the boot did not reach the point of reporting one")
    return (f"fbcon suite boot failed: {error}"
            f"{f'; the kernel reported {verdict!r}' if verdict else ''}{advice}")


def _check_fbcon_run(directory: Path, screenshot: Path, artifacts: Artifacts) -> int:
    """Assert the run's own logs and pixels agree with the acceptance condition."""

    console = (directory / "console.log").read_text(encoding="utf-8", errors="replace").splitlines()
    if FBCON_MARKER not in console:
        # The QMP gate normally fails first, with the same literal line; this
        # keeps the failure honest if the marker arrived after the screenshot.
        raise ProductError(
            f"fbcon suite never saw its marker line on the console: {FBCON_MARKER!r}; "
            f"console={directory / 'console.log'}"
        )
    kernel_log = (directory / "kernel.log").read_text(encoding="utf-8", errors="replace")
    accepted = FBCON_BOOT_FRAMEBUFFER_RE.search(kernel_log)
    if accepted is None:
        # A declined or absent tag is the likeliest reason a real machine shows
        # nothing, so quote whichever verdict the kernel printed.
        verdict = FBCON_BOOT_FRAMEBUFFER_ANY_RE.search(kernel_log)
        detail = (f"the kernel printed {verdict.group(0).strip()!r}" if verdict is not None else
                  f"the kernel printed no framebuffer report; expected a line matching "
                  f"{FBCON_BOOT_FRAMEBUFFER_RE.pattern!r}")
        raise ProductError(
            f"fbcon suite booted {artifacts.variant.name} without a usable firmware "
            f"framebuffer: {detail}; kernel log={directory / 'kernel.log'}"
        )
    width, height, bpp, pitch = (int(accepted[name]) for name in ("width", "height", "bpp", "pitch"))
    cells = fbcon_text_cells()
    measured = measure_text_cells(screenshot, cells)
    geometry = (measured.columns * cells.cell_width, measured.rows * cells.cell_height)
    if geometry != (width, height):
        raise ProductError(
            f"fbcon screendump is not the surface the kernel reported: the kernel accepted "
            f"{width}x{height} but {screenshot} is {geometry[0]}x{geometry[1]}"
        )
    if pitch < width * bpp // 8:
        raise ProductError(
            f"kernel reported an unusable firmware framebuffer: {width}x{height} at {bpp} bpp "
            f"needs at least {width * bpp // 8} bytes per line, not {pitch}"
        )
    readable = ", ".join(repr(line.label) for line in cells.expected_lines)
    print(
        f"fbcon: {accepted.group(0).strip()}\n"
        f"fbcon: screendump {screenshot} holds {measured.summary()}\n"
        f"fbcon: readable on screen: {readable}",
        file=sys.stderr,
    )
    return 0


@dataclass(frozen=True)
class SmokeFlavor:
    """One graphics smoke flavor's marker and pixel oracle as data."""

    marker: str
    profile_markers: Mapping[str, str] = field(default_factory=dict)
    failure_markers: tuple[str, ...] = ()
    screenshot_size: tuple[int, int] | None = None
    screenshot_color_blocks: tuple[QmpColorBlock, ...] = ()
    qmp_timeout_secs: float = 120.0


SMOKE_FLAVORS = {
    # Pure boot smoke: the headless ABI guest has no pixel oracle.
    "headless-abi-smoke": SmokeFlavor(marker="THEKERNEL_GRAPHICS_ABI_SMOKE_READY"),
    # Target Mesa payload smoke: resolves the explicitly selected iris DSO in
    # a guest, but does not claim an Intel device or rendering result.
    "n305-iris-smoke": SmokeFlavor(marker="THEKERNEL_N305_IRIS_MESA_LOADER_READY"),
    "q35-graphics-seatd": SmokeFlavor(
        marker="THEKERNEL_Q35_WESTON_READY",
        profile_markers={
            "virgl-interactive": "THEKERNEL_Q35_VIRGL_READY",
            "virgl-headless": "THEKERNEL_Q35_VIRGL_READY",
            "venus-interactive": "THEKERNEL_Q35_VENUS_READY",
        },
        screenshot_size=(800, 600),
        screenshot_color_blocks=(QmpColorBlock(300, 200, 200, 200, (255, 0, 0)),),
    ),
    "q35-graphics-logind": SmokeFlavor(
        marker="THEKERNEL_Q35_SWAY_READY",
        failure_markers=("THEKERNEL_Q35_LOGIND_CYCLE",),
        qmp_timeout_secs=900.0,
    ),
}


def _xwayland_smoke_checkpoints(screenshot: Path) -> tuple[QmpCheckpoint, ...]:
    # The rootless Xwayland client publishes this marker only after its
    # mapped, drawn, resized, focused, clipboard-owning foreground window
    # is stacked above the background window.  Inject directly into the
    # virtio devices while it records the resulting X11 key/pointer events.
    return (
        QmpCheckpoint(
            input_after_marker="THEKERNEL_Q35_XWAYLAND_EVENT_READY",
            input_events=((
                {"type": "abs", "data": {"axis": "x", "value": 180}},
                {"type": "abs", "data": {"axis": "y", "value": 160}},
                {"type": "key", "data": {"down": True, "key": {"type": "qcode", "data": "a"}}},
                {"type": "key", "data": {"down": False, "key": {"type": "qcode", "data": "a"}}},
            ),),
            screenshot=screenshot.with_name(f"{screenshot.stem}-xwayland{''.join(screenshot.suffixes)}"),
            screenshot_after_marker="THEKERNEL_Q35_XWAYLAND_POINTER_EVENT",
            screenshot_size=(800, 600),
            screenshot_color_blocks=(QmpColorBlock(160, 150, 32, 32, (255, 32, 64)),),
        ),
    )


def _logind_smoke_checkpoints(marker: str, screenshot: Path) -> tuple[QmpCheckpoint, ...]:
    # The guest does not enter its A -> B -> A logind handoff until this
    # initial pointer checkpoint has reached Alice's persistent Wayland
    # client.  The final checkpoint observes the same session restored
    # after all revocation/ACL transitions.
    checkpoints: list[QmpCheckpoint] = [
        QmpCheckpoint(
            input_after_marker=marker,
            input_events=((
                {"type": "abs", "data": {"axis": "x", "value": 320}},
                {"type": "abs", "data": {"axis": "y", "value": 240}},
            ),),
            screenshot=screenshot,
            screenshot_after_marker="THEKERNEL_Q35_SWAY_ALICE_POINTER_REPAINT",
            screenshot_size=(800, 600),
            screenshot_color_blocks=(QmpColorBlock(300, 200, 200, 200, (0, 102, 255)),),
        ),
    ]
    for cycle in range(1, 2):
        checkpoints.append(QmpCheckpoint(
            input_after_marker=f"THEKERNEL_Q35_LOGIND_CYCLE_BOB_POINTER_READY_{cycle:03d}",
            input_events=((
                {"type": "rel", "data": {"axis": "x", "value": 1}},
            ),),
        ))
        checkpoints.append(QmpCheckpoint(
            input_after_marker=f"THEKERNEL_Q35_LOGIND_CYCLE_ALICE_KEY_READY_{cycle:03d}",
            input_events=((
                {"type": "key", "data": {"down": True, "key": {"type": "qcode", "data": "a"}}},
                {"type": "key", "data": {"down": False, "key": {"type": "qcode", "data": "a"}}},
            ),),
        ))
    checkpoints.append(
        QmpCheckpoint(
            input_after_marker="THEKERNEL_Q35_LOGIND_CYCLES_COMPLETE",
            screenshot=screenshot.with_name(f"{screenshot.stem}-logind-cycles{''.join(screenshot.suffixes)}"),
            screenshot_after_marker="THEKERNEL_Q35_LOGIND_CYCLES_COMPLETE",
            screenshot_size=(800, 600),
            screenshot_color_blocks=(QmpColorBlock(300, 200, 200, 200, (0, 102, 255)),),
        )
    )
    return tuple(checkpoints)


def _seatd_smoke_checkpoints(
    marker: str,
    screenshot: Path,
    size: tuple[int, int],
    blocks: tuple[QmpColorBlock, ...],
) -> tuple[QmpCheckpoint, ...]:
    # QMP drives the virtio keyboard/tablet devices directly. Repaint
    # callbacks gate each action, but can precede scanout: the controller
    # polls the pixel oracle to verify presentation before advancing.
    # The original screenshot remains the initial red SHM frame; these
    # files carry the later input checkpoints.
    return (
        QmpCheckpoint(
            input_after_marker=marker,
            screenshot=screenshot,
            screenshot_after_marker=marker,
            screenshot_size=size,
            screenshot_color_blocks=blocks,
        ),
        QmpCheckpoint(
            input_after_marker="THEKERNEL_Q35_WAYLAND_INPUT_READY",
            input_events=((
                {"type": "abs", "data": {"axis": "x", "value": 320}},
                {"type": "abs", "data": {"axis": "y", "value": 240}},
            ),),
            screenshot=screenshot.with_name(f"{screenshot.stem}-tablet{''.join(screenshot.suffixes)}"),
            screenshot_after_marker="THEKERNEL_Q35_WAYLAND_POINTER_REPAINT",
            screenshot_size=size,
            screenshot_color_blocks=(QmpColorBlock(300, 200, 200, 200, (0, 102, 255)),),
        ),
        QmpCheckpoint(
            input_after_marker="THEKERNEL_Q35_WAYLAND_POINTER_REPAINT",
            input_events=((
                {"type": "key", "data": {"down": True, "key": {"type": "qcode", "data": "a"}}},
                {"type": "key", "data": {"down": False, "key": {"type": "qcode", "data": "a"}}},
            ),),
            screenshot=screenshot.with_name(f"{screenshot.stem}-key{''.join(screenshot.suffixes)}"),
            screenshot_after_marker="THEKERNEL_Q35_WAYLAND_KEY_REPAINT",
            screenshot_size=size,
            screenshot_color_blocks=(QmpColorBlock(300, 200, 200, 200, (255, 0, 255)),),
        ),
        QmpCheckpoint(
            input_after_marker="THEKERNEL_Q35_WAYLAND_KEY_REPAINT",
            input_events=((
                {"type": "rel", "data": {"axis": "x", "value": 8}},
                {"type": "btn", "data": {"down": True, "button": "left"}},
                {"type": "btn", "data": {"down": False, "button": "left"}},
            ),),
            screenshot=screenshot.with_name(f"{screenshot.stem}-pointer{''.join(screenshot.suffixes)}"),
            screenshot_after_marker="THEKERNEL_Q35_WAYLAND_BUTTON_REPAINT",
            screenshot_size=size,
            screenshot_color_blocks=(QmpColorBlock(300, 200, 200, 200, (0, 204, 102)),),
        ),
    )


def graphics_smoke_cmd(args: argparse.Namespace) -> int:
    if args.flavor == "q35-software-desktop":
        return desktop_browser_smoke_cmd(args)
    if args.graphics_profile == "venus-interactive":
        # The Phase-7 reference topology is intentionally fixed.  Do not
        # silently run Venus with the smaller software/legacy-virgl guest.
        args.smp = 4
        args.memory = "4G"
    artifacts = product_build.artifacts_for(args)
    rootfs = Path(args.rootfs).expanduser().resolve()
    screenshot = Path(args.screenshot).expanduser().resolve()
    if not rootfs.is_file():
        raise ProductError(f"rootfs does not exist: {rootfs}")
    if (
        args.graphics_profile in {"virgl-interactive", "virgl-headless", "venus-interactive"}
        and args.flavor not in {"q35-graphics-seatd", "q35-graphics-logind"}
    ):
        raise ProductError(
            f"{args.graphics_profile} graphics smoke requires "
            "--flavor q35-graphics-seatd or q35-graphics-logind"
        )
    if not args.no_build:
        product_build.build_kernel(artifacts, rootfs=rootfs, rootfs_transport="drive")
    descriptor = SMOKE_FLAVORS[args.flavor]
    marker = descriptor.profile_markers.get(args.graphics_profile, descriptor.marker)
    if args.flavor == "q35-graphics-logind":
        checkpoints = _logind_smoke_checkpoints(marker, screenshot)
    elif args.flavor == "q35-graphics-seatd" and args.graphics_profile in {"virgl-interactive", "virgl-headless"}:
        checkpoints = _xwayland_smoke_checkpoints(screenshot)
    elif args.flavor == "q35-graphics-seatd":
        size = descriptor.screenshot_size
        assert size is not None
        checkpoints = _seatd_smoke_checkpoints(
            marker, screenshot, size, descriptor.screenshot_color_blocks
        )
    else:
        checkpoints = ()
    software_exit = args.flavor == "q35-graphics-seatd" and args.graphics_profile == "headless"
    if software_exit:
        # Checkpoints execute sequentially: F12 follows the final pixel oracle.
        checkpoints += (QmpCheckpoint(
            input_after_marker="THEKERNEL_Q35_WAYLAND_BUTTON_REPAINT",
            input_events=((
                {"type": "key", "data": {"down": True, "key": {"type": "qcode", "data": "f12"}}},
                {"type": "key", "data": {"down": False, "key": {"type": "qcode", "data": "f12"}}},
            ),),
        ),)
    return product_boot.run_product(
        artifacts,
        product_boot.RunSpec(
            accel=args.accel,
            timeout=args.timeout,
            qemu_debug=getattr(args, "qemu_debug", None),
            gdb=getattr(args, "gdb", False),
            workdir=Path(args.workdir) if args.workdir else None,
            interactive=False,
            graphics_profile=args.graphics_profile,
            input_after_marker=None,
            stop_after_marker=None if software_exit else marker,
            completion_after_shutdown="THEKERNEL_Q35_SOFTWARE_SMOKE_COMPLETE" if software_exit else None,
            failure_prefixes=tuple(name + " state=FAIL" for name in
                dict.fromkeys((descriptor.marker, marker, *descriptor.profile_markers.values(),
                               *descriptor.failure_markers))),
            commands=None,
            extra_block=None,
            rootfs=rootfs,
            rootfs_transport="drive",
            # Explicit checkpoints own the complete screenshot sequence. The
            # QMP controller does not also capture the legacy single-screenshot
            # field when checkpoints are present, so keep it out of the output
            # plan instead of aliasing checkpoint 0's destination.
            qmp_screenshot=None if checkpoints else screenshot,
            qmp_screenshot_after_marker=None if checkpoints else marker,
            qmp_screenshot_size=None if checkpoints else descriptor.screenshot_size,
            qmp_screenshot_color_blocks=(
                () if checkpoints else descriptor.screenshot_color_blocks
            ),
            qmp_checkpoints=checkpoints,
            # Virgl's completion marker follows the full Piglit quick profile.
            # Give its QMP checkpoint the same budget as the requested run.
            qmp_timeout_secs=(max(descriptor.qmp_timeout_secs, args.timeout)
                              if args.graphics_profile in {"virgl-interactive", "virgl-headless"}
                              else descriptor.qmp_timeout_secs),
            run_cpus=args.smp,
        ),
    )


def desktop_browser_smoke_cmd(args: argparse.Namespace) -> int:
    from tools.product_suites import paired_guest
    from tools.qemu_runner.app_acceptance import AppConfig, run_desktop_browser, validate_desktop_browser_rootfs

    if args.platform != "q35-uefi" or args.graphics_profile != "headless":
        raise ProductError("desktop browser requires Q35 with --graphics-profile headless (DRM/Pixman)")
    if not args.linux_kernel:
        raise ProductError("desktop browser requires an existing Linux 7.2.3 --linux-kernel")
    if args.allow_skip or args.gdb:
        raise ProductError("paired desktop browser does not accept --allow-skip or --gdb")
    rootfs = Path(args.rootfs).expanduser().resolve()
    validate_desktop_browser_rootfs(rootfs)
    with paired_guest(args, "desktop-browser", str(rootfs), profile="system") as (targets, rootfs, output):
        directory = run_desktop_browser(
            AppConfig(targets, rootfs, output, cpus=product_boot.resolve_run_cpus(args.smp, args.run_cpus),
                      memory=args.memory, timeout=args.timeout, accel=args.accel),
            Path(args.screenshot),
        )
    scope = "TCG diagnostic only, not KVM acceptance" if args.accel == "tcg" else "KVM"
    print(f"desktop browser comparison ({scope}): Weston/WebKitGTK frames passed on both guests; logs={directory}")
    return 0


def graphics_benchmark_cmd(args: argparse.Namespace) -> int:
    """Run the fixed 4K/KVM graphics protocol and gate its serial metrics."""

    if args.accel != "kvm":
        raise ProductError("graphics benchmark requires KVM; TCG is correctness-only")
    args.smp, args.memory = 4, "4G"
    artifacts = product_build.artifacts_for(args, "system")
    rootfs = Path(args.rootfs).expanduser().resolve()
    if not rootfs.is_file():
        raise ProductError(f"rootfs does not exist: {rootfs}")
    run_dir = Path(args.workdir).expanduser().resolve()
    oracle_log = Path(args.linux_oracle_log).expanduser().resolve()
    # Validate aliases before removing the prior generated result: a repeated
    # failed run must not display old success, or overwrite its Linux oracle.
    outputs = [("graphics metrics", run_dir / "graphics-metrics.json"),
               ("console log", run_dir / "console.log"),
               ("QMP socket", run_dir / "graphics-smoke.qmp"),
               ("firmware vars", run_dir / "firmware" / "OVMF_VARS.fd")]
    if getattr(args, "qemu_debug", None):
        outputs.append(("QEMU debug log", run_dir / "qemu-debug.log"))
    try:
        checked = _validate_output_destinations(tuple(outputs), protected_paths=(
            rootfs, oracle_log, artifacts.kernel, artifacts.drive_esp,
        ))
        metrics_path = checked["graphics metrics"]
        metrics_path.unlink(missing_ok=True)
    except (RunnerError, OSError) as error:
        raise ProductError(str(error)) from error
    if not args.no_build:
        product_build.build_kernel(artifacts, rootfs=rootfs, rootfs_transport="drive")
    result = product_boot.run_product(
        artifacts,
        product_boot.RunSpec(
            accel="kvm",
            timeout=args.timeout,
            qemu_debug=getattr(args, "qemu_debug", None),
            workdir=run_dir,
            interactive=False,
            graphics_profile=args.graphics_profile,
            input_after_marker=None,
            stop_after_marker=BENCHMARK_COMPLETE_MARKER,
            commands=None,
            extra_block=None,
            rootfs=rootfs,
            # Graphics boots the same rootfs snapshot from the sole virtio-blk
            # device as the Linux oracle, so their Q35/VirtIO topology is equal.
            rootfs_transport="drive",
            qmp_checkpoints=benchmark_checkpoints(args.fault, graphics_profile=args.graphics_profile),
            qmp_timeout_secs=300.0,
            graphics_width=3840,
            graphics_height=2160,
            run_cpus=args.smp,
        ),
    )
    if result:
        return result
    log = run_dir / "console.log"
    try:
        current = parse_graphics_metrics(log)
        oracle = parse_graphics_metrics(oracle_log)
        expected_renderer = renderer_for_profile(args.graphics_profile)
        enforce_graphics_metrics(oracle, expected_renderer=expected_renderer, expected_fault=args.fault or "none")
        enforce_graphics_metrics(
            current,
            oracle,
            expected_renderer=expected_renderer,
            expected_fault=args.fault or "none",
        )
    except GraphicsMetricError as error:
        raise ProductError(str(error)) from error
    metrics_path.write_text(current.json() + "\n", encoding="utf-8")
    print(current.json())
    return 0


GRAPHICS_FLAVORS_ENV = REPO_ROOT / "config" / "graphics" / "flavors.env"


def graphics_flavor_manifest() -> dict[str, tuple[str, ...]]:
    """Read the dual-parsed graphics flavor manifest.

    config/graphics/flavors.env is sourced by bash in the rootfs builder, so
    it holds only plain KEY=VALUE assignments; values with spaces are
    double-quoted and lists are space-separated.
    """

    try:
        lines = GRAPHICS_FLAVORS_ENV.read_text(encoding="utf-8").splitlines()
    except OSError as error:
        raise ProductError(f"cannot read graphics flavor manifest: {error}") from error
    manifest: dict[str, tuple[str, ...]] = {}
    for line in lines:
        key, separator, value = line.strip().partition("=")
        if not key or key.startswith("#"):
            continue
        if not separator:
            raise ProductError(f"invalid graphics flavor manifest line: {line.strip()}")
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] == '"':
            value = value[1:-1]
        manifest[key] = tuple(value.split())
    return manifest


def graphics_flavor_list(key: str) -> tuple[str, ...]:
    flavors = graphics_flavor_manifest().get(key, ())
    if not flavors:
        raise ProductError(f"graphics flavor manifest lacks a {key} list")
    return flavors


def graphics_flavors() -> tuple[str, ...]:
    return graphics_flavor_list("FLAVORS")


def graphics_smoke_flavors() -> tuple[str, ...]:
    return graphics_flavor_list("SMOKE_FLAVORS")
