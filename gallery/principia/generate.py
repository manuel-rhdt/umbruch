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
from math import cos, radians, sin, sqrt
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
figure svg { fill: none; stroke: #111; stroke-width: 0.6px; }  /* (px is the unit of the drawing, which is a point) */
figure text { fill: #111; stroke: none; font: 11px "EB Garamond", serif; text-anchor: middle; }
figure .small { font-style: italic; }
figure .ball { fill: #fff; }
figure .shade { stroke-width: 0.35px; }
figure .dots { stroke-width: 1.1px; stroke-dasharray: 0.45px 0.45px; }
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
<p>The Latin is the text of the third edition (London, 1726) after the reprint of Glasgow, 1871, from the scan <i>principia00newtuoft</i> of the Internet Archive. Errors of the scan are corrected, with the help of the first edition of 1687 (Project Gutenberg, no. 28233) and of scans of the edition of 1726. The English is the translation by Andrew Motte (London, 1729), from the transcription in Wikisource, without its obvious misprints.</p>
<p>The numbers of the passages are not Newton’s. The paragraphs are those of Motte, and the Latin is divided in the same places. The figures are drawn anew after the woodcuts of the third edition, also where these are not true to the text: <i>pQ</i> is not perpendicular to <i>pN</i>, the curve <i>AED</i> does not touch <i>AB</i>, and <i>RS</i>, <i>ST</i>, <i>TV</i> are equal.</p>
"""



DESCRIPTION = (
    "The Definitions and the Laws of Motion from the Principia, in Newton’s Latin of 1726 and Andrew Motte’s English of 1729. The "
    "whole document is one CSS grid: every passage starts at the same height in both languages, and a passage that continues on "
    "the next page breaks separately in each language."
)
KEYWORDS = "CSS grid, parallel text, display: contents, page breaks in grid items, hyphenation, Latin, SVG figures, running heads"


# ---------------------------------------------------------------- the figures

# They follow the woodcuts of the edition of 1726. The numbers are measured in a scan with 600 dots per inch, without the tilt of
# the page. Where a woodcut agrees with the text within the accuracy of its cutter, the figure is exact. Where it does not,
# the figure follows the woodcut: pQ is not perpendicular to pN, the curve AED does not touch AB, and RS, ST, TV are equal.
SCALE = 0.144  # points for a dot, 1.2 times the size in print
MIDDLE = {"r": 0.2, "s": 0.2, "v": 0.2, "t": 0.27, "k": 0.35, "l": 0.35, "p": 0.08}  # of the letter, above its baseline (em)


class Drawing:
    def __init__(self):
        self.parts, self.xs, self.ys = [], [], []

    def see(self, x, y, margin=0):
        self.xs += [(x - margin) * SCALE, (x + margin) * SCALE]
        self.ys += [(y - margin) * SCALE, (y + margin) * SCALE]
        return f"{x * SCALE:.2f},{y * SCALE:.2f}"

    def line(self, *points):
        self.parts.append(f'<polyline points="{" ".join(self.see(*p) for p in points)}"/>')

    def curve(self, *points, kind=""):
        a, b, c, d = (self.see(*p) for p in points)
        self.parts.append(f'<path{kind} d="M{a}C{b} {c} {d}"/>')

    def arc(self, centre, r, start, end, kind=""):
        """From `start` to `end` in degrees, clockwise from the right."""
        a, b = ((centre[0] + r * cos(radians(t)), centre[1] + r * sin(radians(t))) for t in (start, end))
        self.parts.append(f'<path{kind} d="M{self.see(*a)}A{r * SCALE:.2f} {r * SCALE:.2f} 0 {int(end - start > 180)} 1 {self.see(*b)}"/>')

    def circle(self, centre, r, kind=""):
        self.see(*centre, r)
        self.parts.append(f'<circle{kind} cx="{centre[0] * SCALE:.2f}" cy="{centre[1] * SCALE:.2f}" r="{r * SCALE:.2f}"/>')

    def ball(self, centre, r, *shades):
        """A body with its shading: arcs with a radius, a start and an end. It covers the lines behind it."""
        self.circle(centre, r, ' class="ball"')
        for radius, start, end in shades:
            self.arc(centre, radius, start, end, ' class="shade"')

    def name(self, text, point, dx, dy, size=11):
        """The capitals are upright and the small letters are italic; (dx, dy) is the way from the point to the middle of the letter."""
        x, y = point[0] + dx, point[1] + dy
        self.see(x, y, 32)
        kind = ' class="small"' if text.islower() else ""
        length = "" if size == 11 else f' style="font-size:{size}px"'
        self.parts.append(f'<text{kind}{length} x="{x * SCALE:.2f}" y="{y * SCALE + MIDDLE.get(text, 0.325) * size:.2f}">{text}</text>')

    def svg(self, label):
        x, y = min(self.xs) - 1, min(self.ys) - 1
        w, h = max(self.xs) + 1 - x, max(self.ys) + 1 - y
        return (f'<svg role="img" aria-label="{label}" xmlns="http://www.w3.org/2000/svg" width="{w:.1f}pt" height="{h:.1f}pt" '
                f'viewBox="{x:.2f} {y:.2f} {w:.2f} {h:.2f}">{"".join(self.parts)}</svg>')


def parallelogram():
    d = Drawing()
    A, B, C, D = (0, 0), (859, 0), (128, 455), (987, 455)
    d.line(A, B, D, C, A)
    d.line(A, D)
    d.name("A", A, -43, -23), d.name("B", B, 46, -38), d.name("C", C, -30, 36), d.name("D", D, 37, 44)
    return d.svg("A parallelogram A B D C with its diagonal A D")


def wheel():
    d = Drawing()
    k, R = 594, 629  # OK and OL
    O, K, L, D = (0, 0), (-k, 0), (R, 0), (-k, sqrt(R * R - k * k))  # OD is equal to OL
    M, N = (-k, -267), (R, -122)
    A, P, p, r = (-k, D[1] + 682), (R, 808), (328, 716), 38  # the bodies
    s = (A[1] - D[1]) * k / R**2
    C = (D[0] + s * D[1], D[1] + s * k)  # DC is perpendicular to OD, and AC is parallel to it
    u, v = cos(radians(47)), sin(radians(47))
    H = (p[0], N[1] - (N[0] - p[0]) * u / v)  # NH is perpendicular to pG
    foot = (p[0], p[1] + 60)  # where the planes pG and pQ meet, below the body
    G, end = (foot[0] + 379 * u, foot[1] - 379 * v), (foot[0] - 307 * u, foot[1] + 307 * v)
    Q = (foot[0] - 331, foot[1] - 331)
    d.line(M, A), d.line(K, L), d.line(M, O, N), d.line(O, D, C, A), d.line((R, -190), P)
    d.line(p, H, N, p), d.line(Q, foot), d.line(G, end)
    for body in (A, p, P):
        d.ball(body, r, (30, 0, 359.9), (23, 10, 150), (23, 190, 240), (16, 30, 120))
    d.name("M", M, -41, -13), d.name("K", K, -44, 6), d.name("D", D, -43, -3), d.name("A", A, 8, 88), d.name("C", C, 46, 30)
    d.name("O", O, 3, -51), d.name("H", H, -54, 14), d.name("N", N, 57, 2), d.name("L", L, 49, 10), d.name("P", P, -4, 90)
    d.name("G", G, -25, -37), d.name("Q", Q, -18, 66), d.name("p", p, -99, 68)
    return d.svg("Radii of a wheel with the weights A and P on cords, and the weight p on a cord and an oblique plane")


def parabola():
    d = Drawing()
    A, B, C, D = (0, 0), (574, -167), (0, 668), (574, 501)
    d.line(A, B, D, C, A)
    d.curve(A, (379, -51), (457, 224), D, kind=' class="dots"')
    d.name("A", A, -80, 24), d.name("B", B, 58, -24), d.name("C", C, -12, 51), d.name("D", D, 51, 50), d.name("E", A, 432, 97)
    return d.svg("The parallelogram A B D C and the parabola A E D")


def pendulums():
    d = Drawing()
    R, a, b = 662, 93, 52  # the length of the strings, and the radii of the bodies
    C, D = (0, 0), (a + b, 0)
    A, B = (C[0], R), (D[0], R)
    E, F, G, H = (C[0] - R, 0), (C[0] + R, 0), (D[0] - R, 0), (D[0] + R, 0)
    d.line(E, H), d.line(C, A), d.line(D, B)
    d.arc(C, R, 0, 180), d.arc(D, R, 0, 180)
    d.ball(A, a, (86, 0, 359.9), (78, 20, 330), (70, 40, 325), (61, 75, 300), (51, 100, 250))
    d.ball(B, b, (46, 330, 510), (46, 200, 290), (40, 30, 150), (40, 240, 300))
    for text, point, dx in (("E", E, -8), ("G", G, -10), ("C", C, 1), ("D", D, 0), ("F", F, 11), ("H", H, 13)):
        d.name(text, point, dx, -37)
    d.name("A", A, 6, -8, size=12.5), d.name("B", B, 4, -1, size=9.5)

    def marks(centre, side, half, places):
        for text, angle, dx, dy in places:  # the angle is from the string
            u, v = side * sin(radians(angle)), cos(radians(angle))
            x, y = centre[0] + R * u, centre[1] + R * v
            d.line((x - half * u, y - half * v), (x + half * u, y + half * v))
            d.name(text, (x, y), dx, dy)

    marks(C, -1, 21, (("R", 69.7, -53, 5), ("S", 64.2, -46, 13), ("T", 58.6, -51, 15), ("V", 53.1, -48, 13)))
    marks(C, 1, 16, (("r", 42.4, -41, -19), ("s", 46.9, -28, -23), ("t", 51.3, -27, -33), ("v", 55.8, -23, -32)))
    marks(D, 1, 21, (("k", 68.1, 54, 13), ("l", 73.5, 59, -17)))
    return d.svg("Two pendulums A and B with the arcs that they describe")


def earth():
    d = Drawing()
    R, a = 469, 321  # the radius, and the distance of the planes from the centre
    h, u, v = sqrt(R * R - a * a), cos(radians(2)), sin(radians(2))  # the woodcut leans by 2 degrees
    E, G, H, K, F, I = ((x * u + y * v, y * u - x * v) for x, y in ((-a, -h), (-a, h), (a, -h), (a, h), (-R, 0), (R, 0)))
    d.circle((0, 0), R)
    d.line(E, G), d.line(H, K)
    d.name("E", E, -18, -39), d.name("H", H, 26, -47), d.name("F", F, -45, -30), d.name("I", I, 22, -48), d.name("G", G, -26, 47), d.name("K", K, 14, 46)
    return d.svg("The earth, cut by the parallel planes E G and H K")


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
