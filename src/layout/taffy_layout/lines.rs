//! Flex and grid containers that are split over pages and columns, whose items are beside each other.
//!
//! (A container whose items are all below each other is split like a block container: [`super::stack`].)
//!
//! Such a container is an `Item::Container` of the flow that it is in. It is laid out as a whole, and its *lines* are the
//! ones that this layout has: the lines of the flex container, or the rows of the grid. The items of a line are beside
//! each other: they are parallel fragmentation flows, as the cells of a table row are, and they are split in the same way.
//! What is in an item is a flow of its own, a lane ([`super::lanes`]), and a page has a fragment of each.
//!
//! - **Bands.** Lines that an item spans are split together: they are a *band*. Most bands are one line. A band that is
//!   on one page is as the layout of the container has it. A band that is at most half as high as the page is never split.
//! - **A band that is split.** An item starts where the layout of the container has it, or at the top of the page if that
//!   is on a page in front, and each lane fills the page on its own. A line is behind all items that end in front of it,
//!   and it waits until they have ended. An item that is stretched is as high as its lines are on the page, and one with a
//!   height is as high on its pages together as the layout has it.
//! - **Cuts.** A cut says how far the container has come: the first item that has not ended, how much of the band is on the
//!   pages in front (which is only of use for what the layout says about its height), and a cut for each lane from this item on
//!   up to the last one that has started. No part of it depends on the width that the container was laid out for,
//!   or on which lines its items are in there. So the next page can have another width.
//!
//! An item that is no block container and no flow of lines (an image, a turned box) is on one page as a whole.
//!
//! A box with a height is split as if it were such a container, with itself as the only item ([`super::heights`]).

use super::columns::Snap;
use super::fragmentainer::Part;
use super::lanes::{EndOf, LaneContent, LaneKind, LaneLayout, LanePart, MOST, ROUNDING, dequantize, quantize, whole};
use super::notes::Owner;
use super::rows::RowSize;
use super::service::{Containers, ContainerEdges, Fragments, TreeService, edges_of};
use super::tree::{Content, Node, UmbruchTree};
use crate::style::properties::computed::{GenericSize, LengthPercentage};
use rustc_hash::FxHashMap as HashMap;
use std::ops::Range;
use std::rc::Rc;
use taffy::geometry::{Line, Size};
use taffy::style::{AlignItemsKeyword, AvailableSpace};
use taffy::tree::{LayoutInput, NodeId, RunMode, SizingMode};
use taffy::{DetailedLayoutInfo, LayoutPartialTree, RequestedAxis};
use umbruch_paginate::{BreakKind, BreakLevel, ContainerCut, FootnoteCall, Fragment, LaneCut, Places, Room, Scope};

/// How much higher than a box its content has to be to count: a line that is a bit higher than the box around it does not.
const REACH: f32 = 0.5;

/// What a flex or grid container that is split knows about its lines (a part of its node).
#[derive(Debug, Clone, Copy)]
pub(super) struct LinesNode {
    /// The flow that the container is in: whether it is split over pages or columns, whether it is the one of a lane, and
    /// whether the document has only one page.
    pub flow: super::flow::FlowKind,
    /// Whether a line can be higher than the items in it need: a row of the grid has a height.
    pub fixed_rows: bool,
    /// Whether there may be forced breaks in the container.
    pub may_force: bool,
    /// Whether the box is no container of lines, but one with a height of its own that is split: it has one line, and is the only
    /// item in it (see [`super::heights`]).
    pub own: bool,
    /// Whether the container has a height of its own, or a least one, that is not the one of its lines.
    pub fixed: bool,
    /// Whether that is the height that the container which it is an item of gives it.
    pub given: Option<Given>,
}

/// The height that a container with a height gives to an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Given {
    /// The item is as high as this, whatever is in it.
    Exact,
    /// It is higher if what is in it is: it is an item of a column that has a share of the height.
    AtLeast,
}

/// The lines of a container in one layout of it. All places are from the top of its border box.
#[derive(Debug)]
pub(super) struct Lines {
    /// The height of the container.
    pub height: f32,
    /// Whether it is that high even if its content is higher.
    exact: bool,
    /// The top and the bottom of every line, with the room that there is between it and the next one or the end of the container.
    rows: Vec<(f32, f32)>,
    /// The bottom of every line without this room: a stretched item ends there.
    ends: Vec<f32>,
    /// The break in front of every line.
    breaks: Vec<(BreakKind, BreakLevel)>,
    /// The items, in the order of the document.
    pub items: Vec<LineItem>,
    /// The bands that have items, from the top.
    bands: Vec<Band>,
    /// Whether the items of every band are behind the ones of the bands above it in the document.
    in_order: bool,
    /// Whether there is a forced break in the container.
    pub forced: bool,
}

#[derive(Debug)]
pub(super) struct LineItem {
    pub node: NodeId,
    /// The first and the last line that it is in, and the band.
    rows: (usize, usize),
    band: usize,
    /// The top and the bottom of its border box, and its margins there.
    top: f32,
    bottom: f32,
    margin: (f32, f32),
    /// Where its content ends if that is lower than `bottom`: the content of a box with a height can be higher than it.
    /// Behind that is `blank` room, which has nothing in it.
    reach: f32,
    blank: f32,
    /// Whether it is on one page as a whole, and how high it is then if the container does not stretch it.
    whole: bool,
    natural: f32,
    /// Whether its box ends where the layout as a whole has its bottom, even if its content is higher: it has a height, or its
    /// container has one and stretches it.
    exact: bool,
    /// Whether it has nothing in it and is only as high as the others in its line.
    follows: bool,
}

#[derive(Debug)]
struct Band {
    rows: Range<usize>,
    /// The items, by their number.
    items: Vec<usize>,
    top: f32,
    bottom: f32,
    /// Where the lowest of the items ends. (The margin behind it, or a rest of a line, does not need room on the page.)
    needed: f32,
    /// The margin that all items of the first line have at their top.
    margin: f32,
    size: RowSize,
}

/// What a page or a column has of a container that is cut.
#[derive(Debug)]
pub(super) struct LinesPlan {
    /// The height that the container has there.
    pub height: f32,
    /// The height of the container as a whole, in the layout that the plan was made for.
    pub whole: Option<f32>,
    /// Where its box ends there, if it has a height that is not the one of its content.
    pub box_end: Option<BoxEnd>,
    /// The items that are there: the first `count` of these.
    items: Rc<[ItemPart]>,
    count: usize,
}

/// Where the box of a container with a height ends on a page that it is cut on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum BoxEnd {
    /// It has ended on a page in front, and only its content goes on.
    InFront,
    /// It ends this far below its top there.
    At(f32),
    /// It goes on.
    Behind,
}

impl BoxEnd {
    /// `bottom` is where the box ends if the page is high enough.
    pub(super) fn new(bottom: f32, available: f32, starts: bool) -> Self {
        if !starts && bottom <= ROUNDING as f32 {
            BoxEnd::InFront
        } else if bottom <= available + ROUNDING as f32 {
            BoxEnd::At(bottom)
        } else {
            BoxEnd::Behind
        }
    }
}

impl LinesPlan {
    pub fn items(&self) -> &[ItemPart] {
        &self.items[..self.count]
    }

    /// What there is of a box that is the only item of itself.
    pub fn own_lane(&self) -> Option<&LanePart> {
        self.lanes().next()
    }

    pub fn lanes(&self) -> impl Iterator<Item = &LanePart> {
        self.items().iter().filter_map(|item| match item {
            ItemPart::Lane(lane) => Some(lane),
            ItemPart::Whole { .. } => None,
        })
    }
}

/// What a page or a column has of an item.
#[derive(Debug, Clone)]
pub(super) enum ItemPart {
    /// All of an item in a band that is not split: it is as the layout of the container has it, but moved down by `shift`.
    Whole { node: NodeId, shift: f32 },
    /// A part of an item in a band that is split.
    Lane(LanePart),
}

/// How far a container has come.
#[derive(Debug, Clone, Default)]
struct Progress {
    /// The items in front of this one have ended.
    first: usize,
    /// How far the ones from `first` on have come. The ones behind that have not started.
    lanes: Vec<LaneCut>,
    /// How much of the band that has started is on the pages in front.
    passed: f32,
    /// How much of its height a container that has one has used up on the pages in front. A break ends the part in front of it at
    /// the end of the page, and the room that is left there counts, too:
    /// https://drafts.csswg.org/css-break-4/#box-splitting, https://drafts.csswg.org/css-flexbox-1/#pagination
    consumed: f32,
}

impl Progress {
    fn lane(&self, item: usize) -> LaneCut {
        match item.checked_sub(self.first) {
            None => LaneCut::End,
            Some(index) => self.lanes.get(index).copied().unwrap_or(LaneCut::Start),
        }
    }

