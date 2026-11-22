from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from stage_lane import git, initialize_git, pristine_copy


class PristineTests(unittest.TestCase):
    def test_neutral_fresh_git_without_objects_or_relationships(self):
        with TemporaryDirectory(dir=Path.home()) as tmp:
            top = Path(tmp)
            src = top / "source"
            src.mkdir()
            (src / "src").write_text("common source\n")
            initialize_git(src)
            out = top / "target"
            pristine_copy(src, out, "codex/opaque")
            self.assertEqual(git(src, "rev-parse", "HEAD"), git(out, "rev-parse", "HEAD"))
            self.assertEqual(git(out, "remote"), b"")
            self.assertEqual(git(out, "rev-list", "--all", "--count"), b"1\n")
            self.assertFalse((out / ".git/objects/info/alternates").exists())
            self.assertNotEqual((src / "src").stat().st_ino, (out / "src").stat().st_ino)
            (src / "new-secret").write_text("not staged\n")
            with self.assertRaisesRegex(ValueError, "clean"):
                pristine_copy(src, top / "next", "codex/other")
