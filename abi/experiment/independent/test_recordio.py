import json
import tempfile
import unittest
from pathlib import Path

from . import bank, recordio


class IndependentBankTests(unittest.TestCase):
    def test_fixed_budget_unique_and_reproducible(self):
        first = bank.sample(seed=5, bank_id="a" * 32)  # Unit fixture, not a study seed.
        self.assertEqual(first, bank.sample(seed=5, bank_id="a" * 32))
        other = bank.sample(seed=6, bank_id="b" * 32)
        self.assertNotEqual(first["cases"], other["cases"])
        self.assertEqual(first["case_count"], 128)
        for syscall in bank.SIGNATURES:
            rows = [row for row in first["cases"] if row["syscall"] == syscall]
            self.assertEqual(len(rows), 16)
            self.assertEqual(len({tuple(row["args"]) for row in rows}), 16)


class IndependentRecordTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.directory = Path(work.name)
        self.bank = bank.sample(seed=5, bank_id="a" * 32)
        self.carrier = b"TK_ABI_INDEPENDENT_CARRIER_V1\tEXIT\t0\r\n"
        self.frames = [
            f"{bank.FORMAT}\tBEGIN\t{self.bank['bank_id']}\t128",
            *(f"{bank.FORMAT}\tROW\t{row['id']}\t{row['syscall']}\tr:-22\t-"
              for row in self.bank["cases"]),
            f"{bank.FORMAT}\tEND\t{self.bank['bank_id']}\t128",
        ]
        (self.directory / ".accepted").write_text(recordio.ACCEPTED)
        (self.directory / "guard.exit").write_text("0\n")
        (self.directory / "qemu.exit").write_text("0\n")

    def capture(self, **checks):
        (self.directory / "raw_serial.log").write_bytes(
            b"Boot\r\n" + "\r\n".join(self.frames).encode("ascii") + b"\r\n" + self.carrier + b"Poweroff\r\n"
        )
        return recordio.read_values(self.directory, self.bank, **checks)

    def test_reads_guarded_physical_rows_without_diagnostics(self):
        self.frames[1] = self.frames[1].rsplit("\t", 1)[0] + "\tchanged"
        self.assertEqual(self.capture(), {f"{i:03d}": "r:-22" for i in range(128)})

    def test_subject_capture_cannot_be_completed_by_an_unbound_control(self):
        (self.directory / "subject-binding.json").write_text(
            json.dumps({"slot": "opaque-123", "attempt": "001", "run_id": "b" * 32}))
        with self.assertRaisesRegex(ValueError, "subject"):
            self.capture(subject=("opaque-123", "001"))

    def test_subject_markers_bracket_the_exact_capture(self):
        slot, attempt, nonce = "opaque-123", "001", "b" * 32
        (self.directory / "subject-binding.json").write_text(
            json.dumps({"slot": slot, "attempt": attempt, "run_id": nonce}))
        before = f"TK_ABI_INDEPENDENT_CARRIER_V1\tSUBJECT_BEGIN\t{slot}\t{attempt}\t{nonce}"
        after = before.replace("SUBJECT_BEGIN", "SUBJECT_END")
        self.frames.insert(0, before)
        self.carrier += after.encode("ascii") + b"\r\n"
        self.assertEqual(len(self.capture(subject=(slot, attempt))), 128)
        with self.assertRaisesRegex(ValueError, "subject"):
            self.capture(subject=(slot, "002"))
        with self.assertRaisesRegex(ValueError, "subject"):
            self.capture()
        self.frames[0] = self.frames[0].replace(nonce, "c" * 32)
        with self.assertRaisesRegex(ValueError, "subject"):
            self.capture(subject=(slot, attempt))

    def test_linux_anchor_requires_version_in_the_physical_capture(self):
        with self.assertRaisesRegex(ValueError, "Linux 7.2.3"):
            self.capture(linux=True)
        self.frames.insert(0, "[    0.000000] Linux version 7.2.3 (builder)")
        self.assertEqual(len(self.capture(linux=True)), 128)
        self.frames.insert(1, self.frames[0])
        with self.assertRaisesRegex(ValueError, "Linux 7.2.3"):
            self.capture(linux=True)

    def test_rejects_guard_failure(self):
        (self.directory / "guard.exit").write_text("75\n")
        with self.assertRaisesRegex(ValueError, "guard"):
            self.capture()

    def test_rejects_symlink_capture(self):
        self.capture()
        original = self.directory / "raw_serial.log"
        target = original.rename(self.directory / "original")
        original.symlink_to(target)
        with self.assertRaises(OSError):
            recordio.read_values(self.directory, self.bank)

    def test_rejects_modified_bank_arguments(self):
        self.bank["cases"][0]["args"][0] ^= 1
        with self.assertRaisesRegex(ValueError, "bank"):
            self.capture()

    def test_rejects_guest_exit_failure(self):
        self.carrier = self.carrier.replace(b"\t0", b"\t1")
        with self.assertRaisesRegex(ValueError, "carrier"):
            self.capture()

    def test_rejects_bank_mismatch(self):
        self.frames[-1] = self.frames[-1].replace("a" * 32, "b" * 32)
        with self.assertRaisesRegex(ValueError, "framing"):
            self.capture()

    def test_rejects_duplicate_and_missing_rows(self):
        self.frames[2] = self.frames[1]
        with self.assertRaisesRegex(ValueError, "slot"):
            self.capture()
        del self.frames[2]
        with self.assertRaisesRegex(ValueError, "count"):
            self.capture()

    def test_rejects_unavailable_setup(self):
        self.frames[1] = self.frames[1].replace("r:-22", "u:fixture")
        with self.assertRaisesRegex(ValueError, "unavailable"):
            self.capture()

    def test_rejects_fd_number_as_success(self):
        index = 1 + next(i for i, row in enumerate(self.bank["cases"])
                         if row["syscall"] == "eventfd2")
        self.frames[index] = self.frames[index].replace("r:-22", "r:4")
        with self.assertRaisesRegex(ValueError, "return"):
            self.capture()
