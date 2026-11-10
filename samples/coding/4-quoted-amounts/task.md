# Task: read a quoted amount whole

public: true

## Task

`totals` in `totals.py` splits each line at every comma, so a CSV line whose item or amount is quoted because it
holds a comma, such as `"Plates, glass","1,380.00"`, stops it with an error. Read the text as CSV, so that a
quoted field is kept whole, and read an amount written with thousands separators.

## Run

`python3 -m unittest` in this folder runs the tests.
