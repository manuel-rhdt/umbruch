"""Build the Pages site from rendered specimens and the recorded benchmarks.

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
# Only show other engines where the difference is visible in the example.
SIDE_BY_SIDE = {"paragraph", "hanging-punctuation", "footnotes", "color-swatches"}
TYPOGRAPHY = {
    "paragraph": ("Justified paragraphs",
                  "In a narrow column, a single long word can leave wide gaps on the line before it. "
                  "Umbruch adjusts earlier line breaks to keep the spaces between words more even.", (1,)),
    "hanging-punctuation": ("Hanging punctuation",
                            "Let opening quotation marks hang in the margin so the first letters line up. "
                            "The thin rule marks the left edge of the text.", (1,)),
    "footnotes": ("Footnotes across facing pages",
                  "The note after “old gauge” is too long to fit on the left page. Umbruch starts it "
                  "there and continues it on the right. In this example Chromium leaves the note in "
                  "the paragraph and WeasyPrint moves the whole note to the next page.", (2, 3)),
}
LANGUAGES = {
    "cjk": ("Vertical Japanese",
            "Set Japanese in columns that read from right to left, with a horizontal English "
            "translation underneath. The Latin initials “JR” turn sideways within the column.", (1,)),
    "script-shaping": ("Arabic and Hindi",
                       "The platform number B7 reads left to right inside the Arabic sentence. "
                       'In Hindi, the first two consonants join to form क्ष. '
                       'See the <a href="scripts.pdf">full sample</a> or the '
                       '<a href="poster.pdf">writing systems poster</a>.', (1,)),
    "emoji-sequences": ("Colour emoji",
                        'The scientist and the Japanese flag each combine several characters into one '
                        'colour symbol. <a href="emoji.pdf">More emoji in print</a>.', (1,)),
}
MATH = {
    "math-sums": ("Sums and products",
                  "In a displayed equation, the limits sit above and below the sum. In a sentence, "
                  "they move to the side to keep the line compact.", (1,)),
    "math-fences": ("Parentheses and braces",
                    "Parentheses grow to fit a nested fraction. A single brace spans both rows "
                    "of the piecewise definition.", (1,)),
    "math-roots": ("Roots and nested fractions",
                   "The root bar covers the entire expression, even when it contains another root. "
                   "Each level of the continued fraction uses smaller type.", (1,)),
    "math-alphabets": ("Mathematical alphabets and indices",
                       "Distinguish symbols with double-struck, script or Fraktur letters. "
                       "You can put indices on either side of a symbol.", (1,)),
    "math-inline": ("Equations in a paragraph",
                    "Inline fractions and integrals share a baseline with the surrounding text. "
                    "Tall expressions get extra room between lines.", (1,)),
    "math-aligned": ("Aligned equations",
                     "Line up the equals signs in a derivation, even when one step has a fraction "
                     "in an exponent.", (1,)),
    "math-braces": ("Labels above and below a term",
                    "Use a brace to label part of an equation. The label stays centred over or "
                    "under the terms it describes.", (1,)),
    "math-matrices": ("Accents and matrices",
                      "Accents sit over individual symbols, while the brackets around a matrix "
                      "extend to cover all its rows.", (1,)),
}
SVG = {
    "svg-plot": ("Equations in a plot",
                 'The plot uses the page’s stylesheet and the same MathML as the article text. '
                 'See the <a href="figures.pdf">full figure sheet</a>.', (1,)),
    "svg-mask": ("Labels on a contour map",
                 "An SVG mask clears space behind the label and fades the contours at the edges "
                 "of the map.", (1,)),
    "svg-flow": ("Flow diagrams",
                 "Write the smoothing coefficient and feedback label as equations directly in the "
                 "diagram, without exporting them as separate images.", (1,)),
    "svg-tiger": ("Ghostscript tiger",
                  'Zoom in on the whiskers in the PDF to see the fine strokes. '
                  'Artwork by the Ghostscript authors, via <a href="https://commons.wikimedia.org/wiki/File:Ghostscript_Tiger.svg">'
                  'Wikimedia Commons</a>. <a href="comparison/specimens/ghostscript-tiger.svg">SVG source</a> · '
                  '<a href="comparison/specimens/LICENSE-Ghostscript-Tiger.txt">AGPL-3.0-or-later</a>.', (1,)),
}
COLOR = {
    "color-swatches": ("Colours outside sRGB",
                       "Each tile pairs the original colour on the left with a version clipped to sRGB "
                       "on the right. Umbruch keeps all four originals. In this example Chromium clips "
                       "all four to sRGB and WeasyPrint keeps only the Oklch colour.", (1,)),
    "color-gradients": ("Wide-gamut gradients",
                        "A gradient can pass through several hues even when it starts and ends on "
                        "the same colour. The hatched areas show where the sweep goes beyond sRGB.", (1,)),
    "color-image": ("Display P3 images",
                    "Umbruch keeps the colour profile of a Display P3 image in the PDF so a "
                    "wide-gamut screen can show its original colours.", (1,)),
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
    """Renders each example with the selected engines, and returns the description and the proofs of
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
            if engine != "umbruch" and slug not in SIDE_BY_SIDE:
                continue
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
                    f'<details class="color-spaces"><summary>PDF colour spaces</summary>{listing}</details></figure>'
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


