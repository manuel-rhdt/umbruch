//! The flow of the document: the boxes, gaps, breaks and paragraphs that the paginator chooses
//! the pages from (see `docs/pagination.md`).
//!
//! The flow is made from the box tree, once. It says what can be split and where, and nothing
//! about sizes: the layout service has them ([`super::service`]).
//!
//! - A block container becomes the box of its top edge (padding and border), its kids, which are
//!   separated by breaks and gaps, and the box of its bottom edge.
//! - A paragraph becomes its two edges and a paragraph item between them.
//! - A table is split between its rows (and row groups and captions), like a block container. Its
//!   captions stay with the rows next to them if they can.
//! - A flex or grid container whose items are below each other is split between them, like a block container
//!   ([`super::stack`]).
//! - A container (`Item::Container`) is one item whose fragments the layout service finds: a container
//!   with columns, any other grid or flex container, and a table row that no cell spans into or out of.
//! - A box with a height is a container, too, of which a page has a part of the content and of the height
//!   ([`super::heights`]).
//! - Everything else is one box that cannot be split: replaced boxes, orthogonal flows.
//!
//! Every box that is part of the flow knows its items ([`Span`]), which are what the window of a
//! page is made from.
//!
//! A container with columns has a flow of its own ([`Inner`]), which its columns are chosen from. It is
//! made by the same rules as the one of the document: columns split what pages do, and there can be
//! containers in it that are split over the columns, with flows of their own. The same is true for the
//! content of every cell of a row that can be split ([`super::lanes`]) and of every item of a grid or a flex
//! container that can be ([`super::lines`]). The items of every flow are numbered from 0 (the spans of the boxes in the
//! content of the container are in the numbers of its flow), the extents and the paragraphs have one numbering for all of
//! them.

use super::lanes::{LaneKind, LaneNode};
use super::lines::LinesNode;
use super::rows::{CellNode, RowNode, RowsNode};
use super::table::TableKid;
use super::tree::{Content, UmbruchTree, node_is_out_of_flow};
use super::window::{ItemSide, Span};
use crate::style::properties::computed::Break;
use crate::style::properties::specified::{CaptionSide, ColumnSpan, Display, Overflow};
use crate::style::properties::computed::{Float, FloatReference};
use std::sync::Arc;
use umbruch_paginate::{BreakKind, BreakLevel, FloatSide, Item, NodeRef, Numbering, ParId};
use rustc_hash::FxHashMap as HashMap;
use std::rc::Rc;
use taffy::tree::NodeId;

/// A place in a box that the layout of a galley knows the position of.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub(super) enum Anchor {
    /// The top of the border box.
    Top(NodeId),
    /// The top of the content box, behind the padding and the border.
    ContentTop(NodeId),
    ContentBottom(NodeId),
    /// The bottom of the content box, or of the last box in it if that is lower ([`Flow::open`]).
    OpenBottom(NodeId),
    /// The top and the bottom of the border box around the rows of a table: its captions are outside of it.
    RowsTop(NodeId),
    RowsBottom(NodeId),
    /// The top of the margin box (the margin of the box itself, not what it collapses with).
    MarginTop(NodeId),
    /// The bottom of the border box.
    Bottom(NodeId),
    /// The bottom of the margin box.
    MarginBottom(NodeId),
    /// Where a float that is written behind the box `before`, or at the start of the content of
    /// `parent`, is at the highest: below the margin at the bottom of the box.
    Behind { before: Option<NodeId>, parent: NodeId },
}

/// The flow of the content of a multi-column container, which its columns are chosen from, or of a cell of a
/// table row or an item of a grid or flex container that can be split, which its lane is.
#[derive(Debug, Clone)]
pub(super) struct Inner {
    pub items: Vec<Item>,
    /// For every item, the box or the paragraph of it if it is one.
    pub leaves: Vec<Option<NodeId>>,
    /// The header and footer rows of the tables in it, which the columns repeat.
    pub repeats: Vec<umbruch_paginate::Repeat>,
    /// Whether there are containers in it.
    pub nests: bool,
    /// Whether there are table rows, or grids or flex containers, in it that can be split.
    pub has_rows: bool,
    /// Whether there are forced page breaks in it, and forced column breaks that are breaks of the flow itself.
    pub forced: (bool, bool),
    /// Whether nothing in it depends on how high a column may be, but for where the column ends (as floats and
    /// the rows that a table repeats do).
    pub steady: bool,
    /// Where the items of the content are: the span that the container has in its own flow. Its
    /// kids are the boxes of the content, and it is split between them if the content is made of
    /// blocks.
    pub span: Span,
    /// The floats of the page that are called for in the content (`float-reference: page`): the
    /// boxes, where they are placed, and the item that each is called for in front of.
    pub hoisted: Vec<(NodeId, FloatSide, u32)>,
    /// The boxes in the flow that have a size of the layout as a whole where a part of them is laid out.
    pub fitted: Vec<Fit>,
    /// The numbers that the items have in the cuts of the container.
    pub numbering: Numbering,
    /// The boxes with `column-span: all` in the content, in order, and the item of each: a forced
    /// break between columns that stands in its place. The spanner is not part of the content of
    /// any column: its span is the break, which no column has.
    pub spanners: Vec<(u32, NodeId)>,
    /// Whether the margin at the top of the content is outside of the box, because it collapses with the one of it.
    pub margin_outside: bool,
}

/// A box that has a size of the layout as a whole where a part of it, or of the box that it is in, is laid out.
#[derive(Debug, Clone, Copy)]
pub(super) enum Fit {
    /// An item of a stack ([`super::stack`]) that may be as wide as its content.
    Width(NodeId),
    /// A box whose height is a percentage of the one of the box that it is in, which is split and has a height
    /// ([`super::heights`]).
    Height(NodeId),
}

impl Fit {
    pub fn id(self) -> NodeId {
        match self {
            Fit::Width(id) | Fit::Height(id) => id,
        }
    }
}

/// The flow of a document.
#[derive(Debug)]
pub(super) struct Flow {
    pub items: Vec<Item>,
    /// The extent of the boxes and gaps of the flow, by `NodeRef`: from one anchor to the other.
    pub extents: Vec<(Anchor, Anchor)>,
    /// The box of every paragraph, by `ParId`.
    pub paragraphs: Vec<NodeId>,
    /// For every item, the box or the paragraph of it if it is one.
    pub leaves: Vec<Option<NodeId>>,
    pub root: NodeId,
    /// The box that a box is in, by the index of the node.
    pub parents: Vec<Option<NodeId>>,
    /// Whether the pages are bound on the right.
    pub rtl: bool,
    /// The number of extents that are the ones of the flow of the page, and of paragraphs: the ones of the flows
    /// of the multi-column containers and of the cells come behind them.
    pub page_extents: usize,
    pub page_paragraphs: usize,
    /// The header rows of the tables, which the pages that go on inside of a table repeat.
    pub repeats: Vec<umbruch_paginate::Repeat>,
    /// The boxes in the flow that have a size of the layout as a whole where a part of them is laid out.
    pub fitted: Vec<Fit>,
    /// The item from which on nothing is to be seen ([`umbruch_paginate::Problem::blank_from`]).
    pub blank_from: usize,
    /// For every item that is a leaf, the name of the pages that the box is on (the property
    /// `page`), if it has one.
    pub names: HashMap<usize, Arc<str>>,
    /// The root, the body, and the box that is all that there is in it, if they have a height ([`super::heights`]): from
    /// the outermost one. They are split as if they had none.
    pub open: Vec<NodeId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A box that is not split.
    Whole,
    /// A container with columns, or a flex or grid container with items beside each other ([`super::lines`]): one item of
    /// the flow, the fragments of which the layout service finds.
    Container,
    /// A box with a height of its own ([`super::heights`]): one item of the flow, too.
    Fixed,
    Paragraph,
    Block,
    /// A flex or grid container whose items are below each other ([`super::stack`]).
    Stack,
    Table,
}

impl Kind {
    /// Whether the boxes in the box are in the flow that it is in.
    fn is_split(self) -> bool {
        matches!(self, Kind::Block | Kind::Stack)
    }
}

/// What the breaks of a flow are: what a value of `break-before`, `break-after` or `break-inside` does depends on it.
#[derive(Debug, Clone, Copy)]
pub(super) struct FlowKind {
    /// What the pages are that the flow is made for: the pages of the document, or the columns
    /// of a multi-column container.
    pub level: BreakLevel,
    /// Whether it is the content of a cell of a table row or of an item, which goes on where the row does.
    pub lane: bool,
    /// Whether the document is one page, in which no page break is forced.
    pub single_page: bool,
}

/// What `break-before` or `break-after` values of the boxes at a break add up to.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Breaks {
    forced_page: bool,
    forced_column: bool,
    avoid_page: bool,
    avoid_column: bool,
    /// The side that a forced break asks for.
    side: Option<Side>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// The kinds of break that `break-inside` of the boxes around a box asks to avoid.
#[derive(Debug, Default, Clone, Copy)]
struct Avoid {
    page: bool,
    column: bool,
}

impl Avoid {
    /// Whether the breaks of the level inside the box are to be avoided.
    fn at(self, level: BreakLevel) -> bool {
        match level {
            BreakLevel::Page => self.page,
            BreakLevel::Column => self.column,
        }
    }
}

impl Breaks {
    fn add(&mut self, value: Break, rtl: bool) {
        self.forced_page |= value.forces_page();
        self.forced_column |= value.forces_column();
        self.avoid_page |= value.avoids_page();
        self.avoid_column |= value.avoids_column();
        let side = match value {
            Break::Left => Some(Side::Left),
            Break::Right => Some(Side::Right),
            // the recto page is the right one in a document that is set from left to right
            Break::Recto => Some(if rtl { Side::Left } else { Side::Right }),
            Break::Verso => Some(if rtl { Side::Right } else { Side::Left }),
            _ => None,
        };
        self.side = self.side.or(side);
    }

    pub fn merge(&mut self, other: Breaks) {
        self.forced_page |= other.forced_page;
        self.forced_column |= other.forced_column;
        self.avoid_page |= other.avoid_page;
        self.avoid_column |= other.avoid_column;
        self.side = self.side.or(other.side);
    }
}

