//! Lanes: the content of the boxes that are beside each other in a container that is split, and table rows that are split
//! over pages and columns.
//!
//! The boxes are the cells of a table row, and the items of a flex or grid container ([`super::lines`] has what is different
//! for these).
//!
//! The cells of a row are beside each other: they are parallel fragmentation flows
//! (https://www.w3.org/TR/css-break-3/#parallel-flows), each of which is broken on its own. A row that no
//! cell spans into or out of is an `Item::Container` of the flow that its table is in, and the content of each of its
//! cells is a flow of its own ([`super::flow::Inner`]), a *lane*. To the paginator a lane is a container with
//! one column, as wide as the content box of the cell, so what is in a cell is split as it is in a column: lines, blocks,
//! tables, grids, containers with columns, with their breaks and their footnotes.
//!
//! - **Whole rows.** Most rows are on one page. Such a row is as the layout of its table has it, with what
//!   `vertical-align` does to its cells, and there are no lanes. A row that is at most half as high as the page and
//!   half as high as it is wide is never split (CSS Tables 3, 6.1); the kernel takes it for a box ([`LayoutService::kept_whole`]).
//! - **Fragments.** Where a row goes on is a cut for each of its lanes: a list ([`umbruch_paginate::CutLists`]). The fragment
//!   of a row for a room has the fragments of its lanes for that room ([`umbruch_paginate::fill_row`]), and is as high as the
//!   highest of them. No cut depends on the width that the row was laid out for, so the next page can have another one.
//! - **The layout.** A table is laid out as a whole, for every page that it is on, and the part of the page is cut from it
//!   ([`super::fragmentainer::Cutting`]). For a row that is cut that layout only says how wide the cells are and which edges
//!   they have. What the page has of their content is laid out behind it, in a window on the content of the cell, like a column
//!   ([`UmbruchTree::layout_lanes`]), and the [`Writer`](super::Writer) puts it into the cell.
//!
//! A row that is higher than what is in its cells (it has a cell with a `height`) has one more lane, the *strut*, which has
//! nothing in it: it is as high as the row, and can be cut at any height. So the parts of the row are together as high
//! as the row is. If there is a page that such a row fits on, it is not split only because of the strut.
//!
//! A cell whose content is not made of blocks or lines below each other (a turned header cell) is on one page
//! as a whole, next to the lanes of the others.

use super::columns::{ColumnLayouts, ColumnPlan, Snap};
use super::flow::{Breaks, Inner};
use super::fragmentainer::Part;
use super::lines::{Boxes, LinesPlan};
use super::service::{Fragments, TreeService};
use super::tree::{Content, LineCut, Node, UmbruchTree, node_is_out_of_flow};
use super::window::Span;
use crate::style::properties::computed::PixelLength;
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::rc::Rc;
use taffy::tree::NodeId;
use umbruch_paginate::{BoxRef, BreakKind, BreakLevel, ContainerCut, FootnoteCall, Fragment, Item, LaneCut, LayoutService, Places, Room, RowFill, Scope, fill_row};

/// The resolution of the cuts at a height: an offset is a multiple of 1/16 pixel.
const QUANT: f32 = PixelLength::SUBPIXELS_PER_PX as f32;

/// The offset in 1/16 pixel.
pub(super) fn quantize(y: f32) -> u32 {
    PixelLength(y).to_subpixels().max(0) as u32
}

/// The offset in pixels.
pub(super) fn dequantize(offset: u32) -> f32 {
    offset as f32 / QUANT
}

/// How a cell of a row, or an item of a flex or grid container, is split.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum LaneKind {
    /// It is not: it is on one page as a whole.
    #[default]
    Whole,
    /// Its content is a flow of its own.
    Flow,
    /// It is a container itself: one with columns, or a flex or grid container with lines ([`super::lines`]).
    Nested,
}

/// What a cell of a row that can be split, or an item of a flex or grid container that can be, knows about its content
/// (a part of its node).
#[derive(Debug, Default)]
pub(super) struct LaneNode {
    pub kind: LaneKind,
    /// The flow of the content, for [`LaneKind::Flow`].
    pub inner: Option<Rc<Inner>>,
    /// Whether an item has a height of its own, or a least one.
    pub fixed: bool,
    /// Whether an item says that it should not be split.
    pub avoid: bool,
    /// The breaks that an item asks for in front of it and behind it.
    pub breaks: (Breaks, Breaks),
    /// The layouts of what the page that was laid out last has of it, if it is cut there.
    pub layout: Option<LaneLayout>,
}

