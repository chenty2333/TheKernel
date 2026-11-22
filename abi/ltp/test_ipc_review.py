"""Targeted screened-builder regressions for the nested 20260529 SysV layout."""
import csv
import json
from pathlib import Path
import tempfile
import unittest

from build_reviewed import plan


class IPCPlan(unittest.TestCase):
    def locate(self, source, name='msgctl01', command='msgctl01', argv=()):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            review = root / 'review.tsv'
            with review.open('w', newline='') as stream:
                out = csv.writer(stream, delimiter='\t')
                out.writerow(('case_name', 'source', 'reason'))
                out.writerow((name, source, 'Synthetic positive review'))
            row = (name, command, json.dumps(list(argv)), 'allowed')
            with (root / 'screen.tsv').open('w', newline='') as stream:
                out = csv.writer(stream, delimiter='\t')
                out.writerow(('case_name', 'command', 'args_json', 'review_state'))
                out.writerow(row)
            (root / 'manifest.json').write_text(json.dumps({
                'ltp_release': '20260529', 'suite': 'syscalls-reviewed',
                'runner': 'direct-v1', 'cases': [
                    dict(name=name, command=command, arguments=list(argv)),
                ],
            }))
            return plan(root, review)[0]

    def test_exact_reviewed_sysv_leaf(self):
        row = self.locate('syscalls/ipc/msgctl/msgctl01.c')
        self.assertEqual(row, dict(name='msgctl01', command='msgctl01',
                                   arguments=[], leaf='syscalls/ipc/msgctl'))

    def test_rejects_unreviewed_leaf_shapes_and_non_upstream_argv(self):
        cases = (
            ('syscalls/ipc/foreign/msgctl01.c', 'msgctl01', 'msgctl01', ()),
            ('syscalls/ipc/semctl/msgctl01.c', 'msgctl01', 'msgctl01', ()),
            ('syscalls/ipc/msg*/msgctl01.c', 'msgctl01', 'msgctl01', ()),
            ('syscalls/ipc/msgctl//msgctl01.c', 'msgctl01', 'msgctl01', ()),
            ('syscalls/ipc/msgctl/../msgctl01.c', 'msgctl01', 'msgctl01', ()),
            ('syscalls/ipc/msgctl/msgctl01.c', 'alias', 'msgctl01', ()),
            ('syscalls/ipc/msgctl/msgctl01.c', 'msgctl01', 'msgctl01', ('-i', '10')),
        )
        for args in cases:
            with self.subTest(args=args), self.assertRaises(ValueError):
                self.locate(*args)

    def test_existing_direct_and_pipe_alias_keep_exact_shape(self):
        self.assertEqual(self.locate('syscalls/mq_notify/mq_notify01.c', 'mq_notify01',
                                     'mq_notify01')['leaf'], 'syscalls/mq_notify')
        pipe = self.locate('ipc/pipeio/pipeio.c', 'pipeio_1', 'pipeio', ('-T', 'pipeio_1', '-b'))
        self.assertEqual(pipe['leaf'], 'ipc/pipeio')
        self.assertEqual(pipe['arguments'], ['-T', 'pipeio_1', '-b'])


if __name__ == '__main__':
    unittest.main()
