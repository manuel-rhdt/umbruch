//! Table rows that are split over pages.
//!
//! A row is one box of the flow, unless it may be taller than a page: then it is a container item
//! (`Item::Container`), the fragments of which the layout service finds ([`row_fragments`]). A row
//! is laid out whole with the table, and what is on a page is a part of it. The part is between
//! two *cuts*, offsets from the top of the row, measured in 1/16 pixel (the cut of the container
//! in the flow, `ContainerCut`).
//!
//! The cells of a row go on side by side, and each is cut where its own lines end: a piece of a
//! cell (a line of text, or a box that is not split) is on the fragment that its bottom is in,
//! so that no piece is cut in two, and a line across a cut goes on the next page, at its top, with
//! what follows it. A cell is therefore moved on its page by how much its first piece on the
//! page is above the cut ([`RowCuts::cell_origin`]), and the fragment is as high as its highest
//! cell ([`RowCuts::used`]). The fragments follow from the cuts alone, whatever the cuts before
//! them were.
//!
//! A grid container is cut the same way ([`RowCuts::stacked`]): its items are the cells, and they
//! are in more rows than one. An item that is not taller than half a page is one piece (it is not
//! cut, as a row of a table is not between its cells), a taller one is cut where its own lines
//! end. A cut that is between the rows has no item across it, and then the gap between the rows is
//! not at the top of the next page. Where a line is across a cut, the items that start behind it
//! are moved down with the ones that are moved to start at the cut.
//!
//! A cut comes inside of an item that is one piece in two cases: where a break that is forced in
//! another item is beside it, and if it is taller than a page. The item is on the page that it
//! starts on then, as a whole ([`RowCuts::box_part`]).

use crate::PixelLength;
use crate::layout::inline::ParagraphCopy;
use super::columns::Snap;
use super::tree::{Content, UmbruchTree, lines_from};
use crate::style::properties::specified::{Break, Display};
use rustc_hash::FxHashMap as HashMap;
use std::rc::Rc;
use umbruch_paginate::{BreakKind, BreakLevel, ContainerCut, Fragment, Room};
use taffy::geometry::{Line, Size};
use taffy::style::AvailableSpace;
use taffy::tree::{LayoutInput, NodeId, RunMode, SizingMode};
use taffy::{LayoutPartialTree, RequestedAxis};

/// The resolution of the cuts: an offset is a multiple of 1/16 pixel.
pub(super) const QUANT: f32 = PixelLength::SUBPIXELS_PER_PX as f32;

/// The offset in 1/16 pixel.
pub(super) fn quantize(y: f32) -> u32 {
    PixelLength(y).to_subpixels().max(0) as u32
}

/// The offset in pixels.
pub(super) fn dequantize(offset: u32) -> f32 {
    offset as f32 / QUANT
}

/// Whether the lines of a flex container are rows.
pub(super) fn is_row(direction: taffy::FlexDirection) -> bool {
    matches!(direction, taffy::FlexDirection::Row | taffy::FlexDirection::RowReverse)
}

/// The pieces of a cell that no cut may be in, by their top and their bottom from the top of the
/// row, in the order of their bottoms.
#[derive(Debug, Clone)]
pub(super) struct CellUnits {
    pub node: NodeId,
    pub units: Vec<(u32, u32)>,
    /// What each piece is, in the same order.
    pub marks: Vec<Mark>,
    /// Whether the cell is one piece that no cut is in (an item of a grid that is not taller than
    /// half a page).
    pub atomic: bool,
    /// Where the box of the cell starts and ends.
    pub top: u32,
    pub bottom: u32,
    /// Whether the piece is all of the box, which is on one page then: the box of another cell goes
    /// on where the row does. (An image is as high as its piece on a page, however high the
    /// container makes it.)
    pub solid: bool,
    /// Whether the piece is taller than a page.
    pub tall: bool,
    /// The layouts of the boxes in an item that the container stretches, without that: the ones
    /// that it is written with if the container is cut.
    pub natural: Option<Rc<HashMap<NodeId, Snap>>>,
}

/// What a page has of the box of an item of a grid or a flex container.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum BoxPart {
    /// The box is on another page.
    Nothing,
    /// All of the box, which has this height.
    Whole(f32),
    /// What is between the cuts.
    Clipped,
}

impl CellUnits {
    /// The number of pieces that are on the pages in front of the cut `offset`.
    fn before(&self, offset: u32) -> usize {
        if self.atomic {
            // (it is where it starts)
            self.units.partition_point(|&(top, bottom)| top < offset || bottom <= offset)
        } else {
            self.units.partition_point(|&(_, bottom)| bottom <= offset)
        }
    }
}

/// What a piece of a cell is: a line of a paragraph (which paragraph, the number of the line and
/// the number of lines, and the `orphans` and `widows` of it), or another piece (`paragraph` 0).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Mark {
    pub paragraph: u32,
    pub index: u32,
    pub count: u32,
    pub orphans: u32,
    pub widows: u32,
    /// The break point that the line ends at (what the calls of footnotes in the line are
    /// placed by).
    pub to_break: u32,
    /// The box that the piece is as a whole (its entity and 1; 0 for a line): the footnote calls
    /// in it are on the fragment that has the piece.
    pub whole: u32,
}

/// Where a row can be cut, for one width.
#[derive(Debug, Clone, Default)]
pub(super) struct RowCuts {
    /// The width and the height of the pages or the columns that it is cut for: what is small compared to
    /// them is not cut.
    page: (f32, f32),
    /// The height of the row.
    pub height: u32,
    pub cells: Vec<CellUnits>,
    /// The offsets that a fragment can end at, in growing order, without the end of the row: the
    /// bottoms of the pieces of the cells.
    pub candidates: Vec<u32>,
    /// Whether the cells are the items of a grid, which are in rows of the grid below each other
    /// and not side by side in one row.
    pub stacked: bool,
    /// The cuts that a forced break (`break-before` and `break-after` of the items and of the boxes
    /// in them) asks for, in growing order: a grid or a flex container does not go on behind them
    /// on the page that they end. In a column there are breaks of the column and of the page, which ends the
    /// column, too: it is the first one of two at the same place.
    pub forced: Vec<Forced>,
    /// Where each cell is in `cells`.
    index: HashMap<NodeId, usize>,
}

