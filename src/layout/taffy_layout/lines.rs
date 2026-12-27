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
//! An item that is no block container and no flow of lines (an image, a turned box) is on one page as a whole, and so is one
//! with a height, if there is a page that has room for it.

use super::columns::Snap;
use super::fragmentainer::Part;
use super::lanes::{LaneContent, LaneKind, LaneLayout, LanePart, ROUNDING, RowSize, dequantize, quantize, whole};
use super::service::{Containers, ContainerEdges, Fragments, TreeService, edges_of};
use super::tree::{Content, UmbruchTree};
use crate::style::properties::computed::GenericSize;
use rustc_hash::FxHashMap as HashMap;
use std::ops::Range;
use std::rc::Rc;
use taffy::geometry::{Line, Size};
use taffy::style::{AlignItemsKeyword, AvailableSpace};
use taffy::tree::{LayoutInput, NodeId, RunMode, SizingMode};
use taffy::{DetailedLayoutInfo, LayoutPartialTree, RequestedAxis};
use umbruch_paginate::{BreakKind, BreakLevel, ContainerCut, FootnoteCall, Fragment, LaneCut, LayoutService, Places, Room, Scope};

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
}

/// The lines of a container in one layout of it. All places are from the top of its border box.
#[derive(Debug)]
pub(super) struct Lines {
    /// The height of the container.
    pub height: f32,
    /// The top and the bottom of every line.
    rows: Vec<(f32, f32)>,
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
    /// Whether it is on one page as a whole, and how high it is then if the container does not stretch it.
    whole: bool,
    natural: f32,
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
    /// The items that are there: the first `count` of these.
    items: Rc<[ItemPart]>,
    count: usize,
}

impl LinesPlan {
    pub fn items(&self) -> &[ItemPart] {
        &self.items[..self.count]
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
    /// Whether the band goes on on the next page, and how much of it is on the pages up to there.
    goes_on: bool,
    passed: f32,
    /// Whether there is anything of the band on the page, and whether that has room there.
    placed: bool,
    fits: bool,
    end_of: EndOf,
}

/// What is said about where a fragment ends.
#[derive(Debug, Clone, Copy)]
struct EndOf {
    kind: BreakKind,
    level: BreakLevel,
    orphans: bool,
    widows: bool,
    avoid: bool,
}

impl Default for EndOf {
    fn default() -> Self {
        EndOf { kind: BreakKind::Allowed, level: BreakLevel::Column, orphans: false, widows: false, avoid: false }
    }
}

impl EndOf {
    /// Adds the end of a lane. (As in `umbruch_paginate::fill_row`: a forced break in one of the lanes ends the page, and one
    /// that is to be avoided in one of them is to be avoided.)
    fn add(&mut self, lane: &Fragment) {
        self.orphans |= lane.orphan_violation;
        self.widows |= lane.widow_violation;
        self.avoid |= lane.avoid_violation;
        if lane.end.is_none() {
            return;
        }
        self.force(lane.end_kind, lane.end_level);
        self.avoid |= lane.end_kind == BreakKind::Avoid;
    }

    fn force(&mut self, kind: BreakKind, level: BreakLevel) {
        if kind.is_forced() {
            if matches!(self.kind, BreakKind::Allowed | BreakKind::Forced) {
                self.kind = kind;
            }
            if level == BreakLevel::Page {
                self.level = BreakLevel::Page;
            }
        }
    }

    fn fragment(self, end: Option<ContainerCut>, used: f32) -> Fragment {
        // (a lane that ends at a break that is to be avoided is as the whole container ending there, if nothing else is)
        let avoided = self.avoid && self.kind == BreakKind::Allowed && end.is_some();
        Fragment {
            end,
            used: f64::from(used),
            end_kind: if avoided { BreakKind::Avoid } else { self.kind },
            end_level: self.level,
            orphan_violation: self.orphans,
            widow_violation: self.widows,
            avoid_violation: self.avoid && !avoided,
            ..whole(0.0)
        }
    }
}

/// How many of the fragments that end in front of a band are offered to the page: the ones that fill it best.
const MOST: usize = 12;

/// Whether the lines of a flex container are rows.
pub(super) fn is_row(direction: taffy::FlexDirection) -> bool {
    matches!(direction, taffy::FlexDirection::Row | taffy::FlexDirection::RowReverse)
}

impl UmbruchTree<'_, '_> {
    /// Whether the box has a height of its own, or a least one.
    pub(super) fn has_height(&self, id: NodeId) -> bool {
        let style = self.computed_values.get(self.node(id).entity);
        style.is_some_and(|style| !matches!((style.position.height, style.position.min_height), (GenericSize::Auto, GenericSize::Auto)))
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
        own.size.height.is_auto()
            && node.content != Content::Replaced
            && !own.margin.top.is_auto()
            && !own.margin.bottom.is_auto()
            && (style.display == taffy::Display::Grid || is_row(style.flex_direction))
            && matches!(own.align_self.unwrap_or(style.align_items).keyword, AlignItemsKeyword::Normal | AlignItemsKeyword::Stretch)
    }

