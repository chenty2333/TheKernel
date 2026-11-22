import unittest

from partial import parse_prerequisites, parse_target

LABELS = ("read:ONE", "mq_timedreceive:TWO", "close:THREE")
PREREQUISITES = (
    "label\tsetup_cleanup\tcontrols\n"
    "read:ONE\tnone\tfd_table\n"
    "mq_timedreceive:TWO\tV2_MQ+V2_MQ_SEED\tnone\n"
    "close:THREE\tnone\tnone\n"
)
OUT = (b"ERRNO_OBS read:ONE rc=-1 errno=9\n"
       b"ERRNO_SETUP_ERROR mq_timedreceive:TWO\n"
       b"ERRNO_OBS close:THREE rc=0 errno=0\n"
       b"ERRNO_COMPLETE\n")
ERR = (b"prepare v2: Function not implemented\n"
       b"FIXTURE_UNAVAILABLE mq_timedreceive:TWO\n")


class Partial(unittest.TestCase):
    def parse(self, out=OUT, err=ERR, status=1, prerequisites=PREREQUISITES):
        return parse_target(out, err, status, parse_prerequisites(prerequisites, LABELS))

    def test_numeric_rows_and_setup_never_share_a_verdict(self):
        numeric, missing = self.parse()
        self.assertEqual(tuple(numeric), ("read:ONE", "close:THREE"))
        self.assertEqual(numeric["read:ONE"].errno, 9)
        self.assertEqual(missing, {
            "mq_timedreceive:TWO": ("prepare v2: Function not implemented",),
        })

    def test_missing_or_different_stdout_stderr_labels_are_invalid(self):
        for err in (b"", ERR.replace(b"TWO", b"THREE"), ERR + ERR,
                    ERR + b"fixture fork: Resource temporarily unavailable\n", ERR.rstrip()):
            with self.subTest(err=err), self.assertRaises(ValueError):
                self.parse(err=err)
        actual = OUT.replace(b"ERRNO_SETUP_ERROR mq_timedreceive:TWO",
                             b"ERRNO_OBS mq_timedreceive:TWO rc=-1 errno=38")
        with self.assertRaises(ValueError):
            self.parse(out=actual)
        numeric, missing = self.parse(out=actual, err=b"", status=0)
        self.assertEqual(numeric["mq_timedreceive:TWO"].errno, 38)
        self.assertEqual(missing, {})

    def test_order_completion_ranges_and_status_are_required(self):
        for out in (OUT.replace(b"read:ONE", b"close:THREE"),
                    OUT.replace(b"ERRNO_COMPLETE\n", b""),
                    OUT + b"junk\n", OUT.replace(b"rc=-1 errno=9", b"rc=-1 errno=4096"),
                    OUT.replace(b"rc=-1 errno=9", b"rc=0 errno=9"),
                    OUT.replace(b"rc=-1 errno=9", b"rc=9223372036854775808 errno=0")):
            with self.subTest(out=out), self.assertRaises(ValueError):
                self.parse(out=out)
        for status in (0, 2, 137):
            with self.subTest(status=status), self.assertRaises(ValueError):
                self.parse(status=status)

    def test_missing_setup_requires_prospective_prerequisite(self):
        with self.assertRaises(ValueError):
            self.parse(prerequisites=PREREQUISITES.replace("V2_MQ+V2_MQ_SEED", "none"))
        with self.assertRaises(ValueError):
            self.parse(prerequisites=PREREQUISITES.replace("fd_table", "unknown_control"))
        with self.assertRaises(ValueError):
            self.parse(prerequisites=PREREQUISITES.replace("close:THREE", "read:ONE"))


if __name__ == "__main__":
    unittest.main()
