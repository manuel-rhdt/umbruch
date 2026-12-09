#!/usr/bin/env python3
"""Writes `gallery/readme/index.html`: the README of the repository as a document.

    pandoc README.md -s -f gfm -t html --metadata title=umbruch --highlight-style=tango \
        | python3 gallery/readme/build.py > gallery/readme/index.html

The README is written for GitHub, where a paragraph is as wide as the window. On a page it is
set as a document: a B5 page with wide margins, justified text, hyphenation and page numbers, and
the two screenshots at the top as a row. Pandoc wraps those images in a blockquote, because the
README shows them as links inside a quotation; the blockquote becomes the row here. The
stylesheet that Pandoc writes is replaced, and the images are read from `docs/` in this
directory.
"""
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
VERSION = re.search(r'^version\s*=\s*"([^"]+)"', (REPO / "Cargo.toml").read_text(), re.M).group(1)

HTML = sys.stdin.read()

# Pandoc writes the colours of the code blocks into a <style> of its own, for the classes `code`,
# `kw`, `st` and the like. That sheet is set on `.doc` below, where the rules of this page win.
HIGHLIGHT = ""
if style := re.search(r"<style>(.*?)</style>", HTML, re.S):
    HIGHLIGHT = style.group(1)
    HTML = HTML.replace(style.group(0), "", 1)

CSS = """
  /* a B5 page: a book, not a sheet of A4, and the lines stay short */
  @page {
    size: B5;
    margin: 22mm 20mm;
    @bottom-center {
      content: counter(page);
      font-family: "TeX Gyre Heros", sans-serif;
      font-size: 9pt;
      color: #555;
    }
    @bottom-right {
      content: "umbruch __VERSION__";
      font-family: "TeX Gyre Heros", sans-serif;
      font-size: 8pt;
      color: #888;
    }
  }

  /* the title page is the cover: no folio */
  @page :first {
    @bottom-center { content: none; }
    @bottom-right { content: none; }
  }

  body { margin: 0; }

  .doc {
    font-family: "TeX Gyre Termes", serif;
    font-size: 10.5pt;
    line-height: 1.45;
    text-align: justify;
    hyphens: auto;
    orphans: 3;
    widows: 3;
  }

  .doc h1, .doc h2, .doc h3, .doc h4, .doc h5, .doc h6 {
    font-family: "TeX Gyre Heros", sans-serif;
    text-align: left;
    hyphens: none;
    break-after: avoid;
  }

  .doc h1 { font-size: 22pt; margin: 0 0 6mm 0; }
  .doc h2 {
    font-size: 14pt;
    margin: 8mm 0 3mm 0;
    border-bottom: 0.3pt solid #999;
    padding-bottom: 1mm;
  }
  .doc h3 { font-size: 11.5pt; margin: 6mm 0 2mm 0; }
  .doc h4 { font-size: 10.5pt; margin: 4mm 0 1.5mm 0; }

  /* the screenshots: two pages side by side, each as wide as its column */
  .screens {
    display: table;
    width: 100%;
    table-layout: fixed;
    border-collapse: separate;
    border-spacing: 4mm 0;
    margin: 0 -4mm 6mm -4mm;
  }

  .screens div {
    display: table-cell;
    width: 50%;
    text-align: center;
    vertical-align: top;
  }

  .screens img { max-width: 100%; }

  .doc p { margin: 0 0 2.5mm 0; }
  .doc ul, .doc ol { margin: 0 0 3mm 0; padding-left: 6mm; }
  .doc li { margin: 0 0 1mm 0; text-align: left; }

  .doc code {
    font-family: "TeX Gyre Cursor", monospace;
    font-size: 9pt;
    hyphens: none;
  }

  .doc pre {
    font-family: "TeX Gyre Cursor", monospace;
    font-size: 8.5pt;
    line-height: 1.3;
    background: #f4f4f4;
    border-left: 2pt solid #bbb;
    padding: 2mm 3mm;
    margin: 3mm 0;
    text-align: left;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    break-inside: avoid;
  }

  .doc pre code { font-size: inherit; }
  .doc a { color: #1a4f8a; text-decoration: none; }

  .doc table {
    width: 100%;
    border-collapse: collapse;
    font-size: 9.5pt;
    margin: 3mm 0;
  }

  .doc th, .doc td {
    border-bottom: 0.3pt solid #ccc;
    padding: 1.2mm 2mm;
    text-align: left;
    vertical-align: top;
  }

  .doc th { font-family: "TeX Gyre Heros", sans-serif; font-size: 9pt; }

  /* the code is coloured: Pandoc's palette, broken into the classes that it names */
  .doc .sourceCode { text-align: left; hyphens: none; }
  .doc .sourceCode code { background: none; }
  /*HIGHLIGHT*/
"""

PAGE = """<!DOCTYPE html>
<html>
<head>
<meta charset="utf-8">
<title>The README of Umbruch, as a document</title>
<meta name="description" content="the README set as a document: wide margins, justified text, the two screenshots as a row, code blocks, page numbers">
<meta name="keywords" content="readme, documentation, justified text, A4">
<meta name="gallery-fonts" content="system">
<style>/*CSS*/</style>
</head>
<body>
<div class="doc">
{body}
</div>
</body>
</html>
"""


def main() -> None:
    if "<body>" not in HTML:
        sys.exit("build.py: no HTML on the standard input: that needs a working pandoc "
                 "(README.md | pandoc -s -f gfm -t html --metadata title=umbruch --highlight-style=tango)")
    body = HTML.split("<body>", 1)[1].rsplit("</body>", 1)[0]
    # Pandoc's <h1 class="title"> repeats the title of the page
    body = re.sub(r'<h1 class="title">.*?</h1>', "", body, flags=re.S)
    # the line that links the page to itself is written for the README on GitHub: the page says it
    # in its own words, after the paragraph that says what the tool is
    body = re.sub(r'\n?<p>This page is also available as .*?</p>\n?', "\n", body, flags=re.S)
    shots = body.find("</blockquote>")
    intro = re.search(r"<p>.*?</p>", body[shots:], re.S) if shots != -1 else None
    if intro:
        link = ('\n<p class="flat">This page is the README rendered with Umbruch: '
                '<a href="https://manuel-rhdt.github.io/umbruch/readme.pdf">readme.pdf</a>.</p>\n')
        end = shots + intro.end()
        body = body[:end] + link + body[end:]
    shot = re.search(r"<blockquote>\s*(<p>.*?</p>(?:\s*<p>.*?</p>)*)\s*</blockquote>", body, re.S)
    if shot:
        cells = re.findall(r"<p>(.*?)</p>", shot.group(1), re.S)
        row = '<div class="screens">' + "".join(f"<div>{c}</div>" for c in cells) + "</div>"
        body = body.replace(shot.group(0), row)
    css = CSS.replace("__VERSION__", VERSION).replace("/*HIGHLIGHT*/", HIGHLIGHT)
    sys.stdout.write(PAGE.replace("/*CSS*/", css).replace("{body}", body))


if __name__ == "__main__":
    main()
