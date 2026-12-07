# `paginate_harness`

One fixture in, one metrics JSON out. It links `umbruch_paginate` and nothing else: no engine, no
fonts, no Taffy, no ECS, so a release build takes about two seconds and a whole 35-fixture corpus
runs in under 200 ms. Per-candidate evaluation never leaves the inner loop.

```sh
cd umbruch_paginate/harness
cargo build --release                       # the pagination crate and this binary, nothing else
cargo tree | grep -E 'taffy|specs|harfrust|lemon_pdf|formel|usvg|fontdb'   # prints nothing

./target/release/paginate_harness fixture.json                 # metrics to stdout
./target/release/paginate_harness fixture.json metrics.json    # metrics to a file
./target/release/paginate_harness fixture.json --per-page metrics.json
```

The fixture schema, the metrics and the limits of what a fixture can express are documented in
`src/main.rs` (the module comment), which is the contract between this binary and whoever authors
fixtures: it is `schema: 1`, the same one the fixture corpus is written in (lengths in points; `box`, `gap`, `break`, `paragraph`, `float` and `container` items; `notes` on a
paragraph; `break_inside`; lines that end in a hyphen). `examples/` holds seven small fixtures
that each exercise one failure mode — they are smoke tests for this binary, not the evaluation
corpus.

```sh
for f in examples/*.json; do
  ./target/release/paginate_harness "$f" --no-runtime | grep -E '"gates_ok"|"page_count"'
done
```

## Scoring a page sequence instead of searching

```sh
./target/release/paginate_harness fixture.json --emit-pages sequence.json   # write the pages
./target/release/paginate_harness fixture.json --pages sequence.json        # score them
```

`sequence.json` lists where every page starts (`{"item": n}`, `{"item": n, "cut": k}`, or
`{"item": n, "container": {"at": i}}`). A sequence is checked with `Kernel::realize` — the crate's
own legality check — and its cost is recomputed page by page with the pinned `CssObjective` in
this process, never taken from whatever produced the sequence. `source` in the metrics says
`solved` or `given`. That is the anti-forgery path: a search outside this binary hands back pages,
and the score is worked out here.

## The objective is not a knob

Every cost and metric comes from the crate's `CssObjective` / `CssCost` at the crate's constants
(`LINE_TOLERANCE = 2000`, cubed slack). A fixture may state `line_tolerance` or `slack_exponent`,
and the harness refuses anything but the pinned values — so no fixture can tune the yardstick, and
two candidates are always compared on the same one.

## Determinism

Two runs of one fixture produce byte-identical output; the only wall-clock field is `runtime_us`,
which `--no-runtime` leaves out:

```sh
for f in examples/*.json; do
  ./target/release/paginate_harness "$f" --no-runtime > /tmp/a.json
  ./target/release/paginate_harness "$f" --no-runtime > /tmp/b.json
  cmp /tmp/a.json /tmp/b.json || echo "not deterministic: $f"
done
```

No randomness, no network, no environment variable, no hash map walked into the output. The pages
are stable because of the solver's own tie-breaking (the earliest start of the last page wins);
the harness adds no tie-breaking of its own.

## What a fixture cannot express

Line demerits and alternative paragraph breakings (`Problem::variants.extra` stays 0, so
`PageFill::line_demerits` is always 0), and footnote calls inside a container (a container's
fragments are planned by the crate's own `GalleyService`). Everything else in the schema — rigid
lines, hyphen limits, `break-inside`, floats, notes, multicol — is live and moves the metrics.
