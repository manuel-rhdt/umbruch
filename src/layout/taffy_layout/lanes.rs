//! Lanes: the content of the boxes that are beside each other in a container that is split over pages and columns.
//!
//! The boxes are the cells of table rows ([`super::rows`]), and the items of a flex or grid container ([`super::lines`]).
//! They are parallel fragmentation flows (https://www.w3.org/TR/css-break-3/#parallel-flows): each of them is broken on
//! its own. The container is an `Item::Container` of the flow that it is in, and the content of each of the boxes is a flow of its
//! own ([`super::flow::Inner`]), a *lane*. To the paginator a lane is a container with
//! one column, as wide as the content box of the cell, so what is in a cell is split as it is in a column: lines, blocks,
//! tables, grids, containers with columns, with their breaks and their footnotes.
//!
//! - **Fragments.** Where a container goes on is a cut for each of its lanes: a list ([`umbruch_paginate::CutLists`]). The fragment
//!   of a container for a room has the fragments of its lanes for that room, and is as high as the
//!   highest of them. No cut depends on the width that the container was laid out for, so the next page can have another one.
//! - **The layout.** The container is laid out as a whole, for every page that it is on, and the part of the page is cut from it.
//!   For a cell that is cut that layout only says how wide it is and which edges
//!   it has. What the page has of the content is laid out behind it, in a window on the content of the cell, like a column
//!   ([`UmbruchTree::layout_lane`]), and the [`Writer`](super::Writer) puts it into the cell.
//!
//! A cell whose content is not made of blocks or lines below each other (a turned header cell) is on one page
//! as a whole, next to the lanes of the others.

use super::columns::{ColumnLayouts, ColumnPlan, Snap};
use super::flow::{Breaks, Inner};
use super::fragmentainer::Part;
use super::lines::{Boxes, LinesPlan};
use super::service::TreeService;
use super::tree::{Content, LineCut, Node, UmbruchTree, node_is_out_of_flow};
use super::window::Span;
use crate::style::properties::computed::PixelLength;
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::rc::Rc;
use taffy::tree::NodeId;
use umbruch_paginate::{BoxRef, BreakKind, BreakLevel, ContainerCut, FootnoteCost, Fragment, Item, LayoutService, Places, Room, Scope};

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
    /// Whether that is only because there is nothing in it, and it has no height of its own.
    pub only_stretched: bool,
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
    /// How much of the line of an item is on the pages in front.
    pub passed: f32,
    /// Whether the cell has parts on the pages in front and on the ones behind.
    pub open: (bool, bool),
    /// Whether the box has ended on a page in front, because it has a height, though its content goes on.
    pub ended: bool,
}

#[derive(Debug, Clone)]
pub(super) enum LaneContent {
    /// Nothing: the content has ended, or it waits for the next page.
    Nothing,
    /// All of the content of a cell or an item that is not split.
    Whole,
    /// All of a cell whose rows are on the page as a whole, though a row next to them is not: it is as the layout of the table has
    /// it, but what `vertical-align` moves down is moved by `shift` more, as the rows have another height there.
    LaidOut { shift: f32 },
    /// The content is in the only column of this.
    Cut(Rc<ColumnPlan>),
    /// The columns of an item that is a container with columns.
    Columns(Rc<ColumnPlan>),
    /// The items of an item that is a flex or grid container.
    Lines(Rc<LinesPlan>),
}

/// What is said about where a fragment ends.
#[derive(Debug, Clone, Copy)]
pub(super) struct EndOf {
    pub kind: BreakKind,
    pub level: BreakLevel,
    pub orphans: bool,
    pub widows: bool,
    pub avoid: bool,
    /// What the lanes do to the footnotes in the columns of containers in them.
    pub footnotes: FootnoteCost,
}

impl Default for EndOf {
    fn default() -> Self {
        EndOf { kind: BreakKind::Allowed, level: BreakLevel::Column, orphans: false, widows: false, avoid: false, footnotes: FootnoteCost::default() }
    }
}

