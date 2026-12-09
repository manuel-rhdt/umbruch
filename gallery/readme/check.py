#!/usr/bin/env python3
"""Fails when `index.html` was not written from the current README.

    python3 gallery/readme/check.py

`index.html` is committed so that the gallery renders without Pandoc. This compares it with the
page that the README produces now, ignoring nothing: a README edit that is not followed by
`build.py` fails the gallery workflow.
"""
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]


def main() -> int:
    pandoc = subprocess.run(
        ["pandoc", "README.md", "-s", "-f", "gfm", "-t", "html", "--metadata", "title=umbruch"],
        cwd=REPO, capture_output=True, text=True, check=True)
    built = subprocess.run(
        [sys.executable, str(HERE / "build.py")], input=pandoc.stdout,
        capture_output=True, text=True, check=True).stdout
    committed = (HERE / "index.html").read_text()
    if built != committed:
        print("gallery/readme/index.html is not the current README: run\n"
              "\n"
              "    pandoc README.md -s -f gfm -t html --metadata title=umbruch \\\n"
              "        | python3 gallery/readme/build.py > gallery/readme/index.html\n", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