    fn set(&mut self, item: usize, lane: LaneCut) {
        let index = item - self.first;
        if self.lanes.len() <= index {
            self.lanes.resize(index + 1, LaneCut::Start);
        }
        self.lanes[index] = lane;
    }
}

/// How the band that is asked about is, for the fragment that is made.
#[derive(Debug, Clone, Copy, PartialEq)]
enum BandState {
    /// Nothing of it is on a page yet.
    New,
    /// It goes on.
    Started,
    Ended,
}

/// The part of a band that is split.
#[derive(Debug, Default)]
struct BandPart {
    lanes: Vec<LanePart>,
    /// How far the items have come behind it.
    progress: Vec<(usize, LaneCut)>,
    /// Where the items on the page end, and where the band does, with the margins of the items.
    used: f32,
    end: f32,
    /// Where what is to be seen of the items on the page ends.
    seen: f32,
    /// Whether the band goes on on the next page, and how much of it is on the pages up to there.
    goes_on: bool,
    passed: f32,
    /// Whether there is anything of the band on the page, and whether that has room there.
    placed: bool,
    fits: bool,
    end_of: EndOf,
}

/// Whether the lines of a flex container are rows.
pub(super) fn is_row(direction: taffy::FlexDirection) -> bool {
    matches!(direction, taffy::FlexDirection::Row | taffy::FlexDirection::RowReverse)
}

impl UmbruchTree<'_, '_> {
    /// Whether the box has a height of its own, or a least one.
    pub(super) fn has_height(&self, id: NodeId) -> bool {
        let style = self.computed_values.get(self.node(id).entity);
        style.is_some_and(|style| style.position.height != GenericSize::Auto || !style.position.min_height.fits_content())
    }

    /// Whether there is a box in a cell whose height is a percentage of the one of the cell.
    pub(super) fn has_percent_height_in(&self, cell: NodeId) -> bool {
        let is_percent = |size: GenericSize| matches!(size, GenericSize::LengthPercentage(size) if !matches!(size, LengthPercentage::PixelLength(_)));
        self.nodes.children(cell).chain(self.node(cell).atoms.iter().copied()).any(|kid| {
            let style = self.computed_values.get(self.node(kid).entity);
            style.is_some_and(|style| is_percent(style.position.height) || is_percent(style.position.min_height))
        })
    }

    /// Whether a row of a grid can be higher than the items in it need.
    pub(super) fn has_fixed_rows(&self, id: NodeId) -> bool {
        let style = &self.node(id).style;
        let fixed = |track: &taffy::TrackSizingFunction| {
            !track.min_sizing_function().is_intrinsic() || !track.max_sizing_function().is_intrinsic()
        };
        style.display == taffy::Display::Grid
            && (style.grid_auto_rows.iter().any(fixed)
                || style.grid_template_rows.iter().any(|component| match component {
                    taffy::style::GridTemplateComponent::Single(track) => fixed(track),
                    taffy::style::GridTemplateComponent::Repeat(repeat) => repeat.tracks.iter().any(fixed),
                }))
    }

    /// Whether the container makes an item as high as its lines.
    fn is_stretched(&self, container: NodeId, item: NodeId) -> bool {
        let (style, node) = (&self.node(container).style, self.node(item));
        let own = node.item_style.as_ref().unwrap_or(&node.style);
        if !own.size.height.is_auto() || node.content == Content::Replaced {
            return false;
        }
        if style.display == taffy::Display::Flex && !is_row(style.flex_direction) {
            // (an item of a column is as high as its share of the height of the container)
            return self.node(container).lines.as_ref().is_some_and(|lines| lines.fixed);
        }
        !own.margin.top.is_auto()
            && !own.margin.bottom.is_auto()
            && matches!(own.align_self.unwrap_or(style.align_items).keyword, AlignItemsKeyword::Normal | AlignItemsKeyword::Stretch)
    }

    /// The lines of a container as it is laid out now: the top and the bottom of each, and the first and the last one that
    /// every item is in.
    fn lines_as_laid_out(&self, container: NodeId, items: &[NodeId]) -> (Vec<(f32, f32)>, Vec<(usize, usize)>) {
        let node = self.node(container);
        if node.is_own_lane() {
            return (vec![(0.0, node.layout.size.height)], vec![(0, 0)]);
        }
        if let (DetailedLayoutInfo::Grid(grid), Some(tracks)) = (&node.detailed, &node.grid_tracks) {
            if node.style.display == taffy::Display::Grid && grid.items.len() == items.len() && !tracks.rows.is_empty() {
                let last = tracks.rows.len() - 1;
                let rows = tracks.rows.iter().map(|row| (row.start, row.end)).collect();
                let of = grid.items.iter().map(|item| {
                    let first = (usize::from(item.row_start).max(1) - 1).min(last);
                    (first, (usize::from(item.row_end).max(2) - 2).clamp(first, last))
                });
                return (rows, of.collect());
            }
        }
        // The lines of a flex container are where its items are: an item that starts below the ones in front of it is in
        // the next line.
        let margin_box = |id: NodeId| {
            let layout = &self.node(id).layout;
            (layout.location.y - layout.margin.top, layout.location.y + layout.size.height + layout.margin.bottom)
        };
        let mut order: Vec<(usize, (f32, f32))> = items.iter().map(|&id| margin_box(id)).enumerate().collect();
        order.sort_by(|a, b| a.1.0.total_cmp(&b.1.0));
        let mut lines: Vec<(f32, f32)> = vec![];
        let mut of = vec![(0, 0); items.len()];
        for (item, (top, bottom)) in order {
            match lines.last_mut() {
                // (the highest item of a line is as high as the line)
                Some(line) if top < line.1 - 0.01 || top <= line.0 => line.1 = line.1.max(bottom),
                _ => lines.push((top, bottom)),
            }
            of[item] = (lines.len() - 1, lines.len() - 1);
        }
        (lines, of)
    }

    /// The margins of an item at its top and its bottom. (The room that an `auto` one takes in a column with a height is a part of the
    /// line of the item, which can start on a page that has nothing else of it. It is not cut off at the top of the next one.)
    fn margins_in_line(&self, container: NodeId, item: NodeId) -> (f32, f32) {
        let Node { style, lines, .. } = self.node(container);
        let is_column = style.display == taffy::Display::Flex && !is_row(style.flex_direction);
        let is_room = is_column && lines.as_ref().is_some_and(|lines| lines.fixed);
        let (own, margin) = (self.item_style(item).margin, self.node(item).layout.margin);
        let used = |own: taffy::LengthPercentageAuto, margin: f32| if is_room && own.is_auto() { 0.0 } else { margin };
        (used(own.top, margin.top), used(own.bottom, margin.bottom))
    }

    /// How far the content of a box reaches below the top of its border box, or how high the box is if that is more. (Not what it
    /// clips, and not what is out of the flow.)
    pub(super) fn reach(&self, id: NodeId) -> f32 {
        let own = self.node(id).layout.size.height;
        // (as for the lines of a paragraph, which are sums)
        self.end_of_content(id).filter(|&content| content > own + REACH).unwrap_or(own)
    }

    /// Where the content of a box ends, below the top of its border box.
    fn end_of_content(&self, id: NodeId) -> Option<f32> {
        let node = self.node(id);
        if self.clips(id) || node.orthogonal || node.flow.is_vertical() {
            return None;
        }
        let layout = &node.layout;
        if let Some(columns) = &node.columns {
            // (what has no room in the columns is below the last one)
            let plan = &columns.layouts.as_ref()?.plan;
            let ends = plan.used.iter().enumerate().map(|(index, used)| plan.row_of(index).0.top + used);
            return Some(layout.border.top + layout.padding.top + ends.fold(0.0, f32::max));
        }
        Some(match node.content {
            Content::Blocks => {
                let kids = self.nodes.children(id).filter(|&kid| {
                    !super::tree::node_is_out_of_flow(self, kid) && self.node(kid).style.display != taffy::Display::None
                });
                kids.map(|kid| self.node(kid).layout.location.y + self.reach(kid)).fold(0.0, f32::max)
            }
            Content::Inline => layout.border.top + layout.scrollable_overflow_rect.bottom(),
            Content::Table => self.end_of_cells(id, |cell| self.reach(cell)),
            Content::Replaced => 0.0,
        })
    }

    /// [`Self::reach`], without room that has nothing in it ([`Node::blank_below`]): it does not have to be on the page.
    pub(super) fn reach_seen(&self, id: NodeId) -> f32 {
        let own = self.node(id).layout.size.height;
        match self.end_of_content(id) {
            Some(end) if end > own + REACH => self.end_of_seen(id, end).max(own),
            _ => own,
        }
    }

    /// Where the content of a cell ends without the room below it, if it is at the top. (The cell is as high as its row.)
    pub(super) fn end_in_cell(&self, cell: NodeId) -> f32 {
        self.end_of_content(cell).map_or(0.0, |end| self.end_of_seen(cell, end))
    }

