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
* A print test that says `<meta name="reftest-pages" content="2">` is compared on that page of the test only (page numbers from 1, separated by commas), because its reference is just that part.
* Known failures live in `expectations.txt`. They must keep failing, so a fix to umbruch shows up
  as "unexpectedly passes" and the entry gets deleted.

## Reftests

`tests/wpt_reftest/` runs every test that has a `<link rel="match" href="...">`. The test and its
reference use an 800 × 600 CSS pixel viewport with zero page margins by default. Print tests can
still set their own page sizes and margins. Umbruch turns both documents into PDFs and
`pdftoppm` (from poppler-utils) rasterizes them at 96 dpi, so one CSS pixel is one raster pixel.
The pages must have the same size and no pixel may differ by more than 24 in a channel from the
pixels around it in the other page. A test must also not paint pure red, following the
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
are squares of the font size. Both runners load `tests/wpt/fonts`, which
stands in for `/fonts/ahem.css`. The other fonts are the ones that `@font-face` rules of the tests load, with
their licenses where WPT has them.

A few tests have text of a script that only the fallback fonts of the `embedded-fonts` feature can
draw (`lang=hi`, `lang=ja`) and name no font, so they lay out differently without the feature, which
the crate on crates.io does not have. They are `embedded_pass` and `embedded_fail` in `cases.rs`: run
with the feature, and ignored without it (`cargo test --features embedded-fonts`). So are tests that do
something else without the feature, such as one that passes because both pages have the same missing glyphs.
Mark a test like that by hand; regenerating the list keeps the mark.

### `css/css-text/text-spacing-trim`

The whole directory is vendored, with the Noto Sans CJK subsets of `fonts/noto/cjk` that its tests
load as `/fonts/noto/cjk/...` (a font license is in that directory). Most of its tests have script:
`<meta name="variant">` and `support/variant-class.js` turn a query (`?class=halt,vrl&lang=ja`)
into attributes of the root element, and a test that runs without it is a different test. So
`tools/expand_wpt_variants.py` writes a static copy of every variant, with the test and its
reference, to `umbruch/text-spacing-trim`: run it again after updating the directory. The variant
tests are the ones that mean something; the originals stay for the record (a script test with
no reference, `dynamic-001` and `combinations-001`, cannot run).

`umbruch/vertical-align-baseline-004.xht` is a manual test of WPT (`css/CSS2/linebox`) that has no
reference there; the reference is ours.

`umbruch/table-captions` has layout tests of tables with captions. They are tests of WPT with a script
(`css/css-tables`, `css/cssom-view` and `css/css-grid`, revision `19b197d4a9e24d874635c9586309a49c9ab9ce79`)
as static copies: what the script asserts is in `data-expected-*` and `data-offset-*` attributes. The comment
at the top of each says which test it is and what is added. Chromium has the same sizes and offsets.

## Inspecting the output

Every test run also writes the PDF umbruch produced for each input (tests and references) to
`target/tmp/wpt-pdfs/`, named after the path under `tests/wpt` with `/` replaced by `__`. Open a
test and its `-ref` file next to each other to see what a failing reftest looks like.

## Which tests, and how to add more

The tests are static ones (no script apart from `checkLayout`) of the directories `css/CSS2`
(all subdirectories that have such tests, but `cascade-import`, `ui` and `visufx`), `css-values`, `css-cascade`,
`mediaqueries`, `css-backgrounds`, `css-box`, `css-lists`, `css-color`, `css-sizing`, `css-tables` and `css/CSS2/floats`, `floats-clear` (reftests), and
of `css-flexbox`, `css-grid`, `css-align`, `css-sizing`, `css-tables`, `css-position` and `css-text`
(the `checkLayout` tests). The license is in `LICENSE.md`. Many of them fail: the lists of
known failures are the work to do. For the layout tests `WPT_UPDATE_EXPECTATIONS=1 cargo test --test
wpt` writes `expectations.txt` again from what the tests do now (the reasons that were written by
hand stay); for the reftests see above. The tests are run on all cores. `WPT_ROOT=<dir>` runs the
tests of another directory, such as a checkout of the whole of web-platform-tests, without vendoring
it: the layout tests all of its tests, the reftests only those of `cases.rs` that it has (to try
the others, `regenerate_cases` with `WPT_ROOT` lists them: do not commit that).

`css/css-break` has the static reftests about floats from WPT revision
`b2db7c2da23d7ce09e441c358ba720cf0bb3c379`: the ones with `float` in their name, and
`clearance-parallel-flow-*` and `br-clear-all`, with their references (the `-crash` tests and the
ones with script are left out). Most of them fragment into the columns of a multi-column container,
three into pages (`-print`). Run them with `cargo test --test wpt_reftest css_break::`. The tests there that are not
about floats are from the revision below.

`css/CSS2/tables` uses the static reftests and their dependencies from WPT revision
`e4262470e942d456c363f674c6b5eec749845aca`. Run them with `cargo test --test wpt_reftest css2::tables::`.
The `css/css-tables` tests come from the same revision; the `tentative` ones there carry their
expectations in `data-expected-*` attributes and have no reference.

`css/CSS2/positioning`, `css/CSS2/abspos` and `css/css-position` have the static reftests and their files from WPT
revision `7e46109c0d6286e77b3af9377c91a3d2042b2caa` (`cargo test --test wpt_reftest css2::positioning::`).
Some references (`absolute-non-replaced-width-017-ref`, ...) have the margin of 8px that browsers
give `body`, which umbruch does not, so their tests fail whatever the layout is.

