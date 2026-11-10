# Task: merge nested settings key by key

public: true

## Task

`merge` in `settings.py` replaces a nested dictionary whole, so a project that sets only its host's port loses
the host's address from `defaults.py`. Merge a nested dictionary key by key, the override's value winning at
each level, and change neither dictionary passed in.

## Run

`python3 -m unittest` in this folder runs the tests.
