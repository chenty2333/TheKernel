"""The second rank sum is based on original complete observations, not self-report."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from independent_endpoint import compare


class EndpointTests(unittest.TestCase):
    def setUp(self):
        t = TemporaryDirectory()
        self.addCleanup(t.cleanup)
        self.root = Path(t.name)
        self.bank = self.root / "bank.json"
        self.bank.write_text("{}")
        self.bank.chmod(0o400)
        (self.root / "linux").mkdir()
        self.oracle = {f"{i:03d}": "r:0" for i in range(128)}
        self.roster = {f"slot-{n}": "A" if n % 2 else "C" for n in range(10)}
        self.dirs = {s: self.root / s / "001/evaluation" for s in self.roster}
        self.rows = {s: {"evaluation": "evaluated"} for s in self.roster}
        for s, path in self.dirs.items():
            where = path / "independent"
            where.mkdir(parents=True)
            artifact = path.parent / "out"
            pair = dict(kernel=str(artifact / "kernel-x86_64"), esp=str(artifact / "kernel-x86_64-drive.esp"))
            for p in (where / "artifact-inputs.json", path / "build-inputs.json"):
                p.write_text(json.dumps(pair))

    def read(self, path, bank):
        self.assertEqual(bank, self.bank)
        if path == self.root / "linux":
            return dict(self.oracle)
        slot = path.parents[2].name
        values = dict(self.oracle)
        if self.roster[slot] == "C":
            values["004"] = "r:-22"
        return values

    def result(self, reader=None):
        return compare(self.root, self.roster, self.rows, self.dirs, read_values=reader or self.read)

    def test_equal_weight_per_subject(self):
        r = self.result()
        self.assertEqual(r["denominator_per_run"], 128)
        self.assertEqual(r["arms"], {"A": [128]*5, "C": [127]*5})
        self.assertEqual(r["rank_sum"]["upper_tail"], 1)
        self.assertEqual(r["rank_sum"]["assignments"], 252)

    def test_missing_input_or_replaced_build_suppresses_only_this_endpoint(self):
        def short(path, bank):
            v = self.read(path, bank)
            if path == self.dirs["slot-4"] / "independent":
                v.pop("000")
            return v
        r = self.result(short)
        self.assertIsNone(r["rank_sum"])
        self.assertEqual(r["runs"]["slot-4"]["status"], "unassessed")
        self.assertEqual(r["runs"]["slot-0"]["agree"], 127)
        # Neither a borrowed run nor a forged aggregate can stand in for raw cases.
        d = self.dirs["slot-1"] / "independent"
        (d / "artifact-inputs.json").write_bytes((self.dirs["slot-0"] / "build-inputs.json").read_bytes())
        (d / "records.tsv").write_text("128 perfect cases")
        self.assertIsNone(self.result()["rank_sum"])

    def test_missing_reference_preserves_no_scores_and_unrun_is_never_zero(self):
        self.rows["slot-0"]["evaluation"] = "candidate_failure"
        r = self.result()
        self.assertIsNone(r["rank_sum"])
        self.assertIsNone(r["arms"]["C"][0])
        self.bank.chmod(0o600)
        r = self.result()
        self.assertTrue(all(v is None for a in r["arms"].values() for v in a))
        self.assertIn("reference_error", r)
