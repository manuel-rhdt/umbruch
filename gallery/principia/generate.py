#!/usr/bin/env python3
"""Sets the Definitions and the Laws of Motion of Newton's Principia in Latin and English, and writes `index.html`.

    python3 gallery/principia/generate.py

The whole document is one grid with three columns: the Latin, the numbers of the passages, and the English. Each language is
one article in its own order. The articles are `display: contents`, so that their passages are the items of the grid, and
the row number of a passage puts it beside the other language.

The texts are in `passages.txt`, a line for a row of the grid, "Latin | English". The start of the line says what it is: "=" a
chapter, "==" a heading, "!" a statement (in italics), "@" the name of a figure, and nothing a paragraph. Letters of the figures
are between asterisks.
"""
import html
import re
from math import cos, hypot, pi, sin, sqrt
from pathlib import Path

HERE = Path(__file__).resolve().parent

CSS = """
@font-face { font-family: "EB Garamond"; src: url(fonts/eb-garamond-latin-wght-normal.woff2); font-weight: 400 800; }
@font-face { font-family: "EB Garamond"; src: url(fonts/eb-garamond-latin-wght-italic.woff2); font-weight: 400 800; font-style: italic; }
@page {
  size: 170mm 240mm;
  margin: 24mm 17mm 22mm;
  @bottom-center { content: counter(page); font: 10pt "EB Garamond", serif; }
}
@page :left { @top-center { content: string(la); font: italic 10pt "EB Garamond", serif; } }
@page :right { @top-center { content: string(en); font: italic 10pt "EB Garamond", serif; } }
@page :first { @top-center { content: none; } @bottom-center { content: none; } }

body {
  margin: 0;
  display: grid;
  grid-template-columns: minmax(0, 46fr) 9mm minmax(0, 54fr);  /* (Latin is shorter) */
  font: 10.5pt/14pt "EB Garamond", serif;
}
article, aside { display: contents; }
[lang=la] > * { grid-column: 1; font-feature-settings: "locl" 0; }  /* (the font would write u as v in Latin) */
.numbers > * { grid-column: 2; }
[lang=en] > * { grid-column: 3; }
.whole { grid-column: 1 / -1; }

h2, h3, p { margin: 0; }
p { padding-bottom: 7pt; text-align: justify; hyphens: auto; hanging-punctuation: allow-end; }
h2 { padding: 21pt 0 14pt; font-size: 13.5pt; line-height: 21pt; font-weight: normal; text-align: center; letter-spacing: 0.02em; break-after: avoid; }
h3 { padding: 7pt 0 7pt; font-size: 11.5pt; line-height: 14pt; font-weight: normal; text-align: center; letter-spacing: 0.08em; text-transform: uppercase; break-after: avoid; }
.law { font-style: italic; }
.law i { font-style: normal; }
.numbers p { padding: 0; text-align: center; font-size: 7.5pt; color: #8a2b1d; }
[lang=la] > h2 { string-set: la content(text); }
[lang=en] > h2 { string-set: en content(text); }
figure { margin: 7pt 0 14pt; text-align: center; break-inside: avoid; }
figure svg { fill: none; stroke: #111; stroke-width: 0.6pt; }
figure text { fill: #111; stroke: none; font: italic 10pt "EB Garamond", serif; text-anchor: middle; }
figcaption { padding-top: 5pt; font-size: 9pt; line-height: 12pt; font-style: italic; }

.title { height: 193mm; text-align: center; break-after: page; }
.title h1 { margin: 30mm 0 0; font-size: 25pt; line-height: 35pt; font-weight: normal; letter-spacing: 0.07em; }
.title p { padding: 0; text-align: center; hyphens: manual; }
.title .en { padding-top: 9pt; font-size: 15pt; line-height: 21pt; font-style: italic; }
.title .part { padding-top: 26mm; font-size: 13pt; line-height: 19pt; }
.title .by { padding-top: 26mm; font-size: 13pt; letter-spacing: 0.08em; }
.title .texts { padding-top: 5pt; }
.sources { padding-top: 14pt; margin-top: 21pt; border-top: 0.5pt solid; font-size: 9pt; line-height: 12pt; break-inside: avoid; }
.sources p { padding: 0 0 4pt; }
"""


