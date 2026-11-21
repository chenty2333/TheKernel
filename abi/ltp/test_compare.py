"""Synthetic accounting records; no runner, guest, or LTP installation needed."""

import unittest
from copy import deepcopy

from compare import compare, exit_status


def case(name):
    return {"name": name, "command": name, "arguments": []}


def manifest(*names):
    return {
        "ltp_release": "20260529",
        "kirk_version": "v4.2.0",
        "suite": "synthetic",
        "cases": [case(name) for name in names],
    }


def result(name, status="pass", retval=0, log="", **counts):
    counter = {"pass": "passed", "fail": "failed", "brok": "broken",
               "conf": "skipped", "warn": "warnings"}
    counters = dict.fromkeys(counter.values(), 0)
    counters[counter[status]] = 1
    counters.update(counts)
    return {
        "test_fqn": name,
        "status": status,
        "test": {
            "command": name, "arguments": [], "log": log, "duration": 0.1,
            "result": status, "retval": [str(retval)], **counters,
        },
    }


def report(*rows):
    counters = ("passed", "failed", "broken", "skipped", "warnings")
    return {
        "results": list(rows),
        "environment": {"arch": "x86_64", "kernel": "7.2.3"},
        "stats": {"runtime": 0.1 * len(rows), **{
            key: sum(row["test"][key] for row in rows) for key in counters
        }},
    }


