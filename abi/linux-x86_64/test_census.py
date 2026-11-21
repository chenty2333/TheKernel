import unittest

from census import join, totals


class CensusTests(unittest.TestCase):
    def setUp(self):
        self.model = dict(scope='entry_subset', source='fs/mock.c:1-4',
                          checks=[dict(id='a', fixture='private_input'), dict(id='b')])
        self.c = [dict(id='linux-example', errno_model=self.model)]
        self.a = dict(contract='linux-example', status='complete', boundary='native test entry',
                      providers=['core'], sites=[dict(at='fs/mock.c:2', checks=['a', 'b']),
                                                 dict(at='fs/mock.c:3', checks=[])])

    def test_many_to_one_binding_and_unmodeled_independent_site(self):
        row, = join(self.c, [self.a])
        self.assertEqual((row['conditions'], row['covered_sites'], row['full_sites']), (2, 1, 2))

    def test_untraced_and_open_are_not_zero_or_complete(self):
        row, = join(self.c, [])
        self.assertIsNone(row['full_sites'])
        self.assertIsNone(row['covered_sites'])
        self.a.update(status='bounded', omitted=['other filesystems'])
        row, = join(self.c, [self.a])
        self.assertIsNone(row['full_sites'])
        self.assertEqual(row['reviewed_sites'], 2)

    def test_no_errno_paths_do_not_add_vacuous_site(self):
        self.a.update(sites=[])
        with self.assertRaisesRegex(ValueError, 'zero denominator'):
            list(join(self.c, [self.a]))
        self.model.update(scope='no_errno', checks=[])
        r = list(join(self.c, [self.a]))
        self.assertEqual(totals(r)['known_zero_denominators'], 1)
        self.assertEqual(totals(r)['reviewed_sites'], 0)

    def test_complete_label_cannot_hide_a_known_gap(self):
        self.model['scope'] = 'all_reported'
        with self.assertRaisesRegex(ValueError, "unmodeled"):
            list(join(self.c, [self.a]))
        self.model['scope'] = 'no_errno'
        self.model['checks'] = []
        self.a['sites'] = [dict(at='fs/mock.c:3', checks=[])]
        with self.assertRaisesRegex(ValueError, "non-errno"):
            list(join(self.c, [self.a]))

    def test_reject_unknown_duplicate_or_partial_without_bounds(self):
        with self.assertRaises(ValueError):
            list(join(self.c, [self.a, self.a]))
        self.a['sites'][1]['checks'] = ['stale']
        with self.assertRaises(ValueError):
            list(join(self.c, [self.a]))
        self.a['sites'][1] = dict(at='fs//mock.c:2', checks=[])
        with self.assertRaises(ValueError):
            list(join(self.c, [self.a]))
        self.a['sites'][1] = self.a['sites'][0]
        with self.assertRaises(ValueError):
            list(join(self.c, [self.a]))
        self.a.update(sites=[], status='bounded')
        with self.assertRaises(ValueError):
            list(join(self.c, [self.a]))


if __name__ == '__main__':
    unittest.main()
