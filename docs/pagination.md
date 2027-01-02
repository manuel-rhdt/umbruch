# Pagination: design

Status: steps 1, 2 and 4 of "Order of work" are implemented, and so are steps 1 to 3 of the
order of work of "Multi-column layout" (the service answers for a subtree at a width, a container
with columns has balanced columns, and one that is taller than the rest of its page is split over
pages, with the columns of a page filled in turn and the last fragment balanced). `column-span:
all` is done (step 4): a container with spanners is split over pages, and so are its spanners,
unless it has a height. The section "Where the code stands" describes the code as it is; the sections
after it are the design, with notes where the code differs.

## Goals

1. Text flows across pages of differing geometry: `@page :first` without a
   forced break, left and right pages of different widths, named pages in the
   middle of the flow, and a `size` per page.
2. Line breaks and page breaks are chosen together: a paragraph may run a line
   longer or shorter if that gives better pages.
3. Solvers are cheap to write and to compare. A greedy solver comes first, an
   exact one second, and later ones may be found by search (OpenEvolve or
   similar). A solver must not be able to produce an invalid layout.
4. Grid, flex and table containers can eventually be split across pages,
   including rows whose cells each continue on the next page.

## Footnotes

In ordinary horizontal block and inline flow, `float: footnote` replaces its box in the text
with a generated `::footnote-call` and adds a `::footnote-marker` to the body. A call is
anchored to the source position of its first character, so it travels with the text when a
paragraph is rebroken.

The kernel fills the footnote area for each candidate page break. It takes carried notes first,
then new calls in document order. When there is room it places a note whole or chooses a legal
break in its flow. A note that cannot begin waits intact. The carry list stores the note and
its next position, so a continuation can be rebroken at the receiving page's width. Every
page an unstarted note waits costs more than adding a page, after fragmentation-rule costs.
Once a note starts, its fragments must appear on consecutive physical pages. A continuation
shares the next page with main text when possible. It gets a page of its own if no body break
can accommodate it. A left or right break requires active notes to finish before the break,
so any skipped page stays blank and the body still starts on the requested side.
After the main text ends, notes-only pages can use the full content height and must
advance the first note, even if an indivisible object overflows.

The `@footnote` rule inside `@page` styles the shared area on every page with note content.
Its margins, borders, and padding count toward page height, and its content width is used to
lay out the notes. Area rules follow the same page selectors as page geometry. `max-height`
limits the note area on pages shared with main text.

`footnote-policy: line` asks the kernel to break before the call's line when its note cannot
start on the same page. `block` prefers a break before the containing paragraph if the paragraph
and the beginning of its note can share a fresh page. The kernel checks the paragraph's call list
before considering its line breaks. Widows and orphans still apply. If the paragraph cannot fit
with the note on a fresh page, `block` falls back to `line`. Either policy can defer an unstarted
note when no available break can keep it with its call.

A call inside a multi-column container has its note at the bottom of its column, below the floats there (see
"Footnotes in columns"). `float-reference: page` on the note puts it in the footnote area of the page, under all columns, as
it does for a float. Calls in the cells of a table and in the items of a grid or flex container work the same way: the notes of the calls in a row are on the page that has the row, or on the fragment of a row that is split over pages that has the line of the call (or in the column that has it). The calls in the header and the footer rows of a table, which are repeated, stay in the text. Per-page numbering and calls inside other formatting contexts such as inline blocks remain future work.

## Non-goals

- Floats beyond the basics: `float: left` and `right`, floats in the middle of a
  paragraph, floats that are split over pages. The basic floats (`top` and `bottom`, on the page
  and in a column) have a section of their own, "Floats".
- Multi-column layout is not part of steps 1 to 7. It has a section of its own, "Multi-column
  layout", and its own order of work.
- Forking Taffy to make it fragmentation-aware.

Floats (`float: top` and `bottom`) are done in the basic form that the section "Floats" describes.

## Where the code stands

The pipeline in `src/layout/mod.rs` (`layout`) is:

