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

    def capture(self):
        (self.directory / "raw_serial.log").write_bytes(
            b"Boot\r\n" + "\r\n".join(self.frames).encode("ascii") + b"\r\n" + self.carrier + b"Poweroff\r\n"
        )
        return recordio.read_values(self.directory, self.bank)

    def test_reads_guarded_physical_rows_without_diagnostics(self):
        self.frames[1] = self.frames[1].rsplit("\t", 1)[0] + "\tchanged"
        self.assertEqual(self.capture(), {f"{i:03d}": "r:-22" for i in range(128)})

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
