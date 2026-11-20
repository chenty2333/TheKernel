from __future__ import annotations

import json
import os
import shlex
import shutil
import socket
import subprocess
import sys
import unittest
from pathlib import Path
from tests.support import test_tmpdir

from tools.qemu_runner.graphics_benchmark import (
    BENCHMARK_INPUT_HOTPLUG_READY_MARKER,
    BENCHMARK_INPUT_SAMPLES,
    BENCHMARK_POINTER_PRIME_MARKER,
    BENCHMARK_READY_MARKER,
    benchmark_checkpoints,
    renderer_for_profile,
)
from tools.qemu_runner.profiles import BENCHMARK_FAULTS, INPUT_SAMPLES


REPO_ROOT = Path(__file__).resolve().parents[2]


class GraphicsBenchmarkProtocolTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("cc"), "requires a host C compiler")
    def test_shm_mapping_precedes_real_focus_and_the_first_measured_callback(self) -> None:
        source = (REPO_ROOT / "config/graphics/q35-wayland-shm-client.c").read_text()
        submit = source[source.index("static void submit_frame("):source.index("static void pointer_enter(")]
        pointer = source[source.index("static void pointer_enter("):source.index("static void pointer_button(")]
        focus = source[source.index("static void keyboard_enter("):source.index("static void keyboard_key(")]
        input_trigger = source[source.index("static void benchmark_input("):source.index("static void fail(")]
        fixture = REPO_ROOT / "tests/host/graphics/wayland_benchmark_startup_fake.c"
        with test_tmpdir() as directory:
            root = Path(directory)
            (root / "benchmark-startup-under-test.inc").write_text(input_trigger + submit + pointer + focus)
            binary = root / "benchmark-startup"
            subprocess.run(["cc", "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", root,
                            fixture, "-o", binary], check=True, capture_output=True, text=True)

            def run(peer):
                return subprocess.run([binary, peer], capture_output=True, text=True, timeout=5)

            focused = run("focus")
            self.assertEqual(focused.returncode, 0, focused.stderr)
            self.assertEqual(focused.stdout.splitlines(), [
                "map commit", "focus event", BENCHMARK_READY_MARKER, "timed callback",
            ])
            for peer in ("no-focus", "unrelated"):
                with self.subTest(peer=peer):
                    result = run(peer)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("input_focus_after_map", result.stderr)
                    self.assertNotIn(BENCHMARK_READY_MARKER, result.stdout)
                    self.assertNotIn("timed callback", result.stdout)

            primed = run("prime")
            self.assertEqual(primed.returncode, 0, primed.stderr)
            self.assertEqual(primed.stdout.splitlines(), [
                "map commit", "focus event", BENCHMARK_POINTER_PRIME_MARKER,
                "pointer event", "pointer sync done", BENCHMARK_READY_MARKER, "timed callback",
            ])
            startup_failures = {
                "prime-no-motion": "pointer_bound=0",
                "prime-wrong-surface": "pointer_focused=0 prime_sent=1 prime_seen=0 sync_pending=0 sync_done=0",
                "prime-sync-stalled": "pointer_focused=1 prime_sent=1 prime_seen=1 sync_pending=1 sync_done=0",
                "prime-lost-focus": "pointer_focused=0 prime_sent=1 prime_seen=1 sync_pending=0 sync_done=1",
                "prime-no-focus": "keyboard_focused=0",
            }
            for peer, diagnostic in startup_failures.items():
                with self.subTest(peer=peer):
                    result = run(peer)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("wait=poll_timeout", result.stderr)
                    self.assertIn(diagnostic, result.stderr)
                    self.assertNotIn(BENCHMARK_READY_MARKER, result.stdout)
                    self.assertNotIn("timed callback", result.stdout)
                    self.assertEqual(BENCHMARK_POINTER_PRIME_MARKER in result.stdout,
                                     peer != "prime-no-focus")

    def test_benchmark_clients_receive_the_live_weston_session_environment(self) -> None:
        script = (REPO_ROOT / "config/graphics/overlay/q35-graphics-benchmark/etc/init.d/S90q35-graphics-benchmark").read_text()
        start = script.index("benchmark_session() {")
        end = script.index("\n}\n", start) + len("\n}\n")
        with test_tmpdir() as directory, socket.socket(socket.AF_UNIX) as weston:
            runtime = Path(directory)
            setup = script[start:end].replace('"/run/user/$weston_uid"', shlex.quote(str(runtime)))
            body = (
                "id() { [ \"$1\" = -u ] && [ \"$2\" = weston ] && printf '102\\n'; }\n"
                + setup + 'benchmark_session && printf "%s\\n" "$HOME" "$XDG_RUNTIME_DIR" "$WAYLAND_DISPLAY"\n'
            )
            def check():
                return subprocess.run(["sh", "-eu"], input=body, text=True, capture_output=True)

            self.assertNotEqual(check().returncode, 0)
            fd = os.open(runtime, os.O_RDONLY | os.O_DIRECTORY)
            try:
                weston.bind(f"/proc/self/fd/{fd}/wayland-0")
            finally:
                os.close(fd)
            result = check()
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.splitlines(), ["/var/lib/weston", str(runtime), "wayland-0"])

    def test_hotplug_hook_emits_exact_runner_markers(self) -> None:
        script = (REPO_ROOT / "config/graphics/overlay/q35-graphics-benchmark/etc/init.d/S90q35-graphics-benchmark").read_text()
        # Execute the hook's success emissions, including diagnostic lines,
        # against the runner's exact-line protocol rather than prefix matching.
        lines = [line.strip() for line in script.splitlines()
                 if line.strip().startswith('echo "$hotplug_') and "reason=" not in line]
        assignments = '\n'.join(line for line in script.splitlines()
                                if line.startswith(("hotplug_removed_marker=", "hotplug_ready_marker=")))
        result = subprocess.run(["sh", "-c", assignments + '\nold_event=/dev/input/event1\nevent=/dev/input/event2\n' + '\n'.join(lines)],
                                check=True, text=True, capture_output=True)
        checkpoints = benchmark_checkpoints("input-hotplug")
        for checkpoint in checkpoints[1:3]:
            self.assertIn(checkpoint.input_after_marker, result.stdout.splitlines())

    def test_software_protocol_primes_before_unchanged_latency_checkpoints(self) -> None:
        prime, *checkpoints = benchmark_checkpoints(graphics_profile="headless")
        self.assertEqual(prime.input_after_marker, BENCHMARK_POINTER_PRIME_MARKER)
        self.assertIsNone(prime.latency_index)
        self.assertIsNone(prime.latency_after_marker)
        self.assertEqual(tuple(checkpoints), benchmark_checkpoints(graphics_profile="virgl-headless"))
        self.assertEqual([event["data"]["axis"] for batch in prime.input_events for event in batch], ["x", "y"])
        self.assertTrue(all(event["type"] == "abs" for batch in prime.input_events for event in batch))
        self.assertEqual(len(checkpoints), BENCHMARK_INPUT_SAMPLES)
        self.assertEqual(checkpoints[0].input_after_marker, BENCHMARK_READY_MARKER)
        for index, checkpoint in enumerate(checkpoints):
            self.assertEqual(checkpoint.latency_index, index)
            self.assertEqual(
                checkpoint.latency_after_marker,
                f"THEKERNEL_GRAPHICS_INPUT_VISIBLE_{index:03d}",
            )

    def test_hotplug_protocol_gates_latency_after_guest_reenumeration(self) -> None:
        checkpoints = benchmark_checkpoints("input-hotplug")
        self.assertEqual(len(checkpoints), BENCHMARK_INPUT_SAMPLES + 2)
        self.assertEqual(checkpoints[2].input_after_marker, BENCHMARK_INPUT_HOTPLUG_READY_MARKER)
        self.assertEqual(checkpoints[2].latency_index, 0)
        self.assertTrue(checkpoints[2].input_events)
        self.assertTrue(all(
            event["type"] == "abs"
            for batch in checkpoints[2].input_events
            for event in batch
        ))

    def test_profiles_require_exact_guest_renderers(self) -> None:
        self.assertEqual(renderer_for_profile("headless"), "software")
        self.assertEqual(renderer_for_profile("virgl-headless"), "virgl")
        self.assertEqual(renderer_for_profile("virgl-interactive"), "virgl")
        self.assertEqual(renderer_for_profile("venus-interactive"), "venus")
        with self.assertRaisesRegex(ValueError, "unsupported"):
            renderer_for_profile("interactive")

    def test_fault_matrix_and_input_samples_are_single_sourced(self) -> None:
        self.assertEqual(BENCHMARK_FAULTS, frozenset({
            "modeset", "client-crash", "vt-switch", "weston-restart", "input-hotplug",
        }))
        self.assertEqual(INPUT_SAMPLES, 10)
        self.assertEqual(BENCHMARK_INPUT_SAMPLES, INPUT_SAMPLES)

    def test_list_faults_prints_the_fault_matrix_as_json(self) -> None:
        completed = subprocess.run(
            [sys.executable, "-m", "tools.qemu_runner.graphics_benchmark", "--list-faults"],
            cwd=REPO_ROOT,
            check=True,
            capture_output=True,
            text=True,
        )
        self.assertEqual(set(json.loads(completed.stdout)), set(BENCHMARK_FAULTS))


if __name__ == "__main__":
    unittest.main()