/// The layouts of the part of a cell or an item that a page has.
#[derive(Debug, Clone)]
pub(super) enum LaneLayout {
    /// The part of its content is in columns (in one, if it is no container with columns).
    Columns(Rc<ColumnLayouts>),
    /// An item is as the container has it, but as high as it is on its own.
    Boxes(Boxes),
}

/// What a page or a column has of a row that is cut.
#[derive(Debug)]
pub(super) struct RowPlan {
    pub row: NodeId,
    /// The height that the row and its cells have there.
    pub height: f32,
    /// What there is of the content of every cell.
    pub lanes: Vec<LanePart>,
}

/// What a page or a column has of a cell of a row that is cut, or of an item.
#[derive(Debug, Clone)]
pub(super) struct LanePart {
    pub cell: NodeId,
    pub content: LaneContent,
    /// Whether the content starts there, and how far below the top of the cell then: below its edges. (A cell
    /// may have waited for the page: its edge is on the one in front.)
    pub starts: bool,
    pub top: f32,
    /// Where the cell starts and how high it is, in the part of the row or of the container.
    pub y: f32,
    pub height: f32,
    /// Whether the cell has parts on the pages in front and on the ones behind.
    pub open: (bool, bool),
}

#[derive(Debug, Clone)]
pub(super) enum LaneContent {
    /// Nothing: the content has ended, or it waits for the next page.
    Nothing,
    /// All of the content of a cell or an item that is not split.
    Whole,
    /// The content is in the only column of this.
    Cut(Rc<ColumnPlan>),
    /// The columns of an item that is a container with columns.
    Columns(Rc<ColumnPlan>),
    /// The items of an item that is a flex or grid container.
    Lines(Rc<LinesPlan>),
}

/// How high a row is as a whole.
#[derive(Debug, Clone, Copy)]
pub(super) struct RowSize {
    pub height: f32,
    /// Whether it is never split, because it is small.
    pub small: bool,
    /// Whether there is a forced break in it, so that it is split wherever it is.
    pub forced: bool,
}

impl RowSize {
    /// `page` is the size of the page, or about the one of the column, that the row is on.
    pub fn new(height: f32, page: (f32, f32), forced: bool) -> Self {
        // (CSS Tables 3, 6.1: "at least twice smaller than the fragmentainer in both dimensions", which is about the
        // height of the row)
        RowSize { height, small: !forced && height * 2.0 <= page.0.min(page.1), forced }
    }
}

/// The fragment of something of this height that has all of it.
pub(super) fn whole(height: f32) -> Fragment {
    Fragment {
        end: None,
        used: f64::from(height),
        end_kind: BreakKind::Allowed,
        end_level: BreakLevel::Column,
        floats_left: false,
        orphan_violation: false,
        widow_violation: false,
        avoid_violation: false,
    }
}

impl Node {
    /// The flow of the content of the box: of a container with columns, or of a cell of a row that can be split.
    pub(super) fn content(&self) -> Option<&Rc<Inner>> {
        match (&self.columns, &self.lane) {
            (Some(columns), _) => columns.inner.as_ref(),
            (None, Some(lane)) => lane.inner.as_ref(),
            _ => None,
        }
    }

    /// The layouts of the part of the box that the page has, for a cell or an item that is cut.
    pub(super) fn lane_layout(&self) -> Option<&LaneLayout> {
        self.lane.as_ref()?.layout.as_ref()
    }

    /// The span of the content in its flow.
    pub(super) fn content_span(&self) -> Option<&Span> {
        self.content().map(|inner| &inner.span)
    }
}

impl UmbruchTree<'_, '_> {
    /// The flow of the content of a container with columns, or of a cell.
    pub(super) fn content_of(&self, id: NodeId) -> Option<Rc<Inner>> {
        self.node(id).content().cloned()
    }

    fn content_slot(&mut self, id: NodeId) -> Option<&mut Option<Rc<Inner>>> {
        let node = self.node_mut(id);
        match (&mut node.columns, &mut node.lane) {
            (Some(columns), _) => Some(&mut columns.inner),
            (None, Some(lane)) => Some(&mut lane.inner),
            _ => None,
        }
    }

    pub(super) fn take_content(&mut self, id: NodeId) -> Option<Rc<Inner>> {
        self.content_slot(id)?.take()
    }

