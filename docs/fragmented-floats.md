# Floats in a fragmented flow: design

Status: partly implemented, in #375. The kernel places the side floats (`float: left` and `right`) of
every page and column, and the galley has no floats beside the text. What is there now is described in
`floats-in-paragraphs.md`, "Floats beside the text on pages"; "What #375 did" below compares it with
this design. What is left: floats that wait for the next page (#376), text that goes on beside a float that is
split (#377), floats that are taller than the page (#334), and floats at their line (#332, #333).
Floats of the page (`float: top` and `bottom`, `pagination.md`, "Floats") are not changed, but the
carry of the kernel that they use is to be extended.

The rest of the document is the proposal as it was written before #375, and "now" in it is the time
before #375, except in "What #375 did", "The tests" and "Order of work".

## What #375 did

- The galley without side floats, the floats in the walk of the kernel, the clearance, the boxes that
  contain their floats or are beside them, and the same code for pages, columns, floats in floats and
  formatting contexts are as designed. The layout of a page starts with the decisions of the kernel.
- There is no second implementation of CSS 2 §9.5.1: the layout service answers `place_float` and
  `place_box` with Taffy's `FloatContext`, into which it puts the floats of the page. So `floats.rs`
  and its differential test are not needed, and that open question is settled.
- The flow has the items of a float between `Item::FloatStart` and `Item::FloatEnd`, not a nested flow.
  A page can end inside a float, but it is still a contiguous cut of the flow: this is what #376 and
  #377 have to change.
- Lines are still broken for the strut rows of `shape_beside`, not for the exact edges of the floats.
- A box that starts a formatting context has the width that the floats of its page leave it on every page.
  If it has a row that is split, it goes below the floats instead.
- The margin box of a float has to fit on the page, and not only its border box (`float-013`,
  `float-with-large-margin-bottom-cross-page-002-print`).

## Why the approach before #375 failed

Side floats are laid out by Taffy in the galley, the layout of the whole document without
fragmentainers, and the flow encodes them as items there: a gap down to the float, the boxes of the
float, and a gap back up to the text. A fragmentainer (a page or a column) is a cut of that
sequence, and its window is laid out by Taffy again. Three things follow, and none of them can be
repaired inside that model:

- A float cannot be on a later fragmentainer than text that follows it in the source, because a
  fragmentainer is a contiguous cut and the float's items come first.
- A float cannot be split, because its boxes are one run of items whose extent is that of the
  galley.
- The room that a float takes, and the width of the lines beside it, depend on which other floats
  share the fragmentainer (clearance, rule 5 of CSS 2 §9.5.1, the room beside an earlier float).
  Items have fixed extents. #327, #328 and the commit for #329 each corrected one consequence of
  this, measured against the layout of the windows, which is itself not what CSS asks for.

The check "page N has X of text, but the paginator counted Y" compares the paginator with the
windows. It says nothing about whether either is right. The reference here is the specifications
and the WPT tests, and where they are silent, the print layout of Chromium.

## How this was found

Issue #300 (the Henry Mountains book: pages that the paginator counted wrong because of floats on
the page before) was fixed in #327 by breaking each paragraph for the floats of its page, which the
service finds from the page start. #328 kept the top margin of a float that starts a page. A sweep
of documents with two floats that clear each other then showed pages that overflow: 36 of 120
documents had lines below the bottom of the page after #327, and 16 before it (#329). The commit for
#329 split the gap in front of a float so that a page start no longer drops the clearance (0 of
120 after it), but the kernel then avoids breaking at such a float, and the document takes three
pages where Chromium needs two. The remaining limits were filed as #330 to #335. Each of these
changes made the paginator agree with the windows of umbruch, not with the specifications, which
is what this design is about. The changes of #327 and #328 and the commit for #329 are what it
takes out again.

## What the specifications ask

- **Layout per fragmentainer.** "Layout is performed per-fragmentainer, with each fragmentainer
  continuing progress from the breakpoint on the previous" (CSS Fragmentation 3, §5.1). Fragments
  "are processed following the same rules that apply to continuous media. In particular, the order
  of floats is preserved across all fragments and follows the same rules as defined in CSS 2.1
  9.5."
