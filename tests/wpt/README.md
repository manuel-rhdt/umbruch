# web-platform-tests layout checks

A vendored subset of [web-platform-tests](https://github.com/web-platform-tests/wpt)
(BSD 3-Clause, see https://github.com/web-platform-tests/wpt/blob/master/LICENSE.md), used to compare
umbruch's layout against the results browsers agree on.

The tests use `checkLayout(...)` from `resources/check-layout-th.js`: elements carry
`data-expected-width`, `data-expected-margin-left`, ... attributes. `umbruch --check-layout` evaluates
those against the computed layout (see `src/layout/check.rs`); `tests/wpt.rs` runs every file.

Only tests that are fully static can be used, because umbruch does not run scripts. Tests whose
script modifies the document, or computes the expectations, before calling `checkLayout` are not
vendored: they could only fail, or check nothing (`evaluateStyleChange`, `.style.x = ...`,
`setAttribute('data-expected-...')`, `getComputedStyle`).

* Add a test: copy it from WPT into the same relative path under this directory.
* A test may allow small differences with `<meta name="fuzzy" content="maxDifference=0-52; totalPixels=0-8250">` (as in WPT); the reftest runner honours it.
* Known failures live in `expectations.txt`. They must keep failing, so a fix to umbruch shows up
  as "unexpectedly passes" and the entry gets deleted.

## Reftests

`tests/wpt_reftest/` runs every test that has a `<link rel="match" href="...">`. The test and its
reference are turned into PDFs, which `pdftoppm` (poppler-utils, which has to be installed)
rasterizes at 96 dpi, so that a pixel is a CSS pixel. The pages must have the same size and no
pixel may differ by more than 24 in a channel from the pixels around it in the other page (an
image is drawn to whole pixels and a filled rectangle is antialiased, and the margins of the page,
2.5 cm, are not whole pixels). A test must also not paint pure red, following the
WPT convention that red means failure, unless its reference paints red too (a gradient that starts with red), and not be blank.

Every reftest is a `#[test]` function of its own, listed in `tests/wpt_reftest/cases.rs` with the
directory as module (`cargo test --test wpt_reftest css_lists::` runs the tests of one directory):
`pass name;` for a test that passes and `fail name, r#"why"#;` for a known failure (the reason is
optional). The path of the test is not written: it is found from the directories (the modules) and
the name, which is the name of the file with `-` and `.` as `_`, so `css/css-lists/counters-001.html`
is `css::css_lists` and `counters_001_html`. A known failure must keep failing: once it passes, its test fails and
asks for `pass`. `cargo test --test wpt_reftest -- --nocapture` prints why each known failure differs
(how many pixels, and where). Because the list is Rust code, a test that is added to or deleted
from this directory (or a change to `unsupported.txt`) needs the list to be written again:
`cargo test --test wpt_reftest -- --ignored regenerate_cases` runs all the tests and writes
`cases.rs` from what they do now (new tests are added, the reasons that were written by hand
stay); `every_vendored_reftest_is_listed` fails until that is done.

## Fonts

`fonts/Ahem.ttf` (public domain) is the font that tests ask for with `font-family: Ahem`, whose glyphs
are squares of the font size. The runners pass `--font-dir tests/wpt/fonts` to umbruch, which
stands in for `/fonts/ahem.css` (`@font-face` is not supported).

## Inspecting the output

Every test run also writes the PDF umbruch produced for each input (tests and references) to
`target/tmp/wpt-pdfs/`, named after the path under `tests/wpt` with `/` replaced by `__`. Open a
test and its `-ref` file next to each other to see what a failing reftest looks like.

## Which tests, and how to add more

The tests are static ones (no script apart from `checkLayout`) of the directories `css/CSS2`
(borders, box-display, margin-padding-clear, normal-flow, visudet), `css-values`, `css-cascade`,
`mediaqueries`, `css-backgrounds`, `css-box`, `css-lists`, `css-color` and `css-tables` (reftests), and
of `css-flexbox`, `css-grid`, `css-align`, `css-sizing`, `css-tables`, `css-position` and `css-text`
(the `checkLayout` tests). The license is in `LICENSE.md`. Many of them fail: the lists of
known failures are the work to do. For the layout tests `WPT_UPDATE_EXPECTATIONS=1 cargo test --test
wpt` writes `expectations.txt` again from what the tests do now (the reasons that were written by
hand stay); for the reftests see above. The tests are run on all cores. `WPT_ROOT=<dir>` runs the
tests of another directory, such as a checkout of the whole of web-platform-tests, without vendoring
it: the layout tests all of its tests, the reftests only those of `cases.rs` that it has (to try
the others, `regenerate_cases` with `WPT_ROOT` lists them: do not commit that).

A test is vendored if it has no script, no `reftest-wait`, and a reference (or `data-expected-*`
attributes) and all the files it uses are in the checkout.

## Tests that are not run

`unsupported.txt` lists CSS that umbruch deliberately does not implement (`float`, `overflow`,
`position: relative`, generated content, ...). A test whose `<style>` elements or `style`
attributes, or those of its reference, contain one of the texts is not run, because it can only
fail. Both runners print how many tests they skip. Remove a line when the feature is implemented.
