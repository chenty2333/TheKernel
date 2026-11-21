import unittest

from calibrate import calibrate
from compare import Case, Observation


class Calibration(unittest.TestCase):
    def setUp(self):
        self.cases = {'s:X': Case(2), 's:Y': Case(2), 's:Z': Case(None, unscored='provider')}
        self.seen = {k: Observation(-1, 22) for k in self.cases}

    def test_no_target_or_vote_can_classify_the_cause(self):
        r = calibrate(self.cases, self.seen, {})
        self.assertEqual((r['contract'], r['fixture'], r['unclassified'], r['observation_only']), (0, 0, 2, 1))

    def test_count_observations_separately_from_shared_cause(self):
        decisions = {k: dict(label=k, kind='contract', cause='mask-gate', previous_errno=2, linux_errno=22)
                     for k in ['s:X', 's:Y']}
        r = calibrate(self.cases, self.seen, decisions)
        self.assertEqual((r['contract'], r['distinct_contract_causes']), (2, 1))
        self.cases['s:X'] = Case(22)
        with self.assertRaisesRegex(ValueError, 'contradicts'):
            calibrate(self.cases, self.seen, decisions)


if __name__ == '__main__':
    unittest.main()