    /// `end` ([`Self::end_of_content`]), without room that has nothing in it.
    fn end_of_seen(&self, id: NodeId, end: f32) -> f32 {
        match self.node(id).content {
            _ if self.node(id).columns.is_some() => end,
            Content::Inline => end - self.node(id).blank_below,
            Content::Table => self.end_of_cells(id, |cell| self.reach_seen(cell)),
            _ => {
                let kids = self.nodes.children(id).filter(|&kid| {
                    !super::tree::node_is_out_of_flow(self, kid) && self.node(kid).style.display != taffy::Display::None
                });
                kids.map(|kid| self.node(kid).layout.location.y + self.end_seen(kid)).fold(0.0, f32::max)
            }
        }
    }

    /// [`Self::reach_seen`] of a box in one that it sticks out of. If it is as high as its content, that says where it ends.
    fn end_seen(&self, id: NodeId) -> f32 {
        let node = self.node(id);
        let own = node.layout.size.height;
        let is_paragraph = node.content == Content::Inline && node.style.size.height.is_auto() && node.style.min_size.height.is_auto();
        let ends_with_it = |end: f32| end + REACH >= own;
        match self.end_of_content(id) {
            Some(end) if is_paragraph && ends_with_it(end) => end - node.blank_below,
            _ => self.reach_seen(id),
        }
    }

    /// Whether a box is not as high as its content, which reaches down to `reach`. (A percentage can be `auto`, and the height is
    /// the one of the content then.)
    fn has_exact_height(&self, id: NodeId, reach: f32) -> bool {
        let node = self.node(id);
        let height = node.style.size.height.into_raw();
        // (the least height of a box with an `aspect-ratio` is the one of its content: CSS Sizing 4, 5.1.2)
        let grows = height.is_auto() && node.style.aspect_ratio.is_some() && !self.clips(id);
        // (the height of a table is a least height: CSS 2.1, 17.5.3)
        if node.content == Content::Table {
            return false;
        }
        height.tag() == taffy::CompactLength::LENGTH_TAG
            || node.lines.as_ref().is_some_and(|lines| lines.given == Some(Given::Exact))
            || (reach > node.layout.size.height + REACH && !grows)
            || self.is_limited(id)
    }

    /// Whether a box is less high than its content needs because of its greatest height.
    fn is_limited(&self, id: NodeId) -> bool {
        let Node { style, layout, .. } = self.node(id);
        let edge = || layout.padding.bottom + layout.border.bottom;
        !style.max_size.height.is_auto() && self.end_of_content(id).is_some_and(|content| content + edge() > layout.size.height + REACH)
    }

    /// Whether the box of an item ends where it does in the layout as a whole, even if its content is higher: it has a height,
    /// or its container has one and stretches it. (An item of a column is as high as its content at least.)
    fn has_exact_item(&self, container: NodeId, item: NodeId, reach: f32) -> bool {
        self.has_exact_height(item, reach) || self.gives_height(container, item) == Some(Given::Exact)
    }

    /// The height that a container gives to an item, if it has one.
    pub(super) fn gives_height(&self, container: NodeId, item: NodeId) -> Option<Given> {
        let Node { style, lines, .. } = self.node(container);
        let has_length = style.size.height.into_raw().tag() == taffy::CompactLength::LENGTH_TAG;
        let given = if has_length { Given::Exact } else { lines.as_ref()?.given? };
        if style.display == taffy::Display::Flex && !is_row(style.flex_direction) {
            let has_share = self.node(item).style.size.height.is_auto() && self.item_style(item).flex_grow > 0.0;
            return has_share.then_some(Given::AtLeast);
        }
        self.is_stretched(container, item).then_some(given)
    }

    /// Whether nothing of the content of a box is to be seen below it.
    pub(super) fn clips(&self, id: NodeId) -> bool {
        self.node(id).style.overflow.y != taffy::Overflow::Visible
    }

    /// Whether a box with a height is on one page as a whole though it could be cut: it is as small as a table row that is
    /// not split. (Browsers cut it wherever the page ends, as a column does here.) One that is monolithic is kept whole on any
    /// page that has room for it.
    fn is_kept_whole(&self, id: NodeId, page: (f32, f32), level: BreakLevel) -> bool {
        let node = self.node(id);
        let is_forced = node.content().is_some_and(|inner| inner.forced != (false, false));
        if self.is_monolithic(id) {
            return self.reach(id) <= page.1;
        }
        level == BreakLevel::Page && RowSize::new(self.reach(id), page, is_forced).small
    }

    /// Finds the lines of a container as it is laid out now, in a flow on pages of this size.
    fn find_lines(&self, container: NodeId, page: (f32, f32)) -> Lines {
        let nodes: Vec<NodeId> = self.cells_of(container).collect();
        let (mut rows, of) = self.lines_as_laid_out(container, &nodes);
        let ends = rows.iter().map(|row| row.1).collect();
        let LinesNode { own, fixed, fixed_rows, flow, .. } = **self.node(container).lines.as_ref().expect("the container is split between its lines");
        if fixed && !rows.is_empty() {
            // (the lines are from the top of the container to its end, with the room that `align-content` and
            // `justify-content` leave behind them, so that a page can end in it)
            let Node { layout, style, .. } = self.node(container);
            let gap = style.gap.height.into_raw();
            let gap = if gap.tag() == taffy::CompactLength::LENGTH_TAG { gap.value() } else { 0.0 };
            for row in 1..rows.len() {
                rows[row - 1].1 = rows[row - 1].1.max(rows[row].0 - gap);
            }
            let last = rows.len() - 1;
            rows[0].0 = rows[0].0.min(layout.border.top + layout.padding.top);
            rows[last].1 = rows[last].1.max(layout.size.height - layout.border.bottom - layout.padding.bottom);
        }
        let mut spanned = vec![false; rows.len()];
        for &(first, last) in &of {
            spanned[first + 1..=last].fill(true);
        }
        let mut breaks = vec![super::flow::Breaks::default(); rows.len()];
        let mut items = vec![];
        for (&node, &rows_of) in nodes.iter().zip(&of) {
            let (layout, lane) = (&self.node(node).layout, self.node(node).lane.as_ref().expect("the item is a lane"));
            breaks[rows_of.0].merge(lane.breaks.0);
            if let Some(behind) = breaks.get_mut(rows_of.1 + 1) {
                behind.merge(lane.breaks.1);
            }
            let top = if own { 0.0 } else { layout.location.y };
            let height = layout.size.height;
            let (reaches, seen) = (self.reach(node), self.reach_seen(node));
            let reach = if lane.fixed || fixed { reaches } else { height };
            // (the rows of a table that is split are as high as they are without a container that stretches it)
            let is_stretched_table = self.node(node).content == Content::Table && self.gives_height(container, node).is_some();
            items.push(LineItem {
                node,
                rows: rows_of,
                band: 0,
                top,
                bottom: top + height,
                margin: if own { (0.0, 0.0) } else { self.margins_in_line(container, node) },
                reach: top + seen,
                blank: reaches - seen,
                whole: lane.kind == LaneKind::Whole
                    || (lane.fixed && self.is_kept_whole(node, page, flow.level))
                    || (is_stretched_table && reach <= page.1),
                natural: reach,
                exact: self.has_exact_item(container, node, reach),
                follows: false,
            });
        }
        // (what an item with nothing in it is stretched to is not a height of its own: if the margin below the others does not fit
        // on the page, it is cut off, and does not go on because of that item)
        if !fixed && !fixed_rows {
            let is_empty = |item: &LineItem| self.node(item.node).lane.as_ref().is_some_and(|lane| lane.only_stretched);
            let lines_of_others: Vec<(usize, usize)> = items.iter().filter(|item| !is_empty(item)).map(|item| item.rows).collect();
            for item in &mut items {
                item.follows = is_empty(item) && lines_of_others.contains(&item.rows);
            }
        }
        let mut in_rows = vec![vec![]; rows.len()];
        for (index, item) in items.iter().enumerate() {
            in_rows[item.rows.0].push(index);
        }
        let mut bands: Vec<Band> = vec![];
        let mut start = 0;
        for row in 1..=rows.len() {
            if row < rows.len() && spanned[row] {
                continue;
            }
            let rows_of_band = std::mem::replace(&mut start, row)..row;
            let mut found: Vec<usize> = in_rows[rows_of_band.clone()].concat();
            if found.is_empty() {
                continue;
            }
            found.sort_unstable();
            let (top, bottom) = (rows[rows_of_band.start].0, rows[rows_of_band.end - 1].1);
            let needed = found.iter().map(|&item| items[item].reach).fold(top, f32::max);
            let margin = found.iter().map(|&item| &items[item]).filter(|item| item.rows.0 == rows_of_band.start).map(|item| item.margin.0);
            let margin = margin.fold(f32::INFINITY, f32::min);
            for &item in &found {
                items[item].band = bands.len();
            }
            bands.push(Band {
                rows: rows_of_band,
                items: found,
                top,
                bottom,
                needed,
                margin: if margin.is_finite() { margin.max(0.0) } else { 0.0 },
                size: RowSize { small: false, ..RowSize::new(bottom.max(needed) - top, page, false) },
            });
        }
        for band in &mut bands {
            band.size = if own { RowSize { small: items[0].whole, ..band.size } } else { RowSize::new(band.size.height, page, false) };
        }
        let in_order = bands.windows(2).all(|two| two[0].items.last() < two[1].items.first());
        let breaks = breaks.into_iter().map(|breaks| flow.break_between(breaks)).collect();
        Lines { height: self.node(container).layout.size.height, exact: self.has_exact_height(container, 0.0), rows, ends, breaks, items, bands, in_order, forced: false }
    }

