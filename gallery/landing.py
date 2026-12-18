"""Build the Pages comparison site from rendered specimens and the recorded benchmarks.

The benchmarks are timed once, with `--record`, and stored in `gallery/benchmarks`; the site shows
the stored results."""

import argparse
import csv
import html
import json
import os
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

from build import ROOT, pages
import colorimetry
from sitenav import NAV_CSS, nav
import pagedjs_benchmarks


ENGINES = {"umbruch": "Umbruch", "chromium": "Chromium", "weasyprint": "WeasyPrint"}
TYPOGRAPHY = {
    "paragraph": ("Justified paragraphs",
                  "Umbruch chooses line breaks across the paragraph using a TeX-style algorithm. "
                  "Compare the gaps between words in the first four lines.", (1,)),
    "hanging-punctuation": ("Hanging punctuation",
                            "Follow the vertical rule. It marks where the text starts. "
                            "<code>hanging-punctuation: first</code> lets opening quotation marks "
                            "sit in the margin so the first letters line up with the prose.", (1,)),
    "footnotes": ("Footnotes across facing pages",
                  "Two facing 5.5 × 8.5-inch paperback pages, shown at reduced size. Follow the note "
                  "after “old gauge” on the left page. Umbruch starts it below the text and continues "
                  "it on the right. Chromium leaves the note inline. WeasyPrint moves it to the "
                  "right page, where it runs past the bottom edge in this render.", (2, 3)),
}
LANGUAGES = {
    "cjk": ("Vertical Japanese in a bilingual document",
            "Umbruch and Chromium set the Japanese in vertical columns that read right to left, "
            "above the horizontal English translation. WeasyPrint sets both passages horizontally. "
            "Look at the quotation marks and the sideways Latin letters in “JR”.", (1,)),
    "script-shaping": ("Arabic and Devanagari shaping",
                       "Look for joined Arabic letters and the left-to-right platform code B7 inside "
                       "the right-to-left sentence. The Hindi specimen starts with the conjunct क्ष. All three "
                       "engines rendered these lines closely in this test. "
                       'See the <a href="scripts.pdf">full script specimen</a> and '
                       '<a href="poster.pdf">writing-systems poster</a>.', (1,)),
    "emoji-sequences": ("Colour emoji sequences",
                        "Umbruch and Chromium draw the scientist, Japanese flag, keycap, and octopus in colour "
                        "from the same COLRv1 font. The WeasyPrint glyph cells are empty in this render. "
                        'See the <a href="emoji.pdf">full emoji specimen</a>.', (1,)),
}
MATH = {
    "math-sums": ("Sums and products",
                  "A sum and a product with their limits above and below the sign in a display, and "
                  "the same kind of sum inside a line of text, where the limits go beside the sign.",
                  (1,)),
    "math-fences": ("Fences that grow",
                    "Parentheses around a nested fraction, around a binomial coefficient, and a brace "
                    "in front of a two-row definition: the fences are as high as what they enclose.",
                    (1,)),
    "math-roots": ("Radicals and nested fractions",
                   "Radicals inside radicals, a cube root over a quotient, and a continued fraction "
                   "whose inner fractions are set smaller at each level.", (1,)),
    "math-alphabets": ("Alphabets and indices",
                       "Double-struck, script, Fraktur and bold letters, and indices before and "
                       "after a symbol (<code>mmultiscripts</code>).", (1,)),
    "math-inline": ("Math inside a paragraph",
                    "Formulas in the middle of justified text: fractions, an integral with bounds, "
                    "a norm and a root, and what they do to the line spacing.", (1,)),
    "math-aligned": ("An aligned derivation",
                     "Two aligned rows of one derivation of <code>(1+1/n)^n</code>, with a growing "
                     "parenthesis and a fraction inside an exponent: the equals signs share a column.",
                     (1,)),
    "math-braces": ("Braces over and under a term",
                    "Two underbraces and an overbrace with their labels: the brace is as wide as the "
                    "term it spans, and the label sits at the tip.", (1,)),
    "math-matrices": ("Accents and matrices",
                      "A row of mathematical accents, and matrices in round and square brackets: the "
                      "fences are as high as the rows they enclose.", (1,)),
}
SVG = {
    "svg-plot": ("Damped oscillation plot",
                 "The plot uses styles from the page and MathML inside the SVG. Umbruch and Chromium draw "
                 "the curve and equation card. WeasyPrint shows a black panel with missing labels in this render. "
                 "See the <a href=\"figures.pdf\">full figure sheet</a>.", (1,)),
    "svg-mask": ("Masked contour map",
                 "A luminance mask makes a clear space for the label and fades the contours at the map edges. "
                 "Umbruch and Chromium show both effects. WeasyPrint draws contours through the label "
                 "and into the margin.", (1,)),
    "svg-flow": ("Flow diagram with equation labels",
                 "The smoothing coefficient and the feedback label are MathML inside the SVG. "
                 "Umbruch and Chromium draw the labels. WeasyPrint draws the boxes and arrows, "
                 "with the formula locations empty.", (1,)),
    "svg-tiger": ("Ghostscript tiger",
                  "All three engines render this classic illustration closely, including the fine strokes. "
                  'Artwork by the Ghostscript authors, via <a href="https://commons.wikimedia.org/wiki/File:Ghostscript_Tiger.svg">'
                  'Wikimedia Commons</a>. <a href="comparison/specimens/ghostscript-tiger.svg">SVG source</a> · '
                  '<a href="comparison/specimens/LICENSE-Ghostscript-Tiger.txt">AGPL-3.0-or-later</a>.', (1,)),
}
COLOR = {
    "color-swatches": ("Colours outside sRGB",
                       "Each tile is split: on the left the colour as written, on the right the same colour clipped to "
                       "sRGB. On a wide-gamut screen the halves of Umbruch’s tiles differ; on an sRGB screen they look "
                       "alike, and the hatching shows which half is outside sRGB. Umbruch writes the Display P3 and "
                       "Rec. 2020 colours with their ICC profiles and the oklch colour as CIELAB. Chromium writes all "
                       "four as sRGB. WeasyPrint keeps the oklch colour, as CIELAB, and clips the other three.", (1,)),
    "color-gradients": ("Gradients between them",
                        "Umbruch writes the two gradients outside sRGB in a Rec. 2020 ICC space. Chromium writes "
                        "sRGB gradients; in this render they are interpolated in sRGB rather than Oklab (compare "
                        "the dark middle of its first two bars), and the sweep of hues, whose ends are the same "
                        "colour, comes out as one flat colour. WeasyPrint stops with an error on this page: its "
                        "colour library cannot convert a display-p3 or oklch colour to sRGB for a gradient.", (1,)),
    "color-image": ("An image with a Display P3 profile",
                    "A PNG that the build writes: its pixels are Display P3 and it carries the Display P3 profile. "
                    "Umbruch and Chromium embed the image with its profile, so its colours stay outside sRGB. "
                    "WeasyPrint embeds the pixels without the profile, so they are read as sRGB: on a "
                    "wide-gamut screen its colours are duller than the others. On an sRGB screen it is the "
                    "other way round: Umbruch’s and Chromium’s proofs are clipped, with flat patches where "
                    "the hues leave sRGB, as they must be.", (1,)),
}
WORKLOADS = {
    "invoice": "Invoice",
    "tables": "Harbour office tables",
    "article": "Two-column physics article",
    "figures": "SVG and MathML figure sheet",
    "book": "Pride and Prejudice",
}