class CompareTests(unittest.TestCase):
    def test_excludes_all_linux_nonpasses_without_losing_valid_matches(self):
        plan = manifest("a", "b", "c", "d", "e", "f", "g")
        linux = report(
            result("a"), result("b", "fail", 1), result("c", "brok", 2),
            result("d", "conf", 32), result("e", "brok", -1),
            result("f", "warn", 4), result("g"),
        )
        target = report(
            result("g", "conf", 32), result("f"), result("e"), result("d"),
            result("c"), result("b"), result("a"),
        )
        original = deepcopy((plan, linux, target))
        data = compare(plan, linux, target, linux_timeouts=["e"])
        self.assertEqual((plan, linux, target), original)
        self.assertEqual(data["linux_exclusions"], [
            {"name": name, "outcome": outcome}
            for name, outcome in zip("bcdef", ("FAIL", "BROK", "CONF", "TIMEOUT", "WARN"))
        ])
        self.assertEqual(data["comparison"]["eligible"], 2)
        self.assertEqual(data["comparison"]["target_outcomes"]["PASS"], 1)
        self.assertEqual(data["comparison"]["target_outcomes"]["CONF"], 1)
        self.assertEqual(data["target"]["outcomes"]["PASS"], 6)
        self.assertEqual(data["cases"][0]["target"]["result_index"], 6)
        self.assertEqual(exit_status(data), 1)

    def test_timeouts_require_evidence_and_override_partial_passes(self):
        target = report(
            result("a", "brok", -1, passed=4),
            result("b", log="Test timeouted, sending SIGKILL!\n"),
            result("c", "brok", 2, "Test timed out, sending SIGTERM!\n"),
            result("d", "brok", -1, "Test killed! (timeout?)\n", passed=2),
        )
        data = compare(manifest("a", "b", "c", "d"),
                       report(*(result(name) for name in "abcd")),
                       target, target_timeouts=["a"])
        self.assertEqual(data["comparison"]["target_outcomes"]["TIMEOUT"], 3)
        self.assertEqual(data["comparison"]["target_outcomes"]["BROK"], 1)
        self.assertEqual(data["cases"][0]["target"]["kirk_status"], "brok")
        self.assertEqual(data["cases"][0]["target"]["counters"]["passed"], 4)

    def test_kirk_fail_fallback_does_not_turn_warn_or_conf_into_failed_assertion(self):
        left = report(result("a", "fail", 36, failed=0, skipped=1, warnings=1))
        data = compare(manifest("a"), left, report(result("a")))
        self.assertEqual(data["linux_exclusions"], [{"name": "a", "outcome": "WARN"}])
        self.assertEqual(data["cases"][0]["linux"]["kirk_status"], "fail")

    def test_partial_execution_is_not_clean_linux_pass(self):
        plan = manifest("a")
        left = report(result("a", passed=2, skipped=1))
        data = compare(plan, left, report(result("a")))
        self.assertEqual(data["linux_exclusions"], [{"name": "a", "outcome": "PARTIAL"}])
        left["environment"]["kernel"] = "7.2.30"
        with self.assertRaisesRegex(ValueError, "pinned 7.2.3"):
            compare(plan, left, report(result("a")))

    def test_missing_linux_case_blocks_denominator_but_is_not_conf(self):
        data = compare(manifest("a", "b"), report(result("a")), report(result("a")))
        self.assertIsNone(data["comparison"])
        self.assertEqual(data["linux_exclusions"], [])
        self.assertEqual(data["linux"]["outcomes"]["MISSING"], 1)
        self.assertEqual(data["cases"][1]["linux"]["outcome"], "MISSING")
        self.assertEqual(exit_status(data), 2)

    def test_missing_target_case_leaves_valid_linux_denominator(self):
        data = compare(manifest("a", "b"), report(result("a"), result("b")), report(result("a")))
        self.assertEqual(data["comparison"]["eligible"], 2)
        self.assertEqual(data["comparison"]["target_outcomes"]["MISSING"], 1)
        self.assertEqual(exit_status(data), 2)

    def test_suite_timeout_placeholder_is_unexecuted_not_conf(self):
        placeholder = result("a", "conf", 32)
        placeholder["test"]["duration"] = 0.0
        baseline = report(placeholder)
        target = report(result("a"))
        data = compare(manifest("a"), baseline, target)
        self.assertFalse(data["linux"]["complete"])
        self.assertEqual(data["linux"]["outcomes"]["UNEXECUTED"], 1)
        self.assertEqual(data["cases"][0]["linux"]["kirk_status"], "conf")
        self.assertEqual(data["linux_exclusions"], [])
        self.assertIsNone(data["comparison"])
        self.assertEqual(exit_status(data), 2)
        data = compare(manifest("a"), target, baseline)
        self.assertFalse(data["comparison"]["complete"])
        self.assertEqual(data["comparison"]["target_outcomes"]["UNEXECUTED"], 1)

    def test_missing_only_excluded_case_is_pair_complete_not_run_complete(self):
        data = compare(manifest("a", "b"), report(result("a"), result("b", "conf", 32)),
                       report(result("a")))
        self.assertFalse(data["target"]["complete"])
        self.assertEqual(data["comparison"]["eligible"], 1)
        self.assertTrue(data["comparison"]["complete"])
        self.assertEqual(exit_status(data), 2)

    def test_inconsistent_pass_is_not_a_pass(self):
        plan = manifest("a", "b")
        data = compare(plan, report(result("a"), result("b")),
                       report(result("a", failed=1), result("b", passed=0)))
        self.assertEqual(data["comparison"]["target_outcomes"]["FAIL"], 1)
        self.assertEqual(data["comparison"]["target_outcomes"]["BROK"], 1)

    def test_rejects_duplicate_unplanned_and_changed_invocations(self):
        wrong = result("a")
        wrong["test"]["arguments"] = ["different"]
        for rows, diagnostic in [
            ((result("a"), result("a")), "duplicate"),
            ((result("b"),), "unplanned"),
            ((wrong,), "invocation"),
        ]:
            with self.subTest(diagnostic=diagnostic), self.assertRaisesRegex(ValueError, diagnostic):
                compare(manifest("a"), report(*rows), report(result("a")))

    def test_rejects_malformed_baseline_and_wrong_version(self):
        wrong = report(result("a"))
        wrong["results"][0]["test"]["retval"] = ["0", "0"]
        with self.assertRaisesRegex(ValueError, "retval"):
            compare(manifest("a"), wrong, report(result("a")))
        plan = manifest("a")
        plan["kirk_version"] = "v4.1.0"
        with self.assertRaisesRegex(ValueError, "kirk_version"):
            compare(plan, report(result("a")), report(result("a")))

    def test_refuses_timeout_annotation_on_non_scheduler_record(self):
        with self.assertRaisesRegex(ValueError, "timeout"):
            compare(manifest("a"), report(result("a")), report(result("a")),
                    target_timeouts=["a"])

    def test_all_match_is_success_but_empty_comparison_is_not(self):
        plan = manifest("a")
        self.assertEqual(exit_status(compare(plan, report(result("a")), report(result("a")))), 0)
        self.assertEqual(exit_status(compare(plan, report(result("a", "conf", 32)),
                                             report(result("a")))), 2)


if __name__ == "__main__":
    unittest.main()
