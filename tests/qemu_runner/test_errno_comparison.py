import unittest

from tests.support import test_tmpdir
from pathlib import Path
from tools.qemu_runner.errno_comparison import compare
from tools.qemu_runner.runner import RunnerError


class ErrnoComparisonTests(unittest.TestCase):
    def test_distinguishes_a_bad_expectation_from_a_bad_product_result(self):
        def log(a, b):
            return ("Linux version 7.2.3 (builder)\n"
                    "# THEKERNEL_TEST_BEGIN 1 abi-errno-priority timeout_seconds=30\n"
                    f"THEKERNEL_ERRNO_OBS open:A expected=14 observed={a}\n"
                    f"THEKERNEL_ERRNO_OBS open:B expected=22 observed={b}\n"
                    "THEKERNEL_ERRNO_COMPLETE\n"
                    "# THEKERNEL_TEST_END 1 abi-errno-priority result=1\n")
        with test_tmpdir() as tmp:
            candidate, linux = Path(tmp)/"tk", Path(tmp)/"linux"
            linux.write_text(log(24, 22))
            candidate.write_text(log(24, 14))
            labels = {"open:A", "open:B"}
            product_errors, model_errors = compare(candidate, linux, labels)
            self.assertEqual(product_errors, ["open:B product=14 linux=22"])
            self.assertEqual(model_errors, ["open:A expected=14 linux=24"])
            for invalid in (log(24, 22).replace("THEKERNEL_ERRNO_COMPLETE", ""),
                            log(24, 22).replace("open:B", "open:A"),
                            log(24, 22).replace("7.2.3", "7.2.4")):
                linux.write_text(invalid)
                with self.assertRaises(RunnerError):
                    compare(candidate, linux, labels)
