//! The window: the part of the document that Taffy is asked to lay out for one page, or the part of the
//! content of a container with columns that it is asked to lay out for one column.
//!
//! The paginator drives, and Taffy answers (see `docs/pagination.md`). Taffy knows nothing of
//! pages, so [`UmbruchTree`] shows it a *window* of the tree instead of the whole of it. (What follows
//! says page; it is all the same for a column, see [`super::fragmentainer`].)
//!
//!
//! - the children of a box are the ones that have items of the flow in the window;
//! - a box that is cut has no padding, no border and no margin at the cut edge, and no minimum
//!   height (the height of the fragment is what is in it);
//! - the margins that adjoin the edge of the page are discarded at the end of the page and at the
//!   start of a page that follows an unforced break. At a forced break they are replaced by the
//!   collapsed margin that the break has (the gap of the flow);
//! - a paragraph that is cut has the lines that the paginator has chosen for the page (the
//!   measure function does not run the line breaker for the whole of it).
//!
//! The nodes whose style or children differ from the whole document must not share the cache of
//! Taffy with the same nodes laid out whole: the cache is keyed by the sizes that Taffy asks
//! for, and nothing in the key says which window it was computed in. These nodes have another
//! cache, which lasts as long as the window (`Node::windowed` and `Node::window_cache`).

use super::fragmentainer::{Cutting, Fragmentainer, Part};
use super::tree::{ChildIter, Content, LayoutNodes, Node, UmbruchTree, node_is_out_of_flow};
use umbruch_paginate::Cut;
use std::collections::HashMap;
use std::rc::Rc;
use taffy::tree::NodeId;
use taffy::{LengthPercentage, LengthPercentageAuto};

/// Where a box is in the flow of the document: the items of the flow that are made from it.
#[derive(Debug, Clone)]
pub(super) struct Span {
    /// The first item and the item behind the last one.
    pub start: u32,
    pub end: u32,
    /// The boxes of the flow in it, in order: the children of a block container, the parts of a
    /// table. Empty for boxes that are not split.
    pub kids: Vec<NodeId>,
    /// Whether the box is split between its kids.
    pub split: bool,
    /// Where the box is if it is out of the flow, or not shown: it has no items, and is part of the window that has the
    /// top or the bottom of the item at `start`.
    pub anchored: Option<ItemSide>,
    /// The flow that the items are of: `None` for the document, or the box whose content is the flow (a container with
    /// columns, or a cell of a row or an item of a grid or flex container that can be split). A window of another flow has nothing to do with the
    /// span: the box is on the page as the box around it is that is in the flow of the window, and as a whole.
    pub scope: Option<NodeId>,
}

/// Whether a box that is not in the flow is in front of an item or behind it. (An item can be on more than one page.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ItemSide {
    Front,
    Behind,
}

impl Span {
    /// Whether the box is a table or a row group: it is laid out as a whole, and its boxes are cut from it.
    pub fn is_of_table(&self) -> bool {
        !self.split && !self.kids.is_empty()
    }
}

/// How a box is laid out in the window, compared with its layout as a whole.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Windowed {
    /// The same.
    #[default]
    No,
    /// The same, but the page has a part of it, or other margins around it
    /// ([`UmbruchTree::keeps_layout`]). The layout as a whole is in the cache of Taffy, from one page
    /// to the next, and the part is cut from it ([`UmbruchTree::cut_to_window`]).
    Cut,
    /// Differently. Its layouts are only kept as long as the window ([`Node::window_cache`]).
    Changed,
}

