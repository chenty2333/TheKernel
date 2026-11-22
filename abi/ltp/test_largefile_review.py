"""The _64 entry must bind to the upstream generated leaf, never a renamed ELF."""
import csv
import json
from pathlib import Path
import tempfile
import unittest

from build_reviewed import plan, require_largefile_build
from screen import gather


class LargefileReview(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.source = Path(directory.name)
        self.leaf = self.source / 'syscalls/fcntl'
        self.leaf.mkdir(parents=True)
        self.c = self.leaf / 'fcntl02.c'
        self.c.write_text('/* ordinary fd duplication */\n')
        (self.leaf / 'Makefile').write_text(
            'include $(abs_srcdir)/../utils/newer_64.mk\n%_64: CPPFLAGS += -D_FILE_OFFSET_BITS=64\n')
        (self.source / 'runtest').mkdir()
        self.suite = self.source / 'runtest/syscalls'
        self.suite.write_text('fcntl02 fcntl02\nfcntl02_64 fcntl02_64\n')
        self.cve = self.source / 'runtest/cve'
        self.cve.write_text('# intentionally empty\n')
        self.review = {'fcntl02_64': {'source': 'syscalls/fcntl/fcntl02.c',
                                      'reason': 'ordinary _64 variant of the positively reviewed C source'}}

    def write_plan(self, rows):
        with (self.source / 'screen.tsv').open('w', newline='') as f:
            out = csv.DictWriter(f, fieldnames=list(rows[0]), delimiter='\t')
            out.writeheader()
            out.writerows(rows)
        with (self.source / 'review.tsv').open('w', newline='') as f:
            out = csv.DictWriter(f, fieldnames=('case_name', 'source', 'reason'), delimiter='\t')
            out.writeheader()
            out.writerow({'case_name': 'fcntl02_64', **self.review['fcntl02_64']})
        (self.source / 'manifest.json').write_text(json.dumps({
            'ltp_release': '20260529', 'suite': 'syscalls-reviewed', 'runner': 'direct-v1',
            'cases': [{'name': 'fcntl02_64', 'command': 'fcntl02_64', 'arguments': []}]}))

    def test_only_the_named_generated_invocation_is_admitted(self):
        rows = gather(self.source, self.review)
        self.assertEqual([r['review_state'] for r in rows], ['hold_unreviewed', 'allowed'])
        self.write_plan(rows)
        self.assertEqual(plan(self.source, self.source / 'review.tsv'),
                         [dict(name='fcntl02_64', command='fcntl02_64', arguments=[],
                               leaf='syscalls/fcntl')])

    def test_cve_mapping_and_source_note_apply_to_the_generated_binary(self):
        self.cve.write_text('security-alias fcntl02\n')
        with self.assertRaisesRegex(ValueError, 'conflicts with security'):
            gather(self.source, self.review)
        self.cve.write_text('# intentionally empty\n')
        self.c.write_text('/* Security regression. */\n')
        with self.assertRaisesRegex(ValueError, 'conflicts with security'):
            gather(self.source, self.review)

    def test_missing_upstream_rule_or_changed_argv_refuses_admission(self):
        self.suite.write_text('fcntl02_64 fcntl02_64 -i 20\n')
        with self.assertRaises(ValueError):
            gather(self.source, self.review)
        self.suite.write_text('fcntl02_64 fcntl02_64\n')
        (self.leaf / 'Makefile').write_text('%_64: CPPFLAGS += -D_FILE_OFFSET_BITS=64\n')
        with self.assertRaises(ValueError):
            gather(self.source, self.review)

    def test_build_proof_requires_original_source_and_real_variant_link(self):
        source = 'cc -D_FILE_OFFSET_BITS=64 -DTST_USE_NEWER64_SYSCALL=1 -c -o fcntl02_64.o fcntl02.c\n'
        link = 'cc -o fcntl02_64 fcntl02_64.o ../../../../lib/libltp.a\n'
        require_largefile_build(source + link, ['fcntl02_64'])
        for bad in (source, link, source.replace(' -D_FILE_OFFSET_BITS=64', '') + link,
                    source + 'cp fcntl02 fcntl02_64\n',
                    source + link.replace('cc ', 'cp ', 1),
                    source.replace('fcntl02.c', 'fcntl03.c') + link):
            with self.subTest(bad=bad), self.assertRaisesRegex(RuntimeError, 'fcntl02_64'):
                require_largefile_build(bad, ['fcntl02_64'])


if __name__ == '__main__':
    unittest.main()
