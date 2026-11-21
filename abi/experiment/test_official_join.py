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


if __name__ == "__main__":
    unittest.main()