    pub(super) fn set_content(&mut self, id: NodeId, inner: Rc<Inner>) {
        if let Some(slot) = self.content_slot(id) {
            *slot = Some(inner);
        }
    }

    /// Whether there is a forced break in the cells of a table row that can be split.
    pub(super) fn has_forced_break(&self, row: NodeId) -> bool {
        self.lanes_of(row).any(|cell| self.node(cell).content().is_some_and(|inner| inner.forced != (false, false)))
    }

    /// Whether a table row that can be split can be higher than what is in its cells: one of them has a height, or
    /// the table has one, which it shares out.
    fn has_strut(&self, row: NodeId) -> bool {
        let parent = |&id: &NodeId| self.flow.as_ref().and_then(|flow| flow.parents[self.nodes.slot(id)]);
        let table = std::iter::successors(Some(row), parent).find(|&id| self.node(id).content == Content::Table);
        self.cells_of(row).chain([row]).chain(table).any(|id| self.has_height(id))
    }

    /// The cells of a table row, or the items of a flex or grid container.
    pub(super) fn cells_of(&self, row: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.children(row).filter(|&cell| !node_is_out_of_flow(self, cell) && self.node(cell).style.display != taffy::Display::None)
    }

    /// The cells of a table row that can be split, or the items of a flex or grid container that can be, and nothing for any
    /// other box.
    pub(super) fn lanes_of(&self, row: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.cells_of(row).filter(move |_| self.node(row).is_split_row || self.node(row).lines.is_some())
    }

    /// The flows in a container that is split: the one of its content, or the ones of its cells or items.
    pub(super) fn flows_in(&self, container: NodeId) -> Vec<Rc<Inner>> {
        match self.content_of(container) {
            Some(content) => vec![content],
            None => self.lanes_of(container).flat_map(|cell| self.flows_in(cell)).collect(),
        }
    }

    /// Lays out what the page has of the content of the cells in the rows of a table that are cut, which was laid
    /// out as a whole. The layouts are kept for the [`Writer`](super::Writer), and the boxes have the ones from before
    /// afterwards: the table is not laid out again for the next page.
    pub(super) fn layout_lanes(&mut self, table: NodeId) {
        let (Some(within), Some(flow)) = (self.fragmentainer.clone(), self.flow.clone()) else { return };
        let parent = |id: NodeId| flow.parents[self.nodes.slot(id)];
        let is_of_table = |row: NodeId| parent(row) == Some(table) || parent(row).and_then(parent) == Some(table);
        let rows: Vec<Rc<RowPlan>> = within
            .parts
            .values()
            .filter_map(|part| match part {
                Part::Cells(plan) if is_of_table(plan.row) => Some(plan.clone()),
                _ => None,
            })
            .collect();
        for lane in rows.iter().flat_map(|plan| &plan.lanes) {
            let LaneContent::Cut(plan) = &lane.content else { continue };
            let layouts = self.layout_lane(lane, plan);
            if let Some(node) = self.node_mut(lane.cell).lane.as_mut() {
                node.layout = Some(LaneLayout::Columns(layouts));
            }
        }
    }

    /// Lays out what the page has of the content of a cell or an item, whose box is laid out. Afterwards the boxes have the
    /// layouts from before.
    pub(super) fn layout_lane(&mut self, lane: &LanePart, plan: &Rc<ColumnPlan>) -> Rc<ColumnLayouts> {
        if !self.side_floats {
            return Rc::new(self.layout_in_columns(lane.cell, plan.clone(), Some(lane.top)));
        }
        // (Taffy has kept nothing of it, either: the floats of a part are not the ones of the cell as a whole)
        let whole = self.snapshot(lane.cell);
        let below = self.nodes_below(lane.cell);
        let layouts = self.layout_in_columns(lane.cell, plan.clone(), Some(lane.top));
        self.reset_floats(&below);
        for (id, snap) in whole {
            snap.restore(self.node_mut(id));
        }
        Rc::new(layouts)
    }