    /// The lines of a container as it is laid out now: the top and the bottom of each, and the first and the last one that
    /// every item is in.
    fn lines_as_laid_out(&self, container: NodeId, items: &[NodeId]) -> (Vec<(f32, f32)>, Vec<(usize, usize)>) {
        let node = self.node(container);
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

    /// Finds the lines of a container as it is laid out now, in a flow on pages of this size.
    fn find_lines(&self, container: NodeId, page: (f32, f32)) -> Lines {
        let nodes: Vec<NodeId> = self.cells_of(container).collect();
        let (rows, of) = self.lines_as_laid_out(container, &nodes);
        let mut spanned = vec![false; rows.len()];
        for &(first, last) in &of {
            spanned[first + 1..=last].fill(true);
        }
        let flow = self.node(container).lines.as_ref().expect("the container is split between its lines").flow;
        let mut breaks = vec![super::flow::Breaks::default(); rows.len()];
        let mut items = vec![];
        for (&node, &rows_of) in nodes.iter().zip(&of) {
            let (layout, lane) = (&self.node(node).layout, self.node(node).lane.as_ref().expect("the item is a lane"));
            breaks[rows_of.0].merge(lane.breaks.0);
            if let Some(behind) = breaks.get_mut(rows_of.1 + 1) {
                behind.merge(lane.breaks.1);
            }
            let (top, bottom) = (layout.location.y, layout.location.y + layout.size.height);
            items.push(LineItem {
                node,
                rows: rows_of,
                band: 0,
                top,
                bottom,
                margin: (layout.margin.top, layout.margin.bottom),
                whole: lane.kind == LaneKind::Whole || (lane.fixed && layout.size.height <= page.1),
                natural: layout.size.height,
            });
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
            let needed = found.iter().map(|&item| items[item].bottom).fold(top, f32::max);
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
                size: RowSize::new(bottom - top, page, false),
            });
        }
        let in_order = bands.windows(2).all(|two| two[0].items.last() < two[1].items.first());
        let breaks = breaks.into_iter().map(|breaks| flow.break_kind(breaks)).collect();
        Lines { height: self.node(container).layout.size.height, rows, breaks, items, bands, in_order, forced: false }
    }

