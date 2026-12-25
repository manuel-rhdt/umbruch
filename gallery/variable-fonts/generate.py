#!/usr/bin/env python3
"""Computes the rows of the cover and writes `index.html`.

    sh gallery/variable-fonts/fetch-fonts.sh
    python3 gallery/variable-fonts/generate.py        (needs fonttools and brotli)

In every row of the cover a wave of weight and width passes through the word. The widths of the
letters are solved with the advances of the font, so that all rows are as wide as the text block.
"""
import math
import os

from fontTools.ttLib import TTFont

HERE = os.path.dirname(os.path.abspath(__file__))
FLEX = TTFont(os.path.join(HERE, "fonts", "RobotoFlex.woff2"))

# ---------------------------------------------------------------- the cover

WORD = "Umbruch"
MEASURE = 687.8  # of the text block, in px: 210mm without the margins of 14mm
SIZE = 158  # px, which is above the largest optical size of the font (144)
ROWS = 7


def advance(letter, weight, width):
    """The advance of a letter in em."""
    glyphs = FLEX.getGlyphSet(location={"wght": weight, "wdth": width, "opsz": 144})
    return glyphs[FLEX.getBestCmap()[ord(letter)]].width / FLEX["head"].unitsPerEm


def cover_row(centre):
    """The word with the heaviest and widest letter at `centre`."""
    bump = [math.exp(-(((i - centre) / 1.25) ** 2)) for i in range(len(WORD))]
    weights = [round(100 + 900 * b) for b in bump]

    def widths(narrow):
        return [round(narrow + (151 - narrow) * b, 1) for b in bump]

    def total(narrow):
        return SIZE * sum(advance(*letter) for letter in zip(WORD, weights, widths(narrow)))

    # the width of the letters far from the wave, by bisection
    low, high = 25.0, 151.0
    assert total(low) <= MEASURE <= total(high), f"no widths fit the row at {centre}"
    while high - low > 0.01:
        middle = (low + high) / 2
        if total(middle) < MEASURE:
            low = middle
        else:
            high = middle
    letters = (
        f'<span style="font-weight:{weight};font-stretch:{width}%">{letter}</span>'
        for letter, weight, width in zip(WORD, weights, widths(low))
    )
    return f"<div>{''.join(letters)}</div>"


cover = "\n".join(cover_row(i * (len(WORD) - 1) / (ROWS - 1)) for i in range(ROWS))

# ---------------------------------------------------------------- the samples

WEIGHTS = range(100, 1001, 100)
WIDTHS = [151, 125, 100, 75, 50, 25]
grid = "\n".join(
    ["<tr><td></td>" + "".join(f"<th scope=col>{weight}</th>" for weight in WEIGHTS) + "</tr>"]
    + [
        f"<tr><th scope=row>{width}%</th>\n"
        + "\n".join(f'<td class=g style="font-weight:{weight};font-stretch:{width}%">a</td>' for weight in WEIGHTS)
        + "</tr>"
        for width in WIDTHS
    ]
)

RAMP = "Every weight between"
steps = iter(range(len(RAMP.replace(" ", ""))))
last = len(RAMP.replace(" ", "")) - 1
ramp = "".join(
    " " if letter == " " else f'<span style="font-weight:{round(100 + 900 * next(steps) / last)}">{letter}</span>'
    for letter in RAMP
)

slants = "\n".join(
    f'<div class=slant><code>oblique {angle}deg</code><span style="font-style:oblique {angle}deg">Handgloves</span></div>'
    for angle in (0, 5, 10, 15)
)

ladder = "\n".join(
    f"""<td><span style='font-variation-settings:"opsz" {size}'>Rg</span><small>{size}</small></td>"""
    for size in (9, 18, 36, 72, 144)
)

# class, axis, values, text, other settings, description
AXES = [
    ("rec", "CASL", [0, 0.25, 0.5, 0.75, 1], "Gast", "", "Recursive, from linear to casual"),
    ("rec", "MONO", [0, 0.25, 0.5, 0.75, 1], "film", "", "Recursive, from proportional to monospaced"),
    ("fra", "SOFT", [0, 25, 50, 75, 100], "Rest", ',"WONK" 0,"opsz" 144', "Fraunces, from sharp to soft"),
    ("fra", "WONK", [0, 1], "hnm", ',"opsz" 144', "Fraunces, substitutes leaning forms (GSUB feature variations)"),
    ("flex", "YTAS", [649, 700, 750, 800, 854], "bdhl", "", "Roboto Flex, height of the ascenders"),
    ("flex", "YTDE", [-305, -250, -203, -150, -98], "gpqy", "", "Roboto Flex, depth of the descenders"),
]