    /// Lays out an item as if its container did not stretch it, runs `then`, and gives the tree the layout back that it has.
    /// The box itself stays where it is. (An item that is as high as it is because of a height stays as it is.)
    fn naturally<R>(&mut self, id: NodeId, then: impl FnOnce(&mut Self) -> R) -> R {
        let node = self.node(id);
        let layout = node.layout;
        // (a box that is the only item of itself is as it is)
        let is_exact = || {
            let parent = self.flow.as_ref().and_then(|flow| flow.parents[self.nodes.slot(id)]);
            // (an item that has grown is higher than its content, or as high, and its own items are where this height has them)
            parent.is_some_and(|parent| {
                self.node(parent).lines.is_some()
                    && (self.has_exact_height(id, self.reach(id)) || self.gives_height(parent, id).is_some())
            })
        };
        // A table's height belongs to its rows. Measuring it without the grid area would lose a percentage height.
        let has_height = !node.style.size.height.is_auto() || node.table_height().is_some();
        if has_height || node.is_own_lane() || node.orthogonal || node.flow.is_vertical() || is_exact() {
            return then(self);
        }
        let before = self.snapshot(id);
        let below = self.nodes_below(id);
        let inputs = LayoutInput {
            known_dimensions: Size { width: Some(layout.size.width), height: None },
            known_dimensions_are_definite: Size { width: true, height: true },
            parent_size: Size { width: Some(layout.size.width), height: None },
            available_space: Size { width: AvailableSpace::Definite(layout.size.width), height: AvailableSpace::MaxContent },
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            run_mode: RunMode::PerformLayout,
            vertical_margins_are_collapsible: Line::FALSE,
        };
        let height = self.compute_child_layout(id, inputs).size.height;
        self.node_mut(id).layout.size.height = height.min(layout.size.height);
        let result = then(self);
        self.reset_floats(&below);
        for (id, snap) in before {
            snap.restore(self.node_mut(id));
        }
        // (what Taffy has kept is not what the tree has now)
        self.clear_caches(&below);
        result
    }

    /// Finds the lines of a container, and what is asked about its items, as it is laid out now.
    pub(super) fn add_lines(&mut self, container: NodeId, page: (f32, f32), containers: &mut Containers) {
        let mut lines = self.find_lines(container, page);
        let is_own = self.node(container).is_own_lane();
        // (a band that is small on this page can have started on one that is less wide, where it is not)
        let one_width = self.lowest_pages.len() <= 1 && !self.side_floats;
        // (one that is the last goes on for the height of the container)
        let is_fixed = self.node(container).lines.as_ref().is_some_and(|lines| lines.fixed);
        let last = lines.bands.len().checked_sub(1);
        for band in 0..lines.bands.len() {
            let may_force = |&item: &usize| self.may_force(lines.items[item].node);
            // (nobody asks about the items of a band that is not split)
            if one_width && !(is_fixed && Some(band) == last) && lines.bands[band].size.small && !lines.bands[band].items.iter().any(may_force) {
                continue;
            }
            let mut forced = false;
            for index in lines.bands[band].items.clone() {
                let item = &mut lines.items[index];
                let (node, kind) = (item.node, self.node(item.node).lane.as_ref().map(|lane| lane.kind));
                let mut edges = edges_of(self, node);
                if self.node(node).content == Content::Table {
                    // (they are in the flow of the table)
                    (edges.top, edges.bottom) = (0.0, 0.0);
                }
                // (the edge at the bottom is where the height ends, and not below the content)
                if item.exact && self.node(node).lane.as_ref().is_some_and(|lane| lane.fixed) {
                    edges.bottom = 0.0;
                }
                containers.edges.insert(node, edges);
                if item.whole {
                    if item.natural <= item.bottom - item.top {
                        item.natural = self.naturally(node, |tree| tree.node(node).layout.size.height);
                    }
                    continue;
                }
                forced |= match kind {
                    Some(LaneKind::Nested) if node != container && self.node(node).lines.is_some() => {
                        self.naturally(node, |tree| tree.add_lines(node, page, containers));
                        containers.lines[&node].forced
                    }
                    // (the column breaks in a container with columns are its own)
                    Some(LaneKind::Nested) => self.node(node).content().is_some_and(|inner| inner.forced.0),
                    _ => self.node(node).content().is_some_and(|inner| inner.forced != (false, false)),
                };
            }
            let found = &mut lines.bands[band];
            let size = RowSize::new(found.bottom.max(found.needed) - found.top, page, forced);
            found.size = if is_own { RowSize { small: found.size.small && !forced, ..size } } else { size };
        }
        lines.forced = lines.bands.iter().any(|band| band.size.forced)
            || lines.bands.iter().skip(1).any(|band| lines.breaks[band.rows.start].0.is_forced());
        // (the ones of a box that is the only item of itself are there already, if anybody asks for them)
        if !is_own || !containers.edges.contains_key(&container) {
            containers.edges.insert(container, edges_of(self, container));
        }
        containers.lines.insert(container, Rc::new(lines));
    }

    /// Whether there may be a forced break in an item, or in a container.
    pub(super) fn may_force(&self, id: NodeId) -> bool {
        let node = self.node(id);
        node.lines.as_ref().is_some_and(|lines| lines.may_force) || node.content().is_some_and(|inner| inner.forced != (false, false))
    }

    /// Lays out what the page has of the items of a container that is cut, which was laid out as a whole. The layouts are
    /// kept for the [`Writer`](super::Writer), and the boxes have the ones from before afterwards.
    pub(super) fn layout_items(&mut self, plan: &LinesPlan) {
        for lane in plan.lanes() {
            let id = lane.cell;
            let layout = match &lane.content {
                LaneContent::Nothing | LaneContent::LaidOut { .. } => continue,
                LaneContent::Cut(columns) => LaneLayout::Columns(self.layout_lane(lane, columns)),
                LaneContent::Columns(columns) => LaneLayout::Columns(Rc::new(self.layout_in_columns(id, columns.clone(), None))),
                LaneContent::Whole => LaneLayout::Boxes(self.naturally(id, |tree| Rc::new(tree.snapshot(id)))),
                LaneContent::Lines(plan) => LaneLayout::Boxes(self.naturally(id, |tree| {
                    tree.layout_items(plan);
                    Rc::new(tree.snapshot(id))
                })),
            };
            if let Some(node) = self.node_mut(id).lane.as_mut() {
                node.layout = Some(layout);
            }
        }
    }
}

/// The layouts of the boxes of an item.
pub(super) type Boxes = Rc<HashMap<NodeId, Snap>>;

