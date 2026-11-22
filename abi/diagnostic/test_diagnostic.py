import tempfile
import unittest
from pathlib import Path

from derive import canonical, fixture_blocks, generate_fixtures, generate_controls
from read import PARTIAL, CaptureError, Result, read_capture, report
from compare import Case


class GeneratorTests(unittest.TestCase):
    def test_all_ordered_argument_expressions_and_cleanup_blocks_are_kept(self):
        source, controls, registry = canonical()
        blocks = fixture_blocks(source, registry)
        actual = generate_fixtures(source, registry)
        self.assertEqual(len(blocks), 435)
        # Keep the original cohort and the separately calibrated additions
        # distinct; adding new cases must never silently replace old ones.
        self.assertEqual(sum(label.partition(':')[0] not in {'cachestat', 'getcwd'}
                             for label, _ in blocks), 423)
        cursor = 0
        for index, ((label, block), case) in enumerate(zip(blocks, registry['cases'])):
            self.assertEqual(label, case['label'])
            definition = f'static int diagnostic_{index}(void) {{\n{block}\n    return 0;\n}}'
            position = actual.index(definition, cursor)
            cursor = position + len(definition)
            self.assertIn(f'{{"{label}", diagnostic_{index}}},', actual)
        # Not merely the label: retain the actual path, flags and mode values.
        self.assertIn('syscall(SYS_open, (const char *)1, 0x10040, 0)', actual)
        derived_controls = generate_controls(controls)
        self.assertIn(controls.split('\nint main(void) {\n')[0], derived_controls)
        for label in ('rt_sigtimedwait', 'fd_table', 'pwrite64', 'fchdir'):
            self.assertIn(f'{{"{label}", diagnostic_', derived_controls)

    def test_declared_cohort_size_is_independent_of_the_loaded_registry(self):
        from derive import require_count
        require_count([1, 2], 2)
        for cases, n in (([], 0), ([1], 2), ([1, 2], 1)):
            with self.subTest(n=n), self.assertRaises(ValueError):
                require_count(cases, n)

    def test_rejects_registry_order_or_unknown_body_shape(self):
        source, _, registry = canonical()
        changed = {'cases': list(reversed(registry['cases']))}
        with self.assertRaises(ValueError):
            generate_fixtures(source, changed)
        with self.assertRaises(ValueError):
            head, body = source.split('\nint main(void) {\n', 1)
            generate_fixtures(head + '\nint main(void) {\n' + body.replace('\n    }\n', '\n    } broken\n', 1), registry)

    def test_partial_bindings_only_use_the_reviewed_input_resources(self):
        source, _, registry = canonical()
        blocks = dict(fixture_blocks(source, registry))
        for label, requirements in PARTIAL.items():
            block = blocks[label]
            self.assertIn('prepare_fds(0)', block)
            self.assertNotIn('pipe(', block)
            self.assertNotIn('tmpfile(', block)
            if label.startswith('rt_sigtimedwait:'):
                self.assertEqual(requirements, ('rt_sigtimedwait',))
                self.assertIn('prepare_wait_signal(&wait_signal)', block)
                self.assertNotIn('open(', block)
            else:
                self.assertEqual(requirements, ('fchdir', 'fd_table'))
                self.assertIn('syscall(SYS_fchdir,', block)


class CaptureTests(unittest.TestCase):
    def make(self, directory, status, stdout):
        kind, code = status.split('=')
        wait = int(code) << 8 if kind == 'exit' else int(code)
        (directory / 'status').write_text(f'DIAG_CASE 0000 open:EMPTY_NAME {status} wait={wait}\nDIAG_COMPLETE 1\n')
        (directory / '0000.stdout').write_text(stdout)
        (directory / '0000.stderr').write_bytes(b'')

    def test_setup_cleanup_and_premature_exit_are_not_observed(self):
        obs = 'ERRNO_OBS open:EMPTY_NAME rc=-1 errno=2\n'
        fail = 'ERRNO_SETUP_ERROR open:EMPTY_NAME\n'
        for status, out, overall, expected in (
            ('exit=0', obs, 0, 'observed'),
            ('exit=1', fail, 1, 'unexercised'),
            ('exit=1', obs + fail, 1, 'cleanup-error'),
            ('exit=0', '', 0, 'invalid'),
            ('exit=1', '', 1, 'invalid'),
            ('signal=11', obs, 1, 'invalid'),
            ('timeout=9', '', 1, 'invalid'),
        ):
            with self.subTest(status=status, out=out), tempfile.TemporaryDirectory() as folder:
                path = Path(folder)
                self.make(path, status, out)
                row, = read_capture(path, overall, ('open:EMPTY_NAME',))
                self.assertEqual(row.kind, expected)
                self.assertEqual(row.value, 2 if expected == 'observed' else None)

    def test_require_complete_order_and_actual_outer_status(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)
            self.make(path, 'exit=1', '')
            with self.assertRaises(CaptureError):
                read_capture(path, 0, ('open:EMPTY_NAME',))
            with self.assertRaises(CaptureError):
                read_capture(path, 1, ('open:UNKNOWN',))
            (path / 'status').write_text('DIAG_CASE 0000 open:EMPTY_NAME exit=1 wait=256\n')
            with self.assertRaises(CaptureError):
                read_capture(path, 1, ('open:EMPTY_NAME',))

    def test_failed_control_never_salvages_unknown_prerequisites(self):
        labels = ('rt_sigtimedwait:WRONG_SIGSET_SIZE', 'open:EMPTY_NAME', 'fchdir:MISSING_FD')
        reference = [Result(label, 'exit=0', 'observed', value) for label, value in zip(labels, (22, 2, 9))]
        target = [*reference[:2], Result(labels[2], 'exit=1', 'unexercised')]
        cases = {r.label: Case(r.value) for r in reference}
        controls = [Result(label, 'exit=0', 'control-pass') for label in ('rt_sigtimedwait', 'fd_table', 'pwrite64', 'fchdir')]
        failed = [*controls[:2], Result('pwrite64', 'exit=1', 'control-fail'), controls[3]]
        result = report(cases, reference, target, controls, failed)
        self.assertFalse(result['complete_diagnostic_comparison'])
        self.assertEqual(result['counts'], {'numeric-match': 1, 'failed-or-unreviewed-prerequisite': 1, 'unexercised': 1})
        raw = result['raw_numeric_not_validated_coverage']
        self.assertEqual(raw['counts'], {'numeric-match': 2, 'no-paired-numeric': 1})
        self.assertEqual(raw['no_pair_by_state'], {'linux=observed,target=unexercised': 1})
        self.assertFalse(report(cases, reference, target, failed, controls)['linux_calibrated'])


if __name__ == '__main__':
    unittest.main()
