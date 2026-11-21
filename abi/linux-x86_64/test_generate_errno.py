import io
import sys
import unittest
from contextlib import redirect_stderr
from unittest.mock import patch

from generate_errno import generate_controls, main


class ControlSourceTests(unittest.TestCase):
    def test_controls_use_the_shared_fixture_and_separate_output(self):
        source = generate_controls()
        self.assertIn("#define ERRNO_CONTROLS\n", source)
        self.assertIn("prepare_wait_signal(&state)", source)
        self.assertIn("prepare_fds(1)", source)
        self.assertIn('puts("ERRNO_CONTROLS_COMPLETE")', source)
        self.assertNotIn('printf("ERRNO_OBS ', source)
        for label in ("rt_sigtimedwait", "fd_table", "pwrite64", "fchdir"):
            self.assertIn(f'{{"{label}",', source)

    def test_modes_enforce_registry_usage(self):
        for args, message in (
            (("--controls", "--registry", "registry.json"), "does not accept --registry"),
            ((), "--registry is required"),
        ):
            stderr = io.StringIO()
            argv = ["generate_errno.py", "--output", "errno.c", *args]
            with self.subTest(args=args), patch.object(sys, "argv", argv), redirect_stderr(stderr):
                with self.assertRaises(SystemExit) as failure:
                    main()
                self.assertEqual(failure.exception.code, 2)
                self.assertIn(message, stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
