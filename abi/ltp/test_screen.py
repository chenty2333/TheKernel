import json
import tempfile
from pathlib import Path
import unittest

from screen import gather
from combine_reviewed import check_profile, combine, LANES
from compare_reviewed import ACCEPTED, OUTCOMES
from run_reviewed import outcome


class Screen(unittest.TestCase):
    def test_alias_tags_and_untagged_security_note_excluded_and_no_auto_allow(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'runtest').mkdir()
            (root / 'runtest/syscalls').write_text(
                'alias secret\ntagged marked\nlegacy regression\nunknown ordinary\nexplicit normal\n')
            (root / 'runtest/cve').write_text('advisory secret\n')
            sources = root / 'syscalls/fd'
            sources.mkdir(parents=True)
            for name, text in {
                'marked': '{ "CVE", "2001-1111" }',
                'regression': '/* Security regression. */',
                'ordinary': '/* fd works */',
                'normal': '/* descriptor error behavior */',
            }.items():
                (sources / f'{name}.c').write_text(text)
            allow = {'explicit': {'source': 'syscalls/fd/normal.c', 'reason': 'ordinary case'}}
            got = {r['case_name']: r['review_state'] for r in gather(root, allow)}
            self.assertEqual(got, dict(alias='security_excluded', tagged='security_excluded',
                                       legacy='security_excluded', unknown='hold_unreviewed',
                                       explicit='allowed'))
            allow['tagged'] = {'source': 'syscalls/fd/marked.c', 'reason': 'conflicting review'}
            with self.assertRaisesRegex(ValueError, 'conflicts'):
                gather(root, allow)

    def test_pipe_aliases_keep_the_same_stock_binary_and_exact_distinct_arguments(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'runtest').mkdir()
            (root / 'runtest/syscalls').write_text(
                'pipeio_1 pipeio -T pipeio_1 -b\npipeio_2 pipeio -T pipeio_2\n')
            (root / 'runtest/cve').write_text('# none\n')
            source = root / 'ipc/pipeio/pipeio.c'
            source.parent.mkdir(parents=True)
            source.write_text('/* bounded descriptor transfer */\n')
            affirmative = {'source': 'ipc/pipeio/pipeio.c', 'reason': 'ordinary private pipe'}
            rows = gather(root, dict.fromkeys(('pipeio_1', 'pipeio_2'), affirmative))
            self.assertEqual([row['review_state'] for row in rows], ['allowed'] * 2)
            self.assertEqual([row['command'] for row in rows], ['pipeio'] * 2)
            self.assertNotEqual(rows[0]['args_json'], rows[1]['args_json'])

    def test_real_deadline_is_not_pass_after_partial_assertions(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'fd.stderr').write_text('tst_test.c:1: TINFO: LTP version: 20260529\n'
                                          'Summary:\npassed   1\nfailed   0\nbroken   0\n'
                                          'skipped   0\nwarnings 0\n')
            self.assertEqual(outcome(root, 'fd', 0, 1, False)[0], 'PASS')
            status, counts, _ = outcome(root, 'fd', 0, 45, True)
            self.assertEqual(status, 'TIMEOUT')
            self.assertEqual(counts['passed'], 1)
            self.assertEqual(outcome(root, 'fd', 0, 44.9, None)[0], 'PASS')
            self.assertEqual(outcome(root, 'fd', 0, 45, None)[0], 'TIMEOUT')

    def test_legacy_requires_numbered_positive_output_bound_to_exact_case(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'fd.stderr').write_text('tst_tmpdir.c:89: TINFO: Using private scratch\n')
            stdout = root / 'fd.stdout'
            stdout.write_text('other_case    1  TPASS  :  mismatched identity\n')
            self.assertEqual(outcome(root, 'fd', 0, 1, False)[0], 'BROK')
            stdout.write_text('fd    1-3  TPASS  :  asserted condition\n')
            status, counts, _ = outcome(root, 'fd', 0, 1, False)
            self.assertEqual(status, 'PASS')
            self.assertEqual(counts['passed'], 3)
            self.assertEqual(outcome(root, 'fd', 2, 1, False)[0], 'BROK')
            stdout.write_text(''.join(f'fd    {n}  TPASS  :  asserted condition\n'
                                      for n in (1, 2, 1, 2)))
            self.assertEqual(outcome(root, 'fd', 0, 1, False)[1]['passed'], 4)
            stdout.write_text(stdout.read_text() + 'fd    2  TPASS  :  repeated ordinal\n')
            self.assertEqual(outcome(root, 'fd', 0, 1, False)[0], 'BROK')

    def test_combination_rejects_case_overlap_even_with_different_labels(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            screen = root / 'screen.tsv'
            screen.write_text('case_name\treview_state\nfd\tallowed\n' +
                              ''.join(f'held{i}\thold_unreviewed\n' for i in range(1505)))
            case = {'case_name': 'fd', **dict.fromkeys(LANES, 'PASS')}
            counts = {**dict.fromkeys(OUTCOMES, 0), 'PASS': 1}
            comparison = {'ltp_release': '20260529', 'suite': 'syscalls-reviewed',
                          'planned': 1, 'cases': [case], 'comparison_denominator': 1,
                          'all_invocations': {lane: {'counts': counts, 'reported_assertions': {'passed': 2},
                                                     'without_usable_assertion_counts': 0} for lane in LANES}}
            result = root / 'result.json'
            result.write_text(json.dumps(comparison))
            result.with_suffix('.accepted').write_text(ACCEPTED)
            result.with_suffix('.exit').write_text('0\n')
            combined = combine(screen, [('c', result)], 'nobody-v1')
            self.assertEqual(combined['comparison_denominator'], 1)
            self.assertEqual(combined['all_invocations']['linux']['reported_assertions']['passed'], 2)
            with self.assertRaisesRegex(ValueError, 'duplicate or unreviewed'):
                combine(screen, [('c', result), ('de', result)], 'nobody-v1')

    def test_nobody_ownership_is_not_the_ordinary_profile(self):
        ownership = {'profile': 'nobody', 'credentials': {
            'uid': 65534, 'gid': 65534, 'supplementary': [65534]}}
        self.assertEqual(check_profile(ownership, 'nobody-ownership-v1', archived_c=False),
                         'recorded inputs.json')
        with self.assertRaisesRegex(ValueError, 'nobody-v1 profile'):
            check_profile(ownership, 'nobody-v1', archived_c=False)

    def test_explicit_early_kernel_gate_not_silent_exit_is_conf(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / 'fd.stdout').touch()
            stderr = root / 'fd.stderr'
            stderr.touch()
            self.assertEqual(outcome(root, 'fd', 32, 1, False)[0], 'BROK')
            stderr.write_text('tst_test.c:1080: TCONF: The test requires kernel 6.12 or newer\n')
            status, counts, _ = outcome(root, 'fd', 32, 1, False)
            self.assertEqual(status, 'CONF')
            self.assertEqual(counts['skipped'], 1)
            self.assertEqual(outcome(root, 'fd', 0, 1, False)[0], 'BROK')
            stderr.write_text(stderr.read_text() + '\nSummary:\npassed   0\nfailed   0\nbroken   0\n'
                                                   'skipped   1\nwarnings 0\n')
            self.assertEqual(outcome(root, 'fd', 32, 1, False)[0], 'CONF')


if __name__ == '__main__':
    unittest.main()
