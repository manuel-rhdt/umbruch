#!/usr/bin/env python3
"""Evenness of justified lines: for every full-width line of running text, the mean gap between
words (in units of the median gap of the document). Reports the spread, the share of lines that are
loose (> 1.3x median) or tight (< 0.75x), and the number of hyphenated line ends."""
import re, subprocess, statistics, sys
def lines(pdf):
    xml = subprocess.run(["pdftotext", "-bbox-layout", pdf, "-"], capture_output=True, text=True).stdout
    for m in re.finditer(r'<line xMin="([\d.]+)" yMin="([\d.]+)" xMax="([\d.]+)" yMax="([\d.]+)">(.*?)</line>', xml, re.S):
        words = [(float(a), float(b), w) for a, b, w in re.findall(r'<word xMin="([\d.]+)" yMin="[\d.]+" xMax="([\d.]+)" yMax="[\d.]+">(.*?)</word>', m.group(5))]
        yield float(m.group(1)), float(m.group(3)), float(m.group(4)) - float(m.group(2)), words
def stats(pdf):
    ls = [l for l in lines(pdf) if len(l[3]) >= 6]
    wmax = statistics.quantiles([l[1] - l[0] for l in ls], n=10)[-1]       # the text width
    full = [l for l in ls if l[1] - l[0] > 0.97 * wmax]
    gaps, hyph = [], 0
    for x0, x1, h, words in full:
        g = [words[i+1][0] - words[i][1] for i in range(len(words) - 1)]
        gaps.append(statistics.mean(g))
        hyph += words[-1][2].endswith("-")
    med = statistics.median(gaps)
    r = [g / med for g in gaps]
    return dict(lines=len(full), sd=statistics.pstdev(r), loose=sum(x > 1.3 for x in r) / len(r), tight=sum(x < 0.75 for x in r) / len(r), worst=max(r), hyph=hyph)
for f in sys.argv[1:]:
    s = stats(f)
    print(f"{f:24} lines={s['lines']:4} sd={s['sd']:.3f} loose={s['loose']:.1%} tight={s['tight']:.1%} worst={s['worst']:.2f} hyphenated={s['hyph']}")