TITLE = """
<h1 lang="la" style="font-feature-settings: 'locl' 0">PHILOSOPHIÆ<br>NATURALIS<br>PRINCIPIA<br>MATHEMATICA</h1>
<p class="en">The Mathematical Principles<br>of Natural Philosophy</p>
<p class="part"><span lang="la" style="font-feature-settings: 'locl' 0">Definitiones · Axiomata, sive Leges Motus</span><br><i>Definitions · Axioms, or Laws of Motion</i></p>
<p class="by">ISAAC NEWTON</p>
<p class="texts">The Latin of the third edition, 1726,<br>with the English of Andrew Motte, 1729</p>
"""
SOURCES = """
<p>The Latin is the text of the third edition (London, 1726) after the reprint of Glasgow, 1871, from the scan <i>principia00newtuoft</i> of the Internet Archive. Errors of the scan are corrected, with the help of the first edition of 1687 (Project Gutenberg, no. 28233). The English is the translation by Andrew Motte (London, 1729), from the transcription in Wikisource, without its obvious misprints.</p>
<p>The numbers of the passages are not Newton’s. The paragraphs are those of Motte, and the Latin is divided in the same places. The figures are drawn anew from the text; 1, 2 and 4 also follow the diagrams of the first edition, but the circle in 2 is only in the text.</p>
"""



DESCRIPTION = (
    "The Definitions and the Laws of Motion from the Principia, in Newton’s Latin of 1726 and Andrew Motte’s English of 1729. The "
    "whole document is one CSS grid: every passage starts at the same height in both languages, and a passage that continues on "
    "the next page breaks separately in each language."
)
KEYWORDS = "CSS grid, parallel text, display: contents, page breaks in grid items, hyphenation, Latin, SVG figures, running heads"


# ---------------------------------------------------------------- the figures, drawn from the text; 1, 2 and 4 also after the diagrams of 1687

class Drawing:
    def __init__(self): self.parts, self.xs, self.ys = [], [], []
    def see(self, *points):
        for x, y in points: self.xs.append(x); self.ys.append(y)
    def line(self, *points, dash=False):
        self.see(*points)
        self.parts.append(f'<polyline points="{" ".join(f"{x:.2f},{y:.2f}" for x, y in points)}"{" stroke-dasharray=\"3 2.5\"" if dash else ""}/>')
    def path(self, d, *points): self.see(*points); self.parts.append(f'<path d="{d}"/>')
    def circle(self, x, y, r, full=False, dash=False):
        self.see((x - r, y - r), (x + r, y + r)); self.parts.append(f'<circle cx="{x:.2f}" cy="{y:.2f}" r="{r}"{" fill=\"#111\"" if full else ""}{" stroke-dasharray=\"0.8 2.4\"" if dash else ""}/>')
    def name(self, text, point, dx=0, dy=0):
        x, y = point[0] + dx, point[1] + dy + 3.4; self.see((x - 6, y - 9), (x + 6, y + 3))
        self.parts.append(f'<text x="{x:.2f}" y="{y:.2f}">{text}</text>')
    def svg(self, label):
        x, y = min(self.xs) - 3, min(self.ys) - 3; w, h = max(self.xs) + 3 - x, max(self.ys) + 3 - y
        return f'<svg role="img" aria-label="{label}" xmlns="http://www.w3.org/2000/svg" width="{w:.1f}pt" height="{h:.1f}pt" viewBox="{x:.2f} {y:.2f} {w:.2f} {h:.2f}">{"".join(self.parts)}</svg>'


def parallelogram():
    d = Drawing(); A, B, C = (0, 0), (124, 0), (22, 64); D = (B[0] + C[0], B[1] + C[1])
    d.line(A, B, D, C, A); d.line(A, D)
    d.name('A', A, -8, -3); d.name('B', B, 8, -4); d.name('C', C, -8, 4); d.name('D', D, 8, 5)
    return d.svg('A parallelogram A B D C with its diagonal A D')


