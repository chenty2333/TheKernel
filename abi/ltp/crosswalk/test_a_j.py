from pathlib import Path
import tempfile
import unittest

from a_j import Anchor, classification, find_pair, parse_events


class Assertions(unittest.TestCase):
    def test_preserve_physical_lines_and_legacy_multiplicity(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / 'fd.stdout'
            path.write_bytes(b'prefix\x0cnot a physical newline\nfd    1-3  TPASS  :  data\n'
                             b'other    1  TFAIL  :  wrong case\nhelper.c:44: TCONF: gated\n')
            rows = parse_events(path, 'fd', 'linux', 'stdout')
            self.assertEqual([(r.at.line, r.status, r.weight) for r in rows],
                             [(2, 'TPASS', 3), (4, 'TCONF', 1)])

    def test_timing_pairs_by_request_not_result_ordinal(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            linux = root / 'linux.stderr'
            gvisor = root / 'gvisor.stderr'
            linux.write_text('timer.c:1: TINFO: poll() sleeping for 1000us 10 iterations, threshold 2us\n'
                             'timer.c:2: TPASS: within threshold\n'
                             'timer.c:1: TINFO: poll() sleeping for 2000us 10 iterations, threshold 2us\n'
                             'timer.c:2: TPASS: within threshold\n')
            gvisor.write_text('timer.c:1: TINFO: poll() sleeping for 2000us 10 iterations, threshold 3us\n'
                             'timer.c:3: TFAIL: too long\n')
            left = parse_events(linux, 'poll02', 'linux', 'stderr')
            right = parse_events(gvisor, 'poll02', 'gvisor', 'stderr')
            self.assertEqual(find_pair('poll02', right[0], left, right), (Anchor(linux, 4), 'same-sleep-request'))
            gvisor.write_text(gvisor.read_text().replace('2000us', '3000us'))
            right = parse_events(gvisor, 'poll02', 'gvisor', 'stderr')
            self.assertEqual(find_pair('poll02', right[0], left, right), (None, 'no-unique-assertion-pair'))

    def test_only_overlapping_assertion_removed_from_mixed_invocation(self):
        invocation = {'case_name': 'fd', 'linux_comparable': '1', 'gvisor': 'FAIL'}
        overlap = {'case_name': 'fd', 'gvisor_status': 'TFAIL', 'exact_generated_probe': 'probe',
                   'classes': 'errno_expressible', 'linux_paired_original': 'linux:22'}
        extra = {**overlap, 'exact_generated_probe': '', 'classes': 'success_or_state'}
        kept, totals = classification([invocation], [overlap, extra])
        self.assertEqual(kept, [extra])
        self.assertEqual(totals['overlap_assertion_lines_excluded'], 1)
        self.assertEqual(totals['non_overlap_invocations_with_printed_assertions'], {'FAIL': 1})


if __name__ == '__main__':
    unittest.main()