def render(command: list[str], source: Path, pdf: Path, *, output_option: str | None = None) -> float:
    pdf.unlink(missing_ok=True)
    output = [output_option, str(pdf)] if output_option else [str(pdf)]
    started = time.perf_counter()
    result = subprocess.run(
        [*command, source.name, *output], cwd=source.parent,
        capture_output=True, timeout=180, env={**os.environ, "RUST_LOG": "warn"},
    )
    elapsed = time.perf_counter() - started
    if result.returncode or not pdf.is_file() or pdf.stat().st_size == 0:
        log = (result.stdout + result.stderr).decode(errors="replace").strip()
        raise RuntimeError(f"{command[0]} failed to render {source}: {log}")
    return elapsed


BUNDLED_FONTS = ROOT.parent / "resources/fonts/bundled"


def bundled_font(stem: str) -> Path:
    """The WOFF2 file of a font that is built into Umbruch (see tools/fontpack)."""
    return BUNDLED_FONTS / f"{stem}-0.woff2"


def unpack_font(stem: str, destination: Path) -> None:
    """Writes a built-in font as a plain OpenType file, for the engines that are compared."""
    font = TTFont(bundled_font(stem))
    font.flavor = None
    font.save(destination)


def subset_specimen_font(
    source: Path, destination: Path, specimen: Path, font_number: int = -1,
) -> None:
    options = subset.Options()
    options.font_number = font_number
    options.layout_features = ["*"]
    with subset.load_font(source, options) as font:
        subsetter = subset.Subsetter(options)
        subsetter.populate(text=specimen.read_text(encoding="utf-8"))
        subsetter.subset(font)
        subset.save_font(font, destination, options)