/// A forced break in a grid or a flex container.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Forced {
    pub offset: u32,
    pub kind: BreakKind,
    pub level: BreakLevel,
}

/// What a fragment that starts at a cut needs to know of all cells to place one of them
/// ([`RowCuts::start_at`]).
#[derive(Debug, Clone)]
pub(super) struct StartCut {
    offset: u32,
    /// [`RowCuts::start`].
    from: u32,
    /// [`RowCuts::crossing_cells`].
    crossing: Vec<(u32, u32)>,
}

impl RowCuts {
    fn new(page: (f32, f32), height: u32, cells: Vec<CellUnits>, candidates: Vec<u32>, stacked: bool, forced: Vec<Forced>) -> Self {
        let index = cells.iter().enumerate().map(|(index, cell)| (cell.node, index)).collect();
        RowCuts { page, height, cells, candidates, stacked, forced, index }
    }

    fn cell(&self, node: NodeId) -> Option<&CellUnits> {
        self.index.get(&node).map(|&index| &self.cells[index])
    }

    /// The start of a fragment at the cut `offset`. It takes a look at every cell, and is made once
    /// for the page.
    pub fn start_at(&self, offset: u32) -> StartCut {
        StartCut { offset, from: self.start(offset), crossing: self.crossing_cells(offset) }
    }

    /// Whether what is left of the row from a cut on has no forced break in it and is not higher than a page.
    pub fn fits_whole(&self, from: Option<ContainerCut>) -> bool {
        let start = from.map_or(0, ContainerCut::offset);
        self.forced.iter().all(|forced| forced.offset <= start) && dequantize(self.used(start, self.height)) <= self.page.1
    }

    /// How far the pieces that are across the cut `offset` are above it, at most (0: no piece is
    /// across it, and the cut is between the rows of a grid).
    pub fn crossing(&self, offset: u32) -> u32 {
        self.cells
            .iter()
            .filter_map(|cell| cell.units.get(cell.before(offset)).and_then(|&(top, _)| offset.checked_sub(top)))
            .max()
            .unwrap_or(0)
    }

    /// Where the part of the container that starts at the cut `offset` starts. In a grid that is
    /// the top of the first piece behind the cut if no piece is across the cut: the gap between
    /// two rows is not at the top of a page. In all other cases it is the cut.
    pub fn start(&self, offset: u32) -> u32 {
        if !self.stacked || offset == 0 || self.crossing(offset) > 0 {
            return offset;
        }
        self.cells
            .iter()
            .filter_map(|cell| cell.units.get(cell.before(offset)).map(|&(top, _)| top))
            .min()
            .map_or(offset, |top| top.max(offset))
    }

    /// The cells that have a piece across the cut `offset`, as where the cell ends and how far its
    /// content is moved down.
    fn crossing_cells(&self, offset: u32) -> Vec<(u32, u32)> {
        self.cells
            .iter()
            .filter_map(|cell| {
                let &(top, _) = cell.units.get(cell.before(offset))?;
                let end = cell.units.last()?.1;
                (top < offset).then(|| (end, offset - top))
            })
            .collect()
    }

    /// How far a cell is moved down on the fragment that starts at the cut `offset`: its content
    /// (to start at the cut, where a piece is across it), and its box. The cells of a grid that
    /// are below a cell that is moved down are moved down with it, by the most of what the ones
    /// above are. `crossing` is [`RowCuts::crossing_cells`].
    fn shifts(&self, cell: &CellUnits, offset: u32, crossing: &[(u32, u32)]) -> Option<(u32, u32)> {
        let &(top, _) = cell.units.get(cell.before(offset))?;
        if top < offset {
            return Some((offset - top, 0));
        }
        let below = if self.stacked {
            crossing.iter().filter(|&&(end, _)| end <= cell.top).map(|&(_, shift)| shift).max().unwrap_or(0)
        } else {
            0
        };
        Some((0, below))
    }

    /// How far the box of a cell that has no piece across the cut `start` is moved down in a
    /// grid, so that it is below the cells that are moved down to start at the cut.
    pub fn box_shift(&self, node: NodeId, start: &StartCut) -> u32 {
        let Some(cell) = self.cell(node) else {
            return 0;
        };
        self.shifts(cell, start.offset, &start.crossing).map_or(0, |(_, below)| below)
    }

    /// Where the part of a cell that starts at the cut `offset` starts: the top of its first
    /// piece that ends behind the cut. That is above the cut where a line is across it. At the
    /// start of the row it is the top of the row (the padding of the cell is part of it).
    pub fn cell_origin(&self, cell: &CellUnits, offset: u32) -> Option<u32> {
        if offset == 0 {
            return Some(0);
        }
        cell.units.get(cell.before(offset)).map(|&(top, _)| top.min(offset))
    }

    /// The height of the fragment from the cut `start` to the cut `end` (the end of the row is
    /// `height`): the highest of the parts of the cells, each from where it starts to the bottom of
    /// its last piece that ends before the cut. The fragment that ends the row is as high as what
    /// is left of the row, from the part of a cell that starts highest.
    pub fn used(&self, start: u32, end: u32) -> u32 {
        if self.stacked {
            return self.used_stacked(start, end);
        }
        if end >= self.height {
            let highest = self.cells.iter().filter_map(|cell| self.cell_origin(cell, start)).min();
            return self.height.saturating_sub(highest.unwrap_or(start));
        }
        let mut used = 0;
        for cell in &self.cells {
            let Some(origin) = self.cell_origin(cell, start) else {
                continue;
            };
            let last = cell.units.partition_point(|&(_, bottom)| bottom <= end);
            // the pieces that end in (start, end]
            let first = cell.units.partition_point(|&(_, bottom)| bottom <= start);
            if last > first {
                used = used.max(cell.units[last - 1].1.saturating_sub(origin));
            }
        }
        used
    }