impl TreeService<'_, '_, '_> {
    fn lines_in(&mut self, scope: Scope, container: NodeId) -> Rc<Lines> {
        self.with_containers(scope, |containers| containers.lines.get(&container).cloned()).expect("the container is laid out in the flow")
    }

    /// The height of a container that is never split: it has one line, which is small.
    pub(super) fn small_lines(&mut self, container: NodeId, scope: Scope) -> Option<f32> {
        let lines = self.lines_in(scope, container);
        // (what sticks out of it at the bottom needs room on the page, too)
        let sticks_out = lines.bands.iter().any(|band| band.needed > lines.height + ROUNDING as f32);
        let page = self.with_containers(scope, |containers| containers.page);
        let is_small = || match self.tree.node(container).is_own_lane() {
            true => lines.bands[0].size.small,
            false => RowSize::new(lines.height, page, lines.forced).small,
        };
        (lines.bands.len() == 1 && is_small() && !sticks_out).then_some(lines.height)
    }

    /// How far a container has come at a cut of it, or at its start.
    fn progress(&self, cut: Option<ContainerCut>) -> Progress {
        match cut.and_then(|cut| cut.lanes).map(|list| self.cut_lists.get(list)) {
            Some([LaneCut::At(first), LaneCut::At(passed), LaneCut::At(consumed), lanes @ ..]) => Progress {
                first: first.item as usize,
                lanes: lanes.to_vec(),
                passed: dequantize(passed.offset()),
                consumed: dequantize(consumed.offset()),
            },
            _ => Progress::default(),
        }
    }

    /// The places to break at in front of every item of a container, and in front of its end. What is counted for the height
    /// of a band is more than any part of one has.
    fn places_in_front(&mut self, container: NodeId) -> Rc<[u32]> {
        if let Some(places) = self.item_places.get(&container) {
            return places.clone();
        }
        let of_band = self.last_offset() + 1;
        let mut sum = 0;
        let mut places = vec![0];
        for item in self.tree.cells_of(container).collect::<Vec<_>>() {
            sum += self.places_in_lane(item).passed(LaneCut::End) + of_band;
            places.push(sum);
        }
        let places: Rc<[u32]> = places.into();
        self.item_places.insert(container, places.clone());
        places
    }

    pub(super) fn places_of_lines(&mut self, container: NodeId) -> Places {
        let last = *self.places_in_front(container).last().expect("the end is always there");
        Places::of_offsets(last + self.last_offset() + 1)
    }

    /// The cut of a container that goes on in a band (`band`, if it has started) or in front of one.
    fn cut_of_lines(&mut self, container: NodeId, lines: &Lines, progress: &Progress, band: Option<(usize, f32)>, consumed: f32) -> ContainerCut {
        let count = lines.items.len();
        let mut first = (progress.first..count).find(|&item| progress.lane(item) != LaneCut::End).unwrap_or(count - 1);
        if let Some((band, _)) = band.filter(|_| lines.in_order) {
            // (a band whose items have ended goes on for its height: its last item says so)
            first = first.min(*lines.bands[band].items.last().expect("the band has items"));
        }
        let last = (first..count).rev().find(|&item| progress.lane(item) != LaneCut::Start);
        let offset = band.map_or(0, |(_, passed)| quantize(passed)).min(self.last_offset());
        let consumed = quantize(consumed.min(1.0e6));
        let mut list = vec![
            LaneCut::At(ContainerCut::at_item(first)),
            LaneCut::At(ContainerCut::at_offset(offset)),
            LaneCut::At(ContainerCut::at_offset(consumed)),
        ];
        let in_front = self.places_in_front(container);
        let mut passed = in_front[first] + offset;
        for item in first..last.map_or(first, |last| last + 1) {
            let lane = progress.lane(item);
            let closed = lane == LaneCut::End && !lines.in_order && band.is_none_or(|(band, _)| band != lines.items[item].band);
            passed += if closed { in_front[item + 1] - in_front[item] } else { self.places_in_lane(lines.items[item].node).passed(lane) };
            list.push(lane);
        }
        self.cut_lists.cut_behind(&list, passed)
    }

    /// How a band is where the container goes on.
    fn state_of(&self, band: &Band, progress: &Progress) -> BandState {
        let lanes = || band.items.iter().map(|&item| progress.lane(item));
        // (no item of it may have started yet, but its height has)
        let signal = band.items.contains(&progress.first)
            && (progress.lanes.first() == Some(&LaneCut::End) || (progress.lanes.is_empty() && progress.passed > 0.0));
        if signal || lanes().any(|lane| matches!(lane, LaneCut::At(_))) {
            BandState::Started
        } else if lanes().all(|lane| lane == LaneCut::End) {
            BandState::Ended
        } else if lanes().any(|lane| lane == LaneCut::End) {
            BandState::Started
        } else {
            BandState::New
        }
    }

    /// The fragments that a container can have in a room, in the order of growing content: they end in front of a band, or
    /// inside of one that is split. If nothing fits, there is one with the least that can be placed.
    pub(super) fn lines_fragments(&mut self, container: NodeId, from: Option<ContainerCut>, scope: Scope, room: Room) -> Fragments {
        let lines = self.lines_in(scope, container);
        let edges = self.edges_in(scope, container).expect("the container is laid out in the flow");
        let available = if room.last { f32::INFINITY } else { room.available as f32 + ROUNDING as f32 };
        let mut progress = self.progress(from);
        let started = lines.bands.iter().position(|band| self.state_of(band, &progress) == BandState::Started);
        let counts = |level: BreakLevel| level == BreakLevel::Column || room.page_breaks;
        // whether what reaches down to a place has no room here, but on another page, or maybe in another column if this one is the
        // last (the columns can be balanced in another way)
        let has_room_elsewhere =
            |reach: f32| f64::from(reach) > room.available + ROUNDING && (room.last || f64::from(reach) <= room.fresh + ROUNDING);

        let mut items: Vec<ItemPart> = vec![];
        let mut found: Vec<(Fragment, usize)> = vec![];
        let mut flags = EndOf::default();
        // where the last band on the page starts and ends (`None` for one that is as the layout has it), and its number
        let mut before: Option<(usize, f32, Option<f32>)> = None;
        let mut used = 0.0f32;
        let mut seen = 0.0f32;
        let mut sticks_out = false;
        let mut ended = true;
        // where the box of the container ends, if it has a height
        let bottom = self.has_fixed_height(container).then(|| self.end_of_box(container, lines.height - progress.consumed, from.is_none()));
        let before_page = progress.consumed;
        let consumed = |used: f32| match bottom {
            Some(_) => before_page + if room.last { used } else { room.available as f32 },
            None => 0.0,
        };
        // how much lower that is than the layout has it below the last band
        let mut extra = 0.0;
        // (the band that has started comes first, wherever it is)
        let order = started.into_iter().chain((0..lines.bands.len()).filter(|&band| Some(band) != started));
        for index in order {
            let band = &lines.bands[index];
            let state = self.state_of(band, &progress);
            if state == BandState::Ended {
                continue;
            }
            let (kind, level) = lines.breaks[band.rows.start];
            // where the top of the band would be on the page if all of it was there
            let place = match before {
                None if from.is_none() => band.top,
                None if state == BandState::Started => -progress.passed,
                // (the margins in front of the content of a page are truncated, but not behind a forced break)
                None if kind.is_forced() => 0.0,
                None => -band.margin,
                Some((last, place, None)) => place + band.top - lines.bands[last].top,
                Some((last, _, Some(end))) => end + band.top - lines.bands[last].bottom,
            };
            if before.is_some() {
                // (the last page has all that is left)
                let forced = kind.is_forced() && counts(level) && !room.last;
                let end = EndOf {
                    kind: if forced || kind == BreakKind::Avoid { kind } else { BreakKind::Allowed },
                    level: if forced || kind == BreakKind::Avoid { level } else { BreakLevel::Column },
                    ..flags
                };
                let cut = self.cut_of_lines(container, &lines, &progress, None, consumed(used));
                found.push((end.fragment(Some(cut), used), items.len()));
                if forced || used > available {
                    ended = false;
                    break;
                }
            }
            let is_last = lines.items.iter().enumerate().all(|(item, entry)| entry.band == index || progress.lane(item) == LaneCut::End);
            // (what the pages in front have left empty counts for the height: https://drafts.csswg.org/css-break-4/#box-splitting. So
            // the room behind the last band can be less than in the layout)
            extra = bottom.filter(|_| is_last && lines.in_order).map_or(0.0, |bottom| {
                let end = |item: usize| lines.items[item].bottom + lines.items[item].margin.1;
                let content = || band.items.iter().map(|&item| end(item)).fold(lines.ends[band.rows.end - 1], f32::max) + edges.bottom;
                let lowest = if lines.exact { band.needed } else { band.needed.max(content()) };
                (bottom - (place + lines.height - band.top)).max((lowest - lines.height).min(0.0))
            });
            let behind = lines.height - band.bottom;
            let new = state == BandState::New;
            let needed = place + if is_last { (lines.height + extra).max(band.needed) } else { band.needed } - band.top;
            // (one that is small and is higher only because the container is goes on for that)
            let empty = extra.min(lines.height + extra - band.needed);
            let goes_on_empty = empty > ROUNDING as f32 && needed - empty <= available;
            let has_no_break = || !room.last && f64::from(needed) <= room.fresh + ROUNDING && self.has_no_break(container, &lines, band);
            if new && !band.size.forced && (needed <= available || (band.size.small && !goes_on_empty) || has_no_break()) {
                if needed > available && before.is_some() {
                    ended = false;
                    break;
                }
                items.extend(band.items.iter().map(|&item| ItemPart::Whole { node: lines.items[item].node, shift: place - band.top }));
                for &item in &band.items {
                    progress.set(item, LaneCut::End);
                }
                // (what sticks out of the last item does not move down what follows the container)
                // (but it needs room on the page, if there is a page that has it)
                let bottom = band.items.iter().map(|&item| lines.items[item].bottom).fold(band.top, f32::max);
                let reach = place + band.needed - band.top;
                sticks_out |= has_room_elsewhere(reach);
                seen = seen.max(reach);
                used = used.max(if sticks_out { reach } else { place + bottom - band.top });
                before = Some((index, place, None));
                continue;
            }
            let from_top = before.is_none() && from.is_some();
            let asked = BandRoom { place, from_top, alone: before.is_none(), extra, room };
            let mut part = self.fill_band(container, &lines, index, &progress, state, scope, asked);
            if is_last && !part.goes_on && part.end + behind > available {
                // (the edge of the container is not left alone on the next page)
                let room = room.with_available(room.available - f64::from(behind));
                part = self.fill_band(container, &lines, index, &progress, state, scope, BandRoom { room, ..asked });
            }
            // (the room of an `auto` margin in front of an item can be all that the page has of the band)
            let has_room_only = part.goes_on && !part.placed && band.items.iter().all(|&item| self.starts_below(container, &lines.items[item], place - band.top, available));
            if before.is_some() && !(part.placed && part.fits) && !has_room_only {
                ended = false;
                break;
            }
            for &(item, lane) in &part.progress {
                progress.set(item, lane);
            }
            items.extend(part.lanes.into_iter().map(ItemPart::Lane));
            used = used.max(part.used);
            seen = seen.max(part.seen);
            if part.goes_on {
                let end = EndOf {
                    orphans: flags.orphans | part.end_of.orphans,
                    widows: flags.widows | part.end_of.widows,
                    avoid: flags.avoid | part.end_of.avoid,
                    footnotes: flags.footnotes.plus(part.end_of.footnotes),
                    ..part.end_of
                };
                let cut = self.cut_of_lines(container, &lines, &progress, Some((index, part.passed)), consumed(used));
                found.push((end.fragment(Some(cut), used), items.len()));
                ended = false;
                break;
            }
            (flags.orphans, flags.widows) = (flags.orphans | part.end_of.orphans, flags.widows | part.end_of.widows);
            flags.avoid |= part.end_of.avoid;
            flags.footnotes = flags.footnotes.plus(part.end_of.footnotes);
            before = Some((index, place, Some(part.end)));
        }
        let is_whole = ended && from.is_none() && items.iter().all(|item| matches!(item, ItemPart::Whole { .. }));
        if is_whole {
            found.push((whole(if sticks_out { used.max(lines.height) } else { lines.height }), items.len()));
        } else if ended {
            let end = match before {
                Some((last, place, None)) => place + lines.height + extra - lines.bands[last].top,
                Some((last, _, Some(end))) => end + lines.height - lines.bands[last].bottom,
                None => edges.bottom,
            };
            // (what sticks out of the container is beside what follows it, if the page has room for it)
            let own_bottom = bottom.filter(|&bottom| lines.exact && bottom > ROUNDING as f32 && seen <= available && !has_room_elsewhere(seen));
            found.push((flags.fragment(None, own_bottom.unwrap_or(f32::INFINITY).min(end.max(used))), items.len()));
        }
        // (the content grows from fragment to fragment, and a few that fill the page are enough)
        let fitting = found.iter().take_while(|(fragment, _)| fragment.used <= f64::from(available)).count();
        let found = if fitting == 0 { &found[..1] } else { &found[fitting.saturating_sub(MOST)..fitting] };
        let items: Rc<[ItemPart]> = items.into();
        let bottom = bottom.filter(|_| lines.exact);
        let part = |&(ref fragment, count): &(Fragment, usize)| {
            let height = fragment.used as f32;
            let available = if fragment.end.is_some() { height } else { f32::INFINITY };
            let box_end = bottom.map(|bottom| BoxEnd::new(bottom, available, from.is_none()));
            let plan = LinesPlan { height, whole: Some(lines.height), box_end, items: items.clone(), count };
            (!is_whole || fragment.end.is_some()).then(|| Part::Lines(Rc::new(plan)))
        };
        Fragments { list: found.iter().map(|&(fragment, _)| fragment).collect(), parts: found.iter().map(part).collect() }
    }

    /// The part of a container that has nothing of its items.
    pub(super) fn empty_lines(&self) -> Part {
        Part::Lines(Rc::new(LinesPlan { height: 0.0, whole: None, box_end: None, items: Rc::from([]), count: 0 }))
    }

    /// Whether a band can be higher than what is in its items: a line or an item has a height.
    fn has_strut(&mut self, container: NodeId, lines: &Lines, band: &Band, scope: Scope) -> bool {
        let fixed_rows = self.tree.node(container).lines.as_ref().is_some_and(|lines| lines.fixed_rows);
        let has_height = |item: &usize| {
            let item = &lines.items[*item];
            !item.follows && self.tree.node(item.node).lane.as_ref().is_some_and(|lane| lane.fixed)
        };
        if !fixed_rows && !band.items.iter().any(has_height) {
            return false;
        }
        if band.rows.len() > 1 {
            return true;
        }
        let mut needed = 0.0f32;
        for item in band.items.iter().map(|&item| &lines.items[item]) {
            // (one that has a height, and is a container, is as high as that, and not as what is in it)
            if self.is_fixed(item) && self.tree.node(item.node).lines.is_some() {
                return true;
            }
            let height = if item.whole || self.tree.node(item.node).lane.as_ref().is_some_and(|lane| lane.kind == LaneKind::Nested) {
                item.natural
            } else {
                self.lane_height(item.node, scope)
            };
            needed = needed.max(item.margin.0 + height + item.margin.1);
        }
        band.bottom - band.top > needed + 0.5
    }

    /// The part of a band that is split, in the room that is left for it.
    #[allow(clippy::too_many_arguments)]
    fn fill_band(&mut self, container: NodeId, lines: &Lines, index: usize, progress: &Progress, state: BandState, scope: Scope, asked: BandRoom) -> BandPart {
        let part = self.try_band(container, lines, index, progress, state, scope, asked, false);
        // (in a container that has a height an item can be aligned below the first page)
        let is_lower = part.goes_on && self.has_fixed_height(container) && part.passed > progress.passed + 1.0;
        if part.placed || is_lower || !asked.alone {
            return part;
        }
        // (nothing has room where the layout of the container has it, and nothing else is on the page)
        let mut part = self.try_band(container, lines, index, progress, state, scope, asked, true);
        // (that is for want of a page with more room: the container starts on the next page if that is one)
        let room = asked.room;
        if room.available + ROUNDING < room.fresh && !room.last {
            let band = &lines.bands[index];
            let above = band.items.iter().map(|&item| asked.place + lines.items[item].top - band.top).fold(f32::INFINITY, f32::min);
            part.used = part.used.max(room.available as f32) + above.max(0.0);
        }
        part
    }

    /// Whether an item of a column is below the end of the page, `shift` lower than the layout has it, because of an `auto` margin.
    fn starts_below(&self, container: NodeId, item: &LineItem, shift: f32, available: f32) -> bool {
        self.has_fixed_height(container) && self.tree.item_style(item.node).margin.top.is_auto() && item.top + shift > available
    }

    /// Where a box with a height ends on a page, if it has `bottom` left of the height there. The page in front does not end in the
    /// edge of the box: there is no place to break at.
    fn end_of_box(&self, id: NodeId, bottom: f32, starts: bool) -> f32 {
        let Node { layout, .. } = self.tree.node(id);
        let goes_on = !starts && bottom > ROUNDING as f32;
        if goes_on { bottom.max(layout.padding.bottom + layout.border.bottom) } else { bottom }
    }

    fn has_fixed_height(&self, container: NodeId) -> bool {
        self.tree.node(container).lines.as_ref().is_some_and(|lines| lines.fixed)
    }

    /// `at_top`: the items that have not started are at the top of the part, wherever the layout has them.
    #[allow(clippy::too_many_arguments)]
    fn try_band(&mut self, container: NodeId, lines: &Lines, index: usize, progress: &Progress, state: BandState, scope: Scope, asked: BandRoom, at_top: bool) -> BandPart {
        let BandRoom { place, from_top, alone, extra, room } = asked;
        let band = &lines.bands[index];
        let strut = lines.in_order && (extra > ROUNDING as f32 || self.has_strut(container, lines, band, scope));
        // (an item with a height can be higher than its lines, and the box of the container ends below them)
        let height = band.items.iter().map(|&item| lines.items[item].bottom).fold(lines.height.max(band.bottom) + extra, f32::max) - band.top;
        let last_offset = dequantize(self.last_offset());
        let available = if room.last { f32::INFINITY } else { room.available as f32 };
        let has_room = |y: f32| y <= available + ROUNDING as f32;
        // (what has a height goes on as long as its offset can be told)
        let can_go_on = lines.in_order && progress.passed < last_offset;
        let first_row = band.rows.start;
        // where a place of the layout is on the page, and how much lower the lines behind the first one are
        let nominal = |y: f32| place + y - band.top;
        let mut push = 0.0f32;
        let mut placed: Vec<Placed> = vec![];
        // where the lines end on the page, if they do
        let mut ends: Vec<Option<LineEnd>> = vec![None; band.rows.len()];
        let mut open = vec![false; band.rows.len()];
        // whether only the room behind a line goes on
        let mut room_goes_on = vec![false; band.rows.len()];
        let mut part = BandPart { fits: true, ..BandPart::default() };
        let mut fills = false;
        for row in band.rows.clone() {
            let here = row - first_row;
            if here > 0 {
                if open[..here].contains(&true) {
                    break;
                }
                let waiting = band.items.iter().any(|&item| lines.items[item].rows.0 == row && progress.lane(item) == LaneCut::Start);
                let (kind, level) = lines.breaks[row];
                let forced = kind.is_forced() && (level == BreakLevel::Column || room.page_breaks);
                if forced && waiting && placed.iter().any(|item| item.content.is_some() && lines.items[item.item].rows.1 < row) {
                    part.end_of.force(kind, level);
                    open[here] = true;
                    break;
                }
                if let Some(end) = ends[..here].iter().flatten().map(|end| end.end).reduce(f32::max) {
                    let gap = lines.rows[row].0 - lines.rows[row - 1].1;
                    push += (end + gap - nominal(lines.rows[row].0) - push).max(0.0);
                }
            }
            // the items that start in the line, and in front of all of them the ones that go on
            // (the ones that are aligned lower than at the top of it come last: where the line ends depends on the others)
            let mut turn: Vec<(usize, f32, Fragment, LaneContent)> = vec![];
            let lower = |item: usize| lines.items[item].top - lines.items[item].margin.0 > lines.rows[lines.items[item].rows.0].0 + 1.0;
            let (in_order, aligned) = band.items.iter().partition::<Vec<usize>, _>(|&&item| !lower(item));
            for item in in_order.into_iter().chain(aligned) {
                let (entry, lane) = (&lines.items[item], progress.lane(item));
                let y = match lane {
                    LaneCut::Start if entry.rows.0 == row => {
                        let y = nominal(entry.top) + push;
                        if at_top {
                            0.0
                        } else if from_top && lower(item) && !self.has_fixed_height(container) {
                            // (the lines can end higher than the layout has them)
                            let all_end = turn.iter().all(|(_, y, fragment, _)| fragment.end.is_none() && has_room(y + fragment.used as f32))
                                && band.items.iter().all(|&other| lines.items[other].rows.0 <= row || progress.lane(other) != LaneCut::Start);
                            let end = if all_end {
                                turn.iter().map(|(item, y, fragment, _)| y + fragment.used as f32 + lines.items[*item].margin.1).fold(0.0, f32::max)
                            } else if room.last {
                                room.available as f32
                            } else {
                                f32::INFINITY
                            };
                            y.min(end - entry.margin.1 - (entry.bottom - entry.top)).max(0.0)
                        } else if from_top {
                            y.max(0.0)
                        } else {
                            y
                        }
                    }
                    LaneCut::At(_) if here == 0 => 0.0,
                    // (its box goes on, if it has a height)
                    LaneCut::End if here == 0 && state == BandState::Started => {
                        let bottom = self.end_of_box(entry.node, nominal(entry.bottom), false);
                        if self.is_fixed(entry) && bottom > ROUNDING as f32 {
                            let goes_on = !has_room(bottom) && can_go_on;
                            fills |= goes_on;
                            open[entry.rows.1 - first_row] |= goes_on;
                            if !goes_on {
                                ends[entry.rows.1 - first_row].get_or_insert_default().add(bottom, entry.margin.1, available);
                            }
                            placed.push(Placed { item, y: 0.0, bottom, goes_on, starts: false, content: None, box_end: None });
                        }
                        continue;
                    }
                    _ => continue,
                };
                let room = room.with_available(room.available - f64::from(y));
                // (what is higher than a box that clips it is not to be seen)
                let height_left = f64::from(nominal(entry.bottom) + push - y);
                let ends_here = self.is_fixed(entry) && height_left <= room.available;
                // (the room behind the content that has nothing in it can be below the page)
                let blank = if entry.exact { f64::from(entry.blank) } else { 0.0 };
                let (mut fragment, mut content) = self.item_fragment(entry, lane.goes_on_at(), scope, room.with_available(room.available + blank));
                if blank > 0.0 && fragment.end.is_some() {
                    (fragment, content) = self.item_fragment(entry, lane.goes_on_at(), scope, room);
                }
                if ends_here && self.tree.clips(entry.node) {
                    (fragment.end, fragment.used) = (None, fragment.used.min(height_left.max(0.0)));
                } else if ends_here && self.tree.node(entry.node).columns.is_some() && fragment.used > height_left {
                    // (the columns are not higher than the box, if they do not have to be)
                    let (lower, columns) = self.item_fragment(entry, lane.goes_on_at(), scope, room.with_available(height_left.max(0.0)));
                    if lower.end.is_none() && lower.used <= height_left + ROUNDING {
                        (fragment, content) = (lower, columns);
                    }
                }
                turn.push((item, y, fragment, content));
            }
            let blank = |item: usize, fragment: &Fragment| match lines.items[item] {
                LineItem { exact: true, blank, .. } if fragment.end.is_none() => blank,
                _ => 0.0,
            };
            let fits = |item: usize, y: f32, fragment: &Fragment| has_room(y + fragment.used as f32 - blank(item, fragment));
            // how far down the page boxes go on
            let mut reached = available;
            let some_fit = placed.iter().any(|item| item.content.is_some()) || turn.iter().any(|(item, y, fragment, _)| fits(*item, *y, fragment));
            for (item, y, fragment, content) in turn {
                let (entry, lane) = (&lines.items[item], progress.lane(item));
                let last = entry.rows.1 - first_row;
                if !fits(item, y, &fragment) {
                    // (one that is lower on the page is not the only thing that it can have: see `fill_band`)
                    let others = some_fit || !alone || (y > 0.0 && !at_top);
                    if others && !room.last && fragment.used <= room.fresh + ROUNDING {
                        // it waits for the next page (the band should start there with it, if it is at the top of the band)
                        part.end_of.avoid |= y <= nominal(band.top).max(0.0) + entry.margin.0 + 1.0;
                        open[last] = true;
                        continue;
                    }
                    part.fits = false;
                }
                part.placed = true;
                part.end_of.add(&fragment, fragment.end.is_some());
                let mut bottom = y + fragment.used as f32;
                let seen = bottom - blank(item, &fragment);
                part.seen = part.seen.max(seen);
                let mut goes_on = fragment.end.is_some();
                part.progress.push((item, fragment.end.map_or(LaneCut::End, LaneCut::At)));
                let starts = lane == LaneCut::Start;
                let own_bottom = if starts { y + entry.bottom - entry.top } else { self.end_of_box(entry.node, nominal(entry.bottom) + push, false) };
                // (content that the page has no room for and that is on it all the same has the box around it, as far as it is as high)
                let room_for_box = if fragment.end.is_none() { available.max(bottom) } else { available };
                reached = reached.max(room_for_box);
                // (what sticks out of a box is beside what follows it: https://drafts.csswg.org/css-break-4/#parallel-flows. But it needs
                // room on the page, if there is a page that has it)
                let sticks_out = self.is_fixed(entry) && entry.exact && fragment.end.is_none() && own_bottom > ROUNDING as f32
                    && (f64::from(seen) <= room.available + ROUNDING || (!room.last && f64::from(seen - y) > room.fresh + ROUNDING));
                part.used = part.used.max(if sticks_out { own_bottom.min(bottom) } else { bottom });
                if self.is_fixed(entry) {
                    bottom = if sticks_out { own_bottom } else { bottom.max(own_bottom) };
                    if own_bottom > room_for_box + ROUNDING as f32 && can_go_on {
                        (goes_on, fills) = (true, true);
                    }
                }
                let box_end = (entry.exact && !entry.whole).then(|| BoxEnd::new(own_bottom, room_for_box, starts));
                if goes_on {
                    open[last] = true;
                } else {
                    ends[last].get_or_insert_default().add(bottom, entry.margin.1, available);
                }
                placed.push(Placed { item, y, bottom, goes_on, starts, content: Some(content), box_end });
            }
            if strut {
                let bottom = nominal(lines.rows[row].1) + push + if row + 1 == band.rows.end { extra } else { 0.0 };
                let line_end = nominal(lines.ends[row]) + push;
                let has_room = |y: f32| y <= reached + ROUNDING as f32;
                if line_end > 0.0 && has_room(line_end) {
                    ends[here].get_or_insert_default().add(line_end, 0.0, available);
                }
                if !has_room(bottom) && can_go_on {
                    room_goes_on[here] = !open[here] && has_room(line_end);
                    (open[here], fills) = (true, true);
                } else if bottom > 0.0 {
                    let end = ends[here].get_or_insert_default();
                    end.end = end.end.max(bottom);
                    if !has_room(line_end) {
                        end.with_margins = end.with_margins.max(bottom);
                    }
                }
            }
        }
        part.goes_on = open.contains(&true);
        part.end = ends.iter().flatten().map(|end| end.end).fold(0.0, f32::max);
        for item in placed.iter().filter(|item| !item.goes_on) {
            part.used = part.used.max(item.bottom);
        }
        if part.goes_on {
            if fills {
                part.used = part.used.max(available);
                part.placed |= state == BandState::Started;
            }
            part.passed = (available.min(1.0e6) - place - push).clamp(progress.passed, height.max(progress.passed));
        } else {
            part.used = part.used.max(part.end);
            part.placed |= state == BandState::Started;
        }
        // the boxes of the items on the page: one that is stretched is as high as its lines are there
        let part_bottom = part.used;
        let row_bottom = |row: usize| match (0..=row - first_row).any(|row| open[row] && !room_goes_on[row]) {
            true => None,
            false => ends[row - first_row].map(|end| end.with_margins),
        };
        for item in placed {
            let entry = &lines.items[item.item];
            let stretched = self.tree.is_stretched(container, entry.node);
            let (bottom, goes_on) = match row_bottom(entry.rows.1) {
                _ if item.goes_on => (part_bottom, true),
                Some(end) if stretched => (end - entry.margin.1, false),
                None if stretched => (part_bottom, true),
                _ => (item.bottom, false),
            };
            // (the box can end above where the content does)
            let (bottom, goes_on, has_ended) = match item.box_end {
                Some(BoxEnd::InFront) => (item.y, true, true),
                Some(BoxEnd::At(end)) => (end, false, false),
                Some(BoxEnd::Behind) if goes_on => (bottom, true, false),
                _ => (bottom, goes_on, false),
            };
            part.lanes.push(LanePart {
                ended: has_ended,
                cell: entry.node,
                top: if item.starts { self.edges_in(scope, entry.node).map_or(0.0, |edges: ContainerEdges| edges.top) } else { 0.0 },
                content: item.content.unwrap_or(LaneContent::Nothing),
                starts: item.starts,
                y: item.y,
                height: (bottom - item.y).max(0.0),
                passed: progress.passed,
                open: (!item.starts, goes_on),
            });
        }
        // (the items that ended on the pages in front, but not their lines)
        if state == BandState::Started {
            for &item in &band.items {
                let entry = &lines.items[item];
                if progress.lane(item) != LaneCut::End || !self.tree.is_stretched(container, entry.node) {
                    continue;
                }
                // (one with a height is there already)
                if self.is_fixed(entry) && nominal(entry.bottom) > ROUNDING as f32 {
                    continue;
                }
                // (the box of one with a height goes on without its content)
                let has_more = |other: &LineItem| self.is_fixed(other) && nominal(other.bottom) > ROUNDING as f32;
                let went_on = band.items.iter().map(|&other| (other, &lines.items[other])).any(|(index, other)| {
                    other.rows.1 <= entry.rows.1 && (progress.lane(index) != LaneCut::End || has_more(other))
                })
                    || (strut && nominal(lines.ends[entry.rows.1]) > ROUNDING as f32);
                let (bottom, goes_on) = row_bottom(entry.rows.1).map_or((part_bottom, true), |end| (end - entry.margin.1, false));
                if went_on && bottom > ROUNDING as f32 {
                    let content = LaneContent::Nothing;
                    part.lanes.push(LanePart { cell: entry.node, top: 0.0, content, starts: false, y: 0.0, height: bottom, passed: progress.passed, open: (true, goes_on), ended: false });
                }
            }
        }
        part.lanes.sort_by_key(|lane| band.items.iter().position(|&item| lines.items[item].node == lane.cell));
        part
    }

    /// Whether there is nothing in a band that a page can end behind: its boxes have a height and nothing in them
    /// (<https://drafts.csswg.org/css-break-4/#possible-breaks>). It is on one page if there is one with room for it. (In
    /// columns such boxes are cut all the same: the tests of the working group want them to be.)
    fn has_no_break(&self, container: NodeId, lines: &Lines, band: &Band) -> bool {
        let is_empty = |&item: &usize| {
            let node = lines.items[item].node;
            let is_flow = self.tree.node(node).lane.as_ref().is_some_and(|lane| lane.kind == LaneKind::Flow);
            is_flow && self.tree.content_of(node).is_none_or(|inner| inner.items.is_empty())
        };
        let fills = |&item: &usize| {
            let entry = &lines.items[item];
            entry.top <= band.top + entry.margin.0 + REACH && entry.bottom + entry.margin.1 >= band.bottom - REACH
        };
        let on_pages = self.tree.node(container).lines.as_ref().is_some_and(|lines| lines.flow.level == BreakLevel::Page);
        on_pages && band.items.iter().any(fills) && band.items.iter().all(is_empty)
    }

    /// Whether an item that is split is as high as its container has it, because it has a height.
    fn is_fixed(&self, item: &LineItem) -> bool {
        !item.whole && !item.follows && self.tree.node(item.node).lane.as_ref().is_some_and(|lane| lane.fixed)
    }

    /// The fragment of an item for a room, from where it goes on.
    fn item_fragment(&mut self, item: &LineItem, from: Option<ContainerCut>, scope: Scope, room: Room) -> (Fragment, LaneContent) {
        let lane = self.tree.node(item.node).lane.as_ref().expect("the item is a lane");
        let (kind, avoid) = (lane.kind, lane.avoid);
        if item.whole && from.is_none() {
            return (whole(item.natural), LaneContent::Whole);
        }
        if item.follows && from.is_none() {
            return (whole(self.lane_height(item.node, scope)), LaneContent::Whole);
        }
        match kind {
            LaneKind::Whole => (whole(0.0), LaneContent::Nothing),
            LaneKind::Flow => {
                let (fragment, plan) = self.lane_fragment(item.node, from, scope, room);
                (fragment, plan.map_or(LaneContent::Whole, LaneContent::Cut))
            }
            LaneKind::Nested => {
                let (mut fragment, part) = self.best_fragment(item.node, from, scope, room);
                if avoid && fragment.end.is_some() && fragment.end_kind == BreakKind::Allowed {
                    fragment.end_kind = BreakKind::Avoid;
                }
                let content = match part {
                    Some(Part::Lines(plan)) => LaneContent::Lines(plan),
                    Some(Part::Columns(plan)) => LaneContent::Columns(plan),
                    _ => LaneContent::Whole,
                };
                (fragment, content)
            }
        }
    }

    /// The calls of the footnotes in the part of a container between two cuts.
    pub(super) fn lines_calls(&mut self, container: NodeId, from: Option<ContainerCut>, to: Option<ContainerCut>, scope: Scope, owner: Owner) -> Vec<FootnoteCall> {
        let items: Vec<NodeId> = self.tree.cells_of(container).collect();
        let start = self.progress(from);
        let end = to.map(|to| self.progress(Some(to)));
        let last = end.as_ref().map_or(items.len(), |end| (end.first + end.lanes.len()).min(items.len()));
        let mut found = vec![];
        for (index, &item) in items.iter().enumerate().take(last).skip(start.first) {
            let from = start.lane(index);
            let to = match end.as_ref().map_or(LaneCut::End, |end| end.lane(index)) {
                to if from == to => continue,
                LaneCut::At(cut) => Some(cut),
                _ => None,
            };
            // (an item that is there as a whole may be in a band that is never split)
            if (from, to) == (LaneCut::Start, None) {
                found.extend(self.calls_of_leaf(Some(item), owner));
            } else {
                let item = self.tree.nodes.box_ref(item);
                found.extend(self.calls_in_lane(item, from.goes_on_at(), to, scope, owner));
            }
        }
        found
    }
}