def setup_inputs(out: Path) -> None:
    specimens = out / "specimens"
    shutil.copytree(ROOT / "specimens", specimens, dirs_exist_ok=True)
    fonts = ROOT.parent / "resources/fonts"
    unpack_font("texgyretermes-regular", specimens / "termes.otf")
    shutil.copyfile(fonts / "LICENSE-TeXGyre.txt", specimens / "LICENSE-TeXGyre.txt")
    unpack_font("STIXTwoMath-Regular", specimens / "stix-two-math.ttf")
    shutil.copyfile(fonts / "LICENSE-STIXTwo.txt", specimens / "LICENSE-STIXTwo.txt")
    shutil.copyfile(ROOT / "fonts/NewCM10-Book.otf", specimens / "new-cm.otf")
    shutil.copyfile(ROOT / "fonts/NewCMMath-Regular.otf", specimens / "new-cm-math.otf")
    shutil.copyfile(ROOT / "fonts/LICENSE-NewComputerModern.txt", specimens / "LICENSE-NewComputerModern.txt")
    # Keep vertical substitutions, complex-script shaping, and emoji ligatures in the shared fonts.
    subset_specimen_font(bundled_font("NotoSansCJK-Regular"), specimens / "noto-cjk-jp.otf",
                         specimens / "cjk.html")
    for source, destination in (("NotoSansArabic-Regular", "arabic.ttf"),
                                ("NotoSansDevanagari-Regular", "devanagari.ttf")):
        subset_specimen_font(bundled_font(source), specimens / destination, specimens / "script-shaping.html")
    subset_specimen_font(bundled_font("NotoColorEmoji-COLRv1"), specimens / "noto-color-emoji.ttf",
                         specimens / "emoji-sequences.html")
    shutil.copyfile(fonts / "LICENSE-Noto.txt", specimens / "LICENSE-Noto.txt")
    shutil.copyfile(fonts / "LICENSE-NotoColorEmoji.txt", specimens / "LICENSE-NotoColorEmoji.txt")
    colorimetry.write_hue_image(specimens / "p3-hues.png")
    # Keep the isolated SVG example in sync with the gallery figure and its CSS.
    sheet = (ROOT / "figures/index.html").read_text(encoding="utf-8")
    stylesheet = sheet.partition("<style>")[2].partition("</style>")[0]
    plot = re.search(r'<svg\b[^>]*\bid="motion-plot"[^>]*>.*?</svg>', sheet, re.S)
    if not stylesheet or plot is None:
        raise ValueError("The SVG comparison needs the motion plot and its stylesheet from the figure sheet")
    (specimens / "svg-plot.html").write_text(
        '<!doctype html><html lang="en"><meta charset="utf-8"><title>Damped oscillation plot</title>'
        f'<style>{stylesheet}\n@page{{size:151mm 82mm;margin:0}}'
        'html{background:white}body{padding:5mm}svg.fig{width:141mm}</style>'
        + plot.group() + "</html>",
        encoding="utf-8",
    )
    for slug in WORKLOADS:
        source = out / slug
        shutil.copytree(
            ROOT / slug, source, dirs_exist_ok=True,
            ignore=shutil.ignore_patterns(".*", "__pycache__", "*.py", "requirements.txt", "template.html", "sim.json"),
        )
    # Give all engines the same paperback page size using the CSS shorthand.
    book = out / "book/index.html"
    source = book.read_text(encoding="utf-8")
    geometry = "width: 5.5in; height: 8.5in;"
    normalized = "size: 5.5in 8.5in;"
    if geometry in source:
        source = source.replace(geometry, normalized, 1)
    elif normalized not in source:
        raise ValueError("Update the book benchmark page size to match the gallery source")
    book.write_text(source, encoding="utf-8")


def wide_gamut_proof(pdf: Path, folder: Path, stem: str, profiles: tuple[Path, Path]) -> str:
    """The proof of a page with colours outside of sRGB: the page in Display P3 (tagged, for a screen
    of a wide gamut), a map of the colours outside of sRGB (for any screen) and the colour spaces of
    the PDF. Device RGB is read as sRGB, as the CSS that it comes from means it."""
    p3, srgb = profiles
    managed = ["pdftoppm", "-png", "-r", "160", "-singlefile", "-displayprofile", str(p3),
               "-defaultrgbprofile", str(srgb), str(pdf)]
    subprocess.run([*managed, str(folder / stem)], check=True, capture_output=True)
    colorimetry.tag_display_p3(folder / f"{stem}.png")
    # The map is made from a page drawn without anti-aliasing: poppler blends the edges in the encoded
    # Display P3, and such a blend of an sRGB colour with white can be just outside of sRGB.
    with tempfile.TemporaryDirectory() as temporary:
        sharp = Path(temporary) / "sharp"
        subprocess.run([*managed[:4], "-aa", "no", "-aaVector", "no", *managed[4:], str(sharp)],
                       check=True, capture_output=True)
        colorimetry.gamut_map(sharp.with_suffix(".png"), folder / f"{stem}-gamut.png")
    spaces = colorimetry.color_spaces(pdf)
    profiles_named = [name for name in spaces if name != "CIELAB"]
    parts = []
    if profiles_named:
        parts.append(", ".join(html.escape(name) for name in profiles_named) + " (ICC profiles)")
    if "CIELAB" in spaces:
        parts.append("CIELAB")
    listing = " and ".join(parts) if parts else "device RGB only"
    return listing


