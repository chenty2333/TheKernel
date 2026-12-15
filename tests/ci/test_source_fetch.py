"""Exercise source verification and mirror selection without the network."""
import hashlib
import os
from pathlib import Path
import subprocess
import unittest

from tests.support import repo_root, test_tmpdir


class SourceFetchTests(unittest.TestCase):
    def setUp(self):
        tmp = test_tmpdir()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.build = repo_root() / "tools/build"
        self.archive = self.root / "cached"
        self.calls = self.root / "calls"
        curl = self.root / "curl"
        curl.write_text("""#!/bin/bash
echo "$*" >> calls
while [[ $# -gt 0 && $1 != --output ]]; do shift; done
case "${!#}" in
    https://good) printf verified > "$2" ;;
    https://bad)  printf corrupted > "$2" ;;
    *)            printf partial > "$2"; exit 28 ;;
esac
""")
        curl.chmod(0o755)

    def shell(self, *args):
        env = dict(os.environ, PATH=f"{self.root}:{os.environ['PATH']}",
                   THEKERNEL_SOURCE_CACHE=str(self.root / "sources"), THEKERNEL_STATE_DIR=str(self.root))
        return subprocess.run(["bash", *args], cwd=self.root, env=env, timeout=10,
                              capture_output=True, text=True)

    def fetch(self, *urls):
        return self.shell("-euc", 'source "$0"; fetch_source cached "$@"',
                          self.build / "lib/fetch-source.sh", hashlib.sha256(b"verified").hexdigest(),
                          "90", *urls)

    def test_timeout_falls_back_and_verified_cache_works_offline(self):
        result = self.fetch("https://offline", "https://good")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.archive.read_bytes(), b"verified")
        self.assertEqual(self.fetch("https://offline").returncode, 0)
        self.assertEqual(len(self.calls.read_text().splitlines()), 2)

    def test_failed_downloads_do_not_publish_or_leave_temporary_files(self):
        result = self.fetch("https://offline", "https://bad")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("checksum mismatch for https://bad", result.stderr)
        self.assertFalse(list(self.root.glob("cached*")))

    def test_corrupt_cache_replaced_only_from_a_verified_source(self):
        self.archive.write_bytes(b"broken")
        self.assertNotEqual(self.fetch("https://bad").returncode, 0)
        self.assertEqual(self.archive.read_bytes(), b"broken")
        self.assertEqual(self.fetch("https://good").returncode, 0)
        self.assertEqual(self.archive.read_bytes(), b"verified")

    def test_builders_bound_every_attempt_and_use_distinct_busybox_sources(self):
        for args in [("build-rootfs.sh", "--arch", "x86", "--output", "image"),
                     ("build-linux-oracle.sh",)]:
            result = self.shell(self.build / args[0], *args[1:])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("fetch: FAIL", result.stderr)
        calls = self.calls.read_text().splitlines()
        self.assertEqual(len(calls), 3)
        self.assertIn("https://busybox.net/", calls[0])
        self.assertIn("https://sources.buildroot.net/busybox/", calls[1])
        for call, limit in zip(calls, (90, 90, 600)):
            self.assertIn("--proto =https", call)
            self.assertIn("--connect-timeout 10", call)
            self.assertIn(f"--max-time {limit} ", call)

    def test_user_tarball_mismatch_does_not_trigger_download(self):
        self.archive.write_bytes(b"broken")
        result = self.shell(self.build / "build-linux-oracle.sh", "--tarball", self.archive)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("checksum mismatch", result.stderr)
        self.assertFalse(self.calls.exists())
        self.assertEqual(self.archive.read_bytes(), b"broken")
