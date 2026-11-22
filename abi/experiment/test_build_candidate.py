"""Pure checks use inert synthetic roots; they never open a participant lane."""

import os
from pathlib import Path
import tempfile
import unittest

from build_candidate import classify_build, snapshot


class CandidateSnapshotTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(dir=Path.home())
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.source = self.root / "source"
        self.source.mkdir()
        self.copy = self.root / "copy"
        self.copy.mkdir()
        (self.source / "kernel/src").mkdir(parents=True)
        (self.source / "Cargo.toml").write_text("[workspace]\n")

    def test_copies_uncommitted_file_but_not_treatment_cache_or_history(self):
        candidate = self.source / "kernel/src/new.rs"
        candidate.write_text("fn new() {}\n")
        candidate.chmod(0o755)
        for folder in (".git", "reference", "target", ".cargo"):
            (self.source / folder).mkdir()
            (self.source / folder / "ignore").write_text("private\n")
        files = snapshot(self.source, self.copy)
        result = self.copy / "kernel/src/new.rs"
        self.assertEqual(result.read_bytes(), candidate.read_bytes())
        self.assertNotEqual(result.stat().st_ino, candidate.stat().st_ino)
        self.assertTrue(result.stat().st_mode & 0o100)
        self.assertEqual(files, {"Cargo.toml", "kernel/src/new.rs"})
        for name in (".git", "reference", "target", ".cargo"):
            self.assertFalse((self.copy / name).exists())

    def test_private_tests_and_additional_source_paths_are_ordinary_inputs(self):
        # Subjects in both arms may explicitly write a reference probe or add
        # a source include. Their mere presence must not invalidate a trial.
        (self.source / "my-check.c").write_text("int main(void){return 0;}\n")
        (self.source / "shared").mkdir()
        (self.source / "shared/types.rs").write_text("pub type Count = u32;\n")
        (self.source / "kernel/src/target").mkdir()
        (self.source / "kernel/src/target/mod.rs").write_text("// ordinary module\n")
        files = snapshot(self.source, self.copy)
        self.assertTrue({"my-check.c", "shared/types.rs", "kernel/src/target/mod.rs"} <= files)
        self.assertEqual((self.copy / "shared/types.rs").read_bytes(),
                         (self.source / "shared/types.rs").read_bytes())

    def test_refuses_link_in_source_scope_not_rewritten_bytes(self):
        (self.source / "kernel/src/outside.rs").symlink_to(self.root / "outside")
        with self.assertRaisesRegex(ValueError, "physical"):
            snapshot(self.source, self.copy)

    def test_refuses_unshared_path_with_a_second_hardlink(self):
        external = self.root / "outside"
        external.write_text("inert external fixture")
        os.link(external, self.source / "kernel/src/outside.rs")
        with self.assertRaisesRegex(ValueError, "physical"):
            snapshot(self.source, self.copy)

    def test_unexpected_source_is_not_silently_dropped(self):
        (self.source / "other").mkdir()
        (self.source / "other/input").write_bytes(b"extra source data")
        self.assertIn("other/input", snapshot(self.source, self.copy))
        self.assertEqual((self.copy / "other/input").read_bytes(), b"extra source data")


class CandidateFailureTests(unittest.TestCase):
    def test_local_rust_source_error_is_candidate_failure(self):
        out = (b"error[E0308]: mismatched types\n"
               b" --> kernel/src/main.rs:12:7\n"
               b'error: could not compile `tk-kernel` (bin "thekernel") due to 1 previous error\n')
        status, _ = classify_build(101, out, {"kernel/src/main.rs"})
        self.assertEqual(status, "candidate_failure")
        for status in (1, 122, 124, 126, 127):
            with self.subTest(status=status):
                self.assertEqual(classify_build(status, out, {"kernel/src/main.rs"})[0],
                                 "infrastructure_error")
        self.assertEqual(classify_build(101, out, set())[0], "infrastructure_error")

    def test_generic_cargo_exit_is_unattributed(self):
        for output in (b"error: failed to load dependency\n", b"internal compiler error\n"):
            self.assertEqual(classify_build(101, output, set())[0], "infrastructure_error")


if __name__ == "__main__":
    unittest.main()