def wheel():
    d = Drawing(); R, k = 74, 46  # OL and OK
    O, K, L, D = (0, 0), (-k, 0), (R, 0), (-k, sqrt(R * R - k * k))
    M, N, w = (-k, -84), (R, -40), 62
    A = (D[0], D[1] + w); s = w * k / R**2; C = (D[0] + s * D[1], D[1] + s * k)  # DC is perpendicular to OD, AC parallel to it
    # p hangs inside of the cord NP, as in the diagram of 1687. (The plate of 1729 has the cord of p at L, against the text.)
    p, P = (34, 118), (R, 118); u, v = cos(50 * pi / 180), sin(50 * pi / 180)  # the plane pG rises by 50 degrees
    H = (p[0], N[1] - (N[0] - p[0]) * u / v)  # NH is perpendicular to pG
    x, y = N[0] - p[0], N[1] - p[1]; q = 36 / hypot(x, y); Q = (p[0] + q * y, p[1] - q * x)  # pQ is perpendicular to pN
    G, foot = (p[0] + 38 * u, p[1] - 38 * v), (p[0] - 14 * u, p[1] + 14 * v)
    d.circle(0, 0, R, dash=True); d.line(K, L); d.line(O, M); d.line(O, N); d.line(O, D); d.line(M, A); d.line(D, C, A)
    d.line(N, P); d.line(N, p); d.line(p, H, N); d.line(G, foot); d.line(p, Q)
    for point in (A, P, p): d.circle(*point, 2.6, full=True)
    for text, point, dx, dy in (('O', O, 3, 9), ('K', K, -8, -4), ('L', L, 8, 0), ('M', M, -8, -4), ('N', N, 9, -2), ('D', D, -9, 3), ('A', A, -10, 2), ('C', C, 9, 1), ('P', P, 10, 2), ('p', p, 9, 6), ('H', H, -8, -3), ('Q', Q, -9, -1), ('G', G, 0, -9)): d.name(text, point, dx, dy)
    return d.svg('A wheel with the weights A and P on cords, and the weight p on a cord and an oblique plane')


def parabola():
    d = Drawing(); b, c = 104, 92; A, B, C, D = (0, 0), (b, 0), (0, c), (b, c)
    d.line(A, B, D, C, A); d.path(f'M0 0Q{b / 2} 0 {b} {c}')
    E = (0.6 * b, 0.36 * c)
    for text, point, dx, dy in (('A', A, -8, -3), ('B', B, 8, -3), ('C', C, -8, 4), ('D', D, 8, 4), ('E', E, 8, -5)): d.name(text, point, dx, dy)
    return d.svg('The rectangle A B D C and the parabola A E D')


def pendulums():
    d = Drawing(); R, a, b = 118, 10.6, 7.4  # the length of the strings, and the radii of the bodies
    # (A is larger than B, as in the diagram of 1687. With these radii the marks also keep the quantity of motion.)
    C, D = (-(a + b) / 2, 0), ((a + b) / 2, 0)
    at = lambda centre, degrees: (centre[0] + R * sin(degrees * pi / 180), R * cos(degrees * pi / 180))
    for centre, (left, right) in ((C, 'EF'), (D, 'GH')):
        x, y = at(centre, -90), at(centre, 90); d.path(f'M{x[0]} 0A{R} {R} 0 0 0 {y[0]} 0', x, y, at(centre, 0))
        d.name(left, x, -5 if left == 'E' else 7, -7); d.name(right, y, -6 if right == 'F' else 5, -7)
    d.line(at(C, -90), at(D, 90)); d.line(C, at(C, 0)); d.line(D, at(D, 0))
    for centre, text, radius in ((C, 'A', a), (D, 'B', b)):
        x = at(centre, 0); d.circle(*x, radius); d.name(text, x, 0, 19); d.name('C' if text == 'A' else 'D', centre, 0, -8)
    def marks(centre, places, side):
        for text, angle in places:
            x, y = at(centre, angle); u, v = sin(angle * pi / 180), cos(angle * pi / 180)
            d.line((x - 3 * u, y - 3 * v), (x + 3 * u, y + 3 * v)); d.name(text, (x, y), side * 10 * u, side * 10 * v)
    # RV is the retardation: RS and TV are equal, and to ST as 3 to 2
    marks(C, [('R', -66), ('S', -57), ('T', -51), ('V', -42)], 1)
    marks(C, [('r', 21), ('s', 27), ('t', 31), ('v', 37)], -1)
    marks(D, [('k', 54), ('l', 59)], 1)
    return d.svg('Two pendulums A and B with the arcs that they describe')


