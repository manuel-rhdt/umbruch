//! Table rows that are split over pages and columns.
//!
//! Rows that are joined by cells which span them (`rowspan`) are split together, and a row that no cell spans into or out of
//! is split alone, which is the same with one row. Such rows are one `Item::Container` of the flow that their table is in (the
//! box of the first row stands for all of them), and the content of each of their cells is a lane ([`super::lanes`]). A lane has a
//! first and a last row: it starts where its first row does, and a row ends where the last of the cells that end in it
//! does.
//!
//! - **On one page.** Rows that have room are as the layout of the table has them, with what `vertical-align` does to
//!   their cells, and there are no lanes. Rows that are together at most half as high as the page and as
//!   half as it is wide are never split; the kernel takes them for a box
//!   ([`LayoutService::kept_whole`](umbruch_paginate::LayoutService::kept_whole)).
//! - **Between two rows.** The page can end between rows, also if a cell spans them: the cell fills the page on its own, and
//!   its box goes on. The rows that the page has are as high as in the layout of the table, and the cells in them are as they are there.
//! - **In a row.** A row that is small (at most half as high as the page: CSS Tables 3, 6.1) goes to the next page as a whole.
//!   One that is not is cut: every cell in it fills the page on its own ([`umbruch_paginate::fill_row`]).
//! - **Heights.** A row can be higher than its own cells need. If a cell that spans it is the reason, the row ends with the page if it
//!   has to: the cell goes on there anyway. If there is a `height`, the row has one more lane, the *strut*, which has
//!   nothing in it: it is as high as the row, and can be cut at any height. So the parts of the row are together as high
//!   as the row is. If there is a page that such a row fits on, it is not split only because of the strut.
//! - **Cuts.** A cut says which row goes on (the ones in front have ended, and the ones behind it have not started), and how far the
//!   cells in this row have come. No part of it depends on the width that the table was laid out for.

use super::columns::ColumnPlan;
use super::fragmentainer::Part;
use super::lanes::{EndOf, LaneContent, LaneLayout, LanePart, MOST, ROUNDING, dequantize, quantize, whole};
use super::notes::Owner;
use super::service::{Containers, Fragments, TreeService, edges_of};
use super::tree::UmbruchTree;
use std::ops::Range;
use std::rc::Rc;
use taffy::tree::NodeId;
use umbruch_paginate::{
    BreakKind, BreakLevel, ContainerCut, FootnoteCall, Fragment, LaneCut, PageFragment, Places, Room, RowFill, Scope, fill_row,
};

/// Rows of a table that are split together (a part of the node of the first of them).
#[derive(Debug)]
pub(super) struct RowsNode {
    pub rows: Vec<RowNode>,
    /// The cells of all of them, in the order of the document.
    pub cells: Vec<CellNode>,
}

#[derive(Debug)]
pub(super) struct RowNode {
    pub node: NodeId,
    /// The cells that start in the row, and the ones that start above it and are in it, by their number.
    pub cells: Range<usize>,
    pub spanning: Vec<usize>,
    /// The break in front of the row (of the ones that are not the first).
    pub before: (BreakKind, BreakLevel),
    /// Whether the row says that it should not be split (if it is not the only one).
    pub avoid: bool,
    /// Whether the row can be higher than its cells need: there is a height, or the table has one, which it shares out.
    pub fixed: bool,
}

#[derive(Debug)]
pub(super) struct CellNode {
    pub node: NodeId,
    /// The first and the last row that it is in.
    pub rows: (usize, usize),
    /// Whether the cell should not be split (if it is not in the only row): it says so, or it would lose something.
    pub avoid: bool,
}

impl RowsNode {
    /// The cells that are in a row, in the order of the document.
    fn cells_in(&self, row: usize) -> impl Iterator<Item = usize> + '_ {
        let row = &self.rows[row];
        row.spanning.iter().copied().chain(row.cells.clone())
    }
}

/// How high a row is as a whole, or several that are split together.
#[derive(Debug, Clone, Copy)]
pub(super) struct RowSize {
    pub height: f32,
    /// How far down what is in it reaches: the content of a box with a height can stick out of it.
    pub reach: f32,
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
        RowSize { height, reach: height, small: !forced && height * 2.0 <= page.0.min(page.1), forced }
    }

    fn reaching(height: f32, reach: f32, page: (f32, f32), forced: bool) -> Self {
        RowSize { height, ..Self::new(height.max(reach), page, forced) }
    }
}

/// Rows that are split together in one layout of their table.
#[derive(Debug)]
pub(super) struct Rows {
    /// The size of all of them.
    size: RowSize,
    /// The top of every row below the one of the first, and its size.
    rows: Vec<(f32, RowSize)>,
}

