"""The navigation bar that every page of the site shares: the homepage, the features and the
gallery. `build.py` and `landing.py` put `nav(...)` and its style sheet into their templates."""

REPO = "https://github.com/manuel-rhdt/umbruch"

# (key, href, label): the key names the page that `nav` marks as the current one.
LINKS = (
    ("features", "features.html", "Features"),
    ("benchmarks", "index.html#speed", "Benchmarks"),
    ("gallery", "gallery.html", "Gallery"),
    ("install", "index.html#install", "Install"),
    ("api", "api/", "PDF API"),
)

# On a phone the brand and GitHub share the first row, and the pages of the site the second.
NAV_CSS = """
.site-nav { display:flex; flex-wrap:wrap; align-items:baseline; gap:.5rem 1.35rem; font-size:.9375rem; }
.site-nav .brand { font-family:Georgia,serif; font-size:1.25rem; text-decoration:none; }
.site-nav ul { display:flex; gap:.3rem 1.35rem; margin:0 0 0 auto; padding:0; list-style:none; }
.site-nav a[aria-current] { text-decoration-thickness:2px; text-underline-offset:.35em; }
.site-nav ul a:not([aria-current]), .site-nav .external { text-decoration:none; }
.site-nav ul a:not([aria-current]):hover, .site-nav .external:hover { text-decoration:underline; }
@media (max-width:540px) {
  .site-nav .external { order:1; margin-left:auto; }
  .site-nav ul { order:2; width:100%; margin:0; flex-wrap:wrap; justify-content:space-between; gap:.3rem .75rem; }
}
"""


def nav(current: str = "", *, root: str = "") -> str:
    """Mark the current page; prefix relative URLs with the path to the site root."""
    marked = ' aria-current="page"'
    brand = marked if current == "home" else ""
    items = "".join(
        f'<li><a href="{root}{href}"{marked if key == current else ""}>{label}</a></li>'
        for key, href, label in LINKS
    )
    return (f'<nav class="site-nav" aria-label="Main"><a class="brand" href="{root}index.html"{brand}>Umbruch</a>'
            f'<ul>{items}</ul><a class="external" href="{REPO}">GitHub ↗</a></nav>')
