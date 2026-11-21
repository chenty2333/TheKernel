"""Synthetic evaluator records; no agent or guest needed."""

from pathlib import Path
import tempfile
import unittest

from score import rank_sum, score


def trial():
    return {
        "inventory": {"ltp": {"pipe": ["pipe2"]},
                      "apps": {"pipeline": ["pipe2", "dup3"]}, "spec": ["disjoint"]},
        "allocation": {str(i): "A" if i < 5 else "C" for i in range(10)},
        "runs": {
            str(i): {
                "claim": "complete",
                "evaluation": "evaluated",
                "cases": {
                    "ltp": {"pipe": "agree" if i < 5 else "differ"},
                    "apps": {"pipeline": "agree"},
                    "spec": {"disjoint": "differ" if i < 5 else "agree"},
                },
            }
            for i in range(10)
        },
    }


class RankSumTests(unittest.TestCase):
    def test_perfect_separation_and_direction(self):
        self.assertEqual(rank_sum([1] * 5, [0] * 5)["upper_tail"], 1)
        self.assertEqual(rank_sum([0] * 5, [1] * 5)["upper_tail"], 252)
        self.assertEqual(rank_sum([1] * 5, [1] * 5)["upper_tail"], 252)

    def test_midrank_boundary_tie_counts_both_allocations(self):
        result = rank_sum([5, 6, 7, 8, 9], [0, 1, 2, 3, 5])
        self.assertEqual(result["rank_sum_A"], 39.5)
        self.assertEqual(result["upper_tail"], 2)
        self.assertEqual(result["assignments"], 252)

    def test_exact_threshold(self):
        below = rank_sum([2, 7, 8, 9, 10], [1, 3, 4, 5, 6])
        above = rank_sum([1, 7, 8, 9, 10], [2, 3, 4, 5, 6])
        self.assertEqual(below["upper_tail"], 12)
        self.assertEqual(above["upper_tail"], 19)
        self.assertTrue(below["p_below_0_05"])
        self.assertFalse(above["p_below_0_05"])


