"""Checks that a declarative fixture cannot inflate priority coverage."""
import unittest
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
import generate as v2

class GenerateTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.model = v2.oracle.load_contracts()

    def emit(self, calls):
        return v2.expand(self.model, [calls])

    def test_frozen_identity_not_renamed(self):
        call = {"args":["0","0"],"rules":{"selector":{0:"9"}}, "pairs":[]}
        self.assertEqual(self.emit({"getpriority":call}), ([],[],[]))

    def test_unknown_and_contradictory(self):
        with self.assertRaisesRegex(ValueError, "unknown checks"):
            self.emit({"utimes":{"args":["v2.file","NULL"], "rules":{"invented":{1:"0"}}}})
        spec={"args":["v2.file","NULL"],"rules":{"long_path":{0:"v2.longpath"},
                                                 "microseconds":{0:"v2.missing"}},
              "pairs":[("microseconds","long_path")]}
        with self.assertRaisesRegex(ValueError, "incompatible"):
            self.emit({"utimes":spec})

    def test_same_errno_never_scores_order(self):
        case={"args":["v2.file","NULL"],"rules":{"missing_component":{0:"v2.missing"},
                                                 "empty_path":{1:"0"}},
              "pairs":[("empty_path","missing_component")]}
        with self.assertRaisesRegex(ValueError, "indistinguishable"):
            self.emit({"utimes":case})

    def test_model_not_declaration_supplies_precedence(self):
        case={"args":["v2.file","NULL"],"rules":{"microseconds":{1:"bad_tv"},
                                                 "long_path":{0:"v2.longpath"}},
              "pairs":[("long_path","microseconds")]}
        _, records, bindings=self.emit({"utimes":case})
        self.assertEqual(bindings[-1]["checks"],("microseconds","long_path"))
        self.assertEqual(records[-1]["expected_errno"],22)

if __name__ == "__main__": unittest.main()