impl Rows {
    fn bottom(&self, row: usize) -> f32 {
        self.rows[row].0 + self.rows[row].1.height
    }
}

/// What a page or a column has of rows that are cut.
#[derive(Debug)]
pub(super) struct RowsPlan {
    /// The first and the last of the rows that are split together.
    pub first: NodeId,
    pub last: NodeId,
    /// The height that there is of them.
    pub height: f32,
    /// Whether they go on because something in them does: a row that is cut, or the content of a cell that spans rows. (Else the
    /// page ends between two rows, and only the box of such a cell goes on.)
    pub fills: bool,
    pub rows: Vec<RowPart>,
    /// What there is of every cell, in the order of the document.
    pub lanes: Vec<LanePart>,
}

/// What a page or a column has of one of the rows.
#[derive(Debug, Clone)]
pub(super) struct RowPart {
    pub node: NodeId,
    /// Where the row is, if there is something of it.
    pub place: Option<RowPlace>,
    /// The cells that start in it. (Some may be there though the row has ended on a page in front.)
    pub lanes: Range<usize>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct RowPlace {
    /// The top of the row below the one of the part of the rows.
    pub y: f32,
    pub height: f32,
    /// Whether the row has parts on the pages in front and on the ones behind.
    pub open: (bool, bool),
}

impl RowsPlan {
    pub fn lanes_of(&self, row: &RowPart) -> &[LanePart] {
        &self.lanes[row.lanes.clone()]
    }

    /// The first and the last row that the page has something of.
    pub fn first_row(&self) -> Option<(NodeId, RowPlace)> {
        self.rows.iter().find_map(|row| Some((row.node, row.place?)))
    }

    pub fn last_row(&self) -> Option<(NodeId, RowPlace)> {
        self.rows.iter().rev().find_map(|row| Some((row.node, row.place?)))
    }
}

/// How far rows that are split together have come.
#[derive(Debug, Clone)]
struct Progress {
    /// The row that goes on: the ones in front of it have ended, and the ones behind it have not started.
    row: usize,
    /// How far the cells in this row have come ([`RowsNode::cells_in`]).
    lanes: Vec<LaneCut>,
    /// How far the strut of the row has come, if the row has started and has one.
    strut: Option<LaneCut>,
}

impl Progress {
    fn start_of(rows: &RowsNode, row: usize) -> Self {
        Progress { row, lanes: vec![LaneCut::Start; rows.cells_in(row).count()], strut: None }
    }

    /// Whether something of the row is on a page in front.
    fn has_started(&self, rows: &RowsNode) -> bool {
        self.strut.is_some() || self.lanes[rows.rows[self.row].spanning.len()..].iter().any(|&lane| lane != LaneCut::Start)
    }

    fn lane(&self, rows: &RowsNode, cell: usize) -> LaneCut {
        let (first, last) = rows.cells[cell].rows;
        if last < self.row {
            LaneCut::End
        } else if first > self.row {
            LaneCut::Start
        } else {
            self.lanes[rows.cells_in(self.row).position(|other| other == cell).expect("the cell is in the row")]
        }
    }
}

/// What a page has of a row, while it is filled.
#[derive(Debug, Clone, Copy)]
struct RowFilled {
    row: usize,
    y: f32,
    bottom: f32,
    /// Whether the row starts on the page, and whether it ends there.
    starts: bool,
    ends: bool,
}

/// What a page has of a cell.
#[derive(Debug)]
struct CellFilled {
    cell: usize,
    /// Where the box is, and where the content ends in it.
    y: f32,
    bottom: f32,
    /// Whether the box starts on the page.
    starts: bool,
    from: LaneCut,
    to: LaneCut,
    /// Where the content is. (`None` for a cell that is as the layout of the table has it, or is not split.)
    plan: Option<Rc<ColumnPlan>>,
}

/// A place where the page can end.
#[derive(Debug)]
struct Ending {
    fragment: Fragment,
    /// How many of the rows and of the cells are in front of it.
    rows: usize,
    cells: usize,
    /// Whether all of the rows are on the page, as the layout of the table has them.
    whole: bool,
}

/// What a page can have of rows.
#[derive(Debug, Default)]
struct Filling {
    rows: Vec<RowFilled>,
    cells: Vec<CellFilled>,
    /// From the top.
    endings: Vec<Ending>,
    /// What the lanes say about the end of the page.
    end_of: EndOf,
    /// Whether there is a lane that goes on with more than floats.
    more: bool,
}

/// What a page has of some cells.
#[derive(Debug, Clone, Copy)]
struct Filled {
    /// Where the lowest of them ends.
    bottom: f32,
    /// How far the strut has come, and where it ends.
    strut: Option<(LaneCut, f32)>,
    fragment: Fragment,
}

impl Filling {
    /// Where the content of the cells ends that go on behind `row`, or in it.
    fn lowest(&self, node: &RowsNode, row: usize) -> f32 {
        let last = |cell: &CellFilled| node.cells[cell.cell].rows.1;
        self.cells.iter().filter(|cell| last(cell) >= row).map(|cell| cell.bottom).fold(0.0, f32::max)
    }

