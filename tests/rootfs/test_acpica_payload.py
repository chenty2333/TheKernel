"""Exercise the ACPICA build cache offline with a tiny source archive."""

import hashlib
import os
from pathlib import Path
import re
import subprocess
import tarfile
import unittest

from tests.support import repo_root, test_tmpdir


class AcpicaPayloadTests(unittest.TestCase):
    def test_cache_rebuilds_when_compiler_producer_or_binary_changes(self):
        with test_tmpdir() as directory:
            root = Path(directory)
            (root / "tools" / "build").mkdir(parents=True)
            (root / "tools" / "product_state.py").symlink_to(repo_root() / "tools/product_state.py")
            builder = root / "tools/build/build-acpica-payload.sh"
            recipe = (repo_root() / "tools/build" / builder.name).read_text()
            version = re.search(r"^VERSION=(\d+)$", recipe, re.MULTILINE).group(1)
            source = root / f"acpica-unix-{version}"
            source.mkdir()
            (source / "LICENSE.BSD-3-Clause").write_text("test license\n")
            (source / "main.c").write_text(
                '__attribute__((used)) const char tag[] = BUILD_TAG;\n'
                'void _start(void) { for (;;) {} }\n'
            )
            (source / "Makefile").write_text(
                "iasl acpidump:\n"
                "\tmkdir -p generate/unix/bin\n"
                "\t$(CC) -nostdlib -no-pie main.c -o generate/unix/bin/$@\n"
            )
            cache = root / "cache"
            cache.mkdir()
            archive = cache / f"{source.name}.tar.gz"
            with tarfile.open(archive, "w:gz") as tar:
                tar.add(source, arcname=source.name)
            digest = hashlib.sha256(archive.read_bytes()).hexdigest()
            builder.write_text(re.sub(r"^DIGEST=.+$", f"DIGEST={digest}", recipe, flags=re.MULTILINE))
            state = root / "state"
            output = state / "guest-tools" / "acpica"
            env = {**os.environ, "THEKERNEL_STATE_DIR": str(state),
                   "THEKERNEL_SOURCE_CACHE": str(cache)}

            def compiler(tag):
                path = root / tag
                path.write_text(f'#!/bin/sh\nexec gcc \'-DBUILD_TAG="{tag}"\' "$@"\n')
                path.chmod(0o755)
                return path

            def build(cc):
                return subprocess.run(
                    ["bash", str(builder), "--output", str(output), "--cc", str(cc)],
                    check=True, capture_output=True, text=True, env=env,
                )

            first, second = compiler("first-compiler"), compiler("second-compiler")
            build(first)
            self.assertTrue(b"first-compiler" in (output / "iasl").read_bytes())
            self.assertNotIn("main.c", build(first).stdout)
            build(second)
            self.assertTrue(b"second-compiler" in (output / "iasl").read_bytes())

            with builder.open("a") as script:
                script.write("\n# changed producer\n")
            self.assertIn("main.c", build(second).stdout)
            (state / "acpica-tools" / source.name / "generate/unix/bin/iasl").unlink()
            self.assertIn("main.c", build(second).stdout)
            self.assertTrue(b"second-compiler" in (output / "iasl").read_bytes())