    /// [`RowCuts::used`] for a grid: the fragment starts where [`RowCuts::start`] says. A cell that
    /// has a piece across the cut is moved down by how far that is above it, and the others by
    /// the most of that.
    fn used_stacked(&self, start: u32, end: u32) -> u32 {
        let from = self.start(start);
        let crossing = self.crossing_cells(start);
        if end >= self.height {
            let spill = crossing.iter().map(|&(_, shift)| shift).max().unwrap_or(0);
            return (self.height + spill).saturating_sub(from);
        }
        let mut used = 0;
        for cell in &self.cells {
            let Some((content, below)) = self.shifts(cell, start, &crossing) else {
                continue;
            };
            let last = cell.before(end);
            if last > cell.before(start) {
                // (what does not fit a page does not take the room of the others)
                let bottom = if cell.tall { cell.units[last - 1].1.min(end) } else { cell.units[last - 1].1 };
                used = used.max((bottom + content + below).saturating_sub(from));
            }
        }
        // (the padding of the boxes in front of a forced break, and boxes without a piece in them)
        if self.forced.iter().any(|forced| forced.offset == end) { used.max(end.saturating_sub(from)) } else { used }
    }

    /// The part of a cell that is on the fragment from `start` to `end`, as how far the cell is
    /// moved down (to start where the fragment does) and where the part ends, from the top of the
    /// part of the row on the page (`None`: it goes to the end of the row).
    /// Nothing is visible of a piece that was on the page before, which ends at 0.
    pub fn cell_part(&self, node: NodeId, start: &StartCut, end: u32) -> Option<(u32, Option<u32>)> {
        let cell = self.cell(node)?;
        let shift = match self.cell_origin(cell, start.offset) {
            Some(origin) => start.offset.saturating_sub(origin),
            None => 0,
        };
        // (the cells of a grid that are not across the cut are moved down as a box)
        let moved = if self.stacked && shift == 0 { self.box_shift(node, start) } else { shift };
        // (what is on the next page as a whole is not on this one with the lines that would fit)
        let next = cell.units.get(cell.before(end)).filter(|_| self.stacked).map_or(end, |&(top, _)| top.min(end));
        let mut until = (end < self.height).then(|| next.saturating_sub(start.from) + moved);
        if let (true, Some(&(top, bottom))) = (cell.atomic, cell.units.first()) {
            if top >= start.offset && top < end {
                until = None;
            } else if top < start.offset && bottom > start.offset {
                until = Some(0);
            }
        }
        Some((shift, until))
    }

    /// See [`CellUnits::natural`].
    pub fn natural(&self, node: NodeId) -> Option<&HashMap<NodeId, Snap>> {
        self.cell(node)?.natural.as_deref()
    }

    /// What the fragment from the cut `start` to the cut `end` has of the box of an item.
    pub fn box_part(&self, node: NodeId, start: &StartCut, end: u32) -> BoxPart {
        let Some(cell) = self.cell(node).filter(|_| self.stacked) else {
            return BoxPart::Clipped;
        };
        // (an empty box at the end of the container is on the last page)
        let top = cell.top.min(self.height.saturating_sub(1));
        if top >= end {
            BoxPart::Nothing
        } else if !cell.solid {
            BoxPart::Clipped
        } else if top < start.offset {
            BoxPart::Nothing
        } else {
            BoxPart::Whole(cell.units.first().map_or(0.0, |&(top, bottom)| dequantize(bottom - top)))
        }
    }

    /// Whether a piece is on the fragment from the cut `start` to the cut `end`.
    fn has_pieces(&self, start: u32, end: u32) -> bool {
        self.cells.iter().any(|cell| cell.before(end) > cell.before(start))
    }
}

impl RowCuts {
    /// Whether a fragment that ends at the cut `offset` leaves fewer lines of a paragraph of a
    /// cell in front of the cut than its `orphans`, or behind it than its `widows`.
    pub fn violations(&self, offset: u32) -> (bool, bool) {
        let (mut orphans, mut widows) = (false, false);
        for cell in &self.cells {
            let split = cell.units.partition_point(|&(_, bottom)| bottom <= offset);
            if split == 0 || split >= cell.units.len() {
                continue;
            }
            let (before, after) = (cell.marks[split - 1], cell.marks[split]);
            if before.paragraph == 0 || before.paragraph != after.paragraph {
                continue;
            }
            let in_front = before.index + 1;
            orphans |= in_front < before.orphans;
            widows |= before.count.saturating_sub(in_front) < before.widows;
        }
        (orphans, widows)
    }
}

