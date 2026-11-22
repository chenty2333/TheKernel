"""Focused tests of scoring the bounded route ledger."""
import base64
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

from app_judge import binding_fields, binding_matches, capture_frames, verdict


def records(rows, rc=0, complete=True):
    lines = ["APPROUTE 3 21", *rows]
    if complete:
        lines.append(f"END {rc}")
    return ("\n".join(lines) + "\n").encode()


def evidence(trace, *, stdout=b"served\n", rc=b"0\n"):
    return {"native.stdout": stdout, "native.stderr": b"", "native.exit": rc, "native.setup": b"",
            "route.stdout": stdout, "route.stderr": b"", "route.exit": rc, "route.setup": b"",
            "route.trace": trace}


class RouteVerdictTests(unittest.TestCase):
    def test_observed_expected_workload_route(self):
        observed = evidence(records(["START 21", "CALL 21 290 3 0 0 0"]))
        self.assertEqual(verdict(observed, b"served\n", {"eventfd2": ["eventfd2"]})[0], "agree")

    def test_completed_output_without_route_is_unresolved(self):
        for rows in (["CALL 21 290 3 0 0 0"], ["START 21", "CALL 23 290 3 0 0 0"],
                     ["START 21", "CALL 21 290 -38 0 0 0"]):
            with self.subTest(rows=rows):
                self.assertEqual(verdict(evidence(records(rows)), b"served\n",
                                         {"eventfd2": ["eventfd2"]})[0], "unresolved")

    def test_interpreter_startup_route_does_not_count_as_body(self):
        trace = records(["CALL 21 290 3 0 0 0", "START 21"])
        self.assertEqual(verdict(evidence(trace), b"served\n",
                                 {"eventfd2": ["eventfd2"]})[0], "unresolved")

    def test_trace_helper_preserves_native_uncaught_exception_bytes(self):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            workload = root / "workload.py"
            workload.write_text("def handoff_queue():\n    raise OSError(38, 'Function not implemented')\n"
                                "handoff_queue()\n")
            shim = root / "trace_shim.py"
            text = Path(__file__).with_name("app_trace_start.py").read_text()
            shim.write_text(text.replace('"/opt/round4-app-judge/workload.py"', repr(str(workload)), 1))
            native, replay = (subprocess.run((sys.executable, "-IB", str(program), "handoff-queue"),
                                             capture_output=True, check=False)
                              for program in (workload, shim))
            self.assertEqual(native.returncode, 1)
            self.assertIn(b"Function not implemented", native.stderr)
            self.assertEqual((replay.returncode, replay.stdout, replay.stderr),
                             (native.returncode, native.stdout, native.stderr))

    def test_attempt_markers_bind_console_order_and_nonce(self):
        subject = ("x012", "001")
        binding = {"slot": subject[0], "attempt": subject[1], "nonce": "a" * 32}
        token = " ".join(binding_fields(binding, subject)).encode()
        start, end = (b"APPJC_SUBJECT_" + word + b" " + token + b"\n" for word in (b"BEGIN", b"END"))
        frame = b"APPJC_PYTHON 3.14.0\nAPPJC_COMPLETE\n"
        self.assertTrue(binding_matches(start + frame + end, binding))
        self.assertFalse(binding_matches(frame + start + end, binding))
        self.assertFalse(binding_matches(start + frame + end.replace(b"a", b"b"), binding))
        self.assertFalse(binding_matches(start + frame + end, None))
        with self.assertRaises(ValueError):
            binding_fields(binding, ("other-slot", "001"))

    def test_trace_failure_is_not_an_app_difference(self):
        rows = ["START 21", "CALL 21 290 -38 0 0 0"]
        handlers = {"eventfd2": ["eventfd2"]}
        for complete, expected in ((False, "unresolved"), (True, "differ")):
            observed = evidence(records(rows, rc=1, complete=complete), stdout=b"", rc=b"1\n")
            self.assertEqual(verdict(observed, b"served\n", handlers)[0], expected)

    def test_mismatch_requires_matching_stderr_in_both_runs(self):
        trace = records(["START 21", "CALL 21 290 -38 0 0 0"], rc=1)
        observed = evidence(trace, stdout=b"", rc=b"1\n")
        observed["native.stderr"] = b"native application error\n"
        observed["route.stderr"] = b"traced application error\n"
        self.assertEqual(verdict(observed, b"served\n", {"eventfd2": ["eventfd2"]})[0], "unresolved")

    def test_pipe_pair_requires_unequal_duplicate(self):
        handlers = {"pipe2": ["pipe2"], "dup3": ["dup2:unequal", "dup3"]}
        for old, expected in ((1, "unresolved"), (3, "agree")):
            observed = evidence(records(["START 21", "CALL 21 293 0 0 0 0",
                                         f"CALL 22 33 1 {old} 1 0"]))
            self.assertEqual(verdict(observed, b"served\n", handlers)[0], expected)

    def test_only_deployment_symlink_read_counts(self):
        handlers = {"readlinkat": ["readlink", "readlinkat"]}
        for deployment, expected in ((0, "unresolved"), (1, "agree")):
            observed = evidence(records(["START 21", f"CALL 21 89 15 0 0 {deployment}"]),
                                stdout=b"releases/stable\n")
            self.assertEqual(verdict(observed, b"releases/stable\n", handlers)[0], expected)

    def test_app_printed_observer_ledger_cannot_count(self):
        pretend = records(["START 21", "CALL 21 290 3 0 0 0"])
        observed = evidence(b"", stdout=pretend)
        self.assertEqual(verdict(observed, pretend, {"eventfd2": ["eventfd2"]})[0], "unresolved")

    def test_incomplete_or_duplicate_console_record_is_not_admitted(self):
        observed = evidence(records(["START 21", "CALL 21 290 3 0 0 0"]))
        lines = [b"APPJC_PYTHON 3.14.0"]
        for field, raw in observed.items():
            encoded = raw.rstrip(b"\n") if field.endswith(".exit") else b"b64:" + base64.b64encode(raw)
            lines.append(b"APPJC test " + field.encode() + b" " + encoded)
        ends = [b"APPJC_END test", b"APPJC_COMPLETE"]
        def parse(parts):
            return capture_frames(b"\n".join(parts) + b"\n", {"test"}, "3.14.0")
        result, identified, complete = parse(lines + ends)
        self.assertTrue(identified and complete)
        self.assertEqual(result["test"], observed)
        self.assertFalse(parse(lines[:-1] + ends)[2])
        self.assertFalse(parse(lines + [lines[-1]] + ends)[2])


if __name__ == "__main__":
    unittest.main()
