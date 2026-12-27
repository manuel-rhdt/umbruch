# Gallery

Documents written in plain HTML and CSS, rendered to PDF by Umbruch. The `Gallery` workflow
renders them on pushes to `master` and publishes them with thumbnails at `gallery.html` on
GitHub Pages. The homepage shows the rendering times of Umbruch, Chromium, and WeasyPrint, and
`features.html` shows Umbruch examples, with other renderers alongside for the examples in
`SIDE_BY_SIDE`. Old `compare.html` links redirect to the same examples. Browse one at a time (`compare.js` turns the pages; without JavaScript it is one
long page). The proofs of the colour chapter are rendered in Display P3 and tagged with its profile,
with a map of the colours outside sRGB and the colour spaces that each PDF paints in
(`colorimetry.py`); this needs a `pdftoppm` with colour management (`-displayprofile`), as the
poppler-utils of Ubuntu and Debian have.
Each gallery card links to the rendered PDF and the document source on GitHub.

| Directory | Shows |
| --- | --- |
| `invoice/` | gradient header card with an SVG logo, flexbox and grid columns, a line-item table, badges |
| `letter/` | letterhead, a different first page, running headers, hyphenated justified text |
| `report/` | a cover card, linked contents, a JPEG figure, data table, a flexbox bar chart, code |
| `tables/` | a fictional harbour office field return with ruled summary tables, spanning station labels, a paginated register with repeated headers and footers, and an inspection record split across pages |
| `math-notes/` | MathML: integrals, sums, matrices, theorem boxes, numbered equations, an SVG plot |
| `book/` | a whole novel as a trade paperback in three volumes: all 61 chapters of Pride and Prejudice (372 pages), facing pages and running heads, a tagged table of contents with dot leaders (`leader()`) and page numbers that `target-counter()` looks up, page groups (`:nth(1 of volume)`, `:nth(1 of chapter)`) for the volume title pages and the chapter openings, roman folios for the front matter and a new count for the body, a list of scenes with chapter numbers in roman numerals, an outline of volumes and chapters, hyphenation limits as TeX has them for English (`hyphenate-limit-chars`) and no hyphen at the end of a right-hand page (`hyphenate-limit-last: spread`), hanging punctuation (`hanging-punctuation`: quotes, full stops, commas and hyphens stand in the margin), small capitals and old-style folios |
| `principia/` | a parallel text written as one CSS grid of 41 pages: the Definitions and the Laws of Motion from Newton's *Principia* in Latin (third edition, 1726) and English (Motte, 1729). Each language is one article with `display: contents`, the row numbers put the passages side by side, and a passage that continues on the next page breaks separately in each language; Latin hyphenation, running heads in the language of the page side (`string-set`), five SVG figures after the woodcuts of 1726 (`generate.py` writes the page from `passages.txt`; EB Garamond is next to the document) |
| `poetry/` | verse on small pages |
| `scripts/` | one sentence in 30 languages and more than 20 scripts |
| `figures/` | a one-page figure sheet: inline SVG with the CSS of the page, MathML labels and equation cards inside of the figures (`foreignObject`), an icon sprite, patterns, markers, gradients |
| `poster/` | a two-page A2 print of 123 writing systems, each in a real text; flexbox masonry, vertical `writing-mode` for Han, Japanese and Mongolian (needs extra fonts, which CI downloads) |
| `emoji/` | colour emoji painted as vectors from the `COLR` table of the built-in Noto Color Emoji: ZWJ sequences, skin tones, flags and keycaps, text and emoji presentation, any size, tables, lists, page margins |
| `typography/` | a specimen of OpenType features in EB Garamond, set in two columns that flow (`column-count`) and chosen with `font-feature-settings` and the `font-variant-*` properties: ligatures, real small capitals, old-style, lining and tabular figures, fractions, superiors, historical forms, case-sensitive forms, stylistic sets (needs EB Garamond, which CI downloads) |
| `variable-fonts/` | a specimen of variable fonts in Roboto Flex, Recursive and Fraunces: a cover whose rows are justified with the `wdth` axis, weight and width, oblique angles, optical sizes, custom axes with `font-variation-settings`, ranges in `@font-face`, `from-font` underlines (needs the fonts, which `fetch-fonts.sh` downloads next to the document; `generate.py` writes the page) |
| `design/` | gradients, blend modes, tiled patterns, rounded boxes, SVG images (clip path, mask, pattern, text), a dashboard |
| `article/` | a two-column physics letter in the layout of a journal such as Physical Review Letters: a full-width title block and abstract, then 10 pt text in two columns of 24 em that run over the pages, run-in headings, numbered MathML equations, SVG figures with real data from `generate.py` (an exact first-passage calculation and a Langevin simulation), tables with rules, numbered references, running heads on facing pages |
| `slides/` | a ten-slide conference talk on 16:9 pages: a full-bleed photo title, big-number cards, a split slide with a picture, a code slide with highlighted source, a gradient quote, a chart drawn in SVG, a before-and-after comparison, a picture mosaic, a roadmap and a closing slide; the pictures come from `generate.py` (numpy and Pillow) |
| `cv/` | a one-page CV: gradient sidebar, an illustrated portrait and icons in inline SVG, skill rings from conic gradients, bars, a timeline built from borders and generated content, stat and project cards, tags, a pull quote |
| `readme/` | the README of this repository set as a document: A4 with wide margins, justified text and page numbers, the two screenshots as a row, code blocks that stay inside the measure; `build.py` writes the page from the README with Pandoc; the page is not in the repository, the gallery workflow runs `build.py` first |

