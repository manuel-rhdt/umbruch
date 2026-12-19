#!/bin/sh
# Smoke test: renders the example with Quarto and Umbruch and checks the PDF.
set -e
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/example"
rm -rf _extensions paper.pdf
mkdir _extensions && cp -r "$here/_extensions/umbruch" _extensions/
PATH="$PWD/_extensions/umbruch/bin:$PATH" quarto render paper.qmd --to umbruch-pdf
pdfinfo paper.pdf | grep -q "Producer:.*Umbruch"
pdftotext paper.pdf - | grep -q "Section 2"      # cross-reference resolved
pdftotext paper.pdf - | grep -q "Knuth"          # citation resolved
echo "ok"