impl FlowKind {
    /// The kind of a break with these values, and the level of the value that decides it. A value of the other level than
    /// the one of the flow is no break there, and the kernel knows it from the level.
    pub fn break_kind(self, mut breaks: Breaks) -> (BreakKind, BreakLevel) {
        if self.single_page {
            // (also in a container with columns, where it would end the fragment on its page)
            breaks.forced_page = false;
            breaks.side = None;
        }
        let forced = |side: Option<Side>| match side {
            Some(Side::Left) => BreakKind::ForcedLeft,
            Some(Side::Right) => BreakKind::ForcedRight,
            None => BreakKind::Forced,
        };
        let (forced_here, forced_there, avoid_here, avoid_there, there) = match self.level {
            BreakLevel::Page => {
                (breaks.forced_page, breaks.forced_column, breaks.avoid_page, breaks.avoid_column, BreakLevel::Column)
            }
            BreakLevel::Column => {
                (breaks.forced_column, breaks.forced_page, breaks.avoid_column, breaks.avoid_page, BreakLevel::Page)
            }
        };
        // (what the kernel fills with a cell is the room of the page, or of the column, that the row is on: to it a
        // break that the page takes is one of a column, but a forced one ends the page)
        let columns_ignored = self.lane && self.level == BreakLevel::Page;
        if forced_here {
            // (a side is a property of a page)
            let side = if self.level == BreakLevel::Page { breaks.side } else { None };
            (forced(side), self.level)
        } else if avoid_here {
            (BreakKind::Avoid, if columns_ignored { BreakLevel::Column } else { self.level })
        } else if columns_ignored {
            (BreakKind::Allowed, BreakLevel::Column)
        } else if forced_there {
            // (a forced page break in a container with columns ends the fragment of it on its page:
            // it is a break to the side that it asks for)
            let side = if self.level == BreakLevel::Column { breaks.side } else { None };
            (forced(side), there)
        } else if avoid_there {
            (BreakKind::Avoid, there)
        } else {
            (BreakKind::Allowed, self.level)
        }
    }

    /// The kind of a break with these values between two parts of a container in the flow, for the fragments of it: a value that is
    /// no break in the flow is left out.
    pub fn break_between(self, breaks: Breaks) -> (BreakKind, BreakLevel) {
        let (kind, level) = self.break_kind(breaks);
        let counts = match self.level {
            BreakLevel::Page => self.lane || level == BreakLevel::Page,
            // (a page break ends the column, too)
            BreakLevel::Column => level == BreakLevel::Column || kind.is_forced(),
        };
        if counts { (kind, level) } else { (BreakKind::Allowed, BreakLevel::Column) }
    }
}

/// The boxes that are positioned in the initial containing block by their `top` or `bottom`
/// are on the first page: they become children of the root, in front of its other children.
/// (A box with a static position is on the page of the content in front of it.) A box whose
/// horizontal position is static remembers the boxes that it was in.
fn pin_to_first_page(tree: &mut UmbruchTree, root: NodeId) {
    fn collect(
        tree: &UmbruchTree,
        id: NodeId,
        // whether the box is in a positioned one, and in a fixed one
        (positioned, fixed): (bool, bool),
        path: &mut Vec<NodeId>,
        found: &mut Vec<(NodeId, NodeId, Vec<NodeId>)>,
    ) {
        for child in tree.nodes.children(id) {
            let style = &tree.node(child).style;
            let is_positioned = style.position != taffy::Position::Static;
            let is_fixed = style.position == taffy::Position::Fixed;
            // (a fixed box in another one is on the page of that one)
            let pinned = ((is_fixed && !fixed) || (style.position == taffy::Position::Absolute && !positioned))
                && !(style.inset.top.is_auto() && style.inset.bottom.is_auto());
            if pinned {
                let is_static = style.inset.left.is_auto() && style.inset.right.is_auto();
                found.push((id, child, if is_static { path.clone() } else { vec![] }));
            }
            path.push(child);
            collect(tree, child, (positioned || is_positioned, fixed || is_fixed), path, found);
            path.pop();
        }
    }
    let mut found = vec![];
    collect(tree, root, (false, false), &mut vec![], &mut found);
    if found.is_empty() {
        return;
    }
    let mut pinned = vec![];
    for (parent, child, path) in found {
        tree.nodes.remove_child(parent, child);
        tree.node_mut(child).pinned_from = path;
        pinned.push(child);
    }
    pinned.extend(tree.nodes.children(root));
    tree.nodes.replace_children(root, pinned);
}

/// `page_height`: about how high the content area of a page is, if the document has pages that have a size.
/// `single_page`: the document is one page whatever it says (a document that is cropped), so
/// there are no forced page breaks.
pub(super) fn extract(
    tree: &mut UmbruchTree,
    root: NodeId,
    rtl: bool,
    page_height: Option<f32>,
    single_page: bool,
) -> Flow {
    extract_flow(tree, root, rtl, page_height, single_page, false)
}

pub(super) fn extract_note(tree: &mut UmbruchTree, root: NodeId) -> Flow {
    extract_flow(tree, root, false, None, false, true)
}

fn extract_flow(
    tree: &mut UmbruchTree,
    root: NodeId,
    rtl: bool,
    page_height: Option<f32>,
    single_page: bool,
    note: bool,
) -> Flow {
    if !note {
        pin_to_first_page(tree, root);
    }
    let nodes = tree.nodes.len();
    let mut extractor = Extractor {
        tree,
        flow: Flow {
            items: vec![],
            extents: vec![],
            paragraphs: vec![],
            leaves: vec![],
            root,
            parents: if note { vec![] } else { vec![None; nodes] },
            rtl,
            page_extents: 0,
            page_paragraphs: 0,
            repeats: vec![],
            fitted: vec![],
            blank_from: usize::MAX,
            names: HashMap::default(),
            open: vec![],
        },
        level: BreakLevel::Page,
        scope: None,
        lane: false,
        rows: vec![],
        paged: page_height.is_some(),
        single_page,
        note,
        hoist: false,
        floats_wait: false,
        has_side_floats: false,
        cleared: false,
        hoisted: vec![],
        spanning: false,
        margins_outside: (false, false),
        spanners: vec![],
        named_in_front: HashMap::default(),
    };
    // the containers with columns that have spanners, which are laid out in lines of columns
    // between them if the container is not split over pages (the spanners of a container whose
    // height is the one of its content are not in it any more: it is a block of rows of columns
    // and spanners, see `construct::wrap_column_rows`)
    if !note {
        for index in 0..nodes {
            let id = extractor.tree.nodes.id_at(index);
            if extractor.tree.node(id).columns.is_some()
                && extractor.has_spanners(id)
                && let Some(columns) = extractor.tree.node_mut(id).columns.as_mut()
            {
                columns.spanned = true;
            }
        }
        if let Some(page_height) = page_height.filter(|_| !single_page) {
            extractor.find_open_boxes(page_height);
        }
    }
    // The margin of the root at the start of the document. (Every other box is in one that has its
    // margin.)
    let margin = extractor.tree.node(root).style.margin.top;
    if !note && !margin.is_auto() && margin != taffy::LengthPercentageAuto::length(0.0) {
        extractor.gap_item(Anchor::MarginTop(root), Anchor::Top(root));
    }
    extractor.emit(root, None, Avoid::default());
    extractor.flow.page_extents = extractor.flow.extents.len();
    extractor.flow.page_paragraphs = extractor.flow.paragraphs.len();
    if !note {
        extractor.flow.names = extractor.leaf_names();
        extractor.flow.blank_from = extractor.blank_from();
        extractor.emit_contents();
        // the parents of the boxes that are not in a flow are needed to find the boxes around a box
        for index in 0..nodes {
            let id = extractor.tree.nodes.id_at(index);
            let node = extractor.tree.node(id);
            let kids: Vec<NodeId> = extractor.tree.nodes.children(id).chain(node.atoms.iter().copied()).collect();
            for kid in kids {
                let parent = &mut extractor.flow.parents[extractor.tree.nodes.slot(kid)];
                if parent.is_none() && kid != root {
                    *parent = Some(id);
                }
            }
        }
    }
    extractor.flow
}

/// Whether a box starts a formatting context, for what is beside floats: Taffy places it beside
/// them, and not its lines (`is_in_same_bfc` in its `compute_block_layout`).
pub(super) fn starts_context(tree: &UmbruchTree, id: NodeId) -> bool {
    let node = tree.node(id);
    let style = node.item_style.as_ref().unwrap_or(&node.style);
    node.is_item
        || style.display != taffy::Display::Block
        || style.item_is_table
        || style.overflow.x.is_scroll_container()
        || style.overflow.y.is_scroll_container()
        || style.contain.establishes_independent_formatting_context()
        || style.align_content.keyword != taffy::AlignContentKeyword::Normal
}

/// Whether a box has floats in its own formatting context that a box behind it can be beside: there is none in it that has
/// `clear: both` and is behind all of them.
fn has_open_floats(tree: &UmbruchTree, id: NodeId) -> bool {
    let in_flow = tree.nodes.children(id).filter(|&child| !node_is_out_of_flow(tree, child));
    in_flow.fold(false, |open, child| {
        let node = tree.node(child);
        if node.style.float.is_floated() {
            return true;
        }
        let inside = node.content == Content::Blocks && !starts_context(tree, child) && has_open_floats(tree, child);
        (open && node.style.clear != taffy::Clear::Both) || inside
    })
}

struct Extractor<'t, 'a, 'w> {
    tree: &'t mut UmbruchTree<'a, 'w>,
    flow: Flow,
    /// What the pages are that the flow is made for: the pages of the document, or the columns
    /// of a multi-column container.
    level: BreakLevel,
    /// The box whose content is made into a flow: `None` for the document (see [`Span::scope`]).
    scope: Option<NodeId>,
    /// Whether the box is a cell of a table row, or an item of a flex or grid container, which goes on where the row does.
    lane: bool,
    /// The rows and the flex and grid containers that can be split whose cells and items are no flows yet, with the level of the
    /// flow that they are in.
    rows: Vec<(NodeId, BreakLevel)>,
    /// Whether the document has pages that have a size. A container with columns is split over
    /// pages only then.
    paged: bool,
    /// Whether the document is one page, in which no page break is forced.
    single_page: bool,
    /// Whether the flow is the one of a footnote.
    note: bool,
    /// Whether the floats of the content of the container that is made into a flow are placed on
    /// the page: the container is split over pages, so the page that it is on is known.
    hoist: bool,
    /// Whether the flow is the one of a container that is split, and it or one that it is in, and is split with,
    /// has floats that are placed in its columns.
    floats_wait: bool,
    /// Whether there is a float beside the text in front of what is emitted.
    has_side_floats: bool,
    /// Whether a box with `clear: both` is behind all of these floats: nothing is beside them from there on.
    cleared: bool,
    /// The floats of the page that the container has so far.
    hoisted: Vec<(NodeId, FloatSide, u32)>,
    /// Whether a box with `column-span: all` in the boxes that are emitted now spans the columns
    /// of the container that the flow is made for: nothing between the two starts a formatting
    /// context of its own.
    spanning: bool,
    /// Whether the margins at the top ([`Inner::margin_outside`]) and at the bottom of the content whose flow is made next are
    /// outside of its box.
    margins_outside: (bool, bool),
    /// The spanners of the container so far (see [`Inner::spanners`]).
    spanners: Vec<(u32, NodeId)>,
    /// For the floats beside the text, the box in front that the property `page` applies to.
    named_in_front: HashMap<NodeId, NodeId>,
}

