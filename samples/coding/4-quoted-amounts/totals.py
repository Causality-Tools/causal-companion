"""Totals a list of costs by item."""


def totals(text):
    """Each item's total, from the lines of a CSV text whose first line is the header `item,amount`."""
    out = {}
    for line in text.strip().splitlines()[1:]:
        item, amount = line.split(",")
        out[item] = out.get(item, 0) + float(amount)
    return out