`css/CSS2/linebox` has the static reftests and their files, with the font `fonts/baseline-diagnostic`, from WPT revision
`9af3c02fff5c848c059e5377c911b5480f4da2b1` (`cargo test --test wpt_reftest css2::linebox::`), and one `checkLayout` test,
`inline-negative-margin-001`. The rest of the directory is not there: manual tests without a reference, `-crash` tests, and
tests whose script does more than call `checkLayout`.

`css/css-multicol` has the static reftests and their files from WPT revision
`59538cb103a2bfbd676a27ef806cc7ee7706107e` (`cargo test --test wpt_reftest css_multicol::`).

`css/CSS2/bidi-text`, `css/css-text`, `css/css-counter-styles` and `css/css-writing-modes` have the static reftests
and their files, with the fonts that they load, from WPT revision `146d8da75992b51c71af28aedcd679e6bb26761c` (what was in
`css/css-text` before is as it was). Not there: tests with `rel="mismatch"`, which the runner does not know, and tests
whose files WPT itself does not have (mostly fonts, such as `DoulosSIL-R.woff`).

`css/css-gcpm` has the tests of named strings (`string-set-*`, `using-strings-*`) from WPT revision
`4a99d3753435b9c0d3ed95fba4e1926b50b30232`. They are manual tests, which say in words what the
running heads read and have no reference, so neither runner takes them: `tests/it/gcpm_strings.rs`
renders them and checks the text of the margin boxes. `css/css-page/margin-boxes` has
`content-010-print` of the same revision, a reftest of counters in the page context; its other tests are from
the revision below.

`css/css-fonts` and `css/css-text-decor` have the reftests of variable fonts from WPT revision
`078ddfbdf50e1444e3de9f3f47de93bee84e28c0`, with their references and fonts
(`cargo test --test wpt_reftest css_fonts::`). Some have a script that waits for
`document.fonts.ready` and then takes `reftest-wait` away: it does not change the page, so these tests are here
although others with a script are not. Two tests of the ranges of
descriptors come with them. Left out are the tests that change the page with a script or have only a
`rel="mismatch"` reference. The other tests of
`css/css-fonts` that are here are from the revision below.

The `table-as-item-*` reftests of `css/css-flexbox`, and `css/CSS2/css21-errata` and `css/CSS2/pagination`, are
from WPT revision `19b197d4a9e24d874635c9586309a49c9ab9ce79`. They are only the ones that test tables with
captions or `break-inside: avoid` on a table (`cargo test --test wpt_reftest css21_errata::`,
`table_as_item`, `css2::pagination::`). The other tests of `css/css-flexbox` and `css/CSS2/pagination`
are from the revision below; `css/CSS2/css21-errata` has only these.

These have the static reftests and their files from WPT revision `8e98dd38bf7b3eae89f412659e33e1df361820d1`:

* `mathml/presentation-markup` and `mathml/relations`, with the fonts `fonts/math/*` that they load
  (`cargo test --test wpt_reftest mathml::`). Most of the MathML tests of WPT measure boxes with a script and are not here.
* `css/CSS2`: `backgrounds`, `box`, `cascade`, `colors`, `css1`, `csswg-issues`, `fonts`, `generated-content`, `lists`,
  `media`, `pagination`, `sec5`, `stacking-context`, `syntax`, `values`, `visuren`, `zindex`, `zorder`, and the tests
  that are not in a subdirectory. Not there: the tests of `syntax` that have the encoding of a file in an HTTP header
  (`at-charset-001` to `006` and `071` to `077`, some `character-encoding-*`, `content-type-000`).
* `css/css-flexbox`, without `balance` (`flex-wrap: balance`), and `css/css-grid`, without `grid-lanes` and `subgrid`,
  which umbruch does not have. Their `checkLayout` tests are from the same revision, except those that were here before.
* `css/css-transforms`, `css/css-fonts`, `css/css-variables`, `css/css-nesting`, `css/css-display`, `css/css-logical`,
  `css/css-style-attr`, `css/css-syntax`, `css/selectors` and `css/CSS2/selectors`: only the tests that need no CSS that
  umbruch does not support, that is, neither the test nor its reference makes it log a declaration or a rule that it
  drops. The others would mostly be about 3D transforms, `transform-box`, `@supports`, font palettes, `::first-letter`
  and `::first-line`. A test that is left out can be added when what it needs is implemented.
* `css/css-page` and `css/printing` (`cargo test --test wpt_reftest css_page::`).
* `css/css-sizing`, without `contain-intrinsic-size`, which umbruch does not have, and with the `checkLayout` tests that
  were not here before; `css/css-content`; and `css/css-backgrounds/background-size`.
* `css/css-break`: the tests that need no unsupported CSS (as above) and have no `position: absolute` in them. Half of the
  others have absolute boxes, which umbruch does not split over columns, and the rest need `grid-lanes`, `contain`,
  `box-decoration-break` and other CSS that it does not have.

A test is vendored if it has no script, no `reftest-wait`, and a reference (or `data-expected-*`, `data-offset-*`
or `data-total-*` attributes) and all the files it uses are in the checkout. Tests from `css/css-tables` come with
a script that only loads the harness and calls `checkLayout` (the runner checks every annotated
element, so those scripts are taken out): a script that does anything else means the test is not
vendored. The `rel="match"` link of a reference may be written in either kind of quotes.

## Tests that are not run

`unsupported.txt` lists CSS that umbruch deliberately does not implement (`float`, `overflow`,
`position: relative`, generated content, ...). A test whose `<style>` elements or `style`
attributes, or those of its reference, contain one of the texts is not run, because it can only
fail. Both runners print how many tests they skip. Remove a line when the feature is implemented.
