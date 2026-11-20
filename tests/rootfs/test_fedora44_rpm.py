"""The RPM payload gate requires both exact bytes and authenticated signatures."""
import hashlib
import os
from pathlib import Path
import subprocess
import unittest

from tests.support import repo_root, test_tmpdir


class FedoraRPMPinTests(unittest.TestCase):
    def verify(self, *, valid_bytes: bool, exit_status: int):
        with test_tmpdir() as directory:
            root = Path(directory)
            rpm = root / "package.rpm"
            rpm.write_bytes(b"fixture bytes; signature verifier is the external dependency")
            digest = hashlib.sha256(rpm.read_bytes()).hexdigest() if valid_bytes else "0" * 64
            rpmkeys = root / "rpmkeys"
            rpmkeys.write_text(
                "#!/bin/sh\n"
                'printf "%s\\n" "$@" > "$RPMKEYS_ARGUMENTS"\n'
                'exit "$RPMKEYS_STATUS"\n'
            )
            rpmkeys.chmod(0o755)
            arguments = root / "arguments"
            result = subprocess.run(
                ["bash", "-c", 'source "$1"; fedora44_verify_rpm "$2" "$3"', "verify",
                 str(repo_root() / "tools/build/lib/fedora44-rpm.sh"), str(rpm), digest],
                env={**os.environ, "PATH": str(root) + os.pathsep + os.environ["PATH"],
                     "FEDORA44_RPMDB": str(root / "private-rpmdb"),
                     "RPMKEYS_ARGUMENTS": str(arguments), "RPMKEYS_STATUS": str(exit_status)},
                capture_output=True, text=True, check=False,
            )
            return result, arguments.read_text().splitlines() if arguments.exists() else [], root

    def test_matching_bytes_do_not_override_a_signature_failure(self):
        result, args, root = self.verify(valid_bytes=True, exit_status=1)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(args, ["--define", "_pkgverify_level all", "--dbpath",
                                str(root / "private-rpmdb"), "--checksig", str(root / "package.rpm")])

    def test_a_signature_cannot_override_a_wrong_byte_pin(self):
        result, args, _ = self.verify(valid_bytes=False, exit_status=0)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("pinned bytes", result.stderr)
        self.assertFalse(args)


if __name__ == "__main__":
    unittest.main()
