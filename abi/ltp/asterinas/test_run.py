"""Targeted checks for the Asterinas guest identity readout."""
import unittest

from run import expected_uts


class GuestIdentityTests(unittest.TestCase):
    def test_uses_uname_a_fields_not_uname_srm_layout(self):
        self.assertTrue(expected_uts('Linux asterinas 5.13.0 #1 SMP x86_64 GNU/Linux\n'))
        self.assertFalse(expected_uts('Linux 5.13.0 x86_64\n'))

    def test_rejects_other_kernel_release_and_architecture(self):
        self.assertFalse(expected_uts('Linux asterinas 7.2.3 #1 SMP x86_64 GNU/Linux\n'))
        self.assertFalse(expected_uts('Linux asterinas 5.13.0 #1 SMP aarch64 GNU/Linux\n'))


if __name__ == '__main__':
    unittest.main()