/// What the window of a page asks for.
#[derive(Debug, Clone)]
pub(super) struct Window {
    /// The items of the page: `start..end`.
    pub start: u32,
    pub end: u32,
    /// The paragraph that the page starts in, and where it continues.
    pub start_cut: Option<(NodeId, Cut)>,
    /// The paragraph that the page ends in, and where the next page continues.
    pub end_cut: Option<(NodeId, Cut)>,
    /// What happens to the margins in front of the content of the page.
    pub leading: Leading,
    /// Whether the page ends where the document does, so that nothing cuts the margins at its
    /// end.
    pub at_end: bool,
    /// The multi-column container that the window is a column of, or the cell that it is a part of the content of.
    /// The items are the ones of its content, and the box is not cut: it is the box of the column.
    pub scope: Option<NodeId>,
    /// The container (one with columns, a table row) that the page starts in (a fragment of it that is not the
    /// first) and the one that it ends in (a fragment that is not the last). The container is one
    /// item of the flow, so its span says nothing about them.
    pub start_container: Option<NodeId>,
    pub end_container: Option<NodeId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Leading {
    /// The start of the document: margins are what the style sheet says.
    Natural,
    /// After an unforced break: the margins are discarded.
    Discard,
    /// After a forced break: the margin of the first box of the page is the gap of the flow.
    Gap(f32),
}

/// The ways that paragraphs are broken that are not the first.
type Variants = rustc_hash::FxHashMap<NodeId, usize>;

/// How the style of a box is changed in a window.
#[derive(Debug, Default, Clone, Copy)]
struct Changes {
    /// No padding and no border at the top.
    top_edge: bool,
    bottom_edge: bool,
    margin_top: Option<f32>,
    margin_bottom: Option<f32>,
    min_height: bool,
    /// See [`super::tree::Node::drops_margins`].
    content_margins: (bool, bool),
}

/// See [`UmbruchTree::child_window_range`].
pub(super) type ShownRange = (u32, u32, bool, bool);

impl Window {
    /// A window of the items `start..end` that cuts nothing: everything in it is whole.
    pub fn over(start: u32, end: u32) -> Self {
        Window {
            start,
            end,
            start_cut: None,
            end_cut: None,
            leading: Leading::Natural,
            at_end: false,
            scope: None,
            start_container: None,
            end_container: None,
        }
    }

    /// Whether a box that spans the items `start..end` has items in the window. (What is in a box that is not cut
    /// is all there.)
    pub fn has(&self, span: &Span) -> bool {
        span.scope != self.scope || (span.start < self.end && span.end > self.start)
    }

    /// Whether a kid of the box that spans the window, or a part of it, is in the window.
    fn shows(&self, span: &Span) -> bool {
        self.has(span)
            && match span.anchored {
                Some(_) if span.scope != self.scope => true,
                Some(ItemSide::Front) => span.start > self.start || !self.starts_inside(),
                Some(ItemSide::Behind) => span.end < self.end || !self.ends_inside(),
                None => true,
            }
    }

    /// Whether the window starts inside of its first item, or ends inside of its last one.
    fn starts_inside(&self) -> bool {
        self.start_cut.is_some() || self.start_container.is_some()
    }

    fn ends_inside(&self) -> bool {
        self.end_cut.is_some() || self.end_container.is_some()
    }

    /// Whether a box that spans the items `start..end` has items in front of the window.
    pub fn open_at_start(&self, span: &Span) -> bool {
        span.scope == self.scope && span.start < self.start && span.end > self.start
    }

    /// Whether a box has items behind the window.
    pub fn open_at_end(&self, span: &Span) -> bool {
        span.scope == self.scope && span.start < self.end && span.end > self.end
    }

    /// Whether the window is behind the items of a box and the break that follows them, or in front of them.
    pub fn is_behind(&self, span: &Span) -> bool {
        span.scope == self.scope && self.start > span.end
    }

    pub fn is_in_front_of(&self, span: &Span) -> bool {
        span.scope == self.scope && self.end <= span.start
    }

    /// Whether the box `id` that spans the items `span` is cut at the start of the window: it has
    /// items in front of it, or it is a container that a fragment of which starts the window.
    pub fn cut_at_start(&self, id: NodeId, span: &Span) -> bool {
        self.open_at_start(span) || self.start_container == Some(id)
    }