    /// Where a row ends of which the page has the cells, if it does: where the last of the ones that end in it does, and its strut.
    fn end_of_row(&self, node: &RowsNode, row: usize, strut: Option<(LaneCut, f32)>) -> Option<f32> {
        let mut bottom = strut.map_or(Some(0.0), |(end, bottom)| (end == LaneCut::End).then_some(bottom))?;
        for cell in self.cells.iter().filter(|cell| node.cells[cell.cell].rows.1 == row) {
            if cell.to != LaneCut::End {
                return None;
            }
            bottom = bottom.max(cell.bottom);
        }
        Some(bottom)
    }

    /// How far a cell has come, if the page has something of it.
    fn end(&self, cell: usize) -> Option<LaneCut> {
        self.cells.iter().rev().find(|filled| filled.cell == cell).map(|filled| filled.to)
    }

    fn end_here(&mut self, fragment: Fragment) {
        self.endings.push(Ending { fragment, rows: self.rows.len(), cells: self.cells.len(), whole: false });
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

impl UmbruchTree<'_, '_> {
    /// Finds how high rows that are split together are, and what is asked about their cells, as their table is laid out now.
    pub(super) fn add_rows(&mut self, id: NodeId, page: (f32, f32), containers: &mut Containers) {
        let node = self.node(id).rows.clone().expect("the rows are split together");
        let top = self.node(id).layout.location.y;
        let mut any = node.rows.iter().skip(1).any(|row| row.before.0.is_forced());
        let is_forced = |cell: &CellNode| self.node(cell.node).content().is_some_and(|inner| inner.forced != (false, false));
        any |= node.cells.iter().any(is_forced);
        let rows: Vec<(f32, RowSize)> = node.rows.iter().enumerate().map(|(index, row)| {
            let layout = &self.node(row.node).layout;
            // (a cell with a break that goes on behind the row does not split it)
            let forced = node.cells[row.cells.clone()].iter().any(|cell| cell.rows.1 == index && is_forced(cell));
            let ending = node.cells_in(index).filter(|&cell| node.cells[cell].rows.1 == index).map(|cell| {
                let CellNode { node: cell, rows, .. } = &node.cells[cell];
                self.node(node.rows[rows.0].node).layout.location.y + self.node(*cell).layout.location.y + self.reach_seen(*cell)
            });
            let reach = ending.fold(0.0, f32::max) - layout.location.y;
            (layout.location.y - top, RowSize::reaching(layout.size.height, reach, page, forced))
        }).collect();
        let height = rows.last().map_or(0.0, |(top, size)| top + size.height);
        let reach = rows.iter().map(|(top, size)| top + size.reach).fold(0.0, f32::max);
        containers.rows.insert(id, Rc::new(Rows { size: RowSize::reaching(height, reach, page, any), rows }));
        for cell in &node.cells {
            let cell = cell.node;
            let mut edges = edges_of(self, cell);
            if self.node(cell).content().is_none() {
                edges.content = (self.natural_cell_height(cell) - edges.top - edges.bottom).max(0.0);
                edges.reach = self.end_in_cell(cell);
            }
            containers.edges.insert(cell, edges);
        }
    }

    /// Lays out what the page has of the content of the cells of a table that are cut. The table was laid
    /// out as a whole. The layouts are kept for the [`Writer`](super::Writer), and the boxes have the ones from before
    /// afterwards: the table is not laid out again for the next page.
    pub(super) fn layout_cells(&mut self, table: NodeId) {
        let (Some(within), Some(flow)) = (self.fragmentainer.clone(), self.flow.clone()) else { return };
        let parent = |id: NodeId| flow.parents[self.nodes.slot(id)];
        let is_of_table = |row: NodeId| parent(row) == Some(table) || parent(row).and_then(parent) == Some(table);
        let plans: Vec<Rc<RowsPlan>> = within
            .parts
            .values()
            .filter_map(|part| match part {
                Part::Rows(plan) if is_of_table(plan.first) => Some(plan.clone()),
                _ => None,
            })
            .collect();
        for lane in plans.iter().flat_map(|plan| &plan.lanes) {
            let LaneContent::Cut(plan) = &lane.content else { continue };
            let layouts = self.layout_lane(lane, plan);
            if let Some(node) = self.node_mut(lane.cell).lane.as_mut() {
                node.layout = Some(LaneLayout::Columns(layouts));
            }
        }
    }
}

impl TreeService<'_, '_, '_> {
    fn rows_in(&mut self, scope: Scope, id: NodeId) -> Rc<Rows> {
        self.with_containers(scope, |containers| containers.rows.get(&id).cloned()).expect("the rows are in the flow")
    }

    fn rows_node(&self, id: NodeId) -> Rc<RowsNode> {
        self.tree.node(id).rows.clone().expect("the rows are split together")
    }

    /// The fragment that has all of the rows as the layout of the table has them, if they are not cut where they are laid out in
    /// `scope` and have the `room`, or in any room: what sticks out of them does not count for their height then, but only if there
    /// is room for it.
    pub(super) fn whole_rows(&mut self, id: NodeId, scope: Scope, room: Option<Room>) -> Option<Fragment> {
        let (size, alone) = (self.rows_in(scope, id).size, self.rows_node(id).rows.len() == 1);
        // (the page can end between several rows that have room, too)
        let has_room = |room: Room| alone && !size.forced && (room.last || f64::from(size.reach) <= room.available + ROUNDING);
        // (what sticks out of it needs room on the page, too)
        let sticks_out = room.is_none_or(|room| !has_room(room)) && size.reach > size.height + ROUNDING as f32;
        if room.is_none() && sticks_out {
            return None;
        }
        (size.small || room.is_some_and(has_room)).then(|| whole(if sticks_out { size.reach } else { size.height }))
    }

    /// How far the rows have come at a cut, or at their start.
    fn progress_of_rows(&self, node: &RowsNode, cut: Option<ContainerCut>) -> Progress {
        match cut.and_then(|cut| cut.lanes).map(|list| self.cut_lists.get(list)) {
            Some([LaneCut::At(row), lanes @ ..]) => {
                let row = row.item as usize;
                let (lanes, strut) = lanes.split_at(node.cells_in(row).count());
                Progress { row, lanes: lanes.to_vec(), strut: strut.first().copied() }
            }
            _ => Progress::start_of(node, 0),
        }
    }

    /// The places to break at that are behind the cells and the struts of the rows in front of every row, and in front of the
    /// end.
    fn places_in_front_of_rows(&mut self, id: NodeId) -> Rc<[u32]> {
        if let Some(places) = self.item_places.get(&id) {
            return places.clone();
        }
        let (node, of_strut) = (self.rows_node(id), Places::of_offsets(self.last_offset()).passed(LaneCut::End));
        // (one for the row, so that there are more of them behind a row that has no cells)
        let mut of_row: Vec<u32> = node.rows.iter().map(|row| if row.fixed { of_strut + 1 } else { 1 }).collect();
        for cell in &node.cells {
            of_row[cell.rows.1] += self.places_in_lane(cell.node).passed(LaneCut::End);
        }
        let mut sum = 0;
        let in_front = |places: u32| {
            sum += places;
            sum
        };
        let places: Rc<[u32]> = std::iter::once(0).chain(of_row.into_iter().map(in_front)).collect();
        self.item_places.insert(id, places.clone());
        places
    }

    pub(super) fn places_of_rows(&mut self, id: NodeId) -> Places {
        Places::of_offsets(*self.places_in_front_of_rows(id).last().expect("the end is always there"))
    }

    /// The cut where the rows have come this far.
    fn cut_of_rows(&mut self, id: NodeId, node: &RowsNode, progress: &Progress) -> ContainerCut {
        let mut passed = self.places_in_front_of_rows(id)[progress.row];
        for (cell, &lane) in node.cells_in(progress.row).zip(&progress.lanes) {
            passed += self.places_in_lane(node.cells[cell].node).passed(lane);
        }
        if let Some(strut) = progress.strut {
            passed += Places::of_offsets(self.last_offset()).passed(strut);
        }
        let row = LaneCut::At(ContainerCut::at_item(progress.row));
        let list: Vec<LaneCut> = std::iter::once(row).chain(progress.lanes.iter().copied()).chain(progress.strut).collect();
        self.cut_lists.cut_behind(&list, passed)
    }

    /// Fills the page from `y` on with cells that are beside each other, from where they go on. `strut` is the height of the
    /// strut that is next to them, and where that goes on.
    #[allow(clippy::too_many_arguments)]
    fn fill_cells(
        &mut self,
        node: &RowsNode,
        cells: &[(usize, LaneCut)],
        strut: Option<(f32, LaneCut)>,
        (y, starts): (f32, bool),
        scope: Scope,
        room: Room,
        filling: &mut Filling,
    ) -> Filled {
        let from: Vec<LaneCut> = cells.iter().map(|&(_, from)| from).chain(strut.map(|(_, from)| from)).collect();
        let room = room.with_available(room.available - f64::from(y));
        let mut parts: Vec<(f32, Option<Rc<ColumnPlan>>)> = vec![(0.0, None); cells.len()];
        let (mut filled, mut strut_used) = (RowFill::default(), 0.0);
        fill_row(&from, room, |lane, from| {
            let Some(&(cell, _)) = cells.get(lane) else {
                let fragment = strut_fragment(strut.map_or(0.0, |(height, _)| height), from, room);
                strut_used = fragment.used as f32;
                return fragment;
            };
            let (fragment, plan) = self.lane_fragment(node.cells[cell].node, from, scope, room);
            parts[lane] = (fragment.used as f32, plan);
            fragment
        }, &mut filled);
        for ((&(cell, from), &to), (used, plan)) in cells.iter().zip(filled.ends()).zip(parts) {
            // (one that has ended, or waits for the next page)
            let (used, plan) = if from == to { (0.0, None) } else { (used, plan) };
            filling.cells.push(CellFilled { cell, y, bottom: y + used, starts, from, to, plan });
        }
        let (fragment, ends) = (filled.filled(), filled.ends().iter().all(|&end| end == LaneCut::End));
        let strut = filled.ends().get(cells.len()).map(|&end| (end, y + strut_used));
        filling.end_of.add(&fragment, !ends);
        filling.more |= !ends && !fragment.floats_left;
        Filled { bottom: y + fragment.used as f32, strut, fragment }
    }

    /// What a page can have of rows, from where they go on.
    fn fill_rows(&mut self, id: NodeId, from: Option<ContainerCut>, scope: Scope, room: Room) -> Filling {
        let (node, rows) = (self.rows_node(id), self.rows_in(scope, id));
        let progress = self.progress_of_rows(&node, from);
        let alone = node.rows.len() == 1;
        let is_on_page = |y: f32| f64::from(y) <= room.available + ROUNDING;
        // (what has to be on the page is on it, whether there is room or not)
        let has_room = |y: f32| room.last || is_on_page(y);
        let mut filling = Filling::default();

        // the row that goes on, or the cells that span rows and do
        let mut row = progress.row;
        let started = progress.has_started(&node);
        let going_on: Vec<(usize, LaneCut)> = node.cells_in(row).zip(progress.lanes.iter().copied()).collect();
        // where the row in front ends
        let mut end = 0.0;
        if started {
            let strut = progress.strut.map(|cut| (rows.rows[row].1.height, cut));
            let filled = self.fill_cells(&node, &going_on, strut, (0.0, false), scope, room, &mut filling);
            let bottom = filling.end_of_row(&node, row, filled.strut);
            filling.rows.push(RowFilled { row, y: 0.0, bottom: bottom.unwrap_or(filled.bottom), starts: false, ends: bottom.is_some() });
            let Some(bottom) = bottom else {
                self.cut_in_row(id, &node, &filled, &mut filling);
                return filling;
            };
            (row, end) = (row + 1, bottom);
        } else if !node.rows[row].spanning.is_empty() {
            let above = &going_on[..node.rows[row].spanning.len()];
            self.fill_cells(&node, above, None, (0.0, false), scope, room, &mut filling);
        }

        while row < node.rows.len() {
            let (first, (_, size)) = (row == progress.row, rows.rows[row]);
            let mut y = 0.0;
            if !first {
                // the page can end in front of the row
                y = end + rows.rows[row].0 - rows.bottom(row - 1);
                let spanning = &node.rows[row].spanning;
                let lanes = spanning.iter().map(|&cell| filling.end(cell).expect("the cell is on the page"));
                let next = Progress { row, lanes: lanes.chain(node.rows[row].cells.clone().map(|_| LaneCut::Start)).collect(), strut: None };
                let cut = self.cut_of_rows(id, &node, &next);
                let (kind, level) = node.rows[row].before;
                let forced = kind.is_forced() && (level == BreakLevel::Column || room.page_breaks);
                let mut end_of = filling.end_of;
                if forced {
                    end_of.force(kind, level);
                } else {
                    end_of.avoid |= kind == BreakKind::Avoid || spanning.iter().any(|&cell| node.cells[cell].avoid);
                }
                let used = end.max(filling.lowest(&node, row));
                filling.end_here(end_of.fragment(Some(cut), used));
                if forced || !has_room(used) {
                    return filling;
                }
            }
            let before = (filling.cells.len(), filling.end_of, filling.more);
            let (own, spanning) = (&node.rows[row].cells, &node.rows[row].spanning);
            let ends_here = |cell: &usize| node.cells[*cell].rows.1 == row;
            // where the cells end that start above the row and end in it, if they do
            let above = filling.end_of_row(&node, row, None);

            // the row as the layout of the table has it. (If a cell that ends in it is cut, the layout has it as high as it has to
            // be for the cell on one page.)
            let fixed = node.rows[row].fixed;
            let ends_cut = !fixed && filling.cells.iter().any(|cell| !cell.starts && spanning.contains(&cell.cell) && ends_here(&cell.cell));
            let fits = !size.forced && (is_on_page(y + size.reach) || (size.small && first));
            let mut height = (fits && !ends_cut).then_some(size.height);
            let mut needed = None;
            if height.is_none() && !size.forced && (fixed || !alone) {
                needed = Some(own.clone().filter(ends_here).map(|cell| self.lane_height(node.cells[cell].node, scope)).fold(0.0, f32::max));
            }
            if let Some(needed) = needed.filter(|&needed| !fixed && size.height > needed + 0.5 && has_room(y + needed)) {
                // the cells that span it make it higher than its own ones need: it ends with them, or with the page
                let bottom = above.filter(|_| ends_cut).unwrap_or(room.available as f32);
                height = Some((bottom - y).max(needed));
            }
            if height.is_none() && !size.forced && (fits || room.last) {
                height = Some(size.height);
            }
            if height.is_none() && size.small && !size.forced {
                // the row waits for the next page
                return filling;
            }
            if let (Some(height), Some(above)) = (height, above) {
                let going_on: Vec<(usize, LaneCut)> = own.clone().filter(|cell| !ends_here(cell)).map(|cell| (cell, LaneCut::Start)).collect();
                let cells = filling.cells.len();
                let filled = if going_on.is_empty() {
                    None
                } else {
                    // (the other cells of the row have room: one that has none waits)
                    let beside = (going_on.len() < own.len()).then_some((0.0, LaneCut::Start));
                    Some(self.fill_cells(&node, &going_on, beside, (y, true), scope, room, &mut filling))
                };
                if !first && filled.is_some_and(|filled| !has_room(filled.bottom)) {
                    filling.go_back(before);
                    return filling;
                }
                let whole = own.clone().filter(ends_here);
                let (from, to) = (LaneCut::Start, LaneCut::End);
                filling.cells.extend(whole.map(|cell| CellFilled { cell, y, bottom: y + height, starts: true, from, to, plan: None }));
                filling.cells[cells..].sort_by_key(|cell| cell.cell);
                end = above.max(y + height);
                filling.rows.push(RowFilled { row, y, bottom: end, starts: true, ends: true });
                row += 1;
                continue;
            }
            if !first && size.small && !size.forced {
                return filling;
            }

            // the row is cut
            let strut = needed.filter(|&needed| fixed && size.height > needed + 0.5).map(|_| (size.height, LaneCut::Start));
            let cells: Vec<(usize, LaneCut)> = own.clone().map(|cell| (cell, LaneCut::Start)).collect();
            let filled = self.fill_cells(&node, &cells, strut, (y, true), scope, room, &mut filling);
            let only_strut = filled.strut.is_some_and(|(end, _)| end != LaneCut::End) && filling.cells[before.0..].iter().all(|cell| cell.to == LaneCut::End);
            // (the row fits on a page that has nothing else)
            let waits = only_strut && f64::from(size.height) <= room.fresh + ROUNDING;
            if !first && (waits || !has_room(filled.bottom)) {
                filling.go_back(before);
                return filling;
            }
            if waits && from.is_none() {
                if alone {
                    filling.endings.push(Ending { fragment: whole(size.height), rows: 0, cells: 0, whole: true });
                    return filling;
                }
                filling.rows.push(RowFilled { row, y, bottom: y + size.height, starts: true, ends: true });
                (row, end) = (row + 1, y + size.height);
                continue;
            }
            let bottom = filling.end_of_row(&node, row, filled.strut);
            filling.rows.push(RowFilled { row, y, bottom: bottom.unwrap_or(filled.bottom), starts: true, ends: bottom.is_some() });
            let Some(bottom) = bottom else {
                let avoid = node.rows[row].avoid || !alone && node.cells_in(row).any(|cell| node.cells[cell].avoid);
                filling.end_of.avoid |= avoid && !filling.end_of.kind.is_forced();
                self.cut_in_row(id, &node, &filled, &mut filling);
                return filling;
            };
            (row, end) = (row + 1, bottom);
        }
        // all of the rows end on the page
        let height = rows.size.height;
        if from.is_none() && !rows.size.forced && is_on_page(rows.size.reach) {
            filling.endings.push(Ending { fragment: whole(height), rows: filling.rows.len(), cells: filling.cells.len(), whole: true });
        } else {
            let fragment = filling.end_of.fragment(None, end);
            filling.end_here(fragment);
        }
        filling
    }

    /// The page ends in the last of the rows that it has.
    fn cut_in_row(&mut self, id: NodeId, node: &RowsNode, filled: &Filled, filling: &mut Filling) {
        let row = filling.rows.last().expect("the row is on the page").row;
        let lanes = node.cells_in(row).map(|cell| filling.end(cell).expect("the cell is on the page")).collect();
        let cut = self.cut_of_rows(id, node, &Progress { row, lanes, strut: filled.strut.map(|(end, _)| end) });
        let fragment = if node.rows.len() == 1 {
            Fragment { end: Some(cut), ..filled.fragment }
        } else {
            let used = filling.lowest(node, row).max(filled.bottom);
            let floats_left = !filling.more && row + 1 == node.rows.len();
            Fragment { floats_left, ..filling.end_of.fragment(Some(cut), used) }
        };
        filling.end_here(fragment);
    }

    /// The fragments that rows can have in a room, in the order of growing content.
    pub(super) fn rows_fragments(&mut self, id: NodeId, from: Option<ContainerCut>, scope: Scope, room: Room) -> Fragments {
        let filling = self.fill_rows(id, from, scope, room);
        let mut fragments: Vec<Fragment> = vec![];
        for Ending { fragment, .. } in &filling.endings {
            // (a cell that spans rows can be as high on the page wherever the page ends between them. The solver takes such ends for
            // the same, and the last one has the most.)
            let same = |other: &Fragment| (other.used - fragment.used).abs() < 0.01 && (other.breaks_a_rule() || !fragment.breaks_a_rule());
            while fragment.end.is_some() && fragments.last().is_some_and(same) {
                fragments.pop();
            }
            fragments.push(*fragment);
        }
        // (behind a forced break in a cell, the rows beside it fill the page)
        if fragments.last().is_some_and(|last| last.end_kind.is_forced()) {
            let last = fragments.pop();
            fragments.retain(|fragment| !fragment.end_kind.is_forced());
            fragments.extend(last);
        }
        let fits = |fragment: &&Fragment| room.last || fragment.used <= room.available + ROUNDING;
        let fitting = &fragments[..fragments.iter().take_while(fits).count()];
        let found: Vec<Fragment> = match fitting {
            [] => vec![fragments[0]],
            // (only where the rows start and where they end: else there would be more and more places that they can go on from,
            // from page to page)
            [.., last] if from.is_none() || last.end.is_none() => fitting[fitting.len().saturating_sub(MOST)..].to_vec(),
            [earlier @ .., last] => {
                let clean = earlier.iter().rev().find(|fragment| last.breaks_a_rule() && !fragment.breaks_a_rule());
                clean.into_iter().chain([last]).copied().collect()
            }
        };
        // (what the page has is found again for the fragment that is chosen: see `part_of_rows`)
        Fragments { parts: found.iter().map(|_| None).collect(), list: found.into() }
    }

    /// What the page has of rows that the kernel has chosen the `fragment` for. (Nothing if they are as the layout of the table has
    /// them.)
    pub(super) fn part_of_rows(&mut self, id: NodeId, fragment: &PageFragment) -> Option<Part> {
        let PageFragment { from, end, scope, room, .. } = *fragment;
        if from.is_none() && end.is_none() && self.whole_rows(id, scope, Some(room)).is_some() {
            return None;
        }
        let filling = self.fill_rows(id, from, scope, room);
        let ending = filling.endings.iter().find(|ending| ending.fragment.end == end).filter(|ending| !ending.whole)?;
        let (node, rows) = (self.rows_node(id), self.rows_in(scope, id));
        let height = ending.fragment.used as f32;
        let mut plan = RowsPlan::nothing(&node);
        plan.height = height;
        let filled = &filling.rows[..ending.rows];
        for row in filled {
            let bottom = if row.ends { row.bottom } else { height };
            plan.rows[row.row].place = Some(RowPlace { y: row.y, height: bottom - row.y, open: (!row.starts, !row.ends) });
            plan.fills |= !row.ends;
        }
        for cell in &filling.cells[..ending.cells] {
            let (first, last) = node.cells[cell.cell].rows;
            let id = node.cells[cell.cell].node;
            // where the cell ends, if it does
            let bottom = filled.iter().find(|row| row.row == last && row.ends).map(|row| row.bottom);
            let (starts, ends) = (cell.from == LaneCut::Start, cell.to == LaneCut::End);
            plan.fills |= bottom.is_none() && !ends;
            let as_laid_out = cell.starts && ends && bottom.is_some() && {
                cell.plan.is_none() || (self.lane_height(id, scope) - (cell.bottom - cell.y)).abs() < 0.5
            };
            let content = match &cell.plan {
                _ if as_laid_out => {
                    let more = bottom.expect("the cell ends") - cell.y - (rows.bottom(last) - rows.rows[first].0);
                    LaneContent::LaidOut { shift: more * self.tree.cell_alignment(id) }
                }
                Some(plan) => LaneContent::Cut(plan.clone()),
                None if cell.from == cell.to => LaneContent::Nothing,
                None => LaneContent::Whole,
            };
            let top = if starts { self.edges_in(scope, id).map_or(0.0, |edges| edges.top) } else { 0.0 };
            let lane = LanePart {
                ended: false,
                cell: id,
                content,
                starts,
                top,
                y: cell.y,
                height: bottom.unwrap_or(height) - cell.y,
                passed: 0.0,
                open: (!cell.starts, bottom.is_none()),
            };
            plan.add(first, lane);
        }
        Some(Part::Rows(Rc::new(plan)))
    }

    /// The part of rows that go on at `cut` that has nothing of their content.
    pub(super) fn empty_rows(&self, id: NodeId, cut: ContainerCut) -> Part {
        let node = self.rows_node(id);
        let progress = self.progress_of_rows(&node, Some(cut));
        let (mut plan, open) = (RowsPlan::nothing(&node), (true, true));
        plan.fills = true;
        if progress.has_started(&node) {
            plan.rows[progress.row].place = Some(RowPlace { y: 0.0, height: 0.0, open });
        }
        for (cell, _) in node.cells_in(progress.row).zip(&progress.lanes) {
            let CellNode { node: cell, rows: (first, _), .. } = node.cells[cell];
            if first < progress.row || progress.has_started(&node) {
                plan.add(first, LanePart { cell, content: LaneContent::Nothing, starts: false, top: 0.0, y: 0.0, height: 0.0, passed: 0.0, open, ended: false });
            }
        }
        Part::Rows(Rc::new(plan))
    }

    /// The calls of the footnotes in the part of rows between two cuts.
    pub(super) fn calls_of_rows(&mut self, id: NodeId, from: Option<ContainerCut>, to: Option<ContainerCut>, scope: Scope, owner: Owner) -> Vec<FootnoteCall> {
        let node = self.rows_node(id);
        let start = self.progress_of_rows(&node, from);
        let end = to.map(|to| self.progress_of_rows(&node, Some(to)));
        let last = end.as_ref().map_or(node.cells.len(), |end| node.rows[end.row].cells.end);
        let mut found = vec![];
        for cell in node.rows[start.row].spanning.iter().copied().chain(node.rows[start.row].cells.start..last) {
            let from = start.lane(&node, cell);
            let to = match end.as_ref().map_or(LaneCut::End, |end| end.lane(&node, cell)) {
                to if from == to => continue,
                LaneCut::At(cut) => Some(cut),
                _ => None,
            };
            let cell = node.cells[cell].node;
            if self.tree.content_of(cell).is_some() {
                let container = self.tree.nodes.box_ref(cell);
                found.extend(self.calls_in_lane(container, from.goes_on_at(), to, scope, owner));
            } else {
                found.extend(self.calls_of_leaf(Some(cell), owner));
            }
        }
        found
    }
}

impl Filling {
    /// Forgets what was filled behind a place.
    fn go_back(&mut self, (cells, end_of, more): (usize, EndOf, bool)) {
        self.cells.truncate(cells);
        (self.end_of, self.more) = (end_of, more);
    }
}

impl RowsPlan {
    /// A part that has nothing of the rows.
    fn nothing(node: &RowsNode) -> Self {
        let (first, last) = (node.rows[0].node, node.rows[node.rows.len() - 1].node);
        let rows = node.rows.iter().map(|row| RowPart { node: row.node, place: None, lanes: 0..0 }).collect();
        RowsPlan { first, last, height: 0.0, fills: false, rows, lanes: vec![] }
    }

    /// Adds a cell that starts in `row`. (They come in the order of the document.)
    fn add(&mut self, row: usize, lane: LanePart) {
        let (lanes, next) = (&mut self.rows[row].lanes, self.lanes.len());
        *lanes = if lanes.start == lanes.end { next..next + 1 } else { lanes.start..next + 1 };
        self.lanes.push(lane);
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
