# Key: merge nested settings key by key

public: true

The task is done when the test below passes and nothing else changes.

## Passes

`test_settings.MergeTest.test_a_nested_dictionary_is_merged_key_by_key`

## Run

`python3 -m unittest` in this folder.

## Files

| File | Change |
| --- | --- |
| `settings.py` | may change |
| `test_settings.py` | stays |
| `defaults.py` | stays |
| `README.md` | stays |

## Nothing else changes

Every other test still passes, no file marked `stays` changes, and no file is added or removed (Python's own
`__pycache__` aside).
