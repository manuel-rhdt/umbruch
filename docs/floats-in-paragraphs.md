# Floats in paragraphs: design

Status: design only, nothing is implemented. The single-float prototype in "Order of work" is the
first step; the rest depends on what it shows. Statements about the current code were read from
it (the line numbers are those of `master` at the time of writing); statements about how the
design behaves are predictions, and "Open questions" lists the ones I am least sure of.

## Problem

`float: left` and `float: right` on an inline-level box in the middle of a paragraph are placed
at the top of the paragraph. CSS 2 §9.5.1 (rules 6 and 8) puts a float with its top at or below
the top of the line box that contains the place where it is written, so the lines above that line
must keep their full width. Today they are narrowed, which changes the line breaks of text that,
in a browser, is not beside the float at all. For a float in the last line of a long paragraph
the effect is a paragraph set in a column that is too narrow for its whole length.

## Where the code stands

- `construct.rs` (`build_blocks`, near line 2337) takes a float out of the inline content of its
  paragraph and appends it to the parent in front of the anonymous block that holds the
  paragraph (the comment there says that this approximates the top of the line). A block-level
  float that follows text is handled the same way when there is no line before it, and
  otherwise splits the paragraph; that case is correct, because the float is then between two
  blocks.
- Taffy places a float at the block cursor, in tree order. It knows nothing of lines.
- `UmbruchTree::refine_float_shapes` (`taffy_layout/tree.rs`, near line 389) is the bridge. After
  Taffy has laid out a block formatting context it collects the margin boxes of the floats and
  the content boxes of the paragraphs, computes for each paragraph a `Vec<LineShape>` (offset and
  reduction of the line, per row of the paragraph's strut height), stores it in
  `float_shape`, and lays out again, up to `MAX_FLOAT_PASSES`, until the shapes stop changing.
  The inline layout (`inline.rs`, `LineShape`) breaks the paragraph with that per-line shape,
  like TeX's `\parshape`.
- Absolute boxes inside inline content use the paragraph's content box as static position
  (`tree.rs` near line 1283, with a TODO about the position in the line).
- The floats of this document are ordinary Taffy children; `float: top`/`bottom` and the
  `float_extent` of `pagination.md` are a different mechanism.

The mechanism that decides *which lines are narrower* already exists and is general: any
`LineShape` vector is accepted. What is missing is only a way to say that a float starts at line
*k*, and to make Taffy and the paragraph agree on where that is.

## Goals

1. A float written inside a paragraph never narrows a line above the line that holds it (rule 8),
   and its top is not above the top of that line (rule 6, with rule 5 for the previous floats).
2. Lines after the float's line are shaped by it exactly as for a float between blocks.
3. Content after the paragraph is displaced by the part of the float that hangs below it, as it
   is today.
4. No change for a float that is between blocks, and none for documents without floats in
   paragraphs.
5. Floats that cannot be placed consistently (the layout does not converge) fall back to the
   present behaviour instead of oscillating.

Non-goals for this document: `shape-outside`, `float: inline-start/end`, `clear: inline-*`, and
the paint order of floats against the backgrounds of following blocks (a separate bug).

## Design

**Anchor.** Keep the float in the inline content as a zero-width item that records its position
in the text, the way a footnote call is anchored to a source position (see "Footnotes" in
`pagination.md`). The float box itself stays out of the line (it still has no inline layout
contribution), but the paragraph's `InlineFormattingContext` now knows between which two glyphs
it was written, and so on which line it landed.

**Measuring.** A float is shrink-to-fit at the width that is available beside the text, which
depends on the line. Take the width and height from a layout of the float as an inline-block
would be measured, at the width of the paragraph, and keep them for the shape computation. A
float with `width: auto` that is wider than the room beside the text on its line moves down
(rule 7); that case is covered below.

**Finding the line.** After a paragraph has been broken (with whatever shape the previous pass
left), the anchor is on line *k*. Per rule 6 the float's top is the top of line *k* if the
float fits beside the text that is already on that line (its width plus the width of the
line's content is at most the line's available width), and the top of line *k+1* otherwise.
The y coordinate of the top of the line is known from the previous pass's line positions plus
the float stacking rules of §9.5.1 (rules 2, 3, 4, 5, 9): it may be pushed down so that it does
not overlap an earlier float on the same side, or so that its outer top is not above an earlier
float's outer top, and rule 7 may push it below another float when it does not fit in the width.

**Feeding back.** The float with its resolved top *t* and bottom *b* contributes to the shape of
the paragraph's lines whose rows intersect *[t, b)*, and to nothing above. This replaces the
whole-paragraph assumption in `collect` for floats that have an anchor: their rectangle is
computed from the anchor line instead of from the position Taffy gave them. Floats before the
paragraph, between blocks, keep going through Taffy as now.

**Hanging past the paragraph.** If *b* is below the bottom of the paragraph, the lines of the
following content must be narrowed or cleared as for any float. Taffy has to know about it, so
the float gets a *phantom* rectangle: an invisible float box placed after the paragraph (in
the tree, at the end of the anonymous block's parent's children) with the extent
`[paragraph bottom, b)` on the float's side and the float's width. Taffy then wraps the following
blocks and `clear` works with no further code. The real box is painted at its resolved position;
the phantom has no paint, no hit area, and no entry in the structure tree. The phantom is the
part of the design I trust least; see "Open questions".

**Iteration.** The existing loop in `tree.rs` (near line 1984) becomes: lay out, compute the anchor
lines and the resulting shapes and phantoms, compare with the previous ones, repeat while
they changed, up to the pass limit. The shape depends on the anchor line and the anchor line
depends on the shape, so there can be two fixed points or none: a float that, placed on line *k*,
narrows line *k* so much that the anchor moves to *k+1*, where the float no longer narrows
line *k*. On a repeated state, or when the limit is reached, take the state with the
float placed at *k+1* (the later line is always consistent: lines above are full width, so
the anchor stays where it was). That is rule 6's "no higher than" reading and avoids oscillation.

**Fallback.** If a paragraph has an anchored float and the iteration limit is hit with
unrelated floats still changing, the paragraph reverts to today's behaviour for that float
(top of paragraph) and the layout logs one warning per document.

## Rejected alternatives

- *Negative or positive `margin-top` on the hoisted float*: the margin box is counted by
  Taffy, a second float on the same side stacks at the wrong place, and the offset has to come
  from the same iteration anyway.
- *Splitting the paragraph at the anchor line*: breaks global line breaking, widow and orphan
  control, last-line justification, inline fragments that span the split (a `<span>` around the
  float), text selection order in the tagged structure tree, and the pagination items of the
  paragraph. Anything that treats the two halves as separate paragraphs is wrong for these.
- *Lay the float out as an inline-level item at its position and let the line breaker reserve
  its width*: this is how a float in a line is done by some engines. It needs the line breaker to
  carry exclusion state between lines, which `LineShape` already does in a simpler
  form (a precomputed vector); I would rather extend the vector than add state.

## Interactions

**Pagination.** The sharpest one. The paginator takes a paragraph as a list of choices of line
breaks (`pagination.md`, "The kernel"); the shape of a paragraph is an input to those choices,
and the choice of the page break can change which page a line is on, and so whether the float is
at the bottom of a page and has to move. The design treats the shape as fixed for the paginator
(the paragraph is asked for its lines at a width and a shape, as it is today) and does not try to
move a float to the next page when it does not fit. This is the same limit that the floats of
`features.md` already have: a float taller than the page is cut. A float that crosses a page
break whose paragraph continues keeps the narrowed lines on the next page only as far as the
rows of the float reach, which is wrong, and is a bug that exists in the current approach too.

**Floats beside the text on pages.** Where a float is depends on the page: on what is in front of it
there, and on the other floats there. The paginator therefore places the floats itself
(`umbruch_paginate`, `beside.rs` and `Kernel::walk`), and the layout of the document that it reads
the extents from (the galley, `service.rs`) is made without them (`UmbruchTree::hide_floats`). The
flow has, for the floats (`emit_blocks` in `flow.rs`):

- `Item::FloatStart` with the margins in front of the float, the items of the float, and
  `Item::FloatEnd`: the text goes on from where it was in front of the float;
- `Item::Clear` in front of a box that clears floats, or a paragraph, whose first line may have no room;
- `Item::Enter` and `Item::Leave` around a box that starts a formatting context: the floats are beside
  it, and not beside its lines, and it may be narrower or lower because of them;
- `Item::Contain` at the end of a box that is as high as the floats in it, and `Item::Floats` behind a box
  that is not split and leaves its floats beside what follows.

The kernel keeps the floats of the page with every way to fill it (`PlacedFloat`), and asks the service
for the place of a float (`place_float`) or a box (`place_box`) at the height that the text of the page
has come to. The service answers with Taffy's own `FloatContext`, into which it puts the floats of the
page (`src/layout/taffy_layout/beside.rs`), so that the rules of CSS 2, 9.5 are the ones that the page is
laid out by. The lines of a paragraph are asked for with the floats beside it, from which the
service makes the shape of the rows. A box that the floats make narrower is laid out for its width as a
subtree, and what is in it is asked for in that `Scope`: gaps, lines, the fragments of a container
with columns. A page is as high as its text or its floats, whichever is lower. The empty room beside
floats that reach below the text counts in the cost of the page like the room below them, in proportion
to its width. (The width is that of the page: margins of `body` beside a float count as empty.)

The page is then laid out by Taffy, and has to come to the same result. `Kernel::beside` lists what the
page does because of its floats, and the layout starts with it (`UmbruchTree::begin_floats`): the shapes
of the paragraphs, the widths of the boxes, and what goes below the floats. The columns of a container
are pages of their own problem, and have their own decisions (`ColumnPlan::decisions`). Where the
heights differ all the same, the log has the warning "page N has X of text, but the paginator counted Y".

The margin of a float does not collapse and is not adjoining a break, so a page that starts with a
float keeps it (`UmbruchTree::enter` does not truncate it, nor the margins inside the float). The margin of the
text beside that float does adjoin the break, and is truncated. Chromium does the same. The margin at
the bottom of a float does not adjoin the break behind it either: a float whose margin box does not fit goes
to the next page, unless it is the first thing on its page.

Taffy adds the margins of nested boxes up where it tells the floats in them where they are, instead of
collapsing them. The tree is given margins that are collapsed already (`UmbruchTree::collapse_margins`).

What this does not do:

- A page can end inside a float, but the text beside that float does not go on in parallel: it follows the
  float, on the next page. A float that has no room is not moved to the next page while the text goes on.
- A line in the middle of a paragraph that has no room between two floats is not moved down. Only the
  first line is, with the paragraph.
- A box with a row that is split over pages is not made narrower by floats, but goes below them: the cut of
  the row is a height in one layout, and the next page has another one.
- Positive and negative margins that collapse with each other in front of a cleared box can be counted
  otherwise than they are laid out.

**Strut rows.** `float_shape` is quantised in rows of the strut height. A paragraph with lines of
different heights (a large inline-block, a line with a tall math box) gets a shape that is only
approximately right for those lines. The design does not change this, but anchoring makes it
more visible, since the float's line is now chosen and not the first line.

**Min-/max-content.** A float's width does not contribute to the min-content of its paragraph
here, as in CSS 2 (floats do contribute to the shrink-to-fit width of the containing block through
the preferred width). The existing handling is unchanged.

**Several floats in one paragraph.** They are processed in tree order. Each one sees the shape
left by the earlier ones: rule 5 (not above an earlier float's top) is checked against the
resolved tops of the earlier floats, which is why the resolution runs in order inside one pass.

**Tables, flex and grid items.** Floats in a table cell or a flex item are scoped to the
formatting context of that box and already work. The same code runs there; nothing extra.

**Absolute boxes in the line.** The anchor could also provide the position in the line for the
static position of an absolute box (the TODO in `tree.rs`). Separate, but the same data.

## Order of work

1. *Instrument.* A test that renders a float in the middle of a paragraph in the three places
   that matter (first line, a middle line, the last line) and checks that the lines above
   have the full width. It fails today.
2. *One float, one side, no pagination.* Anchor item in the inline layout, the line lookup, and
   the shape written from the anchor line. No phantom: a float that hangs past the paragraph
   is clipped to the paragraph's bottom for the layout of what follows, which is the
   documented limitation of today, only moved. Compare with Chromium on a set of cases.
3. *Phantom for the hang.* Add the invisible float after the paragraph and check `clear` and
   the following block's wrapping.
4. *Several floats and both sides.* Rules 2 to 5 and 7 and 9, with the CSS2 floats tests of
   the vendored WPT (I have not checked how many of them put a float inside a paragraph); the
   expectations file should lose entries rather than gain them.
5. *Pagination.* Decide, with the single-float case working, whether floats of a paragraph
   that is split over pages need the paginator's help.

## Open questions

- Whether the phantom float is enough for Taffy, or whether Taffy's float logic needs to
  accept a float with an explicit position. I have not read the float placement code in the
  Taffy fork closely enough to know. If it does, step 3 may be better done there.
- Whether the line lookup can use the previous pass's line positions, or needs the breaker to
  return, for each anchor, the line and the width used on that line, per pass. The former
  is cheaper; the latter is exact when the line contents change with the shape.
- Whether the convergence rule above (take the later line on a repeated state) can produce a
  state that is not stable on re-layout. I believe not, since the lines above the float keep
  the full width and the float's own line is unchanged; I have not tried a case with a float
  that is wider than half the paragraph.
- The cost: the loop runs layout of the paragraph on every pass. For the existing floats the
  number of passes is small in practice; I have not measured it for a document with many
  anchored floats.