## Build locally

```
cargo build --release --features embedded-fonts
python3 gallery/build.py            # writes _site/gallery.html and its assets
python3 gallery/build.py letter     # only some documents
```

`build.py` needs `pdftoppm` and `pdfinfo` (poppler-utils) for the thumbnails and page counts.
To build the homepage, install WeasyPrint's system libraries (Pango, PangoFT2 and
HarfBuzz Subset), Node.js and npm, and the Chromium dependencies. On Linux, run these commands from the
repository root in a Python virtual environment:

```sh
python -m pip install -r gallery/landing-requirements.txt
python -m playwright install --with-deps --no-shell chromium
python gallery/landing.py            # writes the homepage and the features page
python -m http.server --directory _site
```

The benchmark table on the homepage is not measured when the site is built: it shows one fixed
set of results that is stored in `gallery/benchmarks` (the results as JSON, the raw timings as CSV,
and the PDF that every engine made of every document, which the table links to). Record a new
set on a quiet machine, or with the Benchmarks workflow, which uploads the set as an artifact to
commit:

```sh
npm install --prefix target/pagedjs-cli --ignore-scripts --no-audit --no-fund pagedjs-cli@0.4.3
python gallery/landing.py --record --out _site   # replaces gallery/benchmarks
```

It benchmarks the invoice, tables, physics article, SVG figure sheet, and book in fresh
processes, with identical HTML per workload (`stage_fonts` gives every document, the pinned
examples included, `@font-face` rules for the same TeX Gyre files and maps its font stacks to
them, so that no engine uses a font of its own), and the pinned Paged.js examples for Introductory
Business Statistics, Henry Mountains, and Moveable Type. The book benchmark uses the CSS `size`
shorthand for its existing paperback dimensions. Use `--repeats` to change the number of
measured runs. Native Chromium and the official Paged.js CLI use the same Playwright Chromium
binary. The CLI supplies the Paged.js polyfill and waits for pagination. For the Paged.js
examples, all four entries receive the original HTML, CSS, and assets from the pinned commit;
native Chromium runs with page scripts disabled, and the official CLI injects its bundled
release, while the upstream examples' browser demos import the development branch.

## Add a document

Create `gallery/<name>/index.html` (with its images next to it) and add the name to
`order.txt`. The page takes its card from the document:

- `<title>`, `<meta name="description">` and `<meta name="keywords">` (comma-separated tags);
- `<meta name="gallery-thumbnail" content="3">` to use another page than the first;
- `<meta name="gallery-fonts" content="system">` to render with the fonts installed on the
  machine. By default only the fonts built into Umbruch are used (they include Noto fonts for
  most scripts), so the output is the same everywhere.

References in the document (stylesheets, images) are resolved relative to its directory, and
only files inside that directory can be read.
