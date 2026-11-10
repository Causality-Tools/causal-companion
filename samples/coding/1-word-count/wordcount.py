"""Counts the words of a text."""


def count_words(text):
    """The number of words in text: the runs of characters between spaces."""
    return len([word for word in text.split(" ") if word])
