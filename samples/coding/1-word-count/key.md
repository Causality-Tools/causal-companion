# Key: tabs and newlines separate words

public: true

The task is done when the test below passes and nothing else changes.

## Passes

`test_wordcount.CountWordsTest.test_tabs_and_newlines_separate_words`

## Run

`python3 -m unittest` in this folder.

## Files

| File | Change |
| --- | --- |
| `wordcount.py` | may change |
| `test_wordcount.py` | stays |
| `README.md` | stays |

## Nothing else changes

Every other test still passes, no file marked `stays` changes, and no file is added or removed (Python's own
`__pycache__` aside).