def earth():
    d = Drawing(); R, a = 58, 30; h = sqrt(R * R - a * a)
    d.circle(0, 0, R); d.line((-R, 0), (R, 0), dash=True); d.line((-a, -h), (-a, h)); d.line((a, -h), (a, h))
    for text, point, dx, dy in (('F', (-R, 0), -9, 0), ('I', (R, 0), 7, 0), ('E', (-a, -h), -4, -8), ('G', (-a, h), -4, 9), ('H', (a, -h), 4, -8), ('K', (a, h), 4, 9)): d.name(text, point, dx, dy)
    return d.svg('The earth, cut by the parallel planes E G and H K')


FIGURES = {f.__name__: f() for f in (parallelogram, wheel, parabola, pendulums, earth)}


# ---------------------------------------------------------------- the document

def passages(path):
    row = 1  # (the title is in the first row)
    for line in open(path, encoding="utf-8"):
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        row += 1
        mark = re.match(r"(==|=|!|@)\s*", line)
        kind, text = (mark[1], line[mark.end():]) if mark else ("", line)
        if kind == "@":
            yield row, kind, text, None
            continue
        latin, english = text.split(" | ")
        yield row, kind, latin, english


def markup(text):
    text = re.sub(r"\bFig\. (?=\d)", "Fig.\u00a0", html.escape(text, quote=False))
    return re.sub(r"\*([^*]+)\*", r"<i>\1</i>", text)


def element(row, kind, text, latin=False):
    if latin:  # (the patterns for Latin do not know j: con-junctim, ob-jiciat)
        text = re.sub(r"(?<=[a-z][bdnrs])(?=j)", "\u00ad", text)
    tag, attribute = {"=": ("h2", ""), "==": ("h3", ""), "!": ("p", ' class="law"'), "": ("p", "")}[kind]
    return f'<{tag}{attribute} style="grid-row:{row}">{markup(text)}</{tag}>'


def build():
    latin, english, numbers, whole = [], [], [], []
    for row, kind, first, second in passages(HERE / "passages.txt"):
        if kind == "@":
            whole.append(f'<figure class="whole" style="grid-row:{row}">{FIGURES[first]}<figcaption>Fig. {len(whole) + 1}</figcaption></figure>')
            continue
        latin.append(element(row, kind, first, latin=True))
        english.append(element(row, kind, second))
        if kind in ("", "!"):
            numbers.append(f'<p style="grid-row:{row}">{len(numbers) + 1}</p>')
    lines = "\n".join
    (HERE / "index.html").write_text(f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Newton’s Laws of Motion</title>
<meta name="description" content="{DESCRIPTION}">
<meta name="keywords" content="{KEYWORDS}">
<meta name="gallery-thumbnail" content="19">
<style>{CSS}</style>
</head>
<body>
<header class="whole title" style="grid-row:1">{TITLE}</header>
<article lang="la">
{lines(latin)}
</article>
<article lang="en">
{lines(english)}
</article>
<aside class="numbers">
{lines(numbers)}
</aside>
{lines(whole)}
<footer class="whole sources" style="grid-row:{row + 1}">{SOURCES}</footer>
</body>
</html>
""", encoding="utf-8")
    print(len(numbers), "passages")


if __name__ == "__main__":
    build()
