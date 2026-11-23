import unittest

from corpus_coverage import join, oracle
from compare import Case


class CoverageTests(unittest.TestCase):
    def setUp(self):
        self.contract = next(c for c in oracle.load_contracts() if c["id"] == "linux-utimes")
        self.row = next(c for c in self.contract["errno_model"]["checks"] if c["id"] == "microseconds")
        self.label = "utimes:V2_MICROSECONDS"
        self.binding = {"label":self.label, "checks":[self.row["id"]], "source":[self.row["source"]],
                        "report_at":[self.row.get("report_at",self.row["source"])]}

    def test_counts_unique_model_conditions_not_physical_sites(self):
        rows, reasons = join([self.contract], {self.label:Case(22)}, [self.binding])
        self.assertEqual((rows[0]["calibrated_singles"], rows[0]["calibrated_pairs"]), (1,0))
        self.assertEqual(sum(reasons.values())+1,rows[0]["conditions"])

    def test_two_labels_cannot_credit_one_condition_twice(self):
        other = "utimes:ANOTHER_LABEL"
        with self.assertRaisesRegex(ValueError, "exactly one"):
            join([self.contract], {self.label:Case(22),other:Case(22)},
                 [self.binding, {**self.binding,"label":other}])

    def test_source_drift_and_errno_drift_are_not_accepted(self):
        with self.assertRaisesRegex(ValueError,"stale source"):
            join([self.contract], {self.label:Case(22)}, [{**self.binding,"source":["wrong.c:1"]}])
        with self.assertRaisesRegex(ValueError,"expectation differs"):
            join([self.contract], {self.label:Case(9)}, [self.binding])