# Chapter slug, title, tab label, introduction and examples.
CHAPTERS = (
    ("typography", "Typography", "Typography",
     "These examples use the same HTML and fonts in each renderer.", TYPOGRAPHY),
    ("math", "Math", "Math",
     'Write equations in MathML directly in your HTML. See the <a href="math-notes.pdf">math notes</a> '
     'for a complete document.', MATH),
    ("svg", "SVG", "SVG",
     "SVG figures stay sharp when you zoom in on the PDF.", SVG),
    ("languages", "Languages, scripts & emoji", "Languages",
     "Mix writing directions and scripts on the same page.", LANGUAGES),
    ("color", "Wide-gamut colour", "Colour",
     "On a wide-gamut display you can see colours beyond sRGB. On any screen, the hatching "
     "below each preview shows where those colours appear.", COLOR),
)


def features_html(bodies: dict[str, str]) -> str:
    """The features page: every specimen of every chapter, with links to the previous and the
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
                f'<nav class="turn" aria-label="Previous and next example">'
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
        '<button type="button" class="pager-prev" aria-label="Previous example" title="Previous (←)">←</button>'
        '<select class="pager-list" aria-label="Go to an example">' + "".join(options) + "</select>"
        '<span class="pager-count" aria-hidden="true"></span>'
        '<button type="button" class="pager-next" aria-label="Next example" title="Next (→)">→</button>'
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


# The topic pages that the features page replaced: they forward to its chapters, so that old
# links keep working (with their fragment: `math.html#math-roots` opens that specimen).
REDIRECT = """<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>{title} · Umbruch</title>
<link rel="canonical" href="features.html{fragment}">
<script>location.replace("features.html" + (location.hash || "{fragment}"));</script>
<meta http-equiv="refresh" content="0; url=features.html{fragment}">
</head>
<body><p><a href="features.html{fragment}">View Umbruch features</a></p></body>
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


def write_api_page(dest: Path, template: str) -> None:
    root = "../"
    api = dest / "api"
    api.mkdir(exist_ok=True)
    (api / "index.html").write_text(template.format(
        title="PDF API · Umbruch", heading="PDF API", nav=nav("api", root=root), nav_css=NAV_CSS,
        intro='Send HTML or Markdown to <a href="https://pdf.umbruch.dev/">pdf.umbruch.dev</a> '
              'and get a PDF back. No installation or API key required.',
        content=(ROOT / "api.html").read_text(encoding="utf-8"), root=root,
    ), encoding="utf-8")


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
    (dest / "features.html").write_text(template.format(
        title="Features · Umbruch", heading="Features", nav=nav("features"), nav_css=NAV_CSS,
        intro='See how Umbruch sets a <a href="#footnotes">long footnote</a>, '
              'fits <a href="#math-inline">equations into a paragraph</a> or preserves '
              '<a href="#color-swatches">colours outside sRGB</a>.',
        content=features_html(bodies), root="",
    ), encoding="utf-8")
    for chapter, title, *_ in CHAPTERS:
        (dest / f"{chapter}.html").write_text(
            REDIRECT.format(title=html.escape(title), fragment=f"#{chapter}"), encoding="utf-8")
    (dest / "compare.html").write_text(REDIRECT.format(title="Features", fragment=""), encoding="utf-8")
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
        intro='Umbruch turns HTML and CSS into PDF without a browser. Use it to typeset a book with '
              '<a href="features.html#footnotes">footnotes that continue across pages</a> or a paper '
              'with <a href="features.html#svg-plot">equations in the figures</a>.',
        content=content, root="",
    ), encoding="utf-8")
    write_api_page(dest, template)


if __name__ == "__main__":
    main()
