# Key: read a quoted amount whole

public: true

The task is done when the test below passes and nothing else changes.

## Passes

`test_totals.TotalsTest.test_a_quoted_amount_with_a_thousands_separator_is_read_whole`

## Run

`python3 -m unittest` in this folder.

## Files

| File | Change |
| --- | --- |
| `totals.py` | may change |
| `test_totals.py` | stays |
| `README.md` | stays |

## Nothing else changes

Every other test still passes, no file marked `stays` changes, and no file is added or removed (Python's own
`__pycache__` aside).