def specimen_html(
    out: Path, commands: dict[str, list[str]], specimens: dict[str, tuple[str, str, tuple[int, ...]]],
    wide_gamut: tuple[Path, Path] | None = None,
) -> dict[str, str]:
    """Renders every specimen with every engine, and returns the description and the proofs of
    each specimen, by slug. With `wide_gamut` (the profiles of Display P3 and sRGB) the proofs are
    Display P3, with a map of the colours outside of sRGB (see `wide_gamut_proof`)."""
    sections = {}
    for slug, (title, description, page_numbers) in specimens.items():
        figures = []
        is_spread = len(page_numbers) > 1
        layout = "proofs proofs--spread" if is_spread else "proofs"
        folder = out / slug
        folder.mkdir(exist_ok=True)
        for engine, command in commands.items():
            pdf = folder / f"{engine}.pdf"
            try:
                render(command, out / f"specimens/{slug}.html", pdf)
            except RuntimeError as error:
                # (the colour chapter shows that an engine fails on a page; elsewhere it is an error)
                if not wide_gamut or engine == "umbruch":
                    raise
                reason = str(error).strip().splitlines()[-1].split(":")[0]
                figures.append(
                    f'<figure><figcaption>{ENGINES[engine]}</figcaption><p class="render-failed">'
                    f'Stopped with an error ({html.escape(reason)}) and wrote no PDF.</p></figure>'
                )
                continue
            count = pages(pdf)
            if count < page_numbers[-1] or (not is_spread and count != 1):
                raise ValueError(f"{pdf} has {count} pages, cannot show {page_numbers}")
            images = []
            if wide_gamut:
                listing = wide_gamut_proof(pdf, folder, engine, wide_gamut)
                figures.append(
                    f'<figure><figcaption>{ENGINES[engine]} '
                    f'<a href="comparison/{slug}/{engine}.pdf">PDF</a></figcaption>'
                    f'<div class="proof-pages"><img src="comparison/{slug}/{engine}.png" '
                    f'alt="{ENGINES[engine]} · {title}, in Display P3" loading="lazy"></div>'
                    f'<p class="gamut-label">Outside sRGB, hatched</p>'
                    f'<img class="gamut-map" src="comparison/{slug}/{engine}-gamut.png" '
                    f'alt="{ENGINES[engine]} · {title}: the colours outside sRGB, hatched" loading="lazy">'
                    f'<p class="color-spaces">Colour spaces in the PDF: {listing}</p></figure>'
                )
                continue
            for number in page_numbers:
                stem = f"{engine}-{number}" if is_spread else engine
                subprocess.run(
                    ["pdftoppm", "-png", "-r", "160", "-f", str(number), "-l", str(number),
                     "-singlefile", str(pdf), str(folder / stem)],
                    check=True, capture_output=True,
                )
                images.append(
                    f'<img src="comparison/{slug}/{stem}.png" '
                    f'alt="{ENGINES[engine]} · {title}, page {number}" loading="lazy">'
                )
            fragment = f"#page={page_numbers[0]}" if is_spread else ""
            figures.append(
                f'<figure><figcaption>{ENGINES[engine]} '
                f'<a href="comparison/{slug}/{engine}.pdf{fragment}">PDF</a></figcaption>'
                '<div class="proof-pages">' + "".join(images) + '</div></figure>'
            )
        sections[slug] = (
            f'<p>{description} <a href="comparison/specimens/{slug}.html">HTML source</a></p>'
            f'<div class="{layout}">' + "".join(figures) + '</div>'
        )
    return sections


# The chapters of the comparison page, in order: (slug, title, short title for the chapter tabs,
# introduction, specimens). The old topic pages (`typography.html`, ...) forward to the chapters.
CHAPTERS = (
    ("typography", "Typography", "Typography",
     "Compare paragraph breaks, punctuation, and footnotes across the same printed pages.", TYPOGRAPHY),
    ("math", "Math", "Math",
     "The same MathML input and math font (New Computer Modern), rendered to PDF by all three engines. "
     "WeasyPrint does not lay out MathML and prints the symbols inline. See also the "
     '<a href="math-notes.pdf">full mathematical notes</a>.', MATH),
    ("svg", "SVG", "SVG",
     "Compare the printed output of an annotated plot, a masked map, a flow diagram, and the Ghostscript "
     "tiger.", SVG),
    ("languages", "Languages, scripts & emoji", "Languages",
     "Compare vertical Japanese, joined Arabic and Devanagari letters, and colour emoji using the same "
     "font files in each engine.", LANGUAGES),
    ("color", "Wide-gamut colour", "Colour", "Colours that sRGB cannot hold: CSS Color 4 colours in Display P3, Rec. 2020 and Oklch, gradients "
     "between them, and an image with a Display P3 profile. The proofs in this chapter are rendered in Display "
     "P3 and carry its profile, so a wide-gamut screen (as on recent Macs, iPhones and iPads) shows the colours of "
     "the PDF, and an sRGB screen shows them clipped. Under each proof, a map hatches the colours outside sRGB, "
     "which works on any screen, and a line lists the colour spaces that the page is painted in.", COLOR),
)


