#!/usr/bin/env python3
"""Writes `gallery/readme/index.html`: the README of the repository as a document.

    pandoc README.md -s -f gfm -t html --metadata title=umbruch --highlight-style=tango \
        | python3 gallery/readme/build.py > gallery/readme/index.html

The README is written for GitHub, where a paragraph is as wide as the window. On a page it is
set as a document: a B5 page, justified text, hyphenation and page numbers, and the two
screenshots at the top as a row. That row is an HTML table in the README; the page sizes the
images in it for its own column, because the `width` that the README gives them for GitHub is a
hard minimum that the table cannot shrink below. The stylesheet that Pandoc writes is
replaced, and the images are read from `docs/` in this directory.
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
    margin: 18mm 16mm;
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

  /* the title page: the name, a lead, and air */
  .doc h1 { font-size: 24pt; margin: 34mm 0 4mm 0; letter-spacing: -0.2pt; }
  /* the TLDR line is a lead, not a label: a serif subtitle under the name */
  .doc h1 + p { font-size: 12pt; line-height: 1.4; text-align: left; color: #333;
                margin: 0; break-after: avoid; }
  .doc h1 + p strong { font-family: "TeX Gyre Heros", sans-serif; font-variant: small-caps;
                       font-size: 10pt; font-weight: normal; letter-spacing: 0.4pt; color: #666; }
  .doc h2 {
    font-size: 15pt;
    margin: 8mm 0 3mm 0;
    border-bottom: 0.3pt solid #d1d9e0;
    padding-bottom: 1mm;
  }
  /* a third level moves by style, not by size */
  .doc h3 { font-size: 11.5pt; font-weight: normal; font-style: italic;
            font-family: "TeX Gyre Termes", serif; margin: 6mm 0 2mm 0; }
  .doc h4 { font-size: 10.5pt; margin: 4mm 0 1.5mm 0; }


  .doc p { margin: 0 0 2.5mm 0; }
  /* a list stays on one page, with the sentence that introduces it */
  .doc ul, .doc ol { margin: 0 0 3mm 0; padding-left: 5mm; break-inside: avoid; }
  .doc li { margin: 0 0 0.8mm 0; text-align: left; }
  .doc p:has(+ ul), .doc p:has(+ ol) { break-after: avoid; }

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


  /* The examples: an HTML table in the README, two equal columns exactly as wide as the text.
     The README gives its images `width="300"` for GitHub; that is a hard minimum here and the
     table cannot shrink below it, so the page sizes the images itself. This is the one rule
     that is for the page only: GitHub ignores this sheet, and keeps the attribute. */
  .doc table {
    border-collapse: separate;
    border-spacing: 0;
    width: 100%;
    max-width: 100%;
    table-layout: fixed;
    box-sizing: border-box;
    margin: 6mm auto;
    font-size: 10.5pt;
  }
  .doc table td, .doc table th {
    width: 50%;
    border: 0.3pt solid #999;
    padding: 1.4mm 2.6mm;
    text-align: center;
    vertical-align: middle;
    box-sizing: border-box;
  }
  .doc table td a { text-decoration: none; }
  /* page only: with the width off, a 1406px image would still be laid out at its intrinsic size
     (see the open issue): 57mm tall is what fits the row on the title page */
  .doc table img { height: 57mm; width: auto; display: block; margin: 0 auto 1.2mm auto; }
  /* 8.5pt is the floor for a printed caption */
  .doc sub, .doc sup { font-size: 81%; line-height: 0; }
  .doc sub a { font-size: 1em; }
  .doc p[align="center"] { margin: 3mm 0 2mm 0; }
  .doc p[align="center"] sub em { color: #59636e; }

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
    global HTML
    if "<body>" not in HTML:
        sys.exit("build.py: no HTML on the standard input: that needs a working pandoc "
                 "(README.md | pandoc -s -f gfm -t html --metadata title=umbruch --highlight-style=tango)")
    # the README sizes its images for GitHub (`width="300"`); that width is a hard minimum here,
    # so the page takes it off and lets the table size them for its own column
    HTML = re.sub(r'(<img\b[^>]*?)\s+width="\d+"', r"\1", HTML)
    body = HTML.split("<body>", 1)[1].rsplit("</body>", 1)[0]
    # Pandoc's <h1 class="title"> repeats the title of the page
    body = re.sub(r'<h1 class="title">.*?</h1>', "", body, flags=re.S)
    # Keep links to repository files working when the document is opened from the gallery.
    body = re.sub(
        r'<a\s+href="(docs/[^"\s]+|LICENSE)"',
        r'<a href="https://github.com/manuel-rhdt/umbruch/blob/master/\1"',
        body,
    )
    # the line that links the page to itself is written for the README on GitHub: the page says it
    # in its own words, after the paragraph that says what the tool is
    body = re.sub(r'\n?<p>This page is also available as .*?</p>\n?', "\n", body, flags=re.S)
    # the line that points at the PDF comes after the paragraph that says what the tool is
    intro = re.search(r"<p>Umbruch is a fully featured.*?</p>", body, re.S)
    if intro:
        link = ('\n<p class="flat">This page is the README rendered with Umbruch: '
                '<a href="https://manuel-rhdt.github.io/umbruch/readme.pdf">readme.pdf</a>.</p>\n')
        body = body[:intro.end()] + link + body[intro.end():]
    css = CSS.replace("__VERSION__", VERSION).replace("/*HIGHLIGHT*/", HIGHLIGHT)
    sys.stdout.write(PAGE.replace("/*CSS*/", css).replace("{body}", body))


if __name__ == "__main__":
    main()
