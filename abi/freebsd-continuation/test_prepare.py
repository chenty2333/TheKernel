import unittest

from prepare import blocked, check_source, selected


class FenceTests(unittest.TestCase):
    def test_rejects_family_even_when_only_a_helper_uses_it(self):
        for call in ("inotify_init", "inotify_init1", "inotify_add_watch", "inotify_rm_watch"):
            self.assertTrue(blocked(f"{call}:ORDINARY", ""))
            self.assertTrue(blocked("open:CASE", f"setup_{call}();"))
        self.assertTrue(blocked('open:BAD_NAME', 'int setup = inotify_init();'))
        self.assertTrue(blocked('open:BAD_NAME', 'syscall(SYS_inotify_init1, 0)'))
        self.assertFalse(blocked('open:BAD_NAME', 'syscall(SYS_open, path, 0, 0)'))
        check_source('syscall(451, fd, range, stats, flags);')
        for source in ('syscall(294, 0);', 'syscall(dynamic, 0);', 'asm("syscall");',
                       'syscall(SYS_inotify_init, 0);', 'execve(path, argv, envp);'):
            with self.subTest(source=source), self.assertRaises(ValueError):
                check_source(source)

    def test_order_and_every_excluded_label_remain_visible(self):
        cases = [{'label': label, 'expected_errno': 22} for label in
                 ('open:A', 'inotify_init1:X', 'close:C', 'stat:D')]
        blocks = [(cases[0]['label'], ''), (cases[1]['label'], ''),
                  (cases[2]['label'], 'int x = inotify_init();'), (cases[3]['label'], '')]
        kept, rejected, retained = selected(blocks, cases)
        self.assertEqual([r['label'] for r in kept], ['open:A', 'stat:D'])
        self.assertEqual([label for label, _ in retained], ['open:A', 'stat:D'])
        self.assertEqual([r['label'] for r in rejected], ['inotify_init1:X', 'close:C'])


if __name__ == '__main__':
    unittest.main()
