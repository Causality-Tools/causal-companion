# Task: a slug holds only letters, digits and single hyphens

public: true

## Task

`slugify` in `slug.py` keeps a title's punctuation and makes a hyphen of every space, so "The Keepers' Archive:
1871 to 1964!" gives a slug holding an apostrophe, a colon and an exclamation mark, and two spaces in a row give
two hyphens. A slug should hold only lowercase letters, digits and single hyphens between its words: drop
punctuation, and make each run of spaces and punctuation one hyphen, with none at either end.

## Run

`python3 -m unittest` in this folder runs the tests.