- **Floats are parallel flows.** "The contents of a float vs. the content wrapping outside the
  float" and "the contents of a float vs. the contents of an adjacent float" fragment
  independently (§2.1). A float is split like any block unless it is monolithic or
  `break-inside: avoid`.
- **Break points.** Class A includes the place between "a float and an immediately-adjacent in-flow
  or floated box" (§4.1); class C is the gap between the content edge of a container and its
  children, which a float that stretches its container makes.
- **Margins.** Margins adjoining an unforced break are truncated (§5.2). A float's margins do not
  collapse and do not adjoin the break in the text beside it.
- **Placement.** CSS 2 §9.5.1 (rules 1 to 9) and §9.5.2 (clearance), in the coordinates of the
  fragmented flow.

What Chromium does with the document of #329 (two `float: left; clear: left` floats of 120px, the
second called for after one short line, on 400px pages), checked with headless print:

- Breakable floats: the second float is at y = 320 on page 1 and is split, 80px there and 40px at
  the top of page 2. The text after it stays on page 1 beside both floats and goes on beside the
  rest of the float on page 2.
- `break-inside: avoid`: the second float is pushed to the top of page 2, and the text that
  follows it in the source stays on page 1, at the full width below the first float.

## The principle: who decides what

- **Taffy** lays out the flow *without side floats*: the inline geometry of the boxes, the
  monolithic subtrees, and the extents and the lines that the kernel reads. In a paginated
  document the side floats are taken out of the box tree of the text, as the floats of the page
  are now, and every float is laid out on its own at the width of its containing block.
- **The kernel** decides the block-direction geometry of a fragmented flow, *including side
  floats*: where each float, or each fragment of a float, is placed, the clearance of the boxes
  that clear, the width of the lines beside floats, and how far the floats reach. It does so in
  every fragmentation context with the same code (see below).
- **The layout of a fragmentainer** realizes what the kernel decided, and decides nothing that the
  kernel counted. A difference is a bug, as it is now.

Inside monolithic subtrees (`inline-block`, table cells, flex and grid items, which are not split)
Taffy keeps placing the floats, and a document without pages keeps Taffy's floats everywhere.

## One fragmentation context, of four kinds

A fragmentation context is a kernel `Problem` over a flow. A column is already a `PageSpec`, and a
container with columns is an `Item::Container` whose fragments come from a nested problem
(`fragment`). The design keeps that, and adds two kinds of nested context that use the same
machinery:

| context | fragmentainers | nested in |
|---|---|---|
| the document | pages | (none) |
| a multi-column container | its columns, N per fragment | a page, a column, a float |
| the content of a float | one column as wide as the float, per fragment | any context |
| a BFC root beside floats | one column as wide as the room beside the floats, per fragment | any context |

Floats are handled in the walk of the kernel, so a float in a column is placed by exactly the
code that places a float on a page. The two layout services (`TreeService` for pages and
`InColumns` for the content of a container) answer the same new questions. Nothing in the design
depends on whether a fragmentainer is a page or a column.

## The float context

A new module of `umbruch_paginate`, `floats.rs`, with no dependency on Taffy:

```rust
/// The floats of one block formatting context that are on a fragmentainer, in its coordinates.
pub struct FloatContext {
    /// The margin boxes of the placed float fragments, in the order of the source.
    placed: Vec<PlacedFloat>,
    /// The lowest outer top of a float so far (rule 5), and where each side was last placed
    /// (rules 2 and 3).
    ceiling: f64,
}

pub struct PlacedFloat {
    pub float: BoxRef,
    pub side: Side,          // Left or Right (logical sides come later)
    pub inline: Range<f64>,  // the margin box, in the inline coordinates of the fragmentainer
    pub block: Range<f64>,   // the margin box of this fragment
    pub continues: bool,     // the float goes on in the next fragmentainer
}
```

Operations, all pure:

- `place(&mut self, float, width, containing: Range<f64>, at: f64) -> Placement` applies rules 1 to
  9 of §9.5.1: the highest position at or below `at`, and the leftmost (rightmost) one there. The
  result says where the float starts. How tall it is comes from the content of the float (a nested
  problem, below), so the placement is in two steps: the top, then the fragment.
