# Umbruch

[![CI](https://github.com/manuel-rhdt/umbruch/actions/workflows/rust.yml/badge.svg)](https://github.com/manuel-rhdt/umbruch/actions/workflows/rust.yml)
[![crates.io](https://img.shields.io/crates/v/umbruch.svg)](https://crates.io/crates/umbruch)
[![PyPI](https://img.shields.io/pypi/v/umbruch.svg)](https://pypi.org/project/umbruch/)

**TLDR:** HTML-to-PDF conversion using a single fast Rust binary

<p align="center"><sub><em>Two documents rendered by umbruch</em></sub></p>

<table align="center">
  <tr>
    <td align="center" width="50%">
      <a href="https://umbruch.dev/cv.pdf"><img src="docs/cv.png" width="300" alt="A one-page CV rendered by Umbruch"></a><br>
      <sub><a href="https://umbruch.dev/cv.pdf">cv.pdf</a></sub>
    </td>
    <td align="center" width="50%">
      <a href="https://umbruch.dev/article.pdf"><img src="docs/article.png" width="300" alt="A page of a two-column physics letter rendered by Umbruch"></a><br>
      <sub><a href="https://umbruch.dev/article.pdf">article.pdf</a></sub>
    </td>
  </tr>
</table>

Umbruch is a fully featured HTML to PDF converter. It runs on its own Rust-based layout engine, which understands a large subset of modern HTML5 and CSS plus many print-specific CSS features. Its typesetting and PDF output are of much higher quality than what typical browsers produce. For instance, pagination and paragraph layout follow TeX's model, which is based on professional book typesetting. The install is a single static ~20 MB binary (with embedded fallback fonts) and consumes much less memory than any browser.

This page is also available as [readme.pdf](https://umbruch.dev/readme.pdf), rendered with umbruch.

Some things you could use it for:

- typesetting markdown notes
- making a poster
- generating invoices
- creating a fancy (or boring) CV
- writing a letter
- publishing books
- saving Jupyter notebooks as PDF
- storing your recipe collection
- reports
- lecture notes
- slide decks/posters
- add PDF export to your application
- and many more

Flexibility for writers: target HTML and you have both outputs: the web page and the PDF with umbruch.

See the [project homepage](https://umbruch.dev/) for output and speed comparisons against Chrome and Weasyprint.

## Contents

- [Features](#features)
- [Install](#install)
- [Usage](#usage)
- [Options](#options)
- [How it is better than a browser](#how-it-is-better-than-a-browser)
- [From Markdown](#from-markdown)
- [Not supported](#not-supported)
- [Testing](#testing)
- [License](#license)

## Features

- **Extensive styling support.** Umbruch supports a wide subset of CSS, for [nearly any style](docs/features.md) you can imagine.
- **Advanced text justification.** Uses the LaTeX algorithm to justify text, with hyphenation in [many languages](docs/features.md).
- **Math typesetting via MathML.** Umbruch sets equations matching the quality of LaTeX but without any LaTeX installation required.
- **Embedded and inline images.** Umbruch renders SVG, JPEG and PNG natively. SVGs become vector graphics in the PDF.
- **Multi-column layout.** Including balanced columns.
- **Footnotes.** Supported directly through CSS properties.
- **Page floats.** Images and tables are placed on a page at the location an algorithm chooses for them.
- **Running headers and footers.** Page numbers, chapter or section titles.
- **Accessibility.** The PDF is tagged from the HTML, so it reads in a screen reader and copies out as text.
- **Links and cross-references.** Links to content both on the web and within the document.
- **Languages.** Supports many languages and scripts, including left-to-right text, language-aware line-breaking, and PDF text extraction (incl. Emoji). Bug reports welcome.

## Install

### Linux and MacOS

```sh
curl -fsSL https://umbruch.dev/install.sh | bash
```

The installer verifies the latest release archive against its published SHA-256 checksum and installs `umbruch` in `~/.local/bin` without `sudo`. Run the same command to update.

```sh
export PATH="$HOME/.local/bin:$PATH"
umbruch --version
```

Releases are single binaries: the fonts of the default `font-family` are built in, the fonts installed on the machine are used for everything else, and nothing has to be configured.

### Windows

There is no installer: unpack `umbruch-vX.Y.Z-x86_64-pc-windows-msvc.zip` where you want it and put that directory on `PATH`.

```powershell
$dir = "$env:LOCALAPPDATA\Programs\umbruch"
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item .\umbruch.exe $dir
$env:Path = "$env:Path;$dir"
```

The binary links the C runtime statically, so it needs no redistributable. SmartScreen asks once when it is started from a download (*More info* → *Run anyway*), because it is not signed.

### Manual install

Prebuilt archives are on the [releases page](https://github.com/manuel-rhdt/umbruch/releases): `x86_64-unknown-linux-musl` (statically linked, needs no shared library, not even fontconfig) and `aarch64-apple-darwin` (Apple silicon). Unpack one and put `umbruch` on `PATH`:

```sh
tar xzf umbruch-vX.Y.Z-x86_64-unknown-linux-musl.tar.gz
install -m 755 umbruch-vX.Y.Z-x86_64-unknown-linux-musl/umbruch ~/.local/bin/
```

On macOS the binary is not notarized, so Gatekeeper refuses a downloaded copy on its first start. Clear the quarantine attribute once:

```sh
xattr -d com.apple.quarantine ~/.local/bin/umbruch
```

### Python

```sh
pip install umbruch
```

`import umbruch` gives you `HTML(html_string).write_pdf("hello.pdf")`, `render(pdfa="2b")`, `render_png(page_number, dpi)` and a server that keeps one `umbruch --serve` process alive between documents. See [Python](docs/python.md).

## Usage

```sh
umbruch input.html output.pdf
```

That is the whole interface: an HTML file in, a PDF out. Fonts are taken from the system font directory, and a family that is not installed falls back to an embedded font, so a document renders even on a machine with no fonts of its own.

## Options

### PDF/A

```sh
umbruch --pdfa 2b input.html output.pdf
```

Writes a file conforming to the given level of PDF/A: `1b`, `2a`, `2b`, `2u`, `3a`, `3b`, `3u`. The level is declared in the XMP packet and the file carries an output intent with an sRGB profile. With `@color-profile device-cmyk` in the style sheet, the output intent is that CMYK profile instead; without one, CMYK images and `device-cmyk()` colors are an error. PDF/A-1 has no transparency, so a document that needs it is an error that names what was found, rather than a file that quietly does not conform.

### PDF 2.0

```sh
umbruch --pdf-version 2.0 input.html output.pdf
```

Writes PDF 2.0 instead of 1.7. The MathML of every formula is then in the file, as an associated file of its `Formula` structure element, so that software that supports it can read the structure of an equation and not only its glyphs. Links, bookmarks and named destinations lead to structure elements and not only to points on pages. It does not go with `--pdfa`.

### PDF/UA-2

```sh
umbruch --pdfua 2 input.html output.pdf
```

Writes a PDF 2.0 file that claims to conform to PDF/UA-2. That depends on the document: it needs a `lang`, a `<title>`, a text alternative for every image, and links to places in the document in its table of contents. If something is missing, that is an error that names it, and no file is written. (A tagged PDF 1.7 file claims PDF/UA-1 without an option.)

### PDF/X-4

```sh
umbruch --pdfx 4 input.html output.pdf
```

Writes a file for a print shop that claims to conform to PDF/X-4. The style sheet has to name the ICC profile of the press (`@color-profile device-cmyk`), and the document needs a `<title>`. If one is missing, that is an error that names it, and no file is written. PDF/X does not allow links, so they are left out; bookmarks stay. The file is PDF 1.6 without tags, and does not go with `--pdfa`, `--pdfua` or `--pdf-version`: write a second file for the screen. Pages get their bleed and marks from `@page` (see [features](docs/features.md)).

There is no free validator for PDF/X. Umbruch follows the rules that other tools publish, not the text of ISO 15930-7, so check a file with the preflight of your print shop.

### Reproducible output

```sh
SOURCE_DATE_EPOCH=0 umbruch input.html output.pdf
```

A PDF has the time at which it was written, so two runs give different files. With the environment variable [`SOURCE_DATE_EPOCH`](https://reproducible-builds.org/specs/source-date-epoch/) (in seconds since 1970) it has that time instead, and the same document always gives the same bytes. For a document in git, the time of its last commit is a good one: `SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)`.

### Cropping

```sh
umbruch --crop input.html output.pdf
```

One page as large as the content instead of pages in a series: no page breaks, no margins, no `@page` rules or margin boxes. Good for an invoice, a label, a ticket, or a snippet of a document that you want as a single page.

### Built-in fonts

```sh
umbruch --no-system-fonts input.html output.pdf
```

Only `@font-face` and the fonts built into the binary, so the output does not depend on the machine that renders it. It is also faster on a machine with very many fonts, where reading them takes longer than the document.

These keywords always stand for built-in fonts, also without the option: `sans-serif` and `system-ui` (TeX Gyre Heros, like Helvetica), `serif` (TeX Gyre Termes, like Times), `monospace` (Source Code Pro) and `math` (STIX Two Math).

### PNG output

Give the output a `.png` path and every page is written as a PNG image instead of a PDF, from a single layout.

```sh
umbruch input.html report.png
umbruch --pages 2-4 --png-dpi 144 input.html report.png
```

The first writes `report-1.png`, `report-2.png` and so on; `--pages` selects one page or an inclusive range, numbered from one, and `--png-dpi` sets the resolution (96 by default). A single page number with `-` as the output path writes one PNG to stdout.

PNG does not go through the PDF: Umbruch has its own rendering backend and paints the laid-out pages with it.

## How it is better than a browser

Browsers print web pages; Umbruch sets a document.

- **Lower resource usage.** Consumes much less memory and starts much quicker than browsers.
- **Very high quality MathML support.** Uses [formel](https://github.com/manuel-rhdt/formel) for MathML rendering.
- **Optimal paragraph breaking.** Paragraphs are broken as TeX does with the Knuth and Plass model, rather than line by line. A line that would have been loose is avoided by making the ones before it a little different, which is what makes a page look set rather than typed.
- **Page floats.** `float: top` and `float: bottom` take a box out of the flow and place it at the top or bottom of a page, the way TeX places figures and tables.
- **Advanced paged media.** Counters and running headers and footers (`@page` margin boxes with `counter(page)`, named pages, `:nth()` page groups), cross-references (`target-counter()`, `target-text()`, `leader()`), and footnotes as the CSS draft describes them, through page floats.
- **Accessible PDFs.** The output is tagged, with headings, paragraphs, lists, tables, links, figures, formulas and tables of contents, and the PDF/UA identifier.

## From Markdown

[Pandoc](https://pandoc.org) turns Markdown into HTML and Umbruch turns that HTML into a PDF:

```sh
pandoc document.md -s -o document.html
umbruch document.html document.pdf
```

Or in one line:

```sh
pandoc document.md -s -t html | umbruch - document.pdf
```

The title, the authors, the date, the keywords and the language of the document go to the metadata of the PDF. So do `<meta>` elements with Dublin Core or `citation_*` names, which can be added with `--include-in-header`; [features](docs/features.md) lists them.

## Not supported

- **Nothing is loaded from the web.** Images and style sheets must be files in the same directory as the document (or its subdirectories), or `data:` URIs. A file outside that directory is an error, and an absolute path is no exception. A reference that cannot be loaded (a URL, a missing file, a file outside the directory) is logged as an error on standard error and the rest of the document is still rendered; so is a declaration that is dropped, as a warning. This is for security: a document cannot make the renderer read a file or fetch a URL that it chooses.
- **JavaScript.** It is not executed and is out of scope. Umbruch renders the document as it is in the file.
- **Interactive forms.** They are rendered as static content, and form controls show their values.
- **Some image formats.** Animated GIF and WebP show only the first frame; AVIF, HEIC, JPEG XL, BMP, TIFF and ICO are not read.

## Testing

The gallery is rendered on every push, and the PDFs are validated with [veraPDF](https://verapdf.org) for PDF/UA-1, PDF/UA-2 and PDF/A conformance, so that a change that breaks a document is caught before it is released.

## License

MIT. See [LICENSE](LICENSE).
