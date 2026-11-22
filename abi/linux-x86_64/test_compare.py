import io
import json
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import compare


CASES = {"cases": [
    {"label": "open:UNREADABLE_NAME", "expected_errno": 14},
    {"label": "access:INVALID_MODE", "expected_errno": 22},
]}
OPEN = b"ERRNO_OBS open:UNREADABLE_NAME rc=-1 errno=14\n"
ACCESS = b"ERRNO_OBS access:INVALID_MODE rc=-1 errno=22\n"
COMPLETE = b"ERRNO_COMPLETE\n"
MATCH = OPEN + ACCESS + COMPLETE


class ComparatorTests(unittest.TestCase):
    def run_comparison(self, *, linux=MATCH, target=MATCH, linux_exit=0, target_exit=0,
                       registry=CASES, target_profile=None):
        with TemporaryDirectory() as temp:
            root = Path(temp)
            for name, capture in (("linux", linux), ("target", target)):
                if capture is not None:
                    (root / name).write_bytes(capture)
            (root / "registry").write_text(registry if isinstance(registry, str)
                                           else json.dumps(registry), encoding="utf-8")
            args = ["--registry", str(root / "registry"), "--linux-exit", str(linux_exit),
                    "--target-exit", str(target_exit), str(root / "linux"), str(root / "target")]
            if target_profile is not None:
                args.extend(("--target-profile", target_profile))
            with redirect_stdout(io.StringIO()) as stdout, redirect_stderr(io.StringIO()) as stderr:
                result = compare.main(args)
            return result, stdout.getvalue(), stderr.getvalue()

    def test_complete_calibrated_pair_matches(self):
        result, report, errors = self.run_comparison()
        self.assertEqual(result, 0)
        self.assertIn("scored_match=2", report)
        self.assertEqual(errors, "")

    def test_target_divergence_and_unexpected_success_compare_with_linux(self):
        target = OPEN.replace(b"errno=14", b"errno=2") + ACCESS.replace(b"rc=-1 errno=22", b"rc=57 errno=0") + COMPLETE
        result, report, errors = self.run_comparison(target=target)
        self.assertEqual(result, 1)
        self.assertIn("target-difference open:UNREADABLE_NAME", report)
        self.assertIn("target-difference access:INVALID_MODE", report)
        self.assertIn("target_rc=57 target_errno=0", report)
        self.assertNotIn("linux-calibration-disagreement", report)
        self.assertEqual(errors, "")

    def test_linux_calibration_is_independent_of_target_agreement(self):
        linux = (OPEN + ACCESS).replace(b"errno=14", b"errno=38").replace(b"errno=22", b"errno=9") + COMPLETE
        target = MATCH.replace(b"errno=14", b"errno=38")
        result, report, errors = self.run_comparison(linux=linux, target=target)
        self.assertEqual(result, 1)
        self.assertIn("linux-calibration-disagreement open:UNREADABLE_NAME", report)
        self.assertIn("linux-calibration-disagreement access:INVALID_MODE", report)
        self.assertIn("uncalibrated-difference access:INVALID_MODE", report)
        self.assertNotIn("target-unexpected-enosys", report)
        self.assertIn("scored_match=0", report)
        self.assertEqual(errors, "")

    def test_enosys_requires_an_explicit_documented_target_profile(self):
        registry = {"cases": [dict(CASES["cases"][0], unsupported={"disabled": "CONFIG_EXAMPLE=n"}),
                              CASES["cases"][1]]}
        target = MATCH.replace(b"errno=14", b"errno=38")
        result, report, _ = self.run_comparison(registry=registry, target=target)
        self.assertEqual(result, 1)
        self.assertIn("target-unexpected-enosys open:UNREADABLE_NAME", report)
        result, report, _ = self.run_comparison(registry=registry, target=target, target_profile="disabled")
        self.assertEqual(result, 3)
        self.assertIn("documented-unsupported open:UNREADABLE_NAME", report)
        self.assertIn("CONFIG_EXAMPLE=n", report)
        self.assertIn("scored_match=1", report)
        result, report, errors = self.run_comparison(registry=registry, target=target, target_profile="unknown")
        self.assertEqual((result, report), (2, ""))
        self.assertIn("profile", errors)

    def test_release_profile_needs_the_exact_target_and_cannot_rewrite_the_registry(self):
        cases = {"open:FOO": compare.Case(14)}
        with TemporaryDirectory() as root:
            p = Path(root) / "profile"
            p.write_text(json.dumps({"profile": "example", "unsupported": {
                "open": {"reason": "entry absent in this release", "source": "test-source"}}}))
            with self.assertRaisesRegex(ValueError, "matching"):
                compare.attach_release_profile(cases, p, "different-release")
            applied = compare.attach_release_profile(cases, p, "example")
        self.assertEqual(applied["open:FOO"].expected_errno, 14)
        self.assertIn("example", applied["open:FOO"].unsupported)
        self.assertFalse(cases["open:FOO"].unsupported)

    def test_constant_stub_only_classifies_exact_release_call_and_numeric_mismatch(self):
        release = "gvisor-release-20261116_0"
        path = Path(__file__).with_name("profiles") / "gvisor-release-20261116.0.json"
        rr, other = "sched_rr_get_interval:MISSING_PID", "sched_getparam:MISSING_PID"
        cache = "cachestat:MISSING_FD"
        cases = {rr: compare.Case(3), other: compare.Case(3), cache: compare.Case(9)}
        applied = compare.attach_release_profile(cases, path, release)
        self.assertTrue(applied[rr].absence(release, 1))  # Constant EPERM, not ENOSYS.
        for name, code, profile in ((rr, 38, release), (rr, 0, release), (rr, 1, None), (other, 1, release)):
            self.assertIsNone(applied[name].absence(profile, code))
        self.assertTrue(applied[cache].absence(release, 38))
        self.assertIsNone(applied[cache].absence(release, 1))
        self.assertEqual(applied[rr].expected_errno, 3)
        oracle = {label: compare.Observation(-1, c.expected_errno) for label, c in cases.items()}
        actual = {label: compare.Observation(-1, 38 if label == cache else 1) for label in cases}
        with redirect_stdout(io.StringIO()) as out:
            self.assertEqual(compare.report(applied, oracle, actual, release), 1)
        self.assertIn("target_difference=1", out.getvalue())
        self.assertIn("documented_unsupported=2", out.getvalue())
        with redirect_stdout(io.StringIO()) as out:
            self.assertEqual(compare.report(applied, oracle, actual, None), 1)
        self.assertIn("target_difference=3", out.getvalue())

    def test_release_profile_rejects_success_ranges_and_multiple_stub_returns(self):
        cases = {"open:UNREADABLE_NAME": compare.Case(14)}
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "profile.json"
            for code in (0, -1, 4096, True, [1, 38]):
                desc = {"profile": "target", "unsupported": {"open": {
                    "constant_errno": code, "reason": "documented absence", "source": "release source"}}}
                path.write_text(json.dumps(desc))
                with self.subTest(code=code), self.assertRaises(ValueError):
                    compare.attach_release_profile(cases, path, "target")

    def test_declared_unsupported_profile_cannot_mask_other_errnos(self):
        registry = {"cases": [dict(CASES["cases"][0], unsupported={"disabled": "CONFIG_EXAMPLE=n"}),
                              CASES["cases"][1]]}
        target = MATCH.replace(b"errno=14", b"errno=1").replace(b"errno=22", b"errno=38")
        result, report, _ = self.run_comparison(registry=registry, target=target, target_profile="disabled")
        self.assertEqual(result, 1)
        self.assertIn("target-difference open:UNREADABLE_NAME", report)
        self.assertIn("target-unexpected-enosys access:INVALID_MODE", report)

    def test_unscored_observation_does_not_count_as_pass_or_hide_other_differences(self):
        registry = {"cases": [dict(CASES["cases"][0], expected_errno=None, unscored="reference varies"),
                              CASES["cases"][1]]}
        result, report, _ = self.run_comparison(registry=registry)
        self.assertEqual(result, 3)
        self.assertIn("unscored open:UNREADABLE_NAME", report)
        self.assertIn("reference varies", report)
        self.assertIn("scored_match=1", report)
        target = MATCH.replace(b"errno=22", b"errno=9")
        result, report, _ = self.run_comparison(registry=registry, target=target)
        self.assertEqual(result, 1)
        self.assertIn("target-difference access:INVALID_MODE", report)

    def test_explicit_setup_failure_and_unsuccessful_process_are_not_errno_observations(self):
        result, report, errors = self.run_comparison(target=OPEN + b"ERRNO_SETUP_ERROR access:INVALID_MODE\n", target_exit=2)
        self.assertEqual((result, report), (2, ""))
        self.assertIn("target setup-failure", errors)
        result, report, errors = self.run_comparison(linux_exit=139)
        self.assertEqual((result, report), (2, ""))
        self.assertIn("linux process-exit", errors)
        result, report, errors = self.run_comparison(target=OPEN + b"ERRNO_SETUP_ERROR access:INVALID_MODE\n")
        self.assertEqual((result, report), (2, ""))
        self.assertIn("target protocol-failure", errors)

    def test_missing_observation_or_completion_is_not_a_difference(self):
        for invalid in (b"", OPEN, OPEN + COMPLETE):
            with self.subTest(invalid=invalid):
                result, report, errors = self.run_comparison(linux=invalid)
                self.assertEqual((result, report), (2, ""))
                self.assertIn("linux missing-observations", errors)

    def test_missing_capture_is_not_a_difference(self):
        result, report, errors = self.run_comparison(target=None)
        self.assertEqual((result, report), (2, ""))
        self.assertIn("target capture-error", errors)

    def test_rejects_corrupt_or_non_bare_output(self):
        for invalid in (
            OPEN + OPEN + COMPLETE, ACCESS + OPEN + COMPLETE,
            MATCH.replace(b"INVALID_MODE", b"UNKNOWN"), MATCH + OPEN, MATCH + COMPLETE,
            b"# boot log\n" + MATCH, MATCH + b"\n", MATCH[:-1], b"\xff" + MATCH,
            MATCH.replace(b"errno=14", b"errno=4096"), MATCH.replace(b"errno=14", b"errno=0"),
            MATCH.replace(b"rc=-1", b"rc=42"), MATCH.replace(b"rc=-1", b"rc=-2"),
            MATCH.replace(b"rc=-1 errno=14", b"rc=9223372036854775808 errno=0"),
            MATCH.replace(b"errno=14", b"expected=14 errno=14"),
        ):
            with self.subTest(invalid=invalid):
                result, report, errors = self.run_comparison(target=invalid)
                self.assertEqual((result, report), (2, ""))
                self.assertIn("target protocol-failure", errors)

    def test_expected_linux_ni_is_a_scored_result_not_a_target_exclusion(self):
        registry = {"cases": [dict(CASES["cases"][0], expected_errno=38,
                                   reference_enosys="Linux disabled-profile dispatch to sys_ni_syscall"),
                              CASES["cases"][1]]}
        actual = MATCH.replace(b"errno=14", b"errno=38")
        result, report, _ = self.run_comparison(registry=registry, linux=actual, target=actual)
        self.assertEqual(result, 0)
        self.assertIn("scored_match=2", report)
        result, report, _ = self.run_comparison(registry=registry, linux=actual, target=MATCH)
        self.assertEqual(result, 1)
        self.assertIn("target-difference", report)

    def test_rejects_ambiguous_or_invalid_registry(self):
        for invalid in (
            {"cases": []}, {"cases": [CASES["cases"][0]] * 2},
            {"cases": [dict(CASES["cases"][0], expected_errno=True)]},
            {"cases": [dict(CASES["cases"][0], expected_errno=38)]},
            {"cases": [dict(CASES["cases"][0], expected_errno=None)]},
            {"cases": [dict(CASES["cases"][0], unsupported={"disabled": ""})]},
            '{"cases": [{"label": "open:UNREADABLE_NAME", "expected_errno": 14, "expected_errno": 22}]}',
        ):
            with self.subTest(invalid=invalid):
                result, report, errors = self.run_comparison(registry=invalid)
                self.assertEqual((result, report), (2, ""))
                self.assertIn("registry", errors)


if __name__ == "__main__":
    unittest.main()
