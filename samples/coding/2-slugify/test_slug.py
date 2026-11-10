import unittest

from slug import slugify


class SlugifyTest(unittest.TestCase):
    def test_words_are_joined_by_hyphens_in_lowercase(self):
        self.assertEqual(slugify("Lamp Room Gallery"), "lamp-room-gallery")

    def test_spaces_at_either_end_are_dropped(self):
        self.assertEqual(slugify("  Chart Room "), "chart-room")

    def test_digits_are_kept(self):
        self.assertEqual(slugify("Room 12"), "room-12")

    def test_punctuation_is_dropped_and_each_run_of_separators_is_one_hyphen(self):
        self.assertEqual(
            slugify("The Keepers' Archive:  1871 to 1964!"),
            "the-keepers-archive-1871-to-1964",
        )


if __name__ == "__main__":
    unittest.main()
