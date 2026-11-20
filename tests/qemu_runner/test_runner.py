from __future__ import annotations

import os
import re
import socket
import subprocess
import sys
import tempfile
from tests.support import test_tmpdir
import unittest
from pathlib import Path
from unittest.mock import MagicMock, patch

from tools.qemu_runner.model import Interaction, RunResult, QmpControls
from tools.qemu_runner.runner import (
    RunConfig,
    RunnerError,
    _copy_ovmf_vars,
    _resolve_ovmf_image,
    _parse_qemu_device_help,
    _parse_qemu_display_help,
    _probe_virgl_headless,
    _validate_venus_capabilities,
    _validate_virgl_capabilities,
    run,
)


class RunnerTests(unittest.TestCase):
    def test_qmp_can_bind_and_connect_in_a_long_private_workdir(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            kernel.write_bytes(b"kernel")
            workdir = root / ("private-workdir-" * 10)
            endpoint = workdir / "browser.qmp"
            config = RunConfig(arch="x86_64", kernel=kernel, rootfs=None,
                               workdir=workdir, log_path=workdir / "console.log",
                               direct_kernel=True, qmp=QmpControls(socket=endpoint))
            socket_fds = []

            def capture(**kwargs):
                address = kwargs["qmp_socket"]
                command = kwargs["command"]
                self.assertIn(f"unix:{address},server=on,wait=off", command)
                fd = int(address.parent.name)
                self.assertIn(fd, kwargs["pass_fds"])
                socket_fds.append(fd)
                with socket.socket(socket.AF_UNIX) as listener, socket.socket(socket.AF_UNIX) as peer:
                    listener.bind(str(address))
                    self.assertTrue(endpoint.is_socket())
                    listener.listen()
                    peer.connect(str(address))
                    accepted, _ = listener.accept()
                    accepted.close()
                return RunResult(0, kwargs["log_path"])

            with patch("tools.qemu_runner.runner.run_process", side_effect=capture):
                self.assertEqual(run(config).returncode, 0)
            self.assertEqual(len(socket_fds), 1)
            with self.assertRaises(OSError):
                os.fstat(socket_fds[0])

    def test_usb_disk_is_opened_and_wired_to_xhci(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel, disk = root / "kernel", root / "usb.img"
            kernel.write_bytes(b"kernel")
            disk.write_bytes(b"original USB data")
            config = RunConfig(arch="x86_64", kernel=kernel, rootfs=None,
                workdir=root / "run", log_path=root / "run/console.log",
                direct_kernel=True, usb_disk=disk, input_backend="usb")
            def capture(**kwargs):
                command = kwargs["command"]
                option = next(value for value in command if "id=usb-disk," in value)
                fd_path = option.split(",", 1)[0].removeprefix("file=")
                fd = int(fd_path.rsplit("/", 1)[1])
                self.assertEqual(os.pread(fd, 17, 0), b"original USB data")
                os.pwrite(fd, b"updated", 0)
                self.assertIn("usb-storage,id=usb-storage,bus=xhci.0,drive=usb-disk", command)
                return RunResult(0, kwargs["log_path"])
            with patch("tools.qemu_runner.runner.run_process", side_effect=capture):
                self.assertEqual(run(config).returncode, 0)
            self.assertTrue(disk.read_bytes().startswith(b"updated"))

    def test_output_cannot_overwrite_usb_disk(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel, disk = root / "kernel", root / "usb.img"
            kernel.write_bytes(b"kernel")
            disk.write_bytes(b"USB data")
            with self.assertRaises(RunnerError):
                run(RunConfig(arch="x86_64", kernel=kernel, rootfs=None,
                    workdir=root / "run", log_path=disk, direct_kernel=True, usb_disk=disk))
            self.assertEqual(disk.read_bytes(), b"USB data")

    def test_firmware_copy_does_not_import_source_xattrs(self):
        with test_tmpdir() as directory:
            source = Path(directory) / "template"
            destination = Path(directory) / "run" / "vars"
            source.write_bytes(b"firmware")
            try:
                os.setxattr(source, "user.thekernel-fixture", b"source-only")
            except OSError as error:
                self.skipTest(f"filesystem does not support test xattrs: {error}")
            _copy_ovmf_vars(source, destination)
            self.assertEqual(destination.read_bytes(), b"firmware")
            self.assertNotIn("user.thekernel-fixture", os.listxattr(destination))
            destination.write_bytes(b"changed")
            _copy_ovmf_vars(source, destination)
            self.assertEqual(destination.read_bytes(), b"firmware")

    def test_diagnostic_log_is_truncated_and_wired_independently(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            kernel.write_bytes(b"kernel")
            workdir = root / "run"
            workdir.mkdir()
            diagnostic = workdir / "kernel.log"
            diagnostic.write_bytes(b"old run")
            config = RunConfig(arch="x86_64", kernel=kernel, rootfs=None,
                workdir=workdir, log_path=workdir / "console.log", direct_kernel=True)
            def capture(**kwargs):
                self.assertEqual(diagnostic.read_bytes(), b"")
                self.assertEqual(kwargs["diagnostic_log_path"], diagnostic)
                self.assertNotEqual(kwargs["log_path"], diagnostic)
                self.assertIn("chardev:kernel-log", kwargs["command"])
                return RunResult(3, kwargs["log_path"])
            with patch("tools.qemu_runner.runner.run_process", side_effect=capture):
                self.assertEqual(run(config).returncode, 3)

    def test_diagnostic_log_cannot_alias_kernel(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel.log"
            kernel.write_bytes(b"kernel")
            config = RunConfig(arch="x86_64", kernel=kernel, rootfs=None,
                workdir=root, log_path=root / "console.log", direct_kernel=True)
            with self.assertRaisesRegex(RunnerError, "kernel log aliases"):
                run(config)

    def test_wav_audio_is_fresh_and_cannot_overwrite_a_run_input(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            kernel.write_bytes(b"kernel")
            audio = root / "audio.wav"
            config = RunConfig(arch="x86_64", kernel=kernel, rootfs=None,
                workdir=root, log_path=root / "console.log", direct_kernel=True, audio_backend="wav")
            audio.hardlink_to(kernel)
            with self.assertRaisesRegex(RunnerError, "WAV audio aliases"):
                run(config)
            self.assertEqual(kernel.read_bytes(), b"kernel")
            audio.unlink()
            audio.write_bytes(b"stale recording")
            def capture(**kwargs):
                self.assertFalse(audio.exists())
                self.assertIn(f"wav,id=desktop-audio,path={audio}", kwargs["command"])
                return RunResult(3, kwargs["log_path"])
            with patch("tools.qemu_runner.runner.run_process", side_effect=capture):
                self.assertEqual(run(config).returncode, 3)
            self.assertEqual(kernel.read_bytes(), b"kernel")

    def test_failed_run_cannot_leave_a_previous_screenshot(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel, rootfs, screenshot = root / "kernel", root / "root.img", root / "screen.ppm"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            screenshot.write_bytes(b"previous successful screenshot")
            config = RunConfig(arch="x86_64", kernel=kernel, rootfs=rootfs,
                workdir=root / "run", log_path=root / "run" / "console.log",
                qemu_binary=sys.executable, direct_kernel=True,
                qmp=QmpControls(socket=root / "run" / "qmp.sock", screenshot=screenshot,
                                screenshot_after_marker="NEVER_READY"))
            with patch("tools.qemu_runner.runner.run_process", return_value=RunResult(4, config.log_path)):
                self.assertEqual(run(config).returncode, 4)
            self.assertFalse(screenshot.exists())

    def test_vcpu_pinning_starts_paused_and_passes_the_explicit_map(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel, rootfs = root / "kernel", root / "root.img"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            config = RunConfig(arch="x86_64", kernel=kernel, rootfs=rootfs,
                workdir=root / "run", log_path=root / "run" / "console.log",
                qemu_binary=sys.executable, direct_kernel=True, cpus=2,
                qmp=QmpControls(socket=root / "run" / "qmp.sock", vcpu_host_cpus=(4, 2)))
            expected = RunResult(0, config.log_path)
            with patch("tools.qemu_runner.runner.os.sched_getaffinity", return_value={2, 4}), \
                 patch("tools.qemu_runner.runner.run_process", return_value=expected) as process:
                self.assertIs(run(config), expected)
            self.assertIn("-S", process.call_args.kwargs["command"])
            self.assertEqual(process.call_args.kwargs["qmp_vcpu_host_cpus"], (4, 2))

    def test_qemu_graphics_help_parsers_identify_host_capabilities(self) -> None:
        self.assertEqual(
            _parse_qemu_device_help(
                'name "virtio-gpu-pci", bus PCI\n'
                'name "virtio-gpu-gl-pci", bus PCI, alias "virtio-gpu-gl"\n'
            ),
            frozenset({"virtio-gpu-pci", "virtio-gpu-gl-pci"}),
        )
        self.assertEqual(
            _parse_qemu_display_help(
                "Available display backend types:\nnone\ngtk\negl-headless\n\nMore help\n"
            ),
            frozenset({"none", "gtk", "egl-headless"}),
        )

    def test_virgl_headless_probe_accepts_a_running_qemu(self) -> None:
        process = MagicMock()
        process.communicate.side_effect = (
            subprocess.TimeoutExpired("qemu", 0.5),
            ("", ""),
        )
        with patch("tools.qemu_runner.runner.subprocess.Popen", return_value=process) as popen:
            _probe_virgl_headless(Path("/qemu"))
        self.assertEqual(
            popen.call_args.args[0],
            [
                "/qemu", "-machine", "q35", "-nodefaults", "-S",
                "-display", "egl-headless,gl=on", "-device",
                "virtio-gpu-gl-pci,max_outputs=1,xres=800,yres=600",
            ],
        )
        process.terminate.assert_called_once_with()

    def test_virgl_headless_probe_distinguishes_argv_rejection(self) -> None:
        process = MagicMock(returncode=1)
        process.communicate.return_value = ("", "Invalid parameter 'gl'")
        with patch("tools.qemu_runner.runner.subprocess.Popen", return_value=process):
            with self.assertRaisesRegex(RunnerError, "rejected virgl-headless argv"):
                _probe_virgl_headless(Path("/qemu"))

    def test_virgl_headless_capability_check_runs_the_probe(self) -> None:
        device_help = 'name "virtio-gpu-gl-pci", bus PCI\n'
        display_help = "Available display backend types:\negl-headless\n\n"
        with patch(
            "tools.qemu_runner.runner._qemu_help_output",
            side_effect=(device_help, display_help),
        ), patch("tools.qemu_runner.runner._probe_virgl_headless") as probe:
            _validate_virgl_capabilities("virgl-headless", Path("/qemu"))
        probe.assert_called_once_with(Path("/qemu"))

    def test_virgl_interactive_requires_gl_device_and_sdl_backend(self) -> None:
        device_help = 'name "virtio-gpu-gl-pci", bus PCI\n'
        display_help = "Available display backend types:\nsdl\n\n"
        with patch(
            "tools.qemu_runner.runner._qemu_help_output",
            side_effect=(device_help, display_help),
        ) as capability_help:
            _validate_virgl_capabilities("virgl-interactive", Path("/qemu"))
        self.assertEqual(
            [call.args[1:] for call in capability_help.call_args_list],
            [("-device", "help"), ("-display", "help")],
        )

    def test_virgl_interactive_rejects_qemu_without_sdl(self) -> None:
        device_help = 'name "virtio-gpu-gl-pci", bus PCI\n'
        display_help = "Available display backend types:\ngtk\negl-headless\n\n"
        with patch(
            "tools.qemu_runner.runner._qemu_help_output",
            side_effect=(device_help, display_help),
        ):
            with self.assertRaisesRegex(RunnerError, "required virgl display backend sdl"):
                _validate_virgl_capabilities("virgl-interactive", Path("/qemu"))

    def test_venus_requires_hostmem_limit_and_geometry_properties(self) -> None:
        device_help = 'name "virtio-gpu-gl-pci", bus PCI\n'
        property_help = (
            "virtio-gpu-gl-pci options:\n"
            "  blob=<bool>\n  venus=<bool>\n  hostmem=<size>\n"
            "  max_hostmem=<size>\n  xres=<uint32>\n  yres=<uint32>\n"
        )
        with patch(
            "tools.qemu_runner.runner._qemu_help_output",
            side_effect=(device_help, property_help),
        ) as capability_help:
            _validate_venus_capabilities("venus-interactive", Path("/qemu"))
        self.assertEqual(
            [call.args[1:] for call in capability_help.call_args_list],
            [("-device", "help"), ("-device", "virtio-gpu-gl-pci,help")],
        )

    def test_venus_rejects_qemu_without_hostmem_limit_property(self) -> None:
        device_help = 'name "virtio-gpu-gl-pci", bus PCI\n'
        property_help = "virtio-gpu-gl-pci options:\n  blob=<bool>\n  venus=<bool>\n  hostmem=<size>\n"
        with patch(
            "tools.qemu_runner.runner._qemu_help_output",
            side_effect=(device_help, property_help),
        ):
            with self.assertRaisesRegex(RunnerError, "max_hostmem, xres, yres"):
                _validate_venus_capabilities("venus-interactive", Path("/qemu"))

    def test_implicit_ovmf_selection_uses_available_host_firmware(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            image = root / "OVMF_CODE.fd"
            image.write_bytes(b"host-firmware")
            self.assertEqual(
                _resolve_ovmf_image(
                    None,
                    "THEKERNEL_TEST_OVMF_CODE",
                    (str(image),),
                    "OVMF code",
                ),
                image.resolve(),
            )

    def test_explicit_ovmf_image_must_exist(self) -> None:
        with test_tmpdir() as directory:
            image = Path(directory) / "OVMF_CODE.fd"
            with self.assertRaisesRegex(RunnerError, "does not exist"):
                _resolve_ovmf_image(
                    image,
                    "THEKERNEL_TEST_OVMF_CODE",
                    (),
                    "OVMF code",
                )

    def test_initrd_is_passed_to_qemu_after_validation(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            initrd = root / "initrd.img"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            initrd.write_bytes(b"trusted-initrd")
            config = RunConfig(
                arch="x86_64",
                kernel=kernel,
                rootfs=rootfs,
                workdir=root / "run",
                log_path=root / "run" / "console.log",
                qemu_binary=sys.executable,
                direct_kernel=True,
                extra_args=("-initrd", str(initrd)),
            )
            expected = RunResult(returncode=0, log_path=config.log_path)

            def complete_run(**kwargs):
                command = kwargs["command"]
                initrd_arg = command[command.index("-initrd") + 1]
                self.assertTrue(initrd_arg.startswith("/proc/self/fd/"))
                self.assertEqual(Path(initrd_arg).read_bytes(), b"trusted-initrd")
                self.assertIn(int(initrd_arg.rsplit("/", 1)[1]), kwargs["pass_fds"])
                kwargs["log_path"].write_bytes(b"guest console\n")
                return expected

            with patch("tools.qemu_runner.runner.run_process", side_effect=complete_run):
                self.assertIs(run(config), expected)

    def test_initrd_extra_argument_shape_is_strict(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            initrd = root / "initrd.img"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            initrd.write_bytes(b"initrd")
            base = dict(
                arch="x86_64", kernel=kernel, rootfs=rootfs,
                workdir=root / "run", log_path=root / "run" / "console.log",
                qemu_binary=sys.executable, direct_kernel=True,
            )
            with self.assertRaisesRegex(RunnerError, "repeated -initrd"):
                run(RunConfig(**base, extra_args=("-initrd", str(initrd), "-initrd", str(initrd))))
            with self.assertRaisesRegex(RunnerError, "requires exactly one"):
                run(RunConfig(**base, extra_args=("-initrd",)))

    def test_x86_default_requires_esp_instead_of_falling_back_to_kernel(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            config = RunConfig(
                arch="x86_64",
                kernel=kernel,
                rootfs=rootfs,
                workdir=root / "run",
                log_path=root / "run" / "console.log",
            )
            with self.assertRaisesRegex(RunnerError, "requires a GPT ESP"):
                run(config)

    def test_x86_uefi_copies_vars_and_attaches_snapshot_esp(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            esp = root / "esp.img"
            ovmf_code = root / "OVMF_CODE.fd"
            ovmf_vars = root / "OVMF_VARS.fd"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            esp.write_bytes(b"esp")
            ovmf_code.write_bytes(b"code")
            ovmf_vars.write_bytes(b"vars")
            config = RunConfig(
                arch="x86_64",
                kernel=kernel,
                rootfs=rootfs,
                esp=esp,
                workdir=root / "run",
                log_path=root / "run" / "console.log",
                qemu_binary=sys.executable,
                ovmf_code=ovmf_code,
                ovmf_vars=ovmf_vars,
            )
            expected = RunResult(returncode=0, log_path=config.log_path)

            def complete_run(**kwargs):
                command = kwargs["command"]
                vars_option = next(
                    value
                    for value in command
                    if value.startswith("if=pflash,format=raw,aio=threads,file=")
                )
                forwarded = Path(vars_option.split("file=", 1)[1])
                self.assertTrue(str(forwarded).startswith("/proc/self/fd/"))
                vars_runtime = config.workdir / "firmware" / "OVMF_VARS.fd"
                saved = config.workdir / "firmware" / "OVMF_VARS.saved"
                vars_runtime.rename(saved)
                vars_runtime.write_bytes(b"replacement")
                try:
                    self.assertEqual(forwarded.read_bytes(), b"vars")
                    with forwarded.open("r+b") as output:
                        output.seek(0)
                        output.write(b"updated")
                        output.truncate()
                    self.assertEqual(saved.read_bytes(), b"updated")
                finally:
                    vars_runtime.unlink()
                    saved.rename(vars_runtime)
                kwargs["log_path"].write_bytes(b"guest console\n")
                return expected

            with patch(
                "tools.qemu_runner.runner.run_process", side_effect=complete_run
            ) as mocked:
                run(config)

            command = " ".join(mocked.call_args.kwargs["command"])
            self.assertNotIn("-kernel", command)
            self.assertIn(",if=ide,format=raw,snapshot=on", command)
            self.assertIn("virtio-blk-pci,drive=rootfs", command)
            self.assertIn("readonly=on,aio=threads,file=/proc/self/fd/", command)
            vars_runtime = config.workdir / "firmware" / "OVMF_VARS.fd"
            self.assertEqual(vars_runtime.read_bytes(), b"updated")
            self.assertNotEqual(vars_runtime.resolve(), ovmf_vars.resolve())

    def test_module_rootfs_does_not_open_or_attach_a_virtio_drive(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            config = RunConfig(
                arch="x86_64",
                kernel=kernel,
                rootfs=rootfs,
                rootfs_transport="module",
                workdir=root / "run",
                log_path=root / "run" / "console.log",
                qemu_binary=sys.executable,
                direct_kernel=True,
            )
            expected = RunResult(returncode=0, log_path=config.log_path)
            with patch("tools.qemu_runner.runner.run_process", return_value=expected) as mocked:
                self.assertIs(run(config), expected)
            command = " ".join(mocked.call_args.kwargs["command"])
            self.assertNotIn("drive=rootfs", command)
            self.assertNotIn("id=rootfs", command)

    def test_graphics_benchmark_drive_matches_linux_snapshot_pci_topology(self) -> None:
        """TheKernel and Linux boot the same snapshot-backed Q35/VirtIO topology."""
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "benchmark-rootfs.ext2"
            linux_esp = root / "linux-esp.img"
            thekernel_esp = root / "thekernel-esp.img"
            ovmf_code = root / "OVMF_CODE.fd"
            ovmf_vars = root / "OVMF_VARS.fd"
            for path in (kernel, rootfs, linux_esp, thekernel_esp, ovmf_code, ovmf_vars):
                path.write_bytes(path.name.encode())
            commands: list[tuple[str, ...]] = []

            def capture(**kwargs):
                commands.append(kwargs["command"])
                return RunResult(returncode=0, log_path=kwargs["log_path"])

            common = dict(
                arch="x86_64", kernel=kernel, rootfs=rootfs, rootfs_mode="snapshot",
                memory="4G", cpus=4, graphics_profile="virgl-interactive",
                graphics_width=3840, graphics_height=2160, qemu_binary=sys.executable,
                ovmf_code=ovmf_code, ovmf_vars=ovmf_vars,
            )
            with (
                patch("tools.qemu_runner.runner._validate_virgl_capabilities"),
                patch("tools.qemu_runner.runner.run_process", side_effect=capture),
            ):
                run(RunConfig(
                    **common, esp=linux_esp, rootfs_transport="drive",
                    workdir=root / "linux-run", log_path=root / "linux-run" / "console.log",
                ))
                run(RunConfig(
                    **common, esp=thekernel_esp, rootfs_transport="drive",
                    workdir=root / "thekernel-run", log_path=root / "thekernel-run" / "console.log",
                ))
            self.assertEqual(len(commands), 2)
            def normalize(command):
                normalized = re.sub(r"/proc/self/fd/\d+", "/proc/self/fd/FD", " ".join(command))
                return normalized.replace(str(root / "linux-run"), "WORKDIR").replace(
                    str(root / "thekernel-run"), "WORKDIR")
            self.assertEqual(normalize(commands[0]), normalize(commands[1]))
            self.assertIn("id=rootfs,snapshot=on", normalize(commands[1]))
            self.assertIn("virtio-blk-pci,drive=rootfs", normalize(commands[1]))

    def test_explicit_artifacts_are_composed_without_discovery(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            extra = root / "extra.img"
            commands = root / "commands"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            commands.write_bytes(b"exit\n")
            extra.write_bytes(b"extra")
            config = RunConfig(
                arch="x86_64",
                kernel=kernel,
                rootfs=rootfs,
                extra_block=extra,
                workdir=root / "run",
                log_path=root / "run" / "console.log",
                qemu_binary=sys.executable,
                direct_kernel=True,
                input_path=commands,
                interaction=Interaction(interactive=True, input_after_marker="READY"),
            )
            expected = RunResult(returncode=0, log_path=config.log_path)

            def complete_run(**kwargs):
                kwargs["log_path"].write_bytes(b"guest console\n")
                return expected

            with patch(
                "tools.qemu_runner.runner.run_process", side_effect=complete_run
            ) as mocked:
                run(config)
            command = " ".join(mocked.call_args.kwargs["command"])
            self.assertIn("virtio-blk-pci,drive=extra", command)

    def test_qemu_uses_opened_input_fds_after_paths_are_replaced(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            extra = root / "extra.img"
            initrd = root / "initrd.img"
            kernel.write_bytes(b"trusted-kernel")
            rootfs.write_bytes(b"trusted-rootfs")
            extra.write_bytes(b"trusted-extra")
            initrd.write_bytes(b"trusted-initrd")
            config = RunConfig(
                arch="x86_64", kernel=kernel, rootfs=rootfs, extra_block=extra,
                workdir=root / "run", log_path=root / "run" / "console.log",
                qemu_binary=sys.executable, direct_kernel=True,
                extra_args=("-initrd", str(initrd)),
            )
            expected = RunResult(returncode=0, log_path=config.log_path)

            def complete_run(**kwargs):
                for path in (kernel, rootfs, extra, initrd):
                    path.unlink()
                    path.write_bytes(b"replacement")
                command = kwargs["command"]
                forwarded = {
                    "kernel": Path(command[command.index("-kernel") + 1]),
                    "rootfs": Path(next(value for value in command if "id=rootfs" in value).split("file=", 1)[1].split(",", 1)[0]),
                    "extra": Path(next(value for value in command if "id=extra" in value).split("file=", 1)[1].split(",", 1)[0]),
                    "initrd": Path(command[command.index("-initrd") + 1]),
                }
                self.assertEqual(
                    {label: path.read_bytes() for label, path in forwarded.items()},
                    {
                        "kernel": b"trusted-kernel",
                        "rootfs": b"trusted-rootfs",
                        "extra": b"trusted-extra",
                        "initrd": b"trusted-initrd",
                    },
                )
                self.assertEqual(
                    {int(path.name) for path in forwarded.values()}, set(kwargs["pass_fds"])
                )
                kwargs["log_path"].write_bytes(b"guest console\n")
                return expected

            with patch("tools.qemu_runner.runner.run_process", side_effect=complete_run):
                self.assertIs(run(config), expected)

            self.assertEqual(kernel.read_bytes(), b"replacement")

    def test_log_must_not_alias_a_run_input(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            config = RunConfig(
                arch="x86_64",
                kernel=kernel,
                rootfs=rootfs,
                workdir=root / "run",
                log_path=rootfs,
                qemu_binary=sys.executable,
                direct_kernel=True,
            )
            with patch("tools.qemu_runner.runner.run_process") as mocked:
                with self.assertRaisesRegex(RunnerError, "log aliases"):
                    run(config)
            mocked.assert_not_called()
            self.assertEqual(rootfs.read_bytes(), b"rootfs")

    def test_log_must_not_hardlink_a_run_input(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            log_path = root / "console.log"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            log_path.hardlink_to(kernel)
            config = RunConfig(
                arch="x86_64",
                kernel=kernel,
                rootfs=rootfs,
                workdir=root / "run",
                log_path=log_path,
                qemu_binary=sys.executable,
                direct_kernel=True,
            )
            with patch("tools.qemu_runner.runner.run_process") as mocked:
                with self.assertRaisesRegex(RunnerError, "log aliases"):
                    run(config)
            mocked.assert_not_called()
            self.assertEqual(kernel.read_bytes(), b"kernel")

    def test_ovmf_vars_runtime_must_not_overwrite_kernel(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            workdir = root / "run"
            kernel = workdir / "firmware" / "OVMF_VARS.fd"
            rootfs = root / "root.img"
            esp = root / "esp.img"
            ovmf_code = root / "OVMF_CODE.fd"
            ovmf_vars = root / "source-OVMF_VARS.fd"
            kernel.parent.mkdir(parents=True)
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            esp.write_bytes(b"esp")
            ovmf_code.write_bytes(b"code")
            ovmf_vars.write_bytes(b"vars")
            config = RunConfig(
                arch="x86_64",
                kernel=kernel,
                rootfs=rootfs,
                esp=esp,
                workdir=workdir,
                log_path=workdir / "console.log",
                qemu_binary=sys.executable,
                ovmf_code=ovmf_code,
                ovmf_vars=ovmf_vars,
            )

            with self.assertRaisesRegex(RunnerError, "OVMF vars runtime aliases"):
                run(config)
            self.assertEqual(kernel.read_bytes(), b"kernel")

    def test_log_must_not_alias_resolved_qemu(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            rootfs = root / "root.img"
            qemu = root / "qemu-system-x86_64"
            kernel.write_bytes(b"kernel")
            rootfs.write_bytes(b"rootfs")
            qemu.write_bytes(b"qemu executable")
            qemu.chmod(0o755)
            config = RunConfig(
                arch="x86_64",
                kernel=kernel,
                rootfs=rootfs,
                workdir=root / "run",
                log_path=qemu,
                qemu_binary=str(qemu),
                direct_kernel=True,
            )

            with patch("tools.qemu_runner.runner.run_process") as mocked:
                with self.assertRaisesRegex(RunnerError, "log aliases"):
                    run(config)
            mocked.assert_not_called()
            self.assertEqual(qemu.read_bytes(), b"qemu executable")

    def test_missing_kernel_is_rejected_before_image_preparation(self) -> None:
        with test_tmpdir() as directory:
            root = Path(directory)
            rootfs = root / "root.img"
            rootfs.write_bytes(b"rootfs")
            config = RunConfig(
                arch="x86_64",
                kernel=root / "missing-kernel",
                rootfs=rootfs,
                workdir=root / "run",
                log_path=root / "run" / "console.log",
            )
            with self.assertRaisesRegex(RunnerError, "kernel does not exist"):
                run(config)


if __name__ == "__main__":
    unittest.main()

class AhciRunnerTests(unittest.TestCase):
    def test_ahci_disk_fd_preserves_backing_contents(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel, disk = root / "kernel", root / "ahci.img"
            kernel.write_bytes(b"kernel")
            disk.write_bytes(b"AHCI payload")

            def capture(**kwargs):
                option = next(value for value in kwargs["command"] if "id=ahci-disk," in value)
                fd = int(option.split(",", 1)[0].rsplit("/", 1)[1])
                self.assertEqual(os.pread(fd, 12, 0), b"AHCI payload")
                return RunResult(0, kwargs["log_path"])

            with patch("tools.qemu_runner.runner.run_process", side_effect=capture):
                result = run(RunConfig(
                    arch="x86_64", kernel=kernel, rootfs=None,
                    workdir=root / "run", log_path=root / "run/console.log",
                    direct_kernel=True, ahci_disk=disk,
                ))
            self.assertEqual(result.returncode, 0)
            self.assertEqual(disk.read_bytes(), b"AHCI payload")


class E1000RunnerTests(unittest.TestCase):
    def test_e1000_model_rejects_unknown_qemu_device_name(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            kernel.write_bytes(b"kernel")
            with self.assertRaisesRegex(RunnerError, "e1000 model"):
                run(RunConfig(
                    arch="x86_64", kernel=kernel, rootfs=None,
                    workdir=root / "run", log_path=root / "run/console.log",
                    direct_kernel=True, e1000_model="not-a-model",
                ))


    def test_e1000_tcp_forward_requires_valid_port_and_model(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel = root / "kernel"
            kernel.write_bytes(b"kernel")
            with self.assertRaisesRegex(RunnerError, "e1000 TCP forwarding"):
                run(RunConfig(
                    arch="x86_64", kernel=kernel, rootfs=None,
                    workdir=root / "run", log_path=root / "run/console.log",
                    direct_kernel=True, e1000_hostfwd_port=0,
                ))


class SdhciRunnerTests(unittest.TestCase):
    def test_sdhci_disk_fd_preserves_backing_contents(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel, disk = root / "kernel", root / "sd.img"
            kernel.write_bytes(b"kernel")
            disk.write_bytes(b"SDHCI payload")

            def capture(**kwargs):
                option = next(value for value in kwargs["command"] if "id=sd-card-drive," in value)
                fd = int(option.split(",", 1)[0].rsplit("/", 1)[1])
                self.assertEqual(os.pread(fd, 13, 0), b"SDHCI payload")
                return RunResult(0, kwargs["log_path"])

            with patch("tools.qemu_runner.runner.run_process", side_effect=capture):
                result = run(RunConfig(
                    arch="x86_64", kernel=kernel, rootfs=None,
                    workdir=root / "run", log_path=root / "run/console.log",
                    direct_kernel=True, sdhci_disk=disk,
                ))
            self.assertEqual(result.returncode, 0)
            self.assertEqual(disk.read_bytes(), b"SDHCI payload")


class NvmeRunnerTests(unittest.TestCase):
    def test_nvme_output_alias_is_rejected(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel, disk = root / "kernel", root / "nvme.img"
            kernel.write_bytes(b"kernel")
            disk.write_bytes(b"do not truncate")
            with self.assertRaises(RunnerError):
                run(RunConfig(arch="x86_64", kernel=kernel, rootfs=None,
                    workdir=root / "run", log_path=disk, direct_kernel=True, nvme_disk=disk))
            self.assertEqual(disk.read_bytes(), b"do not truncate")

    def test_nvme_fd_preserves_backing_contents(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            kernel, disk = root / "kernel", root / "nvme.img"
            kernel.write_bytes(b"kernel")
            disk.write_bytes(b"NVMe payload")
            def capture(**kwargs):
                option = next(value for value in kwargs["command"] if "id=nvme-disk," in value)
                fd = int(option.split(",", 1)[0].rsplit("/", 1)[1])
                self.assertEqual(os.pread(fd, 12, 0), b"NVMe payload")
                return RunResult(0, kwargs["log_path"])
            with patch("tools.qemu_runner.runner.run_process", side_effect=capture):
                self.assertEqual(run(RunConfig(arch="x86_64", kernel=kernel, rootfs=None,
                    workdir=root / "run", log_path=root / "run/console.log",
                    direct_kernel=True, nvme_disk=disk)).returncode, 0)
