"""Pin ownership/order of privileged user segment-base installation.

Host tests cannot execute WRMSR or SWAPGS. These structural checks cover the
Rust/assembly boundary; guest TLS/segment ABI tests remain necessary.
"""
from __future__ import annotations

import re
import unittest

from tests.support import repo_root


X86 = repo_root() / "crates/ax/tk-axcpu/src/x86_64"


class UserSegmentEntryTests(unittest.TestCase):
    def test_rust_wrapper_does_not_preload_bases_owned_by_entry_assembly(self):
        source = (X86 / "uspace.rs").read_text()
        before_entry = source.split("pub fn run_with_return_hook(", 1)[1].split(
            "unsafe { enter_user(self) }", 1)[0]
        before_entry = re.sub(r"//[^\n]*", "", before_entry)
        self.assertNotRegex(before_entry, r"\bwrite_thread_pointer\s*\(")
        self.assertNotRegex(before_entry, r"\bKernelGsBase\s*::\s*write\s*\(")
        # The kernel's FS base still needs saving before its user overlay.
        self.assertRegex(before_entry, r"\bread_thread_pointer\s*\(")

    def test_entry_installs_each_base_after_its_selector(self):
        source = (X86 / "trap.S").read_text().split("enter_user:\n", 1)[1]
        instructions = [" ".join(line.split("#", 1)[0].split()) for line in source.splitlines()]
        writes = [i for i, instruction in enumerate(instructions) if instruction == "wrmsr"]
        self.assertEqual(len(writes), 2)
        fs_selector = instructions.index("mov fs, cx")
        fs_base = instructions.index("mov ecx, 0xc0000100")
        swap = instructions.index("swapgs")
        gs_selector = instructions.index("mov gs, cx")
        gs_base = instructions.index("mov ecx, 0xc0000101")
        restore = instructions.index("POP_GENERAL_REGS")
        self.assertEqual(sorted((fs_selector, fs_base, writes[0], swap,
                                 gs_selector, gs_base, writes[1], restore)),
                         [fs_selector, fs_base, writes[0], swap,
                          gs_selector, gs_base, writes[1], restore])
        self.assertEqual(instructions.count("swapgs"), 1)
        self.assertFalse(any("gs:" in instruction for instruction in instructions[swap + 1:]))


if __name__ == "__main__":
    unittest.main()
