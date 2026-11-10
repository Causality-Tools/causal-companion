import copy
import unittest

from defaults import DEFAULTS
from settings import merge


class MergeTest(unittest.TestCase):
    def test_a_value_is_replaced(self):
        self.assertEqual(merge({"runs": 3}, {"runs": 5}), {"runs": 5})

    def test_a_key_only_one_side_has_is_kept(self):
        self.assertEqual(merge({"runs": 3}, {"name": "demo"}), {"runs": 3, "name": "demo"})

    def test_neither_side_is_changed(self):
        before = copy.deepcopy(DEFAULTS)
        override = {"host": {"port": 8080}}
        merge(DEFAULTS, override)
        self.assertEqual(DEFAULTS, before)
        self.assertEqual(override, {"host": {"port": 8080}})

    def test_a_nested_dictionary_is_merged_key_by_key(self):
        merged = merge(DEFAULTS, {"host": {"port": 8080}})
        self.assertEqual(merged["host"], {"address": "localhost", "port": 8080})
        self.assertEqual(merged["runs"], 3)


if __name__ == "__main__":
    unittest.main()
