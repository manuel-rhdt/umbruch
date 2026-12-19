# Umbruch as a PDF backend for Quarto (prototype)

`format: umbruch-pdf` renders a Quarto document or book to PDF through Umbruch: no LaTeX, no
browser.

```
.qmd ──Quarto──▶ Markdown ──Pandoc (+ Quarto filters, citeproc, crossref)──▶ HTML5 + MathML ──Umbruch──▶ PDF
```

## Try it

Needs `quarto` (tested with 1.9.20), `umbruch` (tested with 0.9.2) on `PATH`.

```sh
./test.sh                                   # renders example/paper.qmd and checks the PDF
# in your own project:
cp -r _extensions/umbruch  <project>/_extensions/
cd <project> && PATH="$PWD/_extensions/umbruch/bin:$PATH" quarto render --to umbruch-pdf
```

`quarto-umbruch render ...` is the same with the `PATH` set. In `_quarto.yml` or the front matter:
`format: umbruch-pdf` (for a book, next to `html`).

## How it works

Quarto's `pdf-engine` option allows `weasyprint`, `pagedjs-cli`, `prince` and `wkhtmltopdf` as
HTML-to-PDF engines, all called as `<engine> in.html out.pdf`. `bin/weasyprint` is a shim with that
name that calls `umbruch in.html out.pdf`. Everything else is in the extension:

- `_extension.yml`: extends Quarto's own `pdf` format. Because the base is `pdf`, **a book is one
  file** (chapters merged, cross-references resolved across chapters), which an HTML-based format
  would not give.
- `umbruch.css`: print design. Page size and margins, running heads (`string-set`), TOC with
  `leader()` and `target-counter(…, page)`, real page footnotes, figures and tables as page floats,
  hyphenation, orphans and widows.
- `umbruch.lua`: Pandoc notes become `float: footnote` spans; duplicate heading numbers are removed;
  for books, chapters become page groups (`umbruch-book.css`).

## Tested

- `example/paper.qmd`: math, equation, cross-references, citation, footnote, figure, table, callout.
- The `webthesis` book (6 chapters, about 380 KB of Markdown, hundreds of equations, one citation per
  paragraph): 127 A4 pages (single-file book) in about 11 s in total, Quarto and Pandoc included.
  The PDF is tagged. Quarto's HTML-only filters of the project (`eq-number.lua`) were left unchanged.

## Gaps (what a first-class integration needs)

1. **The shim.** It is a name collision, not a design. Upstream needs `umbruch` as a known engine in
   Pandoc (`Text.Pandoc.PDF`, `html2pdf`; the call is the same as for weasyprint) and in Quarto's
   `pdf-engine` schema and engine lookup. Both are small, but they are two projects' releases.
2. **Quarto format options for HTML engines** are those of `pdf` (LaTeX): `papersize`, `geometry`,
   `fontsize`, `documentclass` and so on do nothing. A real format should map `papersize` and margins
   to `@page`. The CSS here hard-codes A4.
3. **Quarto-specific HTML is not produced** on this path: callouts, tabsets, code folding, and the
   classes of the HTML format (the `html` format's post-processing is skipped). Callouts are only
   partly styled here.
4. **Duplicate footnote ids** in a book where chapters each use `[^1]` (Pandoc warns): a property of
   the project, but it shows once chapters are merged.
5. **No error mapping.** Umbruch warnings go to stderr through Pandoc; Quarto shows nothing about them.
6. **Known rough edges:** display equations that Quarto numbers (`\qquad (1)` inside the TeX) are not
   centred on the line; the book title and the front matter are plain.
7. **Fonts and resources.** Umbruch reads files only below the document directory, so `_extensions/`
   CSS works but absolute paths do not. Project fonts need `@font-face` in the CSS.