impl UmbruchTree<'_, '_> {
    /// Where the row can be cut, as it is laid out now.
    ///
    /// `page` is the size of the page, or about the one of a column if the row is `in_columns`: a grid is cut
    /// inside of its items only where they are taller than half of it. `contexts` are the ones that the
    /// paragraphs with `inline-block` boxes are laid out with, if they are not the ones that the tree has.
    pub(super) fn row_cuts(
        &mut self,
        row: NodeId,
        page: (f32, f32),
        in_columns: bool,
        contexts: &HashMap<NodeId, ParagraphCopy>,
    ) -> RowCuts {
        // (a break of the page level ends a column as well)
        let levels = if in_columns { &[BreakLevel::Page, BreakLevel::Column][..] } else { &[BreakLevel::Page] };
        let stacked = self
            .computed_values
            .get(self.node(row).entity)
            .is_some_and(|style| matches!(style.box_.display, crate::style::properties::specified::Display::Grid | crate::style::properties::specified::Display::Flex));
        let height = quantize(self.node(row).layout.size.height);
        let mut cells = vec![];
        let mut candidates = vec![];
        for cell in self.nodes.children(row).collect::<Vec<_>>() {
            let (hidden, top) = {
                let node = self.node(cell);
                (
                    node.style.display == taffy::Display::None
                        || node.style.position == taffy::Position::Absolute,
                    node.layout.location.y,
                )
            };
            if hidden {
                continue;
            }
            let mut found: Vec<(f32, f32, Mark)> = vec![];
            let mut natural = None;
            let cell_height = self.node(cell).layout.size.height;
            // (an item of a grid that is not taller than half of the page is not cut, if there is no
            // break in it that is forced)
            let mut inner = vec![];
            if stacked {
                self.collect_breaks(cell, top, levels, &mut inner);
            }
            let atomic = stacked && inner.is_empty() && cell_height * 2.0 <= page.1;
            if atomic {
                found.push((top, top + cell_height, Mark { whole: self.node(cell).entity.id() + 1, ..Mark::default() }));
            } else {
                self.collect_units(cell, top, stacked, contexts, &mut found);
                // The container stretches an item to the height of the ones beside it: there is
                // nothing in the rest of it that a cut could not be in.
                if let [(_, bottom, mark)] = found.as_mut_slice() {
                    if stacked && mark.whole == self.node(cell).entity.id() + 1 {
                        let (height, layouts) = self.natural_layout(cell);
                        // (the absolutely positioned boxes in the item are where that layout has put
                        // them: the container is laid out again for the page)
                        self.node_mut(row).cache.clear();
                        *bottom = top + height;
                        natural = layouts;
                    }
                }
            }
            let mut pieces: Vec<((u32, u32), Mark)> = found
                .into_iter()
                .map(|(top, bottom, mark)| ((quantize(top), quantize(bottom)), mark))
                .filter(|&((top, bottom), _)| bottom > top)
                .collect();
            pieces.sort_by_key(|&((top, bottom), _)| (bottom, top));
            // (a single piece is one that no cut is in)
            let atomic = atomic || (stacked && pieces.len() <= 1);
            if stacked && !atomic {
                // the padding and the border of an item go with its first and its last piece (no
                // cut leaves them on a page of their own); the space that an item that is stretched
                // has below its content does not
                let layout = self.node(cell).layout;
                let (item_top, item_bottom) = (top, top + cell_height);
                if let Some(((first, _), _)) = pieces.first_mut() {
                    // (with the margins in it: the item would go on on the page otherwise)
                    *first = (*first).min(quantize(item_top));
                }
                if let Some(((_, last), _)) = pieces.last_mut() {
                    let edge = layout.padding.bottom + layout.border.bottom;
                    *last = (*last).max(quantize((dequantize(*last) + edge).min(item_bottom)));
                }
            }
            let (units, marks): (Vec<_>, Vec<_>) = pieces.into_iter().unzip();
            candidates.extend(units.iter().map(|&(_, bottom)| bottom).filter(|&bottom| bottom > 0 && bottom < height));
            let (box_top, box_bottom) = (quantize(top), quantize(top + cell_height));
            let solid = atomic
                && units.first().map_or(box_bottom <= box_top, |&(top, bottom)| {
                    top == box_top && (bottom == box_bottom || self.node(cell).content == Content::Replaced)
                });
            let tall = atomic && units.first().is_some_and(|&(top, bottom)| dequantize(bottom - top) > page.1);
            cells.push(CellUnits { node: cell, units, marks, atomic, top: box_top, bottom: box_bottom, solid, tall, natural });
        }
        if stacked {
            // The bottoms that are only different because of the rounding are the same: a line is
            // on the page then that its cut is on.
            let mut bottoms: Vec<u32> = cells.iter().flat_map(|cell| cell.units.iter().map(|&(_, bottom)| bottom)).collect();
            bottoms.sort_unstable();
            bottoms.dedup();
            bottoms.dedup_by(|next, kept| *next - *kept <= 1);
            let snapped = |bottom: u32| bottoms[bottoms.partition_point(|&kept| kept <= bottom) - 1];
            for (top, bottom) in cells.iter_mut().flat_map(|cell| cell.units.iter_mut()) {
                *bottom = snapped(*bottom).max(*top + 1);
            }
            for bottom in &mut candidates {
                *bottom = snapped(*bottom);
            }
            // no cut is inside of an item that is not cut (if it fits a page), and none leaves nothing but the
            // padding of the grid for the next page
            let content_end = cells.iter().flat_map(|cell| cell.units.iter().map(|&(_, bottom)| bottom)).max().unwrap_or(0);
            let atomic: Vec<(u32, u32)> = cells.iter().filter(|cell| cell.atomic && !cell.tall).flat_map(|cell| cell.units.iter().copied()).collect();
            candidates.retain(|&offset| {
                offset < content_end && !atomic.iter().any(|&(top, bottom)| top < offset && offset < bottom)
            });
        }
        candidates.sort_unstable();
        candidates.dedup();
        let mut forced = vec![];
        if stacked {
            let content_end = cells.iter().flat_map(|cell| cell.units.iter().map(|&(_, bottom)| bottom)).max().unwrap_or(0);
            let lines = self.item_lines(row);
            let mut edges = vec![];
            for cell in self.nodes.children(row).collect::<Vec<_>>() {
                if self.is_hidden(cell) {
                    continue;
                }
                let top = self.node(cell).layout.location.y;
                // The break is in front of the line that the item is in, or behind it.
                // https://www.w3.org/TR/css-flexbox-1/#pagination
                let (start, end) = self.margin_box(cell);
                let (start, end) = lines.iter().copied().find(|line| line.0 <= start && end <= line.1).unwrap_or((start, end));
                for &level in levels {
                    let at = [(start, false), (end, true)];
                    let breaks = at.into_iter().filter_map(|(at, after)| Some((quantize(at), self.edge_break(cell, after, level)?)));
                    edges.extend(breaks.map(|(offset, kind)| Forced { offset, kind, level }));
                }
                self.collect_breaks(cell, top, levels, &mut forced);
            }
            // The page in front of the break ends with the boxes that end there, and not with a gap.
            let bottoms: Vec<u32> = cells.iter().map(|cell| cell.bottom).collect();
            for Forced { offset, .. } in &mut edges {
                if let Some(&bottom) = bottoms.iter().filter(|&&bottom| bottom <= *offset && bottom > 0).max() {
                    *offset = bottom;
                }
            }
            forced.append(&mut edges);
            for Forced { offset, .. } in &mut forced {
                let near = cells.iter().flat_map(|cell| cell.units.iter().map(|&(_, bottom)| bottom));
                if let Some(bottom) = near.filter(|&bottom| bottom.abs_diff(*offset) <= 1).min() {
                    *offset = bottom;
                }
            }
            // (no break at the start or behind the last piece: nothing is on the page there)
            let items = self.nodes.children(row).filter(|&item| !self.is_hidden(item));
            let content_start = items.map(|item| quantize(self.margin_box(item).0)).min().unwrap_or(0);
            forced.retain(|forced| forced.offset > content_start && forced.offset < content_end);
            forced.sort_by_key(|forced| (forced.offset, forced.level == BreakLevel::Column, forced.kind == BreakKind::Forced));
            forced.dedup_by_key(|forced| (forced.offset, forced.level));
        }
        RowCuts::new(page, height, cells, candidates, stacked, forced)
    }

