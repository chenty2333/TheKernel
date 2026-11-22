import tempfile
from pathlib import Path
import unittest

import run


class OwnershipTests(unittest.TestCase):

    def test_exact_profile_proof_required(self):
        with tempfile.TemporaryDirectory() as name:
            p = Path(name)
            (p / 'raw').mkdir()
            err = p / 'raw/chown02.stderr'
            cases = [{'name': 'chown02'}]
            err.write_bytes(b'OWNERSHIP_CREDENTIALS_OK 0\n')
            run.require_profile(p, cases, 'root')
            with self.assertRaises(ValueError):
                run.require_profile(p, cases, 'nobody')
            err.write_bytes(err.read_bytes() * 2)
            with self.assertRaises(ValueError):
                run.require_profile(p, cases, 'root')

    def test_profiles_keep_arguments_and_sandbox_separate(self):
        root = run.ownership_oci(run.common.oci, 'root', 'chown02', [])
        nobody = run.ownership_oci(run.common.oci, 'nobody', 'chown01', [])
        self.assertEqual(root['process']['user'], {'uid': 0, 'gid': 0, 'additionalGids': [0]})
        self.assertEqual(nobody['process']['user'], {'uid': 65534, 'gid': 65534, 'additionalGids': [65534]})
        self.assertEqual(root['process']['capabilities']['effective'], run.CAPS)
        self.assertFalse(nobody['process']['capabilities']['effective'])
        self.assertTrue(root['process']['noNewPrivileges'])
        self.assertEqual(root['process']['args'][-2:], ['root', '/mnt/ltp-input/bin/chown02'])
        with self.assertRaises(ValueError):
            run.ownership_oci(run.common.oci, 'root', 'chown02', ['unexpected'])


if __name__ == '__main__':
    unittest.main()