    /// Gives the boxes of a lane the layouts back that they had `before` a part of it was laid out. What Taffy keeps of a box
    /// says that the boxes in it are as it has laid them out, so it forgets the boxes around the ones that were not the same.
    pub(super) fn put_back(&mut self, lane: NodeId, before: HashMap<NodeId, Snap>) {
        let flow = self.flow.clone();
        let parent = |id: &NodeId| flow.as_ref().and_then(|flow| flow.parents[self.nodes.slot(*id)]);
        let mut forgotten: HashSet<NodeId> = HashSet::default();
        for (id, snap) in &before {
            let node = self.node(*id);
            if node.layout == snap.layout {
                continue;
            }
            let own = (matches!(node.content, Content::Inline | Content::Replaced)).then_some(*id);
            let around = std::iter::successors((*id != lane).then(|| parent(id)).flatten(), |id| (*id != lane).then(|| parent(id)).flatten());
            for id in around {
                if !forgotten.insert(id) {
                    break;
                }
            }
            forgotten.extend(own);
        }
        for (id, snap) in before {
            snap.restore(self.node_mut(id));
        }
        for id in forgotten {
            self.node_mut(id).cache.clear();
        }
    }
}

/// The fragment of the strut of a row that is `height` high.
fn strut_fragment(height: f32, from: Option<ContainerCut>, room: Room) -> Fragment {
    let passed = from.map_or(0.0, |cut| dequantize(cut.offset()));
    let left = (height - passed).max(0.0);
    if room.last || f64::from(left) <= room.available + ROUNDING {
        return whole(left);
    }
    let end = quantize(passed + room.available.max(0.0) as f32);
    Fragment { end: Some(ContainerCut::at_offset(end)), used: room.available.max(0.0), ..whole(0.0) }
}

impl Snap {
    /// Gives a box the layout back that it had.
    pub(super) fn restore(self, node: &mut Node) {
        node.layout = self.layout;
        node.measured = self.measured;
        node.content_shift = self.content_shift;
        node.shape = self.shape;
        node.hoisted = self.hoisted;
        if let Some(table) = &mut node.table {
            table.rows_box = self.rows_box;
        }
        if let Some(columns) = &mut node.columns {
            columns.layouts = self.columns;
        }
        if let Some(lane) = &mut node.lane {
            lane.layout = self.lane;
        }
    }
}

/// How much more than its room a row can be high, for sizes that are rounded.
pub(super) const ROUNDING: f64 = 1.0e-3;

