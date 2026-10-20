from __future__ import annotations

import unittest
from pathlib import Path

from tools.qemu_runner.command import CommandError, build_qemu_command, drive_options
from tools.qemu_runner.model import Drive
from tools.qemu_runner.profiles import (
    BENCHMARK_PROFILES,
    GRAPHICS_PROFILES,
    graphics_device,
)


class GraphicsProfileTableTests(unittest.TestCase):
    def test_profile_table_is_the_single_profile_list(self) -> None:
        self.assertEqual(tuple(GRAPHICS_PROFILES), (
            "headless",
            "interactive",
            "virgl-headless",
            "virgl-interactive",
            "firmware-fb",
            "venus-interactive",
        ))
        # Every profile must name a display adapter this runner knows how to
        # build.  The set is listed explicitly rather than checked with a
        # `virtio-gpu` prefix, because firmware-fb deliberately drives a
        # VGA-compatible adapter: it exists to exercise the kernel's boot
        # framebuffer path, and only a firmware-programmed surface can do
        # that.  An explicit set still catches a misspelled device, which is
        # what the prefix check was there for.
        known_devices = frozenset({
            "virtio-gpu-pci",
            "virtio-gpu-gl-pci",
            "virtio-gpu-gl-pci,blob=on,venus=on,hostmem=1G,max_hostmem=1G",
            "bochs-display",
        })
        for name, topology in GRAPHICS_PROFILES.items():
            with self.subTest(profile=name):
                self.assertTrue(topology.display)
                self.assertIn(topology.device, known_devices)
                self.assertIn(topology.renderer, (None, "software", "virgl", "venus"))

    def test_benchmark_profiles_are_exactly_the_renderer_backed_profiles(self) -> None:
        self.assertEqual(BENCHMARK_PROFILES, (
            "headless",
            "virgl-headless",
            "virgl-interactive",
            "venus-interactive",
        ))

    def test_graphics_device_appends_the_requested_scanout_geometry(self) -> None:
        self.assertEqual(
            graphics_device("headless", 800, 600),
            "virtio-gpu-pci,max_outputs=1,xres=800,yres=600",
        )
        self.assertEqual(
            graphics_device("venus-interactive", 3840, 2160),
            "virtio-gpu-gl-pci,blob=on,venus=on,hostmem=1G,"
            "max_hostmem=1G,max_outputs=1,xres=3840,yres=2160",
        )

    def test_graphics_device_omits_scanout_properties_for_a_vga_adapter(self) -> None:
        # A VGA-compatible adapter synthesises its mode from its own video
        # memory and rejects max_outputs/xres/yres, so appending them would
        # make QEMU refuse to start rather than simply ignore them.
        self.assertEqual(graphics_device("firmware-fb", 800, 600), "bochs-display")
        self.assertFalse(GRAPHICS_PROFILES["firmware-fb"].scanout_properties)