/// The room for a band.
#[derive(Debug, Clone, Copy)]
struct BandRoom {
    /// Where the top of the band would be on the page if all of it was there.
    place: f32,
    /// Whether the band is at the top of a page that the container goes on on.
    from_top: bool,
    /// Whether nothing of the container is in front of the band on the page.
    alone: bool,
    /// How much higher the band is because the container is as high as it says, though there is less in front of the band.
    extra: f32,
    /// What there is from the top of the container on.
    room: Room,
}

/// Where a line of a band ends on a page.
#[derive(Debug, Clone, Copy, Default)]
struct LineEnd {
    /// With the margins of its items, for the ones that are stretched.
    with_margins: f32,
    /// A margin at the end of a page is only as high as there is room for it.
    end: f32,
}

impl LineEnd {
    /// An item ends here, or the line does.
    fn add(&mut self, bottom: f32, margin: f32, available: f32) {
        self.with_margins = self.with_margins.max(bottom + margin);
        self.end = self.end.max(bottom + margin.min((available - bottom).max(0.0)));
    }
}

/// What a page has of an item of a band that is split.
#[derive(Debug)]
struct Placed {
    item: usize,
    /// Where the box starts, and where it ends if the container does not stretch it.
    y: f32,
    bottom: f32,
    goes_on: bool,
    starts: bool,
    content: Option<LaneContent>,
    /// Where the box of the item ends, if that is not where its content does.
    box_end: Option<BoxEnd>,
}