    /// Lays out an item as if its container did not stretch it, runs `then`, and gives the tree the layout back that it has.
    /// The box itself stays where it is.
    fn naturally<R>(&mut self, id: NodeId, then: impl FnOnce(&mut Self) -> R) -> R {
        let node = self.node(id);
        let layout = node.layout;
        if !node.style.size.height.is_auto() || node.orthogonal || node.flow.is_vertical() {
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
        // (a band that is small on this page can have started on one that is less wide, where it is not)
        let one_width = self.lowest_pages.len() <= 1 && !self.side_floats;
        for band in 0..lines.bands.len() {
            let may_force = |&item: &usize| self.may_force(lines.items[item].node);
            // (nobody asks about the items of a band that is not split)
            if one_width && lines.bands[band].size.small && !lines.bands[band].items.iter().any(may_force) {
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
                containers.edges.insert(node, edges);
                if item.whole {
                    item.natural = self.naturally(node, |tree| tree.node(node).layout.size.height);
                    continue;
                }
                forced |= match kind {
                    Some(LaneKind::Nested) if self.node(node).lines.is_some() => {
                        self.naturally(node, |tree| tree.add_lines(node, page, containers));
                        containers.lines[&node].forced
                    }
                    // (the column breaks in a container with columns are its own)
                    Some(LaneKind::Nested) => self.node(node).content().is_some_and(|inner| inner.forced.0),
                    _ => self.node(node).content().is_some_and(|inner| inner.forced != (false, false)),
                };
            }
            let found = &mut lines.bands[band];
            found.size = RowSize::new(found.bottom - found.top, page, forced);
        }
        lines.forced = lines.bands.iter().any(|band| band.size.forced)
            || lines.bands.iter().skip(1).any(|band| lines.breaks[band.rows.start].0.is_forced());
        containers.edges.insert(container, edges_of(self, container));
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
                LaneContent::Nothing => continue,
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
        let page = self.with_containers(scope, |containers| containers.page);
        let lines = self.lines_in(scope, container);
        (lines.bands.len() == 1 && RowSize::new(lines.height, page, lines.forced).small).then_some(lines.height)
    }

    /// How far a container has come at a cut of it, or at its start.
    fn progress(&self, cut: Option<ContainerCut>) -> Progress {
        match cut.and_then(|cut| cut.lanes).map(|list| self.cut_lists.get(list)) {
            Some([LaneCut::At(first), LaneCut::At(passed), lanes @ ..]) => {
                Progress { first: first.item as usize, lanes: lanes.to_vec(), passed: dequantize(passed.offset()) }
            }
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
            sum += self.places_of(item).passed(LaneCut::End) + of_band;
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
    fn cut_of_lines(&mut self, container: NodeId, lines: &Lines, progress: &Progress, band: Option<(usize, f32)>) -> ContainerCut {
        let count = lines.items.len();
        let mut first = (progress.first..count).find(|&item| progress.lane(item) != LaneCut::End).unwrap_or(count - 1);
        if let Some((band, _)) = band.filter(|_| lines.in_order) {
            // (a band whose items have ended goes on for its height: its last item says so)
            first = first.min(*lines.bands[band].items.last().expect("the band has items"));
        }
        let last = (first..count).rev().find(|&item| progress.lane(item) != LaneCut::Start);
        let offset = band.map_or(0, |(_, passed)| quantize(passed)).min(self.last_offset());
        let mut list = vec![LaneCut::At(ContainerCut::at_item(first)), LaneCut::At(ContainerCut::at_offset(offset))];
        let in_front = self.places_in_front(container);
        let mut passed = in_front[first] + offset;
        for item in first..last.map_or(first, |last| last + 1) {
            let lane = progress.lane(item);
            let closed = lane == LaneCut::End && !lines.in_order && band.is_none_or(|(band, _)| band != lines.items[item].band);
            passed += if closed { in_front[item + 1] - in_front[item] } else { self.places_of(lines.items[item].node).passed(lane) };
            list.push(lane);
        }
        self.cut_lists.cut_behind(&list, passed)
    }

    /// How a band is where the container goes on.
    fn state_of(&self, band: &Band, progress: &Progress) -> BandState {
        let lanes = || band.items.iter().map(|&item| progress.lane(item));
        let signal = progress.lanes.first() == Some(&LaneCut::End) && band.items.contains(&progress.first);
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

        let mut items: Vec<ItemPart> = vec![];
        let mut found: Vec<(Fragment, usize)> = vec![];
        let mut flags = EndOf::default();
        // where the last band on the page starts and ends (`None` for one that is as the layout has it), and its number
        let mut before: Option<(usize, f32, Option<f32>)> = None;
        let mut used = 0.0;
        let mut ended = true;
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
                let forced = kind.is_forced() && counts(level);
                let end = EndOf {
                    kind: if forced || kind == BreakKind::Avoid { kind } else { BreakKind::Allowed },
                    level: if forced || kind == BreakKind::Avoid { level } else { BreakLevel::Column },
                    ..flags
                };
                let cut = self.cut_of_lines(container, &lines, &progress, None);
                found.push((end.fragment(Some(cut), used), items.len()));
                if forced || used > available {
                    ended = false;
                    break;
                }
            }
            let is_last = lines.items.iter().enumerate().all(|(item, entry)| entry.band == index || progress.lane(item) == LaneCut::End);
            let behind = lines.height - band.bottom;
            let new = state == BandState::New;
            let needed = place + if is_last { lines.height } else { band.needed } - band.top;
            if new && !band.size.forced && (needed <= available || band.size.small) {
                if needed > available && before.is_some() {
                    ended = false;
                    break;
                }
                items.extend(band.items.iter().map(|&item| ItemPart::Whole { node: lines.items[item].node, shift: place - band.top }));
                for &item in &band.items {
                    progress.set(item, LaneCut::End);
                }
                used = used.max(place + band.needed - band.top);
                before = Some((index, place, None));
                continue;
            }
            let from_top = before.is_none() && from.is_some();
            let asked = BandRoom { place, from_top, alone: before.is_none(), room };
            let mut part = self.fill_band(container, &lines, index, &progress, state, scope, asked);
            if is_last && !part.goes_on && part.end + behind > available {
                // (the edge of the container is not left alone on the next page)
                let room = room.with_available(room.available - f64::from(behind));
                part = self.fill_band(container, &lines, index, &progress, state, scope, BandRoom { room, ..asked });
            }
            if before.is_some() && !(part.placed && part.fits) {
                ended = false;
                break;
            }
            for &(item, lane) in &part.progress {
                progress.set(item, lane);
            }
            items.extend(part.lanes.into_iter().map(ItemPart::Lane));
            used = used.max(part.used);
            if part.goes_on {
                let end = EndOf {
                    orphans: flags.orphans | part.end_of.orphans,
                    widows: flags.widows | part.end_of.widows,
                    avoid: flags.avoid | part.end_of.avoid,
                    ..part.end_of
                };
                let cut = self.cut_of_lines(container, &lines, &progress, Some((index, part.passed)));
                found.push((end.fragment(Some(cut), used), items.len()));
                ended = false;
                break;
            }
            (flags.orphans, flags.widows) = (flags.orphans | part.end_of.orphans, flags.widows | part.end_of.widows);
            flags.avoid |= part.end_of.avoid;
            before = Some((index, place, Some(part.end)));
        }
        let is_whole = ended && from.is_none() && items.iter().all(|item| matches!(item, ItemPart::Whole { .. }));
        if is_whole {
            found.push((whole(lines.height), items.len()));
        } else if ended {
            let end = match before {
                Some((last, place, None)) => place + lines.height - lines.bands[last].top,
                Some((last, _, Some(end))) => end + lines.height - lines.bands[last].bottom,
                None => edges.bottom,
            };
            found.push((flags.fragment(None, end.max(used)), items.len()));
        }
        // (the content grows from fragment to fragment, and a few that fill the page are enough)
        let fitting = found.iter().take_while(|(fragment, _)| fragment.used <= f64::from(available)).count();
        let found = if fitting == 0 { &found[..1] } else { &found[fitting.saturating_sub(MOST)..fitting] };
        let items: Rc<[ItemPart]> = items.into();
        let part = |&(ref fragment, count): &(Fragment, usize)| {
            let plan = LinesPlan { height: fragment.used as f32, items: items.clone(), count };
            (!is_whole || fragment.end.is_some()).then(|| Part::Lines(Rc::new(plan)))
        };
        Fragments { list: found.iter().map(|&(fragment, _)| fragment).collect(), parts: found.iter().map(part).collect() }
    }

    /// The part of a container that has nothing of its items.
    pub(super) fn empty_lines(&self) -> Part {
        Part::Lines(Rc::new(LinesPlan { height: 0.0, items: Rc::from([]), count: 0 }))
    }

    /// Whether a band can be higher than what is in its items: a line or an item has a height.
    fn has_strut(&mut self, container: NodeId, lines: &Lines, band: &Band, scope: Scope) -> bool {
        let fixed_rows = self.tree.node(container).lines.as_ref().is_some_and(|lines| lines.fixed_rows);
        let has_height = |item: &usize| self.tree.node(lines.items[*item].node).lane.as_ref().is_some_and(|lane| lane.fixed);
        if !fixed_rows && !band.items.iter().any(has_height) {
            return false;
        }
        if band.rows.len() > 1 {
            return true;
        }
        let mut needed = 0.0f32;
        for item in band.items.iter().map(|&item| &lines.items[item]) {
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
        if part.placed || !asked.alone {
            return part;
        }
        // (nothing has room where the layout of the container has it, and nothing else is on the page)
        self.try_band(container, lines, index, progress, state, scope, asked, true)
    }

    /// `at_top`: the items that have not started are at the top of the part, wherever the layout has them.
    #[allow(clippy::too_many_arguments)]
    fn try_band(&mut self, container: NodeId, lines: &Lines, index: usize, progress: &Progress, state: BandState, scope: Scope, asked: BandRoom, at_top: bool) -> BandPart {
        let BandRoom { place, from_top, alone, room } = asked;
        let band = &lines.bands[index];
        let strut = lines.in_order && self.has_strut(container, lines, band, scope);
        // (an item with a height can be higher than its lines)
        let height = band.items.iter().map(|&item| lines.items[item].bottom).fold(band.bottom, f32::max) - band.top;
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
                        } else if from_top && lower(item) {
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
                        let bottom = nominal(entry.bottom);
                        if self.is_fixed(entry) && bottom > ROUNDING as f32 {
                            let goes_on = !has_room(bottom) && can_go_on;
                            fills |= goes_on;
                            open[entry.rows.1 - first_row] |= goes_on;
                            if !goes_on {
                                ends[entry.rows.1 - first_row].get_or_insert_default().add(bottom, entry.margin.1, available);
                            }
                            placed.push(Placed { item, y: 0.0, bottom, goes_on, starts: false, content: None });
                        }
                        continue;
                    }
                    _ => continue,
                };
                let room = room.with_available(room.available - f64::from(y));
                let (fragment, content) = self.item_fragment(entry, lane.goes_on_at(), scope, room);
                turn.push((item, y, fragment, content));
            }
            let fits = |y: f32, fragment: &Fragment| has_room(y + fragment.used as f32);
            let some_fit = placed.iter().any(|item| item.content.is_some()) || turn.iter().any(|(_, y, fragment, _)| fits(*y, fragment));
            for (item, y, fragment, content) in turn {
                let (entry, lane) = (&lines.items[item], progress.lane(item));
                let last = entry.rows.1 - first_row;
                if !fits(y, &fragment) {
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
                part.end_of.add(&fragment);
                let mut bottom = y + fragment.used as f32;
                let mut goes_on = fragment.end.is_some();
                part.progress.push((item, fragment.end.map_or(LaneCut::End, LaneCut::At)));
                part.used = part.used.max(bottom);
                if self.is_fixed(entry) {
                    bottom = bottom.max(nominal(entry.bottom) + push);
                    if !has_room(bottom) && can_go_on {
                        (goes_on, fills) = (true, true);
                    }
                }
                if goes_on {
                    open[last] = true;
                } else {
                    ends[last].get_or_insert_default().add(bottom, entry.margin.1, available);
                }
                placed.push(Placed { item, y, bottom, goes_on, starts: lane == LaneCut::Start, content: Some(content) });
            }
            if strut {
                let bottom = nominal(lines.rows[row].1) + push;
                if !has_room(bottom) && can_go_on {
                    (open[here], fills) = (true, true);
                } else if bottom > 0.0 {
                    ends[here].get_or_insert_default().add(bottom, 0.0, available);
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
        let row_bottom = |row: usize| match open[..=row - first_row].contains(&true) {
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
            part.lanes.push(LanePart {
                cell: entry.node,
                top: if item.starts { self.edges_in(scope, entry.node).map_or(0.0, |edges: ContainerEdges| edges.top) } else { 0.0 },
                content: item.content.unwrap_or(LaneContent::Nothing),
                starts: item.starts,
                y: item.y,
                height: (bottom - item.y).max(0.0),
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
                let went_on = band.items.iter().any(|&other| lines.items[other].rows.1 <= entry.rows.1 && progress.lane(other) != LaneCut::End)
                    || (strut && nominal(lines.rows[entry.rows.1].1) > ROUNDING as f32);
                let (bottom, goes_on) = row_bottom(entry.rows.1).map_or((part_bottom, true), |end| (end - entry.margin.1, false));
                if went_on && bottom > ROUNDING as f32 {
                    let content = LaneContent::Nothing;
                    part.lanes.push(LanePart { cell: entry.node, top: 0.0, content, starts: false, y: 0.0, height: bottom, open: (true, goes_on) });
                }
            }
        }
        part.lanes.sort_by_key(|lane| band.items.iter().position(|&item| lines.items[item].node == lane.cell));
        part
    }

    /// Whether an item that is split is as high as its container has it, because it has a height.
    fn is_fixed(&self, item: &LineItem) -> bool {
        !item.whole && self.tree.node(item.node).lane.as_ref().is_some_and(|lane| lane.fixed)
    }

    /// The fragment of an item for a room, from where it goes on.
    fn item_fragment(&mut self, item: &LineItem, from: Option<ContainerCut>, scope: Scope, room: Room) -> (Fragment, LaneContent) {
        let lane = self.tree.node(item.node).lane.as_ref().expect("the item is a lane");
        let (kind, avoid) = (lane.kind, lane.avoid);
        if item.whole && from.is_none() {
            return (whole(item.natural), LaneContent::Whole);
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
    pub(super) fn lines_calls(&mut self, container: NodeId, from: Option<ContainerCut>, to: Option<ContainerCut>, scope: Scope) -> Vec<FootnoteCall> {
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
                found.extend(self.calls_of_leaf(Some(item)));
            } else {
                let item = self.tree.nodes.box_ref(item);
                found.extend(self.container_footnote_calls(item, from.goes_on_at(), to, scope));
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
}
