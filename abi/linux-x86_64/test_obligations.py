import unittest

from obligations import REVIEWED, obligations


def check(ident, errno, arg, **fields):
    return dict(id=ident, errno=errno, arg=arg, source="fs/mock.c:2", when="test condition", **fields)


def contract(name, *checks, scope="entry_subset", **fields):
    return {"id": f"linux-{name}", "errno_model": {
        "scope": scope, "source": "fs/mock.c:1", "checks": list(checks), **fields,
    }}


class ObligationsTests(unittest.TestCase):
    def test_counts_only_actual_emitted_single_and_ordered_pair_labels(self):
        model = contract("open",
                         check("flags", "EINVAL", "flags", fixture="create_directory",
                               mask=0x10040, mask_test="all_set"),
                         check("bad_name", "EFAULT", "filename", fixture="unreadable_name"),
                         check("empty_name", "ENOENT", "filename", fixture="empty_name"),
                         check("missing_mount", "ENOTDIR", "mount"))
        row, = obligations([model])
        conditions = {r["id"]: r for r in row["conditions"]}
        pairs = {(r["earlier"], r["later"]): r for r in row["pairs"]}
        self.assertEqual(len(pairs), 6)
        self.assertEqual(conditions["flags"]["label"], "open:CREATE_DIRECTORY")
        self.assertEqual(conditions["bad_name"]["label"], "open:UNREADABLE_NAME")
        self.assertEqual(conditions["missing_mount"]["status"], "unbound")
        self.assertEqual(conditions["missing_mount"]["reason"]["kind"], "not-implemented")
        self.assertEqual(pairs["flags", "bad_name"]["label"], "open:CREATE_DIRECTORY_AND_UNREADABLE_NAME")
        self.assertEqual(pairs["bad_name", "empty_name"]["status"], "incompatible")
        self.assertEqual(pairs["bad_name", "missing_mount"]["status"], "no-construction")
        self.assertEqual(pairs["bad_name", "missing_mount"]["unbound"], ["missing_mount"])

    def test_unordered_pairs_have_no_priority_and_equal_errno_has_no_discriminator(self):
        model = contract("access",
                         check("invalid_mode", "EINVAL", "mode", fixture="invalid_mode", mask=7,
                               mask_test="outside", unordered="inputs"),
                         check("bad_name", "EFAULT", "filename", fixture="unreadable_name", unordered="inputs"),
                         check("copy_again", "EFAULT", "other"))
        row, = obligations([model])
        pairs = {(r["earlier"], r["later"]): r for r in row["pairs"]}
        self.assertEqual(pairs["invalid_mode", "bad_name"]["status"], "unordered")
        self.assertNotIn("label", pairs["invalid_mode", "bad_name"])
        self.assertEqual(pairs["bad_name", "copy_again"]["status"], "same-errno")

    def test_different_argument_bindings_can_still_be_incompatible(self):
        row, = obligations([contract("dup3",
                                      check("invalid_source", "EBADF", "oldfd", fixture="missing_source_fd"),
                                      check("identical", "EINVAL", "newfd", fixture="same_dup_fd"))])
        pair, = row["pairs"]
        self.assertEqual(pair["status"], "incompatible")
        self.assertNotIn("label", pair)

    def test_reviewed_blocker_is_bound_to_exact_condition_and_location(self):
        model = contract("eventfd2", check("context", "ENOMEM", "context"))
        condition, = model["errno_model"]["checks"]
        condition["source"] = "fs/eventfd.c:391-393"
        blocker = {("linux-eventfd2", "context"): REVIEWED["linux-eventfd2", "context"]}
        row, = obligations([model], reviewed=blocker)
        reason = row["conditions"][0]["reason"]
        self.assertEqual(reason["kind"], "allocation-failure")
        self.assertEqual(reason["source"], "fs/eventfd.c:391-393")
        condition["source"] = "fs/eventfd.c:391-394"
        with self.assertRaisesRegex(ValueError, "stale blocker"):
            obligations([model], reviewed=blocker)

    def test_shared_allocation_prerequisite_is_source_and_errno_specific(self):
        c = contract("custom", check("long_buffer", "ENOMEM", "path"),
                     check("elsewhere", "ENOMEM", "other"), check("different_error", "EFAULT", "buffer"))
        checks = c["errno_model"]["checks"]
        for r in (checks[0], checks[2]):
            r["source"] = "fs/namei.c:164-166"
        row, = obligations([c])
        self.assertEqual([r["reason"]["kind"] for r in row["conditions"]],
                         ["allocation-failure", "not-implemented", "not-implemented"])

    def test_nonstandard_result_encoding_and_empty_models_do_not_add_fake_obligations(self):
        encoded = contract("encoded", check("err", "EINVAL", "n"), result_encoding="zero_extended_i32")
        empty = contract("void", scope="no_errno")
        a, b = obligations([encoded, empty])
        self.assertEqual(a["conditions"][0]["reason"]["kind"], "result-encoding")
        self.assertEqual(b["conditions"], [])
        self.assertEqual(b["pairs"], [])


if __name__ == "__main__":
    unittest.main()