    pub fn cut_at_end(&self, id: NodeId, span: &Span) -> bool {
        self.open_at_end(span) || self.end_container == Some(id)
    }

    /// The paragraph that the page starts in or ends in, and the cuts.
    pub fn cut_of(&self, id: NodeId) -> Option<(Option<Cut>, Option<Cut>)> {
        let from = self.start_cut.filter(|&(node, _)| node == id).map(|(_, cut)| cut);
        let to = self.end_cut.filter(|&(node, _)| node == id).map(|(_, cut)| cut);
        (from.is_some() || to.is_some()).then_some((from, to))
    }

    /// The span of a box in the items of the window: the one of its content for the box
    /// that the window is a column of. A box that is in another flow has none.
    pub fn span_of<'n>(&self, id: NodeId, node: &'n Node) -> Option<&'n Span> {
        if self.scope == Some(id) {
            node.content_span()
        } else {
            node.span.as_ref().filter(|span| span.scope == self.scope)
        }
    }

    /// The children with items in this window.
    pub fn children<'a, 'w>(&self, nodes: &'a LayoutNodes<'w>, id: NodeId) -> ChildIter<'a, 'w> {
        let Some(span) = self.span_of(id, &nodes[id]).filter(|span| span.split) else {
            return nodes.children(id);
        };
        // For a block with only in-flow children the paginator already has exactly this
        // sibling sequence. Use it to seek to the page boundaries without walking the list.
        let children = if !nodes.has_child_override(id)
            && span.kids.len() == nodes.child_count(id)
        {
            ChildIter::Slice(span.kids.iter())
        } else {
            nodes.children(id)
        };
        children.trim(
            |child| nodes[child].span.as_ref().is_some_and(|span| span.start < self.end && !self.shows(span)),
            |child| nodes[child].span.as_ref().is_some_and(|span| span.end > self.start && !self.shows(span)),
        )
    }

}

fn is_zero(value: LengthPercentage) -> bool {
    let raw = value.into_raw();
    raw.tag() == taffy::CompactLength::LENGTH_TAG && raw.value() == 0.0
}

/// Whether a box has no height of its own (`min-height`).
pub(super) fn no_height(style: &taffy::Style) -> bool {
    style.min_size.height.is_auto() || style.min_size.height == LengthPercentageAuto::length(0.0).into()
}

