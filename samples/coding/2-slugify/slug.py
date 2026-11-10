"""Makes a slug of a title, for a page's address."""


def slugify(title):
    """The title in lowercase, its words joined by hyphens."""
    return title.strip().lower().replace(" ", "-")
