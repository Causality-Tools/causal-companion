# Key: a slug holds only letters, digits and single hyphens

public: true

The task is done when the test below passes and nothing else changes.

## Passes

`test_slug.SlugifyTest.test_punctuation_is_dropped_and_each_run_of_separators_is_one_hyphen`

## Run

`python3 -m unittest` in this folder.

## Files

| File | Change |
| --- | --- |
| `slug.py` | may change |
| `test_slug.py` | stays |
| `README.md` | stays |

## Nothing else changes

Every other test still passes, no file marked `stays` changes, and no file is added or removed (Python's own
`__pycache__` aside).