def compare_html(bodies: dict[str, str]) -> str:
    """The comparison page: every specimen of every chapter, with links to the previous and the
    next one. Without JavaScript it is one long page; `compare.js` shows one specimen at a time and
    adds the pager (previous, a list of all specimens, next) and the arrow keys."""
    entries = [(chapter, slug, title)
               for chapter, _, _, _, specimens in CHAPTERS for slug, (title, _, _) in specimens.items()]
    chapter_titles = {slug: title for slug, title, _, _, _ in CHAPTERS}

    def turn(direction: str, index: int, here: str) -> str:
        label = "Previous" if direction == "prev" else "Next"
        if not 0 <= index < len(entries):
            if direction == "prev":
                return '<span class="turn-blank"></span>'
            return ('<a class="turn-next" href="gallery.html"><span class="turn-dir">Next</span>'
                    "The document gallery</a>")
        chapter, slug, title = entries[index]
        where = (f'<span class="turn-where"> · {html.escape(chapter_titles[chapter])}</span>'
                 if chapter != here else "")
        return (f'<a class="turn-{direction}" href="#{slug}" rel="{direction}">'
                f'<span class="turn-dir">{label}{where}</span>{html.escape(title)}</a>')

    tabs, options, chapters = [], [], []
    index = 0
    for chapter, title, short, intro, specimens in CHAPTERS:
        tabs.append(f'<li><a href="#{chapter}" data-chapter="{chapter}">{html.escape(short)}'
                    f'<span class="tab-count">{len(specimens)}</span></a></li>')
        options.append(f'<optgroup label="{html.escape(title)}">' + "".join(
            f'<option value="{slug}">{html.escape(name)}</option>'
            for slug, (name, _, _) in specimens.items()
        ) + "</optgroup>")
        sections = []
        for number, (slug, (name, _, _)) in enumerate(specimens.items(), 1):
            sections.append(
                f'<section class="specimen" id="{slug}" aria-labelledby="{slug}-title">'
                f'<h3 id="{slug}-title" tabindex="-1"><span class="folio">{number}/{len(specimens)}</span> '
                f'{html.escape(name)}</h3>{bodies[slug]}'
                f'<nav class="turn" aria-label="Previous and next comparison">'
                f'{turn("prev", index - 1, chapter)}{turn("next", index + 1, chapter)}</nav></section>'
            )
            index += 1
        chapters.append(
            f'<section class="chapter" id="{chapter}" aria-labelledby="{chapter}-title">'
            f'<div class="chapter-head"><h2 id="{chapter}-title">{html.escape(title)}</h2><p>{intro}</p></div>'
            + "\n".join(sections) + "</section>"
        )
    pager = (
        '<div class="pager" hidden>'
        '<button type="button" class="pager-prev" aria-label="Previous comparison" title="Previous (←)">←</button>'
        '<select class="pager-list" aria-label="Go to a comparison">' + "".join(options) + "</select>"
        '<span class="pager-count" aria-hidden="true"></span>'
        '<button type="button" class="pager-next" aria-label="Next comparison" title="Next (→)">→</button>'
        '<span class="pager-progress" aria-hidden="true"><span></span></span>'
        '<span class="pager-status" role="status"></span>'
        "</div>"
    )
    script = (ROOT / "compare.js").read_text(encoding="utf-8")
    return (
        '<div class="book">'
        f'<nav class="chapters" aria-label="Chapters"><ul>{"".join(tabs)}</ul></nav>{pager}'
        + "\n".join(chapters) + f"</div>\n<script>\n{script}</script>"
    )


# The topic pages that the comparison page replaced: they forward to its chapters, so that old
# links keep working (with their fragment: `math.html#math-roots` opens that specimen).
REDIRECT = """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title} · Umbruch</title>
<link rel="canonical" href="compare.html#{chapter}">
<script>location.replace("compare.html" + (location.hash || "#{chapter}"));</script>
<meta http-equiv="refresh" content="0; url=compare.html#{chapter}">
</head>
<body><p>The {title} comparisons are now on <a href="compare.html#{chapter}">the comparison page</a>.</p></body>
</html>
"""


def benchmark(
    out: Path, commands: dict[str, list[str]], repeats: int, workloads: dict[str, str] = WORKLOADS,
) -> dict[str, dict[str, dict]]:
    """Time every engine on every workload. `out/<workload>/<engine>.pdf` is the PDF of the first
    timed run and `out/timings.csv` has the raw samples. Returns, by workload and engine, the
    samples in seconds and the page count (or `{"failed": true}`)."""
    results: dict[str, dict[str, dict]] = {}
    with (out / "timings.csv").open("w", newline="", encoding="utf-8") as file:
        raw = csv.writer(file)
        raw.writerow(["document", "engine", "sample", "seconds", "pages", "status"])
        for slug, title in workloads.items():
            source = out / f"{slug}/index.html"
            timings = {key: [] for key in commands}
            page_counts = {}
            failed = set()
            engines = list(commands)
            print(f"Benchmarking {title}", flush=True)
            with tempfile.TemporaryDirectory() as temporary:
                scratch = Path(temporary) / "render.pdf"
                for sample in range(repeats + 1):
                    offset = sample % len(engines)
                    for engine in engines[offset:] + engines[:offset]:
                        if engine in failed:
                            continue
                        try:
                            seconds = render(commands[engine], source, scratch,
                                             output_option="--output" if engine == "pagedjs" else None)
                        except RuntimeError as error:
                            if engine != "pagedjs":
                                raise
                            # The official CLI can abort on CSS used in a shared input.
                            print(error, file=sys.stderr)
                            failed.add(engine)
                            (source.parent / f"{engine}.pdf").unlink(missing_ok=True)
                            raw.writerow([slug, engine, sample, "", "", "render_failed"])
                            continue
                        if sample == 0:
                            continue
                        count = pages(scratch)
                        if not count or count != page_counts.get(engine, count):
                            raise ValueError(f"Unexpected page count for {title} ({engine}): {count}")
                        if sample == 1:
                            shutil.copyfile(scratch, source.parent / f"{engine}.pdf")
                            page_counts[engine] = count
                        timings[engine].append(seconds)
                        raw.writerow([slug, engine, sample, f"{seconds:.6f}", count, "ok"])
            results[slug] = {
                engine: {"failed": True} if engine in failed
                else {"samples": timings[engine], "pages": page_counts[engine]}
                for engine in engines
            }
    return results