class CommandTests(unittest.TestCase):
    def test_audio_is_optional_and_wav_uses_the_requested_file(self):
        base = dict(arch="x86_64", kernel=Path("kernel"), rootfs=None, direct_kernel=True)
        self.assertNotIn("-audiodev", build_qemu_command(**base))
        pa = build_qemu_command(**base, audio_backend="pa")
        self.assertIn("pa,id=desktop-audio", pa)
        self.assertIn("virtio-sound-pci,audiodev=desktop-audio,streams=1", pa)
        wav = build_qemu_command(**base, audio_backend="wav", audio_path=Path("/home/run,a/audio.wav"))
        self.assertIn("wav,id=desktop-audio,path=/home/run,,a/audio.wav", wav)
        with self.assertRaises(CommandError):
            build_qemu_command(**base, audio_backend="wav")
        with self.assertRaises(CommandError):
            build_qemu_command(**base, audio_backend="unknown")

    def test_usb_input_topology_has_no_virtio_input_fallback(self):
        command = build_qemu_command(arch="x86_64", kernel=Path("kernel"),
            rootfs=None, direct_kernel=True, input_backend="usb",
            usb_disk=Drive(Path("/home/usb,a.img"), "rw"))
        joined = " ".join(command)
        self.assertEqual(command.count("qemu-xhci,id=xhci"), 1)
        self.assertIn("usb-kbd,id=input-kbd,bus=xhci.0", command)
        self.assertIn("usb-mouse,id=input-mouse,bus=xhci.0", command)
        self.assertNotIn("virtio-keyboard", joined)
        self.assertNotIn("virtio-mouse", joined)
        self.assertNotIn("virtio-tablet", joined)
        self.assertIn("usb-storage,id=usb-storage,bus=xhci.0,drive=usb-disk", command)
        self.assertIn("file=/home/usb,,a.img,if=none,format=raw,id=usb-disk,aio=threads", command)

    def test_usb_disk_can_coexist_with_virtio_input(self):
        command = build_qemu_command(arch="x86_64", kernel=Path("kernel"),
            rootfs=None, direct_kernel=True, usb_disk=Drive(Path("usb.img"), "readonly"))
        joined = " ".join(command)
        self.assertIn("virtio-keyboard", joined)
        self.assertIn("qemu-xhci,id=xhci", command)
        self.assertNotIn("usb-kbd", joined)
        self.assertIn("id=usb-disk,readonly=on,aio=threads", joined)

    def test_invalid_input_backend_is_rejected(self):
        with self.assertRaisesRegex(CommandError, "input backend"):
            build_qemu_command(arch="x86_64", kernel=Path("kernel"),
                rootfs=None, direct_kernel=True, input_backend="unknown")

    def test_diagnostics_use_second_serial_with_keyval_escaped_path(self):
        command = build_qemu_command(arch="x86_64", kernel=Path("kernel"),
            rootfs=None, direct_kernel=True,
            diagnostic_log_path=Path("/home/logs,a b/kernel.log"))
        serials = [command[i + 1] for i, arg in enumerate(command) if arg == "-serial"]
        self.assertEqual(serials, ["stdio", "chardev:kernel-log"])
        self.assertIn("file,id=kernel-log,path=/home/logs,,a b/kernel.log,append=on", command)

    def test_serial_topology_cannot_be_overridden(self):
        for option in ("-serial", "-serial=stdio", "-chardev", "-nographic"):
            with self.subTest(option=option), self.assertRaises(CommandError):
                build_qemu_command(arch="x86_64", kernel=Path("kernel"),
                    rootfs=None, direct_kernel=True, extra_args=(option,))

    def test_accelerated_x86_commands_select_a_matching_cpu_model(self) -> None:
        base = dict(
            arch="x86_64",
            kernel=Path("kernel"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
        )
        for accel, accel_option, cpu_model in (
            ("kvm", "kvm,honor-guest-pat=on", "host,+invtsc"),
            ("tcg", "tcg", "max"),
        ):
            with self.subTest(accel=accel):
                command = build_qemu_command(**base, accel=accel)
                self.assertEqual(command.count("-accel"), 1)
                self.assertEqual(command[command.index("-accel") + 1], accel_option)
                self.assertEqual(command.count("-cpu"), 1)
                self.assertEqual(command[command.index("-cpu") + 1], cpu_model)

    def test_unaccelerated_x86_command_keeps_the_generic_cpu_default(self) -> None:
        command = build_qemu_command(
            arch="x86_64",
            kernel=Path("kernel"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
        )
        self.assertNotIn("-cpu", command)

    def test_extra_args_cannot_override_accelerator_or_cpu_model(self) -> None:
        base = dict(
            arch="x86_64",
            kernel=Path("kernel"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
            accel="kvm",
        )
        for argument in ("-cpu", "-cpu=max", "-accel", "-accel=tcg"):
            with self.subTest(argument=argument):
                with self.assertRaisesRegex(CommandError, "runner-owned"):
                    build_qemu_command(**base, extra_args=(argument, "tcg"))

    def test_q35_graphics_profiles_are_explicit_and_virtio_only(self) -> None:
        base = dict(
            arch="x86_64", kernel=Path("kernel"), rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
        )
        headless = build_qemu_command(**base, qmp_socket=Path("run/qmp.sock"))
        interactive = build_qemu_command(**base, graphics_profile="interactive", qmp_socket=Path("run/qmp.sock"))
        headless_text = " ".join(headless)
        interactive_text = " ".join(interactive)
        self.assertNotIn("-nographic", headless)
        self.assertIn("-nodefaults", headless)
        self.assertIn("-serial stdio", headless_text)
        self.assertIn("-display none", headless_text)
        self.assertIn("-display gtk", interactive_text)
        self.assertIn("virtio-gpu-pci,max_outputs=1,xres=800,yres=600", headless_text)
        self.assertIn("virtio-keyboard-pci", headless_text)
        self.assertIn("virtio-tablet-pci", headless_text)
        self.assertIn("-qmp unix:run/qmp.sock,server=on,wait=off", headless_text)
        self.assertIn("-qmp unix:run/qmp.sock,server=on,wait=off", interactive_text)

    def test_q35_virgl_profiles_use_only_explicit_gl_topologies(self) -> None:
        base = dict(
            arch="x86_64", kernel=Path("kernel"), rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
        )
        headless = build_qemu_command(**base, graphics_profile="virgl-headless")
        interactive = build_qemu_command(**base, graphics_profile="virgl-interactive")
        headless_text = " ".join(headless)
        interactive_text = " ".join(interactive)
        self.assertIn("-display egl-headless,gl=on", headless_text)
        self.assertIn("-display sdl,gl=on", interactive_text)
        self.assertIn("virtio-gpu-gl-pci,max_outputs=1,xres=800,yres=600", headless_text)
        self.assertIn("virtio-gpu-gl-pci,max_outputs=1,xres=800,yres=600", interactive_text)
        self.assertNotIn("blob=on", headless_text)
        self.assertNotIn("venus=on", headless_text)

    def test_q35_venus_4g_places_ram_above_the_pci_hole(self) -> None:
        command = build_qemu_command(
            arch="x86_64",
            kernel=Path("kernel-x86_64.elf"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
            memory="4G",
            cpus=4,
            graphics_profile="venus-interactive",
        )
        text = " ".join(command)
        self.assertIn("-machine q35,max-ram-below-4g=2G", text)
        self.assertIn("-m 4G", text)
        self.assertIn(
            "virtio-gpu-gl-pci,blob=on,venus=on,hostmem=1G,"
            "max_hostmem=1G,max_outputs=1,xres=800,yres=600",
            text,
        )

    def test_q35_venus_preserves_requested_scanout_geometry(self) -> None:
        command = build_qemu_command(
            arch="x86_64",
            kernel=Path("kernel-x86_64.elf"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
            graphics_profile="venus-interactive",
            graphics_width=3840,
            graphics_height=2160,
        )
        self.assertIn(
            "virtio-gpu-gl-pci,blob=on,venus=on,hostmem=1G,"
            "max_hostmem=1G,max_outputs=1,xres=3840,yres=2160",
            " ".join(command),
        )

    def test_drive_modes_are_explicit(self) -> None:
        path = Path("/tmp/root,image.img")
        self.assertIn("aio=threads", drive_options(path, "rootfs", mode="rw"))
        self.assertIn("snapshot=on", drive_options(path, "rootfs", mode="snapshot"))
        self.assertIn("readonly=on", drive_options(path, "rootfs", mode="readonly"))
        self.assertNotIn("snapshot=on", drive_options(path, "rootfs", mode="rw"))
        self.assertIn("root,,image.img", drive_options(path, "rootfs", mode="rw"))

    def test_x86_direct_command_uses_stable_pci_drive_slots(self) -> None:
        command = build_qemu_command(
            arch="x86_64",
            kernel=Path("kernel-x86_64"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            extra_block=Drive(Path("extra.img"), "rw"),
            direct_kernel=True,
        )
        text = " ".join(command)
        self.assertEqual(command[0], "qemu-system-x86_64")
        self.assertIn("-kernel", command)
        self.assertIn("id=rootfs,snapshot=on", text)
        self.assertIn("id=extra", text)
        self.assertIn("virtio-blk-pci,drive=rootfs", text)
        self.assertIn("virtio-blk-pci,drive=extra", text)
        self.assertNotIn("virtio-blk-device", text)

    def test_x86_64_command_uses_ovmf_esp_and_pci_devices(self) -> None:
        command = build_qemu_command(
            arch="x86_64",
            kernel=Path("kernel-x86_64.elf"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            extra_block=Drive(Path("extra.img"), "readonly"),
            esp=Drive(Path("esp.img"), "snapshot"),
            ovmf_code=Path("OVMF_CODE.fd"),
            ovmf_vars=Path("OVMF_VARS.fd"),
        )
        text = " ".join(command)
        self.assertEqual(command[0], "qemu-system-x86_64")
        self.assertIn("-machine q35", text)
        self.assertNotIn("-kernel", command)
        self.assertIn("if=pflash,format=raw,readonly=on,aio=threads,file=OVMF_CODE.fd", text)
        self.assertIn("if=pflash,format=raw,aio=threads,file=OVMF_VARS.fd", text)
        self.assertIn("file=esp.img,if=ide,format=raw,snapshot=on,aio=threads", text)
        self.assertIn("id=rootfs,snapshot=on", text)
        self.assertIn("virtio-blk-pci,drive=rootfs", text)
        self.assertIn("id=extra,readonly=on", text)
        self.assertIn("virtio-blk-pci,drive=extra", text)
        self.assertIn("virtio-rng-pci,rng=rng0", text)
        self.assertIn("virtio-net-pci,netdev=net0", text)
        self.assertIn("-netdev user,id=net0", text)
        self.assertNotIn("-bios", command)
        self.assertNotIn("-net none", text)

    def test_vtd_split_topology_uses_modern_virtio_platform_dma(self) -> None:
        command = build_qemu_command(
            arch="x86_64",
            kernel=Path("kernel-x86_64.elf"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
            kernel_irqchip_split=True,
            extra_args=("-device", "intel-iommu,intremap=on"),
        )
        virtio_devices = [
            command[index + 1]
            for index, option in enumerate(command[:-1])
            if option == "-device" and command[index + 1].startswith("virtio-")
        ]
        self.assertGreaterEqual(len(virtio_devices), 3)
        self.assertTrue(
            all(
                "disable-legacy=on" in device and "iommu_platform=on" in device
                for device in virtio_devices
            )
        )
        self.assertIn("intel-iommu,intremap=on", command)

    def test_modern_virtio_topology_does_not_add_iommu(self) -> None:
        command = build_qemu_command(
            arch="x86_64",
            kernel=Path("kernel-x86_64.elf"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
            virtio_modern_only=True,
        )
        devices = [
            command[index + 1]
            for index, option in enumerate(command[:-1])
            if option == "-device"
        ]
        virtio_devices = [device for device in devices if device.startswith("virtio-")]
        self.assertGreaterEqual(len(virtio_devices), 3)
        self.assertTrue(all("disable-legacy=on" in device for device in virtio_devices))
        self.assertTrue(all("iommu_platform=" not in device for device in virtio_devices))
        self.assertFalse(any("intel-iommu" in device for device in devices))

    def test_x86_64_direct_kernel_mode_is_explicit_debug_path(self) -> None:
        command = build_qemu_command(
            arch="x86_64",
            kernel=Path("kernel-x86_64.elf"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
        )
        self.assertIn("-kernel", command)
        self.assertNotIn("if=pflash", " ".join(command))

if __name__ == "__main__":
    unittest.main()

class NvmeTopologyTests(unittest.TestCase):
    def test_nvme_coexists_with_existing_disks(self):
        command = build_qemu_command(arch="x86_64", kernel=Path("kernel"),
            rootfs=Drive(Path("root.img"), "snapshot"), direct_kernel=True,
            extra_block=Drive(Path("extra.img"), "rw"), usb_disk=Drive(Path("usb.img"), "rw"),
            nvme_disk=Drive(Path("nvme,a.img"), "readonly"))
        self.assertIn("nvme,drive=nvme-disk,serial=TK-NVME-TEST,max_ioqpairs=4", command)
        self.assertTrue(any("nvme,,a.img" in value and "readonly=on" in value for value in command))
        self.assertTrue(any("virtio-blk-pci" in value for value in command))
        self.assertTrue(any("usb-storage" in value for value in command))

class AhciTopologyTests(unittest.TestCase):
    def test_ahci_drive_uses_ich9_controller_and_sata_ide_disk(self):
        command = build_qemu_command(
            arch="x86_64",
            kernel=Path("kernel"),
            rootfs=Drive(Path("root.img"), "snapshot"),
            direct_kernel=True,
            ahci_disk=Drive(Path("ahci,disk.img"), "rw"),
        )
        self.assertIn("ich9-ahci,id=ahci", command)
        self.assertIn("ide-hd,drive=ahci-disk,bus=ahci.0", command)
        drive = next(value for value in command if value.startswith("file=") and "id=ahci-disk" in value)
        self.assertIn("ahci,,disk.img", drive)
        self.assertNotIn("readonly=on", drive)


class SdhciTopologyTests(unittest.TestCase):
    def test_sdhci_drive_uses_pci_host_and_sd_card(self):
        command = build_qemu_command(
            arch="x86_64", kernel=Path("kernel"),
            rootfs=Drive(Path("root.img"), "snapshot"), direct_kernel=True,
            sdhci_disk=Drive(Path("sd-card.img"), "rw"),
        )
        self.assertIn("sdhci-pci,id=sdhci", command)
        self.assertIn("sd-card,drive=sd-card-drive", command)
        drive = next(value for value in command if value.startswith("file=") and "id=sd-card-drive" in value)
        self.assertIn("sd-card.img", drive)
        self.assertNotIn("readonly=on", drive)


class E1000TopologyTests(unittest.TestCase):
    def test_qemu_e1000_family_selects_one_intel_model_on_user_net(self):
        for model in ("e1000", "e1000e", "igb"):
            with self.subTest(model=model):
                command = build_qemu_command(
                    arch="x86_64", kernel=Path("kernel"),
                    rootfs=Drive(Path("root.img"), "snapshot"), direct_kernel=True,
                    e1000_model=model,
                )
                self.assertIn(f"{model},netdev=e1000net0,mac=52:54:00:00:00:03", command)

    def test_e1000_optional_tcp_forward_binds_loopback_only(self):
        command = build_qemu_command(
            arch="x86_64", kernel=Path("kernel"),
            rootfs=Drive(Path("root.img"), "snapshot"), direct_kernel=True,
            e1000_model="e1000", e1000_hostfwd_port=39011,
        )
        self.assertIn("user,id=e1000net0,hostfwd=tcp:127.0.0.1:39011-:8080", command)


class HdaTopologyTests(unittest.TestCase):
    def test_hda_wav_is_distinct_from_virtio_sound(self):
        command = build_qemu_command(arch="x86_64", kernel=Path("kernel"),
            rootfs=None, direct_kernel=True, audio_device="hda",
            audio_backend="wav", audio_path=Path("audio.wav"))
        self.assertIn("ich9-intel-hda", command)
        self.assertIn("hda-duplex,audiodev=hda-audio", command)
        self.assertFalse(any("virtio-sound" in value for value in command))
        self.assertTrue(any("out.frequency=48000,out.channels=2,out.format=s16" in value for value in command))


class CpuPowerManagementTests(unittest.TestCase):
    def test_power_passthrough_is_explicit_and_kvm_only(self):
        options = dict(arch="x86_64", kernel=Path("kernel"), rootfs=None,
                       direct_kernel=True, accel="kvm")
        self.assertNotIn("-overcommit", build_qemu_command(**options))
        enabled = build_qemu_command(**options, cpu_pm=True)
        self.assertEqual(enabled[enabled.index("-overcommit") + 1], "cpu-pm=on")
        with self.assertRaises(CommandError):
            build_qemu_command(**{**options, "accel": "tcg"}, cpu_pm=True)