def axis_row(family, axis, values, text, others, description):
    cells = [f"<tr><th scope=row><code>{axis}</code><small>{description}</small></th>"]
    for value in values:
        label = str(value).replace("-", "−")
        settings = f"""font-variation-settings:"{axis}" {value}{others}"""
        cells.append(f"<td><span class={family} style='{settings}'>{text}</span><small>{label}</small></td>")
    if len(values) < 5:
        cells.append(f"<td colspan={5 - len(values)}></td>")
    return "\n".join(cells) + "</tr>"


axis_rows = "\n".join(axis_row(*axis) for axis in AXES)

grades = "\n".join(
    f"""<p class=grade style='font-variation-settings:"GRAD" {grade}'><span>The same words take the same space at every grade.</span></p>"""
    for grade in (-200, 0, 150)
)

underline = "\n".join(f'<span style="font-weight:{weight}">{weight}</span>' for weight in (300, 500, 700, 900, 1000))

# ---------------------------------------------------------------- the document

html = f"""<!DOCTYPE html>
<html lang="en">
<meta charset="utf-8">
<title>Variable fonts</title>
<meta name="description" content="A specimen of variable fonts: weight, width, slant and optical size chosen with the font properties, any other axis with font-variation-settings, ranges in @font-face, and underlines that follow the font. Every instance is embedded as a font of its own.">
<meta name="keywords" content="variable fonts, @font-face, optical size, oblique angles, from-font underlines">
<style>
@font-face {{ font-family: Flex; src: url(fonts/RobotoFlex.woff2); font-weight: 100 1000; font-stretch: 25% 151%; font-style: oblique 0deg 10deg }}
@font-face {{ font-family: Recursive; src: url(fonts/Recursive.woff2); font-weight: 300 1000; font-style: oblique 0deg 15deg }}
@font-face {{ font-family: Fraunces; src: url(fonts/Fraunces.woff2); font-weight: 100 900; font-variation-settings: "WONK" 0 }}
@font-face {{ font-family: Fraunces; src: url(fonts/Fraunces-Italic.woff2); font-weight: 100 900; font-style: italic; font-variation-settings: "WONK" 0 }}
@font-face {{ font-family: Code; src: url(fonts/Recursive.woff2); font-weight: 300 1000; font-variation-settings: "MONO" 1, "CASL" 0, "CRSV" 0 }}
@font-face {{ font-family: Narrow; src: url(fonts/RobotoFlex.woff2); font-weight: 300 600; font-stretch: 25% 60% }}

@page {{ size: A4; margin: 16mm 14mm 18mm; @bottom-left {{ content: "Variable fonts in Umbruch"; font: 8pt Flex; color: #5d7176 }} @bottom-right {{ content: counter(page); font: 8pt Flex; color: #5d7176 }} }}
@page cover {{ margin: 0; @bottom-left {{ content: none }} @bottom-right {{ content: none }} }}
body {{ margin: 0; font: 9.5pt/14pt Flex; color: #12343b }}
p {{ margin: 0 0 3mm; max-width: 132mm }}
h2 {{ margin: 0 0 3mm; font: 600 30pt/32pt Fraunces; letter-spacing: -.01em }}
h3 {{ margin: 7mm 0 2mm; font: 650 11pt/14pt Flex }}
code {{ font: 8.4pt Code; color: #b23a0a }}
small {{ display: block; font: 7.5pt/10pt Flex; color: #5d7176 }}
table {{ border-collapse: collapse; width: 100% }}
th, td {{ padding: 0; font-weight: 400; text-align: left; vertical-align: middle }}
section {{ break-before: page }}

.cover {{ page: cover; box-sizing: border-box; height: 297mm; padding: 17mm 14mm 0; background: #12343b; color: #fff }}
.wave div {{ font-size: {SIZE}px; line-height: 124px; white-space: nowrap }}
.cover h1 {{ margin: 11mm 0 2mm; font: 500 25pt/28pt Fraunces; color: #ffb066 }}
.cover p {{ max-width: 135mm; margin: 0; color: #c9d8da }}

.grid {{ table-layout: fixed }}
.grid td:first-child, .grid th[scope=row] {{ width: 12mm }}
.grid th {{ font: 8pt Flex; color: #5d7176; text-align: center }}
.grid th[scope=row] {{ text-align: left }}
.grid .g {{ font: 60pt/24mm Flex; text-align: center }}
.ramp {{ font-size: 54pt; line-height: 62pt; max-width: none; margin: 3mm 0 0 }}

.slant {{ display: flex; align-items: baseline; border-top: .4pt solid #c5d1d3; }}
.slant code {{ width: 40mm }}
.slant span {{ font: 500 50pt/21mm Recursive }}
.quote {{ font: 400 23pt/32pt Fraunces; max-width: none }}

.big {{ display: flex; gap: 8mm }}
.big {{ margin: 0 0 8mm }}
.big div {{ flex: 1 }}
.big span {{ display: block; font: 400 140pt/150pt Fraunces }}
.ladder {{ table-layout: fixed }}
.ladder span {{ display: block; font: 400 62pt/74pt Fraunces }}
.cols {{ display: flex; gap: 8mm }}
.cols div {{ flex: 1 }}
.tiny {{ font: 400 7pt/10pt Fraunces; max-width: none; margin: 0 0 1.5mm }}
.head {{ font: 400 45pt/48pt Fraunces; margin: 0 0 1.5mm }}
.big .o9, .o9 {{ font-variation-settings: "opsz" 9 }}
.big .o144, .o144 {{ font-variation-settings: "opsz" 144 }}

.axes td, .axes th {{ border-top: .4pt solid #c5d1d3; padding: 3mm 0 2.5mm }}
.axes th {{ width: 45mm; padding-right: 5mm; vertical-align: top }}
.axes td span {{ display: block; line-height: 15mm; padding-bottom: 1.5mm }}
.rec {{ font-family: Recursive; font-weight: 600; font-size: 28pt }}
.fra {{ font-family: Fraunces; font-weight: 700; font-size: 32pt }}
.flex {{ font-family: Flex; font-weight: 500; font-size: 32pt }}

.under {{ font: 34pt/46pt Recursive; max-width: none }}
.under span {{ margin-right: 5mm; text-decoration: underline; text-decoration-color: #d9571a; text-decoration-thickness: from-font; text-underline-position: from-font }}
.grade {{ font: 400 19pt/27pt Flex; margin: 0; max-width: none }}
.grade span {{ border-right: 1.2pt solid #d9571a; padding-right: 1.5mm }}
.names td, .names th {{ border-top: .4pt solid #c5d1d3; padding: 1.6mm 4mm 1.6mm 0; vertical-align: top }}
.names thead th {{ font-weight: 650; border: 0 }}
.clamp {{ font: 30pt/38pt Narrow; margin: 0 }}
</style>

<div class="cover">
<div class="wave">
{cover}
</div>
<h1>Variable fonts in Umbruch</h1>
<p>One font file, Roboto Flex. In every row a wave of weight and width passes through the word, and the other letters give way so that all rows are equally wide.</p>
</div>

<section>
<h2>Weight and width</h2>
<p><code>font-weight</code> sets the <code>wght</code> axis and <code>font-stretch</code> the <code>wdth</code> axis. Both are continuous. These are 60 instances of Roboto Flex; a static family would need a file for each.</p>
<table class="grid">
{grid}
</table>
<h3>In between the named weights</h3>
<p>From <code>font-weight: 100</code> to <code>font-weight: 1000</code>, one step for every letter.</p>
<p class="ramp">{ramp}</p>
</section>

<section>
<h2>Slant and italic</h2>
<p>An angle in <code>font-style</code> sets the <code>slnt</code> axis. CSS counts angles clockwise and OpenType counter-clockwise, so <code>oblique 10deg</code> is −10 on the axis. The font is Recursive.</p>
{slants}
<div class="slant"><code>italic</code><span style="font-style:italic">Handgloves</span></div>
<p style="margin-top:2mm"><small>Recursive has no <code>ital</code> axis, so <code>italic</code> is a slant of 14 degrees, the same as <code>oblique</code> without an angle. At 15 degrees the font itself swaps in cursive forms of the a and the v.</small></p>
<h3>Two variable files in one family</h3>
<p>The roman and the italic of Fraunces are separate files. Each <code>@font-face</code> rule says which style and which range of weights it is for, and markup finds the right file and the right weight in it.</p>
<p class="quote">Text can be <em>emphasized</em>, <strong>strong</strong>, or <strong><em>both at once</em></strong>, and <span style="font-weight:250">a light passage</span> or <em style="font-weight:250">a light italic</em> comes from the same two files.</p>
</section>

<section>
<h2>Optical size</h2>
<p>Small type needs sturdier strokes and more open shapes than large type. Fraunces has an <code>opsz</code> axis for this, shown here at one size with the two ends of the axis.</p>
<div class="big">
<div><span class="o9">Rag</span><small>drawn for 9, enlarged</small></div>
<div><span class="o144">Rag</span><small>drawn for 144</small></div>
</div>
<h3>Chosen from the font size</h3>
<p>With <code>font-optical-sizing: auto</code>, the initial value, the axis follows the font size in CSS pixels. Nothing has to be written for it.</p>
<div class="cols">
<div><p class="tiny">The hairlines of a display cut disappear in a footnote, and the heavy joints of a text cut look clumsy in a headline. In metal type every size was cut on its own, and the punchcutter made these corrections by eye.</p><small>7pt, automatic</small></div>
<div><p class="tiny o144">The hairlines of a display cut disappear in a footnote, and the heavy joints of a text cut look clumsy in a headline. In metal type every size was cut on its own, and the punchcutter made these corrections by eye.</p><small>7pt, forced to <code>"opsz" 144</code></small></div>
</div>
<div class="cols" style="margin-top:6mm">
<div><p class="head">Large and delicate</p><small>45pt, automatic</small></div>
<div><p class="head o9">Large and delicate</p><small>45pt, forced to <code>"opsz" 9</code></small></div>
</div>
<h3>The axis in between</h3>
<table class="ladder"><tr>
{ladder}</tr></table>
</section>

<section>
<h2>Any other axis</h2>
<p><code>font-variation-settings</code> sets axes that have no property of their own, by their tag.</p>
<table class="axes">
{axis_rows}
</table>
<h3>Bolder without moving a letter</h3>
<p>The <code>GRAD</code> axis of Roboto Flex changes the weight and keeps every advance width, so the lines end at the same places.</p>
{grades}
</section>

<section>
<h2>In the style sheet and in the file</h2>
<h3 style="margin-top:0">Ranges in <code>@font-face</code></h3>
<p>This rule offers Roboto Flex as a narrow family that stops at semi-bold: <code>font-weight: 300 600; font-stretch: 25% 60%</code>. Text that asks for more gets the nearest value in the range.</p>
<div class="cols">
<div><p class="clamp" style="font-weight:100">Asks for 100</p><small>gets 300, at 60% width</small></div>
<div><p class="clamp" style="font-weight:450">Asks for 450</p><small>gets 450, at 60% width</small></div>
<div><p class="clamp" style="font-weight:1000">Asks for 1000</p><small>gets 600, at 60% width</small></div>
</div>
<h3>Underlines from the font</h3>
<p>The thickness and place that a font suggests for an underline can vary with its axes. With <code>text-decoration-thickness: from-font</code> and <code>text-underline-position: from-font</code> the line grows with the weight of Recursive.</p>
<p class="under">{underline}</p>
<h3>Embedded fonts</h3>
<p>PDF has no variable fonts, so Umbruch embeds each instance as a static font with only the glyphs that it needs. This document has more than 160 embedded fonts from four font files.</p>
<table class="names">
<thead><tr><th scope="col">Style</th><th scope="col">Font in the PDF</th></tr></thead>
<tr><td><code>font: 400 45pt Fraunces</code></td><td><code>Fraunces_60opsz_400wght_0WONK</code></td></tr>
<tr><td><code>font: oblique 10deg 500 50pt Recursive</code></td><td><code>RecursiveSansLinearLight_500wght_-10slnt</code></td></tr>
<tr><td><code>font: 1000 60pt Flex; font-stretch: 25%</code></td><td><code>RobotoFlex_80opsz_1000wght_25wdth</code></td></tr>
</table>
<h3>Not covered yet</h3>
<p>The text of SVG images and MathML formulas stays in the default instance of a font. There is no <code>size-adjust</code>, no <code>font-named-instance</code>, and no synthesis of bold or oblique styles.</p>
<p><small>Roboto Flex, Recursive and Fraunces are licensed under the SIL Open Font License 1.1.</small></p>
</section>
</html>
"""

with open(os.path.join(HERE, "index.html"), "w", encoding="utf-8") as file:
    file.write(html)