    /// The top and the bottom of the margin box of an item.
    fn margin_box(&self, id: NodeId) -> (f32, f32) {
        let layout = &self.node(id).layout;
        (layout.location.y - layout.margin.top, layout.location.y + layout.size.height + layout.margin.bottom)
    }

    /// The top and the bottom of the lines of a flex container whose lines are rows. (Nothing for
    /// the others: an item of a column is on its own, and one of a grid is in the row it starts in.)
    fn item_lines(&self, container: NodeId) -> Vec<(f32, f32)> {
        let style = &self.node(container).style;
        if style.display != taffy::Display::Flex || !is_row(style.flex_direction) {
            return vec![];
        }
        let items = self.nodes.children(container).filter(|&id| !self.is_hidden(id));
        let mut boxes: Vec<(f32, f32)> = items.map(|id| self.margin_box(id)).collect();
        boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut lines: Vec<(f32, f32)> = vec![];
        for (top, bottom) in boxes {
            match lines.last_mut() {
                // (the highest item of a line is as high as the line)
                Some(line) if top < line.1 - 0.01 || top <= line.0 => line.1 = line.1.max(bottom),
                _ => lines.push((top, bottom)),
            }
        }
        lines
    }

    /// Lays out an item that is one piece as if its container did not stretch it: the height that it has
    /// then, and the layouts of the boxes in it if it is less high (what is in the middle of the item
    /// is at another place then). The layout in the tree stays as it is.
    fn natural_layout(&mut self, id: NodeId) -> (f32, Option<Rc<HashMap<NodeId, Snap>>>) {
        let node = self.node(id);
        let size = node.layout.size;
        if !node.style.size.height.is_auto() || node.orthogonal || node.flow.is_vertical() {
            return (size.height, None);
        }
        let mut nodes = vec![];
        let mut stack = vec![id];
        while let Some(id) = stack.pop() {
            let node = self.node(id);
            if node.columns.is_some() {
                // (the columns have layouts of their own)
                return (size.height, None);
            }
            nodes.push(id);
            stack.extend(self.nodes.children(id).filter(|&child| self.node(child).style.position != taffy::Position::Absolute));
            stack.extend(node.atoms.iter().copied());
            stack.extend(node.table.iter().flat_map(|table| table.boxes.iter().copied()));
        }
        let snaps = |tree: &Self| -> HashMap<NodeId, Snap> { nodes.iter().map(|&id| (id, Snap::of(tree.node(id)))).collect() };
        let before = snaps(self);
        let inputs = LayoutInput {
            known_dimensions: Size { width: Some(size.width), height: None },
            known_dimensions_are_definite: Size { width: true, height: true },
            parent_size: Size { width: Some(size.width), height: None },
            available_space: Size { width: AvailableSpace::Definite(size.width), height: AvailableSpace::MaxContent },
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Both,
            run_mode: RunMode::PerformLayout,
            vertical_margins_are_collapsible: Line::FALSE,
        };
        let height = self.compute_child_layout(id, inputs).size.height;
        let mut natural = snaps(self);
        for (id, snap) in before {
            if id == nodes[0] {
                // (the box itself is as high as its container makes it)
                natural.insert(id, snap.clone());
            }
            let node = self.node_mut(id);
            (node.layout, node.measured, node.content_shift, node.shape) = (snap.layout, snap.measured, snap.content_shift, snap.shape);
            if let Some(table) = &mut node.table {
                table.rows_box = snap.rows_box;
            }
            // (what Taffy has kept is not what the tree has now)
            node.cache.clear();
        }
        if height >= size.height - 0.01 { (size.height, None) } else { (height, Some(Rc::new(natural))) }
    }

    fn is_hidden(&self, id: NodeId) -> bool {
        let node = self.node(id);
        node.style.display == taffy::Display::None || node.style.position == taffy::Position::Absolute
    }

    /// The boxes in a box that can be split between: its children if it is a block container
    /// (not a table, a flex or a grid container or one with columns, which are one piece).
    fn flow_children(&self, id: NodeId) -> Vec<NodeId> {
        let node = self.node(id);
        let splits = node.content == Content::Blocks
            && node.columns.is_none()
            && !node.orthogonal
            && !matches!(node.style.display, taffy::Display::Flex | taffy::Display::Grid)
            && self.computed_values.get(node.entity).is_none_or(|style| {
                !matches!(
                    style.box_.display,
                    Display::TableRow | Display::TableCell | Display::TableCaption | Display::TableRowGroup
                )
            });
        if !splits {
            return vec![];
        }
        self.nodes.children(id).filter(|&child| !self.is_hidden(child)).collect()
    }

