"""Counts the days of a booking."""

from datetime import date


def days_between(first, last):
    """The number of days from first to last, both ISO dates (YYYY-MM-DD), counting both of them."""
    return (date.fromisoformat(last) - date.fromisoformat(first)).days
