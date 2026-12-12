"""Stage pinned Paged.js examples for the renderer benchmark."""

import subprocess
import tempfile
from io import BytesIO
from pathlib import Path
from zipfile import ZipFile


REPOSITORY = "https://github.com/pagedjs/pagedjs-examples"
REVISION = "e184df51733724409e435bd64c5b326a08e3d30f"
WORKLOADS = {
    "ketida": "Introductory Business Statistics",
    "henry-mountains": "Report on the Geology of the Henry Mountains",
    "printing-timeline": "On the Invention of Moveable Type",
}


def prepare_inputs(checkout: Path, out: Path) -> None:
    # Archive the committed files to avoid checkout-time line-ending conversions.
    bundle = subprocess.check_output(
        ["git", "-C", str(checkout), "-c", "core.autocrlf=false", "archive", "--format=zip",
         REVISION, "LICENSE", *WORKLOADS],
        timeout=180,
    )
    with ZipFile(BytesIO(bundle)) as archive:
        archive.extractall(out)


def download_inputs(out: Path) -> None:
    with tempfile.TemporaryDirectory() as directory:
        checkout = Path(directory)
        for command in (
            ("init", "--quiet"),
            ("remote", "add", "origin", REPOSITORY + ".git"),
            ("config", "remote.origin.promisor", "true"),
            ("config", "remote.origin.partialclonefilter", "blob:none"),
            ("sparse-checkout", "set", *WORKLOADS),
            ("fetch", "--filter=blob:none", "--depth=1", "origin", REVISION),
            ("checkout", "--quiet", "--detach", "FETCH_HEAD"),
        ):
            subprocess.run(["git", "-C", str(checkout), *command], check=True, timeout=180)
        prepare_inputs(checkout, out)


def section(rows: str, repeats: int) -> str:
    return f"""
  <section id="pagedjs-benchmarks">
    <h3>Paged.js publication benchmarks</h3>
    <p>All four entries receive the original HTML, CSS, and assets from the pinned examples, with
    one change: the documents are given <code>@font-face</code> rules for the same font files
    (TeX Gyre, which are metric-compatible with Times, Helvetica and Courier, and DejaVu Sans for
    missing characters), and every font stack is mapped to them, so no engine uses a font of its own. Native Chromium runs with JavaScript
    disabled. The official Paged.js CLI injects its bundled release of Paged.js and waits for
    pagination before printing. Each timing summarizes {repeats} fresh-process runs.</p>
    <div class="table-wrap" role="region" aria-label="Paged.js publication benchmark results" tabindex="0">
      <table>
        <thead><tr><th scope="col">Document</th><th scope="col">Umbruch</th><th scope="col">Chromium</th><th scope="col">WeasyPrint</th><th scope="col">Chromium + Paged.js</th></tr></thead>
        <tbody>{rows}</tbody>
      </table>
    </div>
    <p class="method"><a href="{REPOSITORY}/tree/{REVISION}">Pinned examples and content licenses</a> ·
    <a href="comparison/pagedjs/LICENSE">Paged.js example code license</a> ·
    <a href="comparison/pagedjs/timings.csv">Raw timings (CSV)</a></p>
  </section>
"""
