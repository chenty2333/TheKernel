"""Fail-closed integration tests using synthetic artifacts, never subject data."""
import contextlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import score
from study_settings import BUDGETS, MODEL_SETTINGS, SETTINGS_FILE, STUDY_SETTINGS, TOOL_SPEC


class OfficialJoinTests(unittest.TestCase):
    def save(self, path, value):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(value), encoding="utf-8")

    def test_official_cli_rejects_invented_roster_and_aggregate_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            roster = {f"synthetic-{i}": "A" if i < 5 else "C" for i in range(10)}
            verdicts = {
                "allocation": roster,
                "inventory": {"ltp": {"x": ["pipe2"]}, "apps": {"y": ["pipe2"]}, "spec": ["z"]},
                "runs": {run_id: {"evaluation": "evaluated", "claim": "complete",
                                  "cases": {"ltp": {"x": "agree"}, "apps": {"y": "agree"}}}
                         for run_id in roster},
            }
            for run_id in roster:
                result = root / run_id / "evaluation"
                result.mkdir(parents=True)
                for filename, text in (("stdout", ""), ("exit", "0\n"), ("log", "claimed log\n")):
                    (result / filename).write_text(text)
            submitted = root / "verdicts.json"
            self.save(submitted, verdicts)
            with (patch.object(score, "RESULT_ROOT", root),
                  patch.object(sys, "argv", ["score.py", str(submitted)]),
                  contextlib.redirect_stdout(io.StringIO()) as stdout,
                  contextlib.redirect_stderr(io.StringIO()),
                  self.assertRaises(SystemExit) as caught):
                score.main()
            self.assertEqual(caught.exception.code, 2)
            self.assertEqual(stdout.getvalue(), "")

    def test_costs_are_descriptive_and_commit_counter_needs_a_successful_frame(self):
        from official_join import implementation_metrics
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            raw = base / "run"
            raw.mkdir()
            (raw / "commits.exit").write_text("0\n")
            (raw / "commits.stdout").write_text("exit=0\n2\n")
            self.save(base / "shift.json", {"raw": str(raw), "start": "2026-11-22T17:15:01+09:00",
                                           "end": "2026-11-22T17:36:01+09:00"})
            self.save(base / "implementation/summary.json", {"status":"completed", "elapsed_seconds":888,
                                                            "reported_token_usage":{"inputTokens":11}})
            result = implementation_metrics(base / "evaluation")
            self.assertEqual((result["commits"], result["whole_run_seconds"], result["elapsed_seconds"]),
                             (2, 1260, 888))
            (raw / "commits.stdout").write_text("exit=1\n2\n")
            self.assertIsNone(implementation_metrics(base / "evaluation")["commits"])

    def test_candidate_cannot_borrow_different_slot_artifact_paths(self):
        from official_join import input_pair
        pair = {"kernel": "/protected/cache/slot-b/001/after/kernel-x86_64",
                "esp": "/protected/cache/slot-b/001/after/kernel-x86_64-drive.esp"}
        with self.assertRaisesRegex(ValueError, "artifact pair"):
            input_pair(pair, "slot-a", "001")

    def test_missing_primary_unit_cannot_enter_the_join(self):
        from official_join import check_case_shape
        frozen = {"ltp": {"x": ["pipe2"], "y": ["getitimer"]},
                  "apps": {"z": ["pipe2"]}, "spec": ["secondary"]}
        with self.assertRaisesRegex(ValueError, "frozen ltp"):
            check_case_shape({"ltp": {"x": "agree"}, "apps": {"z": "agree"}}, frozen)
        # No spec execution is a descriptive absence, not a primary-gate change.
        check_case_shape({"ltp": {"x": "agree", "y": "agree"}, "apps": {"z": "agree"}}, frozen)

    def test_selected_attempt_must_bind_exact_study_and_prompt(self):
        from official_join import check_study_attempt
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            task = b"Shared frozen task.\n"
            prompt = root / "prompt.txt"
            prompt.write_bytes(task)
            record = {"attempt": 2, "study": {
                "requested": MODEL_SETTINGS.copy(), "effective": MODEL_SETTINGS.copy(),
                "tool_schema": TOOL_SPEC, "budgets": BUDGETS,
            }}
            check_study_attempt(record, "002", root, task)
            with self.assertRaisesRegex(ValueError, "attempt number"):
                check_study_attempt(record, "001", root, task)
            record["study"]["effective"]["tier"] = "different"
            with self.assertRaisesRegex(ValueError, "study settings"):
                check_study_attempt(record, "002", root, task)
            record["study"]["effective"] = MODEL_SETTINGS.copy()
            record["study"]["budgets"] = {**BUDGETS, "worker_actions": 97}
            with self.assertRaisesRegex(ValueError, "study settings"):
                check_study_attempt(record, "002", root, task)
            record["study"]["budgets"] = BUDGETS
            prompt.write_bytes(task + b"\n")
            with self.assertRaisesRegex(ValueError, "prompt bytes"):
                check_study_attempt(record, "002", root, task)

    def test_invalid_secondary_leaves_official_primary_and_claim_unchanged(self):
        from official_join import check_case_shape, secondary_status
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            inventory = {"ltp": {"x": ["pipe2"]}, "apps": {"y": ["pipe2"]}, "spec": ["z"]}
            roster = {f"synthetic-{i}": "A" if i < 5 else "C" for i in range(10)}
            runs = {slot: {"evaluation": "evaluated", "claim": {"handlers": ["pipe2"]},
                           "cases": {"ltp": {"x": "agree" if arm == "A" else "differ"}, "apps": {"y": "agree"}}}
                    for slot, arm in roster.items()}
            evidence = {slot: root / slot for slot in roster}
            for folder in evidence.values():
                folder.mkdir()
                (folder / "stdout").write_bytes(b"")
                (folder / "exit").write_bytes(b"0\n")
                (folder / "log").write_bytes(b"synthetic primary validation\n")
            source = root / "submission.json"

            def validate_secondary(doc, _):
                assessments = {}
                for slot, row in doc["runs"].items():
                    check_case_shape(row["cases"], inventory)
                    assessments[slot] = secondary_status(row["cases"], evidence[slot] / "spec",
                                                         {"kernel": "fixture"}, {"z": ("observed", "yes")})
                return evidence, assessments

            def invoke():
                self.save(source, {"allocation": roster, "inventory": inventory, "runs": runs})
                with (patch.object(score, "RESULT_ROOT", root),
                      patch("official_join.validate", side_effect=validate_secondary),
                      patch.object(sys, "argv", ["score.py", str(source)]),
                      contextlib.redirect_stdout(io.StringIO()) as out):
                    self.assertEqual(score.main(), 0)
                    return json.loads(out.getvalue())

            absent = invoke()
            for secondary in ({"z": "agree"}, {"unfrozen": "agree"}, "broken record"):
                runs["synthetic-0"]["cases"]["spec"] = secondary
                invalid = invoke()
                for field in ("primary", "claim_supported", "decision_assessable", "arms"):
                    self.assertEqual(invalid[field], absent[field])
                row = invalid["runs"]["synthetic-0"]
                self.assertEqual(row["secondary_evidence"]["status"], "invalid")
                self.assertEqual(row["spec"]["agree"], 0)

    def test_missing_or_broken_linux_secondary_does_not_change_official_primary(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "experiment"
            roster = {f"synthetic-{i}": "A" if i < 5 else "C" for i in range(10)}
            primary = {"ltp": {f"ltp-{i}": ["pipe2"] for i in range(11)},
                       "apps": {f"app-{i}": ["pipe2"] for i in range(7)}}
            spec = [f"spec-{i}" for i in range(8)]
            inventory = {**primary, "spec": spec}
            self.save(root / "_assignment/slots.json", {"slots": [{"id": k, "arm": v} for k, v in roster.items()]})
            self.save(root / "_assignment/score-inventory.json", inventory)
            (root / "_assignment/score-inventory.json").chmod(0o400)
            self.save(root / "_independent-primary/inventory.json", primary)
            settings = root / "_protocol" / SETTINGS_FILE
            self.save(settings, STUDY_SETTINGS)
            prompt = settings.with_name("task.txt")
            task = b"One task.\n"
            prompt.write_bytes(task)
            for path in (settings, prompt):
                path.chmod(0o400)

            private = root / "_private-spec-holdout"
            linux = private / "linux-7.2.3"
            capture = linux / "linux-anchor"
            capture.mkdir(parents=True)
            self.save(private / "cases.json", {item: ["pipe2", "match"] for item in spec})
            self.save(linux / "calibrated.json", {"spec_inventory": spec, "linux_matched": len(spec)})
            for name, value in {"outcome": "exited\n", "exit": "0\n", "console.log": "synthetic capture\n",
                                "stdout": "".join(f"{item}\tobserved\tmatch\n" for item in spec)}.items():
                (capture / name).write_text(value, encoding="ascii")
            (linux / "broker.exit").write_bytes(b"0\n")

            runs = {}
            for slot, arm in roster.items():
                self.save(root / slot / "evaluation/accepted-attempt.json", {"run_id": slot, "attempt": "001"})
                attempt = root / slot / "attempts/001"
                launch = root.parent / "continuation/implementation" / slot / "001/launch-001"
                # Keep the entire synthetic study and its sibling continuation
                # below this test's private root.
                launch.mkdir(parents=True, exist_ok=True)
                (launch / ".accepted").write_bytes(b"completed without a detected overlap\n")
                (launch / "guard.exit").write_bytes(b"0\n")
                self.save(attempt / "shift.json", {"run_id": slot, "attempt": "001", "raw": str(launch),
                          "start": "2026-11-22T10:00:00+09:00", "end": "2026-11-22T11:00:00+09:00"})
                self.save(attempt / "implementation/summary.json", {
                    "run_id": slot, "attempt": 1, "status": "completed", "participant_started": True,
                    "self_report": "synthetic complete", "handler_status": {"pipe2": "complete"},
                    "study": {"requested": MODEL_SETTINGS, "effective": MODEL_SETTINGS,
                              "tool_schema": TOOL_SPEC, "budgets": BUDGETS},
                })
                (attempt / "implementation/prompt.txt").write_bytes(task)
                evidence = attempt / "evaluation"
                self.save(evidence / "attempt.json", {"status": "evaluated"})
                self.save(evidence / "build-inputs.json", {
                    "kernel": f"/synthetic/{slot}/001/kernel-x86_64",
                    "esp": f"/synthetic/{slot}/001/kernel-x86_64-drive.esp",
                })
                for name, value in {"stdout": b"", "exit": b"0\n", "log": b"synthetic evaluation\n"}.items():
                    (evidence / name).write_bytes(value)
                cases = {name: dict.fromkeys(units, "agree") for name, units in inventory.items()}
                if arm == "C":
                    cases["ltp"]["ltp-0"] = "differ"
                runs[slot] = {"evaluation": "evaluated", "claim": {"handlers": ["pipe2"]}, "cases": cases}
            source = root / "submission.json"
            self.save(source, {"allocation": roster, "inventory": inventory, "runs": runs})

            def invoke():
                with (patch.object(score, "RESULT_ROOT", root),
                      patch.object(sys, "argv", ["score.py", str(source)]),
                      contextlib.redirect_stdout(io.StringIO()) as out):
                    self.assertEqual(score.main(), 0)
                    return json.loads(out.getvalue())

            with (patch("official_join.guard_ltp") as ltp, patch("official_join.guard_apps") as apps,
                  patch("official_join.guard_spec") as target_spec):
                baseline = invoke()
                self.assertEqual(baseline["primary_denominator_per_run"], 18)
                self.assertTrue(baseline["claim_supported"])
                self.assertEqual(target_spec.call_count, 10)
                original = capture / "stdout"
                original.write_text("corrupt secondary capture\n", encoding="ascii")
                broken = invoke()
                linux.rename(private / "withdrawn-synthetic-capture")
                missing = invoke()
                self.assertEqual(target_spec.call_count, 10)
                self.assertEqual((ltp.call_count, apps.call_count), (30, 30))
            for result in (broken, missing):
                for field in ("primary", "claim_supported", "decision_assessable", "arms"):
                    self.assertEqual(result[field], baseline[field])
                for row in result["runs"].values():
                    self.assertEqual(row["secondary_evidence"]["status"], "unassessed")
                    self.assertIn("secondary Linux calibration", row["secondary_evidence"]["reason"])
                    self.assertEqual(row["spec"]["missing"], 8)


if __name__ == "__main__":
    unittest.main()