- `clearance(&self, side, hypothetical: f64) -> ClearTo` gives the position of the border edge of
  a box that clears, per §9.5.2: the larger of its hypothetical position and the bottom of the
  lowest float that it clears. If that float continues in the next fragmentainer, the box goes
  there too (`ClearTo::NextFragmentainer`).
- `room(&self, block: Range<f64>, containing: Range<f64>) -> Room` gives the inline range that is
  free beside the floats over a range of the block direction, as a list of intervals. This is
  what the line breaker and BFC roots read. It replaces the strut-row shapes of
  `refine_float_shapes`: lines read the exact edges of the floats.
- `reach(&self) -> f64` is the bottom of the lowest float, for the boxes that contain their
  floats (BFC roots, the end of the document).

A float context is part of the state of the walk. It is hashed and interned like the other parts
of a break token, so the caches of lines can be keyed by the part of it that a paragraph sees,
relative to the paragraph.

**Kept in agreement with Taffy.** Taffy places floats too, for monolithic subtrees and for
documents without pages. A differential test lays out random documents with floats and no
fragmentation both ways (Taffy, and the kernel on a fragmentainer of infinite height) and requires
the same positions. That keeps the two implementations of §9.5.1 from drifting apart.

## The flow

The extractor emits:

- `Item::Float { node, side: Left | Right }` where a block-level side float is in the source, as
  `float: top` is now. The box is taken out of the children of its parent. Its content is a flow of
  its own (`Inner`, as for a container with columns), so that the float can be split.
- `Item::Clear { side }` in front of a block that has `clear`. The gap in front of it is the
  collapsed margin *without* clearance, which is what the float-free galley has.
- `Item::BfcStart { node, avoids_floats }` and `Item::BfcEnd { node }` around a box that
  establishes a block formatting context in the flow. The kernel keeps a stack of float contexts.
  `BfcEnd` raises the room used to the reach of the floats inside (a BFC root contains its
  floats: `float-stretching-bfc-*`), and pops the context. A BFC root that avoids floats
  (`display: flow-root`, `overflow` other than `visible`) and is beside floats of the context
  around it becomes a nested context of the fourth kind.