def table_rows(
    results: dict[str, dict[str, dict]], workloads: dict[str, str], href: str, input_href=None,
) -> str:
    """The rows of a results table: the median, the range and the page count of every cell, with
    the PDFs under `href` and the HTML input at `input_href(slug)`."""
    rows = []
    for slug, title in workloads.items():
        cells = []
        for engine, result in results[slug].items():
            if result.get("failed"):
                cells.append("<td>Render failed</td>")
                continue
            samples = result["samples"]
            cells.append(
                f'<td><strong>{statistics.median(samples):.3f} s</strong>'
                f'<small>{min(samples):.3f}–{max(samples):.3f} s<br>'
                f'<a href="{href}/{slug}/{engine}.pdf">{result["pages"]} pp.</a></small></td>'
            )
        link = input_href(slug) if input_href else f"{href}/{slug}/index.html"
        rows.append(f'<tr><th scope="row">{title}<small><a href="{link}">'
                    f'HTML input</a></small></th>{"".join(cells)}</tr>')
    return "\n".join(rows)


# The benchmark results that the site shows: recorded once with `landing.py --record`, and kept
# in the repository, so that building the site does not time anything.
RECORDED = ROOT / "benchmarks"


def save_recording(
    out: Path, results: dict, examples: dict, meta: dict,
) -> None:
    """Writes a recording to `gallery/benchmarks`: the results, the raw timings and one PDF per
    engine and document."""
    if RECORDED.exists():
        shutil.rmtree(RECORDED)
    RECORDED.mkdir()
    (RECORDED / "results.json").write_text(
        json.dumps({**meta, "documents": results, "examples": examples}, indent=1) + "\n", encoding="utf-8",
    )
    shutil.copyfile(out / "timings.csv", RECORDED / "timings.csv")
    shutil.copyfile(out / "pagedjs/timings.csv", RECORDED / "pagedjs-timings.csv")
    shutil.copyfile(out / "pagedjs/LICENSE", RECORDED / "pagedjs-LICENSE")
    for folder, workloads in ((out, results), (out / "pagedjs", examples)):
        for slug, engines in workloads.items():
            for engine, result in engines.items():
                if not result.get("failed"):
                    target = RECORDED / "pdf" / folder.name / slug if folder.name == "pagedjs" else RECORDED / "pdf" / slug
                    target.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(folder / slug / f"{engine}.pdf", target / f"{engine}.pdf")


def install_recording(out: Path) -> tuple[dict, dict, dict]:
    """Puts the recorded PDFs and timings into the site, and returns the recording."""
    path = RECORDED / "results.json"
    if not path.is_file():
        raise SystemExit("gallery/benchmarks/results.json is missing: record the benchmarks with "
                         "`python gallery/landing.py --record`")
    recording = json.loads(path.read_text(encoding="utf-8"))
    shutil.copyfile(RECORDED / "timings.csv", out / "timings.csv")
    (out / "pagedjs").mkdir(exist_ok=True)
    shutil.copyfile(RECORDED / "pagedjs-timings.csv", out / "pagedjs/timings.csv")
    shutil.copyfile(RECORDED / "pagedjs-LICENSE", out / "pagedjs/LICENSE")
    for pdf in (RECORDED / "pdf").rglob("*.pdf"):
        target = out / pdf.relative_to(RECORDED / "pdf")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(pdf, target)
    meta = {key: value for key, value in recording.items() if key not in ("documents", "examples")}
    return recording["documents"], recording["examples"], meta


# The fonts of the benchmarks. Every document is given `@font-face` rules for the same files, so no
# engine picks a font of its own: the TeX Gyre fonts that Umbruch has built in for the generic
# families (metric-compatible with Times, Helvetica and Courier), DejaVu Sans for the characters
# that they lack, and STIX Two Math for MathML.
FONT_FILES = {
    "Benchmark Serif": ("texgyretermes", ("regular", "bold", "italic", "bolditalic")),
    "Benchmark Sans": ("texgyreheros", ("regular", "bold", "italic", "bolditalic")),
    "Benchmark Mono": ("texgyrecursor", ("regular", "bold", "italic", "bolditalic")),
}
GENERIC_FAMILY = {"serif": "Benchmark Serif", "sans-serif": "Benchmark Sans", "monospace": "Benchmark Mono"}
FONT_FOLDER = "benchmark-fonts"
GENERIC = re.compile(r"(?<![\w-])(sans-serif|serif|monospace)(?![\w-])")
DECLARATION = re.compile(r"((?:--[\w-]+|font-family|font)\s*:\s*)([^;}]*)")


