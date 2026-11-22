"""Ordinary adjudication orchestration tests without guests or model state."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

from evaluate_attempt import (
    ACCEPTED, Evaluation, attempt_path, decide, load, record, require_candidate_build,
)


INVENTORY = {"ltp": {"ltp-case": ["pipe2"]}, "apps": {"app-case": ["readlinkat"]}}
PRIMARY = {"ltp": {"ltp-case": "differ"}, "apps": {"app-case": "unresolved"}}


class IsolatedCliTests(unittest.TestCase):
    def test_exact_study_interpreter_can_load_evaluator(self):
        import subprocess, sys
        from pathlib import Path
        subprocess.run([sys.executable, "-IB", str(Path(__file__).with_name("evaluate_attempt.py")), "--help"],
                       stdout=subprocess.DEVNULL, check=True)


class EvaluateAttemptTests(unittest.TestCase):
    def test_only_opaque_slot_and_positive_version(self):
        self.assertEqual(attempt_path(Path("/blind"), "slot-f57", "003"),
                         Path("/blind/slot-f57/attempts/003"))
        for slot, attempt in (("../official", "001"), ("_assignment", "001"), ("slot", "000"),
                              ("a/b", "001"), ("slot", "002/..")):
            with self.subTest(slot=slot, attempt=attempt), self.assertRaises(ValueError):
                attempt_path(Path("/blind"), slot, attempt)

    def test_formal_pair_requires_exact_sealed_guarded_build(self):
        with TemporaryDirectory() as work:
            cache = Path(work) / "cache"
            build = cache / "candidate-build/opaque/001"
            build.mkdir(parents=True)
            attempt = Path(work) / "study/opaque/attempts/001"
            manifest = attempt / "candidate-build"
            manifest.mkdir(parents=True)
            pair = {"kernel": str(build / "kernel-x86_64"),
                    "esp": str(build / "kernel-x86_64-drive.esp")}
            for path in map(Path, pair.values()):
                path.touch(mode=0o400)
            record(manifest / "build-result.json", {
                "slot": "opaque", "attempt": "001", "status": "ready", "artifact_inputs": pair,
            })
            (manifest / ".accepted").write_bytes(ACCEPTED)
            status = manifest / "guard.exit"
            status.write_bytes(b"0\n")
            require_candidate_build(cache, attempt, "opaque", "001", pair)
            wrong = {**pair, "esp": str(cache / "other-esp")}
            with self.assertRaisesRegex(ValueError, "exact accepted"):
                require_candidate_build(cache, attempt, "opaque", "001", wrong)
            status.write_bytes(b"75\n")
            with self.assertRaisesRegex(ValueError, "exact accepted"):
                require_candidate_build(cache, attempt, "opaque", "001", pair)

    def test_unavailable_independent_does_not_change_primary(self):
        cases, disposition = decide(PRIMARY, None, None, INVENTORY)
        self.assertEqual(cases, PRIMARY)
        self.assertEqual(disposition["status"], "evaluated")
        self.assertEqual(disposition["independent"], "unavailable")

    def test_bad_primary_never_inferred_candidate_failure(self):
        cases, disposition = decide({"ltp": PRIMARY["ltp"]}, 128, {"test": "agree"}, INVENTORY)
        self.assertIsNone(cases)
        self.assertEqual(disposition["status"], "unresolved")
        self.assertEqual(disposition["independent"], "captured")

    def test_secondary_keeps_own_case_stratum(self):
        spec = {"some-spec": "differ"}
        cases, disposition = decide(PRIMARY, 128, spec, INVENTORY)
        self.assertEqual(cases, {**PRIMARY, "spec": spec})
        self.assertEqual(disposition["status"], "evaluated")

    def test_failed_primary_still_runs_independent_and_never_selects_attempt(self):
        with TemporaryDirectory() as parent:
            out = Path(parent) / "evaluation"
            evaluator = Evaluation(out, {"kernel": "/some/kernel", "esp": "/some/esp"},
                                   "opaque", "001", True, False, "random")
            with (patch("evaluate_attempt.load", return_value=INVENTORY),
                  patch.object(evaluator, "ltp", side_effect=RuntimeError("invalid capture")),
                  patch.object(evaluator, "apps", return_value=PRIMARY["apps"]),
                  patch.object(evaluator, "independent", return_value=128) as separate,
                  patch.object(evaluator, "spec") as spec):
                self.assertEqual(evaluator.execute(), 1)
                separate.assert_called_once()
                spec.assert_not_called()
            self.assertEqual(load(out / "attempt.json")["status"], "unresolved")
            self.assertEqual(load(out / "attempt.json")["independent"], "captured")
            self.assertFalse((out / "cases.json").exists())
            self.assertFalse((out / "accepted-attempt.json").exists())


if __name__ == "__main__":
    unittest.main()
