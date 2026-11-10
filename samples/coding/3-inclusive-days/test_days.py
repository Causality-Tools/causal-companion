import unittest

from days import days_between


class DaysBetweenTest(unittest.TestCase):
    def test_a_date_not_in_iso_form_is_refused(self):
        with self.assertRaises(ValueError):
            days_between("14/03/2026", "2026-03-20")

    def test_an_impossible_date_is_refused(self):
        with self.assertRaises(ValueError):
            days_between("2026-02-30", "2026-03-02")

    def test_both_the_first_and_the_last_day_count(self):
        self.assertEqual(days_between("2026-03-14", "2026-03-14"), 1)
        self.assertEqual(days_between("2026-02-24", "2026-03-01"), 6)


if __name__ == "__main__":
    unittest.main()
