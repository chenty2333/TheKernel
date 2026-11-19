"""QEMU monitor connection and checkpoint worker."""

from __future__ import annotations

import json
import os
import re
import socket
import threading
import time
from collections import deque
from pathlib import Path
from typing import Mapping

from . import screenshot
from .errors import ProcessError
from .model import QmpCheckpoint, QmpColorBlock, QmpTextCells, QmpUsbHotplug


def _pin_vcpu_threads(qemu_pid: int | None, response: object,
                      host_cpus: tuple[int, ...]) -> tuple[tuple[int, int, int], ...]:
    """Change only verified threads of this paused QEMU process."""
    if qemu_pid is None or not isinstance(response, list) or len(response) != len(host_cpus):
        raise ProcessError("QMP returned an incomplete vCPU thread map")
    allowed = os.sched_getaffinity(qemu_pid)
    if len(set(host_cpus)) != len(host_cpus) or any(
        isinstance(cpu, bool) or not isinstance(cpu, int) or cpu not in allowed for cpu in host_cpus
    ):
        raise ProcessError("vCPU host CPUs must be distinct members of QEMU's inherited mask")
    threads = {}
    for cpu in response:
        if not isinstance(cpu, dict):
            raise ProcessError("QMP returned an invalid vCPU entry")
        index, tid = cpu.get("cpu-index"), cpu.get("thread-id")
        if (isinstance(index, bool) or not isinstance(index, int) or index not in range(len(host_cpus))
            or isinstance(tid, bool) or not isinstance(tid, int) or tid <= 0
            or index in threads or tid in threads.values() or tid == qemu_pid
            or not Path(f"/proc/{qemu_pid}/task/{tid}").is_dir()):
            raise ProcessError("QMP vCPU thread is duplicated, missing, or outside this QEMU")
        threads[index] = tid
    previous = {}
    try:
        for index, host_cpu in enumerate(host_cpus):
            tid = threads[index]
            previous[tid] = os.sched_getaffinity(tid)
            os.sched_setaffinity(tid, {host_cpu})
            if os.sched_getaffinity(tid) != {host_cpu}:
                raise ProcessError("vCPU affinity readback differs from requested CPU")
        if os.sched_getaffinity(qemu_pid) != allowed:
            raise ProcessError("QEMU main thread mask changed while pinning vCPUs")
    except (OSError, ProcessError):
        for tid, mask in previous.items():
            try:
                os.sched_setaffinity(tid, mask)
            except OSError:
                pass  # The runner terminates QEMU; never resume a failed map.
        raise
    return tuple((index, threads[index], host_cpu) for index, host_cpu in enumerate(host_cpus))