impl Extractor<'_, '_, '_> {
    /// The item from which on there are only boxes at the end of the document with nothing to be seen in them.
    fn blank_from(&self) -> usize {
        let mut first = None;
        let mut around = self.flow.root;
        // (the last box of a box that is no higher than what is in it, and so on)
        while self.is_open_at_the_end(around) {
            let mut last = None;
            for child in self.tree.nodes.children(around).collect::<Vec<_>>().into_iter().rev() {
                if !self.is_blank(child) {
                    last = Some(child);
                    break;
                }
                first = Some(child);
            }
            let Some(last) = last else { break };
            around = last;
        }
        let Some(span) = first.and_then(|id| self.tree.node(id).span.as_ref()) else { return usize::MAX };
        // what is in front of the box because of it
        let mut from = span.start as usize;
        while let Some(before) = from.checked_sub(1) {
            match self.flow.items[before] {
                Item::Break { kind, .. } if kind.is_forced() => break,
                Item::Break { .. } | Item::Gap { .. } | Item::Enter { .. } | Item::Clear { .. } => from = before,
                _ => break,
            }
        }
        // (a float of the page is called for in a box that has nothing else)
        if self.flow.items[from..].iter().any(|item| matches!(item, Item::Float { .. })) { usize::MAX } else { from }
    }

    /// Whether a box ends where the last box in it does, and is split like a block container.
    fn is_open_at_the_end(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        node.span.as_ref().is_some_and(|span| span.split)
            && (node.style.size.height.is_auto() || self.flow.open.contains(&id))
            && super::window::no_height(&node.style)
            && !self.tree.has_edge(id, false)
    }

    /// Whether nothing is to be seen of a box, and of what is in it.
    fn is_blank(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        let has_text = match node.content {
            Content::Blocks => false,
            Content::Inline => self.tree.inline_ctxs.get(node.entity).is_some_and(|ifc| !ifc.elements.is_empty()),
            _ => true,
        };
        // (a list item has a marker)
        let style = self.tree.computed_values.get(node.entity);
        let is_painted = style.is_some_and(|style| style.box_.display == Display::ListItem || !style.effects.box_shadow.is_empty());
        !has_text
            && !is_painted
            && node.atoms.is_empty()
            && node.style.display == taffy::Display::Block
            && node.columns.is_none()
            && node.span.as_ref().is_some_and(|span| span.anchored.is_none())
            && node.style.size.height.is_auto()
            && super::window::no_height(&node.style)
            && !self.tree.has_edge(id, true)
            && !self.tree.has_edge(id, false)
            && self.tree.nodes.children(id).all(|child| self.is_blank(child))
    }

    fn push(&mut self, item: Item) -> u32 {
        self.flow.items.push(item);
        self.flow.leaves.push(None);
        self.flow.items.len() as u32 - 1
    }

    fn extent(&mut self, from: Anchor, to: Anchor) -> NodeRef {
        self.flow.extents.push((from, to));
        NodeRef(self.flow.extents.len() as u32 - 1)
    }

    fn box_item(&mut self, from: Anchor, to: Anchor) -> u32 {
        let node = self.extent(from, to);
        self.push(Item::Box { node })
    }

    fn gap_item(&mut self, from: Anchor, to: Anchor) {
        let node = self.extent(from, to);
        self.push(Item::Gap { node });
    }

    /// Whether the flow is split over pages or columns that have a size. (The columns of a container are
    /// columns whether the document has pages or not.)
    fn fragmented(&self) -> bool {
        match self.level {
            BreakLevel::Page => self.paged && !self.single_page,
            BreakLevel::Column => true,
        }
    }

    /// Whether a box has a size of its own in the block direction, which a box that is split
    /// would not have.
    fn has_block_size(&self, id: NodeId) -> bool {
        let style = &self.tree.node(id).style;
        !style.size.height.is_auto()
            || !style.max_size.height.is_auto()
            || style.aspect_ratio.is_some()
            || self.has_basis(id)
    }

    /// Whether a box is an item of a column whose `flex-basis` is a height. (With `flex: 1`, it is zero.)
    fn has_basis(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        let basis = node.style.flex_basis.into_raw();
        let is_length = basis.tag() == taffy::CompactLength::LENGTH_TAG && basis.value() > 0.0;
        let parent = || self.flow.parents[self.tree.nodes.slot(id)].map(|parent| &self.tree.node(parent).style);
        node.is_item
            && is_length
            && parent().is_some_and(|style| style.display == taffy::Display::Flex && !super::lines::is_row(style.flex_direction))
    }

    /// Finds the boxes around everything that have a height, and are in the flow of the pages nevertheless ([`Flow::open`]).
    fn find_open_boxes(&mut self, page_height: f32) {
        let mut id = self.flow.root;
        // (the root and the body)
        for depth in 0.. {
            let node = self.tree.node(id);
            // (a paragraph with a height is a box of its own)
            let is_block = node.content == Content::Blocks
                && (node.style.display == taffy::Display::Block || (depth > 0 && self.tree.is_stack(id)));
            if !is_block || node.orthogonal || node.flow.is_vertical() || node.columns.is_some() {
                break;
            }
            let kids = self.in_flow_children(id);
            if self.has_block_size(id) || !super::window::no_height(&node.style) {
                let style = &node.style;
                let is_low = |height: taffy::CompactLength| {
                    height.is_auto() || height.uses_percentage() || (height.is_length_percentage_or_calc() && height.value() <= page_height)
                };
                let is_like_page = is_low(style.size.height.into_raw()) && is_low(style.max_size.height.into_raw()) && is_low(style.min_size.height.into_raw()) && style.aspect_ratio.is_none();
                // (what is higher than a box that clips it is not to be seen)
                let is_open = match depth {
                    0 => true,
                    1 => is_like_page || self.names_pages(id) || self.has_page_floats(id),
                    _ => is_like_page && !self.tree.clips(id),
                };
                if !is_open || (depth > 0 && kids.is_empty()) {
                    break;
                }
                self.flow.open.push(id);
            }
            let [kid] = kids[..] else { break };
            if self.tree.node(kid).style.float.is_floated() {
                break;
            }
            id = kid;
        }
    }

    /// Whether a box with a height is split: what is in it is made of boxes or lines that are below each other.
    fn splits_with_height(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        if !self.fragmented() || self.note || id == self.flow.root {
            return false;
        }
        if let Some(columns) = &node.columns {
            return !columns.spanned && self.splits_columns(id);
        }
        let is_table_part = matches!(self.display(id), Some(Display::TableRow | Display::TableCell | Display::TableCaption));
        match node.content {
            Content::Blocks => !is_table_part && self.kind_of_item(id) == LaneKind::Flow,
            Content::Inline => !is_table_part,
            Content::Replaced | Content::Table => false,
        }
    }

    /// Whether a box that does not start a formatting context has floats beside its text: the ones in front of it, or the ones in
    /// it, which it does not contain.
    fn meets_floats(&self, id: NodeId) -> bool {
        self.tree.side_floats
            && !starts_context(self.tree, id)
            && !self.tree.node(id).style.float.is_floated()
            && ((self.tree.node(id).own_floats && has_open_floats(self.tree, id))
                || (self.has_side_floats && !self.cleared && self.tree.node(id).style.clear != taffy::Clear::Both))
    }

    fn in_flow(&self, id: NodeId) -> bool {
        !node_is_out_of_flow(self.tree, id) && self.tree.node(id).style.display != taffy::Display::None
    }

    /// The children of a box that are part of the text: the floats are not (see `float_side`).
    fn in_flow_children(&self, id: NodeId) -> Vec<NodeId> {
        self.tree
            .nodes
            .children(id)
            .filter(|&child| self.in_flow(child) && self.float_side(child).is_none())
            .collect()
    }

    /// Where a box is placed on its page if it is a float: `float: top` or `float: bottom` takes a
    /// box that is between the blocks of a block container out of the text, and the paginator
    /// places it on a page like TeX does. A float is not one where the document has no pages or
    /// has one page that has the size of the content. There it is a block like the ones around
    /// it. In the content of a container with columns the float is placed in a column.
    ///
    /// The floats in the cells of a table and in the items of a flex or grid container are blocks, too: a row that is not split
    /// would have to take them to the page that it is on.
    fn float_side(&self, id: NodeId) -> Option<FloatSide> {
        if !self.fragmented() || self.lane || !self.in_flow(id) {
            return None;
        }
        let node = self.tree.node(id);
        if node.is_item || node.orthogonal || node.flow.is_vertical() {
            return None;
        }
        match self.tree.computed_values.get(node.entity)?.page.float {
            Float::None | Float::Left | Float::Right | Float::Footnote => None,
            Float::Top => Some(FloatSide::Top),
            Float::Bottom => Some(FloatSide::Bottom),
        }
    }

    /// Whether a float that is in the content of a container with columns belongs to the page
    /// instead of its column (`float-reference: page`), if the page is known.
    fn floats_on_page(&self, id: NodeId) -> bool {
        self.hoist
            && self.level == BreakLevel::Column
            && self
                .tree
                .computed_values
                .get(self.tree.node(id).entity)
                .is_some_and(|style| style.page.float_reference == FloatReference::Page)
    }

    fn display(&self, id: NodeId) -> Option<Display> {
        self.tree
            .computed_values
            .get(self.tree.node(id).entity)
            .map(|style| style.box_.display)
    }

    fn classify(&self, id: NodeId) -> Kind {
        // (one with a height that its content may not fill is split like one that has a `height`, but where that would keep
        // the boxes with `column-span: all` in it from their place, or take their pages from the ones with a `page`)
        let node = self.tree.node(id);
        let is_split = !self.spanning
            && !self.has_block_size(id)
            && !super::window::no_height(&node.style)
            && self.scope != Some(id)
            && !self.flow.open.contains(&id)
            && !node.orthogonal
            && !node.flow.is_vertical()
            && node.columns.is_none()
            && !self.tree.is_monolithic(id)
            && !self.meets_floats(id)
            && self.splits_with_height(id)
            && self.tree.may_exceed_content(id)
            && !(self.level == BreakLevel::Page && self.names_pages(id));
        if is_split { Kind::Fixed } else { self.kind_of_content(id) }
    }

    /// Whether there is a float for the page in a box. (Only the flow of the pages has those.)
    fn has_page_floats(&self, id: NodeId) -> bool {
        self.tree.nodes.children(id).any(|kid| self.float_side(kid).is_some() || self.has_page_floats(kid))
    }

    /// Whether there is a box in this one that is on pages with another name: only the flow of the pages has those.
    fn names_pages(&self, id: NodeId) -> bool {
        self.in_flow_children(id).into_iter().any(|kid| self.page_name(kid) != self.page_name(id) || self.names_pages(kid))
    }

    fn kind_of_content(&self, id: NodeId) -> Kind {
        let node = self.tree.node(id);
        if node.orthogonal || node.flow.is_vertical() {
            return Kind::Whole;
        }
        // (one that no page has room for is split all the same: what a page cuts off is lost)
        if self.tree.is_monolithic(id) && self.scope != Some(id) && id != self.flow.root {
            let splits = self.level == BreakLevel::Page && self.has_block_size(id) && self.splits_with_height(id);
            return if splits { Kind::Fixed } else { Kind::Whole };
        }
        // (the height of a table is the one of its rows, and what is split of a box with a height is the content of it)
        let ignores_height = node.content == Content::Table && node.columns.is_none() || self.scope == Some(id);
        if self.has_block_size(id) && !ignores_height && !self.flow.open.contains(&id) {
            return if self.splits_with_height(id) {
                Kind::Fixed
            } else if node.columns.is_none() && self.grid_may_split(id) {
                Kind::Container
            } else {
                Kind::Whole
            };
        }
        // A container with columns is one item in the flow that it is in: its content is a flow of
        // its own, which `emit_columns` makes.
        if node.columns.is_some() {
            let splits = self.splits_columns(id);
            return match super::window::no_height(&node.style) {
                _ if !splits => Kind::Whole,
                true => Kind::Container,
                false if self.splits_with_height(id) => Kind::Fixed,
                false => Kind::Whole,
            };
        }
        if self.fragmented() && id != self.flow.root && self.tree.is_stack(id) && !self.in_flow_children(id).is_empty() {
            return Kind::Stack;
        }
        // Any other grid or flex container is split like a table row is ([`super::lines`]).
        if self.grid_may_split(id) {
            return Kind::Container;
        }
        match node.content {
            Content::Replaced => Kind::Whole,
            Content::Inline => {
                let lines = self.tree.inline_ctxs.get(node.entity).is_some_and(|ifc| ifc.view(self.tree.break_points).break_points.len() >= 2);
                if lines { Kind::Paragraph } else { Kind::Whole }
            }
            Content::Table => {
                if !self.note && self.tree.table_kids(id).is_some() {
                    Kind::Table
                } else {
                    Kind::Whole
                }
            }
            Content::Blocks => {
                let display = self.display(id);
                let monolithic = display.is_some_and(|display| {
                    display.is_flex_or_grid()
                        || matches!(
                            display,
                            Display::TableRow | Display::TableCell | Display::TableCaption
                        )
                });
                // (the floats of the page count, too: they are taken out of a block that has nothing else,
                // which is empty then, and not laid out as the content of a box that is not split)
                let empty = !self.tree.nodes.children(id).any(|child| self.in_flow(child));
                if monolithic || empty {
                    Kind::Whole
                } else {
                    Kind::Block
                }
            }
        }
    }

    /// Whether a container with columns is split.
    fn splits_columns(&self, id: NodeId) -> bool {
        let Some(columns) = &self.tree.node(id).columns else { return false };
        match self.level {
            // (a container with spanners that is split over pages here has them laid out as the
            // rest of its content, in its columns: see `emit_columns`)
            // (in a cell they span the columns, as in a cell that is not split)
            BreakLevel::Page => self.paged && !(self.lane && columns.spanned),
            // (a cut says which floats wait for a column for one of the containers that it is in)
            BreakLevel::Column => !columns.spanned && !(self.floats_wait && self.has_column_floats(id)),
        }
    }

    /// Whether the content of a container with columns has floats that are placed in its columns.
    fn has_column_floats(&self, container: NodeId) -> bool {
        self.tree.nodes.children(container).any(|child| {
            if self.float_side(child).is_some() {
                return !self.floats_on_page(child);
            }
            self.in_flow(child) && self.classify(child).is_split() && self.has_column_floats(child)
        })
    }

    /// Whether a grid or a flex container is split between its lines, and in them.
    fn grid_may_split(&self, id: NodeId) -> bool {
        if !self.fragmented() || id == self.flow.root {
            return false;
        }
        let node = self.tree.node(id);
        if node.content != Content::Blocks || !matches!(self.display(id), Some(Display::Grid | Display::Flex)) {
            return false;
        }
        // (the columns of a container with a height are filled in turn: they are not lines that are below each other)
        let has_height = self.has_block_size(id) || !super::window::no_height(&node.style);
        let in_columns = node.style.display == taffy::Display::Flex
            && !super::lines::is_row(node.style.flex_direction)
            && node.style.flex_wrap != taffy::FlexWrap::NoWrap;
        !(has_height && in_columns) && !self.in_flow_children(id).is_empty()
    }

    /// The last (first) in-flow box in a box, which the `break-after` (`break-before`) of its
    /// parent propagates to.
    /// https://www.w3.org/TR/css-break-3/#break-propagation
    fn edge_kid(&self, id: NodeId, last: bool) -> Option<NodeId> {
        let node = self.tree.node(id);
        // breaks inside a container with columns are breaks between its columns, except the ones
        // of a spanner at its edge, which is not in a column
        if node.columns.is_some() {
            // (a container that is split has no spanners, see `emit_columns`)
            if self.classify(id) == Kind::Container {
                return None;
            }
            return self.edge_spanner(id, last);
        }
        let kids: Vec<NodeId> = match node.content {
            Content::Blocks => self.in_flow_children(id),
            Content::Table => node.table.iter().flat_map(|table| table.boxes.iter().copied()).collect(),
            _ => return None,
        };
        if last { kids.last().copied() } else { kids.first().copied() }
    }

    /// The kid of a container with columns that has a spanner at the edge of its content, if
    /// there is one: the breaks of the spanner propagate out of the container, through it.
    fn edge_spanner(&self, container: NodeId, last: bool) -> Option<NodeId> {
        if self.tree.node(container).content != Content::Blocks {
            return None;
        }
        let edge = |id: NodeId| {
            let kids = self.in_flow_children(id);
            if last { kids.last().copied() } else { kids.first().copied() }
        };
        let kid = edge(container)?;
        let mut id = kid;
        loop {
            if self.is_spanner(id) {
                return Some(kid);
            }
            if !self.passes_spanners(id) {
                return None;
            }
            id = edge(id)?;
        }
    }

    /// Whether all the items of a flex container are in one line that is a row: a break in front of
    /// one of them is in front of the line.
    /// https://www.w3.org/TR/css-flexbox-1/#pagination
    fn is_one_line(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        node.content == Content::Blocks
            && node.columns.is_none()
            && self.display(id) == Some(Display::Flex)
            && node.style.flex_wrap == taffy::FlexWrap::NoWrap
            && super::lines::is_row(node.style.flex_direction)
    }

    fn breaks_of(&self, mut id: NodeId, after: bool) -> Breaks {
        let mut breaks = Breaks::default();
        loop {
            if let Some(style) = self.tree.computed_values.get(self.tree.node(id).entity) {
                let value = if after { style.page.break_after } else { style.page.break_before };
                breaks.add(value, self.flow.rtl);
            }
            if self.is_one_line(id) {
                for item in self.in_flow_children(id) {
                    breaks.merge(self.breaks_of(item, after));
                }
                return breaks;
            }
            match self.edge_kid(id, after) {
                Some(kid) => id = kid,
                None => return breaks,
            }
        }
    }

    fn page_name(&self, id: NodeId) -> Option<Arc<str>> {
        self.tree.computed_values.get(self.tree.node(id).entity)?.page.page.0.clone()
    }

    /// Whether the property `page` applies to a box in the flow: to the ones that there are breaks
    /// between two of (class A of CSS Fragmentation 3, 4.1), so not to a float, a table cell or an
    /// item of a flex or grid container.
    fn has_page_name(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        !node.is_item && !node.style.float.is_floated() && self.display(id) != Some(Display::TableCell)
    }

    /// The first (last) box in a box that the property `page` applies to.
    fn named_kid(&self, id: NodeId, last: bool) -> Option<NodeId> {
        let node = self.tree.node(id);
        if let Some(table) = node.table.as_deref() {
            return if last { table.boxes.last().copied() } else { table.boxes.first().copied() };
        }
        if node.content != Content::Blocks {
            return None;
        }
        let mut kids = self.tree.nodes.children(id).filter(|&kid| {
            self.in_flow(kid) && self.float_side(kid).is_none() && self.has_page_name(kid)
        });
        if last { kids.next_back() } else { kids.next() }
    }

    /// The start page value (end page value) of a box: the name of the page that it starts (ends)
    /// on, which the first (last) box in it says if there is one. The names in a box that is not
    /// split and in a container with columns do not change the page: it ends on one of the name
    /// that it starts on.
    /// https://www.w3.org/TR/css-page-3/#using-named-pages
    fn page_value(&self, mut id: NodeId, mut last: bool) -> Option<Arc<str>> {
        loop {
            last &= !matches!(self.classify(id), Kind::Whole | Kind::Container | Kind::Fixed);
            match self.named_kid(id, last) {
                Some(kid) => id = kid,
                None => return self.page_name(id),
            }
        }
    }

    /// The names of the pages that the leaves of the flow start, see [`Flow::names`].
    fn leaf_names(&self) -> HashMap<usize, Arc<str>> {
        let nodes = 0..self.tree.nodes.len();
        if nodes.into_iter().all(|index| self.page_name(self.tree.nodes.id_at(index)).is_none()) {
            return HashMap::default();
        }
        let leaves = self.flow.leaves.iter().enumerate();
        leaves.filter_map(|(item, leaf)| Some((item, self.leaf_name((*leaf)?)?))).collect()
    }

    fn leaf_name(&self, leaf: NodeId) -> Option<Arc<str>> {
        let parent = self.flow.parents[self.tree.nodes.slot(leaf)];
        let Some(parent) = parent.filter(|_| !self.has_page_name(leaf)) else {
            return self.page_value(leaf, false);
        };
        // A box that the property does not apply to is on the page of the text in front of it, or
        // of the text behind it if it is the first one.
        match self.named_in_front.get(&leaf) {
            Some(&before) => self.page_value(before, true),
            None => self.page_value(parent, false),
        }
    }

    /// Whether the name of the page changes between two boxes, which forces a page break. (Page names
    /// do not change the pages of a container with columns or of a cell: the page that continues it
    /// is not one of another name.)
    fn changes_page_name(&self, before: NodeId, after: NodeId) -> bool {
        self.level == BreakLevel::Page
            && !self.lane
            && self.has_page_name(before)
            && self.has_page_name(after)
            && self.page_value(before, true) != self.page_value(after, false)
    }

    /// The values that the break between two boxes that follow each other has.
    fn breaks_between(&self, before: NodeId, after: NodeId, avoid: Avoid) -> Breaks {
        let mut breaks = self.breaks_of(before, true);
        breaks.merge(self.breaks_of(after, false));
        breaks.forced_page |= self.changes_page_name(before, after);
        breaks.avoid_page |= avoid.page;
        breaks.avoid_column |= avoid.column;
        breaks
    }

    /// The kind of the break between two boxes that follow each other, and the level of the
    /// value that decides it. A value of the other level than the one of the flow is no break
    /// there, and the kernel knows it from the level.
    fn break_kind(&self, before: NodeId, after: NodeId, avoid: Avoid) -> (BreakKind, BreakLevel) {
        self.kind().break_kind(self.breaks_between(before, after, avoid))
    }

    fn kind(&self) -> FlowKind {
        FlowKind { level: self.level, lane: self.lane, single_page: self.single_page }
    }

    /// The breaks that are to be avoided inside of a box, with the ones that a box around it (`avoid`) asks to avoid.
    fn avoided_inside(&self, id: NodeId, avoid: Avoid) -> Avoid {
        let Some(style) = self.tree.computed_values.get(self.tree.node(id).entity) else { return avoid };
        let inside = style.page.break_inside;
        Avoid { page: avoid.page || inside.avoids_page(), column: avoid.column || inside.avoids_column() }
    }

    fn push_break(&mut self, before: NodeId, after: NodeId, avoid: Avoid) -> BreakKind {
        self.push_breaks(self.breaks_between(before, after, avoid))
    }

    fn push_breaks(&mut self, breaks: Breaks) -> BreakKind {
        let (kind, level) = self.kind().break_kind(breaks);
        self.push(Item::Break { kind, level });
        kind
    }

    /// The break between two boxes that are better on one page, though the document does not ask for it. What it asks for
    /// weighs more.
    fn push_unwanted_break(&mut self, before: NodeId, after: NodeId, avoid: Avoid) -> BreakKind {
        let (kind, level) = match self.break_kind(before, after, avoid) {
            (BreakKind::Allowed, level) => (BreakKind::Unwanted, level),
            other => other,
        };
        self.push(Item::Break { kind, level });
        kind
    }

    /// Emits the items of a box and sets its span.
    fn emit(&mut self, id: NodeId, parent: Option<NodeId>, avoid: Avoid) {
        if !self.note {
            self.flow.parents[self.tree.nodes.slot(id)] = parent;
        }
        let start = self.flow.items.len() as u32;
        let kind = match self.classify(id) {
            // (its lines are beside floats that are not in the flow of its content, or the other way around)
            Kind::Fixed if self.meets_floats(id) => Kind::Whole,
            kind => kind,
        };
        let avoid = self.avoided_inside(id, avoid);
        let mut kids = vec![];
        match kind {
            Kind::Whole => {
                let item = self.box_item(Anchor::Top(id), Anchor::Bottom(id));
                self.flow.leaves[item as usize] = Some(id);
            }
            Kind::Container | Kind::Fixed => {
                let item = self.push(Item::Container {
                    node: self.tree.nodes.box_ref(id),
                    avoid_inside: avoid.at(self.level),
                });
                self.flow.leaves[item as usize] = Some(id);
                self.mark_container(id, kind == Kind::Fixed, None);
            }
            Kind::Paragraph => {
                let page = self.tree.computed_values.get(self.tree.node(id).entity).map(|style| &style.page);
                let (orphans, widows) = page.map_or((2, 2), |page| (page.orphans, page.widows));
                self.box_item(Anchor::Top(id), Anchor::ContentTop(id));
                let paragraph = ParId(self.flow.paragraphs.len() as u32);
                self.flow.paragraphs.push(id);
                let item = self.push(Item::Paragraph {
                    id: paragraph,
                    orphans: orphans as u32,
                    widows: widows as u32,
                    avoid_inside: avoid.at(self.level),
                });
                self.flow.leaves[item as usize] = Some(id);
                self.box_item(Anchor::ContentBottom(id), Anchor::Bottom(id));
            }
            Kind::Table => {
                self.emit_table(id, avoid, &mut kids);
                // the out-of-flow children of the table are anchored to its start
                for child in self.tree.nodes.children(id).collect::<Vec<_>>() {
                    if !self.in_flow(child) {
                        self.tree.node_mut(child).span = Some(Span {
                            start,
                            end: start + 1,
                            kids: vec![],
                            split: false,
                            anchored: Some(ItemSide::Front),
                            scope: self.scope,
                        });
                    }
                }
            }
            Kind::Block | Kind::Stack => {
                // The margins collapse through the edges of a box that has none: they are no content that
                // ends the margins at the top of a page (`UmbruchTree::start_edge` for the layout).
                let edges = [true, false].map(|top| parent.is_none() || !self.has_no_edge(id, top));
                self.edge_item(edges[0], Anchor::Top(id), Anchor::ContentTop(id));
                let mut end = Anchor::ContentTop(id);
                self.emit_blocks(id, avoid, &mut end, &mut kids);
                let is_open = self.flow.open.contains(&id);
                self.gap_item(end, if is_open { Anchor::OpenBottom(id) } else { Anchor::ContentBottom(id) });
                // (the floats of the page itself reach as far as they do: nothing is below them)
                if self.tree.side_floats && parent.is_some() && self.contains_floats(id) {
                    self.push(Item::Contain);
                }
                self.edge_item(edges[1], Anchor::ContentBottom(id), Anchor::Bottom(id));
            }
        }
        let end = self.flow.items.len() as u32;
        self.tree.node_mut(id).span = Some(Span {
            start,
            end,
            kids,
            split: kind.is_split(),
            anchored: None,
            scope: self.scope,
        });
        // the header rows of a table are repeated where a page goes on inside of the table
        if let Some(rows) = self.tree.node(id).table.as_ref().filter(|_| kind == Kind::Table).map(|table| table.rows_items.clone()) {
            if let Some(header) = self.tree.repeated_header(id) {
                if let Some(header_end) = self.tree.node(header).span.as_ref().map(|span| span.end) {
                    let node = self.extent(Anchor::Top(header), Anchor::Bottom(header));
                    self.flow.repeats.push(umbruch_paginate::Repeat {
                        from: header_end as usize,
                        to: rows.end as usize,
                        node,
                        footer: false,
                    });
                }
            }
            // the footer rows of a table are repeated behind the last row of the pages in front
            // of the one that has them
            if let Some(footer) = self.tree.repeated_footer(id) {
                if let Some(footer_start) = self.tree.node(footer).span.as_ref().map(|span| span.start) {
                    let node = self.extent(Anchor::Top(footer), Anchor::Bottom(footer));
                    self.flow.repeats.push(umbruch_paginate::Repeat {
                        from: rows.start as usize,
                        to: footer_start as usize,
                        node,
                        footer: true,
                    });
                }
            }
        }
    }

    /// Says that a container with columns, or a grid or a flex container, is split in the flow, or a box with a height (`own`).
    /// `given`: the container is as high as the one that it is in makes it.
    fn mark_container(&mut self, id: NodeId, own: bool, given: Option<super::lines::Given>) {
        // (the page of a container in the content of another one is known if the one of that is)
        // (not in a cell: a row that is not split is laid out as a whole, with the floats)
        let hoists = !self.lane && (self.level == BreakLevel::Page || self.hoist);
        let floats_around = self.floats_wait;
        if let Some(columns) = self.tree.node_mut(id).columns.as_mut().filter(|_| !own) {
            columns.splittable = true;
            columns.hoists = hoists;
            columns.floats_around = floats_around;
            return;
        }
        let may_force = !self.single_page && self.forces_break(id, self.level);
        let fixed = given.is_some() || (!own && (self.has_block_size(id) || self.tree.has_height(id)));
        let fixed_rows = fixed || (!own && self.tree.has_fixed_rows(id));
        let lines = LinesNode { flow: self.kind(), fixed_rows, may_force, own, fixed, given };
        self.tree.node_mut(id).lines = Some(Box::new(lines));
        self.rows.push((id, self.level));
    }

    /// The children of a block container or of a stack: the breaks and gaps between them, and their items.
    /// `end` is where the box in front of the first one ends, and where the last one does.
    fn emit_blocks(&mut self, id: NodeId, avoid: Avoid, end: &mut Anchor, kids: &mut Vec<NodeId>) {
        let mut previous: Option<NodeId> = None;
        // the last box that has a page name, which is not the one in front if that is a float
        let mut named: Option<NodeId> = None;
        // whether the box in front is a spanner: the margin of the next one is kept, as behind a
        // forced break, and does not collapse with the one of the spanner
        let mut after_spanner = false;
        let children = self.tree.nodes.children(id).collect::<Vec<_>>();
        for (index, &child) in children.iter().enumerate() {
            if let Some(side) = self.float_side(child) {
                // A float is called for here: the item says where, and the box is not part of the
                // box tree of the text any more (the paginator places it on a page, which is
                // laid out on its own).
                self.tree.nodes.remove_child(id, child);
                if self.floats_on_page(child) {
                    // called for here, placed by the page: the item is where the container's
                    // fragment calls for it
                    self.hoisted.push((child, side, self.flow.items.len() as u32));
                } else {
                    self.push(Item::Float { node: self.tree.nodes.box_ref(child), side });
                }
                continue;
            }
            if !self.in_flow(child) {
                // out of the flow: shown on the page of the end of the item in front of it, or of the start of the first one
                let in_front = self.flow.items.len() as u32;
                let side = if in_front == 0 { ItemSide::Front } else { ItemSide::Behind };
                let anchor = in_front.saturating_sub(1);
                self.tree.node_mut(child).span = Some(Span {
                    start: anchor,
                    end: anchor + 1,
                    kids: vec![],
                    split: false,
                    anchored: Some(side),
                    scope: self.scope,
                });
                continue;
            }
            if self.spanning && self.level == BreakLevel::Column && self.is_spanner(child) {
                // The spanner splits the content into the lines of columns in front of it and
                // behind it: a forced break between columns is in its place, and it is laid out
                // for the width of the container on its own.
                let at = self.push(Item::Break { kind: BreakKind::Forced, level: BreakLevel::Column });
                self.tree.node_mut(child).span = Some(Span { start: at, end: at + 1, kids: vec![], split: false, anchored: Some(ItemSide::Front), scope: self.scope });
                self.spanners.push((at, child));
                after_spanner = true;
                previous = None;
                // (what follows the spanner in its box is measured from nothing: the spanner is
                // not in the columns)
                *end = Anchor::ContentBottom(id);
                continue;
            }
            let floated = self.tree.node(child).style.float.is_floated();
            if self.tree.node(child).is_item && self.tree.fits_content(id, child) {
                self.flow.fitted.push(Fit::Width(child));
            }
            // (what an item grows or shrinks to depends on the height of its container)
            let has_flexible_item = || self.tree.node(child).is_item && self.flow.open.contains(&id);
            if self.tree.node(id).is_own_lane() && self.tree.has_percent_height(child) || has_flexible_item() {
                self.flow.fitted.push(Fit::Height(child));
            }
            let before = previous;
            let forced = after_spanner || previous.is_some_and(|before| {
                let mut breaks = self.breaks_between(before, child, avoid);
                breaks.forced_page |= named.is_some_and(|named| named != before && self.changes_page_name(named, child));
                self.push_breaks(breaks).is_forced()
            });
            after_spanner = false;
            if self.has_page_name(child) {
                named = Some(child);
            } else if let Some(named) = named {
                self.named_in_front.insert(child, named);
            }
            // what the box is for the floats beside the text, if there may be some
            let mut enters = false;
            if floated {
                // A float beside the text does not move the text behind it down: the text goes on from
                // where it was in front of it. The margin of the float at the top is kept at the top of a
                // page (it is not adjoining the break, as it does not collapse with anything; see
                // `UmbruchTree::enter`), as a box of its own.
                if forced {
                    // (the margin in front of a forced break is truncated)
                    let next = self.next_in_flow(&children[index + 1..]);
                    *end = next.map_or(Anchor::ContentBottom(id), Anchor::MarginTop);
                }
                let behind = if forced { *end } else { Anchor::Behind { before: self.in_front(before, *end), parent: id } };
                let gap = self.extent(*end, behind);
                self.push(Item::FloatStart { node: self.tree.nodes.box_ref(child), gap });
                (self.has_side_floats, self.cleared) = (true, false);
                match self.scope.filter(|_| self.lane) {
                    Some(cell) => self.tree.lane_floats.push((child, cell)),
                    None => self.tree.flow_floats.push(child),
                }
                self.box_item(Anchor::MarginTop(child), Anchor::Top(child));
            } else {
                // (CSS Fragmentation 3, 5.2: the margin in front of a forced break is
                // truncated, the one behind it is kept)
                self.gap_item(if forced { Anchor::MarginTop(child) } else { *end }, Anchor::Top(child));
                let node = self.tree.node(child);
                if self.tree.side_floats {
                    enters = starts_context(self.tree, child);
                    let node_ref = self.tree.nodes.box_ref(child);
                    if enters {
                        self.push(Item::Enter { node: node_ref });
                    } else if self.has_side_floats && (node.style.clear != taffy::Clear::None || node.content == Content::Inline) {
                        self.push(Item::Clear { node: node_ref });
                    }
                }
            }
            // the boxes in a box that starts a formatting context of its own do not span the
            // columns
            let spanning = self.spanning;
            self.spanning = spanning && self.passes_spanners(child);
            // (and what is in it is beside no floats but the ones in it)
            self.cleared |= !floated && self.tree.node(child).style.clear == taffy::Clear::Both;
            let (around, cleared) = (self.has_side_floats, self.cleared);
            self.has_side_floats = around && !floated && !enters;
            self.emit(child, Some(id), avoid);
            self.has_side_floats |= around;
            if enters {
                self.has_side_floats = around;
            }
            if enters || floated {
                self.cleared = cleared;
            }
            self.spanning = spanning;
            if floated {
                self.gap_item(Anchor::Bottom(child), Anchor::MarginBottom(child));
                self.push(Item::FloatEnd);
            } else {
                *end = Anchor::Bottom(child);
                if enters {
                    self.push(Item::Leave);
                } else if self.tree.side_floats && self.leaves_floats(child) {
                    (self.has_side_floats, self.cleared) = (true, false);
                    self.push(Item::Floats { node: self.tree.nodes.box_ref(child) });
                }
            }
            previous = Some(child);
            kids.push(child);
        }
    }

    /// Whether a box has nothing at its top (its bottom), and its margins are not kept apart from the ones
    /// in it.
    fn has_no_edge(&self, id: NodeId, top: bool) -> bool {
        let node = self.tree.node(id);
        !self.tree.has_edge(id, top)
            && !starts_context(self.tree, id)
            && node.columns.is_none()
            && node.style.size.height.is_auto()
            && super::window::no_height(&node.style)
    }

    fn edge_item(&mut self, is_box: bool, from: Anchor, to: Anchor) {
        if is_box {
            self.box_item(from, to);
        } else {
            self.gap_item(from, to);
        }
    }

    /// The box that the text in front of a float ends with, if it ends with one of the same parent.
    fn in_front(&self, previous: Option<NodeId>, end: Anchor) -> Option<NodeId> {
        match end {
            Anchor::Bottom(before) => Some(before),
            _ => previous.filter(|&previous| !self.tree.node(previous).style.float.is_floated()),
        }
    }

    /// Whether a box is as high as the floats in it reach.
    fn contains_floats(&self, id: NodeId) -> bool {
        self.tree.node(id).style.float.is_floated() || starts_context(self.tree, id)
    }

    /// Whether a box that is not split has floats that it does not contain.
    fn leaves_floats(&self, id: NodeId) -> bool {
        matches!(self.classify(id), Kind::Whole | Kind::Fixed)
            && self.tree.node(id).content == Content::Blocks
            && self.tree.node(id).columns.is_none()
            && has_open_floats(self.tree, id)
    }

    /// The first of the boxes that is in the flow of the text, and not a float: the one that the
    /// text behind a float goes on with.
    fn next_in_flow(&self, siblings: &[NodeId]) -> Option<NodeId> {
        siblings.iter().copied().find(|&sibling| {
            self.float_side(sibling).is_none() && self.in_flow(sibling) && !self.tree.node(sibling).style.float.is_floated()
        })
    }

    /// Whether a box spans the columns of the container whose content it is in, if nothing between
    /// the two starts a formatting context: an in-flow block-level box with `column-span: all`.
    /// https://www.w3.org/TR/css-multicol-1/#column-span
    fn is_spanner(&self, id: NodeId) -> bool {
        let node = self.tree.node(id);
        if node.orthogonal || node.flow.is_vertical() || !self.in_flow(id) || self.float_side(id).is_some() {
            return false;
        }
        self.tree.computed_values.get(node.entity).is_some_and(|style| {
            style.layout.column_span == ColumnSpan::All
                && matches!(
                    style.box_.display,
                    Display::Block | Display::ListItem | Display::Flex | Display::Grid | Display::Table
                )
        })
    }

    /// Whether the boxes with `column-span: all` in a box of the content of a container with
    /// columns span its columns: the box is a block that is split between its kids, it does not
    /// start a formatting context of its own (`overflow`), and it is not the containing block of
    /// boxes with `position: fixed` (`transform`).
    fn passes_spanners(&self, id: NodeId) -> bool {
        if self.kind_of_content(id) != Kind::Block {
            return false;
        }
        // (a container whose columns are in rows around its own spanners is a formatting context
        // of its own, too)
        self.tree.computed_values.get(self.tree.node(id).entity).is_some_and(|style| {
            let visible = |overflow| matches!(overflow, Overflow::Visible | Overflow::Clip);
            visible(style.box_.overflow_x)
                && visible(style.box_.overflow_y)
                && style.effects.transform.0.is_empty()
                && !style.box_.columns_in_rows
        })
    }

    /// Whether the content of a container with columns has a spanner.
    fn has_spanners(&mut self, container: NodeId) -> bool {
        if self.tree.node(container).content != Content::Blocks {
            return false;
        }
        let level = std::mem::replace(&mut self.level, BreakLevel::Column);
        let mut stack = vec![container];
        let mut found = false;
        while let Some(id) = stack.pop() {
            for child in self.in_flow_children(id) {
                if self.is_spanner(child) {
                    found = true;
                    break;
                }
                if self.passes_spanners(child) {
                    stack.push(child);
                }
            }
            if found {
                break;
            }
        }
        self.level = level;
        found
    }

    /// The contents of the table rows and of the grids and flex containers that can be split and of all containers with columns,
    /// which are no part of the flow of the page.
    fn emit_contents(&mut self) {
        // What is in a flow is behind it: whether it is split is known once the content around it is a flow.
        let mut order = vec![];
        self.emit_lanes(&mut order);
        let ids: Vec<NodeId> = self.tree.nodes.ids().collect();
        let with_columns: Vec<NodeId> = ids.iter().copied().filter(|&id| self.tree.node(id).columns.is_some()).collect();
        if !with_columns.is_empty() {
            let mut parents: HashMap<NodeId, NodeId> = HashMap::default();
            for id in ids {
                let node = self.tree.node(id);
                parents.extend(self.tree.nodes.children(id).chain(node.atoms.iter().copied()).map(|kid| (kid, id)));
            }
            let depth = |&id: &NodeId| {
                let around = std::iter::successors(Some(id), |id| parents.get(id).copied());
                around.filter(|&id| self.tree.node(id).columns.is_some()).count()
            };
            let mut containers: Vec<(usize, NodeId)> = with_columns.iter().map(|id| (depth(id), *id)).collect();
            containers.sort_by_key(|&(depth, _)| depth);
            for (_, id) in containers {
                self.emit_columns(id);
                order.push(id);
                self.emit_lanes(&mut order);
            }
        }
        // (the numbers of the items in a container are among the ones of the container that it is in)
        for id in order.into_iter().rev() {
            let Some(mut inner) = self.tree.take_content(id) else { continue };
            let content_of = |container| self.tree.content_of(self.tree.nodes.id_for_box(container));
            // (rows, and grids and flex containers, count as one item)
            let columns_of = |container| content_of(container).filter(|_| self.tree.node(self.tree.nodes.id_for_box(container)).lines.is_none());
            let numbering = Numbering::new(&inner.items, |container| columns_of(container).map_or(1, |inner| inner.numbering.len()));
            let steady = inner.repeats.is_empty()
                && inner.items.iter().all(|item| match *item {
                    Item::Box { .. } | Item::Gap { .. } | Item::Break { .. } | Item::Paragraph { .. } => true,
                    Item::Container { node, .. } => {
                        self.tree.flows_in(self.tree.nodes.id_for_box(node)).iter().all(|inner| inner.steady)
                    }
                    _ => false,
                });
            let has_rows = inner.items.iter().any(|item| match *item {
                Item::Container { node, .. } => {
                    let container = self.tree.node(self.tree.nodes.id_for_box(node));
                    container.rows.is_some() || container.lines.is_some() || content_of(node).is_some_and(|inner| inner.has_rows)
                }
                _ => false,
            });
            let forced = self.forced_breaks(&inner);
            let content = Rc::make_mut(&mut inner);
            (content.numbering, content.steady, content.has_rows, content.forced) = (numbering, steady, has_rows, forced);
            self.tree.set_content(id, inner);
        }
    }

    /// See [`Inner::forced`]. (What is in the containers of the flow is known.)
    fn forced_breaks(&self, inner: &Inner) -> (bool, bool) {
        let mut found = (false, false);
        for item in &inner.items {
            match *item {
                Item::Break { kind, level } if kind.is_forced() => match level {
                    BreakLevel::Page => found.0 = true,
                    BreakLevel::Column => found.1 = true,
                },
                Item::Container { node, .. } => {
                    let id = self.tree.nodes.id_for_box(node);
                    let lines = self.tree.node(id).lines.as_ref();
                    if let Some(content) = self.tree.content_of(id).filter(|_| lines.is_none()) {
                        // (the column breaks in a container with columns are its own)
                        found.0 |= content.forced.0;
                    } else if let Some(rows) = &self.tree.node(id).rows {
                        for content in rows.cells.iter().filter_map(|cell| self.tree.content_of(cell.node)) {
                            found = (found.0 | content.forced.0, found.1 | content.forced.1);
                        }
                        for (_, level) in rows.rows.iter().map(|row| row.before).filter(|(kind, _)| kind.is_forced()) {
                            let of_level = if level == BreakLevel::Page { &mut found.0 } else { &mut found.1 };
                            *of_level = true;
                        }
                    } else {
                        found.0 |= lines.is_some_and(|lines| lines.may_force);
                    }
                }
                _ => {}
            }
        }
        found
    }

    /// Whether a box in a grid or a flex container has a forced break in front of it or behind it.
    fn forces_break(&self, id: NodeId, level: BreakLevel) -> bool {
        self.tree.nodes.children(id).any(|child| {
            let style = self.tree.computed_values.get(self.tree.node(child).entity);
            let forces = |value: Break| value.forces_page() || (level == BreakLevel::Column && value.forces_column());
            style.is_some_and(|style| forces(style.page.break_before) || forces(style.page.break_after)) || self.forces_break(child, level)
        })
    }

    /// The cells of the rows and the items of the flex and grid containers that were emitted, as flows of their own, and what is
    /// in them. `order` is the one that the flows are made in.
    fn emit_lanes(&mut self, order: &mut Vec<NodeId>) {
        while let Some((container, level)) = self.rows.pop() {
            (self.level, self.lane) = (level, true);
            let rows = self.tree.node(container).rows.clone();
            let own = self.tree.node(container).is_own_lane();
            for (index, cell) in self.tree.lanes_of(container).into_iter().enumerate() {
                // (a cell is in its first row)
                let parent = rows.as_ref().map_or(container, |rows| rows.rows[rows.cells[index].rows.0].node);
                if !own {
                    self.flow.parents[self.tree.nodes.slot(cell)] = Some(parent);
                }
                // (what the boxes around the row avoid, the row does)
                let avoid = self.avoided_inside(cell, Avoid::default());
                let mut lane = LaneNode::default();
                let given = if own || rows.is_some() { None } else { self.tree.gives_height(container, cell) };
                if own {
                    // (a container with columns is split as one without a height is)
                    let has_columns = self.tree.node(cell).columns.is_some();
                    (lane.kind, lane.fixed) = (if has_columns { LaneKind::Nested } else { LaneKind::Flow }, true);
                } else if rows.is_some() {
                    lane.kind = if self.is_flow_in_cell(cell) { LaneKind::Flow } else { LaneKind::Whole };
                } else {
                    lane.kind = self.kind_of_item(cell);
                    if given.is_some() && lane.kind == LaneKind::Flow && self.tree.shares_height(cell) && self.grid_may_split(cell) {
                        lane.kind = LaneKind::Nested;
                    }
                    // (one that is no higher than its content is split, but is not as high as the others beside it)
                    let limited = self.tree.node(cell).limits.as_ref().is_some_and(|limits| limits.stops_stretching());
                    let has_given = given.is_some() && lane.kind == LaneKind::Nested && self.tree.node(cell).columns.is_none();
                    lane.fixed = self.tree.has_height(cell) || self.has_block_size(cell) || limited || has_given;
                    lane.avoid = avoid.at(level);
                    lane.breaks = (self.breaks_of(cell, false), self.breaks_of(cell, true));
                }
                let kind = lane.kind;
                self.tree.node_mut(cell).lane = Some(Box::new(lane));
                match kind {
                    LaneKind::Whole => {}
                    LaneKind::Nested => self.mark_container(cell, false, given),
                    LaneKind::Flow => {
                        let node = self.tree.node(cell);
                        let collapses = own && node.content == Content::Blocks && !starts_context(self.tree, cell);
                        let margin_outside = collapses && !self.tree.has_edge(cell, true);
                        // (as in Taffy, for which a `min-height` makes no difference: the layouts have to agree)
                        let is_auto = node.style.size.height.is_auto() && node.style.aspect_ratio.is_none();
                        self.margins_outside = (margin_outside, collapses && is_auto && !self.tree.has_edge(cell, false));
                        let inner = self.emit_flow(cell, avoid);
                        // (an item with nothing in it is as high as its container has it)
                        if let Some(lane) = self.tree.node_mut(cell).lane.as_mut().filter(|_| rows.is_none() && inner.items.is_empty()) {
                            (lane.only_stretched, lane.fixed) = (!lane.fixed, true);
                        }
                        self.tree.set_content(cell, Rc::new(Inner { margin_outside, ..inner }));
                        order.push(cell);
                    }
                }
            }
            (self.level, self.lane) = (BreakLevel::Page, false);
        }
    }

    /// Whether the content of a cell of a table row is split: what is not made of blocks or lines that are below each other is
    /// on one page.
    fn is_flow_in_cell(&self, cell: NodeId) -> bool {
        let node = self.tree.node(cell);
        !node.orthogonal
            && !node.flow.is_vertical()
            && match node.content {
                Content::Blocks => node.style.display == taffy::Display::Block,
                Content::Inline => self.classify(cell) == Kind::Paragraph,
                Content::Replaced | Content::Table => false,
            }
    }

    /// How an item of a flex or grid container is split. (One with a height is, too, if it is higher than the page.)
    fn kind_of_item(&self, item: NodeId) -> LaneKind {
        let node = self.tree.node(item);
        if node.orthogonal || node.flow.is_vertical() {
            return LaneKind::Whole;
        }
        if node.columns.is_some() {
            return if matches!(self.classify(item), Kind::Container | Kind::Fixed) { LaneKind::Nested } else { LaneKind::Whole };
        }
        let children = || !self.in_flow_children(item).is_empty();
        match node.content {
            Content::Replaced => LaneKind::Whole,
            Content::Table if self.classify(item) == Kind::Table => LaneKind::Flow,
            Content::Table => LaneKind::Whole,
            Content::Inline => {
                let ifc = self.tree.inline_ctxs.get(node.entity);
                let lines = ifc.is_some_and(|ifc| ifc.view(self.tree.break_points).break_points.len() >= 2);
                // (one line is not split, but the box around nothing is)
                if lines || self.has_block_size(item) || !self.tree.has_lines(item) { LaneKind::Flow } else { LaneKind::Whole }
            }
            Content::Blocks => match node.style.display {
                taffy::Display::Flex | taffy::Display::Grid if !children() => LaneKind::Whole,
                // (the items of one with a height share it: they are where the layout as a whole has them)
                taffy::Display::Flex | taffy::Display::Grid if self.tree.is_stack(item) && !self.has_block_size(item) => LaneKind::Flow,
                taffy::Display::Flex | taffy::Display::Grid if self.grid_may_split(item) => LaneKind::Nested,
                taffy::Display::Flex | taffy::Display::Grid => LaneKind::Whole,
                _ => LaneKind::Flow,
            },
        }
    }

    /// The content of a multi-column container, as a flow of its own.
    fn emit_columns(&mut self, id: NodeId) {
        self.level = BreakLevel::Column;
        self.hoist = self.tree.node(id).columns.as_ref().is_some_and(|columns| columns.hoists);
        let (splits, around) = self.tree.node(id).columns.as_ref().map_or((false, false), |columns| (columns.splittable, columns.floats_around));
        self.floats_wait = splits && (around || self.has_column_floats(id));
        // The spanners of a container are laid out with its columns as a whole, which a container
        // that is split over pages is not: there they are laid out as the rest of the content,
        // in a column, so that nothing is lost. (The spanners that are kids of a container, or
        // in boxes that only cut them, are not in it any more: see `construct::wrap_column_rows`.)
        let (spanned, splittable) = self.tree.node(id).columns.as_ref().map_or((false, false), |columns| (columns.spanned, columns.splittable));
        if spanned && splittable {
            log::warn!("the boxes with `column-span: all` of a container with columns that is split over pages are laid out in its columns");
        }
        self.spanning = spanned && !splittable;
        let inner = self.emit_flow(id, Avoid::default());
        self.level = BreakLevel::Page;
        self.hoist = false;
        self.floats_wait = false;
        self.spanning = false;
        self.tree.set_content(id, Rc::new(inner));
    }

    /// The flow of the content of a box: its blocks, or the paragraph that it is.
    fn emit_flow(&mut self, id: NodeId, avoid: Avoid) -> Inner {
        let items = std::mem::take(&mut self.flow.items);
        let leaves = std::mem::take(&mut self.flow.leaves);
        let repeats = std::mem::take(&mut self.flow.repeats);
        let fitted = std::mem::take(&mut self.flow.fitted);
        self.scope = Some(id);
        (self.has_side_floats, self.cleared) = (false, false);
        self.hoisted.clear();
        self.spanners.clear();
        let mut kids = vec![];
        let split = self.tree.node(id).content == Content::Blocks;
        if self.tree.node(id).content == Content::Table {
            // (an item that is a table: its rows are in the flow, and so is the box around them)
            let container = self.flow.parents[self.tree.nodes.slot(id)];
            self.emit(id, container, avoid);
            kids = self.tree.node(id).span.as_ref().map_or(vec![], |span| span.kids.clone());
        } else if split {
            let mut end = Anchor::ContentTop(id);
            let (top_outside, bottom_outside) = std::mem::take(&mut self.margins_outside);
            if top_outside {
                let children: Vec<NodeId> = self.tree.nodes.children(id).collect();
                end = self.next_in_flow(&children).map_or(end, Anchor::Top);
            }
            self.emit_blocks(id, avoid, &mut end, &mut kids);
            // (the margin at the bottom of a cell is in it)
            if self.lane && !kids.is_empty() && !bottom_outside {
                self.gap_item(end, Anchor::ContentBottom(id));
            }
        } else if self.lane && !self.tree.has_lines(id) {
            // (there are only boxes out of the flow in it)
        } else {
            // the content is one paragraph, which is the container itself
            let page = self.tree.computed_values.get(self.tree.node(id).entity).map(|style| &style.page);
            let (orphans, widows) = page.map_or((2, 2), |page| (page.orphans, page.widows));
            let paragraph = ParId(self.flow.paragraphs.len() as u32);
            self.flow.paragraphs.push(id);
            let item = self.push(Item::Paragraph {
                id: paragraph,
                orphans: orphans as u32,
                widows: widows as u32,
                avoid_inside: avoid.at(self.level),
            });
            self.flow.leaves[item as usize] = Some(id);
        }
        self.scope = None;
        let spanners = std::mem::take(&mut self.spanners);
        let hoisted = std::mem::take(&mut self.hoisted);
        let items = std::mem::replace(&mut self.flow.items, items);
        let leaves = std::mem::replace(&mut self.flow.leaves, leaves);
        let repeats = std::mem::replace(&mut self.flow.repeats, repeats);
        let fitted = std::mem::replace(&mut self.flow.fitted, fitted);
        let span = Span { start: 0, end: items.len() as u32, kids, split, anchored: None, scope: Some(id) };
        let nests = items.iter().any(|item| matches!(item, Item::Container { .. }));
        // (`emit_contents` knows more once it has the containers in it)
        let (numbering, steady, has_rows, forced) = (Numbering::default(), false, false, (false, false));
        Inner { items, leaves, repeats, fitted, nests, has_rows, forced, steady, span, hoisted, numbering, spanners, margin_outside: false }
    }

    /// The items of a table: the box around its rows, with the captions above it and below it.
    fn emit_table(&mut self, id: NodeId, avoid: Avoid, kids: &mut Vec<NodeId>) {
        let rows = self.tree.table_kids(id).unwrap_or_default();
        let captions = |this: &Self, side| this.tree.node(id).table.as_ref().map_or(vec![], |table| table.captions(side).to_vec());
        let (above, below) = (captions(self, CaptionSide::Top), captions(self, CaptionSide::Bottom));
        // (a caption stays with the rows, and the captions on a side stay together, if there is a way)
        let (first_row, last_row) = (rows.first().map(|kid| kid.node), rows.last().map(|kid| kid.node));
        for (index, &caption) in above.iter().enumerate() {
            match index.checked_sub(1).map(|index| above[index]) {
                // (the margin of the caption is in the box of the table: it is not discarded at the top of
                // a page)
                None => {
                    self.box_item(Anchor::Top(id), Anchor::Top(caption));
                }
                // (the margin in front of a forced break is truncated, the one behind it is kept, as in
                // `emit_blocks`)
                Some(before) => {
                    let forced = self.push_unwanted_break(before, caption, avoid).is_forced();
                    let from = if forced { Anchor::MarginTop(caption) } else { Anchor::Bottom(before) };
                    self.gap_item(from, Anchor::Top(caption));
                }
            }
            self.emit_whole(caption, id);
            kids.push(caption);
        }
        if let Some(&before) = above.last() {
            if !first_row.is_some_and(|row| self.push_unwanted_break(before, row, avoid).is_forced()) {
                self.gap_item(Anchor::Bottom(before), Anchor::RowsTop(id));
            }
        }
        let start = self.flow.items.len() as u32;
        if rows.is_empty() {
            self.box_item(Anchor::RowsTop(id), Anchor::RowsBottom(id));
        } else {
            self.box_item(Anchor::RowsTop(id), Anchor::ContentTop(id));
            let (mut end, mut previous) = (Anchor::ContentTop(id), None);
            self.emit_table_kids(id, id, &rows, avoid, &mut end, &mut previous, kids);
            self.gap_item(end, Anchor::ContentBottom(id));
            self.box_item(Anchor::ContentBottom(id), Anchor::RowsBottom(id));
        }
        let end = self.flow.items.len() as u32;
        if let Some(table) = &mut self.tree.node_mut(id).table {
            (table.rows_items, table.scope) = (start..end, self.scope);
        }
        let mut before = (last_row.or(above.last().copied()), Anchor::RowsBottom(id));
        for &caption in &below {
            let forced = before.0.is_some_and(|node| self.push_unwanted_break(node, caption, avoid).is_forced());
            self.gap_item(if forced { Anchor::MarginTop(caption) } else { before.1 }, Anchor::Top(caption));
            self.emit_whole(caption, id);
            kids.push(caption);
            before = (Some(caption), Anchor::Bottom(caption));
        }
        if !below.is_empty() {
            self.box_item(before.1, Anchor::Bottom(id));
        }
    }

    /// The rows of a table and its row groups. Rows that cells span are one item, if they can be split.
    fn emit_table_kids(
        &mut self,
        table: NodeId,
        owner: NodeId,
        boxes: &[TableKid],
        avoid: Avoid,
        end: &mut Anchor,
        previous: &mut Option<NodeId>,
        kids: &mut Vec<NodeId>,
    ) {
        let mut start = 0;
        while start < boxes.len() {
            // the rows from here on up to the first one that no cell spans over the end of, or a row group
            let spanned = |kid: &TableKid| kid.kids.is_empty() && kid.rows.end > 0 && self.tree.table_row_blocked(table, kid.rows.end - 1);
            let next = (start + 1..boxes.len()).find(|&next| !spanned(&boxes[next - 1])).unwrap_or(boxes.len());
            let joined = &boxes[start..next];
            if let Some(before) = *previous {
                // The header that is repeated stays with the first box behind it: a page
                // that would end with the header alone starts the table on the next page.
                let header = owner == table && self.is_repeated_header(&boxes[..start]);
                if header {
                    self.push_unwanted_break(before, joined[0].node, avoid);
                } else {
                    self.push_break(before, joined[0].node, avoid);
                }
            }
            if self.rows_may_split(joined) {
                self.gap_item(*end, Anchor::Top(joined[0].node));
                self.emit_rows(table, owner, joined, avoid);
            } else {
                // (no break: the boxes are in one piece)
                for kid in joined {
                    self.gap_item(*end, Anchor::Top(kid.node));
                    if kid.kids.is_empty() {
                        self.emit_whole(kid.node, owner);
                    } else {
                        self.emit_group(table, kid, avoid);
                    }
                    *end = Anchor::Bottom(kid.node);
                }
            }
            let last = joined[joined.len() - 1].node;
            (*end, *previous) = (Anchor::Bottom(last), Some(last));
            kids.extend(joined.iter().map(|kid| kid.node));
            start = next;
        }
    }

    /// Whether the boxes of a table in front of a break are only the header that is repeated: a row
    /// group with rows (see [`UmbruchTree::repeated_header`], whose answer is not known before the
    /// table is done).
    fn is_repeated_header(&self, boxes: &[TableKid]) -> bool {
        let [header] = boxes else { return false };
        self.display(header.node) == Some(Display::TableHeaderGroup) && !header.kids.is_empty()
    }

    /// Whether rows of a table that are joined by the cells that span them, or a row alone, can be split. (Whether they
    /// are, the layout service says, which knows how high they are.)
    fn rows_may_split(&self, rows: &[TableKid]) -> bool {
        let may_split = |kid: &TableKid| {
            let node = self.tree.node(kid.node);
            self.display(kid.node) == Some(Display::TableRow)
                && !kid.rows.is_empty()
                && !node.orthogonal
                && !node.flow.is_vertical()
                && self.tree.cells_of(kid.node).all(|cell| self.tree.node(cell).columns.is_none())
        };
        self.fragmented() && rows.iter().all(may_split) && rows.iter().any(|kid| self.tree.cells_of(kid.node).next().is_some())
    }

    /// Rows of a table that can be split over pages: a container item, which the layout service finds the
    /// fragments of. Their cells are flows of their own (see [`Self::emit_lanes`]).
    fn emit_rows(&mut self, table: NodeId, parent: NodeId, joined: &[TableKid], avoid: Avoid) {
        let item = self.flow.items.len() as u32;
        let mut rows: Vec<RowNode> = vec![];
        let mut cells: Vec<CellNode> = vec![];
        let mut spanning: Vec<usize> = vec![];
        for (index, kid) in joined.iter().enumerate() {
            let id = kid.node;
            self.flow.parents[self.tree.nodes.slot(id)] = Some(parent);
            self.tree.node_mut(id).span =
                Some(Span { start: item, end: item + 1, kids: vec![], split: false, anchored: None, scope: self.scope });
            // (what the boxes around the rows avoid is said for all of them)
            let before = index.checked_sub(1).map_or((BreakKind::Allowed, BreakLevel::Column), |before| {
                self.kind().break_between(self.breaks_between(joined[before].node, id, Avoid::default()))
            });
            let first = cells.len();
            for cell in self.tree.cells_of(id) {
                let last = (index + self.tree.row_span(table, cell) - 1).min(joined.len() - 1);
                // (in a cell that is cut, a height that is a percentage of the one of the cell is `auto`)
                let avoid = self.avoided_inside(cell, Avoid::default()).at(self.level) || self.tree.has_percent_height_in(cell);
                cells.push(CellNode { node: cell, rows: (index, last), avoid });
            }
            rows.push(RowNode {
                node: id,
                cells: first..cells.len(),
                spanning: spanning.clone(),
                before,
                avoid: joined.len() > 1 && self.avoided_inside(id, Avoid::default()).at(self.level),
                fixed: self.tree.has_height(id) || self.tree.has_height(table),
            });
            spanning.extend(first..cells.len());
            spanning.retain(|&cell| cells[cell].rows.1 > index);
        }
        for cell in cells.iter().filter(|cell| self.tree.has_height(cell.node)) {
            rows[cell.rows.0..=cell.rows.1].iter_mut().for_each(|row| row.fixed = true);
        }
        let first = joined[0].node;
        let around = if joined.len() == 1 { self.avoided_inside(first, avoid) } else { avoid };
        self.push(Item::Container { node: self.tree.nodes.box_ref(first), avoid_inside: around.at(self.level) });
        self.flow.leaves[item as usize] = Some(first);
        self.tree.node_mut(first).rows = Some(Rc::new(RowsNode { rows, cells }));
        self.rows.push((first, self.level));
    }

    /// A box of a table that is not split: a caption or a row.
    fn emit_whole(&mut self, id: NodeId, parent: NodeId) {
        self.flow.parents[self.tree.nodes.slot(id)] = Some(parent);
        let start = self.flow.items.len() as u32;
        let item = self.box_item(Anchor::Top(id), Anchor::Bottom(id));
        self.flow.leaves[item as usize] = Some(id);
        self.tree.node_mut(id).span = Some(Span {
            start,
            end: start + 1,
            kids: vec![],
            split: false,
            anchored: None,
            scope: self.scope,
        });
    }

    /// A row group: its rows are split like the boxes of a table.
    fn emit_group(&mut self, table: NodeId, group: &TableKid, avoid: Avoid) {
        let id = group.node;
        self.flow.parents[self.tree.nodes.slot(id)] = Some(table);
        let avoid = self.avoided_inside(id, avoid);
        let start = self.flow.items.len() as u32;
        self.box_item(Anchor::Top(id), Anchor::ContentTop(id));
        let mut end = Anchor::ContentTop(id);
        let mut previous = None;
        let mut kids = vec![];
        self.emit_table_kids(table, id, &group.kids, avoid, &mut end, &mut previous, &mut kids);
        self.gap_item(end, Anchor::ContentBottom(id));
        self.box_item(Anchor::ContentBottom(id), Anchor::Bottom(id));
        let end_item = self.flow.items.len() as u32;
        self.tree.node_mut(id).span = Some(Span {
            start,
            end: end_item,
            kids,
            split: false,
            anchored: None,
            scope: self.scope,
        });
    }
}
