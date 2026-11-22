"""Rootfs reuse must follow the inputs that the selected image uses."""

import os
from pathlib import Path
import shutil
import unittest
from unittest.mock import patch

from tests.support import repo_root, test_tmpdir
from tools import product_state


def fingerprint_for(payload):
    with patch.dict(os.environ, {"THEKERNEL_TOOLCHAIN": payload}):
        return product_state.rootfs_fingerprint()


class RootfsFingerprintTests(unittest.TestCase):
    def test_only_selected_payload_producers_invalidate_the_image(self):
        cases = (
            ("acpica", "tools/build/build-acpica-payload.sh"),
            ("debug", "tools/build/build-power-payload.sh"),
            ("debug", "tools/build/build-debug-payload.sh"),
            ("debug", "config/guest-power-apk-pins.tsv"),
            ("debug", "tests/guest/power-tools.sh"),
            ("debug", "config/guest-debug-apk-pins.tsv"),
            ("debug", "tests/guest/debugger/basic.gdb"),
            ("inspect", "tools/build/build-inspect-payload.sh"),
            ("inspect", "config/inspect-apks.lock"),
            ("inspect", "tests/guest/inspect-tools.sh"),
            ("inspect", "tests/guest/block-gpt-tools.sh"),
            ("inspect", "tests/guest/block-partition-mkfs-smoke.sh"),
            ("inspect", "tests/guest/container-namespace.sh"),
            ("containers", "tools/build/build-containers-payload.sh"),
            ("containers", "tools/build/install-container-filecaps.py"),
            ("containers", "config/containers-apks.lock"),
            ("containers", "tests/guest/container-bwrap.sh"),
            ("containers", "tests/guest/container-crun.sh"),
            ("containers", "tests/guest/container-podman.sh"),
            ("containers", "tests/guest/container-namespace.sh"),
            ("nested", "tools/nested/hello/hello.c"),
        )
        with test_tmpdir() as directory, patch.dict(os.environ, {}, clear=True):
            root = Path(directory)
            source = repo_root()
            for name in ("tools", "config", "tests/guest", "tests/rootfs"):
                shutil.copytree(source / name, root / name, symlinks=True)
            for name in ("LICENSE", "NOTICE"):
                shutil.copy2(source / name, root / name)
            with patch.object(product_state, "REPO_ROOT", root):
                baseline = fingerprint_for("none")
                for payload, relative in cases:
                    with self.subTest(payload=payload, path=relative):
                        before = fingerprint_for(payload)
                        path = root / relative
                        original = path.read_bytes()
                        try:
                            path.write_bytes(original + b"\n# changed input\n")
                            self.assertNotEqual(fingerprint_for(payload), before)
                            self.assertEqual(fingerprint_for("none"), baseline)
                        finally:
                            path.write_bytes(original)

                (root / "NOTICE").write_text("updated notice")
                self.assertNotEqual(fingerprint_for("none"), baseline)

    def test_effective_diagnostic_and_reproducibility_settings(self):
        with patch.dict(os.environ, {}, clear=True):
            baseline = product_state.rootfs_fingerprint()
            with patch.dict(os.environ, {"THEKERNEL_TOOLCHAIN": "none",
                                        "SOURCE_DATE_EPOCH": "1704067200",
                                        "THEKERNEL_ROOTFS_DIAGNOSTICS": "0",
                                        "THEKERNEL_ROOTFS_OWNER_MODE": "root"}):
                self.assertEqual(product_state.rootfs_fingerprint(), baseline)
            for name, value in (
                ("SOURCE_DATE_EPOCH", "1704067201"),
                ("THEKERNEL_ROOTFS_DIAGNOSTICS", "1"),
                ("THEKERNEL_ROOTFS_OWNER_MODE", "preserve"),
            ):
                with self.subTest(name=name), patch.dict(os.environ, {name: value}):
                    self.assertNotEqual(product_state.rootfs_fingerprint(), baseline)

    def test_acpica_compiler_override_only_invalidates_acpica(self):
        with patch.dict(os.environ, {}, clear=True):
            baseline = fingerprint_for("none")
            default = fingerprint_for("acpica")
            with patch.dict(os.environ, {"THEKERNEL_ACPICA_CC": "another-gcc"}):
                self.assertNotEqual(fingerprint_for("acpica"), default)
                self.assertEqual(fingerprint_for("none"), baseline)

    def test_explicit_qemu_archive_changes_in_place_invalidate_nested(self):
        with test_tmpdir() as directory, patch.dict(os.environ, {}, clear=True):
            archive = Path(directory) / "qemu.tar"
            archive.write_bytes(b"first")
            with patch.dict(os.environ, {"THEKERNEL_QEMU_TARBALL": str(archive)}):
                before = fingerprint_for("nested")
                archive.write_bytes(b"other")
                self.assertNotEqual(before, fingerprint_for("nested"))

    def test_payload_modes_and_empty_directories_but_not_timestamps(self):
        with test_tmpdir() as directory:
            payload = product_state.guest_tools_dir(directory, "debug")
            payload.mkdir(parents=True)
            guest_tool = payload / "test-binary"
            guest_tool.write_bytes(b"guest tool contents")
            guest_tool.chmod(0o755)
            before = product_state.guest_tools_fingerprint(directory, "debug")

            times = guest_tool.stat()
            os.utime(guest_tool, ns=(times.st_atime_ns, times.st_mtime_ns + 1_000))
            self.assertEqual(product_state.guest_tools_fingerprint(directory, "debug"), before)

            guest_tool.chmod(0o644)
            self.assertNotEqual(product_state.guest_tools_fingerprint(directory, "debug"), before)
            guest_tool.chmod(0o755)
            self.assertEqual(product_state.guest_tools_fingerprint(directory, "debug"), before)

            empty = payload / "empty"
            empty.mkdir()
            empty.chmod(0o755)  # Exercise an actual mode change even under umask 077.
            with_directory = product_state.guest_tools_fingerprint(directory, "debug")
            self.assertNotEqual(with_directory, before)
            empty.chmod(0o700)
            self.assertNotEqual(product_state.guest_tools_fingerprint(directory, "debug"), with_directory)

    def test_debug_image_tracks_auxiliary_staged_power_tools(self):
        with test_tmpdir() as directory:
            power = product_state.guest_tools_dir(directory, "power")
            power.mkdir(parents=True)
            cpupower = power / "cpupower"
            cpupower.write_bytes(b"old")
            before = product_state.guest_tools_fingerprint(directory, "debug")
            cpupower.write_bytes(b"new")
            self.assertNotEqual(product_state.guest_tools_fingerprint(directory, "debug"), before)

    def test_payload_hard_links_are_distinct_from_identical_files(self):
        with test_tmpdir() as directory:
            payload = product_state.guest_tools_dir(directory, "tcc")
            payload.mkdir(parents=True)
            first = payload / "tool"
            second = payload / "alias"
            first.write_bytes(b"same contents")
            os.link(first, second)
            linked = product_state.guest_tools_fingerprint(directory, "tcc")
            second.unlink()
            shutil.copy2(first, second)
            self.assertNotEqual(product_state.guest_tools_fingerprint(directory, "tcc"), linked)
