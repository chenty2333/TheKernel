"""A receipt cannot substitute for the frozen four positive control functions."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import freeze
import run_lane

class FreezeTests(unittest.TestCase):
    def test_control_bytes_and_accepted_receipt_both_required(self):
        with tempfile.TemporaryDirectory() as tmp:
            parent = Path(tmp)
            elf = parent / "errno-controls"
            elf.write_bytes(b"fixture")
            stamp = parent / ".accepted"
            src = parent / "errno-controls.c"
            src.write_text(freeze.oracle.generate_controls())
            stamp.write_bytes(run_lane.ACCEPTED)
            freeze.verify_control_source(elf)
            src.write_text(src.read_text() + "/* changed */")
            with self.assertRaises(ValueError):
                freeze.verify_control_source(elf)
            src.write_text(freeze.oracle.generate_controls())
            stamp.write_bytes(b"pending")
            with self.assertRaises(ValueError):
                freeze.verify_control_source(elf)

    def test_unaccepted_product_does_not_reach_guest(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(run_lane,"STATE",Path(tmp)):
            product = Path(tmp)/"product"
            product.mkdir()
            for name in ("kernel-x86_64","kernel-x86_64-drive.esp"):
                (product/name).write_bytes(b"example")
            stamp = Path(tmp)/"build.accepted"
            stamp.write_text("failed")
            with self.assertRaises(ValueError):
                run_lane.artifact_pair(None,product)
            stamp.write_bytes(run_lane.ACCEPTED)
            self.assertEqual(len(run_lane.artifact_pair(None, product)),2)