impl TreeService<'_, '_, '_> {
    /// The fragment of a row that can be split as a whole, if it is not cut where it is laid out in `scope` and has
    /// the `room`, or in no room at all.
    pub(super) fn whole_row(&mut self, row: NodeId, scope: Scope, room: Option<Room>) -> Option<Fragment> {
        let size = self.row_size(scope, row);
        let has_room = |room: Room| !size.forced && (room.last || f64::from(size.height) <= room.available + ROUNDING);
        (size.small || room.is_some_and(has_room)).then(|| whole(size.height))
    }

    /// The fragment of a row that starts at `from`, or that has no room as a whole.
    pub(super) fn row_fragment(&mut self, row: NodeId, from: Option<ContainerCut>, scope: Scope, room: Room) -> Fragments {
        let cells: Vec<NodeId> = self.tree.lanes_of(row).collect();
        let height = self.row_size(scope, row).height;
        let mut start = self.lane_cuts(from, LaneCut::Start, cells.len());
        if from.is_none() && self.tree.has_strut(row) {
            let needed = cells.iter().map(|&cell| self.lane_height(cell, scope)).fold(0.0, f32::max);
            if height > needed + 0.5 {
                start.push(LaneCut::Start);
            }
        }
        let mut plans: Vec<Option<Rc<ColumnPlan>>> = vec![None; cells.len()];
        let mut filled = RowFill::default();
        fill_row(&start, room, |lane, from| {
            let Some(&cell) = cells.get(lane) else { return strut_fragment(height, from, room) };
            let (fragment, plan) = self.lane_fragment(cell, from, scope, room);
            plans[lane] = plan;
            fragment
        }, &mut filled);
        let ended = filled.ends()[..cells.len()].iter().all(|&end| end == LaneCut::End);
        if from.is_none() && start.len() > cells.len() && ended && f64::from(height) <= room.fresh + ROUNDING {
            return Fragments { list: Rc::from([whole(height)]), parts: Rc::from([None]) };
        }
        let places: Vec<Rc<Places>> = cells.iter().map(|&cell| self.places_of(cell)).collect();
        let strut = Places::of_offsets(self.last_offset());
        let fragment = filled.fragment(&mut self.cut_lists, places.iter().map(|places| &**places).chain([&strut]));
        let open = (from.is_some(), fragment.end.is_some());
        let mut lanes = vec![];
        for (index, &cell) in cells.iter().enumerate() {
            let (from, to) = (start[index], filled.ends()[index]);
            let content = match plans[index].take() {
                _ if from == to => LaneContent::Nothing,
                None => LaneContent::Whole,
                Some(plan) => LaneContent::Cut(plan),
            };
            let starts = from == LaneCut::Start;
            let top = if starts { self.edges_in(scope, cell).map_or(0.0, |edges| edges.top) } else { 0.0 };
            lanes.push(LanePart { cell, content, starts, top, y: 0.0, height: fragment.used as f32, open });
        }
        let plan = RowPlan { row, height: fragment.used as f32, lanes };
        Fragments { list: Rc::from([fragment]), parts: Rc::from([Some(Part::Cells(Rc::new(plan)))]) }
    }

    /// The greatest offset that the strut of a row or a band of a flex or grid container is cut at, in steps of 1/16
    /// pixel. (All of them together have not more than the numbers that there are.)
    pub(super) fn last_offset(&mut self) -> u32 {
        if self.offsets == 0 {
            let tree = &*self.tree;
            let struts = tree.nodes.ids().map(|id| match tree.node(id) {
                node if node.lines.is_some() => tree.cells_of(id).count() + 1,
                node if node.is_split_row && tree.has_strut(id) => 1,
                _ => 0,
            });
            self.offsets = (1 << 24).min(u32::MAX / 4 / struts.sum::<usize>().max(1) as u32);
        }
        self.offsets
    }

    /// The part of a row that has nothing of the content of its cells.
    pub(super) fn empty_row(&self, row: NodeId) -> Part {
        let open = (true, true);
        let nothing = |cell| LanePart { cell, content: LaneContent::Nothing, starts: false, top: 0.0, y: 0.0, height: 0.0, open };
        Part::Cells(Rc::new(RowPlan { row, height: 0.0, lanes: self.tree.lanes_of(row).map(nothing).collect() }))
    }

    /// How far the lanes of a row have come at a cut of it, or `otherwise` without one.
    fn lane_cuts(&self, cut: Option<ContainerCut>, otherwise: LaneCut, lanes: usize) -> Vec<LaneCut> {
        match cut.and_then(|cut| cut.lanes) {
            Some(list) => self.cut_lists.get(list).to_vec(),
            None => vec![otherwise; lanes],
        }
    }

    /// The fragment of a lane for a room, from where it goes on: the one that fills it, or the last one in front
    /// of that whose end breaks no rule. The other lanes do not have to end earlier for that.
    pub(super) fn lane_fragment(&mut self, cell: NodeId, from: Option<ContainerCut>, scope: Scope, room: Room) -> (Fragment, Option<Rc<ColumnPlan>>) {
        if self.tree.content_of(cell).is_none_or(|inner| inner.items.is_empty()) {
            return (whole(self.lane_height(cell, scope)), None);
        }
        let width = self.edges_in(scope, cell).expect("the cell is in a row of the flow").width;
        self.ask_lane(cell, width, scope);
        let (mut fragment, part) = self.best_fragment(cell, from, scope, room);
        let plan = match part {
            Some(Part::Columns(plan)) => Some(plan),
            _ => None,
        };
        if fragment.end.is_none() {
            // (the margin at the end of the content is in the cell, as far as there is room for it)
            let with_margin = fragment.used + self.margin_behind(cell, scope);
            fragment.used = with_margin.min(room.available.max(fragment.used));
        }
        (fragment, plan)
    }

    /// The last of the fragments that a container has for a room whose end breaks no rule, or else the one that fills the
    /// room, and what the page has of the container.
    pub(super) fn best_fragment(&mut self, id: NodeId, from: Option<ContainerCut>, scope: Scope, room: Room) -> (Fragment, Option<Part>) {
        let found = self.found(self.tree.nodes.box_ref(id), from, scope, room);
        let index = found.list.iter().rposition(|fragment| !fragment.breaks_a_rule()).unwrap_or(found.list.len() - 1);
        (found.list[index], found.parts[index].clone())
    }

    /// How high a cell is for its content, where it is laid out in `scope`.
    pub(super) fn lane_height(&mut self, cell: NodeId, scope: Scope) -> f32 {
        let edges = self.edges_in(scope, cell).expect("the cell is in a row of the flow");
        let content = match self.tree.content_of(cell) {
            Some(_) => {
                self.ask_lane(cell, edges.width, scope);
                self.content_height(self.tree.nodes.box_ref(cell), edges.width)
            }
            None => edges.content,
        };
        edges.top + content + edges.bottom
    }

    /// The margin at the end of the content of a cell.
    fn margin_behind(&mut self, cell: NodeId, scope: Scope) -> f64 {
        let last = self.tree.content_of(cell).and_then(|inner| inner.items.last().copied());
        let (Some(Item::Gap { node }), Some(edges)) = (last, self.edges_in(scope, cell)) else { return 0.0 };
        self.extent_in(self.tree.nodes.box_ref(cell), node, edges.width).max(0.0)
    }

    /// How many places to break at are in front of the cuts of the lanes, which says in which order the cuts of a
    /// row are.
    pub(super) fn places_of(&mut self, id: NodeId) -> Rc<Places> {
        if let Some(places) = self.places.get(&id) {
            return places.clone();
        }
        let places = if self.tree.node(id).is_split_row {
            let lanes: Vec<Rc<Places>> = self.tree.lanes_of(id).collect::<Vec<_>>().into_iter().map(|cell| self.places_of(cell)).collect();
            let strut = self.tree.has_strut(id).then(|| Places::of_offsets(self.last_offset()));
            Places::of_row(lanes.iter().map(|places| &**places).chain(&strut))
        } else if self.tree.node(id).lines.is_some() {
            self.places_of_lines(id)
        } else if let Some(inner) = self.tree.content_of(id) {
            let containers = inner.items.iter().filter_map(|item| match *item {
                Item::Container { node, .. } => Some(node),
                _ => None,
            });
            let inside: Vec<(BoxRef, Rc<Places>)> = containers.map(|node| (node, self.places_of(self.tree.nodes.id_for_box(node)))).collect();
            let mut inside = inside.iter();
            let last_cut = |par: umbruch_paginate::ParId| {
                let entity = self.tree.node(self.flow.paragraphs[par.0 as usize]).entity;
                let points = self.tree.inline_ctxs.get(entity).map_or(0, |ifc| ifc.view(self.tree.break_points).break_points.len());
                LineCut { at: points, fitness: 3 }.cut().0
            };
            Places::new(&inner.items, last_cut, |node| {
                let (known, places) = inside.next().expect("the containers are asked about in order");
                debug_assert_eq!(*known, node);
                places
            })
        } else {
            // (a cell that is not split: only its start and its end)
            Places::new(&[], |_| 0, |_| unreachable!("there are no containers in it"))
        };
        let places = Rc::new(places);
        self.places.insert(id, places.clone());
        places
    }

    /// The calls of the footnotes in the part of a row between two cuts.
    pub(super) fn lane_calls(&mut self, row: NodeId, from: Option<ContainerCut>, to: Option<ContainerCut>, scope: Scope) -> Vec<FootnoteCall> {
        let cells: Vec<NodeId> = self.tree.lanes_of(row).collect();
        let start = self.lane_cuts(from, LaneCut::Start, cells.len());
        let end = self.lane_cuts(to, LaneCut::End, cells.len());
        let mut found = vec![];
        for (cell, (from, to)) in cells.into_iter().zip(start.into_iter().zip(end)) {
            let to = match to {
                _ if from == to => continue,
                LaneCut::At(cut) => Some(cut),
                _ => None,
            };
            if self.tree.content_of(cell).is_some() {
                let container = self.tree.nodes.box_ref(cell);
                found.extend(self.container_footnote_calls(container, from.goes_on_at(), to, scope));
            } else {
                found.extend(self.calls_of_leaf(Some(cell)));
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_up_to_half_a_page_is_small() {
        let small = |height, page| RowSize::new(height, page, false).small;
        assert!(small(300.0, (700.0, 600.0)));
        assert!(!small(300.5, (700.0, 600.0)));
        // (the width of the page counts as well: CSS Tables 3, 6.1)
        assert!(!small(300.0, (500.0, 600.0)));
        // one with a forced break in it is always split
        assert!(!RowSize::new(300.0, (700.0, 600.0), true).small);
    }

    #[test]
    fn a_strut_is_cut_at_any_height() {
        let first = strut_fragment(300.0, None, Room::page(160.0));
        assert_eq!((first.used, first.end.map(|cut| cut.offset())), (160.0, Some(quantize(160.0))));
        let last = strut_fragment(300.0, first.end, Room::page(160.0));
        assert_eq!((last.used, last.end), (140.0, None));
        // what has to be on the page is on it, whether there is room or not
        let rest = strut_fragment(300.0, None, Room { last: true, ..Room::page(160.0) });
        assert_eq!((rest.used, rest.end), (300.0, None));
    }
}