class QmpController:
    """A cancellable QMP worker; serial output remains owned by the caller."""

    def __init__(
        self,
        *,
        socket_path: Path,
        screenshot: Path | None,
        input_events: tuple[tuple[Mapping[str, object], ...], ...],
        input_after_marker: str | None,
        screenshot_after_marker: str | None,
        timeout_secs: float,
        screenshot_size: tuple[int, int] | None,
        screenshot_color_blocks: tuple[QmpColorBlock, ...],
        checkpoints: tuple[QmpCheckpoint, ...],
        screenshot_text_cells: QmpTextCells | None = None,
        vcpu_host_cpus: tuple[int, ...] = (),
        qemu_pid: int | None = None,
    ) -> None:
        self.vcpu_host_cpus = vcpu_host_cpus
        self.qemu_pid = qemu_pid
        self.vcpu_affinity: tuple[tuple[int, int, int], ...] = ()
        self.socket_path = socket_path
        self.screenshot = screenshot
        self.input_events = input_events
        self.input_after_marker = input_after_marker
        self.screenshot_after_marker = screenshot_after_marker
        self.timeout_secs = timeout_secs
        self.screenshot_size = screenshot_size
        self.screenshot_color_blocks = screenshot_color_blocks
        self.screenshot_text_cells = screenshot_text_cells
        self.checkpoints = checkpoints or (
            QmpCheckpoint(
                input_after_marker=input_after_marker or "",
                input_events=input_events,
                screenshot=screenshot,
                screenshot_after_marker=screenshot_after_marker,
                screenshot_size=screenshot_size,
                screenshot_color_blocks=screenshot_color_blocks,
                screenshot_text_cells=screenshot_text_cells,
            ),
        )
        self._markers: set[str] = set()
        self._marker_condition = threading.Condition()
        self._cancelled = threading.Event()
        self._complete = threading.Event()
        self._finished = threading.Event()
        self._lock = threading.Lock()
        self._client: socket.socket | None = None
        self.latency_metrics: list[tuple[int, int]] = []
        self.error: ProcessError | None = None
        self._thread = threading.Thread(target=self._run, name="qmp-controls", daemon=True)

    def start(self) -> None:
        self._thread.start()

    @property
    def complete(self) -> bool:
        return self._complete.is_set()

    def observe_marker(self, line: str) -> None:
        with self._marker_condition:
            self._markers.add(line)
            self._marker_condition.notify_all()

    def close(self) -> None:
        self._cancelled.set()
        with self._lock:
            if self._client is not None:
                try:
                    self._client.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
                self._client.close()
        self._thread.join(timeout=1.0)

    def settle(self) -> None:
        """Allow an in-flight final QMP response to win a guest-exit race."""

        self._finished.wait(timeout=0.2)

    def _unsettled(self, mismatch: screenshot.ScreenshotMismatch) -> ProcessError:
        """A frame that never became what the oracle required, within budget."""

        if self._cancelled.is_set():
            return ProcessError("QMP controls cancelled")
        return ProcessError(
            f"QMP screenshot oracle did not settle within {self.timeout_secs:g}s: {mismatch}"
        )

    def _wait_marker(self, marker: str, description: str, deadline: float) -> None:
        with self._marker_condition:
            while marker not in self._markers:
                if self._cancelled.is_set():
                    raise ProcessError("QMP controls cancelled")
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise ProcessError(f"QMP timeout waiting for {description}")
                self._marker_condition.wait(timeout=min(0.05, remaining))

    def _connect(self, deadline: float) -> socket.socket:
        client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        with self._lock:
            self._client = client
        while True:
            if self._cancelled.is_set():
                raise ProcessError("QMP controls cancelled")
            try:
                client.connect(str(self.socket_path))
                return client
            except (FileNotFoundError, ConnectionRefusedError):
                if time.monotonic() >= deadline:
                    raise ProcessError(f"QMP socket was not created: {self.socket_path}")
                time.sleep(0.02)

    @staticmethod
    def _read_json(client: socket.socket, buffer: bytearray, deadline: float) -> dict[str, object]:
        while True:
            newline = buffer.find(b"\n")
            if newline >= 0:
                raw = bytes(buffer[:newline]).strip()
                del buffer[: newline + 1]
                if not raw:
                    continue
                decoded = json.loads(raw)
                if not isinstance(decoded, dict):
                    raise ProcessError("QMP sent a non-object JSON message")
                return decoded
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise ProcessError("QMP timeout waiting for a response")
            client.settimeout(remaining)
            try:
                chunk = client.recv(65_536)
            except socket.timeout:
                # A socket timeout can race the monotonic deadline by a small
                # amount.  Recheck it so callers retain their command-specific
                # timeout diagnostics instead of receiving an OSError wrapper.
                continue
            if not chunk:
                raise ProcessError("QMP closed before replying")
            buffer.extend(chunk)

    @staticmethod
    def _device_deleted_id(event: Mapping[str, object]) -> str | None:
        """Extract the device id from a well-formed DEVICE_DELETED event."""

        if event.get("event") != "DEVICE_DELETED":
            return None
        data = event.get("data")
        if not isinstance(data, Mapping):
            return None
        device_id = data.get("device")
        return device_id if isinstance(device_id, str) else None

    def _request(
        self,
        client: socket.socket,
        buffer: bytearray,
        command: str,
        arguments: dict[str, object] | None,
        sequence: int,
        deadline: float,
        device_deleted_events: deque[dict[str, object]],
    ) -> object:
        request_id = f"thekernel-qmp-{sequence}"
        request: dict[str, object] = {"execute": command, "id": request_id}
        if arguments is not None:
            request["arguments"] = arguments
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise ProcessError("QMP timeout sending a request")
        client.settimeout(remaining)
        client.sendall(json.dumps(request, separators=(",", ":")).encode() + b"\r\n")
        while True:
            response = self._read_json(client, buffer, deadline)
            if "event" in response:
                # QMP may emit DEVICE_DELETED before the device_del response.
                # Preserve it so the completion wait below remains correct for
                # either legal message ordering.
                if self._device_deleted_id(response) is not None:
                    device_deleted_events.append(response)
                continue
            if response.get("id") != request_id:
                continue
            if "error" in response:
                raise ProcessError(f"QMP rejected {command}: {response['error']}")
            if "return" in response:
                return response["return"]
            raise ProcessError(f"QMP sent an invalid response for {command}")

    def _wait_device_deleted(
        self,
        client: socket.socket,
        buffer: bytearray,
        device_id: str,
        deadline: float,
        device_deleted_events: deque[dict[str, object]],
    ) -> None:
        """Wait for QEMU to complete a successfully accepted device_del."""

        while True:
            while device_deleted_events:
                if self._device_deleted_id(device_deleted_events.popleft()) == device_id:
                    return
            try:
                response = self._read_json(client, buffer, deadline)
            except ProcessError as error:
                if str(error) == "QMP timeout waiting for a response":
                    raise ProcessError(f"QMP timeout waiting for DEVICE_DELETED for device {device_id}") from error
                raise
            if "event" in response:
                deleted_id = self._device_deleted_id(response)
                if deleted_id == device_id:
                    return
                if deleted_id is not None:
                    device_deleted_events.append(response)
                continue
            # QMP replies unrelated to this worker's serialized request may be
            # interleaved with events.  They cannot confirm this deletion.

    def _run(self) -> None:
        deadline = time.monotonic() + self.timeout_secs
        negotiated = False
        last_mismatch: screenshot.ScreenshotMismatch | None = None
        try:
            client = self._connect(deadline)
            buffer = bytearray()
            device_deleted_events: deque[dict[str, object]] = deque()
            while True:
                greeting = self._read_json(client, buffer, deadline)
                if "event" not in greeting:
                    break
            if not isinstance(greeting.get("QMP"), dict):
                raise ProcessError("QMP sent an invalid greeting")
            self._request(client, buffer, "qmp_capabilities", None, 0, deadline, device_deleted_events)
            sequence = 1
            negotiated = True
            if self.vcpu_host_cpus:
                status = self._request(client, buffer, "query-status", None, sequence, deadline, device_deleted_events)
                sequence += 1
                if not isinstance(status, dict) or status.get("running") is not False:
                    raise ProcessError("vCPU affinity requires QEMU to start paused")
                cpus = self._request(client, buffer, "query-cpus-fast", None, sequence, deadline, device_deleted_events)
                sequence += 1
                self.vcpu_affinity = _pin_vcpu_threads(self.qemu_pid, cpus, self.vcpu_host_cpus)
                self._request(client, buffer, "cont", None, sequence, deadline, device_deleted_events)
                sequence += 1
            for checkpoint in self.checkpoints:
                if checkpoint.input_events or checkpoint.pci_hotplug or checkpoint.usb_hotplug or checkpoint.powerdown:
                    self._wait_marker(
                        checkpoint.input_after_marker,
                        f"checkpoint marker: {checkpoint.input_after_marker}",
                        deadline,
                    )
                if checkpoint.powerdown:
                    self._request(client, buffer, "system_powerdown", None, sequence, deadline, device_deleted_events)
                    sequence += 1
                for action in (*checkpoint.pci_hotplug, *checkpoint.usb_hotplug):
                    if action.action == "add":
                        arguments = {"driver": action.driver, "id": action.device_id, "bus": action.bus}
                        if isinstance(action, QmpUsbHotplug):
                            arguments["port"] = action.port
                        self._request(
                            client,
                            buffer,
                            "device_add",
                            arguments,
                            sequence,
                            deadline,
                            device_deleted_events,
                        )
                    else:
                        self._request(
                            client,
                            buffer,
                            "device_del",
                            {"id": action.device_id},
                            sequence,
                            deadline,
                            device_deleted_events,
                        )
                        self._wait_device_deleted(client, buffer, action.device_id, deadline, device_deleted_events)
                    sequence += 1
                if checkpoint.input_events:
                    latency_started_ns = time.monotonic_ns()
                    for events in checkpoint.input_events:
                        self._request(
                            client,
                            buffer,
                            "input-send-event",
                            {"events": list(events)},
                            sequence,
                            deadline,
                            device_deleted_events,
                        )
                        sequence += 1
                    if checkpoint.latency_after_marker is not None:
                        self._wait_marker(
                            checkpoint.latency_after_marker,
                            f"input-visible marker: {checkpoint.latency_after_marker}",
                            deadline,
                        )
                        assert checkpoint.latency_index is not None
                        self.latency_metrics.append(
                            (checkpoint.latency_index, time.monotonic_ns() - latency_started_ns)
                        )
                if checkpoint.screenshot is not None:
                    if checkpoint.screenshot_after_marker is not None:
                        self._wait_marker(
                            checkpoint.screenshot_after_marker,
                            f"screenshot marker: {checkpoint.screenshot_after_marker}",
                            deadline,
                        )
                    # Wayland frame callbacks can precede scanout. Keep the
                    # pixel oracle strict while waiting within this deadline.
                    while True:
                        checkpoint.screenshot.unlink(missing_ok=True)
                        self._request(
                            client,
                            buffer,
                            "screendump",
                            {"filename": str(checkpoint.screenshot)},
                            sequence,
                            deadline,
                            device_deleted_events,
                        )
                        sequence += 1
                        try:
                            screenshot.validate_screendump(
                                checkpoint.screenshot,
                                checkpoint.screenshot_size,
                                checkpoint.screenshot_color_blocks,
                                checkpoint.screenshot_text_cells,
                            )
                            last_mismatch = None
                            break
                        except screenshot.ScreenshotMismatch as mismatch:
                            last_mismatch = mismatch
                            # The screen may simply not show it yet: the guest
                            # records console cells and repaints behind the
                            # writes.  Retry until the deadline, then report
                            # what was still missing and how long was allowed,
                            # never a bare "did not match".
                            remaining = deadline - time.monotonic()
                            if remaining <= 0 or self._cancelled.wait(min(0.02, remaining)):
                                raise self._unsettled(mismatch) from mismatch
                            if time.monotonic() >= deadline:
                                raise self._unsettled(mismatch) from mismatch
            self._complete.set()
        except (OSError, ValueError, json.JSONDecodeError) as error:
            if not self._cancelled.is_set():
                failure = error if isinstance(error, ProcessError) else ProcessError(f"QMP control failed: {error}")
                # The controller owns the sole monitor connection. Capture
                # bounded, read-only CPU state before shutdown when the guest
                # never reaches a checkpoint; a second monitor cannot attach
                # to diagnose that stall while this connection is held.
                if negotiated and str(error).startswith("QMP timeout waiting for") and "marker:" in str(error):
                    try:
                        diagnostic_deadline = time.monotonic() + 1.0
                        registers = self._request(
                            client, buffer, "human-monitor-command",
                            {"command-line": "info registers -a"}, sequence,
                            diagnostic_deadline, device_deleted_events,
                        )
                        if isinstance(registers, str) and registers.strip():
                            failure = ProcessError(f"{failure}\nGuest CPU state at timeout:\n{registers[:32768]}")
                            # The x86 monitor defaults to CPU 0. A bounded
                            # kernel stack excerpt supplies return addresses
                            # when RIP alone lands in a generic lock helper.
                            first_cpu = registers.split("CPU#1", 1)[0]
                            stack_pointer = re.search(r"\bRSP=([0-9a-fA-F]{16})\b", first_cpu)
                            if stack_pointer is not None:
                                address = int(stack_pointer.group(1), 16)
                                if 0xffff800000000000 <= address <= 0xfffffffffffffc00:
                                    stack = self._request(
                                        client, buffer, "human-monitor-command",
                                        {"command-line": f"x /128gx 0x{address:x}"}, sequence + 1,
                                        diagnostic_deadline, device_deleted_events,
                                    )
                                    if isinstance(stack, str) and stack.strip():
                                        failure = ProcessError(f"{failure}\nCPU 0 kernel stack:\n{stack[:8192]}")
                        devices = self._request(
                            client, buffer, "x-query-virtio", None, sequence + 2,
                            diagnostic_deadline, device_deleted_events,
                        )
                        if isinstance(devices, list):
                            gpu = next((device for device in devices[:16]
                                        if isinstance(device, dict)
                                        and "gpu" in str(device.get("name", "")).lower()
                                        and isinstance(device.get("path"), str)), None)
                            if gpu is not None:
                                status = self._request(
                                    client, buffer, "x-query-virtio-status",
                                    {"path": gpu["path"]}, sequence + 3,
                                    diagnostic_deadline, device_deleted_events,
                                )
                                queue = self._request(
                                    client, buffer, "x-query-virtio-queue-status",
                                    {"path": gpu["path"], "queue": 0}, sequence + 4,
                                    diagnostic_deadline, device_deleted_events,
                                )
                                state = json.dumps({"device": status, "control_queue": queue})
                                failure = ProcessError(f"{failure}\nVirtIO GPU state at timeout:\n{state[:8192]}")
                    except (OSError, ValueError):
                        pass  # Diagnostics must not replace the original failure.
                # A disconnect can end the retry loop before its deadline.
                # Preserve the actual transport failure and the last reason
                # this checkpoint was still unaccepted, not an older frame
                # from a checkpoint which has already passed.
                if last_mismatch is not None and str(last_mismatch) not in str(failure):
                    failure = ProcessError(f"{failure}\nLast screenshot mismatch: {last_mismatch}")
                self.error = failure
        finally:
            with self._lock:
                if self._client is not None:
                    self._client.close()
                    self._client = None
            self._finished.set()