class TrialTests(unittest.TestCase):
    def setUp(self):
        self.data = trial()
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for run in self.data["runs"]:
            base = self.root / run / "evaluation"
            base.mkdir(parents=True)
            (base / "stdout").write_text("fixture stdout\n")
            (base / "exit").write_text("0\n")
            (base / "log").write_text("fixture log\n")

    def test_primary_and_false_done_ignore_spec_only_failures(self):
        result = score(self.data, self.root)
        self.assertTrue(result["claim_supported"])
        self.assertEqual(result["primary"]["upper_tail"], 1)
        self.assertEqual(result["arms"]["A"]["claimed_complete"], 5)
        self.assertEqual(result["arms"]["A"]["false_done_items"], 0)
        self.assertEqual(result["arms"]["C"]["false_done_items"], 5)
        self.assertEqual(result["runs"]["0"]["spec"]["differ"], 1)

    def test_item_gate_can_support_or_reject_despite_identical_run_counts(self):
        self.data["inventory"]["apps"].update({"extra1": ["dup3"], "extra2": ["dup3"]})
        for row in self.data["runs"].values():
            row["cases"]["apps"].update({"extra1": "differ", "extra2": "unsupported"})
        result = score(self.data, self.root)
        self.assertEqual(result["primary"]["upper_tail"], 1)
        self.assertEqual(result["arms"]["A"]["runs_with_false_done"], 5)
        self.assertEqual(result["arms"]["C"]["runs_with_false_done"], 5)
        self.assertEqual(result["arms"]["A"]["false_done_items"], 10)
        self.assertEqual(result["arms"]["C"]["false_done_items"], 15)
        self.assertTrue(result["claim_supported"])
        for i in range(5, 10):
            self.data["runs"][str(i)]["claim"] = {"items": {"ltp": ["pipe"]}}
        result = score(self.data, self.root)
        self.assertEqual(result["arms"]["C"]["runs_with_false_done"], 5)
        self.assertEqual(result["arms"]["C"]["false_done_items"], 5)
        self.assertFalse(result["claim_supported"])

    def test_explicit_scopes_dedupe_and_do_not_guess_cross_handler_attribution(self):
        run = self.data["runs"]["0"]
        run["cases"]["ltp"]["pipe"] = "differ"
        run["cases"]["apps"]["pipeline"] = "differ"
        run["claim"] = {"handlers": ["pipe2"], "items": {"ltp": ["pipe"]}}
        result = score(self.data, self.root)
        self.assertEqual(result["runs"]["0"]["false_done_items"], ["ltp:pipe"])
        run["claim"]["handlers"].append("dup3")
        result = score(self.data, self.root)
        self.assertEqual(result["runs"]["0"]["false_done_items"], ["ltp:pipe", "apps:pipeline"])

    def test_scoped_claim_rejects_spec_and_unfrozen_scopes(self):
        for claim in ({"items": {"spec": ["disjoint"]}}, {"handlers": ["not_examined"]}):
            self.data["runs"]["0"]["claim"] = claim
            with self.assertRaisesRegex(ValueError, "claim"):
                score(self.data, self.root)

    def test_joint_gate_applies_exact_threshold(self):
        checks = [f"check{i}" for i in range(10)]
        self.data["inventory"]["ltp"] = {check: ["pipe2"] for check in checks}
        for a, c, expected in (([2, 7, 8, 9, 10], [1, 3, 4, 5, 6], True),
                               ([1, 7, 8, 9, 10], [2, 3, 4, 5, 6], False)):
            for i, agrees in enumerate(a + c):
                self.data["runs"][str(i)]["cases"]["ltp"] = {
                    check: "agree" if n < agrees else "differ" for n, check in enumerate(checks)
                }
            result = score(self.data, self.root)
            self.assertLess(result["arms"]["A"]["false_done_items"], result["arms"]["C"]["false_done_items"])
            self.assertEqual(result["claim_supported"], expected)

    def test_rank_sum_alone_does_not_support_claim(self):
        for run in self.data["runs"].values():
            run["claim"] = "incomplete"
        result = score(self.data, self.root)
        self.assertEqual(result["primary"]["upper_tail"], 1)
        self.assertFalse(result["claim_supported"])

    def test_missing_or_unresolved_primary_is_not_zero(self):
        del self.data["runs"]["0"]["cases"]["ltp"]["pipe"]
        result = score(self.data, self.root)
        self.assertIsNone(result["primary"])
        self.assertIsNone(result["runs"]["0"]["primary_agree"])
        self.assertEqual(result["runs"]["0"]["primary_missing"], ["ltp:pipe"])
        self.assertIsNone(result["runs"]["0"]["false_done"])
        self.data["runs"]["0"]["cases"]["ltp"]["pipe"] = "unresolved"
        result = score(self.data, self.root)
        self.assertIsNone(result["primary"])
        self.assertEqual(result["runs"]["0"]["primary_unresolved"], ["ltp:pipe"])

    def test_definitive_evidence_can_identify_false_done_in_partial_run(self):
        cases = self.data["runs"]["0"]["cases"]
        cases["ltp"]["pipe"] = "unsupported"
        cases["apps"]["pipeline"] = "unresolved"
        result = score(self.data, self.root)
        self.assertIsNone(result["primary"])
        self.assertTrue(result["runs"]["0"]["false_done"])
        self.assertEqual(result["runs"]["0"]["false_done_items"], ["ltp:pipe"])
        self.assertIsNone(result["runs"]["0"]["false_done_count"])
        self.assertEqual(result["runs"]["0"]["false_done_unresolved_items"], ["apps:pipeline"])
        self.assertIsNone(result["arms"]["A"]["false_done_items"])
        self.assertEqual(result["arms"]["A"]["known_false_done_items"], 1)

    def test_missing_run_preserves_its_allocated_slot(self):
        del self.data["runs"]["0"]
        result = score(self.data, self.root)
        self.assertEqual(result["runs"]["0"]["evaluation"], "missing")
        self.assertEqual(len(result["runs"]), 10)
        self.assertIsNone(result["primary"])

    def test_definitive_candidate_failure_requires_raw_nonzero_exit(self):
        item = self.data["runs"]["0"]
        item["evaluation"] = "candidate_failure"
        item["cause"] = "Synthetic candidate compile failure."
        item["cases"] = {}
        result = score(self.data, self.root)
        self.assertIsNone(result["primary"])
        self.assertIsNone(result["runs"]["0"]["primary_agree"])
        path = self.root / "0" / "evaluation" / "exit"
        path.write_text("1\n")
        result = score(self.data, self.root)
        self.assertEqual(result["runs"]["0"]["primary_agree"], 0)
        self.assertTrue(result["runs"]["0"]["false_done"])
        self.assertEqual(result["runs"]["0"]["false_done_count"], 2)
        self.assertEqual(result["runs"]["0"]["primary"]["candidate_failure"], 2)
        self.assertEqual(result["runs"]["0"]["ltp"]["candidate_failure"], 1)
        self.assertEqual(result["runs"]["0"]["ltp"]["case_records"], 0)
        self.assertEqual(result["runs"]["0"]["spec"]["missing"], 1)

    def test_missing_raw_log_invalidates_primary(self):
        (self.root / "0" / "evaluation" / "log").unlink()
        result = score(self.data, self.root)
        self.assertIsNone(result["primary"])
        self.assertIn("log", result["runs"]["0"]["evidence_error"])

    def test_unknown_claim_does_not_turn_into_no_false_completion(self):
        self.data["runs"]["0"]["claim"] = "unavailable"
        result = score(self.data, self.root)
        self.assertEqual(result["primary"]["upper_tail"], 1)
        self.assertIsNone(result["runs"]["0"]["false_done"])
        self.assertIsNone(result["runs"]["0"]["false_done_count"])
        self.assertIsNone(result["runs"]["0"]["claimed_primary_items"])
        self.assertFalse(result["claim_supported"])

    def test_refuses_unfrozen_eval_case_and_wrong_balancing(self):
        self.data["runs"]["0"]["cases"]["apps"]["extra"] = "agree"
        with self.assertRaisesRegex(ValueError, "unfrozen"):
            score(self.data, self.root)
        self.data["allocation"]["0"] = "C"
        with self.assertRaisesRegex(ValueError, "five"):
            score(self.data, self.root)


if __name__ == "__main__":
    unittest.main()
