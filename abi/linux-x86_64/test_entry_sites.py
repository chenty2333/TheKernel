import unittest

from entry_sites import bind, index_source, parse_table, scan_contract


def line(number, path="native.c"):
    return f"{path}:{number}"


def model(ident, *checks):
    return {"id": ident, "errno_model": {"source": "native.c:1", "checks": list(checks)}}


def check(ident, errno, source, **fields):
    return {"id": ident, "errno": errno, "source": source, **fields}


class EntrySitesTests(unittest.TestCase):
    def test_native_table_uses_symbol_not_name_filters_x32_and_groups_ni(self):
        table = parse_table("4 common stat sys_newstat\n134 64 uselib\n156 64 _sysctl sys_ni_syscall\n"
                            "471 common rseq_slice_yield sys_rseq_slice_yield\n512 x32 compat compat_sys_x\n")
        groups = bind([model("linux-stat"), model("linux-explicit-enosys"), model("linux-rseq-slice-disabled")], table)
        self.assertEqual([e.number for e in groups["linux-explicit-enosys"]], [134, 156])
        self.assertEqual(groups["linux-stat"][0].symbol, "sys_newstat")
        self.assertEqual(groups["linux-rseq-slice-disabled"][0].number, 471)
        self.assertEqual(len(table), 4)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            parse_table("4 common stat sys_newstat\n4 64 probe sys_probe\n")
        with self.assertRaisesRegex(ValueError, "binding"):
            bind([model("linux-stale")], table)

    def test_only_exact_bound_native_body_and_literal_returns_are_counted(self):
        source = """SYSCALL_DEFINE0(stat) { return -EIO; }
COMPAT_SYSCALL_DEFINE0(newstat) { return -EIO; }
static long helper(void) { return -EIO; }
SYSCALL_DEFINE2(newstat, int, a, int, b)
{
    /* } return -EIO; */
    const char *s = "} return -EIO;";
    if (s) { return /* lexical gap */ -EWOULDBLOCK; }
    if (a) return
      -EFAULT;
    return helper();
}
SYSCALL_DEFINE0(other) { return -EIO; }
"""
        table = parse_table("4 common stat sys_newstat\n")
        spec = model("linux-stat", check("alias", "EAGAIN", line(8)),
                     check("wrong_number", "EIO", line(8)),
                     check("wrong_location", "EWOULDBLOCK", line(2)),
                     check("copyout", "EFAULT", line(2), report_at=line(10)))
        row = scan_contract(spec, table, index_source("native.c", source))
        self.assertEqual(row["status"], "scanned-entry")
        self.assertEqual(row["entry_literal_sites"], 2)
        self.assertIsNone(row["full_path_sites"])
        self.assertEqual([(s["at"], s["errno_number"], s["candidate_checks"]) for s in row["sites"]],
                         [("native.c:8", 11, ["alias"]), ("native.c:9-10", 14, ["copyout"])])

    def test_delegating_wrapper_zero_is_not_a_path_denominator(self):
        table = parse_table("1 common write sys_write\n")
        row = scan_contract(model("linux-write"), table,
                            index_source("native.c", "SYSCALL_DEFINE0(write) { return delegate(); }"))
        self.assertEqual(row["entry_literal_sites"], 0)
        self.assertIsNone(row["full_path_sites"])

    def test_multiple_conditional_and_missing_definitions_are_unresolved(self):
        table = parse_table("1 common write sys_write\n")
        for source, reason in (
            ("#ifdef CONFIG_WR\nSYSCALL_DEFINE0(write) { return -EIO; }\n#endif\n", "preprocessor"),
            ("SYSCALL_DEFINE0(write) {\n#if MAYBE\n return -EIO;\n#endif\n }\n", "preprocessor"),
            ("SYSCALL_DEFINE0(write) {}\nSYSCALL_DEFINE0(write) {}\n", "multiple-definitions"),
            ("COMPAT_SYSCALL_DEFINE0(write) {}\n", "missing-definition"),
        ):
            with self.subTest(reason=reason):
                row = scan_contract(model("linux-write"), table, index_source("native.c", source))
                self.assertEqual(row["status"], "unresolved")
                self.assertEqual(row["reason"], reason)
                self.assertIsNone(row["entry_literal_sites"])

    def test_disabled_rseq_uses_the_actual_ni_body_and_conditional_reference(self):
        table = parse_table("471 common rseq_slice_yield sys_rseq_slice_yield\n")
        source = "asmlinkage long sys_ni_syscall(void);\nasmlinkage long sys_ni_syscall(void) { return -ENOSYS; }\n"
        spec = model("linux-rseq-slice-disabled", check("off", "ENOSYS", "kernel/sys_ni.c:2"))
        index = index_source("kernel/sys_ni.c", source)
        self.assertEqual(scan_contract(spec, table, index)["status"], "unresolved")
        index = index_source("kernel/sys_ni.c", source + "COND_SYSCALL(rseq_slice_yield);\n")
        index.add(index_source("arch/x86/kernel/process.c", "SYSCALL_DEFINE0(ni_syscall) { return -ENOSYS; }\n"))
        row = scan_contract(spec, table, index)
        self.assertEqual(row["profile_source"], "kernel/sys_ni.c:3")
        self.assertEqual(row["effective_symbol"], "sys_ni_syscall")
        self.assertEqual(row["sites"][0]["at"], "kernel/sys_ni.c:2")
        self.assertEqual(row["sites"][0]["candidate_checks"], ["off"])

    def test_direct_native_ni_uses_x64_syscall_macro_not_generic_function(self):
        table = parse_table("134 64 uselib\n156 64 _sysctl sys_ni_syscall\n")
        index = index_source("kernel/sys_ni.c", "asmlinkage long sys_ni_syscall(void) { return -ENOSYS; }\n")
        index.add(index_source("arch/x86/kernel/process.c", "SYSCALL_DEFINE0(ni_syscall) { return -ENOSYS; }\n"))
        spec = model("linux-explicit-enosys", check("native_ni", "ENOSYS", "arch/x86/kernel/process.c:1"))
        row = scan_contract(spec, table, index)
        self.assertEqual(row["effective_symbol"], "__x64_sys_ni_syscall")
        self.assertEqual([site["at"] for site in row["sites"]], ["arch/x86/kernel/process.c:1"])
        self.assertEqual(row["sites"][0]["candidate_checks"], ["native_ni"])

    def test_only_known_native_architecture_can_remove_an_inactive_body(self):
        table = parse_table("1 common write sys_write\n")
        source = """#ifdef CONFIG_X86_64
SYSCALL_DEFINE0(write) {
#if 0
    return -EIO;
#endif
    return -EBADF;
}
#else
    SYSCALL_DEFINE0(write) { return -EFAULT; }
#endif
"""
        row = scan_contract(model("linux-write"), table, index_source("native.c", source))
        self.assertEqual(row["status"], "scanned-entry")
        self.assertEqual([site["errno"] for site in row["sites"]], ["EBADF"])
        row = scan_contract(model("linux-write"), table, index_source("native.c", source.replace("#else", "#elif OTHER")))
        self.assertEqual(row["status"], "unresolved")


if __name__ == "__main__":
    unittest.main()
