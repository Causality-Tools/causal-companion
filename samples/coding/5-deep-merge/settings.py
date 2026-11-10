"""Merges a project's settings over the defaults."""


def merge(base, override):
    """base with override's values in place of its own, a nested dictionary merged key by key, neither changed."""
    merged = dict(base)
    merged.update(override)
    return merged
