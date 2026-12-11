#!/usr/bin/env python3
"""Writes a static copy of every variant of the script-parameterized reftests of
tests/wpt/css/css-text/text-spacing-trim into tests/wpt/umbruch/text-spacing-trim.

The WPT tests have `<meta name="variant" content="?class=halt,htb&lang=ja">` and a script
(support/variant-class.js, support/variant-feature.js) that turns the query into attributes of the
root element: `class`, `lang`, and `style` (`style=...` and `feature=x` as font-feature-settings).
Umbruch runs no scripts, so this does what the scripts do and writes the root element out. The
reference gets the same attributes (WPT applies the query of the test to its reference too).
Usage: tools/expand_wpt_variants.py   (from the root of the repository)
"""
import html
import re
import sys
from pathlib import Path
from urllib.parse import parse_qs

SRC = Path("tests/wpt/css/css-text/text-spacing-trim")
DST = Path("tests/wpt/umbruch/text-spacing-trim")


def attributes(query):
    params = parse_qs(query.lstrip("?"))
    attrs = {}
    classes = [c for value in params.get("class", []) for c in value.split(",")]
    if classes:
        attrs["class"] = " ".join(classes)
    if "lang" in params:
        attrs["lang"] = params["lang"][0]
    styles = list(params.get("style", [])) + [f"font-feature-settings: '{f}'" for f in params.get("feature", [])]
    if styles:
        attrs["style"] = ";".join(styles)
    return attrs


def rewrite(text, attrs, ref_name=None):
    # the scripts and the variants are what this replaces
    text = re.sub(r'<script src="support/variant-(class|feature)\.js"></script>\n', "", text)
    text = re.sub(r'<meta name="variant"[^>]*>\n', "", text)
    if ref_name:
        text = re.sub(r'(<link rel="match" href=")[^"]*(")', lambda m: m.group(1) + ref_name + m.group(2), text)
    root = "<html" + "".join(f' {k}="{html.escape(v, quote=True)}"' for k, v in attrs.items()) + ">\n"
    # the root element goes after the doctype
    return re.sub(r"(<!DOCTYPE html>\n)", lambda m: m.group(1) + root, text, count=1)


def main():
    DST.mkdir(parents=True, exist_ok=True)
    for old in DST.glob("*.html"):
        old.unlink()
    count = 0
    for test in sorted(SRC.glob("*.html")):
        if test.name.endswith("-ref.html"):
            continue
        text = test.read_text()
        variants = re.findall(r'<meta name="variant" content="([^"]*)"', text)
        if not variants or "support/variant-" not in text:
            continue
        match = re.search(r'<link rel="match" href="([^"]*)"', text)
        if not match:
            continue
        ref = (SRC / match.group(1)).read_text()
        for variant in variants:
            slug = re.sub(r"[^a-z0-9]+", "-", variant.lower()).strip("-")
            stem = test.name[: -len(".html")]
            ref_name = f"{stem}-{slug}-ref.html"
            attrs = attributes(variant)
            (DST / f"{stem}-{slug}.html").write_text(rewrite(text, attrs, ref_name))
            (DST / ref_name).write_text(rewrite(ref, attrs))
            count += 1
    print(f"{count} variants", file=sys.stderr)


main()
