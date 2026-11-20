"""Paired desktop test wiring; no VM required."""

from pathlib import Path
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from tests.support import test_tmpdir
from tools import thekernel
from tools.qemu_runner import app_acceptance
from tools.qemu_runner.app_acceptance import AppConfig, BenchmarkTarget, RunnerError
from tools.qemu_runner.screenshot import ScreenshotMismatch


class DesktopBrowserTests(unittest.TestCase):
    def test_desktop_mode_is_selected_through_the_existing_graphics_suite(self):
        args = thekernel.build_parser().parse_args([
            "test", "--suite", "graphics", "--flavor", "q35-software-desktop",
            "--rootfs", "desktop.ext4", "--linux-kernel", "linux.bzImage",
            "--screenshot", "browser.ppm",
        ])
        self.assertEqual(args.flavor, "q35-software-desktop")
        self.assertEqual(args.linux_kernel, "linux.bzImage")

    def compare(self, *, bad_linux_frame: bool):
        with test_tmpdir() as temporary:
            work = Path(temporary)
            image = work / "rootfs.ext4"
            image.write_bytes(b"desktop fixture")
            pair = tuple(BenchmarkTarget(name, image, image) for name in ("baseline", "linux"))
            config = AppConfig(pair, image, work)
            first = work / "browser.ppm"
            launches = []

            def run(guest):
                launches.append(guest)
                self.assertEqual(guest.rootfs.read_bytes(), b"desktop fixture")
                self.assertNotEqual(guest.rootfs, image)
                guest.rootfs.write_bytes(b"guest-private changes")
                transcript = "Linux version 7.2.3 (test)\n" if guest.workdir.name == "linux" else ""
                guest.log_path.write_text(transcript + app_acceptance.BROWSER_FRAME + "\n")
                return SimpleNamespace(intentionally_stopped=True, runner_termination_reason="stop-after-marker",
                                       error_message=None, returncode=0, log_path=guest.log_path)

            def screen(path, size, blocks):
                if bad_linux_frame and path.name == "browser-linux.ppm":
                    raise ScreenshotMismatch("scanout did not contain the browser frame")
                self.assertEqual(size, (800, 600))
                self.assertTrue(blocks)

            with patch.object(app_acceptance, "validate_desktop_browser_rootfs"), \
                    patch.object(app_acceptance, "validate_thekernel_esp_kernel"), \
                    patch.object(app_acceptance, "validate_linux_esp_kernel"), \
                    patch.object(app_acceptance, "run", side_effect=run), \
                    patch.object(app_acceptance, "validate_screendump", side_effect=screen):
                if bad_linux_frame:
                    with self.assertRaisesRegex(RunnerError, "linux: .*browser frame"):
                        app_acceptance.run_desktop_browser(config, first)
                else:
                    app_acceptance.run_desktop_browser(config, first)
            self.assertEqual(len(launches), 2)
            self.assertEqual([guest.graphics_profile for guest in launches], ["headless", "headless"])
            self.assertEqual([guest.interaction.stop_after_marker for guest in launches],
                             [app_acceptance.BROWSER_FRAME] * 2)
            self.assertTrue(all(guest.qmp.checkpoints[0].screenshot_color_blocks for guest in launches))
            self.assertEqual(image.read_bytes(), b"desktop fixture")

    def test_identical_private_images_and_live_pixel_checkpoint_on_both_guests(self):
        self.compare(bad_linux_frame=False)

    def test_javascript_marker_without_scanout_is_not_acceptance(self):
        self.compare(bad_linux_frame=True)
