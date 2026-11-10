# Task: count both the first and the last day

public: true

## Task

`days_between` in `days.py` is meant to count both the first and the last day of a booking, as its docstring says,
but counts one day fewer: a booking for Saturday 14 March 2026 alone counts as no days. Make it count both days,
and keep refusing a date that is not in ISO form or does not exist.

## Run

`python3 -m unittest` in this folder runs the tests.
