"""Focused checks for the separate prerequisite diagnostic policy."""
import unittest

from prereq import CaptureError, Outcome, classify, fixture_policy


class PrerequisitePolicyTests(unittest.TestCase):
    def test_full_table_is_not_ordinary_descriptor_use(self):
        self.assertEqual(
            fixture_policy('dup:MISSING_FD', 'if (prepare_fds(0))\nint dup_target = dup(1);'),
            ('dup_target', ()),
        )
        self.assertEqual(
            fixture_policy('dup:FULL_TABLE', 'if (prepare_fds(1))\nint dup_target = dup(1);'),
            ('dup_target', ('fd_table',)),
        )

    def test_controls_bind_to_actual_operation_or_setup(self):
        self.assertEqual(
            fixture_policy('getcwd:SHORT_BUFFER', 'if (prepare_fds(0))\nif (fchdir(saved_cwd))'),
            ('saved_cwd', ('fchdir',)),
        )
        self.assertEqual(
            fixture_policy('lseek:UNSEEKABLE_FD', 'if (pipe(seek_pipe))\nif (prepare_fds(0))'),
            ('seek_pipe', ('pwrite64',)),
        )
        self.assertEqual(
            fixture_policy('rt_sigtimedwait:BAD_SIZE',
                           'if (prepare_fds(0))\nif (prepare_wait_signal(&wait_signal))'),
            ('wait_signal', ('rt_sigtimedwait',)),
        )
        self.assertEqual(fixture_policy('pwrite64:BAD_OFFSET', 'if (prepare_fds(0))'),
                         ('none', ('pwrite64',)))

    def test_unknown_or_ambiguous_fd_setup_fails(self):
        for source in ('', 'if (prepare_fds(42))', 'if (prepare_fds(0))\nif (prepare_fds(1))'):
            with self.subTest(source=source), self.assertRaises(CaptureError):
                fixture_policy('dup:INVALID_FD', source)

    def test_only_usable_control_qualified_results_can_match_or_differ(self):
        self.assertEqual(classify('observed', 9, 9, (), set(), True), Outcome.MATCH)
        self.assertEqual(classify('observed', 9, 38, (), set(), True), Outcome.DIFFERENCE)
        self.assertEqual(classify('observed', 9, 9, ('fd_table',), set(), True), Outcome.BLOCKED)
        self.assertEqual(classify('observed', 9, 9, (), set(), False), Outcome.REFERENCE)
        self.assertEqual(classify('cleanup-error', 9, 9, (), set(), True), 'cleanup-error')
        self.assertEqual(classify('unexercised', 9, None, ('fd_table',), set(), True), 'unexercised')


if __name__ == '__main__':
    unittest.main()