1. `FindPossibleLineBreaks` finds the break opportunities of every paragraph.
2. `TaffyBlockLayout` (`src/layout/taffy_layout/mod.rs`) builds `UmbruchTree` once and does the
   rest of the work on it:
   - `flow.rs` makes the *flow* from the tree: the items of the kernel. A block container is
     the box of its top edge, its kids with a break and a gap between each two of them, and the
     box of its bottom edge. A paragraph is its two edges and a paragraph item. Boxes that are
     not split (replaced boxes, orthogonal flows) are one box. One with a
     `height` is a container (see "Boxes that have a height"). A table is split between its rows and row groups, and
     next to its captions if there is no other way. A
     container with columns is one item, `Item::Container`, which the kernel asks the
     layout service for the fragments of. Every box knows its items (`Span`). The content of a container with columns is a flow of its own, with its own
     numbers of items, of the break level `Column` (see "Multi-column layout").
   - `service.rs` is the layout service. For every page width that the kernel asks about it
     lays the whole tree out once with Taffy (a galley) and reads the extents of boxes and gaps
     from it. The lines of a paragraph are what the line breaker makes of it for the width that
     the galley gave it; from a cut on, they are the lines of the whole paragraph if the cut is
     the end of a line of it, and else the rest of the paragraph broken for the width of the
     page. Everything is cached by the width that was asked for. The service also answers for a
     box laid out *at a width of its own*, the content width of that box and not of a page (a
     *subtree*, `subtree.rs`; see "A subtree at a width"), and for the fragment of a container
     with columns that fits in what is left of a page (`fragment`; see "A container that is
     split over pages").
   - `paginate.rs` gives the kernel the geometry of the page that starts at every place: the
     name of the first content on it, the page groups that it starts and its kind decide the
     margins and the size. The exact solver with `CssObjective` chooses the pages.
   - `columns.rs` chooses and lays out the columns of a container with columns (see "Multi-column
     layout"): for a container that is not split, its balanced columns, for one that is split, the
     columns of the fragment on a page. The container is a leaf for Taffy, so a page layout asks it
     for a height like any other box.
   - For every chosen page `window.rs` shows Taffy a *window* on the tree and the page is laid
     out for its own width and height. The page is a `Fragmentainer` (`fragmentainer.rs`), and so is
     every column on it (see "One kind of fragmentation container"). `Writer` writes the positions of the boxes that are
     on the page, in the coordinates of the page. A box on more than one page has a position
     for each of them (`DecorationFragment`).
3. The passes after it (`PlaceInlineBlocks`, `LineBoxCreator`, ...) are unchanged. `PagesCreate`
   and the margin boxes take the size of every page from its `PageContext`.

Limits of this, in order of importance:

- **Paragraphs are rigid.** There are no profiles and no joint optimisation (step 5). A paragraph
  that continues on a page of another width is broken again from the cut on, without the state of
  the line breaker.
- **Monolithic containers.** An `inline-flex` or `inline-grid`, and a flex or grid container that is the root (see "Grids
  that are split" for the others). A table is split between
  rows, and in the rows (see "Table rows that are split").
  A table is laid out as a whole, again for the width of every page that it
  is on (the window shows Taffy all its cells, and the galley of each width lays out all of
  it). The rows of a page are therefore laid out for that page and the paginator counts them
  so, but the columns of a table follow the width of each page instead of staying the ones of
  the page where it starts. Pinning the columns is step 6 of "Order of work" (the test
  `the_columns_of_a_table_stay_the_ones_of_the_page_where_it_starts` is ignored until then).
  The captions of a table are not in the box that has its border, its padding and its
  background: that one is around the rows (`RowsBox`, and `Decoration::captions` for what is painted).
  The items of the flow are the captions above the box, the box (`TableStructure::rows_items`), and the
  captions below it. The breaks between them are `BreakKind::Unwanted`, so a caption is on the page of the row next to
  it if they fit there, and if no `avoid` of the document is against it. Where a forced break is between them, the box is whole on its page.
  The header rows of a table (the first `thead`, if no rows are in front of it) are
  repeated at the top of every page that goes on inside of the table, if the header is not more
  than a quarter of the page. The kernel reserves their
  height there (`Problem::repeats`, `PageFill::repeated`, the page starts behind the break that
  follows the header), and the writer paints the rows again, as parts of the boxes
  (`Writer::repeating`), with no element of their own in the structure tree: their text belongs to the cells of the
  header (the content of a tagged element may be on several pages). The gap between the header and
  the first row (`border-spacing`) is not repeated, and a header that comes after the rows in
  the source is laid out first but not repeated. The room of the header is kept on a page that
  starts inside of a row that is split over pages, too. The footer rows of a table (the first
  `tfoot`, which is laid out last) are repeated directly behind the last row of every page that
  ends inside of the table, as CSS Tables 3 (6.2) has it, if the footer is not more than a quarter
  of the page (`Repeat::footer`): the kernel adds the room of the footer to a page that ends in
  front of it (`PageFill::repeated`), and the writer writes the rows again, as parts of the boxes,
  behind the part of the table that is on the page. What is left of the page is below the footer, but
  a row that goes on on the next page has all the height that is left, so the footer behind it is at
  the bottom of the page (6.1). The kernel has no room for the `border-spacing` between the last
  row and the footer: it is there as far as the page has room left. The page that has the footer has it where
  it is, once.
  The part of a table has no border and no padding of the table where the page cuts it, as any box
  that is cut (`box-decoration-break: slice`), and it goes on down to the end of the page.
- **Table rows that are split** (`rows.rs`). A row is a container item
  (`Item::Container`) of the flow, and the content of each of its cells is a flow of its own, a *lane* (`lanes.rs`; see
  "Contents that are beside each other"). Rows that are joined by cells which span them (`rowspan`) are one item together. So what is in a cell is split as it is outside of one: paragraphs, blocks,
  lists, tables (with their repeated header and footer), grids, flex containers and containers with columns, with
  forced and avoided breaks, orphans and widows, footnotes, and floats beside the text. A forced break in a
  cell ends the page for that cell only, and the other cells fill it.
  A row that is at most half as high as the page, and half as high as the page is wide, is kept whole, as CSS Tables 3
  (6.1) has it: the kernel takes it for a box (`LayoutService::kept_whole`), so a long table of small rows costs what it did. (If the pages
  have different heights, the lowest one of each width counts: `Geometry::lowest_pages`.) The other rows are "freely fragmentable": the
  page takes as much of them as fits, so a long row does not leave the room below the rows in front of it empty. Whether a
  row is small follows from its layout and not from an estimate.
  A row on one page is as the layout of the table has it. For a row that is cut that layout only gives the widths and the edges of the
  cells, and what the page has of their content is laid out behind it, like a column (`UmbruchTree::layout_cells`). The
  content starts at the top of the cell then, whatever its `vertical-align` is. A cut is a place in the content (an item, and a
  break in a paragraph) and no height, so a row can go on on a page of another width.
  A row that is higher than what is in its cells, because one of them, the row or the table has a `height`, has one more lane
  with nothing in it, which can be cut at any height (the *strut*), so that the parts of the row are together as high as it. It is
  only split for the height if no page has room for all of it.
  *Rows that cells span.* The lane of a cell that spans rows starts where its first row does. A row ends where the last of the cells that end
  in it does, and the next one starts there, also if a cell beside it goes on. The page can end in front of each of the rows: the cells that
  span the place fill the page on their own, and their boxes go on without a border at the cut. (`break-before` and `break-after` of
  the rows count there, and so does `break-inside: avoid` of a cell that spans the place.) The rows on a page are as high as in the
  layout of the table, except for the part of a row that is only there for a cell that spans it: this row ends with the
  page or with the cell. Rows that are at most half as high as the page *together* are kept whole. (CSS Tables 3, 6.1, asks for that only if no
  cell goes on behind the row, and Chromium splits them. They are split between the rows if one asks for it with a forced break.)
  Not done: the header and footer rows are not split; a
  cell with a turned text (`writing-mode`) is on one page; the page floats (`float: top`) in a cell stay in it. A `height` that is a
  percentage of the one of the cell is `auto` in a cell that is cut. (A cell that spans rows and has such content is only cut if there is no
  page that its rows fit on.)
- **Grids that are split.** (Flex containers are the same: a line of a flex container is what a row of a grid is.) There are two
  kinds.
  - *Stacks* (`stack.rs`). The items of a flex container with `flex-direction: column`, and of a grid with one column whose rows are as
    high as their items, are below each other. They are in the flow that the container is in, with gaps and breaks between
    them, like the blocks in a block container. Two things are different: the margins of the items do not
    collapse, and the width of an item can depend on its content (`align-items: center`). Such an item is as
    wide on every page as it is as a whole, though the page only has a part of its content (`Fragmentainer::fitted`).
  - *Lines* (`lines.rs`). Any other one is a container item (`Item::Container`) of the flow, and what is in each of its items is a flow of
    its own, a lane, like what is in the cell of a table row. The rest of this section is about these.

  The container is laid out as a whole for the width of every page that it is on, and its lines are the ones of
  this layout. Lines that an item spans are split together: they are a *band*. Most bands are one line.
  - A band that is on one page is as the layout of the container has it, but moved up to where the band in front of it ends. One that
    is at most half as high as the page is never split, as for table rows. (If the pages have different heights or widths, a band can be small on
    one page and not on the next.)
  - In a band that is split every item fills the page from its own cut. An item starts where the layout has it, or at the top of the
    page if that is on a page in front. If it has no room there, it waits for the next page, and the items beside
    it do not. A line is below all items that end in the ones above it, so it waits for them.
  - An item that is stretched is as high on a page as its lines are there, and all of its parts have a background and the borders at the
    sides. One with a `height` is split like any box that has one (see "Boxes that have a height"): its parts are together as
    high as the layout has it, though its content may end sooner. A row of a grid with a height is the same (`has_strut`).
  - An item that is aligned to the end of its line is where the layout has it, if that is not below the end of
    the line on its last page. (Margins that are truncated at breaks make a line less high than it is in the layout.)
  - The gap in front of a line, and the margin of an item, are not at the top of a page, but for a forced break. A margin at the end of a page
    does not need room.
  - Forced breaks: `break-before` and `break-after` of an item, and of its first and last box (propagated), are breaks in front of and
    behind its line. Behind the last line and in front of the first one they are the ones of the container (`Extractor::breaks_of`). A
    forced break inside of an item ends the page for this item only.
  - The space that an item which spans lines adds to them stays where the layout of the container has it, so what is below such an
    item can start lower than it has to on a page that the item ends on.
  - An item that overflows its row (the row has a height that is less than the one of the item) moves the next row down if it is split.
    If it is not split, it overflows.
  - *Cuts.* The cut of a container is a list: the first item that has not ended, how much of its band is on the pages in front, and
    a cut for each lane from this item up to the last one that has started. (So the list is short, however long the container is.) The second
    entry is a height, but only what the layout says about heights needs it: struts, and where an item starts that has not. No
    place in a text is a height, so a page of another width can go on with it. The order of the cuts is the number of places to
    break at that they have passed, as for a table row.
  - *Layout.* For the page the container is as high as its part (`Windowed::Cut`: the layout as a whole stays in the cache of Taffy from one page to the
    next), and so are the boxes around it. What the page has of the items of a split band is laid out behind that
    (`UmbruchTree::layout_items`), and the writer writes these layouts.
  - An item that is a table is the root of its own flow, which has the rows and the captions of the table (`Extractor::emit_flow`). One that is
    a grid or a flex container itself, or has columns, is a container in the lane of its item, without a flow around it (`LaneKind::Nested`).
  - Not split: images, formulas, and vertical and turned items.
- **Boxes that have a height** (`heights.rs`): `height`, `max-height`, `aspect-ratio`, a `flex-basis` in a column, and a `min-height`
  that is more than the content needs. What follows from the specifications:
  - *The height* (css-break-4, 5.3). A box that is cut goes down to the end of the page, and all that it has there counts for its
    height, also the room that its content leaves. So a box of 300px on pages of 140px has parts of 140, 140 and 20px, wherever its content
    is. A box with a `min-height` is as high as its last content if that is lower. A percentage of the height is one of the box
    as a whole.
  - *How.* The box is a container item of the flow with one lane, which is the box itself (`Kind::Fixed`, `Node::is_own_lane`), so
    all that is said above about flex containers is true for it. `BoxEnd` says where the box ends on a page. `Progress::consumed` is the height that
    the pages in front have used up, and a cut has it as an offset. A flex or grid container with a height lays its lines out
    in it as a whole (`Given`: what it gives to its items), so `justify-content` and auto margins put an item on the page that has its
    place. The space of `justify-content` between two items is left out where a page ends between them, like a gap.
  - *What is higher than its box* goes on on the next pages, and what follows the box is directly behind the box, beside that (css-break-4, 2.1).
    That is only done if the content ends on the page that the box ends on (see the limit below). What sticks out needs room on the page,
    or the page ends in front of it (`UmbruchTree::reach_seen`), if there is one that has the room. (The room below the last baseline of a line
    needs none: there is nothing to be seen in it.)
  - *Where it can be cut* (css-break-4, 4.1 and 4.4). Between and in the boxes and lines in it. It does not start on a page
    that has room for nothing of its content. A box with nothing in it has no place to break at, so it is
    whole on a page that has room for it, and only cut if none has. A padding is not cut: if only a part of the one at the bottom
    has room, all of it is on the next page. In columns it is cut wherever the column ends: the tests of the working group want
    that. A flex or grid item with nothing in it that has its height from the container is free room, and is cut everywhere.
    Scroll containers with a `height` (`overflow: hidden`, `scroll`, `auto`), boxes with `contain: size` or `strict`, and form controls are
    monolithic: they are whole if a page has room for them. If none has, they are cut too, as the rest would be lost.
  - *Tables* (CSS 2.1, 17.5.3). The `height` of a table is a least height, so the table is as high as its rows if that is more, also as an
    item. What a `max-height` does to a table is not defined. It is the same here: no row is cut off.
  - *Small ones.* A box that is at most half as high as the page is whole, like a table row. (No specification asks for that. Without
    it a heading of two lines with a `height` would be cut.)
  - *The boxes around everything* (`Flow::open`). `html, body { height: 100% }` and a box that is all that there is in the body are split in
    the flow of the pages, which alone has page names, if they are no higher than the page. (A body that is higher is one of them, too, if there is a `page` name or
    a float for the page in it.) They end where their
    height does (`Writer::open_end`), though their content goes on. The items of one that is a flex container are as high as in the layout as a whole. For the same reason a box with a `min-height` that has a `page`
    in it is split like one without. In one with a `height`, `page` does nothing.
  - *Limit: one place to break at.* css-break-4 (2.1) has parallel flows: the content that sticks out of a box, and a float, are broken on their own.
    The kernel has one place to break at for each page. So what follows a box waits if the content of that goes on on a
    page behind the end of the box, and what is beside a float that is higher than the page waits for the end of the float.
  - *Limit: floats.* The flow is made before the layout, so it does not say how far a float reaches. A box with a height that has a
    float in front of it in the same formatting context is not split, unless something in between has `clear: both`, or it has that itself. Neither
    is one with floats in it that no box with `clear: both` in it follows. (One that starts a formatting context is split, but for the scroll containers with a
    `height`: they are monolithic.)
  - *Limit.* A caption of a table is not split. A `max-height` that is only reached because of the room that the pages leave is not
    looked at. What sticks out of a box in the columns of a container is not known outside of the container: if that is whole on a page, it can be
    cut off at the end of the page.
- **Out-of-flow boxes in a box that is split** (`statics.rs`). An absolutely positioned box is on the page that has the part of its
  containing block that it is in if that has a height, and one with a `bottom` is at the end of the last part. If the containing
  block has no height, or is one of the boxes around everything, it is on the page of the content in front of it. One without `top`
  and `bottom` is where it would be in the flow. It is written with its containing block, which can be far outside of the
  part, so the writer keeps the places that the parts on the page have (`StaticPlaces`).
- **Multi-column containers.** A container with columns
  is split over pages, and over the columns of another container that it is in (see "One kind of
  fragmentation container"). One that has spanners and a height, one
  inside of a cell of a row that is not split, and any in a
  document that is cropped, is one box: it is not split, a box in it that is taller than a page
  overflows it, and the part below the page is not printed (the program says so).
  The `inline-block` boxes in its lines are sized for
  the first width that was laid out (like all of them), an absolutely
  positioned box that it is the containing block of is not placed, and a container in a vertical
  flow is a block. The fragments of one container are not chosen together with the choice of the
  pages around it: the kernel gets one way to end a fragment for every start and every height
  (see "A container that is split over pages").
- **Out-of-flow boxes.** An absolutely positioned box is laid out on the page of the content in
  front of it, in the content area of that page. If the box is positioned by `top` or `bottom`
  in the initial containing block, it is on the first page. A containing block that is cut
  counts as the box on the page of the box (but see "Out-of-flow boxes in a box that is split").
- **The height of the galley.** The galley is laid out for the height of the first page. Heights
  that are percentages or viewport units in boxes that are not split follow that page, and the
  viewport units follow the plain page.
- **`--crop`** has page size 0 and puts every box on a page of its own, as before.
- **Fragments reach the bottom of the page.** The part of a box that goes on on the next
  page is painted down to the bottom of the content area of its page, also where the content
  on the page ends above it. The layout of the page ends with its content; only the
  decoration is stretched.

Two properties of the code that the design builds on:

- umbruch implements Taffy's tree traits itself (`UmbruchTree` in `taffy_layout/tree.rs`)
  instead of using `TaffyTree`. It controls which children and which styles Taffy sees.
- `paragraph::compute_paragraph_breakpoints` takes the line width as a function of the line
  number, and `InlineFormattingContext::compute_lines_from` breaks a paragraph from a break
  opportunity on.

## Overview

The paginator runs the outermost loop. Taffy answers its requests and never
lays out the document as a whole.

```
            +-----------+     candidates      +---------+
            |  Solver   | <-----------------> | Kernel  |
            +-----------+   (pages that can   +---------+
                  |          start here)           |
                  | Solution                       | queries
                  v                                v
            +-----------+   layout_page     +----------------+
            |  Apply    | ----------------> | Layout service |
            +-----------+                   | (Taffy, lines) |
                                            +----------------+
```

- The **layout service** knows the box tree. It answers small, cached
  questions (how wide is this paragraph on a page of this width, how tall is
  this unbreakable box) and lays out one chosen page for real.
- The **kernel** knows the rules of fragmentation: which breaks are legal,
  what is discarded at a page edge, how orphans and widows are counted, which
  page comes next. From a page start it enumerates the pages that can start
  there.
- A **solver** is a policy over those candidates. It returns a sequence of
  chosen pages.
- An **objective** gives the cost of a page. It is a parameter of a solver.
- **Metrics** describe a finished pagination. They are independent of any
  solver and of any objective.

The kernel, the paragraph breaker, the solvers and the metrics live in a crate
of their own, `umbruch_paginate`, next to `umbruch_derive`. It has no dependency
on the ECS, on fonts or on Taffy, so it builds in seconds and can run on
recorded problems.

## Concepts

### Pages

```rust
pub enum PageKind { First, Left, Right }

pub struct PageSpec {
    pub inline_size: f32,   // width of the content area
    pub block_size: f32,    // height of the content area
}

pub struct PageStart {
    pub at: BreakToken,
    pub index: usize,       // page number, starting at 0
}
```

The geometry of a page follows from its `PageKind`, from the page name of the
first content on it (the innermost box that `page` applies to) and from the page groups that it starts (CSS GCPM 3, 3.2: the
pages of an element with a `page` name and a forced break). The name and the groups
are properties of the break at which the page starts: a change of the name already
forces a break, and a group starts where its element does, behind the edges of the
boxes in front of it that have no content (`paginate::Classes`). `:nth(1 of name)`
is the page that starts a group, so it is known here and can set the size and the
margins. The number of a page in a group (`:nth(2 of name)`) is not: it depends on the
pages that are chosen, so it is computed behind the solver (`paginate::group_positions`)
and is for what is decided after it: the margin boxes, the `page` counter, the labels
and the background. (`name:first` is the first page of the document, if it has that name:
CSS Paged Media 3, 4.2.2.) The only thing that depends on the path taken is the `PageKind`. The full state of a solver is therefore
(`BreakToken`, `PageKind`), which keeps an exact search small.

The inline size of a page is known before anything is laid out for it. A
layout is never discarded because of its width, only because of where it ends.

### Break tokens

```rust
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub struct BreakToken(u32);
```

A break token says where a page starts. It is opaque and hash-consed. Only the
kernel and the layout service create tokens; a solver compares and stores
them.

Behind the handle, a token is a position in the flow:

```rust
enum Position {
    /// In front of an item of the flow.
    Item(ItemId),
    /// Inside a paragraph of the flow.
    InParagraph { item: ItemId, cut: Cut },
    /// Inside a container that is split: in front of the fragment of it that starts at the
    /// cut, a place in the flow of the content of the container.
    InContainer { item: ItemId, cut: ContainerCut },
}
```

`InContainer` is the reason for the opaque handle. A break inside a container is a place in
another flow, and the container may have parallel parts: a break inside a grid row cuts several
cells at once, and a flat index cannot say that. The code has the first three variants, with a
`ContainerCut` for a multi-column container (an item of the flow of its content, or a cut in a
paragraph item of it). The cut of a container with parallel parts has the number of a list with one position per part
(see "Contents that are beside each other").

### The flow

The content that can be split is a sequence of items, in the manner of TeX:

```rust
pub enum Item {
    /// Cannot be split: a monolithic box, or the padding and border of a box
    /// that is open around the items that follow.
    Box { node: NodeRef },
    /// Collapsed margins. Discarded at the start and at the end of a page;
    /// kept after a forced break.
    Gap { node: NodeRef },
    /// A float beside the text, up to its end, and what the floats matter for (see
    /// `floats-in-paragraphs.md`, "Floats beside the text on pages").
    FloatStart { node: BoxRef, gap: NodeRef },
    FloatEnd,
    Clear { node: BoxRef },
    Enter { node: BoxRef },
    Leave,
    Contain,
    Floats { node: BoxRef },
    /// A place where a page may end. A break is between pages or between columns.
    Break { kind: BreakKind, level: BreakLevel },
    /// A paragraph of the flow.
    Paragraph { id: ParId, orphans: u8, widows: u8, avoid_inside: bool },
    /// A container that can be split between or inside its parts.
    Container { node: BoxRef, avoid_inside: bool },
}

pub enum BreakKind { Allowed, Avoid, Unwanted, Forced, ForcedLeft, ForcedRight }
pub enum BreakLevel { Page, Column }
```

A `Problem` paginates one level (`Problem::level`), and a break of the other level is no break in
it: it is of the kind `Allowed` there. A forced column break outside of a container with columns
is therefore like `auto`. The exception is a forced page break in the columns of a container
(`Problem::page_breaks`): a page break is always a column break, too, and in the problem of a
fragment of a container it ends the fragment. A `Problem` can also limit its number of pages
(`max_pages`): the last page that there can be takes the rest of the content, whatever breaks it
has, and overflows if it cannot hold it. The columns of a container are such a problem. It can
start at a place of its items (`Problem::start`), and be the problem of a fragment of a container
(`Problem::fragment`, see "A container that is split over pages").

Items carry no sizes. The kernel asks the layout service for the extent of a
`Box` or `Gap` on a page of a given inline size.

Nesting is flattened when the flow is extracted, as the paginator does today:
no `Break` is emitted inside a monolithic box, and `break-inside: avoid`
turns the breaks inside the box into `Avoid`.

### Paragraphs and cuts

A cut is an opaque number to the kernel (`Cut`), which only stores it, compares the cuts of one
paragraph and makes tokens of them. The layout service makes them and gives them meaning. In the
engine (`LineCut` in `taffy_layout/tree.rs`) a cut is

```rust
pub(super) struct LineCut {
    at: usize,      // index of a break opportunity of the paragraph
    fitness: u8,    // fitness class of the line that ends at the cut (0 tight .. 3 very loose)
}
```

packed into the number so that cuts are in the order of the paragraph (the break first). Two cuts
at the same break that follow lines that fit differently are two places: the breaking of the rest
of the paragraph depends on both.

A page break inside a paragraph is a break of the paragraph, not a line number: a line number
means nothing once the width changes. The cut carries the state of the line breaker, so that
the demerits for lines of very different tightness in a row and for two hyphens in a row are counted
across a page break. The breaker in `paragraph.rs` has 8 states (4 fitness classes, times whether
the line ends in a hyphen); the hyphen of the line in front is that of the break itself, and
the fitness class is what the cut carries (`LineStart`, `compute_paragraph_lines`). The lines
after a cut that were found with the same state are the lines of the whole paragraph, as before;
the rest of the paragraph after a cut at another state (or at another width) is broken again from
the cut with that state.

**A page can end at any break of a paragraph.** The pages that `candidates` lists end where a
line ends when the layout service breaks the paragraph for the page. That is what the exact
solver and the greedy one choose among, but it is not what the kernel can express. A solution
may have a page that ends at any break of any paragraph, and the layout will lay it out:

- `LayoutService::lines_to(par, from, to, width)` gives the lines of the part of a paragraph
  from `from` to the break `to`. Its last line ends at `to` and is a line like the others (not the
  ragged last line of a paragraph), and the lines before it are broken to fit it
  (`compute_lines_from` with `until`, and `compute_paragraph_lines` with `ends_paragraph:
  false`). Where `to` is the end of a line of the paragraph, it is the lines up to it. Only the
  break of `to` is used; the cut that the last line has, with its fitness class, is the one that the
  next page starts with.
- `Kernel::fill_at(start, item, to)` is the page that starts at `start` and ends in the paragraph
  `item` at `to`, with its extent, the lines it has of the paragraph (for orphans and the
  widows of the page that has the rest) and the rule that it breaks. `Kernel::realize` uses it for
  a page whose end is not among the candidates, so a `Solution` with such pages is valid.
- The page layout (`lines_between`, `lines_until`) breaks the part of the paragraph that is on a
  page that ends at such a cut for that cut.

What is missing is a solver that uses it: nothing proposes such a break yet, and the paragraphs
are still rigid in the sense below, because the number of lines of a part that ends at a cut is
whatever the breaker finds, and the kernel does not choose among the ways to break a part. The
tests of the kernel use a layout service whose paragraphs can be broken anywhere
(`Units`), and the tests of the engine give the layout a solver that ends every page one break
before the page is full (`a_solution_with_pages_that_end_at_any_break_of_a_paragraph_is_laid_out`).

Paragraphs come in two kinds:

- **Flexible**: all lines have the same height. The extent of the paragraph is
  its line count times that height. These paragraphs take part in the joint
  optimisation.
- **Rigid**: lines of differing height (inline math, `inline-block` boxes,
  mixed font sizes). The paragraph is broken once per width, as today, and a
  page can only cut between those lines.

The restriction keeps `InlineFormattingContext::line_height`, with its
vertical alignment and atoms, out of the kernel. It can be lifted later by
making profiles Pareto fronts over real extents.

**Variants first.** The first version of joint optimisation is simpler than the profiles below:
the breaker gives a few complete breakings of a paragraph, each a rigid list of lines, and the
choice among them is part of the search. For a paragraph at a width, from a start state, the
breakings with the least demerits for the number of lines of the optimum and `extra` lines fewer
and more (`compute_paragraph_variants`, which is what TeX's `\looseness` asks for, with a
band). The first is the optimum, so `extra` = 0 is the breaking that there is now. Every line has
its demerits (`ParagraphLines::demerits`, including those for following a line of another fitness
class and a hyphen), so the demerits of the lines of one page are the share of that page. A
number of lines that no breaking has is not among the results.

The search is that of the optimum with the number of lines as a part of the state, and it is
tested against all breakings of random small paragraphs (with forced breaks, hyphens, a start state
and parts that end at a cut). In release builds it takes about 1 ms for a paragraph of 150 words
(11 lines) with `extra` of 1, against 0.08 ms for the optimum alone, and 6 ms for 400 words
(28 lines). It is meant for documents that ask for it, and the results are kept by the layout
service.

**The layout service gives them.** `LayoutService::variants(par, from, width, extra)` (and
`variants_in` for a subtree) returns the breaking that `lines` gives, and then, if `extra` is not 0,
the breakings with the other numbers of lines, in the order of their number of lines
(`Vec<Rc<[ParLine]>>`). A `ParLine` has its demerits (0 for a service that does not count them, as
the default `variants`, which gives only `lines`, is). The rest of a paragraph after a cut has
variants of its own, broken from the state that the cut carries, and not those of the whole
paragraph, so the state of the search is as it is without them. The service keeps the answers by
paragraph, cut, width and `extra`; the engine's service computes them with
`InlineFormattingContext::compute_variants_from` (`variants_from` in `taffy_layout/tree.rs`).

**The pages choose among them.** `Problem::variants` (`extra`, `tolerance`) asks for it, and the
engine sets it from the property `looseness` (not in CSS: the number of lines more or fewer than
the best breaking that a paragraph may have, inherited, 0 initially, which is the breaking that
there is without it; the value for the whole document is the greatest of its paragraphs, and a
paragraph has at most the ways that its own value allows). With 0 the kernel does what it did.

The walk through a page (`Kernel::walk`) carries a *label* for every way to break the paragraphs
that are on it so far: the room used, the demerits of the lines, which ways were chosen
(`Choice`: the item and the number in the list of the ways that the service gives for the
paragraph from the cut where the page starts in it, if it does, and else from its start), and, for
the paragraph that the page starts in, how many lines of it are on the page. A paragraph branches
every label into one for every way, and a page is listed for each (`PageFill` has
`line_demerits`, `line_extent` and `choices`). Of the labels that use the same room, the one with the
least demerits stays, so a page has at most about two labels for every line that the ways of its
paragraphs can differ by. A page that ends in a paragraph ends at a line of a way, and the next
page continues with ways of its own from the cut, so the state of a node is as it is without
ways. A way whose worst line is worse than the tolerance (TeX's `\tolerance`, 200) is left out,
and the first way is never left out. `Solution::choices` has the ways of the pages, and
`realize` checks them; the layout breaks the paragraphs of a page as the page chose
(`UmbruchTree::page_variants`, `lines_between`).

**The exchange rate.** TeX has none: its page builder does not change how paragraphs are broken,
and an author who wants another number of lines sets `\looseness` by hand. What TeX gives are the
scales. Line demerits are squares of a badness-like number (`\linepenalty` + badness + penalties,
squared), and the cost of a page is a badness-like number as well (100 times the cube of how far
its glue stretches or shrinks, and penalties such as `\widowpenalty`, 150). The rule that is used
(`CssObjective::line_room`) is the one that the use of `\looseness` shows: an author accepts lines
as loose as the tolerance allows to gain a line. The demerits of the lines of a page are taken as
the room that the page would be short of, with the square root of the demerits as the badness and a
badness of the tolerance (200) as one line:

    room = line extent x sqrt(demerits of the lines on the page) / 200

and the cost of that room is the cost of the same room left on the page (the cube, in the same
units). A page with lines of badness 200 therefore costs as much as a page that is a line short,
and one with decent lines (badness near 0, demerits about 100 a line) costs next to nothing, so the
extra freedom is used for pages that are empty, not for pages that are full. This is an initial
value that follows the scales of TeX: it has not been compared with anything, and there is nothing
yet that says what is better (see the harness in "Order of work"). The tolerance of the ways and
the one of the rate are the same number, 200.

Restrictions: the ways are chosen for the paragraphs of the flow of the document. A container
with columns has the ways that its paragraphs have inside it narrowed to one (the room that it
has depends on what is in front of it, so the label with the least demerits is kept), the columns
of a container choose no ways, and `Kernel::fill_at` lists a page for the first way only.

For a flexible paragraph the breaker computes *profiles*: for each line count
within a tolerance of the optimum, the least demerits.

```rust
pub struct Profile { pub line_height: f32, pub entries: Vec<ProfileEntry> }
pub struct ProfileEntry { pub lines: u32, pub demerits: f64, pub end: Cut }

pub trait Paragraphs {
    /// The whole paragraph.
    fn whole(&mut self, id: ParId, width: f32) -> &Profile;
    /// From `from` (`None`: the start) to every cut that can be reached.
    fn heads(&mut self, id: ParId, width: f32, from: Option<Cut>) -> &CutTable;
    /// From a cut to the end of the paragraph.
    fn tail(&mut self, id: ParId, width: f32, from: Cut) -> &Profile;
    /// The breaks of one entry, to materialise the lines.
    fn breaks(&mut self, id: ParId, width: f32, from: Option<Cut>, to: Option<Cut>,
              lines: u32) -> Vec<TextPos>;
}
```

The tolerance is the equivalent of TeX's `\looseness`. It bounds the runtime
and how bad a paragraph may get in order to save a page.

The profile tables are the existing dynamic program in
`compute_paragraph_breakpoints` with one more dimension, the line count. That
program is quadratic in the number of opportunities of a paragraph and keeps no
list of active nodes. It needs one before it is run per width and per cut.

`paragraph.rs` moves into `umbruch_paginate`. The live and the recorded
implementation of `Paragraphs` then run the same code.

### Page fills

```rust
pub struct PageFill {
    pub end: BreakToken,
    pub spec: PageSpec,
    pub used: f32,
    pub end_kind: BreakKind,
    pub orphan_violation: bool,
    pub widow_violation: bool,
    pub hyphen_at_end: bool,
    /// A single unbreakable item is taller than the page.
    pub overflow: bool,
    /// The demerits of the lines on the page.
    pub line_demerits: f64,
    /// The line counts chosen for the paragraphs on the page.
    pub layout: LayoutId,
}
```

Because paragraphs can trade demerits for height, a page is not determined by
its start and its end. For one end there can be several fills: the Pareto
front in (`used`, `line_demerits`).

## The kernel

```rust
pub struct Problem { pub pages: PageTable, pub items: Vec<Item> }

impl Kernel<'_> {
    pub fn first_page(&self) -> PageStart;

    /// Every page that can start at `start`, by growing fill. Stops at a
    /// forced break and at the first item that does not fit.
    pub fn candidates(&mut self, start: &PageStart) -> Vec<PageFill>;

    /// The page after `fill`, or `None` at the end of the document. Inserts
    /// an empty page for `ForcedLeft` and `ForcedRight` where needed.
    pub fn next_page(&mut self, start: &PageStart, fill: &PageFill) -> Option<PageStart>;

    /// Checks a solution and returns its pages.
    pub fn realize(&mut self, solution: &Solution) -> Result<Vec<PageFill>, Invalid>;
}

pub struct Solution { pub pages: Vec<(BreakToken, LayoutId)> }
```

`candidates` walks the items from the start of the page and extends a set of
labels (position, extent used, demerits so far). Labels that are dominated in
extent and demerits at the same position are dropped. At every legal break it
emits a fill. All rules of fragmentation are in this one function:

- gaps at the start and the end of a page are discarded, except after a
  forced break (https://www.w3.org/TR/css-break-3/#break-margins);
- a box without an extent (the edge of a block that has no padding and no border
  there) does not keep the gap in front of it on the page: the margin still is at
  the end of the page if nothing else follows, however many blocks end there;
- the margin at the end of the document is no part of `used`. The last page has it
  if there is room for it (`end_margin`), and drops it otherwise, so that it does
  not make a page of its own (CSS Fragmentation 3, 5.2);
- the lines of a paragraph on the page are counted against `orphans` and
  `widows`;
- an unbreakable item that is taller than the page gets a page of its own and
  overflows it, so that the content after it is not lost;
- a page that such an item makes too full has the boxes behind it, too, if they are at the end of the document and
  there is nothing to be seen in them (`Problem::blank_from`), as in a block with only a `clear`: they
  would have a blank page otherwise;
- a break between table rows that a cell spans is a place in the item of these rows, and there is none if they are at most half
  as high as the page together.

`realize` is used by the apply step and by the metrics, so the two cannot
disagree about what a solution means.

## Solvers and objectives

The pagination of a document is a path in a graph, and a solver searches it. A node is a place
where a page can start, with everything that the pages after it depend on (the kind of the page,
and its number if the number of pages is limited) and nothing else. An edge is a page, from the
place where it starts to a place where it can end. The graph is a DAG that is never built as a
whole: the edges of a node are made when the search gets to it. The edges carry facts (a
`PageFill`), and an objective makes the cost of a path from them, so the graph and the costs can
change independently.

```rust
/// A graph that is searched for the cheapest path from its start to one of its ends.
pub trait Graph {
    type Node: Clone;
    type Edge;
    type Key: Copy + Eq + Hash;   // nodes with the same key have the same future
    type Rank: Ord;               // every edge goes to a node of a greater rank
    fn start(&mut self) -> Self::Node;
    fn key(&mut self, node: &Self::Node) -> Self::Key;
    fn rank(&mut self, key: Self::Key) -> Self::Rank;
    fn is_end(&mut self, node: &Self::Node) -> bool;
    fn edges(&mut self, node: &Self::Node) -> Vec<(Self::Edge, Self::Node)>;
}

/// The cheapest path, found by taking the nodes in the order of their rank.
pub fn shortest_path<G: Graph, C: Clone + PartialOrd>(
    graph: &mut G, zero: C,
    weigh: &mut dyn FnMut(&G::Edge) -> Option<C>,
    combine: &mut dyn FnMut(&C, &C, &G::Edge) -> C,
) -> Option<Path<G::Node>>;

pub trait Solver {
    fn solve(&self, kernel: &mut Kernel) -> Solution;
}

pub trait Objective {
    type Cost: Clone + Debug + PartialOrd;
    fn zero(&self) -> Self::Cost;
    /// The cost of a page, or `None` if it cannot be used.
    fn page_cost(&self, fill: &PageFill, is_last: bool) -> Option<Self::Cost>;
    /// The cost of the pages so far and one more: a sum, or a maximum.
    fn combine(&self, so_far: &Self::Cost, page: &Self::Cost, index: usize) -> Self::Cost;
}
```

`Kernel` is a graph through the adapter `PageGraph` (the node is a `PageStart`, the edge a
`PageEdge`: the `PageFill`, the number of the page and whether it is the last). The exact solver
is `shortest_path` on that graph. A policy that does not search everything (greedy, a beam, a
learned one) chooses among the edges of a node and is written against the same trait.

**A cost is a type.** The costs of CSS have a priority: a page that does not fit is worse than any
number of avoided breaks, which are worse than any number of orphans and widows, which are worse
than any amount of empty pages. This is a struct of fields in the order of their priority,
compared field by field (`CssCost`, with `#[derive(PartialOrd)]`), and not one number with large
constants for "very bad" (the paginator had 1e12 for an avoided break, 1e11 for orphans and
widows, 1e30 for a page that does not fit and -1e15 for a forced break). Those encoded the
priorities in magnitudes, and a sum with a large constant has no digits left for the costs below
it: with the 1e30 of one page that does not fit, every pagination of the document cost the same,
whatever else it broke; with the -1e15 of the forced breaks of a book of 61 chapters, differences
of the empty room below about 2 px were lost. A forced break is not a cost at all now:
`candidates` ends every page at it, so all paginations have the same ones.

The room that is left on a page is counted in whole units of 1/64 px (`CssCost::slack_of`). The
positions are single precision numbers and the room is a difference of two of them, so two
paginations with the same pages in another order differ in the last digits of their cost. A
rounding error should not decide between them: the rule of the exact solver does (of paginations
of the same cost the one that has the earlier start of the last page wins). Without the whole
units the layout of `gallery/book` changed at a page where a page with 20.8 px left and one with
1.5 px left swapped places.

The exact solver minimises what `combine` makes of the costs of the pages: the sum for pages, the
maximum for balanced columns (`ColumnCost`, `TallestColumn`, `FullestFirst`). If the number of
pages is limited, the number of the page is part of the state of the search.

**What the exact solver leaves out.** It finds what a search of the whole graph finds, but it does
not go through all of it where that is large. Both cases need a sum as the cost, and an objective that
says what a page costs at least (`Objective::without_notes`, `Objective::least_page`; an objective
that does not is searched as a whole). Only what costs *more* is left out, so the choice among
paginations of the same cost is the same, too.

- *Footnotes* (`umbruch_paginate/src/notes.rs`). A note that has not started can wait for any number
  of pages, so the notes that wait are a part of the node, and the number of nodes grows with the
  square of the length of the document. Notes take room from a page and add to its cost, so the pages
  behind a place cost at least what they cost without notes (overflow, avoided breaks, orphans and
  widows, pages), which is one number for every place in the flow. What the whole costs at most is the
  cost of any pagination, and a node is left out if the cost so far and the least cost of the rest are
  more than that. The first search lets no unstarted note wait, and most documents are done after it: a
  way that was not allowed is known to cost more than what it found. If not, a few more searches that
  leave out most of the graph (at most 2 or 8 notes that wait, or only the cheapest way to every place)
  find a better pagination, and the last one leaves out nothing but what costs more than that. So the
  first ones decide how long it takes, but not which pages are found.
  The least cost is the one without notes only if every page with notes ends where a page without
  them can. That is not known for a container that calls for notes, or that has a call anywhere in front
  of it: it is asked for shorter fragments to make room for the notes. Nor is it known where a negative
  margin makes the content shorter again behind the first place where a page can end. The least cost of
  the rest is zero there (`Kernel::candidates_without_notes`).
- *The columns of a fragment.* The nodes are taken in the order of what a way through them costs at
  least: the cost so far, and that of the columns that there have to be behind them
  (`shortest_path_by_least`). The search is over when everything that is left costs more than what it
  found. How many columns there have to be is one number for the fragment (`Kernel::least_pages`): a
  way to fill the columns uses all of them, unless it gets to the end of the content or to a forced page
  break on fewer, and then the content in front of that has to fit on them. The number decides how
  much is left out, as columns are counted before the room that is left: if it is not known that the
  first of three columns has two behind it, any end of it looks cheaper than a way that fills all three.
  The height of the content counts only as far as no column can have less of it, so margins (unless
  they are negative), paragraphs with a `looseness` and rows of tables count as nothing, and nothing
  counts from the first float beside the text on. If a fragment of three or more columns has such a
  float near its start, its search leaves out less.
  A container is asked for the fragments of every height that a page can have left, so this is most of
  the time that a document in columns takes.

The time still grows faster than the length of the document in two cases. If the text calls for more
notes than their area can take (a `max-height` that is too small), more and more of them have to wait,
and every page looks at all of them. And in a container behind a call, where the least cost of the rest is
zero, a rule that has to be broken far behind the start lets any number of notes wait in front of it,
as their delay costs less.

Planned solvers:

- **Greedy.** Take the candidate with the largest fill. Step back while it
  violates `avoid`, orphans or widows and an alternative exists. One call of
  `candidates` per page.
- **Exact.** Shortest path over (`BreakToken`, `PageKind`), memoised, with an
  `Objective`. With the tolerance of all paragraphs set to zero this is the
  current paginator with the page class handled correctly.
- **Joint.** The exact solver with a positive tolerance.
- **Pruned and evolved solvers.** Any policy over `candidates`.

`CssObjective` has the costs of the paginator as a `CssCost`: pages that do not
fit, avoided breaks, orphans and widows, and the cube of the unused height, and nothing
for the last page and for pages that end at a forced break. The unused height includes the empty
room beside the floats that reach below the text (`PageFill::room_beside`), as the height that it
has at the full width of the page: a page with a figure alone at its end is not full.

The joint solver adds line demerits and page costs, which needs an exchange
rate between the two. There is no principled value for it. It is a field of
the objective and something to tune against the metrics.

Rough size of the exact search for a book of 10^4 lines: with cuts per
(position, state) instead of per line there are perhaps 5·10^4 page starts,
each with a few hundred candidates. That is seconds, not milliseconds. The
numbers are estimates and have not been measured. Pruning the search is where
heuristics, evolved or not, have real work to do.

## Metrics

```rust
pub struct Metrics {
    pub pages: usize,
    pub avoid_violations: usize,
    pub orphan_violations: usize,
    pub widow_violations: usize,
    pub overflows: usize,
    pub hyphens_at_page_end: usize,
    pub slack: Vec<f32>,            // unused height of every page but the last
    pub line_demerits: f64,
    pub loosened_paragraphs: usize, // paragraphs not at their optimal line count
}

pub fn metrics(pages: &[PageFill]) -> Metrics;
```

The metrics are a vector. How it is turned into a score is decided by the
harness, not by the solver. A solver that could define the objective it is
judged by would make any comparison meaningless.

What makes a pagination good is the open problem of this design, more than
how to search for it. The metrics above are what can be counted; they are not
a definition of quality.

## The layout service

```rust
pub trait LayoutService {
    /// The width of the lines of a paragraph of the flow on a page.
    fn line_width(&mut self, par: ParId, page_inline: f32) -> f32;

    /// The extent of a `Box` or `Gap` on a page.
    fn extent(&mut self, node: NodeRef, page_inline: f32) -> f32;

    /// The extent of the content of a box, and what is inside it, at a width of its own.
    fn content_extent(&mut self, root: BoxRef, inline: f32) -> f64;
    fn extent_in(&mut self, root: BoxRef, node: NodeRef, inline: f32) -> f64;
    fn lines_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32) -> Rc<[ParLine]>;

    /// The ways to end a fragment of a container that starts at `from` within `available`.
    fn fragment(&mut self, container: BoxRef, from: Option<ContainerCut>, page_inline: f32,
                available: f64) -> Rc<[Fragment]>;

    /// Lays out one chosen page and writes the positions of its boxes.
    fn layout_page(&mut self, start: BreakToken, end: BreakToken, spec: PageSpec,
                   lines: &LineChoices) -> PageLayout;
}

pub struct Fragment {
    /// Where the next fragment starts, or `None` if the container ends in this one.
    pub end: Option<ContainerCut>,
    pub used: f64,
    pub end_kind: BreakKind,
    /// Rules broken inside the fragment (orphans, widows, avoid), which count against the page.
    pub orphan_violation: bool, pub widow_violation: bool, pub avoid_violation: bool,
    /// The rest of the container is only floats that found no room.
    pub floats_left: bool,
}
pub struct PageLayout { pub used: f32, pub overflow: bool }
```

The first three are cheap and cached by (node, inline size). The kernel builds
`candidates` on them. For plain block flow they are lookups and sums. There
are no width classes: the cache is keyed by the width that is asked for.

`layout_page` runs once per chosen page and produces all final positions.
Positions that depend on the height of the page or of a split box (absolutely
positioned boxes with `bottom`, percentage heights, `vh`) are right per page
without a later fix-up.

`content_extent`, `extent_in` and `lines_in` are the same questions for a subtree. They are
cached by (box, inline size) as well.

If `layout_page` reports an overflow, an estimate was wrong. The kernel
records the true extent for that range and the solver solves again from that
page on. For plain block flow this must never happen, and a test asserts it.

### How Taffy serves a part of the document

Taffy has no notion of fragmentation and no way to stop early. The service
answers through a *window* on `UmbruchTree`:

- `child_ids` yields only the children inside the window;
- the style of a box that is cut has no padding and no border at the cut edge,
  and no margin there;
- the measure function of a paragraph of the flow returns the extent of the
  lines that the paginator dictates (`LineChoices`), and does not run the line
  breaker;
- a container whose tracks are sized by its content gets its tracks pinned
  (see below).

All semantics of fragments are in this view. Taffy is used unchanged.

Subtrees that are not cut are served from Taffy's cache of each node. The
nodes on the edge of a window must not share cache entries with the same nodes
laid out whole.

### A subtree at a width

`LayoutService::content_extent(root, inline)` and its companions `extent_in` and `lines_in` answer
for the box `root` laid out on its own. `BoxRef` names a box of the flow (in the engine, the index
of its node in `UmbruchTree`).

- **What `inline` is.** The width of the *content box* of `root`. `root` is laid out as the root
  of a formatting context: its own `width`, `min-width` and `max-width` do not apply, its padding
  and border come around `inline` (so its border box is wider), and a percentage in its own
  padding refers to `inline`. Margins of `root` are not part of it, and margins of its children
  do not collapse through its edges. The content box is the width that a column has, and what the
  children of a box see, so a multi-column container asks for its content at the width of a
  column. Everything inside is laid out by the usual rules for that content width: percentages,
  `inline-block` boxes, nested boxes, tables. The height that is available is the one of the
  galleys (the height of the first page).
- **What it returns.** `content_extent` is the block size of the content box of `root`: its
  height without padding and border (for a table, from its first row to its last). `extent_in`
  is the extent of a `Box` or a `Gap` that is inside `root`, as `extent` has it on a page: the
  boxes and gaps of the flow between the start and the end of `root` have one. (A gap or an
  edge that is made from boxes around `root` has none, and asking for it is an error.) `lines_in`
  gives the lines of a paragraph inside `root` for the line width and the indent that its box
  has at that width, from a cut on, as `lines` does for a page.
- **Cache of the service.** By (box, `inline`), and for the lines by (box, paragraph, cut,
  `inline`). The same arguments give the same answers.
- **Cache of Taffy.** An entry is keyed by the known size, the available space and the size of the
  parent, and the cache of a node only knows the layout of that node: the layouts of its
  children live in the children. A layout at another width therefore leaves two kinds of
  damage, and both are handled explicitly (`subtree.rs`):
  1. *Below the box.* The caches of all nodes of the subtree are cleared in front of the layout
     (and the width that each paragraph was measured at is forgotten), so everything is
     computed from nothing at this width. Afterwards the entries of these nodes agree with the
     layouts below them, as after any layout.
  2. *Around the box.* The caches of its ancestors still say that their children are as they
     were in the last galley, while the layouts below `root` are now the ones of this width.
     A later layout of the page that gets such an entry would return the old size and keep the
     new positions. The caches of the ancestors are cleared behind the layout; their other
     children keep their entries.

  A test shows that the second kind matters: with that step left out, a page layout after a
  question differs (`the_boxes_around_a_subtree_are_laid_out_again_behind_a_question_about_it`).
  No test shows that the clearing in front is needed (the entries of the nodes below `root` are
  consistent with each other and would be found only for the same inputs); it is kept because
  the paragraphs' `measured` widths and the next point rely on every paragraph being laid out
  anew.
- **`inline-block` boxes.** The boxes of a paragraph are laid out once, for the line width of
  the first layout of the paragraph, and their widths are *added* to the inline context
  (`apply_atom_widths`). That state is not part of Taffy's cache. A question that came first
  would give every later layout the sizes of its width, and one that came later would use the
  sizes of an earlier width. Both are wrong for boxes with a percentage width or a width that
  fits their content. The inline context of a paragraph as it was before the widths were
  applied is therefore kept (`Node::atoms_before`); for the layout of a subtree the paragraph
  gets a copy of it, the boxes are sized for this width, and the lines of `lines_in` are made
  from that copy. Behind the layout the inline context, the sizes of the boxes and the lines
  that were cached for the paragraph are the ones from before. (The galleys of the pages still
  size the boxes once, for the first width; that limit is unchanged.)
- **What is not covered.** The root must be part of the flow and not an orthogonal flow.
  Out-of-flow boxes in the subtree whose containing block is outside it are not placed; no layout
  of the subtree uses them. A window is taken off the tree first, so a subtree is always a whole
  box. The galley path (`extent` and `lines` for a page) is not written with this call: the
  root of a galley is the root of the document, laid out by `compute_root_layout` with its own
  margins and the initial containing block, and the galley is not slower or different for it.
  Only the paragraph part of `lines` is shared.

### Two regimes

- **The flow**: the chain of block containers from the root in which breaks
  can occur. Taffy provides inline positions and sizes, the width of each
  paragraph, and the fixed vertical pieces. The heights of the containers of
  the flow follow from what the paginator puts on each page.
- **Monolithic subtrees**: replaced boxes, `inline-block` boxes, orthogonal
  flows, and flex and grid containers with a height. Taffy lays them out whole. Their paragraphs are broken as today. Each
  is one `Box`.

A block container of the flow with an explicit `height` is treated as
monolithic at first.

### Containers that are split

A table or a grid that is laid out for the rows of one page alone would size
its columns from those rows, and the columns would jump from page to page. A
container whose inline tracks depend on its content is therefore sized in two
steps: once whole, at the inline size of the page, to find the tracks; then
per part, with those tracks pinned in the style that the window hands to
Taffy.

Tables are grids already (`taffy_layout/table.rs`), with rows that are no
Taffy nodes. A table that is split between rows is the simplest case of
`fragment`: no parallel parts, pinned columns.

A break inside a table row, a grid row or a flex line cuts all its cells. Each cell is a
flow of its own with its own break token; the token of the row is
`InContainer` with one part per cell. The cut of each cell is a function of
the height that is available: every cell is filled as far as it fits. The
cells are not optimised jointly, and their paragraphs are rigid. Doing more
multiplies the state of the search for little gain.

## Recorded problems and the harness

For solver work without the engine, a problem is recorded:

```
umbruch --dump-pagination problem.json input.html out.pdf
```

The file holds the `Problem` and what a `RecordedService` needs to answer the
kernel: the extents of boxes and gaps for each inline size that the page table
contains, and for every paragraph the input of the line breaker (advances,
glue, penalties, hyphens, forced breaks, line height) and its line width per
inline size. `serde` is a dev-dependency today and becomes an optional
dependency behind a feature.

Recorded problems cover the flow only. Containers that are split need the real
service.

A binary in `umbruch_paginate` runs named solvers over a directory of problems
and prints the metrics and the time of each. The corpus starts with the
gallery (`gallery/book`, `gallery/report`, ...) and the documents in
`tests/documents`.

Tests:

- **Equivalence.** With one page geometry and zero tolerance, the exact solver
  with `CssObjective` chooses the breaks of the current paginator on the
  existing tests and the gallery. This is the gate for removing the old code.
- **Validity.** `realize` accepts the solution of every solver on every
  recorded problem.
- **No surprises.** `layout_page` reports no overflow on documents that are
  plain block flow.
- **Bounds.** No solver is worse than greedy and none is better than exact
  under the same objective.

For a search such as OpenEvolve, the unit that is evolved is one Rust file
with a `Solver`. The evaluator builds `umbruch_paginate`, runs the harness and
scores the metrics. The exact solver on small problems gives the reference.

## Changes to the engine

The pipeline is now:

1. Construct, find line break opportunities (unchanged).
2. Build `UmbruchTree` once. Make the flow from it.
3. Solve, with the layout service answering the kernel.
4. Apply: lay out every page through its window and write the positions. The decorations of
   boxes on more than one page are made from the parts that were written for each page. There
   is no `layout_page` function: setting the window, calling `compute_root_layout` and `Writer`
   are the steps of the loop in `TaffyBlockLayout::run`.
5. The passes after pagination are unchanged.

Removed: `taffy_layout/page_groups.rs` and `PageGroupBox`; `PageMargins::shift`,
`edges_of_page_start` and `left_right_conflicts` with its warning; `Problem::stop_at_forced`;
`Paginator` and its galley; the single-galley call of `taffy::compute_root_layout` (the galleys
that the service lays out only give extents).

Changed for a page size per page:

- `PagesCreate` takes the size of each page (and creates the empty pages);
- margin boxes and page backgrounds use the geometry of their page;
- `set_viewport` is still set once, for the plain page: viewport units are resolved when the
  style is computed.

Where the code differs from the design above:

- The kernel asks `LayoutService::lines(par, from, inline, room)` for the lines of a paragraph,
  where `room` has the floats beside it, which the kernel has placed on the page (see "Floats beside
  the text on pages" in `floats-in-paragraphs.md`). A cut is an opaque `Cut`: the
  index of a break opportunity. A paragraph item has no line
  count. `Position::InParagraph` holds the cut. The tokens of cuts are made when a page that
  ends there is first asked for.
- `PageTable` is a function from the position and the kind of a page to its geometry.
- `PageStart` has the page number. A `Solution` is a list of `PageStart`s; a number that is
  missing is an empty page that `next_page` made for a break to a left or right page.
- `PageLayout` does not exist. `fragment` does, for multi-column containers: its container is a
  `BoxRef`, it starts at a `ContainerCut` and not at a token (the service does not know tokens), it
  has the height that is left on the page as an `f64`, and it returns one fragment (see "A container
  that is split over pages"). Tables are split between rows without it.

Islands (`foreignObject`, `layout_islands`) keep one page; they use the exact solver and show
the first page.

## Order of work

1. Done. `umbruch_paginate` with tokens, the flat flow, the kernel and `CssObjective`;
   `paragraph.rs` moves there. The exact solver passes the equivalence test.
2. Done. The windowed view and the layout of a page for block flow. Pages of differing
   width work. Page groups, the shift, the guessed page class and `stop_at_forced` are removed.
   Tables are split between rows, with the columns of the table as a whole.
3. Greedy solver, recorded problems, the harness and the metrics.
4. Done. Page size per page; empty pages for `left` and `right`.
5. Cuts with state in the line breaker (done); a page that ends at any break of a paragraph (done);
   variants of a paragraph by number of lines in the breaker (done) and in the layout service
   (done); variants in the kernel and the layout, with TeX's tolerance and an exchange rate that
   follows its scales (done, opt-in with `looseness`); the harness that says whether it is better;
   a better rate from it; profiles after that.
6. `fragment` for tables between rows, with pinned columns.
7. `fragment` for grid and flex, with parallel parts. Done (see "Grids that are split" and "Contents that are beside each
   other").

Steps 1 to 3 are the base for iterating on solvers. Steps 5 to 7 are
independent of each other.

## Floats

The basic features of TeX's float placement (`[t]` and `[b]`), done for a box that is between
the blocks of a block container: `float: top` and `float: bottom` (CSS GCPM's names for them; the
other values of `float` are not supported and a document that has one keeps what it does today,
which is nothing). A float is a block that is taken out of the text. It is *called for* at the
place where it is in the text, and the paginator decides which page it is on and shows it at the
top or at the bottom of that page's content area, at the width of the page.

**The flow.** `Item::Float { node, side }` is the place where a float is called for. The extractor
(`flow.rs`) emits it for a child of a block container in the flow of the page (not in a
column, a table, a flex or grid container or a box with a height, and not in a document that
has no pages or has one page as tall as its content), and takes the box out of the children of its
parent. The float is not part of the box tree of the text any more: it has no span, no items,
and no break or gap around it. The boxes around it collapse their margins as if it were not there.
A block that has nothing but floats is an empty block of the text without them, with its padding and
its border if it has any. Pages can end in front of it and behind it, as at every block.

**The layout service.** `float_extent(box, page_inline)` is the extent of the margin box of the
float when it is laid out on its own at the width of the page (`layout_float` in `subtree.rs`,
which uses Taffy's root layout: `width` and the margins apply, and percentages refer to the width
of the page). Margins are never collapsed or discarded; they are part of what a float takes. It is
cached by the box and the width, like the other answers.

**The kernel.** A page keeps the room that its floats take (`floats_used`), and everything that
decides whether a page is full counts it. When the walk of a page comes to a `Float` item, the
float goes on the page if

- none of the floats in front of it waits (floats keep their order, as they do in TeX: a float
  never passes another one),
- the floats on the page, with this one, take at most `Problem::float_fraction` of it (0.7, as
  LaTeX's `\topfraction`; one number for both sides), and
- the text so far and the floats, with this one, fit on the page.

If it does not, it waits. The floats that wait are what the next page starts with:
`PageFill::carry` is a `FloatList` (the numbers of their items, interned like the choices of the
paragraphs), and `PageStart::carry` is the carry of the page before. It is part of the state of
a search: `Kernel::slot` has it, so the exact solver tells apart two ways to the same place that
leave other floats waiting, and everything is still exact. At the top of a page the waiting
floats are placed in order as long as they take at most that part of the page.

A float that cannot share a page with text (it takes more than the fraction), and any float that
waits when the text is at its end, get *a page of floats*: a page that has no text, which ends
where it starts (the token of its end is the one of its start, and the carry that the next page
has is shorter). `Kernel::candidates` lists such a page whenever floats wait, so the solver can also
choose it where text would fit next to the floats, which it does when that is cheaper (the room
that a page has is part of its cost, and floats count as used). The rank of a page in the search
puts the number of floats that wait in front of the kind of the page, so that the pages of floats
at one place go in one direction. The last page of the document is not the end while floats
wait: `is_final` and `next_page` know.

**The pages.** The floats of a page are laid out on their own before the page is (`mod.rs`): the
floats at the top are stacked from the top of the content area, the window of the text (which
is laid out for what is left of the page) is shown below them, and the floats at the bottom
are stacked so that the last one ends at the bottom of the content area. The text of a page is
`used - floats_used` high, and the check of the paginator against the layout compares that.

**Floats in columns.** In the content of a container with columns, `float: top` and `bottom`
make a float of the *column*: it is as wide as a column. The extractor makes an `Item::Float` in
the flow of the content, and the columns are chosen by the same kernel with the same rules: the
columns are the pages of the inner problem, a float goes in the column that has the place where
it is called for if it fits next to the text of that column, else it waits for the next column
(a column can be a page of floats), and the columns of a balanced container are chosen with the
floats in them (the room that a column has to be balanced is the text and the floats). `used` of
a column has the room of its floats, so the height of a fragment does.

Floats that wait at the end of a fragment go on in the next one, on the next page. A fragment
ends at a `ContainerCut`, and the cut has the item of the first float that waits
(`ContainerCut::waiting`); the floats that wait are the ones of the content from that item to
the cut, because floats keep their order and the ones that were placed are the first ones. The
token of the end of a fragment has it, so two ways to the same place that leave other floats
waiting are different states of the search. The number of the item says which container the floats are
the ones of, if the cut is in a container in a container. There is only one such number, so a
container that has floats for its columns is not split over the columns of another one that has some, too
(`ColumnsNode::floats_around`): it is one box there. If the content ends and floats still wait, the
container has a fragment that is made of columns of floats. Where the last column of a container
that is not split over pages has no room for a float, it is placed anyway and the column overflows,
which the cost of the solver avoids where it can.

A page that ends in a container of which only floats are left (`Fragment::floats_left`) costs as much
as one that is too full (`CssCost::overflows`): the floats belong on it, and would be there if it had
room for them. So the container ends on a page where all of it fits, if there is a way to do that, and
else its floats go on on the next page. The page is offered one fragment of this kind, the one
that is made for all of its height.

The layout of a column (`layout_columns`) lays its floats out on their own for the width of a
column; `write_columns` stacks them at the top and the bottom of the column, with the text of the
column between them.

**Footnotes in columns.** The columns are the pages of the inner problem, so the kernel fills the footnote area of a column as
it fills the one of a page: with the same order, splits and policies, and with the notes counted in the height of balanced
columns. Which kernel a note is for is a question of the layout service (`notes.rs`): the container with columns that is
the innermost one around the call owns the note, and the service reports the call to the kernel of its columns only. The page
owns the rest: the calls that are in no container with columns, the ones in a spanner, and the notes with
`float-reference: page`. For these the kernel of the page looks into the containers, as it does for the floats of the page, and
takes the room from the fragment.

- *Notes that wait.* A note that has no room in the last column of a fragment, or goes on there, is in the first columns
  of the next fragment. Its cut has the list of these notes (`ContainerCut::notes`, a number of `NoteLists`). In a
  container in a container there is one list for all of them, and the service takes the ones out of it that a container
  owns (`LayoutService::take_notes`). If the text ends before its notes do, the container has a fragment of columns of
  notes.
- *What they cost.* A fragment says what it does to its notes (`Fragment::footnotes`: splits, late starts and broken
  policies), and the page adds that to its own. So a page can end earlier in the container to keep a note whole.
- *Columns that take everything.* The last column of a container that is not split has all of the notes that are left,
  and overflows if it has to. `max-height` cannot hold there, which counts as a broken policy.
- *Where the bottom is.* In a container that goes on on the next page it is the bottom of the page. In the last fragment,
  and in every line of columns in front of a spanner, it is the bottom of the balanced columns, and what follows the container
  is below the notes.
- *The area.* It has the style of `@footnote` in the `@page` rules without a selector: the columns of a container are chosen
  before it is known which pages they are on. It is as wide as a column, and `max-height` in percent refers to
  the height of the page.

css-gcpm-3 only has the footnote area of the page, and leaves other ones for later. Two-column LaTeX (`\twocolumn`) has the
notes in the columns, as here, and the `multicol` package has them under all columns.

**Floats for the page, in columns.** `float-reference: page` on a float that is called for in
the content of a container that is split over pages makes it a float of the page: it is as wide
as the page and it takes room from the container on the page that it is placed on, like a
`figure*` in LaTeX. The extractor takes the float out of the flow of the content and keeps it with
the item that it is called for in front of (`Inner::hoisted`); the layout service gives the
kernel those floats (`LayoutService::container_floats`). When the kernel walks a fragment of the
container on a page, it adds the floats that the fragment calls for (the ones whose items are in
the part of the content that the fragment has) to the floats that wait for the next page. A float
that is called for in a container is never placed on the page that it is called for on, as in
LaTeX: there is no way to know how much room the fragment needs without the float and with it at
the same time, and the next page gets it at the top, where it takes room from the fragment that
continues the container (what the fragment has is what the page has, less the floats on it, which
the kernel subtracts before it asks for the fragment). In a container that is split over the columns of
another one the same is true as long as that one is split over pages. Where the container is not split
over pages (it has a height, it is in a cell or an item, or the document has no pages)
the value is ignored and the float is one of the column.


**Divergences from TeX.** What is not done, and what is different.

- No `[h]` (here), no `[p]` as a placement (the pages of floats are the way that LaTeX's
  `p` floats are made, but a float does not ask for them), no `!`, and no `\floatpagefraction`.
- Floats are placed greedily in the walk of a page, like in TeX's page builder, but the *pages*
  are chosen by the solver, which can break in front of the place where a float is called for
  so that the float is on the next page. LaTeX never does that, and the result can be a better
  page.
- One fraction for the top and the bottom (LaTeX has `\topfraction` and `\bottomfraction`), and
  none for the least text of a page (`\textfraction`): the text only has to fit.
- The floats of a page of floats are stacked from its top; LaTeX centres them with stretchable
  glue between them. The gap between a float and the text is the margin of the float.
- A float is laid out at the width of the page, whatever box it is in the text. Its
  `inline-block` boxes are sized for the first page width that it was laid out for, like the ones of
  every other box.
- A float that is taller than a page overflows it, and the part below the page is not printed
  (the program says so), like any other box that does not fit.
- A float in a paragraph (an inline box) is not a float, and a float of the page that is called
  for in a container with columns waits for the next page, even where it would fit on the page that
  it is called for on.
- Floats are placed in columns with the part of a column that floats may take (0.7), the same
  as for pages.
- The order of the floats in the structure tree is the order of reading of the page: the floats
  at the top, the text, the floats at the bottom.

## Multi-column layout

Status: steps 1 to 3 of "Order of work" below are implemented: a container with `column-count` or
`column-width` whose content is block flow or one paragraph has balanced columns, rules and breaks
between columns, and one that is taller than the rest of its page is split over pages: the columns
of a page are filled in turn, and the last fragment is balanced (`column-fill`). `column-span: all`
is done (step 4): the spanners of a container whose height is the one of its content make it a
block of rows of columns and spanners, which is split over pages (step 4b); a container with spanners
and a height is laid out as a whole, and not split (step 4a). See "A container that is split over
pages" for what else is not.

A column is a fragmentainer like a page: a box with an inline size and a block size that content
is cut into. The kernel, the solvers, the break tokens and the re-breaking of paragraphs carry
over. What does not carry over is that a multi-column container sits in the middle of the flow of
a page. It is a fragmentation context inside another one, and that is what this section is about.

### One kind of fragmentation container

A page and a column are the same thing for all of the code that cuts content, and so is a column in a
column. A `Fragmentainer` (`taffy_layout/fragmentainer.rs`) is a window on a flow, the height that its content
was chosen for, the ways its paragraphs are broken, and its *parts*: what it has of every container that it
starts, ends or goes on in. The part of a container with columns is a plan, whose columns are `Fragmentainer`s again, and so
is the part of each cell of a table row and of each item of a grid or a flex container. So a page is a
tree of fragmentainers, and the layout (`UmbruchTree::enter`) and the `Writer` go down in it without
asking which level they are at.

- *The flow.* The content of a container with columns is made into a flow by the rules that the flow of the
  document is made by: tables are split between their rows and repeat their header and footer rows
  (`Inner::repeats`), and rows, grids, flex containers and containers with columns are
  `Item::Container`s in it. The only differences are the level of the breaks that count
  (`BreakLevel`) and that a column always has a limited height, while a document can have one endless page
  (`Extractor::fragmented`).
- *The kernel.* The columns of a fragment are chosen by a kernel for the flow of the container, which asks
  the layout service for the fragments of the containers in it, for which another kernel is run, and
  so on. A page asks for the fragments of its containers only.
- *Cuts.* A `ContainerCut` has the number of one item (and the cut in it, if it is a paragraph or
  a row). The items of a container and of the containers in it are numbered through (`Numbering`): behind a
  container come its own items, and then the item behind it. So the number says in which containers
  the cut is, a cut is as small for ten levels as for one, and the order of the numbers is the order of
  the document, which the exact solver needs.
- *Heights.* Balancing looks for the least height by bisection where a container or a float is in the columns (`plan_columns`):
  the content of the columns depends on their height then, because a container ends where a column is full
  and not at a break that is known before, and a float goes to the next column if there is no room for it.
- *How often is asked.* A container is asked about for every place that the column in front of it can start at,
  because each leaves another height, and each question makes the container ask about the ones in it. So the
  number of questions grows by about the lines of a column with every level (a document of 9 pages with
  containers three deep took 12 s). Two things keep it low. A container that is in another one or has some in it fills
  its columns in turn, each as full as it can be without breaking a rule (`fill_in_turn`): one walk for each column.
  Only if that breaks a rule, the exact solver chooses the columns. And an answer is good for more than one
  room (`TreeService::known`): columns that were filled in turn are the same in every room between
  their height and the one that was asked about, and balanced columns that have all of the content are the same in
  every room that they fit in. The second is true for every container, and also saves most of the fragments that
  are looked for to end a page earlier (`earlier_fragments`), which are the same one if the container ends on the page.
  A container that has floats, or tables that repeat rows, depends on the height in other ways and is always asked.
- *What is small.* A table row, or a line of a grid or a flex container, is only cut if it is taller than half a page. In columns it is half of
  about the height that they have (`TreeService::subtree`). It has to be the same for all the
  columns of a container: a cut has to mean the same in the column that ends there and in the next one.

What only pages have: `float-reference: page` (floats and footnotes), page names, sizes and margins, and breaks to the
left or the right page. The first are looked for at every depth (`floats_of_page` and
`container_footnote_calls`). What only columns have: balancing, the gaps and rules, and spanners.

### Contents that are beside each other

(Issue 424 has the plan. The kernel has the lanes in `umbruch_paginate/src/lanes.rs`. In `src/layout/taffy_layout`, `lanes.rs` has what all
of them share, `rows.rs` the rows of tables, and `lines.rs` the items of grids and flex containers.)

The cells of a table row, the items of a grid row and the ones of a flex line are parallel fragmentation flows
(css-break-3, 2.1): each is broken on its own. In the crate they are the *lanes* of a *row*. A lane is a container with one
column, so what is in it can be split like anything else, and the layout service knows its fragments. A row is a container
without a flow of its own. It is one item in the numbers of what it is in.

- *A fragment* (`fill_row`). Every lane fills the room of the page from its own cut. The fragment is as high as the
  highest of them, and the row ends when all of them have. A rule that one lane breaks (orphans, widows, `avoid`) is broken
  by the row. A forced break ends its lane on the page and no other one, so the row ends at a forced break if one of its lanes does,
  and the room that the page has left does not count then.
- *Lanes that wait.* If the next thing in a lane has no room, and would have on a page that has nothing else (`Room::fresh`),
  the lane waits for that page, as at a break that should be avoided. The pages then have the choice to start the row on
  the next page. A box that is higher than that does not wait: it would be too high there, too. If nothing fits in any
  lane, none waits.
- *The cut.* A row needs a cut for every lane. `CutLists` numbers the lists of these cuts, and the `ContainerCut` of the row has
  the number (`lanes`), so it is still a few numbers that are copied and compared, however deep the row is. A
  lane that has a row in it has a cut with a list of its own.
- *The order.* The exact solver takes the places in the order of a rank that every page has to increase. Lists of cuts have no
  order, as one lane can be further and another less far. The rank is how many places to break at the lanes have passed, added
  up (`Places`), which every page increases. It is the `cut` of the `ContainerCut`. Lists with the same number are different
  places, and no page leads from one to the other. A float counts when it is placed, as a page can have nothing else.
- *Ways to end a page.* A fragment that ends earlier (see "Fragments of a container that end earlier") is a list of cuts
  more. If every page of a row had some, the lists would multiply, as the lanes drift apart by a line or two:
  a row with 8 lanes on 8 pages had 23558 of them in a simulation, and one with one lane 150. So only the page
  that a row starts on should have them. The number of lists on a page then does not grow from page to page, whatever the number
  of lanes (99 for 8 lanes and 50 for one).

In the engine (`rows.rs`), for the cells of table rows:

- *Which rows.* Which rows are split together is known when the flow is made (`Node::rows`, of the first of them): the ones that cells span, or one
  that no cell spans into or out of. Whether they are ever cut depends on their height and the page, and the service says so when it is asked
  (`kept_whole`, and a fragment that has all of the row if it fits).
- *Several rows.* `fill_row` fills the page with the lanes that start at the same height: the ones that go on from the page in front, and then the ones of each
  row that is cut or that has cells which span more rows. The rows between them are on the page as they are in the layout of the table. The cut has the number of
  the row that goes on, how far the cells that are in this row have come, and how far its strut has. Everything in the rows in front of it has ended.
  The rank counts the places in the cells and in the struts that have ended, and one for each row, as a row can have no cell of its own.
- *Ways to end a page.* The page can end in front of every row that it has. To offer all of these fragments would multiply the lists of cuts from page to page, as
  above. So the page that the rows start on, and the one that they end on, are offered up to 12 of them, the ones that fill it best, and
  every other page the last one, and one more if that one breaks a rule. If a cell that spans the rows fills the page, the page is as full wherever it ends between
  them, and only the last of these places is offered.
- *What is measured.* The columns of the table, and so the width of each lane, come from the layout of the whole table for the width of the page.
  The columns have to be the same whatever was laid out before, or the page breaks the lines for another width than the paginator did. So
  the narrowest and the widest that a paragraph with `inline-block` boxes can be are measured as if it had no layout yet
  (`UmbruchTree::probe_again`), and the tracks of a table are the ones of its style at the start of every layout (`reset_column_tracks`).
- *The edges.* What is above the content of a cell (its border and padding) is on the page that the row starts on, and what is below on the one
  that it ends on. The margin behind the last box of a cell is in the cell as far as there is room for it.
- *Behind the row.* The room of a fragment is without the footer rows that are repeated behind it (`Kernel::footer_room`). If the rest of a row
  has room and the edge of the table below it has none, the page is offered a fragment with less room, too (`Kernel::tail`).

For the items of grids and flex containers `lines.rs` does what `fill_row` does for a row. They need more than it can say: an item starts
lower than others, spans lines, or waits for the lines above it.

- *Layouts of the parts.* What a page has of a lane is laid out in the tree, and the tree gets the layouts back that it had
  (`UmbruchTree::put_back`). Taffy forgets only the boxes around the ones that were different, so a long table in an item is not
  laid out again for every page.
- *Heights of boxes with floats beside their text.* The container asks for the height of an item, or a table for the one of a
  cell, before it lays it out, and which lines are narrower is only known from a layout. So the question is answered by a layout
  (`UmbruchTree::measure_node`). It moves the boxes in the item, and a layout that the cache has of a box around them is not
  used after that (`Node::laid_out_in`).
- *What the page changes.* A box that is cut, or has other margins on the page, is laid out differently than as a whole. Taffy asks
  for the heights in a flex container or a grid several times, and each time for the ones in the containers in it, so that the work would
  multiply with every level. These boxes have a cache that lasts as long as the window (`Node::window_cache`).
- *Heights that are not known yet.* A row of a table is a track between its `height` and what its cells need, and Taffy only makes it higher than
  the first if there is room. So a lane is laid out without a height to fit in.

The kernel asks for the floats of the page that are called for in a container by the numbers of its items
(`ContainerFloat::anchor`), and a row is one item, so all the floats of the page in a row would be called for by its first
fragment. They are blocks in their cells and items for now.

### What carries over

- A column is a `PageSpec`. Its inline size is `(width of the container - gaps) / N`, which does
  not depend on heights, so extents keyed by inline size work as they are.
- Orphans, widows, `avoid` breaks, and the re-breaking of a paragraph at the width of the column
  it continues in, work per column as they do per page.
- A box that is split over columns gets its parts as decoration fragments, as over pages. A
  fragment has an x position, so only its page index needs a column as well.

### What does not carry over

**Nested kernels.** A container with columns is one item (`Item::Container`, or `Item::Box` if it
is not split) in the flow of its page, with a fragment on every page that is found by an inner
kernel run: a `Problem` whose pages are the N columns, as wide as a column, over the flow of the
content from the place where the fragment starts. (The `fragment` call that steps 6 and 7 add for
tables, grid and flex is the same thing for a container that is split, and it was built for the
containers with columns first: see "A container that is split over pages".)

**Balancing is a min-max problem.** With `column-fill: balance` (the default) a container with an
`auto` height is as short as it can be while its content still fits in N columns. The exact solver
adds up the costs of the pages by default. `Objective::combine` is the operator for this (the
sum for `CssObjective`, so everything else is as before). Balancing takes the maximum, in two
exact steps (`balance`, with the objectives `TallestColumn` and `FullestFirst`):

1. The maximum of the heights of the columns is minimised. The height of a column is its content
   plus the rules that it breaks: a column that does not fit is worse than a last column that has forced breaks in
   it (which it only has if there are more of them than columns), which is worse than any column that ends where a
   break is to be avoided, which is worse than any with orphans or widows, which is worse than any
   height (`ColumnCost`, compared field by field, in the order that `CssCost` has). So a column is
   only as tall as it takes to keep the rules, if that is possible.
2. Among the paginations in which no column is taller than the least maximum, the sum of the
   heights of the columns, each weighted by its number plus one, is minimised. With the same
   tallest column the first columns are therefore the fullest, as in browsers: five boxes in two
   columns are three and two, not two and three. It is a sum, so the exact solver finds it by the
   prefix of a pagination; the maximum of the first step is too, since the maximum of the first
   columns and the next one is the maximum of both. A tie that is left is decided by the exact
   solver (the earlier start of the last column wins), so the result is the same every time.

The variance of the heights was not used: it is not a sum of the costs of the columns, and with
equal tallest columns it would prefer the last columns to be as full as the first, where browsers
fill the first ones.

A problem that has a limit of N pages needs the number of the page as part of the state of the
exact solver (the pages that are left depend on it), so the states are (place, kind, number), and
the number is 0 if there is no limit. The last column takes the rest of the content, whatever
breaks it has.

**The service answers for a subtree at a width.** `LayoutService::extent` reads from a galley: the
whole document laid out at one page width. The content of a container needs its extent at the
width of a column, which is not the width of any of its ancestors. `content_extent`, `extent_in`
and `lines_in` do that (see "A subtree at a width"): the box is laid out alone with a definite
content width, on the tree without a window, and the cache of Taffy is protected around it. The
inner problem asks them through the container as the root, which is laid out as a plain block (its
own columns do not apply in these calls).

**Break levels.** `BreakKind` tells forced from avoid, and `BreakLevel` (`Page` or `Column`) says
what is broken. `break-before`, `break-after` and `break-inside` take `column` (a forced break
between columns) and `avoid-column`; `avoid-page` and `avoid-column` avoid breaks of their own
level only, and `avoid` avoids both. The flow of a page has the level `Page` and the flow of the
content of a container has the level `Column`. A break item has the level of the value that
decides it (a forced value of the level of the flow, else an avoid value of it, else a forced or
avoid value of the other level, which is no break there, else none). Only a break of the level of
the problem is a break in it, with one exception: a forced break of level `Page` in a container with
columns is a column break, too, and it ends the fragment of the container on its page (it is a
break to the left or the right page if it asks for one). A change of the page name between two
children of a container is not a break. A
`break-inside` of a box (the container itself too) is an `avoid` for the breaks inside it of its
level; the `break-inside` of the boxes around a container does not reach the columns, which are
another fragmentation context. The breaks do not propagate out of a container: the `break-before`
of its first child is a break between columns of it, not before the container.

**A layout mode in `UmbruchTree`.** Taffy has no multi-column layout. A container with columns is a
leaf for Taffy, like a paragraph: `compute_cached_layout` calls `compute_columns_layout`, which
asks the plan for a height and returns the size that `compute_leaf_layout` makes of it, with the
width, padding, border, `min-` and `max-` sizes and `height` of the box as for any block. The
columns are then laid out by umbruch, as a table is turned into a grid: for every column of the plan
the window is set to the part of the content that is in the column (the box of the container
is a window root: `Window::scope`), the container is laid out as a block of the width of the
column with no padding, border and margin, and the layouts of the boxes that Taffy has just laid
out in the window (`Snap`: layout, measured line width, shift of a cell) are copied for the
column. The `Writer` then writes the boxes of a column with the layouts of that column (an
overlay on the layouts of the nodes) and with its x offset (`column index * (width + gap)`,
mirrored for `direction: rtl`). The lines of a paragraph that is cut between two columns are
entities of their own, as over pages; the `Position` of a box that is cut is the one of its first
part and the other parts are fragments (see below).

The nodes of a container with columns do not use the cache of Taffy, because the layout of the
columns is a side effect that a cached layout would skip. The boxes around a container are
laid out again whenever it is, and a box with a cached layout has the columns of the layout that
the cache is of: the columns are laid out whenever the container is asked for its final layout,
not only in the page layouts, so the two always agree. The layouts that the plan asks for the
content at the width of a column take the window off the tree and put it back (`save_window`,
`restore_window`), because they happen in the middle of the layout of the page.

**`column-span: all`.** A spanner splits the content of the container into lines of columns,
which are balanced each on their own, with the spanners between them. What is done (step 4a):

- *Which boxes span.* An in-flow block-level box with `column-span: all` in the content of a
  container (not floated, not of a vertical flow) whose boxes in between are all blocks that are
  split between their kids, without `overflow` other than `visible` or `clip` and without a
  `transform` (`Extractor::passes_spanners`). `filter`, which also stops a spanner,
  is not supported, and `contain` only says how a box is split, so they do not stop it. A box that is a flow of its own (one with a `height`, a table,
  a flex or grid container, a container with columns) keeps the boxes with
  `column-span: all` in it as they are.
- *The flow.* A forced column break stands in the place of the spanner in the content of the
  container (`Inner::spanners`), and the spanner has the break as its span, so no column has it.
  The box behind it in its parent keeps its own top margin, as behind a forced break (the gap
  is `MarginTop` to `Top`), which is what browsers do: it does not collapse with the bottom
  margin of the spanner. A box with the spanner in it is cut by the break, so it has a part in the
  line in front of the spanner (an empty one if the spanner is its first kid, with its top
  margin, border and padding) and one in the line behind it.
- *The plan* (`choose`). Every line (the items between two breaks of spanners) is a problem of its
  own, balanced like the whole content of a container without spanners, and the positions of
  the problem are moved to the content. A spanner is laid out on its own for the width of the
  content box of the container (`layout_spanner`: like a float, except that a replaced box keeps
  its own width). The lines and the spanners are stacked: the margins of two spanners with no
  line between them collapse, and nothing else collapses. With a `height`, the last line has
  what is left of it. The plan has the lines (`ColumnRow`) and the places of the spanners.
- *Writing.* The columns are written at the top of their line, the spanners between the lines
  with the layouts of their boxes (a snapshot, like the columns), and the rules are drawn per
  line, as high as the line.
- *Pages.* A container with spanners that is laid out like this is `Kind::Whole` in the flow of
  its page: it is not split. One that is taller than a page overflows it, and what is below the
  page is not printed (the log says so). This is left for the containers that step 4b does not
  take, the ones with a height (`height`, `max-height`, `min-height`, `aspect-ratio`): the height would have
  to be the one of all the rows together. A container that is split over pages (`Kind::Container`) and still has a
  spanner, one that step 4b could not take out of it (in a box with a `min-height`, which is not
  cut), has its spanners laid out in its columns, as the rest of its content (the log says so):
  it is better to lose the spanning than the content below the page.

**Spanners over pages (step 4b).** A container whose height is the one of its content is made into
boxes that are split already, when the box tree is built (`construct::wrap_column_rows`). The
blocks between the container and a spanner are cut around it first
(`construct::cut_around_spanners`), so that the spanners are kids of the container; then every
run of kids between two spanners goes into an
anonymous box that has the columns of the container (count, width, gap, rule and `column-fill`)
and nothing else of it, the rows of columns. The container loses its columns and becomes a block
of the rows and the spanners, which starts a formatting context of its own (`Box::columns_in_rows`,
which is `contain: paint` for Taffy): the margins of its kids do not collapse with its own, as
they did not with the columns. Then nothing is new:

- A row is a container with columns. In the flow of a page it is split over pages, its columns are
  filled in turn on every page but the last, and the last fragment is balanced, which is the
  balancing of the content in front of a spanner (and behind the last one, as `column-fill`
  says). In another container it is split over the columns of that in the same way.
- A spanner is a block of the container: it is split over pages like any block, at its own breaks,
  and its margins collapse with the ones of the spanner next to it. A row has no margins, so the
  margins of a spanner stay in front of the row behind it, and the margin of the first kid of a
  row is kept at the top of its first column, as in any container with columns.
- The border, the padding and the background of the container are the ones of a block that is
  split over pages; a box with spanners that is in the content of another container with columns
  stops the spanners of the other one (`Extractor::passes_spanners`).
- A rule is drawn in every row, as high as its columns, as step 4a does.

*Cutting the blocks around a spanner.* A block that a spanner is in (one that spans through it: a
block or list item in the flow without a height, `overflow` or `transform`, the same as
`Extractor::passes_spanners`) keeps the kids in front of the spanner, and every run of kids behind
one goes into a part of the block: an anonymous box with its style. These are the fragments of the
block that the specification has: a block is split around a spanner, with an empty part in
front of it if the spanner is its first kid, and behind it if it is its last. The edges are where
the block starts and ends: the first part has the top padding, border, radii and margin and
`break-before`, the last one the ones at the bottom and `break-after`, and the parts in between
have none. What a box has once is the first part's: the marker of a list item (the other parts
are blocks), counters, `string-set` and bookmarks. The structure tree of a tagged PDF and the
counters are made from the document, which is not cut, so the block is one element there, and a
link to it goes to its first part. A block in a block is cut first, from the inside out.

What is not the same as one box cut in parts: a background image or a gradient starts again in
every part (it is not sliced, as `box-decoration-break: slice` has it), a box shadow is drawn
around every part, and the parts behind a spanner are the containing blocks of the boxes in them
that are positioned. A block with a `min-height` is not cut (which part would have it?): its
spanner is not taken out of it (see *Pages* above).

### The inner problem

For a container whose content box is `W` wide, `count` columns of the width `(W - (count - 1) *
gap) / count` are made like this (`column_geometry`):

- `column-count` only: `count` columns. `column-width` only: `count = max(1, floor((W + gap) /
  (width + gap)))`. Both: the least of the two.
- `column-gap: normal` is `1em` of the container (a grid and flex container have 0), a percentage
  is of `W`.

The content is the flow of the container, extracted once after the tree is built
(`Extractor::emit_columns`): the children of a block container, or one paragraph item if the
container has inline content (the container is the paragraph; its own padding and border are
outside of the columns). The flow has no top and bottom edge boxes. The margin of the first child
is in the flow (a gap that a first column keeps), and the one of the last is not (the trailing gap
of a column is discarded). Page names do not change columns.

- **Auto height.** The container is as high as its tallest column, which is what balancing finds.
  The problem has the columns as its pages with a block size that is only a bound for the search,
  so that the walk over the content for the next break stops: `1.15 * content / count` at first,
  where the content is the extent of the whole content at the width of a column. If the result
  breaks a rule, or the content did not fit, and the bound is lower than the content, the bound is
  raised (by 1.6) and the balancing is done again. A result that keeps all the rules within the bound
  is the least one: a pagination that is better has columns that are not taller than it, and the
  solver saw all of those.
- **Definite height.** The block size of the columns is the content height of the container. The
  columns are balanced within it as far as it allows, and the container keeps its height. If the
  content does not fit in N columns of that height, every column but the last is as full as it
  can be (the balancing finds the one with the least tallest column, which is the first columns
  that are full), and the last column takes the rest and overflows below the container.
- **`column-fill: auto`** is not balanced: the columns are filled in turn, where the height is
  constrained. For a container that is split that is the page (see "A container that is split
  over pages"); for one that is laid out as a whole it is its `height` (`CssObjective` over the
  same problem, with the height as the size of the columns, in `choose_line`). Without a height,
  and in the lines in front of spanners, the columns are balanced all the same.
  `column-fill: balance-all` is parsed; it differs from `balance` only for a fragment that ends
  at a forced page break.
- **`min-height`** does not change the columns: the container is that high, and the columns are as high as the content needs.
  With a **`max-height`** the columns are no higher than that, and what does not fit is where it is in a container with a `height`.

For a container that is not split (its content fits on the page) this reduces to `extent`: the
balanced height of the container, computed once for a width and a height. The plans are cached
for the content width and the definite height; a document is laid out for as many widths as it
has page widths.

The columns that have content are the ones of the plan. A rule is painted between two columns of
the plan, so a gap next to an empty column has none.

### Fragments, rules and painting

A box that is cut between columns is written as a box that is cut between pages (`open_start` and
`open_end` of the window of the column): the first part sets the `Position`, and every part is a
`DecorationFragment` with its own position and the decoration of the cut (no border, padding or
rounded corners at the cut). The part that goes on in the next column reaches the bottom of the
columns, as the one on a page reaches the bottom of the page.

A rule is a filled rectangle of the width `column-rule-width`, centered in the gap, as tall as the
content box of the container, in the colour of `column-rule-color` (`currentcolor` is the text
colour). It is an entity of its own with a `Position` and a `Decoration` (`ColumnRule`), so it is
in the display list and in `--dump-layout` `paint.rects` like any other filled rectangle. Every
visible `column-rule-style` is painted as a solid line. The rules belong to the container; where
the container is split over pages every fragment has the rules of its columns, as tall as the columns
of the fragment, because the rules are made from the columns that are written. A column rule is
only drawn between two columns that both have content, and fragmentation splits a multi-column
container into several lines of columns, each with its own gaps and rules (CSS Multi-column Layout
Level 1, sections 3 and 4).

The text of a paragraph that runs over two columns is one `Paragraph` of the display list with
a new line from one line to the next: the new line says where the next line is when it is not
directly below (at the top of the next column) and moves the text to it.

### A container that is split over pages

Steps 3a, 3b and 3c. A multi-column container is split over pages if it is an item of the flow of a
page (`Item::Container`, made by `Extractor::emit`): it has no spanners if it has a height of its own, the document has pages that have a size
(not `--crop`), and it is not inside of a flex or grid container, a
table cell or an `inline-block`. In the content of another container with columns it is an item of the flow of
that, and everything here is true for the columns of that instead of the pages. Every other container with
columns is one `Item::Box`, as before.

**The item and the tokens.** The item stands for the whole border box of the container. The padding
and the border at the top are part of its first fragment, and the ones at the bottom of its last;
the margins around the container are gaps of the flow, as around any block. A page can end inside
the item, at `Position::InContainer { item, cut }`, and the next page starts there. A `ContainerCut`
is a place in the flow of the content of the container: in front of one of its items, or a cut in a
paragraph item of it, and its numbers are in the order of the content, so that the exact solver can
order the places of the outer flow and of the container together (see "One kind of fragmentation container" for
the containers in it). Tokens stay opaque: the kernel
makes one for every end that the layout service answers with.

**The question.** `Kernel::candidates` walks the items of a page. At a container it asks the
service `fragment(container, from, scope, room)` for the fragment that starts at the
cut it was given (`None` at the start of the container) and has `available`: what is left of the
page after the content and the gaps in front of the container. The service answers with one
`Fragment`. If it has an `end` the page can end there, and nothing else is on the page (the
fills are listed at that token and the walk stops). If it has none the container ends in the
fragment: the walk goes on behind it, with the extent of the fragment added. `used` is the whole
extent: the columns, and the padding and border at the top and at the bottom where they are part of
the fragment. A fragment taller than what is available gets the rule of every unbreakable item: the
page may end behind it if nothing else is on it, and the page is an overflow. The rules that a
fragment breaks inside (orphans and widows in a column, a break that should be avoided in a column
that is not the last) are flags of the fragment; they count against the page like orphans and
widows at the end of a page. `break-inside: avoid` on the container or on a box around it makes
the end of a fragment inside it an `avoid` break. The page that a fragment is on is given to the
layout of the page by `Kernel::fragments(start, end)`: the same walk, which records for every
container what it asked and what it was answered. This is what a page needs to find the plan of
the fragment again, so that the layout of the page and the choice of the pages cannot disagree
(the numbers are the ones the kernel asked with, and the same arguments give the same answer).

**The inner problem of a fragment.** `umbruch_paginate::plan_columns` makes the answer; it is in
the crate so that the kernel tests can run it, and the engine only gives it the extents and lines
of the content at the width of a column (`InColumns`, as for a container that is not split).

1. The columns that are as full as they can be. The problem has the N columns as its pages, as
   high as what is available (minus the padding and border at the top), over the items of the
   content, starting at the cut (`Problem::starting_at`). It is the problem of a fragment
   (`Problem::as_fragment`): it has exactly N pages, or fewer if the content ends first, and its
   last page is not the one that takes the rest, so that it may end at any of its breaks. A forced
   page break in the content is a column break and the end of the fragment. The exact solver with
   `CssObjective` chooses the columns, so `avoid`, orphans and widows are kept as far as possible
   and every column but the last is as full as it can be. The solver is made for a limited
   problem: the states are the places where a column starts and the number of the column, and
   the solution has one entry more than it has pages, the place where the last one ends
   (`Solution::fragment_end`, `Kernel::is_final`).
   The lines that the next fragment starts with are counted at the end of the last column: a
   cut in a paragraph that leaves fewer lines than `widows` is a widow violation of that column.
2. If the content ends within the N columns, this is the last fragment. The columns are balanced
   (`balance`) with `balance` and `balance-all`, within what is available minus the padding and
   border at the bottom, and not with `auto`, where they are the columns of step 1. If the padding
   at the bottom leaves too little room for the content, the fragment does not end the container
   (the columns of step 1 are made for the room that there is without it).
   If the content ends within the columns and floats still wait, the solution of step 1 has more
   columns than the fragment, because a problem only ends when no float waits. The ones that are too
   many are left out, and their floats go on in the next fragment. With `balance` and
   `balance-all` the columns are balanced with all of the floats first, and if none of them
   overflows, this is the last fragment after all.
3. If the fragment ends at a forced page break, it is balanced with `balance-all` only, over the
   items in front of the break. The balanced columns have all the floats that are called for there. If
   there is no room for the ones that wait at the break, the columns of step 1 stay, and the floats
   go on in the next fragment. (A fragment that starts behind the break and only has such floats
   ends where it starts, so the break is not its end.)
4. The fragment is as tall as its tallest column. One that is not the last is painted down to the
   bottom of the page, and so are its columns with the boxes in them that go on: every box that goes on fills
   its page. The fragment that starts a container in the middle of a page has what is
   left of the page, the others the height of the page.

The answer is cached by the arguments, and so is the plan (`TreeService::plan_of`), which has the
fragmentainers of the columns. The outer solver is given one way to end a fragment for every start and
every height: it chooses where the pages before and after the container start and end, and not where
a fragment ends among the possibilities of its columns. That is a restriction (see below).

**Windows.** The window of a page is the one of every page: the items of the flow from the start to the
end, and the container is the box that holds a fragment. The page ends inside the item, and its
span says nothing about that, so the window knows the containers that it starts and ends in
(`Window::start_container` and `end_container`): the box is cut there (no padding, border or margin
at the cut, no minimum height, and it has a fragment of its own for the decoration), as a box with
items on both sides of the window is. In the layout of the page the container is a leaf for Taffy, as
high as the plan found for it (`Fragmentainer::parts`, made from `Kernel::fragments` for the
page). Its columns are laid out one after the other, every one through a window of its own that
replaces the one of the page while it is set (`save_window` and `restore_window`), and written with
the layouts of that column. The windows are therefore nested: the one of the page, and the ones of
the columns of the fragments on it. In a layout that is not of a page (the galleys of the layout
service, which only give extents) the container is as high as nothing and its columns are not
laid out: it is not balanced for its whole content there. This is what makes a container of
thousands of lines cheap: the pagination with the balancing of 3,993 lines in one container took
0.22 s, and the pagination of the same lines split over 50 pages 0.014 s (release build).

**Decisions where this document was open.**

- *Rules* are drawn in every fragment, between the columns that have content on it, as tall as the
  columns of the fragment. The specification says that a multi-column container has lines of columns
  (one for every fragment), that rules are drawn between two columns that both have content, and
  that their length is the height of the column.
- *`column-fill: auto`* fills the columns in turn up to what is available on the page, whether the
  container is split or not: a container that fits is as high as its tallest column, and may have
  its content in the first column only. (This changes the layout of a container with `column-fill:
  auto` that was balanced before.) With a `height` or a `max-height` it fills them up to there.
- *`column-fill: balance-all`* is parsed and implemented: it balances the fragments that are not
  full, which are the last one and the ones that end at a forced page break. A fragment that has
  filled its columns is balanced already.
- *A forced page break* in a container ends the fragment; the break is to the left or the right
  page if it asks for one, and then the margins at the start of the next fragment are kept. A
  change of the page name between two children does not end it.
- *The height of a fragment* is its tallest column. A box that is cut fills the fragmentainer that it is cut
  in (css-break-4, 5.3): the page or, where a balanced container ends, the height that its columns were balanced for
  (`ColumnRow::cut`), which can be less than the one of the container.
- *What sticks out of a box in a column* counts for the balancing: the columns are only so low that it has room, if they can be
  high enough.
- *A height* on a container is the one of its parts together (see "Boxes that have a height"). The columns of a page are as high as the part of
  it there, and the ones that do not fit are on the next page (multicol 8.2).
- *A different page width* is found per fragment, as the specification has it (multicol 3.4): a page
  of another width has columns of its own count and width, because the service asks for the width
  of the content box of the container on that page. What the fragments of two pages have in common
  is the flow of the content.

**Restrictions.**

- A container inside of an `inline-block` box or an
  absolutely positioned box, and a container in a document that is cropped (`--crop`, where
  every box has a page of its own), is not split. A container in a `foreignObject` is split over
  the pages of the island, and only the first is shown, as for any other content.
- A box in a column that is taller than a page, and cannot be split, overflows the page, and what is
  below the page is not printed (a warning says so).
- The outer solver has one way to end a fragment for every start and every available height, the
  one that the inner exact solver finds best for the columns. It cannot make a fragment end earlier
  or later than that to improve the pages around the container, except by moving the start of the
  container. The rules that a fragment breaks inside count against it, so a container that can
  only start on a page with a widow moves to the next page.
- The lines that are counted against `widows` at the end of a fragment are the ones that the
  paragraph has from the cut at the width of the same column. If the next page has another width,
  the lines are broken again there and there may be another number of them.
- The size of the `inline-block` boxes in a paragraph is the one of the first width, as everywhere.
- A container with `column-span: all` boxes in its content is split over pages if it has no height
  of its own (step 4b), as other containers are. A spanner that cannot be taken out of the boxes
  around it (one with a `min-height`) is laid out in a column there.

**Divergences from the specifications.** The height of a fragment that ends at a forced break or at the end of the content with
`column-fill: auto` is the tallest column: the specification only gives an example for a
container with a height. The specification does not say how the content is divided between the
columns when a rule cannot be kept; the choice is the one of the exact solver with the costs of
`CssObjective`.

### The common case is a container over pages

For a renderer of pages the container that is taller than a page is the main case: a two-column
article whose text runs over several pages, with the columns of every page filled in turn. It was
a defect of the first versions: the container was one box balanced over all its content, and what
was below the page was laid out and not printed. The section above is what fixes it; the
tests in `tests/it/multicol.rs` (`the_columns_of_every_page_are_filled_in_turn_with_column_fill_auto`
and the ones next to it) describe the arithmetic. What is still missing for an article is not part
of this document: spanning figures. Text in
columns works, and so does `column-span: all`, over pages too (step 4b).

What the specifications say (CSS Multi-column Level 1, CSS Fragmentation Level 3, read on
2026-11-16), and what is done about it.

- `column-fill: balance`, the initial value: "In fragmented contexts, only the last fragment is
  balanced." `balance-all` balances all fragments, and `auto` fills the columns in turn
  (multicol 7.1). All three are parsed and done.
- Content that comes right in front of a spanner is balanced whatever `column-fill` says; the
  content after a spanner is balanced or not as `column-fill` says (multicol 7.1, from the
  description of the property and the names of its tests; the normative text was not read in
  full). Every line of a container that is not split is balanced, which is right for the lines
  in front of a spanner; `column-fill: auto` is not looked at there, as it was not before.
- A page break inside a container is always both a page break and a column break: the container
  gets a new row of columns on the next page (fragmentation 2.2). A forced break "forces ensuing
  content into the next fragmentainer of the type associated with the break, breaking through as
  many fragmentation contexts as necessary"; one that is not inside a context of its type has no
  effect (fragmentation 4.3). So a forced page break inside a container ends the fragment, and a
  forced column break outside one is ignored, which is what the break levels do. Done.
- Spanners are honored in every fragment. The margins of two adjacent spanners collapse; the
  bottom margin of a spanner does not collapse with the top margin of what follows, because a
  column box is a new block formatting context (multicol 6.1). Done for a container that is not
  split; the margins of a spanner at the top of a page are not truncated, since the container is
  one box.
- A container that has more columns than it has room for (a `height` that is too small, or
  forced column breaks) puts the extra columns on the next page in paged media (multicol 8.2).
  A container that is split does it right: the columns of a fragment that are too many are the next fragment. But one
  with a `height` that ends on the page lets such content overflow below the last column, which is the rule for
  continuous media only.
- The column count and the column width may be found per fragment in paged media (multicol 3.4).
  They are, per page width.
- A fragmentainer of another size is laid out as if the whole element were fragmented across
  fragmentainers of that size; intrinsic sizes are kept across the whole element, and the
  initial containing block is that of the first fragmentainer (fragmentation 5.1). This is what
  the windows do.
- Column rules are drawn between two columns that both have content, and a container that is
  fragmented has a line of columns for every fragment (multicol 3 and 4). Done: the rules are per
  fragment.

Not checked against the text: the rules for `box-decoration-break` and margins at breaks
(fragmentation 5.2 to 5.4); the fragments of a box that is cut have no border, padding or rounded
corners at the cut (`box-decoration-break: slice`), and the margins at an unforced break are
discarded and at a forced one kept, as for pages.

### Order of work

1. Done. The service answers the extent and the lines of a subtree at a given width of its
   content box, instead of reading them from a galley. It is what the columns are chosen from; it is
   also what pinning the columns of a table that is split needs.
2. Done. `column-count`, `column-width`, `column-gap` and `column-rule` for a container that is not
   split over pages and whose content is block flow or one paragraph. Balanced. The combine
   operator of `Objective`. Break levels, and `break-before: column`.
3. Done. A container that is split over pages (see "A container that is split over pages").
   a. Columns filled in turn (`column-fill: auto`) over pages, with the first fragment as high as
      the rest of its page, forced page breaks inside the container, and no loss of content for
      a container that is taller than a page.
   b. The last fragment balanced, and `column-fill` as the specification has it (`balance-all`
      too).
   c. `fragment` for a container in the middle of the flow: the kernel asks the layout service
      for the fragment that fits. Steps 6 and 7 above can use the same question for tables, grid
      and flex containers; the one for tables needs pinned columns, and the ones for grid and flex
      containers need parts that are side by side, which the multi-column container has as columns.
4. `column-span: all`.
   a. Done. For a container that is not split: lines of columns balanced each on their own, the
      spanners between them, and a container with spanners is not split over pages. The tests
      are `a_spanner_*` and `the_margins_of_spanners_*` in `tests/it/multicol.rs` and the
      `*span*` reftests of `tests/wpt/css/css-multicol`.
   b. Done. The spanners of a container that is split over pages, where they are its kids: the
      runs of kids between them are rows of columns, anonymous containers with the columns, and
      the container is a block of the rows and the spanners (see "Spanners over pages"). The
      tests are `a_container_with_a_spanner_*`, `a_spanner_in_a_container_*` and
      `a_container_with_spanners_*` in `tests/it/multicol.rs`. A spanner deeper in the content
      cuts the boxes around it in parts (see "Cutting the blocks around a spanner"); the tests are
      `a_box_with_a_spanner_*` and `a_box_that_a_spanner_cuts_*`, and the one of a spanner that
      stays in a column is `a_spanner_that_cannot_be_taken_out_*`.

The tests of step 3 are in `tests/it/multicol.rs`, below the others. The first versions of three of
them forgot that `column-gap: normal` is 1em in a multi-column container (16px at the default font
size), which puts the second column at x = 208 and not 200. They set `column-gap: 0` now.

Step 1 does not need anything of the later ones, and the steps of "Order of work" above (3, 5, 6
and 7) are independent of it, except that step 3 here shares `fragment` with step 6 there.

### Open questions

- **Whether a greedy fill is good enough for balancing with `avoid` breaks.** For the height, yes,
  as long as every rule can be kept. The places where a column can end are then a fixed set
  (the breaks that are not to be avoided, and the cuts of the paragraphs that leave orphans and
  widows), and filling every column as far as it goes, with a bisection on the height, finds the
  least height that holds the content in N columns (the usual argument: a column that ends
  later never leaves more for the others). It also gives the fullest first columns. This was not
  built and compared; the code uses the exact solver. What a greedy fill cannot do is choose
  when a rule cannot be kept: which of an `avoid` break, widows and a box that is taller than the
  columns to break, and where, is a choice among costs, which the exact solver makes with the costs
  of `CssObjective` in their order. It also does not treat a height that the content does not
  reach, which the container has, differently from the one it balances to. The exact solver is used
  on every container; what it costs is in "What the exact solver costs for columns" below.
- **Whether the lines of a paragraph that is cut keep their positions in a window of several
  columns of one pass.** There is no such pass: a column is laid out on its own (the same boxes
  are laid out once per column), so every column has its own positions, and `Writer::write_lines`
  makes the lines of the part that is in the window. The one thing that assumed that the lines of a
  paragraph are one below the other was the "new line" of the text of the paragraph, which is
  fixed (see above).
- **Where the column rules belong if the container is split.** To the fragments: they are made
  from the columns that a page has, so a fragment on a page has the rules of its own columns, and
  balancing of the last fragment only changes how tall they are. Done.
- **Whether the outer solver needs several ways to end a fragment.** It has one: the one that the
  exact solver finds best for the columns. More would let the outer solver trade the end of a fragment
  against the pages around it, at the price of one inner solution for every end (the number of
  starts of a fragment would be the number of places in the container, as it is for the pages of a
  paragraph). Not measured; the rules that a fragment breaks are costs of the page already.
- **`page` names inside a container.** A change of the page name between two children does not end
  the fragment, and the page that continues the container is of the name of the first box in it. The
  specification asks for a break there; not done.
- **Orthogonal writing modes.** A container with a vertical flow (`writing-mode`) is not a container
  with columns: it is a block. A container with columns inside of a vertical flow whose own flow is
  horizontal works like any other; one that is an orthogonal flow is a block, too. Nothing
  more has been checked for them.
- **Containers that are laid out outside of the flow** (inside of a flex or grid container, a
  table cell, a box with a `height`, an absolutely positioned box, an `inline-block` box): their
  content is made into a flow all the same, and their columns are laid out whenever the
  box is asked for its layout, so they work. The widths of the `inline-block` boxes in their lines
  are the ones of the first layout, as everywhere.

## Open questions

- Whether a greedy fill is good enough for balancing with `avoid` breaks, or whether the exact
  solver is needed on every container. Unmeasured.
- Whether the lines that are in a window of several columns of one pass keep correct positions:
  `Writer::write_lines` sets positions per entity, and a paragraph that is cut between two
  columns has lines of one entity in both. This is how it works over pages, one pass per page.
- Whether the column rules (`column-rule`) belong to the container or to its fragments: resolved,
  see "Multi-column layout".
- Orthogonal writing modes. A column is a block-axis fragmentainer, and the inline axis of a
  vertical document is the vertical one. Nothing here has been checked for them.

## How much `looseness` does

`tools/looseness_bench.py` renders generated documents (plain prose, chapters that each start on a
new page, prose with unbreakable figures; 20 seeds each) with `looseness` 0, 1 and 2 and measures the
pages, the room left at the foot of the pages that are not the last (from the words of the PDF, in
lines), and the badness of the lines (the log line `LINES:`).

| kind | pages | room | lines | lines worse than 100 | mean badness | documents with fewer pages |
| --- | --- | --- | --- | --- | --- | --- |
| prose | 19.70 to 19.60 | 7.06 to 4.31 | 454.6 to 455.7 | 23.8 to 24.4 | 26.5 to 26.8 | 2 of 20 |
| chapters | 56.40 to 56.20 | 130.7 to 122.6 | 1213.8 to 1216.5 | 64.0 to 65.9 | 28.0 to 28.3 | 4 of 20 |
| figures | 24.40 to 24.30 | 45.2 to 38.9 | 348.0 to 352.1 | 19.6 to 22.5 | 30.1 to 31.3 | 2 of 20 |

No document got a page more, and `looseness` 2 gives the same as 1. The effect is small: a third of a percent of the
pages and between a seventh and a third of the room, for a few lines that are looser. The synthetic
text has a short measure, and the lines that another way to break a paragraph has are bad
(the median of the worst badness is 2900 for a line more, and the paragraphs that can have a line
more within the tolerance of 200 are 5 of 78), so these numbers are a lower bound for text that is
set to a longer measure.

The two numbers that decide how much is taken can be changed without rebuilding
(`UMBRUCH_LINE_TOLERANCE`, the exchange rate of lines and room, and `UMBRUCH_VARIANT_TOLERANCE`, the
worst badness of a line of another breaking; both 200 by default), and the harness takes them as
`--knob LINE_TOLERANCE=400`. With `looseness: 2`, 20 documents of each kind:

| knob | chapters: pages, room | figures: pages, room, lines worse than 100, mean badness |
| --- | --- | --- |
| `looseness` 0 | 56.40, 130.7 | 24.40, 45.2, 19.6, 30.1 |
| line 50 | 56.20, 125.3 | 24.30, 41.3, 19.9, 30.2 |
| line 200 (default) | 56.20, 122.6 | 24.30, 38.9, 22.5, 31.3 |
| line 800 | 56.20, 121.4 | 24.30, 38.7, 22.9, 31.4 |
| variant 1000 | 56.15, 121.3 | 24.30, 35.9, 27.4, 34.7 |
| both open (variant 100000, line 20000) | | 24.30, 7.4, 153.7, 734 |

A greater tolerance of either kind trades worse lines for less room, in steps that get smaller
for the exchange rate, and not at all for the default. Opened up completely it takes the room
almost away, and the lines are bad (a mean badness of 734): the harness shows what the knobs buy,
and the price.

### Columns

The columns choose among the ways to break their paragraphs too (`plan_columns` and `choose`
give the inner problems the variants, `ColumnCost` has the price of the lines in its height, and
the plan carries the ways of every column to the layout and to the writer). `looseness` in columns
is measured by the kinds `balanced` (containers that are not split) and `columns` (containers that
go over pages) of `tools/looseness_bench.py`:

| 20 documents, 300 containers | height of the containers, lines | containers shorter | taller |
| --- | --- | --- | --- |
| `looseness` 0 | 342.2 | | |
| `looseness` 1 and 2 | 341.1 | 22 (7%) by a line | 0 |
| both tolerances open | 340.7 | | |

A balanced container is shorter by a line only if a breaking with a line fewer is within the
tolerance, and only when the number of lines is odd for two columns, which is why a tenth of the
containers gain and the rest cannot: a breaking with a line more never makes a balanced container
shorter. In containers that go over pages the first fragments are filled, and a looser breaking
holds less text, so the container ends later; the pages are the same in number. Whether a taller
container is good depends on the page (a page that is left with room, an orphan), which the inner
choice cannot know: the page has to choose among fragments (see "Multi-column layout").

### Fragments of a container that end earlier

`LayoutService::fragment` has always returned a list, and the kernel makes a page of every
fragment in it (the `end` of a fragment is part of what the page records, `PageFragment`), but the
tree service gave only the fragment that fills the page. It gives now that one and up to three
that end earlier: the columns are chosen again for the room less one, two and three lines of the
first paragraph (`UMBRUCH_EARLIER_FRAGMENTS`, 3 by default, 0 for the old behaviour), and the ones
that end at a place that another has are left out. The plans are kept by where the fragment starts,
the page, the room, and where it ends. The page takes a fragment that ends earlier where that
costs less in total, which is where the room left on the pages is spread better.

Measured over 30 documents of two kinds that go over pages (the kinds `headings`, with headings
that must not end a column, and `columns`; the room is of the pages that do not end at a forced
break nor are the last):

| kind | pages | room in lines | sum of the cubes of the room | the most room on a page |
| --- | --- | --- | --- | --- |
| headings, only the fragment that fills the page | 398 | 141 | 1131 | 6 |
| headings, with the earlier ones | 398 | 113 | 209 | 3 |
| columns, only the fragment that fills the page | 370 | 145 | 1597 | 10 |
| columns, with the earlier ones | 370 | 130 | 190 | 2 |

(Measured after the margin between containers was counted, see below; before it the numbers were
smaller, because the pages were counted too short.)

No page broke a rule of orphans and widows or ended at an avoided break in either case, so the
gain is in the room, and not in the rules: the inner choice already keeps the rules, and what it
cannot do is leave room on the page for the next fragment to start better. The time that the
fragments take has not been looked at yet: it is more than without them, and it grows with the
size of a container.

`tools/check_quality.py` renders the generated documents with and without them and checks the
pages: the words are the same ones (none lost, none twice), every word is inside the content area of
its page, the layout and the paginator agree on the height of the pages, and no page breaks
orphans or widows or ends at an avoided break. All hold with and without the fragments, over 60
documents. The check found a defect that was not caused by them: a container that is split over
pages was laid out with no height where the extents of the document are taken, so its bottom margin
collapsed through it, and the gap between two containers was not counted: a page with several
of them had up to 20px of content below its bottom for each. Such a container has a height that is
not zero there now.

### What the first measurements got wrong

Two results of the first runs looked like bugs, and one was.

- *More looseness gave emptier pages.* The pages were charged for the demerits of all of their lines
  as soon as one paragraph of the document asked for variants, so a page cost more the more lines
  it had, and the search preferred pages with fewer of them. One paragraph with `looseness: 1`
  changed the pages of the whole document (a document of 12 pages whose first paragraph had it had
  pages of 20 to 22 lines instead of 23 and 24). A page is charged now for the demerits of its lines
  above those that the first ways to break the paragraphs have (`Label::baseline`), which are
  zero for a page that takes only those, and the document is paginated as without `looseness`.
- *The room was measured wrong.* The text of the layout dump counts a line more on pages where a
  paragraph goes on, so the harness took the room from the words of the PDF.
- *`looseness: 2` gave the same as 1.* It does not need to be a defect: the breaker gives the ways of
  two lines more, but none of 78 paragraphs has one that is within the tolerance, and their lines
  would cost 57 lines of room at the default exchange rate (20 lines for one line more). With both
  knobs opened up the results differ.

### Looking at the choices

`umbruch --dump-pagination FILE` (`-` for stdout) writes what the paginator chose and why, as JSON:
for every page its room, how it ends, orphans, widows, avoided breaks and overflow, its cost in
the parts of the typed cost, the price of its lines in room (`line_room`), the ways chosen for its
paragraphs, and for every paragraph on it the lines it has with their badness and the ways it
had (the number of lines, the demerits and the worst badness of each).
`python3 tools/pagination_report.py FILE [--ways]` shows it as a table.

## How even the pages are

`tools/page_uniformity.py` sets generated documents on a grid of 20px lines (pages and columns of 24
lines: a book of chapters with headings, sub-headings and quotations, 5 to 9 chapters of 25 to 60
paragraphs, and a container with two columns that goes over pages) and counts the lines of the
pages, or of the columns, that do not end the document or a chapter. 15 documents of each kind,
about 1200 pages or columns for every setting:

| setting (book) | pages with all 24 lines | lines missing, mean | on the other pages, at most | lines worse than 100 per document |
| --- | --- | --- | --- | --- |
| `looseness` 0 | 63.2% | 0.39 | 3 | 112 |
| `looseness` 1 | 77.9% | 0.23 | 3 | 117 |
| `looseness` 2, tolerance of the other ways 1000 | 79.2% | 0.22 | 3 | 117 |
| `looseness` 2, both tolerances open | 100% | 0 | 0 | 176 (mean badness 31 to 46) |
| `looseness` 0, orphans and widows 1 | 96.1% | 0.04 | 2 | 112 |
| `looseness` 0, orphans and widows 3 | 32.2% | 1.03 | 5 | 112 |

So the pages are as even as the rules and the lines allow: a page is a line short mostly because a
paragraph cannot be cut where it has to be (orphans and widows of 2), and the rest is a heading or a quotation
that cannot end a page. `looseness` takes a third of those away at the default tolerances, and all of them with
the tolerances open, at the price of about a third more lines that are worse than 100 and
a mean badness that goes from 31 to 46: that is the exchange that the two knobs set.

In the columns of a container that goes over pages it does not work as well: 66.8% of the columns are full,
and `looseness` gets that to 76.8% (78.5% with the tolerances open), and the first
fragment of a container is always full. The fragments that start in the middle of a paragraph are the ones that are
short (and `UMBRUCH_EARLIER_FRAGMENTS` takes about four points of this away, on purpose: it leaves room
to the pages where that is cheaper, see above). In a container with one column the tolerances open give 89%, with three
columns `looseness` changes nothing, and a way of a paragraph is hardly ever taken there. This has not
been explained: the same machinery gives 100% for the pages of the book.

## Open questions

- **Taffy's cache.** Resolved by reading `taffy-0.15.1/src/tree/cache.rs` and the layout
  functions. A node has one entry for its final layout and nine for measurements. The key is
  the known size, the available space and the size of the parent; the mode (sizing mode and
  whether the margins are collapsible) is kept once for the node. Neither the style nor the
  children are in the key. A node that is laid out in a window (other children, other style)
  must therefore not use the cache: `UmbruchTree` returns no entry and stores none for the
  nodes that the window changes (`Node::windowed`). The nodes inside the window that are not
  changed keep sharing their entries, and since a parent that is laid out for another width
  replaces the final entry of its child, the layout of a node's descendants is always the one
  that its last final entry was computed with. For a document with several page widths this
  means that a node is laid out again whenever the width changes, which is what the galleys do.
  A subtree that is laid out at a width of its own breaks that reasoning for the boxes around
  it, which are not laid out again; see "A subtree at a width" for what is done.
- **Windows and margins.** Resolved by testing. A margin that adjoins the edge of a page is
  discarded by setting it to zero on the boxes along the first and last kid of the window, down
  to the first box that has padding or border at that edge (a margin below it does not adjoin
  the page). After a forced break the margin of the first box is the gap of the flow, which is
  the collapsed margin of all the boxes at the break, and its descendants get none. Taffy
  collapses the margins that are left as it does in a whole document. The test
  `the_height_of_a_page_is_what_the_paginator_counted_in_every_document` checks that the height of
  every page of the documents in `tests/documents` and `gallery` is what the kernel counted.
- **Widths that depend on heights.** Unchanged. Boxes with an `aspect-ratio` or a `height` are
  not split, so the widths of the boxes in the flow do not depend on heights.
- **Collapsed borders.** A table is laid out as a whole, so the borders are the ones that
  `collapse.rs` resolved for the whole table. A row that is cut has no border at the cut and no extension of
  the side borders there (`paint` is off). Where the page ends or starts between two rows, or repeats the header or
  footer rows, a row has other neighbours than in the table, so the border there is resolved for the page, from
  the rows that it has (`Junction`). The last row of a page has its own bottom border and the first one its own top border, with the
  one of their row group if it ends or starts there; the border of the table is not one of them, as the
  table goes on. The heights are still the ones of the whole table, so a border that is wider than the one in the
  table reaches a bit further into the padding of the cells, and half of the border at a break is outside of the
  part of the table, as it is at the top of a page.
  CSS Tables 3 does not say what is drawn at a break. Chromium, and the tentative test
  `css-break/table/table-collapsed-borders-paint-at-boundary`, cut the border of the whole table in two: half of
  its width ends a page and half starts the next one, also if it is only the border of the row on the other page.
- **The exchange rate** between line demerits and page costs.
- **Runtime of the joint solver** on a book. Unmeasured. The exact solver (no joint
  optimisation) paginates `gallery/book` (368 pages) in about 230 ms including the galley
  that gives its extents; the old paginator needed about 195 ms for the galley and the
  paginator together (release build).
- **Footnotes** take space on a page out of the order of the flow, like floats, but they are
  tied to a line of the text (it must be on the same page as its footnote) and the rest of the
  text flows around them. The carry of floats (see "Floats") is the part of the design that they
  can use; what is new is the tie to a line.
- **A table that spans pages of different widths** is laid out for the width of each page: its
  columns are found again on every page, where the design asks for the columns of the page it
  starts on (step 6).
