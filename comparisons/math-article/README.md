# Comparison: one math-heavy article, four typesetters

Source: chapter 2 of *Quantifying the Flow of Information* (CC BY 4.0, published as Phys. Rev. X
**13**, 041017): 32 display equations, 2 figures, about 50 citations. The same `paper.qmd` is set by

| Output | Pipeline | Notes |
|---|---|---|
| LaTeX | Quarto → pdfTeX (KOMA `scrartcl`, TeX Gyre Termes, microtype) | Quarto's default LaTeX template |
| Typst | Quarto → Typst 0.14 | TeX Gyre Termes |
| Umbruch | Quarto → Pandoc HTML + MathML → Umbruch 0.9.2 (`integrations/quarto`) | `normalize.css`: A4, 10 pt, 25 mm |

All three get A4, 10 pt, 25 mm margins and `lang: en`. Differences that remain: the math font (each engine
uses its own), line spacing and the space around equations (each template's default), the text of the
equation numbers (Quarto writes `\qquad (n)` into the TeX for Umbruch).

## Evenness of justified lines (`gaps.py`)

For each full-width line of running text, the mean gap between words, relative to the median gap of
the document. `sd` is the spread of that ratio (lower is more even); `loose` and `tight` are the
shares of lines more than 30 % wider or 25 % narrower than the median.

| | lines | sd | loose | tight | hyphenated line ends |
|---|---:|---:|---:|---:|---:|
| LaTeX + microtype | 303 | 0.133 | 3.0 % | 3.3 % | 2 |
| LaTeX, microtype disabled | 304 | 0.208 | 7.6 % | 10.5 % | 24 |
| Typst | 358 | 0.215 | 9.8 % | 10.3 % | 6 |
| Umbruch | 245 | 0.200 | 8.6 % | 6.9 % | 2 |

Reading: Umbruch's line breaking is on a par with plain LaTeX and Typst on this document. The lead of
LaTeX comes from microtype's glyph expansion, which Umbruch does not have. Umbruch reaches its
figure with 2 hyphenated line ends against 24 for plain LaTeX, which is a different trade-off
(looser lines instead of hyphens), not obviously better or worse.

## Limits of this comparison

One document, one metric, one run. The metric says nothing of page breaking, the look of the math,
floats, or the space around displays. The line counts differ (245 to 358), so the sets of lines
measured differ. Prince, Chrome and WeasyPrint are not in the table (WeasyPrint does not render
MathML). Nothing was tuned for any engine beyond the shared parameters.

## Reproduce

```sh
quarto render paper.qmd --to pdf     -o paper-pdf.pdf       # needs TeX Live with tgtermes
quarto render paper.qmd --to typst   -o paper-typst.pdf
quarto render paper.qmd --to umbruch-pdf -o paper-umbruch-pdf.pdf   # with the extension, see integrations/quarto
python3 gaps.py paper-pdf.pdf paper-typst.pdf paper-umbruch-pdf.pdf
```

The figures need `rsvg-convert -f pdf` copies next to the SVGs for LaTeX. The source has been
cleaned of leftover `\label{}` commands inside math and of two cross-references to other chapters.