impl EndOf {
    /// Adds the end of a lane, or of several of them. (As in `umbruch_paginate::fill_row`: a forced break in one of the lanes
    /// ends the page, and one that is to be avoided in one of them is to be avoided.)
    pub fn add(&mut self, lane: &Fragment, goes_on: bool) {
        self.orphans |= lane.orphan_violation;
        self.widows |= lane.widow_violation;
        self.avoid |= lane.avoid_violation;
        self.footnotes = self.footnotes.plus(lane.footnotes);
        if !goes_on {
            return;
        }
        self.force(lane.end_kind, lane.end_level);
        self.avoid |= lane.end_kind == BreakKind::Avoid;
    }

    pub fn force(&mut self, kind: BreakKind, level: BreakLevel) {
        if kind.is_forced() {
            if matches!(self.kind, BreakKind::Allowed | BreakKind::Forced) {
                self.kind = kind;
            }
            if level == BreakLevel::Page {
                self.level = BreakLevel::Page;
            }
        }
    }

    pub fn fragment(self, end: Option<ContainerCut>, used: f32) -> Fragment {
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
            footnotes: self.footnotes,
            ..whole(0.0)
        }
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
        footnotes: FootnoteCost::default(),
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

    /// Whether the box is a container of one lane, which is the box itself (see [`super::heights`]). As a container, it is split
    /// between the places where its height or its content is, and as a lane it has the flow of its content.
    pub(super) fn is_own_lane(&self) -> bool {
        self.lines.as_ref().is_some_and(|lines| lines.own)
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

    /// The cells of a table row, or the items of a flex or grid container.
    pub(super) fn cells_of(&self, row: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        let own = self.node(row).is_own_lane();
        let cells = (!own).then(|| {
            self.nodes.children(row).filter(|&cell| !node_is_out_of_flow(self, cell) && self.node(cell).style.display != taffy::Display::None)
        });
        own.then_some(row).into_iter().chain(cells.into_iter().flatten())
    }

    /// The cells of table rows that can be split, or the items of a flex or grid container that can be, and nothing for any
    /// other box.
    pub(super) fn lanes_of(&self, container: NodeId) -> Vec<NodeId> {
        let node = self.node(container);
        match &node.rows {
            Some(rows) => rows.cells.iter().map(|cell| cell.node).collect(),
            None if node.lines.is_some() => self.cells_of(container).collect(),
            None => vec![],
        }
    }

    /// The flows in a container that is split: the one of its content, or the ones of its cells or items.
    pub(super) fn flows_in(&self, container: NodeId) -> Vec<Rc<Inner>> {
        match self.content_of(container) {
            Some(content) => vec![content],
            None => self.lanes_of(container).into_iter().flat_map(|cell| self.flows_in(cell)).collect(),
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
            self.node_mut(id).forget();
        }
    }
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

/// How many of the fragments that end between two rows of a table or two bands of a container are offered to the page: the ones
/// that fill it best.
pub(super) const MOST: usize = 12;

/// How much more than its room a row can be high, for sizes that are rounded.
pub(super) const ROUNDING: f64 = 1.0e-3;

impl TreeService<'_, '_, '_> {
    /// The greatest offset that the strut of a row or a band of a flex or grid container is cut at, in steps of 1/16
    /// pixel. (All of them together have not more than the numbers that there are.)
    pub(super) fn last_offset(&mut self) -> u32 {
        if self.offsets == 0 {
            let tree = &*self.tree;
            let struts = tree.nodes.ids().map(|id| match tree.node(id) {
                node if node.lines.is_some() => tree.cells_of(id).count() + 1,
                node => node.rows.as_ref().map_or(0, |rows| rows.rows.iter().filter(|row| row.fixed).count()),
            });
            self.offsets = (1 << 24).min(u32::MAX / 4 / struts.sum::<usize>().max(1) as u32);
        }
        self.offsets
    }

    /// The fragment of a lane for a room, from where it goes on: the one that fills it, or the last one in front
    /// of that whose end breaks no rule. The other lanes do not have to end earlier for that.
    pub(super) fn lane_fragment(&mut self, cell: NodeId, from: Option<ContainerCut>, scope: Scope, room: Room) -> (Fragment, Option<Rc<ColumnPlan>>) {
        if self.tree.content_of(cell).is_none_or(|inner| inner.items.is_empty()) {
            // (the height of a box that has nothing in it is split, too, but not in the edge at its top)
            let height = match self.tree.node(cell).lane.as_ref().is_some_and(|lane| lane.fixed) {
                true if from.is_some() => 0.0,
                true => self.edges_in(scope, cell).expect("the cell is in a row of the flow").top,
                false => {
                    let (height, reach) = (self.lane_height(cell, scope), self.edges_in(scope, cell).map_or(0.0, |edges| edges.reach));
                    // (what sticks out of it needs room on the page, too, if a page has that)
                    let has_room = |room: f64| f64::from(reach) <= room + ROUNDING;
                    if !has_room(room.available) && has_room(room.fresh) { height.max(reach) } else { height }
                }
            };
            return (whole(height), None);
        }
        let width = self.edges_in(scope, cell).expect("the cell is in a row of the flow").width;
        self.ask_lane(cell, width, scope);
        let (mut fragment, part) = self.best_fragment(cell, from, scope, room);
        let plan = match part {
            Some(Part::Columns(plan)) => Some(plan),
            _ => None,
        };
        if fragment.end.is_none() && !self.tree.is_as_high_as_it_says(cell) {
            // (the margin at the end of the content is in the cell, as far as there is room for it)
            let with_margin = fragment.used + self.margin_behind(cell, scope);
            fragment.used = with_margin.min(room.available.max(fragment.used));
        }
        (fragment, plan)
    }

    /// The last of the fragments that a container has for a room whose end breaks no rule, or else the one that fills the
    /// room, and what the page has of the container.
    pub(super) fn best_fragment(&mut self, id: NodeId, from: Option<ContainerCut>, scope: Scope, room: Room) -> (Fragment, Option<Part>) {
        let found = self.found_in_lane(self.tree.nodes.box_ref(id), from, scope, room);
        let index = found.list.iter().rposition(|fragment| !fragment.breaks_a_rule()).unwrap_or(found.list.len() - 1);
        (found.list[index], found.parts[index].clone())
    }

    /// How high a cell is for its content, where it is laid out in `scope`.
    pub(super) fn lane_height(&mut self, cell: NodeId, scope: Scope) -> f32 {
        let edges = self.edges_in(scope, cell).expect("the cell is in a row of the flow");
        let content = match self.tree.content_of(cell) {
            // (the extent of the content is without the floats and what they do to the text beside them)
            Some(inner) if self.tree.side_floats && !inner.items.is_empty() => {
                let room = Room { last: true, ..Room::page(f64::from(1 << 24)) };
                return self.lane_fragment(cell, None, scope, room).0.used as f32;
            }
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
        let margin = self.extent_in(self.tree.nodes.box_ref(cell), node, edges.width).max(0.0);
        // (the room that a least height leaves behind the content is none of it)
        let has_minimum = !super::window::no_height(&self.tree.node(cell).style);
        if has_minimum { margin.min(f64::from(self.tree.margin_at_the_end(cell))) } else { margin }
    }

    /// How many places to break at are in front of the cuts of the lanes, which says in which order the cuts of a
    /// row are.
    pub(super) fn places_of(&mut self, id: NodeId) -> Rc<Places> {
        self.places_as(id, false)
    }

    /// [`Self::places_of`], for a cell or an item.
    pub(super) fn places_in_lane(&mut self, id: NodeId) -> Rc<Places> {
        self.places_as(id, self.tree.node(id).is_own_lane())
    }

    /// `own_lane`: the box is asked about as the lane of itself.
    fn places_as(&mut self, id: NodeId, own_lane: bool) -> Rc<Places> {
        if let Some(places) = self.places.get(&(id, own_lane)) {
            return places.clone();
        }
        let places = if self.tree.node(id).rows.is_some() {
            self.places_of_rows(id)
        } else if self.tree.node(id).lines.is_some() && !own_lane {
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
        self.places.insert((id, own_lane), places.clone());
        places
    }

}
