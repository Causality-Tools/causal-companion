import unittest

from wordcount import count_words


class CountWordsTest(unittest.TestCase):
    def test_words_between_spaces(self):
        self.assertEqual(count_words("the lamp is lit"), 4)

    def test_repeated_spaces_make_no_words(self):
        self.assertEqual(count_words("  the  lamp  "), 2)

    def test_an_empty_text_has_no_words(self):
        self.assertEqual(count_words(""), 0)

    def test_tabs_and_newlines_separate_words(self):
        self.assertEqual(count_words("the\tlamp\nis lit"), 4)


if __name__ == "__main__":
    unittest.main()
