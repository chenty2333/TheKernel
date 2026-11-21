"""Pure input admission regressions; this module launches no sandbox or guest."""

import importlib.util
import io
import json
from pathlib import Path
import struct
import sys
import tempfile
import unittest


spec = importlib.util.spec_from_file_location("trial_sealed_worker", Path(__file__).with_name("worker.py"))
worker = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = worker
spec.loader.exec_module(worker)


class WorkerTests(unittest.TestCase):
    def test_guard_discards_even_fully_formed_subject_output(self):
        observation = worker.result_frame(75, b"subject already wrote this")
        self.assertEqual(worker.admitted_guard_result(0, observation, b""), (75, b"subject already wrote this"))
        for status, diagnostics in ((75, b""), (1, b"deferred: OS/12 is active\n")):
            with self.subTest(adapter_status=status), self.assertRaises(worker.TimingRejected):
                worker.admitted_guard_result(status, observation, diagnostics)
        with self.assertRaisesRegex(worker.WorkerError, "trusted worker chain failed"):
            worker.admitted_guard_result(125, observation, b"worker failed")

    def test_subject_status_does_not_control_adapter_status(self):
        output = b"exit=0\n\x00\xffraw subject output"
        for status in (0, 1, 75, 125, 255):
            with self.subTest(status=status):
                frame = worker.result_frame(status, output)
                self.assertEqual(frame, f"exit={status}\n".encode("ascii") + output)
                self.assertEqual(worker.parse_result(frame), (status, output))
        for frame in (b"", b"exit=0", b"exit=00\n", b"exit=+1\n", b"exit=-1\n",
                      b"exit=256\n", b"\nexit=0\n", b"exit=0\n" + b"x" * (worker.OUTPUT + 1)):
            with self.subTest(prefix=frame[:12], size=len(frame)), self.assertRaises(worker.WorkerError):
                worker.parse_result(frame)

    def test_input_is_one_bounded_action_and_preserves_source_bytes(self):
        source = "/* comment */\nint main(void) { return 0; }"
        payload = (json.dumps({"action": "linux", "body": source}) + "\n").encode()
        self.assertEqual(worker.request(io.BytesIO(payload)), ("linux", source.encode()))
        for bad in (
            payload + b"{}\n",
            payload.rstrip(b"\n"),
            b'{"action":"shell","action":"linux","body":"a"}\n',
            b'{"action":"shell","body":"a","cwd":"/home"}\n',
            b'{"action":"shell","body":"\\u0000"}\n',
            b'{"action":"shell","body":"' + b"a" * (worker.INPUT + 1) + b'"}\n',
        ):
            with self.subTest(encoded_bytes=len(bad)), self.assertRaises(worker.WorkerError):
                worker.request(io.BytesIO(bad))

    def test_full_build_is_named_and_subject_body_is_not_a_command(self):
        def request(action, body):
            frame = json.dumps({"action": action, "body": body}).encode() + b"\n"
            return worker.request(io.BytesIO(frame))

        self.assertEqual(request("build", ""), ("build", b""))
        for action, body in (("build", " "), ("build", "cargo build"), ("build", []),
                             ("shell", ""), ("linux", ""), (["build"], "")):
            with self.subTest(action=action, body=body), self.assertRaises(worker.WorkerError):
                request(action, body)
        self.assertEqual(worker.ACTION_BUDGETS["build"], worker.Budget(900, 600, 930))
        for action in ("shell", "linux"):
            self.assertEqual(worker.ACTION_BUDGETS[action], worker.Budget(90, 105, 105))

    def test_broker_admits_only_a_bounded_static_x86_64_elf_header(self):
        payload = bytearray(120)
        payload[:7] = b"\x7fELF\x02\x01\x01"
        struct.pack_into("<HH", payload, 16, 2, 62)
        struct.pack_into("<Q", payload, 32, 64)
        struct.pack_into("<HH", payload, 54, 56, 1)
        struct.pack_into("<I", payload, 64, 1)  # PT_LOAD
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "probe"
            path.write_bytes(payload)
            self.assertEqual(worker.admitted_elf(path), bytes(payload))
            struct.pack_into("<I", payload, 64, 3)  # PT_INTERP
            path.write_bytes(payload)
            with self.assertRaisesRegex(worker.WorkerError, "without PT_INTERP"):
                worker.admitted_elf(path)
            struct.pack_into("<H", payload, 18, 183)  # AArch64
            path.write_bytes(payload)
            with self.assertRaisesRegex(worker.WorkerError, "x86-64"):
                worker.admitted_elf(path)


if __name__ == "__main__":
    unittest.main()