    /// The forced break of the level that a box has in front of it (or behind it, with `after`): the value of
    /// the box, or else of its first (last) child, and so on down, as it is propagated.
    /// https://www.w3.org/TR/css-break-3/#break-propagation
    fn edge_break(&self, mut id: NodeId, after: bool, level: BreakLevel) -> Option<BreakKind> {
        let mut found: Option<BreakKind> = None;
        loop {
            if let Some(style) = self.computed_values.get(self.node(id).entity) {
                let value = if after { style.page.break_after } else { style.page.break_before };
                let kind = match value {
                    value if level == BreakLevel::Column => value.forces_column().then_some(BreakKind::Forced),
                    Break::Left => Some(BreakKind::ForcedLeft),
                    Break::Right | Break::Recto => Some(BreakKind::ForcedRight),
                    Break::Verso => Some(BreakKind::ForcedLeft),
                    value if value.forces_page() => Some(BreakKind::Forced),
                    _ => None,
                };
                // (a value for a side wins over `page`)
                found = match (found, kind) {
                    (Some(BreakKind::Forced) | None, kind) => kind.or(found),
                    (found, _) => found,
                };
            }
            let kids = self.flow_children(id);
            match if after { kids.last() } else { kids.first() } {
                Some(&kid) => id = kid,
                None => return found,
            }
        }
    }

    /// The cuts that forced breaks between the boxes in a box ask for: behind the box in front of
    /// the break. `top` is where the border box of the box is, from the top of the container.
    fn collect_breaks(&self, id: NodeId, top: f32, levels: &[BreakLevel], out: &mut Vec<Forced>) {
        let origin = top + self.node(id).content_shift;
        let mut previous: Option<(NodeId, f32)> = None;
        for child in self.flow_children(id) {
            let child_top = origin + self.node(child).layout.location.y;
            if let Some((before, before_top)) = previous {
                for &level in levels {
                    let kinds = [self.edge_break(before, true, level), self.edge_break(child, false, level)];
                    let kind = kinds.iter().flatten().find(|&&kind| kind != BreakKind::Forced).or(kinds.iter().flatten().next());
                    if let Some(&kind) = kind {
                        out.push(Forced { offset: quantize(before_top + self.node(before).layout.size.height), kind, level });
                    }
                }
            }
            self.collect_breaks(child, child_top, levels, out);
            previous = Some((child, child_top));
        }
    }

    /// The pieces of the content of a box that no cut may be in, by their top and their bottom
    /// from the top of the row: the lines of the paragraphs, and the boxes that are not split.
    /// `top` is where the border box of the box is. With `edges` the edges of the boxes in it, and the
    /// margins at them, go with their first and last piece: a box starts on the page of its first line.
    fn collect_units(
        &mut self,
        id: NodeId,
        top: f32,
        edges: bool,
        contexts: &HashMap<NodeId, ParagraphCopy>,
        units: &mut Vec<(f32, f32, Mark)>,
    ) {
        let (layout, content, entity, shift, whole, hidden) = {
            let node = self.node(id);
            let whole = node.columns.is_some()
                || node.orthogonal
                || node.flow.is_vertical()
                || !node.style.size.height.is_auto()
                || matches!(node.style.display, taffy::Display::Flex | taffy::Display::Grid);
            let hidden = node.style.display == taffy::Display::None
                || node.style.position == taffy::Position::Absolute;
            (node.layout, node.content, node.entity, node.content_shift, whole, hidden)
        };
        if hidden {
            return;
        }
        let bottom = top + layout.size.height;
        match content {
            Content::Replaced | Content::Table => units.push((top, bottom, Mark { whole: entity.id() + 1, ..Mark::default() })),
            _ if whole => units.push((top, bottom, Mark { whole: entity.id() + 1, ..Mark::default() })),
            Content::Inline => {
                let (line_width, indent) = super::service::paragraph_width(self, id);
                let heights: Vec<(f32, u32)> = {
                    let tree = &mut *self;
                    let sized = contexts.get(&id);
                    // (the cache of the tree does not know which boxes the context was sized for)
                    let mut own_cache = Default::default();
                    let cache = if sized.is_some() { &mut own_cache } else { &mut tree.lines };
                    let context = sized.map(ParagraphCopy::view).or_else(|| Some(tree.inline_ctxs.get(entity)?.view(tree.break_points)));
                    match context {
                        Some(context) => lines_from(
                            cache,
                            context,
                            entity.id(),
                            None,
                            crate::style::properties::computed::PixelLength(line_width),
                            crate::style::properties::computed::PixelLength(indent),
                            tree.text_runs,
                            tree.intrinsic_sizes,
                            tree.aligns,
                        )
                        .iter()
                        .map(|line| (line.height.to_px(), line.to_break as u32))
                        .collect(),
                        None => vec![],
                    }
                };
                let (orphans, widows) = self
                    .computed_values
                    .get(entity)
                    .map_or((2, 2), |style| (style.page.orphans as u32, style.page.widows as u32));
                let count = heights.len() as u32;
                let mut y = top + layout.border.top + layout.padding.top + shift;
                for (index, (height, to_break)) in heights.into_iter().enumerate() {
                    let mark = Mark { paragraph: entity.id() + 1, index: index as u32, count, orphans, widows, to_break, whole: 0 };
                    units.push((y, y + height, mark));
                    y += height;
                }
            }
            Content::Blocks => {
                // (the place of a child is from the border box of its parent: the padding and the
                // border are in it)
                let origin = top + shift;
                for child in self.nodes.children(id).collect::<Vec<_>>() {
                    let child_top = origin + self.node(child).layout.location.y;
                    let before = units.len();
                    self.collect_units(child, child_top, edges, contexts, units);
                    if edges {
                        let node = self.node(child);
                        let bottom = child_top + node.layout.size.height;
                        let has_min_height = !super::window::no_height(&node.style);
                        if let Some(first) = units.get_mut(before) {
                            first.0 = first.0.min(child_top);
                        }
                        if let Some(last) = units[before..].last_mut().filter(|_| !has_min_height) {
                            last.1 = last.1.max(bottom);
                        }
                    }
                }
            }
        }
    }
}

