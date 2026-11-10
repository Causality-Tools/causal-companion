import unittest

from totals import totals


class TotalsTest(unittest.TestCase):
    def test_each_item_is_totalled(self):
        text = "item,amount\nLogbooks,24700.00\nCatalogue,3100.00\n"
        self.assertEqual(totals(text), {"Logbooks": 24700.0, "Catalogue": 3100.0})

    def test_an_item_on_two_lines_is_added_up(self):
        text = "item,amount\nPlates,800.50\nPlates,199.50\n"
        self.assertEqual(totals(text), {"Plates": 1000.0})

    def test_a_header_alone_totals_nothing(self):
        self.assertEqual(totals("item,amount\n"), {})

    def test_a_quoted_amount_with_a_thousands_separator_is_read_whole(self):
        text = 'item,amount\n"Plates, glass","1,380.00"\nLogbooks,"24,700.00"\n'
        self.assertEqual(totals(text), {"Plates, glass": 1380.0, "Logbooks": 24700.0})


if __name__ == "__main__":
    unittest.main()
