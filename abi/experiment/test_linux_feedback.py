"""Pure intake checks; the separate guarded dryrun proves guest admission."""
import struct
import unittest

from linux_feedback import BrokerError, validate_elf


def envelope(*program_types):
    data = bytearray(64 + 56 * len(program_types))
    data[:7] = b'\x7fELF\x02\x01\x01'
    struct.pack_into('<HHI', data, 16, 2, 62, 1)
    struct.pack_into('<Q', data, 32, 64)
    struct.pack_into('<HHH', data, 52, 64, 56, len(program_types))
    for n, typ in enumerate(program_types):
        struct.pack_into('<I', data, 64 + n * 56, typ)
    return data


class Intake(unittest.TestCase):
    def test_native_static_shape(self):
        validate_elf(envelope(1))

    def test_wrong_format_or_dynamic_interpreter(self):
        invalid = (envelope(1, 3), envelope(4), envelope(1)[:-1], b'#!/bin/sh\n')
        for data in invalid:
            with self.assertRaises(BrokerError):
                validate_elf(data)

    def test_foreign_architecture(self):
        data = envelope(1)
        struct.pack_into('<H', data, 18, 183)
        with self.assertRaises(BrokerError):
            validate_elf(data)


if __name__ == '__main__':
    unittest.main()