/// The fragments that a row can have when it starts at `from` and `available` is what is left
/// of the page, in the order of growing content: the row cut at every place that fits, or else
/// at the first one, and the rest of it if that fits. A row that is not taller than a page is
/// not cut: it is the one fragment that is the row (and, where it does not fit, it is a page
/// break in front of the row that the page takes instead). The last page has all that is left of it.
pub(super) fn row_fragments(cuts: &RowCuts, from: Option<ContainerCut>, room: Room) -> Vec<Fragment> {
    let available = room.available;
    let start = from.map_or(0, ContainerCut::offset);
    // the cut that a forced break asks for next: the fragments end there at the latest
    // (a break of the page does nothing in columns that are not split over pages)
    let forced = cuts.forced.iter().find(|forced| forced.offset > start && (forced.level == BreakLevel::Column || room.page_breaks)).copied();
    let fragment = |end: Option<u32>| {
        let (orphan_violation, widow_violation) = end.map_or((false, false), |offset| cuts.violations(offset));
        let (end_kind, end_level) = match (end, forced) {
            (Some(end), Some(Forced { offset, kind, level })) if end == offset => (kind, level),
            _ => (BreakKind::Allowed, BreakLevel::Column),
        };
        Fragment {
            end: end.map(ContainerCut::at_offset),
            used: f64::from(dequantize(cuts.used(start, end.unwrap_or(cuts.height)))),
            end_kind,
            end_level,
            floats_left: false,
            orphan_violation: orphan_violation && !end_kind.is_forced(),
            widow_violation: widow_violation && !end_kind.is_forced(),
            avoid_violation: false,
        }
    };
    let whole = fragment(None);
    // (the container does not go on behind a forced break)
    let has_forced = forced.is_some();
    // A row that is at most half as high as the page, and as wide, is kept whole; the others can
    // be split where the page ends (CSS Tables 3, 6.1: they are "freely fragmentable").
    let (width, height) = cuts.page;
    // (a grid is cut between its rows whatever its height is: a grid that has no place to be cut
    // in has no candidates)
    let kept_whole = !cuts.stacked && dequantize(cuts.height) * 2.0 <= height.min(width);
    if room.last || (from.is_none() && kept_whole && !has_forced) {
        return vec![whole];
    }
    let windowed: Vec<u32>;
    let mut candidates: &[u32] = &cuts.candidates;
    if cuts.stacked {
        // A fragment is at least as high as what it ends at is below where it starts, so the
        // ends that fit are the ones up to there; of these the last are the ones that fill the
        // page best, and the first one is the least that can be placed.
        const WINDOW: usize = 32;
        let from = cuts.start(start);
        let limit = from.saturating_add((available.max(0.0) * f64::from(QUANT)).ceil() as u32).saturating_add(1);
        let low = candidates.partition_point(|&offset| offset <= start);
        let high = candidates.partition_point(|&offset| offset <= limit).max(low);
        let mut chosen: Vec<u32> = candidates.get(low).copied().into_iter().collect();
        chosen.extend_from_slice(&candidates[high.saturating_sub(WINDOW).max(low)..high]);
        chosen.dedup();
        windowed = chosen;
        candidates = &windowed;
    }
    let mut ends: Vec<u32> = candidates
        .iter()
        .copied()
        // (nothing would be on the page between the last piece in front of a forced break and the break)
        .filter(|&offset| offset > start && forced.is_none_or(|forced| offset < forced.offset && (!cuts.stacked || cuts.has_pieces(offset, forced.offset))))
        .collect();
    ends.extend(forced.map(|forced| forced.offset));
    let mut found: Vec<Fragment> = ends.into_iter().map(|offset| fragment(Some(offset))).collect();
    if !has_forced {
        found.push(whole);
    }
    // the content grows with the end of the fragment (the fragments that end where a piece does,
    // and what a cell goes on with from the cut, can be a little less than the one before)
    found.sort_by(|left, right| left.used.total_cmp(&right.used));
    let fitting = found.iter().take_while(|fragment| fragment.used <= available + 1.0e-3).count();
    if fitting == 0 {
        found.truncate(1);
        return found;
    }
    // (a few of the largest are enough: the pages choose among the ends that fill the page best)
    const MOST: usize = 12;
    let first = fitting.saturating_sub(MOST);
    found[first..fitting].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(index: usize, units: &[(f32, f32)]) -> CellUnits {
        CellUnits {
            node: NodeId::from(index),
            units: units.iter().map(|&(top, bottom)| (quantize(top), quantize(bottom))).collect(),
            marks: vec![Mark::default(); units.len()],
            atomic: false,
            top: units.first().map_or(0, |&(top, _)| quantize(top)),
            bottom: units.last().map_or(0, |&(_, bottom)| quantize(bottom)),
            solid: false,
            tall: false,
            natural: None,
        }
    }

    /// Two cells that have a line of 10 and of 17 pixels.
    fn two_cells(page: (f32, f32)) -> RowCuts {
        let tens: Vec<(f32, f32)> = (0..30).map(|line| (line as f32 * 10.0, (line + 1) as f32 * 10.0)).collect();
        let seventeens: Vec<(f32, f32)> = (0..17).map(|line| (line as f32 * 17.0, (line + 1) as f32 * 17.0)).collect();
        let cells = vec![cell(1, &tens), cell(2, &seventeens)];
        let mut candidates: Vec<u32> = cells
            .iter()
            .flat_map(|cell| cell.units.iter().map(|&(_, bottom)| bottom))
            .filter(|&bottom| bottom < quantize(300.0))
            .collect();
        candidates.sort_unstable();
        candidates.dedup();
        RowCuts::new(page, quantize(300.0), cells, candidates, false, vec![])
    }

    #[test]
    fn a_row_of_up_to_half_a_page_is_one_fragment() {
        // 300 pixels on a page of 600: kept whole, even where it does not fit what is left
        let fragments = row_fragments(&two_cells((700.0, 600.0)), None, Room::page(30.0));
        assert_eq!(fragments.len(), 1);
        assert_eq!(fragments[0].end, None);
        assert_eq!(fragments[0].used, 300.0);
    }

    #[test]
    fn a_row_of_more_than_half_a_page_can_be_split_where_the_page_ends() {
        // 300 pixels on a page of 400 (which it fits): freely fragmentable (CSS Tables 3, 6.1)
        let fragments = row_fragments(&two_cells((700.0, 400.0)), None, Room::page(150.0));
        assert!(fragments.len() >= 2);
        assert!(fragments.iter().all(|fragment| fragment.used <= 150.0 && fragment.end.is_some()));
    }

    #[test]
    fn a_cut_inside_a_paragraph_that_leaves_one_line_is_a_violation() {
        let mark = |index| Mark { paragraph: 7, index, count: 5, orphans: 2, widows: 2, ..Mark::default() };
        let cell = CellUnits {
            node: NodeId::from(1usize),
            units: (0..5).map(|line| (quantize(line as f32 * 10.0), quantize((line + 1) as f32 * 10.0))).collect(),
            marks: (0..5).map(mark).collect(),
            atomic: false,
            top: 0,
            bottom: quantize(50.0),
            solid: false,
            tall: false,
            natural: None,
        };
        let row = RowCuts::new((700.0, 600.0), quantize(50.0), vec![cell], vec![], false, vec![]);
        // after the first line: an orphan; after the fourth: a widow; after the second: neither
        assert_eq!(row.violations(quantize(10.0)), (true, false));
        assert_eq!(row.violations(quantize(20.0)), (false, false));
        assert_eq!(row.violations(quantize(40.0)), (false, true));
    }

    #[test]
    fn a_line_across_a_cut_goes_on_the_next_fragment_at_its_top() {
        let row = two_cells((400.0, 140.0));
        // cut at 100: the lines of the first cell end there; the second cell has a line from 85
        // to 102 across it, which is on the next fragment
        let cut = quantize(100.0);
        let second = &row.cells[1];
        assert_eq!(row.cell_origin(second, cut), Some(quantize(85.0)));
        assert_eq!(row.cell_part(NodeId::from(2usize), &row.start_at(0), cut), Some((0, Some(cut))));
        // the second cell is moved down by 15 to start at the cut, and it has 100 - 0 + 15 of room
        let (shift, until) = row.cell_part(NodeId::from(2usize), &row.start_at(cut), quantize(200.0)).unwrap();
        assert_eq!(dequantize(shift), 15.0);
        assert_eq!(until.map(dequantize), Some(115.0));
        // the fragment is as high as the cell that needs most: the lines of the second cell that
        // end in (100, 200] are the ones that end at 119, 136, 153, 170 and 187, from 85
        assert_eq!(dequantize(row.used(cut, quantize(200.0))), 187.0 - 85.0);
        // the first fragment has what ends before the cut, from the top
        assert_eq!(dequantize(row.used(0, cut)), 100.0);
    }

    #[test]
    fn the_items_of_a_grid_below_a_line_across_the_cut_are_moved_down() {
        // two items side by side, the first with lines of 10 and the second with lines of 17, and
        // one below each of them; the cut at 40 is across the third line of the second item
        let lines = |count: usize, height: f32| -> Vec<(f32, f32)> {
            (0..count).map(|line| (line as f32 * height, (line + 1) as f32 * height)).collect()
        };
        let cells = vec![cell(1, &lines(6, 10.0)), cell(2, &lines(3, 17.0)), cell(3, &[(60.0, 90.0)]), cell(4, &[(60.0, 80.0)])];
        let grid = RowCuts::new((700.0, 600.0), quantize(90.0), cells, vec![quantize(40.0)], true, vec![]);
        let start = grid.start_at(quantize(40.0));
        let shift = |node: usize| dequantize(grid.box_shift(NodeId::from(node), &start));
        // (the lines of the second item start at the cut, 6 pixels further down; its box is where it was)
        assert_eq!(grid.cell_part(NodeId::from(2usize), &start, grid.height), Some((quantize(6.0), None)));
        assert_eq!([shift(1), shift(2), shift(3), shift(4)], [0.0, 0.0, 6.0, 6.0]);
        // a box that is not an item of the grid is not moved
        assert_eq!(shift(5), 0.0);
        assert_eq!(grid.cell_part(NodeId::from(5usize), &start, grid.height), None);
        // nothing is across the start of the grid
        let start = grid.start_at(0);
        assert_eq!(grid.box_shift(NodeId::from(3usize), &start), 0);
    }

    #[test]
    fn every_piece_is_on_one_fragment() {
        let row = two_cells((400.0, 140.0));
        let cuts = [0, quantize(100.0), quantize(200.0), row.height];
        for cell in &row.cells {
            for &(_, bottom) in &cell.units {
                let on: Vec<_> = cuts
                    .windows(2)
                    .filter(|pair| bottom > pair[0] && bottom <= pair[1])
                    .collect();
                assert_eq!(on.len(), 1, "piece ending at {bottom}");
            }
        }
    }

    #[test]
    fn a_tall_row_is_cut_where_it_fits() {
        let row = two_cells((400.0, 140.0));
        let fragments = row_fragments(&row, None, Room::page(120.0));
        assert!(fragments.len() >= 2);
        assert!(fragments.iter().all(|fragment| fragment.used <= 120.0));
        assert!(fragments.iter().all(|fragment| fragment.end.is_some()));
    }

    #[test]
    fn the_last_fragment_ends_the_row() {
        let row = two_cells((400.0, 140.0));
        let last = row_fragments(&row, Some(ContainerCut::at_offset(quantize(290.0))), Room::page(140.0));
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].end, None);
        // (the second cell has a line from 272 to 289 across the cut at 290... no: it ends at 289)
        assert!(last[0].used > 0.0 && last[0].used <= 20.0, "{}", last[0].used);
    }

    #[test]
    fn nothing_that_fits_is_the_least_that_can_be_placed() {
        let cells = vec![cell(1, &[(0.0, 200.0)])];
        let row = RowCuts::new((400.0, 140.0), quantize(300.0), cells, vec![quantize(200.0)], false, vec![]);
        let fragments = row_fragments(&row, None, Room::page(100.0));
        assert_eq!(fragments.len(), 1);
        assert_eq!(fragments[0].used, 200.0);
    }
}
