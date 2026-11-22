import base64
from contextlib import redirect_stderr
from datetime import datetime
import hashlib
import io
from pathlib import Path
import sys
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import replay


class HistoryTests(unittest.TestCase):
    def test_first_parent_week_with_carry_and_jst_boundary(self):
        # First row crosses into the JST Monday although it is still Sunday
        # UTC. The two earlier rows share a week; the first one on the
        # chain is selected, not whichever has a newer timestamp.
        rows = [f"{label} {int(datetime.fromisoformat(iso).timestamp())}" for label, iso in (
            ("c", "2026-11-15T15:00:00+00:00"),
            ("b", "2026-11-02T10:00:00+00:00"),
            ("a", "2026-11-02T11:00:00+00:00"),
        )]
        self.assertEqual(
            [(row[0], row[2], row[4]) for row in replay.weekly_rows(rows)],
            [("2026-11-02", "b", "selected"), ("2026-11-09", "b", "carried"),
             ("2026-11-16", "c", "selected")],
        )

    def test_guest_capture_preserves_all_four_raw_streams(self):
        with TemporaryDirectory() as temp:
            output = Path(temp)
            console = output / "console.log"
            lines = [b"boot and shell greeting"]
            for lane in (b"CONTROL", b"FIXTURE"):
                for key in (b"STDOUT", b"STDERR"):
                    token = b"ROUND4_" + lane + b"_" + key
                    lines += [token + b"_BEGIN", base64.b64encode(lane + key + b"\r\n"), token + b"_END"]
                lines += [b"ROUND4_" + lane + b"_EXIT=0"]
            console.write_bytes(b"\r\n".join(lines))
            replay.read_frames(console, output)
            self.assertEqual((output / "controls.stderr").read_bytes(), b"CONTROLSTDERR\r\n")
            self.assertEqual((output / "stdout").read_bytes(), b"FIXTURESTDOUT\r\n")
            self.assertFalse(replay.controls_passed(output))

    def test_exit_before_capture_is_rejected(self):
        with TemporaryDirectory() as temp:
            output = Path(temp)
            console = output / "console.log"
            console.write_bytes(b"ROUND4_CONTROL_EXIT=0\n"
                                b"ROUND4_CONTROL_STDOUT_BEGIN\nROUND4_CONTROL_STDOUT_END\n"
                                b"ROUND4_CONTROL_STDERR_BEGIN\nROUND4_CONTROL_STDERR_END\n")
            with self.assertRaisesRegex(ValueError, "CONTROL exit"):
                replay.read_frames(console, output)

    def test_offline_resolution_is_not_a_product_compile_error(self):
        self.assertTrue(replay.offline_miss("attempting to make an HTTP request, but --offline"))
        self.assertTrue(replay.offline_miss("you're using offline mode (--offline)"))
        self.assertFalse(replay.offline_miss("error: could not compile kernel due to previous error"))

    def test_direct_legacy_shell_requires_the_original_x86_recipe_and_feature(self):
        features = {"features": {"boot-shell": [], "qemu": [], "smp": []}}
        qemu = "qemu_args-x86_64 := \\\n  -machine q35 \\\n  -kernel $(OUT_ELF)\n"
        self.assertTrue(replay.supports_direct_shell(features, qemu))
        old_features = {"features": {"qemu": [], "smp": []}}
        self.assertTrue(replay.supports_direct_x86(old_features, qemu))
        self.assertFalse(replay.supports_direct_shell(old_features, qemu))
        self.assertFalse(replay.supports_direct_shell({}, qemu))
        self.assertFalse(replay.supports_direct_shell(features, qemu.replace("x86_64", "riscv64")))

    def test_parent_does_not_start_without_full_daytime_budget_or_memory(self):
        late = datetime.fromisoformat("2026-11-22T21:40:00+09:00")
        daytime = datetime.fromisoformat("2026-11-22T12:00:00+09:00")
        with patch.object(replay, "datetime") as clock, patch.object(replay, "available_memory") as memory, \
                patch.object(replay.subprocess, "run") as run:
            clock.now.return_value = late
            with self.assertRaisesRegex(replay.Deferred, "insufficient daytime"):
                replay.admit("build", whole=True)
            clock.now.return_value = daytime
            memory.return_value = 4096
            with self.assertRaisesRegex(replay.Deferred, "insufficient host memory"):
                replay.admit("boot")
            run.assert_not_called()

    def test_unstarted_guard_decline_is_not_a_build_failure(self):
        with TemporaryDirectory() as temp:
            output = Path(temp)
            stderr = output / "build.stderr"
            stderr.write_text("deferred: marker; no child started\n")
            self.assertEqual(replay.stopped_stage(output, "build", 75), "deferred-before-build")
            stderr.write_text("discard run: declared work budget expired\n")
            self.assertEqual(replay.stopped_stage(output, "build", 75), "budget-discarded-build")

    def test_historical_source_pins_must_be_exact_and_unambiguous(self):
        pin = "1" * 40
        ci = f"env:\n  THEKERNEL_AX_REF: {pin}\n"
        name = "thekernel-ax"
        self.assertEqual(replay.sibling_refs([name], "", ci), {name: pin})
        self.assertEqual(replay.sibling_refs([name], "", f"repository: chenty2333/{name}\n  ref: {pin}\n"), {name: pin})
        with self.assertRaisesRegex(ValueError, "unambiguous"):
            replay.sibling_refs([name], "", ci + f"  THEKERNEL_AX_REF: {'2' * 40}\n")

    def test_companion_feature_conflict_is_a_pinned_source_result(self):
        with TemporaryDirectory() as temp:
            output = Path(temp)
            (output / "build.stdout").write_text("CI_COMPANION thekernel-ax pin\n")
            (output / "build.stderr").write_text(
                "error: failed to select a version for `thekernel-axtask`.\n"
                "thekernel-axtask does not have that feature.\n"
            )
            self.assertEqual(replay.classify_build_failure(output), "pinned-source-incompatible")

    def test_early_guest_receives_only_the_normal_boot(self):
        def row(week, revision):
            return week, week, revision, week, "selected"
        with patch.object(replay, "sunday_weeks", return_value=[
            row("2026-09-14", "earlier"), row("2026-09-21", replay.RETIRED_CAPTURE),
            row("2026-09-28", "qualified"),
        ]):
            self.assertFalse(replay.allow_capture("earlier"))
            self.assertFalse(replay.allow_capture(replay.RETIRED_CAPTURE))
            self.assertTrue(replay.allow_capture("qualified"))

    def test_stopped_or_held_bios_boot_does_not_launch(self):
        with self.assertRaisesRegex(ValueError, "no repeat"):
            replay.boot(replay.STOPPED_LEGACY_BOOT, 1)
        with redirect_stderr(io.StringIO()) as stderr:
            self.assertEqual(replay.boot(replay.HOLD_ADJACENT_BOOT, 1), 37)
        self.assertIn("not launched", stderr.getvalue())

    def test_native_platform_comes_from_the_locked_crate(self):
        name = "axplat-x86-pc"
        config = b'package = "axplat-x86-pc"\narch = "x86_64"\nplatform = "x86-pc"\n'
        with TemporaryDirectory() as temp:
            directory = Path(temp)
            cache = directory / ".cargo/registry/cache/index.crates.io-test"
            cache.mkdir(parents=True)
            archive = cache / f"{name}-1.0.0.crate"
            with tarfile.open(archive, "w:gz") as contents:
                member = tarfile.TarInfo(f"{name}-1.0.0/axconfig.toml")
                member.size = len(config)
                contents.addfile(member, io.BytesIO(config))
            lockfile = directory / "Cargo.lock"
            checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
            lockfile.write_text(
                f'[[package]]\nname = "{name}"\nversion = "1.0.0"\n'
                'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
                f'checksum = "{checksum}"\n'
            )
            with patch.object(Path, "home", return_value=directory):
                self.assertEqual(replay.direct_platform_config(directory, directory).read_bytes(), config)
                archive.write_bytes(b"bad archive")
                with self.assertRaisesRegex(ValueError, "archive is absent"):
                    replay.direct_platform_config(directory, directory)


if __name__ == "__main__":
    unittest.main()