impl<'w> UmbruchTree<'_, 'w> {
    /// The window that Taffy is shown, if any.
    pub(super) fn window(&self) -> Option<&Window> {
        self.fragmentainer.as_ref().map(|within| &within.window)
    }

    /// The style that Taffy lays a box out with: the style of the box, changed for the window.
    pub(super) fn active_style(&self, id: NodeId) -> &taffy::Style {
        let node = self.node(id);
        node.window_style.as_ref().unwrap_or(&node.style)
    }

    pub(super) fn shows_children(&self, id: NodeId) -> bool {
        let node = self.node(id);
        match self.window() {
            None => node.columns.is_none() || self.plain_root == Some(id),
            Some(window) => {
                // A continued paragraph has no out-of-flow children of its own.
                let continued = node.content == Content::Inline && window.start_cut.is_some_and(|(cut, _)| cut == id);
                // Columns expose their children only when laying out their own scope.
                !continued && (node.columns.is_none() || window.scope == Some(id))
            }
        }
    }

    /// The flow interval that restricts the indexed child cursor, if this box is split, and whether it starts and ends inside
    /// of an item.
    pub(super) fn child_window_range(&self, id: NodeId) -> Option<ShownRange> {
        let window = self.window()?;
        window.span_of(id, self.node(id))
            .filter(|span| span.split)
            .map(|_| (window.start, window.end, window.starts_inside(), window.ends_inside()))
    }

    /// The children of a box that Taffy sees.
    pub(super) fn window_children(&self, id: NodeId) -> ChildIter<'_, 'w> {
        if !self.shows_children(id) {
            return ChildIter::empty();
        }
        match self.window() {
            Some(window) => window.children(&self.nodes, id),
            None => self.nodes.children(id),
        }
    }

    /// Whether a box has a padding or a border at its top or its bottom.
    pub(super) fn has_edge(&self, id: NodeId, top: bool) -> bool {
        let style = &self.node(id).style;
        if top {
            !is_zero(style.padding.top) || !is_zero(style.border.top)
        } else {
            !is_zero(style.padding.bottom) || !is_zero(style.border.bottom)
        }
    }

    /// The kids of a box that are in the window and in the flow.
    fn edge_kids<'t>(&'t self, id: NodeId, window: &Window) -> impl DoubleEndedIterator<Item = NodeId> + 't {
        let node = self.node(id);
        // (the content of a container with columns is only in the window of its column)
        let split = node.content == Content::Blocks
            && window.span_of(id, node).is_some_and(|span| span.split)
            && (node.columns.is_none() || window.scope == Some(id));
        let children = if split { window.children(&self.nodes, id) } else { ChildIter::empty() };
        children.filter(|&child| {
            self.node(child).span.as_ref().is_some_and(|span| span.anchored.is_none())
                && !node_is_out_of_flow(self, child)
        })
    }

    /// Changes the box `id`, which is at the start of the window, and the ones in it that are there
    /// too. Whether what follows it is at the start of the window as well: the box is a float beside
    /// the text, or the margins collapse through it (there are only floats in it).
    fn start_edge(&self, id: NodeId, window: &Window, changes: &mut HashMap<NodeId, Changes>, given: &mut bool) -> bool {
        let through = |this: &Self, changes: &mut HashMap<NodeId, Changes>, given: &mut bool| {
            this.edge_kids(id, window).all(|kid| this.start_edge(kid, window, changes, given))
        };
        // (the container of a column is laid out as the box of the column: nothing in it is
        // cut, and the margins of its first kid are what the margins at the start of the
        // column are about)
        if window.scope == Some(id) {
            changes.entry(id).or_default();
            return through(self, changes, given);
        }
        let node = self.node(id);
        let open = node.span.as_ref().is_some_and(|span| window.cut_at_start(id, span));
        let discards = window.leading == Leading::Discard;
        // A float beside the text that the page starts with keeps its margin, and what is inside it
        // does too (the paginator counts the margin: see `emit_blocks`). The box that the text goes on
        // with beside it is at the start of the page as well: its margin adjoins the break.
        let floated = node.style.float.is_floated();
        if floated && !open {
            return discards;
        }
        let change = changes.entry(id).or_default();
        if open {
            change.top_edge = !self.keeps_layout(id);
            change.margin_top = Some(0.0);
            change.min_height = self.drops_height(id);
        } else {
            match window.leading {
                Leading::Natural => {}
                Leading::Discard => {
                    change.margin_top = Some(0.0);
                    // (what is in it is in a window of its own)
                    change.content_margins.0 = node.is_own_lane();
                }
                Leading::Gap(gap) => {
                    change.margin_top = Some(if *given { 0.0 } else { gap });
                    *given = true;
                }
            }
            // (the margins inside a formatting context do not collapse with the one of its box, and
            // do not adjoin the break)
            if self.has_edge(id, true) || (discards || node.is_item) && super::flow::starts_context(self, id) {
                return false;
            }
        }
        let through = through(self, changes, given);
        if !discards || floated {
            return discards;
        }
        if !through {
            return false;
        }
        let closed = !node.span.as_ref().is_some_and(|span| window.cut_at_end(id, span));
        let blocks = node.content == Content::Blocks && node.span.as_ref().is_some_and(|span| span.split);
        let empty = (blocks || self.is_empty_text(id))
            && closed
            && node.columns.is_none()
            && !self.has_edge(id, false)
            && !super::flow::starts_context(self, id)
            && node.style.size.height.is_auto()
            && no_height(&node.style);
        if empty {
            changes.entry(id).or_default().margin_bottom = Some(0.0);
        }
        empty
    }

    /// Whether a box is laid out whole, and the part of a page is cut from the layout: a table, and a grid or a flex container
    /// that is split between its lines. (What is in the cells of a row that is cut, or in the items of a line that is, is laid
    /// out on its own.) The window changes nothing of it but its margins at the top and at the bottom, and nothing in it. Of a
    /// table, it drops the minimum height, too ([`Self::drops_height`]).
    fn keeps_layout(&self, id: NodeId) -> bool {
        let lines = || self.fragmentainer.as_ref().and_then(|within| within.lines(id));
        self.node(id).content == Content::Table || lines().is_some()
    }

    /// Whether the part of a cut box is without the height of the box, or without its minimum height if it is a table: the rows
    /// share that. (A container that is split between its lines is as high as its [`super::lines::LinesPlan`] says.)
    fn drops_height(&self, id: NodeId) -> bool {
        self.node(id).content == Content::Table || !self.keeps_layout(id)
    }

    /// Makes the `output` of the layout of a box as a whole the one of the part that is in the window,
    /// if the window cuts the box and [`Self::keeps_layout`]: the part is less high. With `lay_out` the content of the
    /// rows and of the items that are cut is laid out, too.
    pub(super) fn cut_to_window(&mut self, id: NodeId, output: &mut taffy::LayoutOutput, lay_out: bool) {
        if self.node(id).windowed == Windowed::No {
            return;
        }
        let (drops_top, drops_bottom) = self.node(id).drops_margins;
        if drops_top {
            output.top_margin = taffy::CollapsibleMarginSet::ZERO;
        }
        if drops_bottom {
            output.bottom_margin = taffy::CollapsibleMarginSet::ZERO;
        }
        if self.node(id).content != Content::Table {
            let goes_on = self.window().is_some_and(|window| window.end_container == Some(id));
            if let Some(plan) = self.fragmentainer.as_ref().and_then(|within| within.lines(id)).cloned() {
                if lay_out {
                    self.layout_items(&plan);
                }
                output.size.height = plan.height;
                // The margins in a box do not collapse with the ones around it where it is cut. (What counts at the end is the
                // content, which can go on below the end of the box.)
                if let Some((start, _)) = plan.own_lane().filter(|_| self.node(id).is_own_lane()).map(|part| part.open) {
                    if start {
                        output.top_margin = taffy::CollapsibleMarginSet::ZERO;
                    }
                    if goes_on {
                        output.bottom_margin = taffy::CollapsibleMarginSet::ZERO;
                    }
                }
            }
            return;
        }
        if lay_out {
            self.layout_cells(id);
        }
        let node = self.node(id);
        let Some(within) = self.fragmentainer.as_deref() else { return };
        let Some(span) = node.span.as_ref().filter(|span| !span.kids.is_empty()) else { return };
        let cutting = Cutting { nodes: &self.nodes, within, overlay: None };
        let (top, bottom) = cutting.table_fragment(node, output.size.height);
        output.size.height = bottom - top;
        // the header rows that the page repeats at the top of the part of the table push down what
        // follows it
        let has_rows = node.table.as_ref().is_some_and(|table| table.has_rows_in(&within.window));
        if let Some(header) = self.repeated_header(id).filter(|_| has_rows) {
            let header = self.node(header);
            let height = header.layout.size.height;
            if header.span.as_ref().is_some_and(|span| within.window.is_behind(span))
                && within.window.open_at_start(span)
                && within.repeats(height)
            {
                output.size.height += height;
            }
        }
    }

    /// Takes the window off the tree.
    pub(super) fn clear_window(&mut self) {
        self.fragmentainer = None;
        for id in std::mem::take(&mut self.windowed) {
            let node = self.node_mut(id);
            (node.window_style, node.window_item) = (None, None);
            (node.windowed, node.drops_margins) = (Windowed::No, (false, false));
            node.window_cache = None;
        }
    }

    /// Prepares the layout of the box `root` in a page or in a column: shows Taffy the window that it
    /// has of the tree. `nodes` are the boxes that its decisions about the floats beside the text can be
    /// for.
    pub(super) fn enter(&mut self, fragmentainer: Rc<Fragmentainer>, root: NodeId, nodes: &[NodeId]) {
        self.clear_window();
        self.begin_floats(nodes, &fragmentainer.decisions);
        // (what the boxes are changed to depends on how they are cut)
        self.fragmentainer = Some(fragmentainer.clone());
        let window = &fragmentainer.window;
        let mut changes: HashMap<NodeId, Changes> = HashMap::new();

        // The boxes at the start of the window: the ones that are cut, and the ones that the
        // margins of the start of the page collapse through. With a gap, the first box that is
        // not cut has the gap as its margin and nothing below it adds to it.
        self.start_edge(root, window, &mut changes, &mut false);

        // the boxes at the end of the window
        let mut current = Some(root);
        let mut contained = false;
        while let Some(id) = current {
            if window.scope == Some(id) {
                current = self.edge_kids(id, window).next_back();
                continue;
            }
            let open = self.node(id).span.as_ref().is_some_and(|span| window.cut_at_end(id, span));
            // (a box that starts a formatting context is as high as the margin boxes of its floats)
            if contained && self.node(id).style.float.is_floated() {
                break;
            }
            contained = !open
                && (contained || self.node(id).style.float.is_floated() || super::flow::starts_context(self, id));
            let change = changes.entry(id).or_default();
            if open {
                change.bottom_edge = !self.keeps_layout(id);
                change.margin_bottom = Some(0.0);
                change.min_height = self.drops_height(id);
            } else if !window.at_end {
                change.margin_bottom = Some(0.0);
                change.content_margins.1 = self.node(id).is_own_lane();
            }
            if !open && self.has_edge(id, false) {
                break;
            }
            current = self.edge_kids(id, window).next_back();
        }

        let mut windowed = vec![];
        for (id, change) in changes {
            let mut style = self.node(id).style.clone();
            if change.top_edge {
                style.padding.top = LengthPercentage::length(0.0);
                style.border.top = LengthPercentage::length(0.0);
            }
            if change.bottom_edge {
                style.padding.bottom = LengthPercentage::length(0.0);
                style.border.bottom = LengthPercentage::length(0.0);
            }
            if let Some(margin) = change.margin_top {
                style.margin.top = LengthPercentageAuto::length(margin);
            }
            // (a box beside floats that the page cuts is less high than it is for the paginator, and might
            // have room further up. The margin of the first box of its parent would collapse with the one of
            // the parent, and move the floats, too.)
            let first = || {
                let parent = self.flow.as_ref().and_then(|flow| flow.parents[self.nodes.slot(id)]);
                parent.and_then(|parent| {
                    self.edge_kids(parent, window).find(|&kid| !self.node(kid).style.float.is_floated())
                }) == Some(id)
            };
            let gap = self.node(id).float_gap.filter(|_| (change.top_edge || change.bottom_edge) && !first());
            if let Some(gap) = gap {
                style.margin.top = LengthPercentageAuto::length(gap);
            }
            if let Some(margin) = change.margin_bottom {
                style.margin.bottom = LengthPercentageAuto::length(margin);
            }
            if change.min_height {
                style.min_size.height = LengthPercentageAuto::auto();
                // (only the boxes around everything have a height and are cut like this: see `super::heights`)
                if self.node(id).content != Content::Table {
                    style.size.height = taffy::Dimension::auto();
                    style.max_size.height = LengthPercentageAuto::auto();
                    style.aspect_ratio = None;
                }
            }
            let keeps_layout = self.keeps_layout(id);
            let node = self.node_mut(id);
            node.window_style = Some(style);
            node.windowed = if keeps_layout { Windowed::Cut } else { Windowed::Changed };
            node.drops_margins = change.content_margins;
            windowed.push(id);
        }
        // a paragraph that is cut has a window of its own, and so has its box
        for (id, _) in window.start_cut.iter().chain(window.end_cut.iter()) {
            let node = self.node_mut(*id);
            node.windowed = Windowed::Changed;
            if !windowed.contains(id) {
                windowed.push(*id);
            }
        }
        // A paragraph that the page breaks in another way than the one the cache was filled for
        // has another height, and so have the boxes above it.
        if fragmentainer.variants.values().any(|&variant| variant != 0) {
            self.mark_variants(root, &fragmentainer.variants, &mut windowed);
        }
        // So have the boxes around a container that is cut, which has the height of its fragment.
        for (&id, part) in &fragmentainer.parts {
            // (all of the items of one that was split only for a break in it may be here)
            if matches!(part, Part::Lines(_)) && self.node(id).windowed == Windowed::No {
                self.node_mut(id).windowed = Windowed::Cut;
                windowed.push(id);
            }
            let parent = |id: NodeId| self.flow.as_ref().and_then(|flow| flow.parents[self.nodes.slot(id)]);
            let around: Vec<NodeId> = std::iter::successors(parent(id), |&id| parent(id)).take_while(|&id| id != root).collect();
            for id in around {
                // (a table that has such a row in it is laid out as a whole)
                let how = if self.node(id).content == Content::Table { Windowed::Cut } else { Windowed::Changed };
                if [Windowed::Changed, how].contains(&self.node(id).windowed) {
                    continue;
                }
                self.node_mut(id).windowed = how;
                if !windowed.contains(&id) {
                    windowed.push(id);
                }
            }
        }
        for (&id, &fitted) in fragmentainer.fitted.iter() {
            // (what is cut and has no part of its own is as high as what the page has of it)
            let is_cut = || self.node(id).span.as_ref().is_some_and(|span| window.open_at_start(span) || window.cut_at_end(id, span));
            let height = fitted.height.filter(|_| !is_cut() || self.keeps_layout(id));
            // (an item of a stack is not as wide as what the page has of it)
            let width = fitted.width.filter(|_| self.node(id).windowed != Windowed::No);
            if width.is_none() && height.is_none() {
                continue;
            }
            let node = self.node_mut(id);
            // (the style that the container sees is the one to change, which is another one if the axes of the box are turned)
            let turned = node.item_style.clone();
            let is_turned = turned.is_some();
            let mut style = turned.or_else(|| node.window_style.take()).unwrap_or_else(|| node.style.clone());
            if let Some(height) = height {
                let edges = match style.box_sizing {
                    taffy::BoxSizing::ContentBox if width.is_none() => (node.layout.padding + node.layout.border).vertical_axis_sum(),
                    _ => 0.0,
                };
                style.size.height = taffy::Dimension::length((height - edges).max(0.0));
                (style.flex_basis, style.flex_grow, style.flex_shrink) = (taffy::Dimension::auto(), 0.0, 0.0);
                style.min_size.height = LengthPercentageAuto::auto();
                style.max_size.height = LengthPercentageAuto::auto();
            }
            if let Some(width) = width {
                style.size.width = taffy::Dimension::length(width);
                style.box_sizing = taffy::BoxSizing::BorderBox;
            }
            if is_turned {
                node.window_item = Some(Box::new(style));
            } else {
                node.window_style = Some(style);
            }
            if node.windowed == Windowed::No {
                node.windowed = Windowed::Changed;
                windowed.push(id);
            }
        }
        // (a flex or grid container does not ask an item that has a height how high it is)
        for &id in &windowed {
            if self.node(id).windowed != Windowed::Cut || !self.node(id).is_item || self.node(id).item_style.is_some() {
                continue;
            }
            let mut style = self.active_style(id).clone();
            style.size.height = taffy::Dimension::auto();
            (style.min_size.height, style.max_size.height) = (LengthPercentageAuto::auto(), LengthPercentageAuto::auto());
            (style.flex_basis, style.aspect_ratio) = (taffy::Dimension::auto(), None);
            // (a part of it can be less high than its edges: they are put back in `set_unrounded_layout`)
            for edges in [&mut style.padding, &mut style.border] {
                (edges.top, edges.bottom) = (LengthPercentage::length(0.0), LengthPercentage::length(0.0));
            }
            self.node_mut(id).window_item = Some(Box::new(style));
        }
        self.windowed = windowed;
    }

    /// Takes the boxes on the way from `id` to the paragraphs of the page that have a way to break
    /// that is not the optimum out of the cache. Whether `id` is one of them is the result.
    fn mark_variants(&mut self, id: NodeId, variants: &Variants, windowed: &mut Vec<NodeId>) -> bool {
        let mut found = variants.get(&id).is_some_and(|&variant| variant != 0);
        for child in self.nodes.children(id).collect::<Vec<_>>() {
            found |= self.mark_variants(child, variants, windowed);
        }
        if found {
            self.node_mut(id).windowed = Windowed::Changed;
            if !windowed.contains(&id) {
                windowed.push(id);
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: u32, end: u32) -> Span {
        Span { start, end, kids: vec![], split: false, anchored: None, scope: None }
    }

    fn window(start: u32, end: u32) -> Window {
        Window {
            start,
            end,
            start_cut: None,
            end_cut: None,
            leading: Leading::Discard,
            at_end: false,
            scope: None,
            start_container: None,
            end_container: None,
        }
    }

    #[test]
    fn a_box_is_open_where_the_window_cuts_it() {
        let window = window(10, 20);
        // a box that has items on both sides of the start of the window
        assert!(window.open_at_start(&span(5, 15)));
        // a box that starts in the window is not cut at its start
        assert!(!window.open_at_start(&span(10, 15)));
        assert!(!window.open_at_start(&span(11, 15)));
        // a box that ends in front of the window is not in it
        assert!(!window.open_at_start(&span(2, 10)));
        assert!(window.open_at_end(&span(15, 25)));
        assert!(!window.open_at_end(&span(15, 20)));
        assert!(!window.open_at_end(&span(20, 30)));
    }

    #[test]
    fn a_box_of_another_flow_is_whole() {
        let window = window(10, 20);
        // (a box in a cell of a row that is not cut)
        for (start, end) in [(5, 15), (15, 25), (0, 5), (30, 40)] {
            let other = Span { scope: Some(NodeId::from(3usize)), ..span(start, end) };
            assert!(window.has(&other));
            assert!(!window.open_at_start(&other) && !window.open_at_end(&other));
            assert!(!window.is_behind(&other) && !window.is_in_front_of(&other));
        }
        assert!(window.is_behind(&span(5, 9)) && !window.is_behind(&span(5, 10)));
        assert!(window.is_in_front_of(&span(20, 25)) && !window.is_in_front_of(&span(19, 25)));
    }

    #[test]
    fn the_cuts_of_a_paragraph_are_found_by_its_box() {
        let paragraph = NodeId::from(3usize);
        let other = NodeId::from(4usize);
        let window = Window {
            start_cut: Some((paragraph, Cut(7))),
            end_cut: Some((other, Cut(9))),
            ..window(0, 1)
        };
        assert_eq!(window.cut_of(paragraph), Some((Some(Cut(7)), None)));
        assert_eq!(window.cut_of(other), Some((None, Some(Cut(9)))));
        assert_eq!(window.cut_of(NodeId::from(5usize)), None);
    }
}
