from pathlib import Path
import tempfile
import unittest

from r02 import setup_rows


class PartialCapture(unittest.TestCase):
    def test_original_setup_is_indexed_but_not_a_numeric_event(self):
        with tempfile.TemporaryDirectory() as folder:
            data = Path(folder) / 'stdout'
            data.write_text('ERRNO_OBS fd:BAD rc=-1 errno=9\nERRNO_SETUP_ERROR msg:SEED\nERRNO_COMPLETE\n')
            self.assertEqual(setup_rows(data), {'msg:SEED': 2})
            data.write_text('ERRNO_SETUP_ERROR msg:SEED\nERRNO_SETUP_ERROR msg:SEED\n')
            with self.assertRaisesRegex(ValueError, 'bad setup record'):
                setup_rows(data)


if __name__ == '__main__':
    unittest.main()
