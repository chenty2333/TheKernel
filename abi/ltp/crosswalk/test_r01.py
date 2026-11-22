from pathlib import Path
import tempfile
import unittest

from r01 import differences, fixture_blocks


class OriginalEvidence(unittest.TestCase):
    def test_duplicate_comparison_lines_are_rejected(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / 'profiled.stdout'
            line = 'target-difference fd:BAD linux_rc=-1 linux_errno=9 target_rc=-1 target_errno=22\n'
            path.write_text('header\n' + line)
            self.assertEqual(differences(path)['fd:BAD'][0], 2)
            unsupported = line.replace('target-difference', 'target-unexpected-enosys')
            path.write_text(unsupported)
            self.assertEqual(differences(path)['fd:BAD'][1][0], 'target-unexpected-enosys')
            path.write_text(line + line)
            with self.assertRaisesRegex(ValueError, 'duplicate'):
                differences(path)

    def test_fixture_comparison_includes_setup_not_only_print_and_call(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / 'probe.c'
            source = ('    {\n        int fd = setup(1);\n        long rc = syscall(n, fd);\n'
                      '        if (printf("ERRNO_OBS %s rc=%ld errno=%d\\n", "fd:BAD", rc, errno) < 0) return 1;\n'
                      '    }\n')
            path.write_text(source)
            first = fixture_blocks(path)['fd:BAD']
            self.assertEqual(first[0], 4)
            path.write_text(source.replace('setup(1)', 'setup(2)'))
            self.assertNotEqual(first, fixture_blocks(path)['fd:BAD'])


if __name__ == '__main__':
    unittest.main()
