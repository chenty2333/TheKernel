from pathlib import Path
import unittest

from tests.support import test_tmpdir
from tools.qemu_runner.errno_comparison import compare
from tools.qemu_runner.runner import RunnerError


def priority_records(expected, actual=None, *, index=1):
    """Produce the exact console record grammar, including failing cases."""
    actual = expected if actual is None else actual
    groups = {}
    for label in expected:
        syscall, marker = label.split(":")
        groups.setdefault(syscall, []).append((label, marker))
    yield f"# THEKERNEL_TEST_BEGIN {index} abi-errno-priority timeout_seconds=30"
    for syscall, entries in groups.items():
        case = f"priority-{syscall}.raw-differential"
        yield f"THEKERNEL_ABI_CASE {case}"
        for label, marker in entries:
            yield f"THEKERNEL_ERRNO_OBS {label} expected={expected[label]} observed={actual[label]}"
            if expected[label] == actual[label]:
                yield f"THEKERNEL_ABI_ASSERT {case} {marker} pass"
        passed = all(expected[label] == actual[label] for label, _ in entries)
        yield f"THEKERNEL_ABI_RESULT {case} {'pass' if passed else 'fail'}"
    yield "THEKERNEL_ERRNO_COMPLETE"
    passed = expected == actual
    if passed:
        yield "THEKERNEL_ERRNO_PRIORITY_OK"
    yield f"# THEKERNEL_TEST_END {index} abi-errno-priority result={0 if passed else 1}"


class ErrnoComparisonTests(unittest.TestCase):
    def test_classifies_against_linux_even_when_both_guests_match_the_model(self):
        expected = {"open:A": 14, "open:B": 22}
        cases = [
            (expected, expected, [], []),
            ({"open:A": 24, "open:B": 22}, {"open:A": 24, "open:B": 14},
             ["open:B product=14 linux=22"], ["open:A expected=14 linux=24"]),
            ({"open:A": 24, "open:B": 22}, expected,
             ["open:A product=14 linux=24"], ["open:A expected=14 linux=24"]),
        ]
        with test_tmpdir() as tmp:
            candidate, linux = Path(tmp) / "tk", Path(tmp) / "linux"
            for oracle, product, product_errors, model_errors in cases:
                with self.subTest(oracle=oracle, product=product):
                    linux.write_text("Linux version 7.2.3 (builder)\n" +
                                     "\n".join(priority_records(expected, oracle)))
                    candidate.write_text("\n".join(priority_records(expected, product)))
                    self.assertEqual(compare(candidate, linux, expected), (product_errors, model_errors))

    def test_rejects_incomplete_unscoped_or_inconsistent_records(self):
        expected = {"open:A": 14, "access:B": 22}
        success = "Linux version 7.2.3 (builder)\n" + "\n".join(priority_records(expected))
        observation = "THEKERNEL_ERRNO_OBS open:A expected=14 observed=14"
        invalid = (
            success.replace("THEKERNEL_ERRNO_COMPLETE", ""),
            success.replace(observation, ""),
            success.replace("access:B", "open:A"),
            success.replace("7.2.3", "7.2.4"),
            success.replace("expected=14", "expected=24"),
            success.replace("observed=14", "observed=24"),
            success.replace("result=0", "result=1"),
            success.replace("priority-access.raw-differential pass", "priority-access.raw-differential fail"),
            success.replace("THEKERNEL_ERRNO_PRIORITY_OK", ""),
            success + "\n" + observation,
            success.replace("THEKERNEL_ERRNO_COMPLETE", "THEKERNEL_ERRNO_COMPLETE\n" + observation),
        )
        with test_tmpdir() as tmp:
            candidate, linux = Path(tmp) / "tk", Path(tmp) / "linux"
            candidate.write_text(success)
            for text in invalid:
                with self.subTest(text=text):
                    linux.write_text(text)
                    with self.assertRaises(RunnerError):
                        compare(candidate, linux, expected)
