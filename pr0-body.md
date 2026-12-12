Adds `umbruch_paginate/harness`, a small binary that runs the pagination crate on a fixture and writes a metrics JSON. It is a workspace of its own and links only `umbruch_paginate` — no engine, no fonts, no Taffy — so a release build takes seconds and a fixture corpus runs in milliseconds. Building the engine for every evaluation is what made per-candidate measurements impractical before.

### What it does

- Reads a fixture (`schema: 1`, documented in the module comment of `src/main.rs`) and runs the unchanged pipeline: flow items → `Kernel` → `PageGraph` → `shortest_path`.
- Writes conservation/legality gates, orphans, widows, avoided breaks, overflows, footnote policy numbers, page count and per-page fill/slack statistics, plus wall-clock time when it is asked for.
- `--emit-pages` writes the chosen pages as a sequence; `--pages` scores a sequence that some other search produced. The sequence is checked with `Kernel::realize` and its cost is recomputed here, page by page, with the pinned `CssObjective` — a search outside this binary cannot report its own score.
- The objective is not a knob: a fixture that asks for another `line_tolerance` or slack exponent is refused.
- Two runs of one fixture with `--no-runtime` are byte-identical (no hashing order, no randomness, no environment).

`examples/` holds seven fixtures that each exercise one failure mode (orphan constraints, hyphen at a page end, `break-inside: avoid`, a float, a note, an oversized item, multicol). They are smoke tests for the binary, not an evaluation corpus.

### CI

The crate's own tests never built this binary, so it gets a job of its own: `cargo build --release --locked` on the harness, then every example rendered twice and compared byte for byte, with a failed legality gate treated as a broken example.

### Notes

Nothing outside the crate is touched: the engine, its API and its output are unchanged.