- Paragraphs keep their item. A float in the inline content of a paragraph is a *call* in the
  paragraph at a text position, as a footnote call is now (`footnote_calls`), and not a split of
  the paragraph (#332).

The galley no longer has floats in it, so its extents mean what they say: the gap between two
boxes is the margins between them, and no gap goes up again.

## The walk

The state of the walk of a fragmentainer adds the stack of float contexts and the floats that
wait. A break token adds the carry: the floats that go on in the next fragmentainer, in order, each
with the cut of its content where it goes on (or none, if it was pushed whole). This extends
`PageStart::carry` (now the floats of the page that wait) and is interned in the same way, so the
exact solver tells apart two ways to the same place that leave different floats waiting.

At the top of a fragmentainer, the floats of the carry are placed first, in order, as high as rule
5 lets them: the continuation of a split float at the top, a pushed float at the top or below the
floats in front of it.

At `Item::Float`:

1. The top of the float is placed by `place`, at the room used so far (rules 5 and 6: not above
   the block, the float or the line box in front of it).
2. The kernel asks for a fragment of the content of the float that starts at the top and has the
   rest of the fragmentainer (`fragment`, the question that containers with columns ask, with one
   column as wide as the float).
3. If the fragment ends the float, the float is placed. If it does not, and the float may be split,
   the float continues in the next fragmentainer and is placed to the end of this one. If it may not
   be split (`break-inside: avoid`, a monolithic float) and is not at the top of the fragmentainer,
   it is *pushed*: it waits for the next fragmentainer, and so does every float after it (rule 5).
   The text goes on in this fragmentainer: the float's call does not end the fragmentainer.
4. The room used does not change: a float does not move the text down.

At `Item::Clear`, the border edge of the block is placed where `clearance` says. If it says
`NextFragmentainer`, the fragmentainer ends in front of the block (a break of class A that is
forced by the float).

A paragraph asks for its lines with the room that the float contexts leave it:
`lines(par, from, inline, room)`, where `room` is what `FloatContext::room` gives for the
paragraph's content box, relative to the top of the paragraph. Lines that do not fit beside a float
move down below it (`line-pushed-by-float-*`), which the breaker does from the room, not from
strut rows. A paragraph with float calls takes the float context in and gives it out with the
floats of its calls placed: the breaker places a call at the line that has it (rule 6), as
`floats-in-paragraphs.md` designs for the anchoring, and the floats narrow the lines after it.

A BFC root beside floats asks for its fragment (a nested context of the fourth kind) at the width
that the floats leave beside it, or is placed below them where it does not fit there. Its
continuation in the next fragmentainer can have another width (§5.1, the informative list).

The last fragmentainer of a problem takes the rest, as now, and a float that waits when the
content ends gets fragmentainers of its own, as floats of the page do.

## Laying out a fragmentainer

The walk of the chosen fragmentainer records what it decided, as `Kernel::fragments` records the
fragments of containers now: the float fragments with their positions and the cuts of their
content, the clearance of every box that clears, the width and the offset of every BFC root beside
floats, the reach that every BFC root was raised to, and the room that each paragraph was broken
for. The layout of the fragmentainer then:

- lays out the window of the text with Taffy, which has no side floats in it, with the window's
  style overrides for what the kernel decided: the top margin of a box that clears (set to the
  distance from the box in front of it, which collapsing cannot lower because it is at least that
  box's margin), the margins and the width of a BFC root beside floats, and the minimum height of a
  BFC root that contains floats;
- breaks the paragraphs with the room that the kernel recorded, through the measure function, as it
  already does with the lines that the kernel chose;
- lays out every float fragment through a window over the float's content (nested, as the windows
  of the columns are), and places it where the kernel placed it.

The check compares the positions of the window with the kernel's, as now.

## Prerequisites that are not about floats

Most of the vendored float tests use a multi-column container with a `height` and
`column-fill: auto`, and blocks with a `height` that have to be split between columns. Neither
works now. In a container with three blocks (60, 60 and 30px, no floats) in two 100px columns,
Chromium fills the first column and splits the second block, while umbruch balances the columns
and keeps each block whole. So two steps come first:

- **A container with columns and a `height` is a fragmentation context like the others.**
  `column-fill: auto` fills the columns in turn. In paged media the columns that do not fit go on the
  next page (multicol §8.2); in continuous media they overflow in the inline direction.
- **A block with a `height` can be split.** CSS Fragmentation does not make it monolithic
  (`pagination.md`, "Two regimes", treats it as monolithic "at first"). Its content is cut, and the
  part of the height that is left goes on in the next fragmentainer (§5.3).

## What goes away

- The encoding of floats in the flow (`emit_blocks`), `Anchor::HigherMarginTop`, and the exception
  for floats in `set_window` (#328 and the commit for #329).
- The shapes of paragraphs per page start (`Galley::shape`, `shape_beside`, `floats_beside`, the
  `page_start` argument of `lines`) of #327, and the strut-row shapes in paginated documents.
- The issues #329, #330, #331, #332, #333 and #334 become parts of this design. #335 (shape-outside,
  logical values, page floats) stays separate.

## The tests

The static reftests of `css/css-break` about floats are vendored (WPT revision
`b2db7c2da23d7ce09e441c358ba720cf0bb3c379`, `tests/wpt/README.md`): the ones with `float` in their
name, `clearance-parallel-flow-001` and `-002`, and `br-clear-all`. 11 of the 47 pass now, and the
36 others are known failures in `tests/wpt_reftest/cases.rs`, which turn into test failures once
they pass, so that the list is kept up to date. 44 of them fragment into the columns of a
multi-column container and 3 into pages (`-print`), which is why the columns have to be treated
like the pages. Most of them use boxes of a fixed size and paint red where they fail; none of them
has text beside a float across a break.

Not vendored: the 16 crash tests (no runner here runs crash tests; they are worth running by hand
for panics while this is built), the 5 tests that have script (`break-float-dynamic-001` and
`-002`, `float-012`, `floats-and-text-narrow-and-short-dynamic`, `inline-with-float-003`), and 16
reftests that use floats without being about them (`widows-orphans-019` to `-022`,
`box-decoration-break-clone-006` and `-013`, `margin-at-break-005` and others).

Two failures are close and may be off by a pixel rather than wrong: `float-017` (27 pixels differ)
and `line-after-unbreakable-float-after-padding` (3 pixels). Not looked at.

| test | now | fragmentainers | how it fails |
|---|---|---|---|
| `br-clear-all.html` | fails | columns | paints red |
| `break-nested-float-in-table-001-print.html` | passes | pages |  |
| `class-c-breakpoint-after-float-000.html` | passes | columns |  |
| `class-c-breakpoint-after-float-001.html` | fails | columns | paints red |
| `class-c-breakpoint-after-float-002.html` | passes | columns |  |
| `class-c-breakpoint-after-float-003.html` | passes | columns |  |
| `class-c-breakpoint-after-float-004.html` | fails | columns | paints red |
| `clearance-parallel-flow-001.html` | fails | columns | paints red |
| `clearance-parallel-flow-002.html` | fails | columns | paints red |
| `clearance-self-collapsing-past-fragmented-float.html` | fails | columns | paints red |
| `float-000.html` | passes | columns |  |
| `float-001.html` | fails | columns | paints red |
| `float-002.html` | fails | columns | paints red |
| `float-003.html` | fails | columns | paints red |
| `float-004.html` | fails | columns | paints red |
| `float-005.html` | fails | columns | paints red |
| `float-006.html` | fails | columns | paints red |
| `float-007.html` | fails | columns | paints red |
| `float-008.html` | fails | columns | paints red |
| `float-009.html` | fails | columns | page 1 differs in 4656 pixels, within x 51..148 and y 0..98 |
| `float-010.html` | fails | columns | paints red |
| `float-013.html` | passes | columns |  |
| `float-014.tentative.html` | passes | columns |  |
| `float-015.tentative.html` | passes | columns |  |
| `float-016.html` | fails | columns | paints red |
| `float-017.html` | fails | columns | page 1 differs in 27 pixels, within x 0..246 and y 60..340 |
| `float-in-self-collapsing-block-000.html` | fails | columns | paints red |
| `float-in-self-collapsing-block-001.html` | fails | columns | paints red |
| `float-inside-small-block.html` | fails | columns | paints red |
| `float-stretching-bfc-000.html` | fails | columns | paints red |
| `float-stretching-bfc-001.html` | fails | columns | paints red |
| `float-with-large-margin-bottom-cross-page-001-print.html` | fails | pages | page 2 differs in 2808 pixels, within x 49..126 and y 69..162 |
| `float-with-large-margin-bottom-cross-page-002-print.html` | passes | pages |  |
| `fragmented-autowidth-fc-root-beside-floats.html` | fails | columns | page 1 differs in 49690 pixels, within x 0..618 and y 56..353 |
| `fragmented-float-overflowing-container.html` | fails | columns | paints red |
| `inline-with-float-001.html` | fails | columns | paints red |
| `inline-with-float-002.html` | fails | columns | paints red |
| `inline-with-float-004.html` | fails | columns | paints red |
| `line-after-unbreakable-float-after-padding.html` | fails | columns | page 1 differs in 3 pixels, within x 20..35 and y 77..83 |
| `line-pushed-by-float-000.html` | fails | columns | paints red |
| `line-pushed-by-float-001.html` | fails | columns | paints red |
| `tall-float-pushed-to-next-fragmentainer-000.html` | fails | columns | paints red |
| `tall-float-pushed-to-next-fragmentainer-001.html` | fails | columns | paints red |
| `tall-float-pushed-to-next-fragmentainer-002.html` | passes | columns |  |
| `tall-float-pushed-to-next-fragmentainer-003.html` | fails | columns | paints red |
| `tall-float-pushed-to-next-fragmentainer-004.html` | fails | columns | paints red |
| `text-indent-and-wide-float.html` | passes | columns |  |

The CSS 2 tests `floats-clear-multicol-*` (vendored before, `css/CSS2/floats-clear`) are about
clearance past floats that are split between columns too: 6 of the 8 fail.

**A comparison with Chromium.** For text beside floats, which these tests do not have, the
reference is the print layout of Chromium (headless, through Playwright, which the environment of
the project has): a document is printed with `page.pdf({ preferCSSPageSize: true,
printBackground: true })`, and the rectangles of the floats (each in a colour of its own) and the
positions of the words are read from the PDF with `pdfplumber`, page by page. The same is read from
umbruch's PDF (or its `--dump-layout`). Step 1 of the order of work makes this a harness with a
set of documents; the observations in "What the specifications ask" were made this way by hand.

## Order of work

Each step is done when the vendored tests that it is about pass and the rest of the suite does
not get worse.

1. A differential harness against Chromium's print layout for text beside floats, which the
   WPT tests do not cover (they are made of boxes): float rectangles and line boxes, extracted from
   the PDF.
2. Containers with columns that have a `height`, with `column-fill: auto` and the columns that do
   not fit. Blocks with a `height` that are split.
3. (Done in #375, except for the floats that are pushed: #376.) The float-free galley in paginated
   documents, `FloatContext` with its differential test against Taffy, `Item::Float` for block-level floats that are not split (placed or pushed), `Item::Clear`,
   BFC roots that contain their floats, and lines broken for the room. This is where the
   mechanisms of the section above go away. The vendored tests about pushed floats and clearance,
   and the documents of #329 and #330.
4. (#377 and #334.) Floats that are split: the content of a float as a nested context, and its
   continuation in the carry (`float-000` to `float-010`, `fragmented-float-*`, `clearance-self-collapsing-past-*`).
5. (Done in #375 for boxes whose floats end on the page.) BFC roots beside floats (`float-005` to
   `float-008`, `fragmented-autowidth-fc-root-*`).
6. Floats in the inline content of a paragraph, placed at their line (`inline-with-float-*`,
   `float-009`, #332, #333).

## Decisions to make

- **What comes first.** The prerequisites (containers with columns that have a `height`, blocks
  with a `height` that are split) gate most of the vendored tests and do not depend on the float
  context; the float context gates the documents of #329 and #330, which are in the paginated
  documents that umbruch is used for. The order of work above puts the prerequisites first.
- **The margins at clearance** (below): split gaps, or a documented divergence.
- **What happens to #328 and the commit for #329** before this is done: kept as stopgaps
  (they prevent lost lines, at the cost of worse breaks), or reverted. (Settled: #375 replaced both.)

## Open questions

- **Margins and clearance.** The galley collapses margins as if no box cleared. Where clearance is
  introduced, §9.5.2 forbids the collapsing of the cleared box's top margin with the margins in
  front of it, and a parent whose first child clears no longer has the child's margin collapse
  through its top. The position of the cleared box itself is the larger of its hypothetical
  position and the float's bottom, which the kernel can compute, but the position of a parent
  whose collapsing changes is not in the items as they are. Either the gaps around a box that can
  clear are split into the margins that can collapse through and the rest, or this stays a
  documented divergence. Not decided.
- **Two implementations of float placement.** The differential test bounds the risk, but every
  change to Taffy's floats needs the same change in the kernel. The alternative, a Taffy that takes
  pre-placed exclusions and can be told where to stop, would be a change upstream and is the
  path that this project's non-goals rule out (no fragmentation-aware fork of Taffy).
- **Cost.** The walk carries float contexts, and the lines of a paragraph near floats are cached
  per room, so they are found less often in the cache. Henry Mountains (156 pages, about 40 floats)
  is the benchmark. Not measured.
- **Paragraph variants and floats.** Ways of a paragraph with different numbers of lines place the
  floats after it differently, so labels of the walk differ in their float contexts as well. Labels
  that use the same room but have different float contexts cannot be compared, and may multiply.
- **Writing modes.** `inline-start` and `inline-end`, vertical writing modes and `direction: rtl`
  are left out of the first version. The float context works in logical coordinates, so they should
  not need another design.
- **Floats of the page called for in a split float.** Not considered.