def font_face(family: str, file: str, weight: str, style: str) -> str:
    return (f'@font-face {{ font-family: "{family}"; src: url("{file}"); '
            f"font-weight: {weight}; font-style: {style}; }}\n")


def stage_fonts(folder: Path) -> None:
    """Makes the fonts of the document in `folder` (`index.html` and its stylesheets) the shared files.
    The generic families and every named family of a font stack (Georgia, Palatino, Arial, ...) are
    mapped to them with `@font-face`; the generic keywords are replaced by the shared family, which
    `@font-face` cannot do."""
    files = [folder / "index.html", *folder.glob("*.css")]
    named: dict[str, str] = {}

    def rewrite(match: re.Match) -> str:
        names, value = match.group(1), match.group(2)
        generic = GENERIC.findall(value)
        if not generic or "url(" in value:
            return match.group(0)
        family = GENERIC_FAMILY[generic[-1]]
        for part in re.split(r",", value):
            token = part.strip().strip("\"'")
            if token and not GENERIC.fullmatch(token) and not token.startswith(("var(", "inherit")) \
                    and not re.search(r"[\d(]", token):
                named[token] = family
        return names + GENERIC.sub(lambda g: f'"{GENERIC_FAMILY[g.group(1)]}", "Benchmark Fallback", {g.group(1)}', value)

    for path in files:
        text = path.read_text(encoding="utf-8")
        if "@font-face" in text:
            raise ValueError(f"{path} defines fonts of its own")
        path.write_text(DECLARATION.sub(rewrite, text), encoding="utf-8")
    target = folder / FONT_FOLDER
    target.mkdir(exist_ok=True)
    rules = []
    for family, (base, styles) in FONT_FILES.items():
        for style in styles:
            name = f"{base}-{style}.otf"
            unpack_font(f"{base}-{style}", target / name)
            weight = "700" if "bold" in style else "400"
            face = "italic" if "italic" in style else "normal"
            for alias in (family, *(key for key, value in named.items() if value == family)):
                rules.append(font_face(alias, name, weight, face))
    for name, weight in (("DejaVuSans.ttf", "400"), ("DejaVuSans-Bold.ttf", "700")):
        unpack_font(name.removesuffix(".ttf"), target / name)
        rules.append(font_face("Benchmark Fallback", name, weight, "normal"))
    unpack_font("STIXTwoMath-Regular", target / "STIXTwoMath-Regular.ttf")
    rules.append(font_face("Benchmark Math", "STIXTwoMath-Regular.ttf", "400", "normal"))
    rules.append('math { font-family: "Benchmark Math", math; }\n')
    # (the built-in style sheets of the engines set `monospace` for these, which no declaration of the
    # document names, at the size that browsers use for it)
    rules.append('pre, code, kbd, samp, tt { font-family: "Benchmark Mono", "Benchmark Fallback", monospace; '
                 "font-size: 13px; }\n")
    (target / "fonts.css").write_text("".join(rules), encoding="utf-8")
    index = folder / "index.html"
    text = index.read_text(encoding="utf-8")
    link = f'<link rel="stylesheet" href="{FONT_FOLDER}/fonts.css">'
    patched = re.sub(r"(<head[^>]*>)", lambda m: m.group(1) + link, text, count=1, flags=re.I)
    if patched == text:
        raise ValueError(f"{index} has no <head> to put the fonts in")
    index.write_text(patched, encoding="utf-8")


