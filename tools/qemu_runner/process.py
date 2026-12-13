"""QEMU process lifetime, serial capture, timeouts, and interactive input."""

from __future__ import annotations

import json
import math
import os
import re
import select
import signal
import subprocess
import sys
import threading
import time
from contextlib import contextmanager
from pathlib import Path
from typing import BinaryIO, Iterator, Mapping

from .errors import ProcessError
from .model import (
    INTENTIONAL_STOP_RETURN_CODE,
    KERNEL_CRASH_RETURN_CODE,
    KERNEL_CRASH_TERMINATION_REASON,
    Interaction,
    QmpCheckpoint,
    QmpColorBlock,
    QmpPciHotplug,
    QmpTextCells,
    QmpUsbHotplug,
    RunLimits,
    RunResult,
)
from .qmp import QmpController
from .screenshot import validate_color_block, validate_text_cells


MAX_PENDING_INPUT_BYTES = 64 * 1024

# Kernel log records carry ANSI color chunks that can interleave with guest
# userspace console output; markers must still match when a stray escape
# sequence lands on the marker's line.
_ANSI_ESCAPE_RE = re.compile(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b[@-Z\\-_]|[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]")

# A kernel that has given up, as one anchored alternation over the *whole* line
# family.  Every alternative below is a string a kernel actually prints, with
# the producer named next to it; nothing here is a guess at what a crash looks
# like, because a marker that never fires is worse than no marker -- it makes the
# timeout verdict look audited.
#
# Matching is anchored at the start of a line (after an optional printk
# `[ 1234.567890]` timestamp and an optional leftover log-level digit) rather
# than searched, so a guest that *quotes* a crash keeps its own verdict.  The
# nested-Linux case is exactly that case, and its transcript is prefixed
# (`THEKERNEL_<category>_INNER: ...` in tests/guest/tools/nested-linux-boot.c:669),
# so it cannot reach this rule.
_KERNEL_CRASH_RE = re.compile(
    r"^(?:\[\s*\d+\.\d+\]\s*)?[0-9]?\s*(?:"
    # Linux.  Reference tree: /home/ava/Desktop/linux-7.2.3, the ABI
    # differential's second target, booted with `console=ttyS0`
    # (config/x86_64/grub-linux-shell.cfg:10), so these reach the console.
    r"Kernel panic - not syncing:"               # kernel/panic.c:640
    r"|Attempted to kill (?:the idle task|init)!"  # kernel/exit.c:1073, :963
    r"|Oops[: ]"                                 # arch/x86/mm/fault.c:718 (__die("Oops"))
    r"|general protection fault"                 # arch/x86/kernel/traps.c:801 (GPFSTR)
    r"|double fault"                             # arch/x86/kernel/traps.c:599
    r"|kernel BUG at "                           # lib/bug.c:260
    r"|BUG: "                                    # arch/x86/mm/fault.c:542, :545;
    #                                             arch/x86/kernel/traps.c:553;
    #                                             kernel/watchdog.c:884 (soft lockup)
    # TheKernel.  `crates/ax/tk-axruntime/src/lang_items.rs:31` writes Rust's
    # `PanicInfo` display -- "panicked at <file>:<line>:<col>:" (the same literal
    # the early screen asserts at kernel/src/pseudofs/dev/early_screen/tests.rs:331)
    # -- and its payload for a CPU fault is one of the strings below, from
    # `crates/ax/tk-axcpu/src/x86_64/trap.rs:26,36,64,69,78,90`.
    r"|panicked at "
    # `axruntime::klog::fatal`: the machine's own death notice, written to the
    # diagnostic console by a call site that is about to power the CPU off. It is
    # not a panic and says so, but a run that ends in it has ended in the kernel
    # refusing to continue, which is the verdict this rule exists to report.
    r"|TheKernel fatal: "
    r"|Unhandled (?:kernel )?#[A-Z]{2} @"        # trap.rs:26, :36, :64, :78
    r"|#GP @ "                                   # trap.rs:69
    r"|Unhandled (?:[Ee]xception|[Ii]nterrupt) " # trap.rs:90; x86 trap stubs
    r")"
)

# How far the runner reads into the diagnostic UART's file per poll.  The file
# is QEMU's own `chardev file` sink, so the runner never owns its write side.
_DIAGNOSTIC_READ_BYTES = 1 << 20


def _crash_line(line: str) -> re.Match[str] | None:
    """The crash pattern at the start of one already-normalized console line."""

    return _KERNEL_CRASH_RE.match(line)


def _validate_qmp_marker(name: str, marker: str | None) -> None:
    _validate_marker(name, marker)


def _validate_marker(name: str, marker: str | None) -> None:
    if marker is not None and (not marker or "\n" in marker or "\r" in marker):
        raise ProcessError(f"{name} must be one non-empty console line")


_INPUT_HOTPLUG_DRIVERS = frozenset({"virtio-keyboard-pci", "virtio-mouse-pci", "virtio-tablet-pci"})
_INPUT_HOTPLUG_BUSES = frozenset({"rp-input-kbd", "rp-input-mouse", "rp-input-tablet"})


def _validate_pci_hotplug(action: QmpPciHotplug) -> None:
    if action.action not in {"add", "del"}:
        raise ProcessError("QMP PCI hotplug action must be add or del")
    if not action.device_id or any(char in action.device_id for char in ",\n\r"):
        raise ProcessError("QMP PCI hotplug device id must be QEMU-safe")
    if action.action == "add":
        if action.driver not in _INPUT_HOTPLUG_DRIVERS:
            raise ProcessError("QMP PCI add supports only VirtIO input drivers")
        if action.bus not in _INPUT_HOTPLUG_BUSES:
            raise ProcessError("QMP PCI add requires a reserved input root port")
    elif action.driver is not None or action.bus is not None:
        raise ProcessError("QMP PCI delete accepts only a device id")


def _validate_usb_hotplug(action: QmpUsbHotplug) -> None:
    topology = {"input-kbd": ("usb-kbd", "1"), "input-mouse": ("usb-mouse", "2"),
                "input-tablet": ("usb-tablet", "3")}
    if action.action not in {"add", "del"} or action.device_id not in topology:
        raise ProcessError("QMP USB hotplug supports only the reserved xHCI HID devices")
    if action.action == "add":
        if (action.driver, action.port) != topology[action.device_id] or action.bus != "xhci.0":
            raise ProcessError("QMP USB add requires the matching HID driver and original xHCI port")
    elif action.driver is not None or action.bus is not None or action.port is not None:
        raise ProcessError("QMP USB delete accepts only a device id")


def validate_interaction(interaction: Interaction, limits: RunLimits) -> None:
    _validate_marker("input-after marker", interaction.input_after_marker)
    _validate_marker("stop-after marker", interaction.stop_after_marker)
    if interaction.input_after_marker is not None and not interaction.interactive:
        raise ProcessError("input-after marker requires interactive mode")
    value = limits.total_timeout_secs
    if value is not None and (value <= 0 or not math.isfinite(value)):
        raise ProcessError("total timeout must be positive")


def validate_qmp_controls(
    *,
    screenshot: Path | None,
    input_events: tuple[tuple[Mapping[str, object], ...], ...],
    input_after_marker: str | None,
    screenshot_after_marker: str | None,
    timeout_secs: float,
    screenshot_size: tuple[int, int] | None,
    screenshot_color_blocks: tuple[QmpColorBlock, ...],
    checkpoints: tuple[QmpCheckpoint, ...],
    screenshot_text_cells: QmpTextCells | None = None,
) -> None:
    _validate_qmp_marker("QMP input-after marker", input_after_marker)
    _validate_qmp_marker("QMP screenshot-after marker", screenshot_after_marker)
    if input_after_marker is not None and not input_events:
        raise ProcessError("QMP input-after marker requires input events")
    if screenshot_after_marker is not None and screenshot is None:
        raise ProcessError("QMP screenshot-after marker requires a screenshot")
    if timeout_secs <= 0 or not math.isfinite(timeout_secs):
        raise ProcessError("QMP timeout must be positive")
    if screenshot_size is not None and (
        len(screenshot_size) != 2 or any(value <= 0 for value in screenshot_size)
    ):
        raise ProcessError("QMP screenshot dimensions must be positive")
    if screenshot is None and (
        screenshot_size is not None or screenshot_color_blocks or screenshot_text_cells is not None
    ):
        raise ProcessError("QMP screenshot oracle requires a screenshot")
    for block in screenshot_color_blocks:
        validate_color_block(block)
    if screenshot_text_cells is not None:
        validate_text_cells(screenshot_text_cells)
    for checkpoint in checkpoints:
        _validate_qmp_marker("QMP checkpoint input-after marker", checkpoint.input_after_marker)
        _validate_qmp_marker("QMP checkpoint screenshot-after marker", checkpoint.screenshot_after_marker)
        _validate_qmp_marker("QMP checkpoint latency-after marker", checkpoint.latency_after_marker)
        if (checkpoint.latency_after_marker is None) != (checkpoint.latency_index is None):
            raise ProcessError("QMP checkpoint latency marker and index must be specified together")
        if checkpoint.latency_index is not None:
            if checkpoint.latency_index < 0:
                raise ProcessError("QMP checkpoint latency index must be non-negative")
            if not checkpoint.input_events:
                raise ProcessError("QMP checkpoint latency measurement requires input events")
        if checkpoint.screenshot_after_marker is not None and checkpoint.screenshot is None:
            raise ProcessError("QMP checkpoint screenshot-after marker requires a screenshot")
        if checkpoint.screenshot is None and (
            checkpoint.screenshot_size is not None
            or checkpoint.screenshot_color_blocks
            or checkpoint.screenshot_text_cells is not None
        ):
            raise ProcessError("QMP checkpoint screenshot oracle requires a screenshot")
        for block in checkpoint.screenshot_color_blocks:
            validate_color_block(block)
        if checkpoint.screenshot_text_cells is not None:
            validate_text_cells(checkpoint.screenshot_text_cells)
        for action in checkpoint.pci_hotplug:
            _validate_pci_hotplug(action)
        for action in checkpoint.usb_hotplug:
            _validate_usb_hotplug(action)


def terminate_process_group(process: subprocess.Popen[bytes], sig: int) -> None:
    """Signal the complete QEMU session without targeting unrelated processes."""

    try:
        os.killpg(process.pid, sig)
    except ProcessLookupError:
        pass
    except OSError:
        try:
            process.send_signal(sig)
        except ProcessLookupError:
            pass


def _terminate_with_grace(process: subprocess.Popen[bytes], *, grace_secs: float = 5.0) -> None:
    terminate_process_group(process, signal.SIGTERM)
    try:
        process.wait(timeout=grace_secs)
    except subprocess.TimeoutExpired:
        terminate_process_group(process, signal.SIGKILL)
        process.wait()


@contextmanager
def _defer_termination_signals() -> Iterator[list[int]]:
    """Defer termination until the child is reaped, then unwind caller cleanup.

    Recording instead of raising also covers signals delivered inside Popen,
    before the caller has received the child handle. Library callers running
    outside the main thread retain their application's signal policy.
    """
    pending: list[int] = []
    previous = {}

    def defer(signum: int, frame: object) -> None:
        if not pending:
            pending.append(signum)

    try:
        if threading.current_thread() is threading.main_thread():
            for signum in (signal.SIGTERM, signal.SIGHUP):
                handler = signal.getsignal(signum)
                if handler != signal.SIG_IGN:
                    previous[signum] = handler
                    signal.signal(signum, defer)
        yield pending
    finally:
        for signum, handler in previous.items():
            signal.signal(signum, handler)
        if pending:
            signum = pending[0]
            if previous[signum] == signal.SIG_DFL:
                # Terminating the interpreter with the OS signal would skip
                # outer finally blocks that own disks and other run artifacts.
                raise SystemExit(128 + signum)
            signal.raise_signal(signum)


def _write_stream(stream: BinaryIO | None, data: bytes) -> None:
    if stream is None:
        return
    stream.write(data)
    stream.flush()


class _ShellConsoleFilter:
    """Hide the prompt handshake and its extra blank separator."""

    marker = b"THEKERNEL_SHELL_READY"

    def __init__(self) -> None:
        self.pending = bytearray()
        self.blank_line = b""
        self.passthrough = False

    def feed(self, data: bytes, *, final: bool = False) -> bytes:
        output = bytearray()
        for byte in data:
            if self.passthrough:
                output.append(byte)
                if byte == 10:
                    self.passthrough = False
                continue
            self.pending.append(byte)
            if byte == 10:
                line = self.pending.strip(b"\r\n")
                if line == self.marker:
                    self.blank_line = b""
                elif not line:
                    # PS1 inserts a newline before the marker. Hold only the
                    # last empty line, preserving any command-generated ones.
                    output.extend(self.blank_line)
                    self.blank_line = bytes(self.pending)
                else:
                    output.extend(self.blank_line)
                    self.blank_line = b""
                    output.extend(self.pending)
                self.pending.clear()
                continue
            candidate = bytes(self.pending).lstrip(b"\r")
            if not (self.marker.startswith(candidate)
                    or candidate.rstrip(b"\r") == self.marker):
                output.extend(self.blank_line)
                self.blank_line = b""
                output.extend(self.pending)
                self.pending.clear()
                self.passthrough = True
        if final:
            output.extend(self.blank_line)
            self.blank_line = b""
            output.extend(self.pending)
            self.pending.clear()
        return bytes(output)


def _wait_for_process(
    process: subprocess.Popen[bytes],
    *,
    log_file: BinaryIO,
    limits: RunLimits,
    interaction: Interaction,
    input_stream: BinaryIO,
    console_stream: BinaryIO | None,
    forward_input: bool,
    termination_signals: list[int],
    qmp_controller: QmpController | None = None,
    diagnostic_log_path: Path | None = None,
    initial_diagnostic_offset: int | None = None,
) -> tuple[int, str | None, bool, str | None]:
    started_at = time.monotonic()
    input_ready = interaction.input_after_marker is None
    line_ready = interaction.input_line_after_marker is None
    input_open = forward_input
    stdout_open = True
    console_filter = _ShellConsoleFilter()
    pending_output = bytearray()
    pending_input = bytearray()
    stop_pending = False
    active_case: tuple[str, float] | None = None
    last_case: str | None = None
    crash_watch = interaction.detect_kernel_crash
    # The kernel's own crash text never reaches the console: `lang_items.rs`
    # writes it to the diagnostic UART, which QEMU appends straight to
    # `kernel.log`.  Reading what that file has gained since this run started is
    # therefore the only way to see a TheKernel panic before the watchdog does,
    # and starting at the current end of file keeps a reused path's stale bytes
    # from condemning a healthy guest.
    diagnostic_pending = bytearray()
    diagnostic_offset = 0
    if crash_watch and diagnostic_log_path is not None:
        if initial_diagnostic_offset is not None:
            diagnostic_offset = initial_diagnostic_offset
        else:
            try:
                diagnostic_offset = diagnostic_log_path.stat().st_size
            except OSError:
                diagnostic_offset = 0
    assert process.stdout is not None

    def crash_verdict(line: str, stream: str) -> tuple[int, str, bool, str]:
        case = active_case[0] if active_case is not None else (last_case or "none")
        # A guest that took the crash with it is already reaped; signalling a
        # recycled process group here would report a verdict about the wrong
        # machine.
        if process.poll() is None:
            _terminate_with_grace(process)
        return (
            KERNEL_CRASH_RETURN_CODE,
            f"kernel crash while running test {case} ({stream} stream): {line}",
            False,
            KERNEL_CRASH_TERMINATION_REASON,
        )

    def scan_diagnostic_stream(*, final: bool = False) -> tuple[int, str, bool, str] | None:
        """Feed this run's appended diagnostic-UART bytes to the crash rule.

        Keep a partial line until the next write or the writer exits.
        """

        nonlocal diagnostic_offset
        assert diagnostic_log_path is not None
        try:
            with diagnostic_log_path.open("rb") as handle:
                handle.seek(diagnostic_offset)
                chunk = handle.read(_DIAGNOSTIC_READ_BYTES)
        except OSError:
            return None  # Not created yet, or removed: nothing to classify.
        if not chunk and not final:
            return None
        diagnostic_offset += len(chunk)
        diagnostic_pending.extend(chunk)
        if final and diagnostic_pending and not diagnostic_pending.endswith(b"\n"):
            diagnostic_pending.extend(b"\n")
        while True:
            newline = diagnostic_pending.find(b"\n")
            if newline < 0:
                break
            raw_line = bytes(diagnostic_pending[:newline])
            del diagnostic_pending[: newline + 1]
            line = _ANSI_ESCAPE_RE.sub(
                "", raw_line.rstrip(b"\r").decode("utf-8", errors="replace")
            )
            if _crash_line(line) is not None:
                return crash_verdict(line, "diagnostic")
        return None

    def consume_lines(
        data: bytes, *, final: bool = False
    ) -> tuple[int, str, bool, str] | None:
        nonlocal input_ready, line_ready, stop_pending, active_case, last_case
        pending_output.extend(data)
        while True:
            newline = pending_output.find(b"\n")
            if newline < 0:
                break
            raw_line = bytes(pending_output[: newline + 1])
            del pending_output[: newline + 1]
            # Firmware can end a line with LF-CR, leaving its carriage return
            # before the next marker. Normalize boundary CRs only; spaces and
            # other text must still prevent an exact marker match.
            exact_line = raw_line.rstrip(b"\r\n").lstrip(b"\r").decode("utf-8", errors="replace")
            marker_line = _ANSI_ESCAPE_RE.sub("", exact_line)
            if any(marker_line == prefix or marker_line.startswith(prefix + " ")
                   for prefix in interaction.failure_prefixes):
                raise ProcessError(f"guest reported failure: {marker_line}")
            # Before the case bookkeeping: a crash line inside a case belongs to
            # that case, and reporting it as the `case-timeout` it would
            # otherwise become loses the only diagnosis the run produced.
            if crash_watch and _crash_line(marker_line) is not None:
                return crash_verdict(marker_line, "console")
            begin = re.fullmatch(r"# THEKERNEL_TEST_BEGIN (\d+) (\S+) timeout_seconds=(\d+)", marker_line)
            end = re.fullmatch(r"# THEKERNEL_TEST_END (\d+) (\S+) result=(-?\d+)", marker_line)
            if begin:
                if active_case is not None:
                    raise ProcessError(f"new test began before {active_case[0]} completed")
                last_case = f"{begin[1]} {begin[2]}"
                # Each workload declares its own bound (pressure tests include
                # deliberate pacing); the whole-run deadline remains in force.
                active_case = (last_case, time.monotonic() + int(begin[3]))
            elif end:
                case = f"{end[1]} {end[2]}"
                if active_case is None or active_case[0] != case:
                    raise ProcessError(f"test completion without matching begin: {case}")
                active_case = None
            if marker_line == interaction.input_line_after_marker:
                line_ready = True
            if marker_line == interaction.input_after_marker:
                input_ready = True
            if qmp_controller is not None:
                qmp_controller.observe_marker(marker_line)
            if marker_line == interaction.stop_after_marker:
                message = f"QEMU stopped after marker: {interaction.stop_after_marker}"
                # A graphics smoke marker may be shared with a QMP action.
                # Keep the guest alive until the worker has acknowledged the
                # QMP request and validated its screenshot oracle; otherwise
                # the runner races its own screendump with SIGKILL.
                if qmp_controller is not None and not qmp_controller.complete:
                    stop_pending = True
                else:
                    terminate_process_group(process, signal.SIGKILL)
                    process.wait()
                    return (
                        INTENTIONAL_STOP_RETURN_CODE,
                        message,
                        True,
                        "stop-after-marker",
                    )
        if final and crash_watch and pending_output:
            # A crash may be the last write. Never promote an unterminated
            # partial line to a success or completion marker.
            tail = _ANSI_ESCAPE_RE.sub("", pending_output.decode("utf-8", errors="replace"))
            if _crash_line(tail) is not None:
                return crash_verdict(tail, "console")
        return None

    while True:
        if termination_signals:
            signum = termination_signals[0]
            return 128 + signum, f"interrupted by {signal.Signals(signum).name}", False, "interrupted"
        if qmp_controller is not None and qmp_controller.error is not None:
            raise qmp_controller.error
        if stop_pending:
            assert qmp_controller is not None
            if qmp_controller.complete:
                message = f"QEMU stopped after marker: {interaction.stop_after_marker}"
                terminate_process_group(process, signal.SIGKILL)
                process.wait()
                return (
                    INTENTIONAL_STOP_RETURN_CODE,
                    message,
                    True,
                    "stop-after-marker",
                )
        readers: list[object] = []
        writers: list[object] = []
        if stdout_open:
            readers.append(process.stdout)
        if (
            input_ready
            and input_open
            and len(pending_input) < MAX_PENDING_INPUT_BYTES
        ):
            readers.append(input_stream)
        if pending_input and line_ready:
            assert process.stdin is not None
            if not process.stdin.closed:
                writers.append(process.stdin)
        # The file-backed diagnostic UART needs periodic checks. Serial
        # activity wakes us sooner, as does the nearest watchdog deadline.
        now = time.monotonic()
        delay = 0.1
        if active_case is not None:
            delay = min(delay, active_case[1] - now)
        if limits.total_timeout_secs is not None:
            delay = min(delay, started_at + limits.total_timeout_secs - now)
        ready, writable, _ = select.select(readers, writers, [], max(0, delay))

        if stdout_open and process.stdout in ready:
            data = os.read(process.stdout.fileno(), 65_536)
            if data:
                log_file.write(data)
                log_file.flush()
                if interaction.interactive:
                    _write_stream(console_stream, console_filter.feed(data))
                stopped = consume_lines(data)
                if stopped is not None:
                    return stopped
            else:
                stdout_open = False
                if interaction.interactive:
                    _write_stream(console_stream, console_filter.feed(b"", final=True))

        if crash_watch and diagnostic_log_path is not None:
            crashed = scan_diagnostic_stream()
            if crashed is not None:
                return crashed

        if input_ready and input_open and input_stream in ready:
            data = os.read(
                input_stream.fileno(),
                MAX_PENDING_INPUT_BYTES - len(pending_input),
            )
            if data:
                pending_input.extend(data)
            else:
                input_open = False

        if process.stdin is not None and process.stdin in writable:
            try:
                # Never queue the next command before its shell prompt.
                newline = pending_input.find(b"\n")
                limit = newline + 1 if interaction.input_line_after_marker is not None and newline >= 0 else len(pending_input)
                written = os.write(process.stdin.fileno(), pending_input[:limit])
                if written <= 0:
                    raise BrokenPipeError("QEMU stdin accepted zero bytes")
            except (BlockingIOError, InterruptedError):
                pass
            except (BrokenPipeError, OSError, ValueError):
                input_open = False
                pending_input.clear()
                process.stdin.close()
            else:
                if interaction.input_line_after_marker is not None and b"\n" in pending_input[:written]:
                    line_ready = False
                del pending_input[:written]

        if (
            not input_open
            and not pending_input
            and process.stdin is not None
            and not process.stdin.closed
        ):
            process.stdin.close()

        # Leave the leader waitable while checking for a console inherited
        # by a surviving child. The session ID cannot be reused in this gap.
        if os.waitid(os.P_PID, process.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT):
            drained_crash: tuple[int, str, bool, str] | None = None
            if stdout_open:
                os.set_blocking(process.stdout.fileno(), False)
                drain_deadline = time.monotonic() + 1
                while True:
                    try:
                        if time.monotonic() >= drain_deadline:
                            raise BlockingIOError
                        remainder = os.read(process.stdout.fileno(), 65_536)
                    except BlockingIOError:
                        terminate_process_group(process, signal.SIGKILL)
                        raise ProcessError("QEMU exited with a live console writer") from None
                    if not remainder:
                        break
                    log_file.write(remainder)
                    if interaction.interactive:
                        _write_stream(console_stream, console_filter.feed(remainder))
                    stopped = consume_lines(remainder)
                    if stopped is not None:
                        return stopped
                log_file.flush()
            # A guest that panics on its way out writes the crash line and exits
            # inside one poll interval, so the scan has to run once more with the
            # diagnostic file closed by QEMU; otherwise the panic that killed the
            # run is still reported as `incomplete-case`.
            if crash_watch and diagnostic_log_path is not None:
                drained_crash = scan_diagnostic_stream(final=True)
            if interaction.interactive:
                _write_stream(console_stream, console_filter.feed(b"", final=True))
            drained_crash = drained_crash or consume_lines(b"", final=True)
            returncode = process.wait()
            if qmp_controller is not None:
                qmp_controller.settle()
            if drained_crash is not None:
                return drained_crash
            if qmp_controller is not None:
                if qmp_controller.error is not None:
                    raise qmp_controller.error
            if qmp_controller is not None:
                if not qmp_controller.complete:
                    raise ProcessError(
                        f"QEMU exited before QMP graphics controls completed (returncode={returncode})"
                    )
            if interaction.input_after_marker is not None and not input_ready:
                return (
                    returncode if returncode != 0 else 4,
                    f"QEMU exited before input-ready marker: {interaction.input_after_marker}",
                    False,
                    None,
                )
            if active_case is not None:
                return returncode or 4, f"QEMU exited before test completed: {active_case[0]}", False, "incomplete-case"
            return returncode, None, False, None

        now = time.monotonic()
        if active_case is not None and now >= active_case[1]:
            message = f"QEMU test timed out: {active_case[0]}; see console log for last serial output"
            _terminate_with_grace(process)
            return 124, message, False, "case-timeout"
        if limits.total_timeout_secs is not None and now - started_at >= limits.total_timeout_secs:
            message = f"QEMU timed out after {limits.total_timeout_secs:g}s; last test={last_case or 'none'}"
            _terminate_with_grace(process)
            return 124, message, False, "total-timeout"


def run_process(
    *,
    command: tuple[str, ...],
    workdir: Path,
    log_path: Path,
    limits: RunLimits,
    interaction: Interaction,
    input_stream: BinaryIO | None = None,
    console_stream: BinaryIO | None = None,
    pass_fds: tuple[int, ...] = (),
    diagnostic_log_path: Path | None = None,
    qmp_socket: Path | None = None,
    qmp_vcpu_host_cpus: tuple[int, ...] = (),
    screenshot: Path | None = None,
    qmp_input_events: tuple[tuple[Mapping[str, object], ...], ...] = (),
    qmp_input_after_marker: str | None = None,
    qmp_screenshot_after_marker: str | None = None,
    qmp_timeout_secs: float = 5.0,
    qmp_screenshot_size: tuple[int, int] | None = None,
    qmp_screenshot_color_blocks: tuple[QmpColorBlock, ...] = (),
    qmp_screenshot_text_cells: QmpTextCells | None = None,
    qmp_checkpoints: tuple[QmpCheckpoint, ...] = (),
) -> RunResult:
    """Run one explicit QEMU command and capture its complete serial stream."""

    validate_interaction(interaction, limits)
    validate_qmp_controls(
        screenshot=screenshot,
        input_events=qmp_input_events,
        input_after_marker=qmp_input_after_marker,
        screenshot_after_marker=qmp_screenshot_after_marker,
        timeout_secs=qmp_timeout_secs,
        screenshot_size=qmp_screenshot_size,
        screenshot_color_blocks=qmp_screenshot_color_blocks,
        screenshot_text_cells=qmp_screenshot_text_cells,
        checkpoints=qmp_checkpoints,
    )
    if qmp_socket is None and (
        screenshot is not None
        or qmp_input_events
        or qmp_input_after_marker is not None
            or qmp_screenshot_after_marker is not None
            or qmp_checkpoints
            or qmp_vcpu_host_cpus
    ):
        raise ProcessError("QMP controls require a QMP socket")
    if qmp_vcpu_host_cpus and "-S" not in command:
        raise ProcessError("vCPU affinity requires paused QEMU (-S)")
    if any(fd < 0 for fd in pass_fds):
        raise ProcessError("passed file descriptors must be non-negative")
    workdir = workdir.expanduser().resolve()
    log_path = log_path.expanduser().resolve()
    workdir.mkdir(parents=True, exist_ok=True)
    log_path.parent.mkdir(parents=True, exist_ok=True)
    input_stream = input_stream or getattr(sys.stdin, "buffer", sys.stdin)
    console_stream = console_stream or getattr(sys.stdout, "buffer", None)
    if interaction.interactive:
        try:
            input_stream.fileno()
        except (AttributeError, OSError, ValueError) as error:
            raise ProcessError("interactive input stream must expose a file descriptor") from error
    process: subprocess.Popen[bytes] | None = None
    proxy_input = interaction.input_after_marker is not None
    launched = False
    error_message: str | None = None
    marker_success = False
    runner_terminated = False
    runner_termination_reason: str | None = None
    qmp_controller: QmpController | None = None
    with _defer_termination_signals() as termination_signals:
        try:
            if proxy_input:
                process_stdin: int | BinaryIO | None = subprocess.PIPE
            elif interaction.interactive:
                process_stdin = input_stream
            else:
                process_stdin = subprocess.DEVNULL
            initial_diagnostic_offset: int | None = None
            if interaction.detect_kernel_crash and diagnostic_log_path is not None:
                try:
                    initial_diagnostic_offset = diagnostic_log_path.stat().st_size
                except OSError:
                    initial_diagnostic_offset = 0
            with log_path.open("wb") as log_file:
                process = subprocess.Popen(
                    command,
                    cwd=workdir,
                    stdin=process_stdin,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.STDOUT,
                    text=False,
                    bufsize=0,
                    start_new_session=True,
                    pass_fds=pass_fds,
                )
                launched = True
                if qmp_socket is not None and (screenshot is not None or qmp_input_events or qmp_checkpoints or qmp_vcpu_host_cpus):
                    qmp_controller = QmpController(
                        socket_path=qmp_socket,
                        vcpu_host_cpus=qmp_vcpu_host_cpus,
                        qemu_pid=process.pid,
                        screenshot=screenshot,
                        input_events=qmp_input_events,
                        input_after_marker=qmp_input_after_marker,
                        screenshot_after_marker=qmp_screenshot_after_marker,
                        timeout_secs=qmp_timeout_secs,
                        screenshot_size=qmp_screenshot_size,
                        screenshot_color_blocks=qmp_screenshot_color_blocks,
                        screenshot_text_cells=qmp_screenshot_text_cells,
                        checkpoints=qmp_checkpoints,
                    )
                    qmp_controller.start()
                if proxy_input:
                    assert process.stdin is not None
                    os.set_blocking(process.stdin.fileno(), False)
                (
                    returncode,
                    error_message,
                    marker_success,
                    runner_termination_reason,
                ) = _wait_for_process(
                    process,
                    log_file=log_file,
                    limits=limits,
                    interaction=interaction,
                    input_stream=input_stream,
                    console_stream=console_stream,
                    forward_input=proxy_input,
                    termination_signals=termination_signals,
                    qmp_controller=qmp_controller,
                    diagnostic_log_path=diagnostic_log_path,
                    initial_diagnostic_offset=initial_diagnostic_offset,
                )
                if qmp_controller is not None:
                    for index, latency_ns in qmp_controller.latency_metrics:
                        event = json.dumps(
                            {"kind": "input_to_visible", "index": index, "ns": latency_ns},
                            separators=(",", ":"),
                        )
                        log_file.write(f"THEKERNEL_GRAPHICS_METRIC {event}\n".encode())
                    log_file.flush()
        except KeyboardInterrupt:
            if process is not None:
                _terminate_with_grace(process)
                runner_terminated = True
                runner_termination_reason = "interrupted"
            returncode = 130
            error_message = "interrupted"
        except (OSError, ProcessError) as error:
            if process is not None and process.poll() is None:
                _terminate_with_grace(process)
                runner_terminated = True
                runner_termination_reason = "process-io-error"
            if launched:
                returncode = 4
                error_message = f"QEMU process I/O failed: {error}"
            else:
                returncode = 3
                error_message = f"QEMU launch failed: {error}"
        finally:
            # A caller-supplied stream or a controller can raise an unexpected
            # exception (for example TypeError). Preserve that exception, but
            # never leave the child running after its owning invocation exits.
            if process is not None and process.poll() is None:
                _terminate_with_grace(process)
            if qmp_controller is not None:
                qmp_controller.close()
            if qmp_socket is not None:
                try:
                    qmp_socket.unlink(missing_ok=True)
                except OSError:
                    pass
            if process is not None:
                if process.stdin is not None and not process.stdin.closed:
                    process.stdin.close()
                if process.stdout is not None and not process.stdout.closed:
                    process.stdout.close()

        if error_message is not None and diagnostic_log_path is not None:
            error_message += f"; console log: {log_path}; kernel log: {diagnostic_log_path}"
        return RunResult(
            returncode=returncode,
            log_path=log_path,
            diagnostic_log_path=diagnostic_log_path,
            error_message=error_message,
            marker_success=marker_success,
            runner_terminated=(
                runner_terminated or runner_termination_reason is not None
            ),
            runner_termination_reason=runner_termination_reason,
            vcpu_affinity=qmp_controller.vcpu_affinity if qmp_controller is not None else (),
        )
