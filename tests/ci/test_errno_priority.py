import copy
import errno
import unittest

from tools.ci.errno_priority import expected_errnos, generate, scenarios, validate


class PriorityModelTests(unittest.TestCase):
    def setUp(self):
        self.rows = [
            dict(id="limit", arg="files", errno="EMFILE", when="no available slot",
                 source="fs/file.c:590", fixture="full_table"),
            dict(id="copy", arg="filename", errno="EFAULT", when="pathname unreadable",
                 source="fs/namei.c:198", report_at="fs/namei.c:4890", fixture="unreadable_name"),
        ]
        self.model = dict(scope="entry_subset", source="fs/open.c:1368", checks=self.rows)

    def test_report_order_can_differ_from_execution_order(self):
        validate("linux-openat", self.model)
        pair, = [pair for pair in scenarios(self.rows) if len(pair) == 2]
        self.assertEqual(pair[0]["errno"], "EMFILE")
        self.rows.reverse()
        pair, = [pair for pair in scenarios(self.rows) if len(pair) == 2]
        self.assertEqual(pair[0]["errno"], "EFAULT")

    def test_expected_values_derive_from_the_model_and_aliases_do_not_form_pairs(self):
        contract = {"id": "linux-openat", "errno_model": self.model}
        label = "openat:FULL_TABLE_AND_UNREADABLE_NAME"
        self.assertEqual(expected_errnos([contract])[label], errno.EMFILE)
        self.rows[0]["errno"] = "EAGAIN"
        self.rows[1]["errno"] = "EWOULDBLOCK"
        self.assertNotIn(label, expected_errnos([contract]))

    def test_unordered_is_not_a_priority_oracle(self):
        for row in self.rows:
            row["unordered"] = "concurrent_observation"
        validate("linux-openat", self.model)
        self.assertTrue(all(len(probe) == 1 for probe in scenarios(self.rows)))
        self.rows.pop()
        with self.assertRaisesRegex(ValueError, "adjacent alternatives"):
            validate("linux-openat", self.model)

    def test_schema_rejects_rows_without_a_meaningful_check(self):
        for delta in (dict(source="/fs/file.c:1"), dict(report_at="fs/open.c:0"),
                      dict(mask=3), dict(errno="EUNSPEC"), dict(arg="flags"),
                      dict(source="fs/file.c:5-1")):
            with self.subTest(delta=delta), self.assertRaises(ValueError):
                m = copy.deepcopy(self.model)
                m["checks"][0].update(delta)
                validate("linux-openat", m)
        with self.assertRaisesRegex(ValueError, "empty check list"):
            validate("linux-openat", dict(self.model, checks=[]))

    def test_standalone_stream_uses_neutral_records_and_has_no_guest_include(self):
        contract = {"id": "linux-openat", "errno_model": self.model}
        c = generate([contract], standalone=True)
        self.assertIn(
            'printf("ERRNO_OBS %s rc=%ld errno=%d\\n", "openat:FULL_TABLE",', c,
        )
        self.assertIn('puts("ERRNO_COMPLETE")', c)
        self.assertIn("ERRNO_SETUP_ERROR %s", c)
        self.assertNotIn('#include "../errno_priority_fixture.h"', c)

    def test_changing_dup_source_does_not_test_equality_of_two_live_fds(self):
        rows = [
            dict(id="same", arg="newfd", errno="EINVAL", when="equal descriptors",
                 source="fs/file.c:1432", fixture="same_dup_fd"),
            dict(id="source", arg="oldfd", errno="EBADF", when="missing source",
                 source="fs/file.c:1440", fixture="missing_source_fd"),
        ]
        validate("linux-dup3", dict(self.model, checks=rows))
        self.assertEqual(list(scenarios(rows)), [(rows[0],), (rows[1],)])

    def test_fixture_mask_requires_the_matching_operator(self):
        row = dict(id="flags", arg="flags", errno="EINVAL", when="two special bits",
                   source="fs/stat.c:752", fixture="statx_bad_sync")
        with self.assertRaisesRegex(ValueError, "fixture does not fit"):
            validate("linux-statx", dict(self.model, checks=[row]))
        row.update(mask=24576, mask_test="all_set")
        validate("linux-statx", dict(self.model, checks=[row]))

    def test_ppoll_supplies_mask_only_for_the_size_fixture(self):
        rows = [
            dict(id="size", arg="sigsetsize", errno="EINVAL", when="incorrect mask size",
                 source="kernel/signal.c:3286", fixture="wrong_sigset_size"),
            dict(id="fds", arg="ufds", errno="EFAULT", when="unreadable poll array",
                 source="fs/select.c:998", fixture="unreadable_pollfds"),
        ]
        c = generate([{"id": "linux-ppoll", "errno_model": dict(self.model, checks=rows)}])
        self.assertIn("SYS_ppoll, &ignored_pollfd, 1, immediate_timeout, &empty_sigset, 9", c)
        self.assertIn("SYS_ppoll, (void *)1, 1, immediate_timeout, NULL, 8", c)

    def test_socketpair_does_not_close_unpublished_descriptor_numbers(self):
        row = dict(id="family", arg="family", errno="EAFNOSUPPORT", when="invalid family",
                   source="net/socket.c:1590", fixture="invalid_socket_family")
        contract = {"id": "linux-socketpair", "errno_model": dict(self.model, checks=[row])}
        for standalone in (False, True):
            with self.subTest(standalone=standalone):
                c = generate([contract], standalone=standalone)
                self.assertIn("const long rc = syscall(SYS_socketpair", c)
                self.assertIn("if (rc == 0 && close_pair(result_pair)) return ", c)

    def test_socket_flag_fixture_preserves_a_valid_socket_type(self):
        row = dict(id="flags", arg="type", errno="EINVAL", when="unsupported flag",
                   source="net/socket.c:1742", fixture="invalid_socket_bits",
                   mask=526351, mask_test="outside")
        contract = {"id": "linux-socket", "errno_model": dict(self.model, checks=[row])}
        self.assertIn("SYS_socket, AF_UNIX, SOCK_STREAM | 0x10, 0", generate([contract]))

    def test_rt_sigtimedwait_keeps_blocked_pending_control_for_invalid_mask(self):
        rows = [
            dict(id="size", arg="sigsetsize", errno="EINVAL", when="wrong sigset size",
                 source="kernel/signal.c:3825", fixture="wrong_sigset_size"),
            dict(id="mask", arg="uthese", errno="EFAULT", when="unreadable wait set",
                 source="kernel/signal.c:3828", fixture="unreadable_wait_sigset"),
        ]
        contract = {"id": "linux-rt_sigtimedwait", "errno_model": dict(self.model, checks=rows)}
        # The mask-only, size-only, and combined probes all seed and clear
        # private signal state, also when the explicit input pointer is bad.
        c = generate([contract], standalone=True)
        self.assertEqual(c.count("if (prepare_wait_signal(&wait_signal))"), 3)
        self.assertEqual(c.count("if (restore_wait_signal(&wait_signal))"), 3)
        self.assertIn("SYS_rt_sigtimedwait, &wait_sigset, NULL, zero_time, 9", c)

    def test_pwrite64_uses_the_writable_end_of_the_nonseekable_pipe(self):
        row = dict(id="pipe", arg="fd", errno="ESPIPE", when="not positioned",
                   source="fs/read_write.c:796", fixture="nonseekable_fd")
        contract = {"id": "linux-pwrite64", "errno_model": dict(self.model, checks=[row])}
        c = generate([contract])
        self.assertIn("if (pipe(seek_pipe))", c)
        self.assertIn("SYS_pwrite64, seek_pipe[1], scratch, 0UL, 0L", c)
        self.assertIn("if (close_pair(seek_pipe))", c)

    def test_invalid_getrandom_flags_preserve_nonblocking_baseline(self):
        row = dict(id="flags", arg="flags", errno="EINVAL", when="unsupported flag",
                   source="drivers/char/random.c:1385", fixture="invalid_fd_flags",
                   mask=7, mask_test="outside")
        contract = {"id": "linux-getrandom", "errno_model": dict(self.model, checks=[row])}
        self.assertIn("SYS_getrandom, scratch, 1UL, 4 | 0x8", generate([contract]))

    def test_full_table_verification_and_returned_fd_cleanup_are_explicit(self):
        c = generate([{"id": "linux-openat", "errno_model": self.model}], standalone=True)
        self.assertIn("for (int slot = 0; slot < (int)small.rlim_cur; slot++)", c)
        self.assertIn("if (fcntl(slot, F_GETFD) < 0)", c)
        self.assertIn("if (rc >= 0 && close_unexpected_fd(rc))", c)
        self.assertIn("if (returns_fd && rc >= 0 && close_unexpected_fd(rc)) exit(EXIT_FAILURE);", c)
