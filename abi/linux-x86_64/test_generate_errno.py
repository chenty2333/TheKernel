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


class FollowupCohortTests(unittest.TestCase):
    def test_memfd_zero_flags_cohort_reuses_length_errno_without_changing_default(self):
        import json
        import tempfile
        from pathlib import Path
        import generate_errno as generator

        contracts = generator.load_contracts()
        default_source = generator.generate(contracts, standalone=True)
        default_registry = generator.registry_for(contracts)["cases"]
        label = "memfd_create:LONG_MEMFD_NAME_WITH_ZERO_FLAGS"
        name = '"' + "x" * 250 + '"'
        self.assertIn(f"syscall(SYS_memfd_create, {name}, 8)", default_source)
        self.assertNotIn(label, default_source)
        self.assertEqual(len(default_registry), 435)
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "memfd.c"
            registry = Path(directory) / "memfd.json"
            argv = ["generate_errno.py", "--output", str(source), "--registry", str(registry)]
            with patch.object(sys, "argv", [*argv, "--cohort", "memfd-name-flags-zero"]):
                generator.main()
            text = source.read_text()
            self.assertEqual(json.loads(registry.read_text())["cases"],
                             [{"label": label, "expected_errno": 22}])
            self.assertIn(f"syscall(SYS_memfd_create, {name}, 0)", text)
            self.assertIn("prepare_fds(0)", text)
            self.assertIn("close_unexpected_fd(rc)", text)
            self.assertEqual(text.count("syscall(SYS_memfd_create,"), 1)
            self.assertNotIn("prepare_fds(1)", text)
            before = (source.read_bytes(), registry.read_bytes())
            with patch.object(sys, "argv", [*argv, "--cohort", "memfd-name-flags-zero",
                                            "--contract", "linux-memfd_create"]), redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    generator.main()
            self.assertEqual((source.read_bytes(), registry.read_bytes()), before)

    def test_selected_fixture_library_instantiates_only_needed_state(self):
        import generate_errno as generator
        selected = generator.select_contracts(
            generator.load_contracts(), ["linux-cachestat", "linux-getcwd"],
        )
        source = generator.generate(selected, standalone=True, selective=True)
        defines = {line for line in source.splitlines()
                   if line.startswith("#define ERRNO_NEED_")}
        self.assertEqual(defines, {"#define ERRNO_NEED_scratch"})
        self.assertIn("#define ERRNO_SELECTED_FIXTURES\n", source)
        self.assertNotIn("-Wunused", source)
        self.assertNotIn("__attribute__((unused))", source)

    def test_selected_fixture_library_keeps_transitive_helper_dependencies(self):
        import generate_errno as generator
        contracts = generator.load_contracts()
        for name, required in (
            ("linux-rt_sigtimedwait", {"wait_signal", "wait_sigset"}),
            ("linux-wait4", {"child"}),
            ("linux-socketpair", {"close_pair", "close_unexpected_fd"}),
            ("linux-sigaltstack", {"small_altstack", "scratch"}),
            ("linux-readv", {"negative_iov", "scratch"}),
        ):
            with self.subTest(name=name):
                source = generator.generate(generator.select_contracts(contracts, [name]),
                                            standalone=True, selective=True)
                for feature in required:
                    self.assertIn(f"#define ERRNO_NEED_{feature}\n", source)

    def test_default_and_control_renderings_keep_the_original_library_text(self):
        import generate_errno as generator
        default = generator.generate(generator.load_contracts(), standalone=True)
        controls = generator.generate_controls()
        for source in (default, controls):
            self.assertNotIn("ERRNO_SELECTED_FIXTURES", source)
            self.assertNotIn("ERRNO_NEED_", source)
        self.assertIn("static int prepare_wait_signal(", default)
        with self.assertRaises(ValueError):
            generator.generate(generator.load_contracts(), selective=True)

    def test_exact_selector_preserves_spec_order_and_default_is_all(self):
        import generate_errno as generator
        contracts = generator.load_contracts()
        self.assertEqual(generator.select_contracts(contracts, None), contracts)
        selected = generator.select_contracts(
            contracts, ["linux-cachestat", "linux-getcwd"],
        )
        self.assertEqual([row["id"] for row in selected],
                         ["linux-getcwd", "linux-cachestat"])

    def test_selector_rejects_unknown_duplicate_and_empty_requests(self):
        import generate_errno as generator
        contracts = generator.load_contracts()
        for names in (["getcwd"], ["linux-no-such-call"], ["linux-read"],
                      ["linux-getcwd", "linux-getcwd"], []):
            with self.subTest(names=names), self.assertRaises(ValueError):
                generator.select_contracts(contracts, names)

    def test_new_cohort_is_bounded_and_uses_the_same_observation_path(self):
        import generate_errno as generator
        selected = [c for c in generator.load_contracts()
                    if c["id"] in {"linux-getcwd", "linux-cachestat"}]
        cases = {name: inputs for name, inputs in generator.probe_cases(selected)}
        self.assertEqual({name: len(inputs) for name, inputs in cases.items()},
                         {"getcwd": 3, "cachestat": 9})
        expected = generator.expected_errnos(selected)
        self.assertEqual(expected["getcwd:SHORT_CWD_BUFFER_AND_UNWRITABLE_CWD"], 34)
        self.assertEqual(expected["cachestat:MISSING_FD_AND_UNREADABLE_CACHE_RANGE"], 9)
        self.assertEqual(expected["cachestat:UNREADABLE_CACHE_RANGE_AND_NONZERO_CACHE_FLAGS"], 14)
        self.assertEqual(expected["cachestat:NONZERO_CACHE_FLAGS_AND_UNWRITABLE_CACHESTAT"], 22)
        source = generator.generate(selected, standalone=True)
        self.assertIn("const unsigned long cache_range[2] = {0, 1};", source)
        self.assertIn("syscall(451, regular_fd, cache_range, scratch, 1U)", source)
        self.assertEqual(source.count("FILE *regular_file = tmpfile();"), 5)
        self.assertIn("syscall(SYS_getcwd, (void *)1, 1UL)", source)
        self.assertEqual(source.count("char cwd_directory[] ="), 3)
        self.assertEqual(source.count("if (fchdir(saved_cwd)"), 3)
        self.assertNotIn("SYS_chroot", source)
        self.assertEqual(source.count('printf("ERRNO_OBS %s rc=%ld errno=%d'), 12)

    def test_legacy_case_projection_retains_423_ordered_inputs_and_expectations(self):
        import generate_errno as generator
        contracts = generator.load_contracts()
        legacy = [c for c in contracts if c["id"] not in {"linux-getcwd", "linux-cachestat"}]
        old_cases = generator.registry_for(legacy)["cases"]
        all_cases = generator.registry_for(contracts)["cases"]
        self.assertEqual(len(old_cases), 423)
        self.assertEqual(len(all_cases), 435)
        projection = [row for row in all_cases
                      if not row["label"].startswith(("getcwd:", "cachestat:"))]
        self.assertEqual(projection, old_cases)
        legacy_calls = [line.strip() for line in generator.generate(legacy).splitlines()
                        if "check_result(" in line]
        combined_calls = [line.strip() for line in generator.generate(contracts).splitlines()
                          if "check_result(" in line
                          and 'check_result("getcwd:' not in line
                          and 'check_result("cachestat:' not in line]
        self.assertEqual(combined_calls, legacy_calls)

    def test_selector_cli_is_fail_closed_and_does_not_change_outputs_on_error(self):
        import json
        import tempfile
        from pathlib import Path
        import generate_errno as generator
        with tempfile.TemporaryDirectory() as directory:
            source = Path(directory) / "selected.c"
            registry = Path(directory) / "selected.json"
            argv = ["generate_errno.py", "--output", str(source), "--registry", str(registry)]
            with patch.object(sys, "argv", [*argv, "--contract", "linux-cachestat",
                                            "--contract", "linux-getcwd"]):
                generator.main()
            data = json.loads(registry.read_text())
            self.assertEqual(len(data["cases"]), 12)
            self.assertIn("#define ERRNO_SELECTED_FIXTURES\n", source.read_text())
            before = (source.read_bytes(), registry.read_bytes())
            for names in (["linux-absent"], ["linux-getcwd", "linux-getcwd"]):
                request = [arg for name in names for arg in ("--contract", name)]
                with self.subTest(names=names), patch.object(sys, "argv", [*argv, *request]), redirect_stderr(io.StringIO()):
                    with self.assertRaises(SystemExit):
                        generator.main()
                self.assertEqual((source.read_bytes(), registry.read_bytes()), before)
            with patch.object(sys, "argv", ["generate_errno.py", "--output", str(source),
                                            "--controls", "--contract", "linux-getcwd"]), redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    generator.main()
            self.assertEqual((source.read_bytes(), registry.read_bytes()), before)


if __name__ == "__main__":
    unittest.main()