def record(args: argparse.Namespace, out: Path, commands: dict[str, list[str]]) -> None:
    """Times the engines on the benchmark documents and stores the results in `gallery/benchmarks`."""
    versions = {
        key: subprocess.check_output([*command, "--version"], text=True).strip()
        for key, command in commands.items()
    }
    pagedjs_entry = args.pagedjs_cli.resolve()
    pagedjs_package = json.loads((pagedjs_entry.parent.parent / "package.json").read_text(encoding="utf-8"))
    # Puppeteer and Playwright use the same Chromium build for both speed comparisons.
    os.environ["PUPPETEER_EXECUTABLE_PATH"] = subprocess.check_output(
        [*commands["chromium"], "--executable-path"], text=True,
    ).strip()
    # (the documents bring their fonts; Umbruch uses no others, whatever is installed)
    umbruch = [*commands["umbruch"], "--no-system-fonts"]
    commands = {**commands, "umbruch": umbruch}
    setup_inputs(out)
    for slug in WORKLOADS:
        stage_fonts(out / slug)
    benchmark_commands = {
        **commands,
        "pagedjs": ["node", str(pagedjs_entry), "--browserArgs=--no-sandbox", "--timeout", "150000"],
    }
    results = benchmark(out, benchmark_commands, args.repeats)
    folder = out / "pagedjs"
    pagedjs_benchmarks.download_inputs(folder)
    for slug in pagedjs_benchmarks.WORKLOADS:
        stage_fonts(folder / slug)
    example_commands = {
        **benchmark_commands,
        "umbruch": umbruch,
        "chromium": [*commands["chromium"], "--no-javascript"],
    }
    examples = benchmark(folder, example_commands, args.repeats, pagedjs_benchmarks.WORKLOADS)
    meta = {
        "recorded": time.strftime("%Y-%m-%d", time.gmtime()),
        "repeats": args.repeats,
        "system": f"{platform.system()} {platform.release()}, {platform.machine()}, {os.cpu_count()} logical CPUs",
        "versions": " · ".join(
            [f"{ENGINES[key]} {value.split(' ', 1)[-1]}" for key, value in versions.items()]
            + [f"Paged.js CLI {pagedjs_package['version']}"]
        ),
    }
    save_recording(out, results, examples, meta)
    print(f"Recorded the benchmarks in {RECORDED}")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--umbruch", default="target/release/umbruch")
    parser.add_argument("--weasyprint", type=Path, help="override python -m weasyprint")
    parser.add_argument("--pagedjs-cli", type=Path,
                        default=Path("target/pagedjs-cli/node_modules/pagedjs-cli/src/cli.js"),
                        help="path to the official pagedjs-cli JavaScript entry point")
    parser.add_argument("--out", type=Path, default=Path("_site"))
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--record", action="store_true",
                        help="time the engines and store the results in gallery/benchmarks, instead of "
                             "building the site (which shows the stored results and times nothing)")
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be at least one")
    dest = args.out.resolve()
    if args.record:
        if not args.pagedjs_cli.is_file():
            parser.error("install pagedjs-cli as described in gallery/README.md or pass --pagedjs-cli")
    elif not (dest / "gallery.html").is_file():
        parser.error("build gallery.html with gallery/build.py first")
    out = dest / "comparison"
    out.mkdir(parents=True, exist_ok=True)
    weasyprint = [str(args.weasyprint.resolve())] if args.weasyprint else [sys.executable, "-m", "weasyprint"]
    umbruch = [str(Path(args.umbruch).resolve())]
    commands = {
        "umbruch": umbruch,
        "chromium": [sys.executable, str(ROOT / "print_chromium.py")],
        "weasyprint": weasyprint,
    }
    if args.record:
        record(args, out, commands)
        return
    commands["umbruch"] = [*umbruch, "--no-system-fonts"]
    setup_inputs(out)
    template = (ROOT / "landing.html").read_text(encoding="utf-8")
    bodies = {}
    profiles = colorimetry.write_profiles(out / "profiles")
    for chapter, _, _, _, specimens in CHAPTERS:
        bodies.update(specimen_html(out, commands, specimens, profiles if chapter == "color" else None))
    count = len(bodies)
    (dest / "compare.html").write_text(template.format(
        title="Compare · Umbruch", heading="Compare", nav=nav("compare"), nav_css=NAV_CSS,
        intro="The same HTML input, rendered to PDF by Umbruch, Chromium, and WeasyPrint with the same "
              f"font files. {count} comparisons in {len(CHAPTERS)} chapters: turn the pages with the "
              "arrows or the arrow keys, or pick one from the list.",
        content=compare_html(bodies),
    ), encoding="utf-8")
    for chapter, title, *_ in CHAPTERS:
        (dest / f"{chapter}.html").write_text(
            REDIRECT.format(title=html.escape(title), chapter=chapter), encoding="utf-8")
    results, examples, meta = install_recording(out)
    rows = table_rows(results, WORKLOADS, "comparison")
    example_rows = table_rows(
        examples, pagedjs_benchmarks.WORKLOADS, "comparison/pagedjs",
        lambda slug: f"{pagedjs_benchmarks.REPOSITORY}/tree/{pagedjs_benchmarks.REVISION}/{slug}",
    )
    pagedjs = pagedjs_benchmarks.section(example_rows, meta["repeats"])
    homepage = (ROOT / "homepage.html").read_text(encoding="utf-8")
    content = homepage.format(
        rows=rows, repeats=meta["repeats"], pagedjs=pagedjs, recorded=meta["recorded"],
        versions=html.escape(meta["versions"]), system=html.escape(meta["system"]),
    )
    (dest / "index.html").write_text(template.format(
        title="Umbruch · HTML to PDF", heading="Umbruch", nav=nav("home"), nav_css=NAV_CSS,
        intro="Umbruch is a fully featured HTML to PDF converter. It runs on its own Rust-based layout engine, "
              "which understands a large subset of modern HTML5 and CSS plus many print-specific CSS features. "
              "Its typesetting and PDF output are of much higher quality than what typical browsers produce. "
              "For instance, pagination and paragraph layout follow TeX's model, which is based on professional "
              "book typesetting. The install is a single static ~20 MB binary (with embedded fallback fonts) "
              "and consumes much less memory than any browser.",
        content=content,
    ), encoding="utf-8")


if __name__ == "__main__":
    main()
