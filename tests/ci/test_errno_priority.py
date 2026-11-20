import copy
import errno
import unittest

from tools.ci.errno_priority import expected_errnos, scenarios, validate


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
