//! Tables, laid out as CSS grids.
//!
//! Taffy has no table layout. A table is turned into a grid instead:
//!
//! * the cells become the grid items, each placed at the row and column it has in the table
//!   (with its `colspan` and `rowspan`);
//! * there is one track per row and column; the `width` of the cells and of the `<col>` elements
//!   that cover a column becomes its size, and the `height` of the rows and cells the size of
//!   their row;
//! * `border-spacing` becomes the gap between the tracks, and an empty track at each edge puts
//!   the spacing between the outermost cells and the border of the table as well.
//!
//! The captions are not in the grid. The node of a table is the box around its captions and its
//! rows: the grid is laid out first, and the captions are blocks above it and below it that are as
//! wide as it is (see [`UmbruchTree::compute_table_layout`]). The border, the padding and the
//! background of the table are the ones of the box around the rows ([`RowsBox`]).
//!
//! Rows and row groups are no Taffy nodes. After the grid is laid out, they get the boxes of the
//! tracks they span (see [`UmbruchTree::place_table_parts`]), and the cells are moved to be
//! relative to the row they are in, so the rest of the layout sees an ordinary box tree.
//!
//! `vertical-align` in cells puts their contents at the top, in the middle or at the bottom (see
//! [`UmbruchTree::align_cell_content`]); `baseline` counts as `top`, the baselines of the cells
//! in a row are not aligned. Grid tracks share extra width equally
//! instead of in proportion to their contents. `border-collapse: collapse` is resolved in
//! [`super::collapse`].
//!
//! https://www.w3.org/TR/CSS22/tables.html

use taffy::{LayoutPartialTree, MaybeMath, MaybeResolve, ResolveOrZero, compute_block_layout, compute_grid_layout};
use taffy::geometry::{Line, Point, Size};
use taffy::style::{
    AvailableSpace, Dimension, GridTemplateComponent, LengthPercentageAuto, MaxTrackSizingFunction,
    MinTrackSizingFunction,
};
use taffy::style_helpers::{auto, length, line, minmax, span};
use taffy::tree::Layout;
use taffy::tree::{LayoutInput, LayoutOutput, NodeId, RequestedAxis, RunMode, SizingMode};

use crate::layout::absolute::shrink_to_fit;
use crate::PixelLength;
use crate::style::properties::computed::{GenericSize, LengthPercentage};
use crate::style::properties::specified::{CaptionSide, Display, Overflow};

use rustc_hash::FxHashMap as HashMap;

use super::collapse::{JunctionRow, Part, Placement};
use super::tree::{Content, Node, UmbruchTree, calc};
use super::window::{Window, Windowed};

/// How the boxes of a table are arranged in its grid.
#[derive(Debug, Default)]
pub(super) struct TableStructure {
    /// The in-flow children of the table in document order: captions, row groups, rows and
    /// cells that are not in a row. The out-of-flow children are among the children of the node.
    pub boxes: Vec<NodeId>,
    /// The captions above the rows and the ones below them (`caption-side`). They are the first
    /// children of the node, and Taffy does not see them when it lays out the grid of the cells.
    captions_above: Vec<NodeId>,
    captions_below: Vec<NodeId>,
    /// What Taffy is shown of the children.
    shown: Shown,
    /// The height that the table asks for, without its captions (CSS 2.2, 17.4 and 17.5.3).
    rows_height: Option<Dimension>,
    /// The preferred ratio belongs to the table, independent of its captions.
    rows_ratio: Option<f32>,
    /// A maximum limits the requested height, not how much room the rows need.
    max_rows_height: Option<LengthPercentageAuto>,
    /// The original basis and minimum of an item in a flex column, before adding
    /// its captions and measuring the rows at the available width.
    column_basis: Option<Dimension>,
    column_min: Option<LengthPercentageAuto>,
    /// The content size of the flex container along the main axis, if definite.
    flex_main_size: Option<f32>,
    /// The height that percentages were of when the table was last laid out with everything around it, and not for a page.
    whole_basis: Option<f32>,
    /// Where the box around the rows is in the layout of the table.
    pub rows_box: RowsBox,
    /// The items of the flow that the box around the rows is made of, without the ones of the captions.
    pub rows_items: std::ops::Range<u32>,
    /// The flow that they are in ([`Span::scope`](super::window::Span::scope)).
    pub scope: Option<NodeId>,
    /// Whether there is an empty track in front of the first row.
    leading_row_track: bool,
    /// The number of table rows and columns (without the empty tracks at the edges).
    rows: usize,
    columns: usize,
    /// Row groups and rows with the table rows they span (`start..end`), in the order they
    /// have to be placed: a group before its rows.
    parts: Vec<TablePart>,
    /// The cells with the box they are placed relative to (their row, their row group, or the
    /// table).
    cells: Vec<(NodeId, Option<NodeId>)>,
    /// Where the cells are in the grid, in the order of their rows. Only for a table with collapsing borders: it
    /// says which cells are at a page break.
    collapsed_cells: Vec<Placement>,
    /// The generated cells whose percentage height basis follows the table.
    anonymous_cells: Vec<NodeId>,
    /// For every table row, whether a cell spans the row and the one after it: a page break
    /// between the two rows would cut the cell.
    blocked_after: Vec<bool>,
    /// How many rows the cells span that are in more than one.
    spans: HashMap<NodeId, usize>,
    /// Whether there are cells that are in no row box, so that the table cannot be split between
    /// the boxes of its rows.
    loose_cells: bool,
    /// The percentage (as taffy takes it) that the cells and `<col>` elements give each column.
    column_percents: Vec<Option<f32>>,
    /// The fixed width that the cells and `<col>` elements give each column.
    column_lengths: Vec<Option<f32>>,
    /// The cells that are in one column only, for each column.
    column_cells: Vec<Vec<NodeId>>,
    /// The widths of the columns for `table-layout: fixed`: from the `<col>` element of the
    /// column, or else from the cell of the first row. A length is of the whole column; a cell
    /// that spans columns gives each of them its part.
    fixed_lengths: Vec<Option<f32>>,
    fixed_percents: Vec<Option<f32>>,
    /// The tracks of the columns before the table has a width. A layout replaces the ones in the style by the used
    /// widths, which have to be gone when the table is measured again.
    column_tracks: Vec<GridTemplateComponent<String>>,
}

/// The box around the rows of a table, which has its border, its padding and its background: the captions
/// are outside of it (the "table grid box" in the "table wrapper box" of CSS Tables 3, 2.1.1).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct RowsBox {
    /// The top and the bottom of it in the layout of the table, which starts and ends with the captions.
    pub top: f32,
    pub bottom: f32,
    /// The height of the whole table.
    pub full: f32,
}

/// The children of a table that Taffy is shown: a table is laid out as the grid of its cells, and
/// as the block container of its captions around it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Shown {
    #[default]
    Cells,
    Captions(CaptionSide),
}

/// A box of a table that a page break can come in front of or behind: a row group or a row.
#[derive(Debug, Clone)]
pub(super) struct TableKid {
    pub node: NodeId,
    /// The table rows of the box.
    pub rows: std::ops::Range<usize>,
    /// The rows of a row group.
    pub kids: Vec<TableKid>,
}

#[derive(Debug)]
struct TablePart {
    node: NodeId,
    /// The row group a row is in.
    parent: Option<NodeId>,
    start: usize,
    end: usize,
}

/// A row of the table: a row box or an anonymous row around cells that are not in a row.
#[derive(Debug)]
struct Row {
    node: Option<NodeId>,
    cells: Vec<NodeId>,
}

/// A row group: a row group box or an anonymous group around rows outside of row groups.
#[derive(Debug)]
struct Group {
    node: Option<NodeId>,
    rows: Vec<Row>,
}

/// The grid tracks of a laid out grid container, relative to its border box.
#[derive(Debug, Clone, Default)]
pub(super) struct GridTracks {
    pub rows: Vec<Line<f32>>,
    pub columns: Vec<Line<f32>>,
}

/// The cells of the table that occupy a slot of the grid.
#[derive(Default)]
struct Slots(Vec<Vec<bool>>);

impl Slots {
    fn is_taken(&self, row: usize, column: usize) -> bool {
        self.0
            .get(row)
            .and_then(|r| r.get(column))
            .copied()
            .unwrap_or(false)
    }

    fn take(&mut self, row: usize, column: usize) {
        if self.0.len() <= row {
            self.0.resize_with(row + 1, Vec::new);
        }
        let r = &mut self.0[row];
        if r.len() <= column {
            r.resize(column + 1, false);
        }
        r[column] = true;
    }
}

impl Node {
    pub(super) fn table_height(&self) -> Option<Dimension> {
        self.table.as_ref()?.rows_height
    }

    /// A table with a height is measured like one with `height: auto`, but is
    /// not stretched to the height of its grid area or flex line.
    pub(super) fn table_item(&mut self, column: bool, align: taffy::AlignItems) {
        use taffy::AlignItemsKeyword::{Normal, Stretch};
        let Some(table) = self.table.as_mut() else { return };
        let style = &mut self.style;
        if style.position == taffy::Position::Absolute {
            return;
        }
        if column {
            // A basis other than auto takes precedence, including content and
            // the intrinsic sizing keywords. Keep the unmodified basis for each pass.
            table.column_basis = Some(style.flex_basis);
        } else if table.rows_height.is_some() && matches!(style.align_self.unwrap_or(align).keyword, Normal | Stretch) {
            style.align_self = Some(taffy::AlignItems::FLEX_START);
        }
    }

    /// Gives the columns of a table that the layout has just found to the style of the window, which
    /// is a copy of the style from before the layout ([`super::window`]).
    fn show_columns(&mut self) {
        if let Some(style) = &mut self.window_style {
            style.grid_template_columns.clone_from(&self.style.grid_template_columns);
        }
    }
}

impl TableStructure {
    fn requested_height(&self) -> Option<Dimension> {
        self.column_basis.filter(|basis| !basis.is_auto()).or(self.rows_height)
    }

    pub(super) fn captions(&self, side: CaptionSide) -> &[NodeId] {
        match side {
            CaptionSide::Top => &self.captions_above,
            CaptionSide::Bottom => &self.captions_below,
        }
    }

    fn has_captions(&self) -> bool {
        !self.captions_above.is_empty() || !self.captions_below.is_empty()
    }

    /// Whether the box around the rows starts in a window that has a part of the table, and whether it ends
    /// there: there may be a break between it and a caption.
    pub(super) fn starts_in(&self, window: &Window) -> bool {
        self.scope == window.scope && (window.start..window.end).contains(&self.rows_items.start)
    }

    pub(super) fn ends_in(&self, window: &Window) -> bool {
        self.scope == window.scope && window.start < self.rows_items.end && self.rows_items.end <= window.end
    }

    /// Whether a window has a part of the box around the rows.
    pub(super) fn has_rows_in(&self, window: &Window) -> bool {
        self.scope == window.scope && window.start < self.rows_items.end && self.rows_items.start < window.end
    }

    pub(super) fn is_caption(&self, id: NodeId) -> bool {
        self.captions_above.contains(&id) || self.captions_below.contains(&id)
    }

    /// The captions that Taffy is shown, if it is not shown the cells.
    pub(super) fn shown_captions(&self) -> Option<&[NodeId]> {
        match self.shown {
            Shown::Cells => None,
            Shown::Captions(side) => Some(self.captions(side)),
        }
    }

    /// The number of the children of the node in front of the ones that are in the grid.
    pub(super) fn hidden_captions(&self) -> usize {
        self.captions_above.len() + self.captions_below.len()
    }

    /// The cells of a table with collapsing borders and the number of its columns, or `None` if the borders do not
    /// collapse.
    pub(super) fn collapsed(&self) -> Option<(&[Placement], usize)> {
        (!self.collapsed_cells.is_empty()).then_some((&self.collapsed_cells, self.columns))
    }

    /// A row of the table as the row above a [`Junction`](super::collapse::Junction), or as the one below it.
    pub(super) fn junction_row(&self, row: NodeId, above: bool) -> Option<JunctionRow> {
        let part = |id: NodeId| self.parts.iter().find(|part| part.node == id);
        let row = part(row)?;
        let group = row.parent.and_then(part).filter(|group| if above { group.end == row.end } else { group.start == row.start });
        let mut start = row.start;
        while above && start > 0 && self.blocked_after[start - 1] {
            start -= 1;
        }
        Some(JunctionRow { node: row.node, start, end: row.end, group: group.map(|group| group.node) })
    }
}

impl UmbruchTree<'_, '_> {
    /// The row group of a table that is repeated at the top of every page that goes on inside of
    /// the table: the first `table-header-group`, which is laid out first in the table.
    pub(super) fn repeated_header(&self, table: NodeId) -> Option<NodeId> {
        self.repeated_group(self.row_kids(table).next()?, Display::TableHeaderGroup)
    }

    /// The row group of a table that is repeated behind the last row of every page that ends
    /// inside of the table: the first `table-footer-group`, which is laid out last in the table.
    pub(super) fn repeated_footer(&self, table: NodeId) -> Option<NodeId> {
        self.repeated_group(self.row_kids(table).next_back()?, Display::TableFooterGroup)
    }

    fn repeated_group(&self, id: NodeId, display: Display) -> Option<NodeId> {
        let has_rows = self.node(id).span.as_ref().is_some_and(|span| !span.kids.is_empty());
        (self.display(id) == display && has_rows).then_some(id)
    }

    /// The boxes of a table in the flow without the captions: its row groups and its rows.
    pub(super) fn row_kids(&self, table: NodeId) -> impl DoubleEndedIterator<Item = NodeId> + '_ {
        let kids = self.node(table).span.iter().flat_map(|span| span.kids.iter().copied());
        kids.filter(|&kid| self.display(kid) != Display::TableCaption)
    }

    fn display(&self, id: NodeId) -> Display {
        self.computed_values
            .get(self.node(id).entity)
            .map_or(Display::Block, |style| style.box_.display)
    }

    /// The in-flow children of a node. The children of a box with inline content are all out of
    /// flow.
    fn in_flow_children(&self, id: NodeId) -> Vec<NodeId> {
        let node = self.node(id);
        if node.content != Content::Blocks {
            return vec![];
        }
        self.nodes.children(id)
            .filter(|&child| !super::tree::node_is_out_of_flow(self, child))
            .collect()
    }

    /// The rows of a row group or of the table. Cells (and other boxes) that are not in a row
    /// are put in anonymous rows.
    /// https://www.w3.org/TR/CSS22/tables.html#anonymous-boxes
    fn collect_rows(&self, children: &[NodeId], rows: &mut Vec<Row>) {
        let mut in_anonymous_row = false;
        for &child in children {
            if self.display(child) == Display::TableRow {
                rows.push(Row {
                    node: Some(child),
                    cells: self.in_flow_children(child),
                });
                in_anonymous_row = false;
            } else {
                if !in_anonymous_row {
                    rows.push(Row {
                        node: None,
                        cells: vec![],
                    });
                    in_anonymous_row = true;
                }
                rows.last_mut().unwrap().cells.push(child);
            }
        }
    }

    /// Turns a table node into a grid container whose items are the cells of the table.
    pub(super) fn build_table(&mut self, table: NodeId) {
        if self.node(table).content != Content::Blocks {
            // a table without rows or cells
            return;
        }
        let children: Vec<_> = self.nodes.children(table).collect();
        let mut structure = TableStructure::default();
        let mut out_of_flow = vec![];
        let mut captions = vec![];
        let mut header = None;
        let mut footer = None;
        let mut bodies: Vec<Group> = vec![];
        // the children that are neither captions nor row groups, which are in anonymous groups
        let mut loose: Vec<NodeId> = vec![];

        let flush = |tree: &Self, loose: &mut Vec<NodeId>, bodies: &mut Vec<Group>| {
            if !loose.is_empty() {
                let mut rows = vec![];
                tree.collect_rows(loose, &mut rows);
                bodies.push(Group { node: None, rows });
                loose.clear();
            }
        };
        for &child in &children {
            if super::tree::node_is_out_of_flow(self, child) {
                out_of_flow.push(child);
                continue;
            }
            structure.boxes.push(child);
            let display = self.display(child);
            if display == Display::TableCaption {
                captions.push(child);
            } else if display.is_table_row_group() {
                flush(self, &mut loose, &mut bodies);
                let mut rows = vec![];
                self.collect_rows(&self.in_flow_children(child), &mut rows);
                let group = Group {
                    node: Some(child),
                    rows,
                };
                // Only the first header and footer group are moved to the top and bottom.
                match display {
                    Display::TableHeaderGroup if header.is_none() => header = Some(group),
                    Display::TableFooterGroup if footer.is_none() => footer = Some(group),
                    _ => bodies.push(group),
                }
            } else {
                loose.push(child);
            }
        }
        flush(self, &mut loose, &mut bodies);
        let groups: Vec<Group> = header.into_iter().chain(bodies).chain(footer).collect();

        // the out-of-flow children of row groups, rows and cells that are not in rows stay in
        // their boxes, but they are laid out by the table
        for group in &groups {
            let mut boxes: Vec<NodeId> = group.node.into_iter().collect();
            boxes.extend(group.rows.iter().filter_map(|row| row.node));
            for id in boxes {
                out_of_flow.extend(
                    self.nodes.children(id)
                        .filter(|&child| super::tree::node_is_out_of_flow(self, child)),
                );
            }
        }

        // place the cells
        // https://html.spec.whatwg.org/multipage/tables.html#forming-a-table
        let mut slots = Slots::default();
        // (cell, row, column, rows, columns)
        let mut placements = vec![];
        let mut row_index = 0;
        for group in &groups {
            let group_start = row_index;
            let group_end = group_start + group.rows.len();
            for row in &group.rows {
                let mut column = 0;
                for &cell in &row.cells {
                    while slots.is_taken(row_index, column) {
                        column += 1;
                    }
                    let cell_span = self
                        .table_spans
                        .get(self.node(cell).entity)
                        .copied()
                        .unwrap_or_default();
                    let columns = usize::from(cell_span.columns.max(1));
                    // `rowspan` does not reach beyond the row group, and 0 spans its remaining
                    // rows
                    let rows = match cell_span.rows {
                        0 => group_end - row_index,
                        rows => usize::from(rows).min(group_end - row_index),
                    };
                    for r in row_index..row_index + rows {
                        for c in column..column + columns {
                            slots.take(r, c);
                        }
                    }
                    placements.push((cell, row_index, column, rows, columns));
                    let parent = row.node.or(group.node);
                    structure.loose_cells |= row.node.is_none();
                    structure.cells.push((cell, parent));
                    if self
                        .computed_values
                        .get(self.node(cell).entity)
                        .is_some_and(|style| style.box_.anonymous_table_cell)
                    {
                        structure.anonymous_cells.push(cell);
                    }
                    column += columns;
                }
                if let Some(node) = row.node {
                    structure.parts.push(TablePart {
                        node,
                        parent: group.node,
                        start: row_index,
                        end: row_index + 1,
                    });
                }
                row_index += 1;
            }
            if let Some(node) = group.node {
                // the group goes in front of its rows
                let first_row =
                    structure.parts.len() - group.rows.iter().filter(|r| r.node.is_some()).count();
                structure.parts.insert(
                    first_row,
                    TablePart {
                        node,
                        parent: None,
                        start: group_start,
                        end: group_end,
                    },
                );
            }
        }
        structure.rows = row_index;
        structure.columns = slots.0.iter().map(Vec::len).max().unwrap_or(0);
        structure.blocked_after = vec![false; structure.rows];
        for &(cell, row, _, rows, _) in &placements {
            if rows > 1 {
                structure.spans.insert(cell, rows);
            }
            for blocked in structure.blocked_after.iter_mut().skip(row).take(rows.saturating_sub(1)) {
                *blocked = true;
            }
        }
        // (CSS Tables 3, 3.10.5: a box that scrolls and is as high as its cell does not make the row
        // higher, if the height of the table says how high that is)
        if self.fixed_length(table, |style| style.size.height).is_some() {
            for &(cell, ..) in &placements {
                for child in self.in_flow_children(cell) {
                    let style = &self.node(child).style;
                    let scrolls = self.computed_values.get(self.node(child).entity).is_some_and(|style| {
                        matches!(style.box_.overflow().1, Overflow::Auto | Overflow::Scroll)
                    });
                    if scrolls && style.size.height.tag() == taffy::CompactLength::PERCENT_TAG && style.min_size.height.is_auto() {
                        self.node_mut(child).scrolls_in_cell = true;
                    }
                }
            }
        }
        if self.has_collapsed_borders(table) {
            let parts: Vec<Part> = structure
                .parts
                .iter()
                .map(|part| Part {
                    node: part.node,
                    is_row: self.display(part.node) == Display::TableRow,
                    start: part.start,
                    end: part.end,
                })
                .collect();
            self.collapse_borders(
                table,
                &placements,
                &parts,
                structure.rows,
                structure.columns,
            );
        }
        let has_cells = structure.rows > 0 && structure.columns > 0;
        structure.leading_row_track = has_cells;
        for &caption in &captions {
            let side = self
                .computed_values
                .get(self.node(caption).entity)
                .map_or(CaptionSide::Top, |style| style.text.caption_side);
            match side {
                CaptionSide::Top => structure.captions_above.push(caption),
                CaptionSide::Bottom => structure.captions_below.push(caption),
            }
            // (a caption is no block in the formatting context of the others: it has one of its own)
            let style = &mut self.node_mut(caption).style;
            style.contain = style.contain | taffy::Contain::PAINT;
        }

        // the grid tracks
        let mut column_tracks = vec![MinMaxTrack::default(); structure.columns];
        let mut row_tracks = vec![0.0f32; structure.rows];
        for part in &structure.parts {
            if part.end == part.start + 1 && self.display(part.node) == Display::TableRow {
                if let Some(height) = self.fixed_length(part.node, |s| s.size.height) {
                    row_tracks[part.start] = row_tracks[part.start].max(height);
                }
            }
        }
        let mut fixed_lengths: Vec<Option<f32>> = vec![None; structure.columns];
        let mut fixed_percents: Vec<Option<f32>> = vec![None; structure.columns];
        for &(cell, row, column, rows, columns) in &placements {
            let mut extras = self.inline_extras(cell);
            // a `width` or `height` of a `border-box` cell is the one of the box with the padding
            // and the border
            if self.node(cell).style.box_sizing == taffy::BoxSizing::BorderBox {
                extras = Size { width: 0.0, height: 0.0 };
            }
            if row == 0 {
                let share = columns.max(1) as f32;
                let width = self.computed_values.get(self.node(cell).entity).map(|s| s.position.width);
                for index in column..(column + columns).min(fixed_lengths.len()) {
                    match width {
                        Some(GenericSize::LengthPercentage(LengthPercentage::PixelLength(px))) => {
                            fixed_lengths[index].get_or_insert((px.to_px() + extras.width) / share);
                        }
                        Some(GenericSize::LengthPercentage(LengthPercentage::Percentage(percent))) => {
                            fixed_percents[index].get_or_insert(percent.0 / share);
                        }
                        _ => {}
                    }
                }
            }
            if columns == 1 {
                let track = &mut column_tracks[column];
                match self
                    .computed_values
                    .get(self.node(cell).entity)
                    .map(|s| s.position.width)
                {
                    Some(GenericSize::LengthPercentage(LengthPercentage::PixelLength(px))) => {
                        track.length = Some(track.length.unwrap_or(0.0).max(px.to_px() + extras.width));
                    }
                    Some(GenericSize::LengthPercentage(LengthPercentage::Percentage(p))) => {
                        // (a column of 0% is as if it had no width, CSS Tables 3)
                        if p.0 > 0.0 {
                            track.percent = Some(track.percent.unwrap_or(0.0).max(p.0));
                        }
                    }
                    _ => {}
                }
            }
            if rows == 1 {
                if let Some(height) = self.fixed_length(cell, |s| s.size.height) {
                    row_tracks[row] = row_tracks[row].max(height + extras.height);
                }
            }
        }

        // The widths of `<col>` and `<colgroup>` (CSS 2.1, 17.5.2.2): a column is at least as
        // wide as the column element that covers it; its cells can still make it wider.
        let table_columns = self
            .table_columns
            .get(self.node(table).entity);
        let mut index = 0;
        for column in table_columns.into_iter().flat_map(|tracks| &tracks.columns) {
            let span = usize::from(column.span.max(1));
            for position in index..(index + span).min(fixed_lengths.len()) {
                match column.width {
                    Some(GenericSize::LengthPercentage(LengthPercentage::PixelLength(px))) => {
                        fixed_lengths[position] = Some(px.to_px());
                        fixed_percents[position] = None;
                    }
                    Some(GenericSize::LengthPercentage(LengthPercentage::Percentage(percent))) => {
                        fixed_percents[position] = Some(percent.0);
                        fixed_lengths[position] = None;
                    }
                    _ => {}
                }
            }
            for track in column_tracks.iter_mut().skip(index).take(span) {
                match column.width {
                    Some(GenericSize::LengthPercentage(LengthPercentage::PixelLength(px))) => {
                        track.length = Some(track.length.unwrap_or(0.0).max(px.to_px()));
                    }
                    Some(GenericSize::LengthPercentage(LengthPercentage::Percentage(percent))) => {
                        if percent.0 > 0.0 {
                            track.percent = Some(track.percent.unwrap_or(0.0).max(percent.0));
                        }
                    }
                    _ => {}
                }
            }
            index += span;
        }

        // the grid lines of the first row and column (1-based, after the empty tracks)
        let first_row_line = 1 + usize::from(structure.leading_row_track);
        let first_column_line = 1 + usize::from(has_cells);
        let grid_line = |index: usize| line(i16::try_from(index).unwrap_or(i16::MAX));
        let grid_span = |count: usize| span(u16::try_from(count).unwrap_or(u16::MAX));

        let mut items = captions;
        for &(cell, row, column, rows, columns) in &placements {
            let style = &mut self.node_mut(cell).style;
            style.grid_row = Line {
                start: grid_line(first_row_line + row),
                end: grid_span(rows),
            };
            style.grid_column = Line {
                start: grid_line(first_column_line + column),
                end: grid_span(columns),
            };
            // The sizes of the cells are the sizes of their tracks, and cells have no margins.
            style.size = Size::auto();
            style.margin = taffy::geometry::Rect {
                left: LengthPercentageAuto::length(0.0),
                right: LengthPercentageAuto::length(0.0),
                top: LengthPercentageAuto::length(0.0),
                bottom: LengthPercentageAuto::length(0.0),
            };
            items.push(cell);
        }
        items.extend(out_of_flow);

        structure.column_percents = column_tracks.iter().map(|track| track.percent).collect();
        structure.column_lengths = column_tracks.iter().map(|track| track.length).collect();
        structure.fixed_lengths = fixed_lengths;
        structure.fixed_percents = fixed_percents;
        structure.column_cells = vec![vec![]; structure.columns];
        for &(cell, _, column, _, columns) in &placements {
            if columns == 1 {
                structure.column_cells[column].push(cell);
            }
        }
        if self.has_collapsed_borders(table) {
            structure.collapsed_cells = placements;
        }
        let mut columns: Vec<GridTemplateComponent<String>> = vec![];
        let mut rows: Vec<GridTemplateComponent<String>> = vec![];
        if has_cells {
            columns.push(length(0.0));
            columns.extend(column_tracks.iter().map(MinMaxTrack::track));
            columns.push(length(0.0));
            if structure.leading_row_track {
                rows.push(length(0.0));
            }
            rows.extend(row_tracks.iter().map(|&height| {
                if height > 0.0 {
                    minmax(
                        MinTrackSizingFunction::length(height),
                        MaxTrackSizingFunction::auto(),
                    )
                } else {
                    auto()
                }
            }));
            rows.push(length(0.0));
        }

        self.nodes.replace_children(table, items);
        // The wrapper has no height of its own. Its parent must measure the rows
        // and captions together, and a page can break between the rows.
        let node = self.node_mut(table);
        let style = &mut node.style;
        if style.size.height.into_raw().is_length_percentage_or_calc() {
            structure.rows_ratio = style.aspect_ratio.take();
            if style.position.is_out_of_flow()
                && style.align_self.is_some_and(|align| align.keyword == taffy::AlignItemsKeyword::Stretch)
            {
                style.align_self = Some(taffy::AlignItems::START);
            }
            structure.rows_height = Some(std::mem::replace(&mut style.size.height, auto()));
        }
        // (without a height, there is nothing that it limits: the rows have the room that they need)
        if !style.max_size.height.is_auto() {
            structure.max_rows_height = Some(std::mem::replace(&mut style.max_size.height, auto()));
        }
        node.content = Content::Table;
        structure.column_tracks = columns.clone();
        node.style.grid_template_columns = columns;
        node.style.grid_template_rows = rows;
        node.style.grid_auto_rows = vec![];
        node.style.grid_auto_columns = vec![];
        node.table = Some(Box::new(structure));
    }

    /// The boxes of a table that a page may break between, in the order of the grid and without the
    /// captions, or `None` if the table cannot be split between them.
    pub(super) fn table_kids(&self, table: NodeId) -> Option<Vec<TableKid>> {
        let structure = self.node(table).table.as_deref()?;
        if structure.loose_cells || (structure.rows == 0 && !structure.has_captions()) {
            return None;
        }
        let mut kids: Vec<TableKid> = vec![];
        for part in &structure.parts {
            if part.parent.is_some() {
                continue;
            }
            let rows = part.start..part.end;
            let is_group = self.display(part.node).is_table_row_group();
            let inner = if is_group {
                structure
                    .parts
                    .iter()
                    .filter(|row| row.parent == Some(part.node))
                    .map(|row| TableKid { node: row.node, rows: row.start..row.end, kids: vec![] })
                    .collect()
            } else {
                vec![]
            };
            kids.push(TableKid { node: part.node, rows, kids: inner });
        }
        Some(kids)
    }

    /// Whether a page break behind the table row `row` would cut a cell that spans it and the
    /// next one.
    pub(super) fn table_row_blocked(&self, table: NodeId, row: usize) -> bool {
        self.node(table)
            .table
            .as_ref()
            .and_then(|structure| structure.blocked_after.get(row).copied())
            .unwrap_or(false)
    }

    /// How many rows of a table a cell spans.
    pub(super) fn row_span(&self, table: NodeId, cell: NodeId) -> usize {
        self.node(table).table.as_ref().and_then(|structure| structure.spans.get(&cell).copied()).unwrap_or(1)
    }

    /// A definite length of a node from its Taffy style.
    fn fixed_length(&self, id: NodeId, get: impl Fn(&taffy::Style) -> Dimension) -> Option<f32> {
        let dimension = get(&self.node(id).style);
        (dimension.tag() == taffy::CompactLength::LENGTH_TAG).then(|| dimension.value())
    }

    /// The fixed horizontal and vertical padding and border of a box.
    fn inline_extras(&self, id: NodeId) -> Size<f32> {
        let style = &self.node(id).style;
        let fixed = |lp: taffy::style::LengthPercentage| {
            let raw = lp.into_raw();
            if raw.tag() == taffy::CompactLength::LENGTH_TAG {
                raw.value()
            } else {
                0.0
            }
        };
        Size {
            width: fixed(style.padding.left)
                + fixed(style.padding.right)
                + fixed(style.border.left)
                + fixed(style.border.right),
            height: fixed(style.padding.top)
                + fixed(style.padding.bottom)
                + fixed(style.border.top)
                + fixed(style.border.bottom),
        }
    }

    /// Lays out a table: the box around its rows, and the captions above it and below it, which are as wide
    /// as it is. The captions only ask for a least width, the one of their longest word (CSS Tables 3,
    /// 3.9.1, the "caption width minimum"), and the `height` of the table is the one of the box.
    /// https://www.w3.org/TR/CSS22/tables.html#model
    pub(super) fn compute_table_layout(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        let mut inputs = inputs;
        // (the height that a flexible item has in the layout as a whole, with its captions: only the window puts one in the style of
        // a table, see `super::flow::Fit`. The container does not know it, as the part of a page can be less high.)
        let style = self.active_style(id);
        if let Some(height) = style.size.height.maybe_resolve(None, calc).filter(|_| inputs.known_dimensions.height.is_none()) {
            let edges = if style.box_sizing == taffy::BoxSizing::ContentBox { self.inline_extras(id).height } else { 0.0 };
            inputs.known_dimensions.height = Some(height + edges);
        }
        let performs = inputs.run_mode == RunMode::PerformLayout;
        if !self.node(id).table.as_ref().is_some_and(|table| table.has_captions()) {
            let output = self.compute_rows_layout(id, inputs);
            if let Some(table) = self.node_mut(id).table.as_mut().filter(|_| performs) {
                let height = output.size.height;
                table.rows_box = RowsBox { top: 0.0, bottom: height, full: height };
            }
            return output;
        }
        let sides = [CaptionSide::Top, CaptionSide::Bottom];
        let mut width = inputs.known_dimensions.width;
        if width.is_none() {
            let measured = self.compute_rows_layout(
                id,
                LayoutInput { run_mode: RunMode::ComputeSize, axis: RequestedAxis::Horizontal, ..inputs },
            );
            let least = sides.map(|side| self.captions_size(id, side, None).width);
            let least = least[0].max(least[1]);
            width = Some(measured.size.width.max(least));
            // (the rows are laid out at this width, which is not looked for again)
            inputs.known_dimensions.width = width;
            if !performs && inputs.axis == RequestedAxis::Horizontal {
                return LayoutOutput { size: Size { width: width.unwrap_or(0.0), height: 0.0 }, ..measured };
            }
        }
        // (a height that the container of the table gives it is the one of the table with its captions)
        if let Some(height) = &mut inputs.known_dimensions.height {
            let captions: f32 = sides.iter().map(|&side| self.captions_size(id, side, width).height).sum();
            *height = (*height - captions).max(0.0);
        }
        let mut output = self.compute_rows_layout(id, inputs);
        let width = output.size.width;
        if !performs {
            output.size.height += sides.iter().map(|&side| self.captions_size(id, side, Some(width)).height).sum::<f32>();
            return output;
        }
        let [mut above, mut below] = sides.map(|side| self.compute_captions_layout(id, side, Some(width), RunMode::PerformLayout));
        let top = above.size.height;
        let bottom = top + output.size.height;
        let full = bottom + below.size.height;
        let mirrored = self.node(id).mirror_rtl;
        if let Some(mut table) = self.node_mut(id).table.take() {
            table.rows_box = RowsBox { top, bottom, full };
            // the boxes that are placed relative to the table
            let parts = table.parts.iter().filter(|part| part.parent.is_none()).map(|part| part.node);
            let cells = table.cells.iter().filter(|(_, parent)| parent.is_none()).map(|&(cell, _)| cell);
            for part in parts.chain(cells) {
                self.node_mut(part).layout.location.y += top;
            }
            for &caption in &table.captions_below {
                self.node_mut(caption).layout.location.y += bottom;
            }
            for &caption in table.captions_above.iter().chain(&table.captions_below).filter(|_| mirrored) {
                let layout = &mut self.node_mut(caption).layout;
                layout.location.x = width - layout.location.x - layout.size.width;
                std::mem::swap(&mut layout.margin.left, &mut layout.margin.right);
            }
            self.node_mut(id).table = Some(table);
        }
        // the positioned boxes in the rows and in the captions
        let mut candidates = above.oof_candidates.take();
        for (mut found, shift) in [(output.oof_candidates.take(), top), (below.oof_candidates.take(), bottom)] {
            for candidate in found.as_mut_slice() {
                candidate.static_position.y.area.start += shift;
                candidate.static_position.y.area.end += shift;
            }
            candidates.append(&mut found);
        }
        output.oof_candidates = candidates;
        // (a table is the containing block of positioned boxes with its captions, inside of its border as
        // in browsers: CSS Tables 3, 4.1, has the area of the border in it as well)
        if let Some(area) = &mut output.oof_positioning_area {
            area.size.height += full - output.size.height;
        }
        output.size.height = full;
        output.baselines.first = output.baselines.first.map(|baseline| baseline + top);
        output.baselines.last = output.baselines.last.map(|baseline| baseline + top);
        output
    }

    /// The size of the captions on a side of a table that is `width` wide, or, without a width, the least
    /// that they need.
    fn captions_size(&mut self, table: NodeId, side: CaptionSide, width: Option<f32>) -> Size<f32> {
        self.compute_captions_layout(table, side, width, RunMode::ComputeSize).size
    }

    /// Lays out the captions on a side of a table like the blocks of a block container that starts a
    /// formatting context, which the "table wrapper box" of CSS is.
    fn compute_captions_layout(&mut self, table: NodeId, side: CaptionSide, width: Option<f32>, run_mode: RunMode) -> LayoutOutput {
        let node = self.node_mut(table);
        let Some(structure) = node.table.as_mut().filter(|structure| !structure.captions(side).is_empty()) else {
            return LayoutOutput::HIDDEN;
        };
        structure.shown = Shown::Captions(side);
        // (what the style of the table says about its box is about the one around the rows)
        let style = taffy::Style { display: taffy::Display::Block, ..taffy::Style::default() };
        let style = node.window_style.replace(style);
        let inputs = LayoutInput {
            run_mode,
            sizing_mode: SizingMode::InherentSize,
            axis: if width.is_some() { RequestedAxis::Both } else { RequestedAxis::Horizontal },
            known_dimensions: Size { width, height: None },
            known_dimensions_are_definite: Size { width: width.is_some(), height: false },
            parent_size: Size { width, height: None },
            available_space: Size {
                width: width.map_or(AvailableSpace::MinContent, AvailableSpace::Definite),
                height: AvailableSpace::MaxContent,
            },
            vertical_margins_are_collapsible: Line::FALSE,
        };
        let output = compute_block_layout(self, table, inputs, None);
        let node = self.node_mut(table);
        node.window_style = style;
        if let Some(structure) = &mut node.table {
            structure.shown = Shown::Cells;
        }
        output
    }

    /// The lowest end of the cells of a table, below its top. `end` is where one ends below its own.
    pub(super) fn end_of_cells(&self, table: NodeId, end: impl Fn(NodeId) -> f32) -> f32 {
        let Some(structure) = &self.node(table).table else { return 0.0 };
        let mut tops: HashMap<NodeId, f32> = HashMap::default();
        for part in &structure.parts {
            let around = part.parent.and_then(|parent| tops.get(&parent)).copied().unwrap_or(0.0);
            tops.insert(part.node, around + self.node(part.node).layout.location.y);
        }
        let ends = structure.cells.iter().map(|&(cell, parent)| {
            let around = parent.and_then(|parent| tops.get(&parent)).copied().unwrap_or(0.0);
            around + self.node(cell).layout.location.y + end(cell)
        });
        ends.fold(0.0, f32::max)
    }

    fn caption_height(&mut self, id: NodeId, width: Option<f32>) -> f32 {
        self.captions_size(id, CaptionSide::Top, width).height + self.captions_size(id, CaptionSide::Bottom, width).height
    }

    /// Taffy leaves out the main-axis parent size when it asks an item for
    /// its content size. Keep the size for percentage padding in a flex row
    /// and for the percentage height or flex basis of a table in a flex column.
    pub(super) fn set_table_bases(&mut self, id: NodeId, inputs: LayoutInput) {
        let style = self.active_style(id);
        let row = super::lines::is_row(style.flex_direction);
        let tables: Vec<_> = self.nodes.children(id).filter(|&item| {
            let node = self.node(item);
            let Some(table) = &node.table else { return false };
            if row {
                table.rows_ratio.is_some() && node.style.box_sizing == taffy::BoxSizing::ContentBox
                    && !node.style.position.is_out_of_flow()
            } else {
                table.column_basis.is_some()
                    && (table.requested_height().is_some() || table.max_rows_height.is_some() || !node.style.max_size.height.is_auto())
            }
        }).collect();
        if tables.is_empty() {
            return;
        }
        let width = inputs.parent_size.width;
        let sides = style.padding.resolve_or_zero(width, calc) + style.border.resolve_or_zero(width, calc);
        let edges = sides.vertical_axis_sum();
        let known = inputs.known_dimensions.height.filter(|_| inputs.known_dimensions_are_definite.height);
        let height = known.map(|height| height - edges).or_else(|| {
            let basis = inputs.parent_size.height;
            let height = style.size.height.maybe_resolve(basis, calc)?;
            let min = style.min_size.height.maybe_resolve(basis, calc).unwrap_or(0.0);
            let max = style.max_size.height.maybe_resolve(basis, calc).unwrap_or(f32::INFINITY);
            let height = height.min(max).max(min);
            Some(if style.box_sizing == taffy::BoxSizing::BorderBox { height - edges } else { height })
        }).map(|height| height.max(0.0));
        let width = inputs.known_dimensions.width.map(|width| (width - sides.horizontal_axis_sum()).max(0.0));
        let align = style.align_items;
        let column = Size { width, height };
        let main = if row { width } else { height };
        for item in tables {
            let node = self.node_mut(item);
            let Some(table) = node.table.as_mut() else { continue };
            if table.flex_main_size != main {
                table.flex_main_size = main;
                node.forget();
            }
            if !row {
                self.set_column_table_basis(item, column, align, inputs.available_space.width);
            }
        }
    }

    /// In a column, the flex item includes the captions, but the specified
    /// height is for the rows alone. Measure both at the width the item gets.
    fn set_column_table_basis(&mut self, item: NodeId, column: Size<Option<f32>>, align: taffy::AlignItems, available: AvailableSpace) {
        let node = self.node_mut(item);
        if node.windowed == Windowed::Cut {
            // Let the fragment take up only the space of its own rows.
            node.window_style.as_mut().unwrap_or(&mut node.style).flex_basis = auto();
            return;
        }
        let Some(table) = node.table.as_mut() else { return };
        let Size { width, height } = column;
        let requested = table.requested_height().and_then(|size| size.maybe_resolve(height, calc));
        let captions = table.has_captions();
        let original = table.column_basis.unwrap_or_else(auto);
        // Capture both limits after `stretch` has been resolved, before
        // replacing them with lengths specific to this layout pass.
        let mut min = *table.column_min.get_or_insert(node.style.min_size.height);
        let limit = *table.max_rows_height.get_or_insert(node.style.max_size.height);
        let ratio = table.rows_ratio.filter(|_| node.style.size.width.is_auto());
        // A minimum cross size can raise the automatic minimum of a flex item.
        if let Some(ratio) = ratio && let Some(width) = node.style.min_size.width.maybe_resolve(width, calc) {
            min = length(min.maybe_resolve(height, calc).unwrap_or(0.0).max(width / ratio));
        }
        let fixed_height = table.rows_height.and_then(|size| size.maybe_resolve(None, calc));
        let style = self.active_style(item);
        let margins = style.margin.resolve_or_zero(width, calc).horizontal_axis_sum();
        let room = width.map(|width| (width - margins).max(0.0));
        let stretch = matches!(style.align_self.unwrap_or(align).keyword,
            taffy::AlignItemsKeyword::Normal | taffy::AlignItemsKeyword::Stretch);
        let known = style.size.width.maybe_resolve(width, calc)
            .or(room.filter(|_| stretch))
            .maybe_clamp(style.min_size.width.maybe_resolve(width, calc), style.max_size.width.maybe_resolve(width, calc));
        let measure = LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode: SizingMode::InherentSize,
            axis: RequestedAxis::Vertical,
            known_dimensions: Size { width: known, height: None },
            known_dimensions_are_definite: Size { width: known.is_some(), height: false },
            parent_size: column,
            available_space: Size {
                width: room.map_or(available, AvailableSpace::Definite),
                height: AvailableSpace::MinContent,
            },
            vertical_margins_are_collapsible: Line::FALSE,
        };
        // Give flexbox the actual basis, even when the column itself is
        // measured at min-content. Its automatic minimum still comes from
        // the rows. Captions add to the basis, independently of the row count.
        let basis = requested.map(|size| {
            if !captions { return size; }
            let width = known.unwrap_or_else(|| {
                self.compute_table_layout(item, LayoutInput { axis: RequestedAxis::Horizontal, ..measure }).size.width
            });
            size + self.caption_height(item, Some(width))
        });
        let node = self.node_mut(item);
        let intrinsic = node.limits.as_ref().is_some_and(|limits| limits.max_height_of_content());
        let style = node.window_style.as_mut().unwrap_or(&mut node.style);
        style.flex_basis = basis.map_or(original, Dimension::length);
        style.min_size.height = min;
        style.max_size.height = auto();
        // A column limits the entire flex item, including its captions.
        // The rows must still have room for their contents at that width.
        let limit = limit.maybe_resolve(height, calc);
        if min.is_auto() && limit.is_none() && !intrinsic {
            return;
        }
        let extras = if style.box_sizing == taffy::BoxSizing::ContentBox { self.inline_extras(item).height } else { 0.0 };
        let least = self.compute_table_layout(item, measure).size.height - extras;
        let node = self.node_mut(item);
        let style = node.window_style.as_mut().unwrap_or(&mut node.style);
        let min = min.maybe_resolve(height, calc);
        let least = least.max(min.unwrap_or(0.0));
        if min.is_some() {
            style.min_size.height = length(least);
        }
        // A definite cross size also contributes to a content-based maximum.
        let preferred = ratio.and_then(|ratio| known.map(|width| width / ratio).or(fixed_height));
        if let Some(limit) = limit.or(intrinsic.then_some(preferred.unwrap_or(0.0))) {
            style.max_size.height = length(limit.max(least));
        }
    }

    /// The height that the rows need. A cell is as high as its content if that is higher than its `height`, and so are the row
    /// and the table (CSS 2.1, 17.5.3), but in a given height the grid only makes room for the `height` of the cells.
    fn needed_rows_height(&mut self, id: NodeId, inputs: LayoutInput, ratio_width: Option<f32>) -> f32 {
        // (without the minimum height, and without the height that the window can have for the table with its captions)
        let heights = |tree: &mut Self, height, least| {
            let node = tree.node_mut(id);
            let style = node.window_style.as_mut().unwrap_or(&mut node.style);
            (std::mem::replace(&mut style.size.height, height), std::mem::replace(&mut style.min_size.height, least))
        };
        let (given, least) = heights(self, auto(), auto());
        let inputs = LayoutInput {
            run_mode: RunMode::ComputeSize,
            axis: RequestedAxis::Both,
            known_dimensions: Size { height: None, ..inputs.known_dimensions },
            available_space: Size { height: AvailableSpace::MaxContent, ..inputs.available_space },
            ..inputs
        };
        let height = self.compute_table_columns(id, inputs, ratio_width).size.height;
        heights(self, given, least);
        height
    }

    /// Lays out the box around the rows of a table. A table whose width is `auto` is as wide as its
    /// contents, but no wider than the available space (and no narrower than its narrowest layout).
    /// https://www.w3.org/TR/CSS22/tables.html#auto-table-layout
    fn compute_rows_layout(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        let mut inputs = inputs;
        // (a box with a height is laid out without it for a page, and so are its items on their own)
        let whole = self.fragmentainer.is_none() && self.plain_root.is_none();
        if let Some(table) = self.node_mut(id).table.as_deref_mut() {
            let basis = if table.column_basis.is_some() { &mut table.flex_main_size } else { &mut inputs.parent_size.height };
            if !whole {
                *basis = basis.or(table.whole_basis);
            } else if inputs.run_mode == RunMode::PerformLayout {
                table.whole_basis = *basis;
            }
        }
        let Some(table) = self.node(id).table.as_deref() else {
            return self.compute_table_columns(id, inputs, None);
        };
        let column = table.column_basis.is_some();
        let basis = if column { table.flex_main_size } else { inputs.parent_size.height };
        let height = table.requested_height().and_then(|size| {
            // When a grid item is measured and painted on its own for a page,
            // its grid area is no longer available. The rows were already sized
            // against that area, without the captions.
            let node = self.node(id);
            if !column && node.lane.is_some() && basis.is_none() && size.into_raw().uses_percentage()
                && (self.plain_root == Some(id) || node.windowed == Windowed::Cut)
            {
                let edges = if node.style.box_sizing == taffy::BoxSizing::ContentBox {
                    (node.layout.padding + node.layout.border).vertical_axis_sum()
                } else {
                    0.0
                };
                Some((table.rows_box.bottom - table.rows_box.top - edges).max(0.0))
            } else {
                size.maybe_resolve(basis, calc)
            }
        });
        let style = self.active_style(id);
        // If a percentage height cannot be resolved, a definite width can give the height instead.
        let height = height.or_else(|| {
            let ratio = table.rows_ratio?;
            let width = style.size.width.maybe_resolve(inputs.parent_size.width, calc).or(inputs.known_dimensions.width)?;
            Some(width / ratio)
        });
        let limits_include_captions = column && table.has_captions();
        let intrinsic = self.node(id).limits.as_ref().is_some_and(|limits| limits.max_height_of_content());
        // (outside of a flex column a maximum height of the content is no limit)
        let maximum = if column && table.rows_ratio.is_none() && intrinsic {
            Some(0.0)
        } else {
            table.max_rows_height.and_then(|height| height.maybe_resolve(basis, calc))
        };
        let minimum = style.min_size.height;
        // (the window drops the minimum of a table that it cuts, so that its container does not give it
        // to every part, but the rows still share it)
        let cut = self.node(id).windowed == Windowed::Cut;
        let given = if cut { self.node(id).style.min_size.height } else { minimum };
        let least = given.maybe_resolve(basis, calc);
        // Resolve percentages and limits before transferring the height to an automatic width.
        // A flex column can already have assigned the item a different height.
        let ratio_width = table.rows_ratio.filter(|_| style.size.width.is_auto() && inputs.known_dimensions.width.is_none())
            .and_then(|ratio| {
                let width = inputs.parent_size.width.or(table.flex_main_size.filter(|_| !column));
                let extras = if style.box_sizing == taffy::BoxSizing::ContentBox {
                    (style.padding.resolve_or_zero(width, calc) + style.border.resolve_or_zero(width, calc)).sum_axes()
                } else {
                    Size::ZERO
                };
                let height = inputs.known_dimensions.height.filter(|_| column).map(|h| h - extras.height).or(height)?;
                Some(height.maybe_clamp(least, maximum) * ratio + extras.width)
            });
        // The automatic minimum of a flex item is measured without its flex basis.
        let minimum_content = column && inputs.available_space.height == AvailableSpace::MinContent;
        if !table.anonymous_cells.is_empty() {
            // A used size from grid stretch need not be definite for percentages in a cell.
            let definite = height.is_some()
                || (inputs.known_dimensions.height.is_some() && inputs.known_dimensions_are_definite.height);
            for cell in table.anonymous_cells.clone() {
                self.node_mut(cell).table_cell_height_is_indefinite = !definite;
            }
        }
        let mut inputs = inputs;
        if let Some(height) = inputs.known_dimensions.height.filter(|_| inputs.axis != RequestedAxis::Horizontal) {
            inputs.known_dimensions.height = Some(height.max(self.needed_rows_height(id, inputs, ratio_width)));
        }
        if inputs.available_space.height == AvailableSpace::MinContent {
            inputs.available_space.height = AvailableSpace::MaxContent;
        }
        // The grid can grow beyond the requested height. In a flex column
        // min-height and max-height apply to the item with its captions, even
        // when a page lays out the table again without the flex container.
        let rows = if let Some(height) = height.filter(|_| inputs.known_dimensions.height.is_none() && !minimum_content) {
            let captions = if limits_include_captions && (least.is_some() || maximum.is_some()) {
                self.caption_height(id, inputs.known_dimensions.width)
            } else {
                0.0
            };
            let height = height.min(maximum.unwrap_or(f32::INFINITY) - captions).max(least.unwrap_or(0.0) - captions).max(0.0);
            let edges = if self.active_style(id).box_sizing == taffy::BoxSizing::ContentBox { self.inline_extras(id).height } else { 0.0 };
            let height = height.max(self.needed_rows_height(id, inputs, ratio_width) - edges);
            // The tracks have a definite amount of space to share, even though
            // their minimum contributions can make the table taller.
            inputs.available_space.height = AvailableSpace::Definite(height);
            LengthPercentageAuto::length(height)
        } else if (column || cut) && !given.is_auto() {
            // A page can lay out a cut item again without its flex container.
            if let Some(least) = least.filter(|_| cut) {
                let captions = if limits_include_captions { self.caption_height(id, inputs.known_dimensions.width) } else { 0.0 };
                length((least - captions).max(0.0))
            } else {
                auto()
            }
        } else {
            return self.compute_table_columns(id, inputs, ratio_width);
        };
        let node = self.node_mut(id);
        node.window_style.as_mut().unwrap_or(&mut node.style).min_size.height = rows;
        let output = self.compute_table_columns(id, inputs, ratio_width);
        let node = self.node_mut(id);
        node.window_style.as_mut().unwrap_or(&mut node.style).min_size.height = minimum;
        output
    }

    fn compute_table_columns(&mut self, id: NodeId, inputs: LayoutInput, ratio_width: Option<f32>) -> LayoutOutput {
        let mut inputs = inputs;
        self.reset_column_tracks(id);
        if self.is_fixed_layout(id) {
            let output = self.compute_fixed_table_layout(id, inputs);
            if inputs.run_mode == RunMode::PerformLayout {
                self.mirror_children(id, output.size.width, inputs.parent_size.width);
                self.place_table_parts(id);
            }
            return output;
        }
        // The columns with a percentage: they make the table as wide as they need to get their
        // share (CSS Tables 3, 3.3, "percentage columns").
        let percent = self.percent_columns(id, inputs);
        let auto_width = self.node(id).style.size.width.is_auto() && ratio_width.is_none();
        if inputs.known_dimensions.width.is_none() && auto_width {
            if let AvailableSpace::Definite(available) = inputs.available_space.width {
                let measure = |tree: &mut Self, space| {
                    compute_grid_layout(
                        tree,
                        id,
                        LayoutInput {
                            run_mode: RunMode::ComputeSize,
                            sizing_mode: SizingMode::InherentSize,
                            axis: RequestedAxis::Horizontal,
                            known_dimensions: Size::NONE,
                            available_space: Size {
                                width: space,
                                height: AvailableSpace::MaxContent,
                            },
                            ..inputs
                        },
                    )
                    .size
                    .width
                };
                let min = measure(self, AvailableSpace::MinContent);
                let max = measure(self, AvailableSpace::MaxContent);
                let max = percent.as_ref().map_or(max, |percent| max.max(percent.max_width));
                inputs.known_dimensions.width = Some(shrink_to_fit(PixelLength(min), PixelLength(max), PixelLength(available)).to_px());
            } else if let (Some(percent), AvailableSpace::MaxContent) =
                (&percent, inputs.available_space.width)
            {
                // (the width that the table asks for when its container is sized by it)
                inputs.known_dimensions.width = Some(percent.max_width);
            }
        }
        // A table is never narrower than its columns need (CSS 2.1 17.5.2.2: the used width is
        // the larger of the `width` and the minimum width of the table): a `width` that is too
        // small leaves the columns at their minimum.
        if inputs.known_dimensions.width.is_none() && !auto_width {
            inputs.known_dimensions.width = ratio_width;
            let measure = |tree: &mut Self, inputs: LayoutInput| {
                compute_grid_layout(
                    tree,
                    id,
                    LayoutInput {
                        run_mode: RunMode::ComputeSize,
                        axis: RequestedAxis::Horizontal,
                        ..inputs
                    },
                )
                .size
                .width
            };
            let specified = measure(self, inputs);
            let min = measure(
                self,
                LayoutInput {
                    // (the sizes of the style are the ones that are being limited)
                    sizing_mode: SizingMode::ContentSize,
                    known_dimensions: Size::NONE,
                    available_space: Size {
                        width: AvailableSpace::MinContent,
                        height: AvailableSpace::MaxContent,
                    },
                    ..inputs
                },
            );
            // (a minimum that is wider than the container is not trusted: the percentages in the
            // table may have been taken of the container)
            let fits = inputs.parent_size.width.is_none_or(|container| min <= container);
            if min > specified && fits {
                inputs.known_dimensions.width = Some(min);
            } else if percent.is_some() {
                inputs.known_dimensions.width = Some(specified);
            }
        }
        // the percentages are of the width without the spacing and the borders
        if let Some(percent) = &percent {
            let width = inputs.known_dimensions.width;
            self.set_percent_tracks(id, width.map(|width| (width - percent.extras).max(0.0)));
        }
        let output = compute_grid_layout(self, id, inputs);
        if inputs.run_mode == RunMode::PerformLayout {
            self.mirror_children(id, output.size.width, inputs.parent_size.width);
            self.place_table_parts(id);
        }
        output
    }

    /// Whether the table has `table-layout: fixed` and a width: without a width the table is
    /// laid out by its contents (CSS 2.1, 17.5.2.1).
    fn is_fixed_layout(&self, id: NodeId) -> bool {
        use crate::style::properties::specified::TableLayout;
        let node = self.node(id);
        node.table.as_ref().is_some_and(|structure| structure.rows > 0 && structure.columns > 0)
            && !node.style.size.width.is_auto()
            && self
                .computed_values
                .get(node.entity)
                .is_some_and(|style| style.box_.table_layout == TableLayout::Fixed)
    }

    /// The layout of a table with `table-layout: fixed`: the widths of the columns are those of
    /// the `<col>` elements and of the cells of the first row, and the columns that have none
    /// share what is left of the width of the table. The contents of the cells do not matter.
    /// https://www.w3.org/TR/CSS22/tables.html#fixed-table-layout
    fn compute_fixed_table_layout(&mut self, id: NodeId, inputs: LayoutInput) -> LayoutOutput {
        let mut inputs = inputs;
        let (lengths, percents) = match self.node(id).table.as_ref() {
            Some(structure) => (structure.fixed_lengths.clone(), structure.fixed_percents.clone()),
            None => return compute_grid_layout(self, id, inputs),
        };
        let count = lengths.len();
        // the spacing between the columns and at the edges, and the borders and padding
        let spacing = self.node(id).style.gap.width.into_raw().value().max(0.0);
        let extras = spacing * (count + 1) as f32 + self.inline_extras(id).width;
        // the width of the table that the style gives
        let specified = match inputs.known_dimensions.width {
            Some(width) => width,
            None => {
                compute_grid_layout(
                    self,
                    id,
                    LayoutInput {
                        run_mode: RunMode::ComputeSize,
                        axis: RequestedAxis::Horizontal,
                        ..inputs
                    },
                )
                .size
                .width
            }
        };
        // the table is as wide as its columns with a width (and the spacing) need at least
        let given: f32 = lengths.iter().flatten().sum();
        let width = if inputs.known_dimensions.width.is_some() {
            specified
        } else {
            specified.max(given + extras)
        };
        let space = (width - extras).max(0.0);
        // Reserve the lengths first. Percentages refer to the whole space, but shrink
        // together if their requested widths do not fit beside the lengths.
        let total: f32 = percents.iter().flatten().sum();
        let auto = lengths.iter().zip(&percents).filter(|(l, p)| l.is_none() && p.is_none()).count();
        let remaining = (space - given).max(0.0);
        let percent_space = if auto == 0 && given == 0.0 {
            // Only percentages can take up the extra space.
            space
        } else {
            (total * space).min(remaining)
        };
        // Unspecified columns share the surplus equally. Without any, distribute it
        // among the lengths in proportion to their widths.
        let extra = remaining - percent_space;
        let node = self.node_mut(id);
        for (index, (px, percent)) in lengths.into_iter().zip(percents).enumerate() {
            let column_width = match (px, percent) {
                _ if auto == 0 && given == 0.0 && total == 0.0 => space / count as f32,
                (Some(px), _) if auto == 0 && given > 0.0 => px + px / given * extra,
                (Some(px), _) => px,
                (_, Some(p)) if total > 0.0 => p / total * percent_space,
                (_, Some(_)) => 0.0,
                (None, None) => extra / auto as f32,
            };
            // (the first track is the empty one at the edge)
            if let Some(track) = node.style.grid_template_columns.get_mut(index + 1) {
                *track = length(column_width);
            }
        }
        node.show_columns();
        inputs.known_dimensions.width = Some(width);
        compute_grid_layout(self, id, inputs)
    }

    /// The columns of a table that have a percentage: with the width that the table needs for
    /// them to get their share, and the width of the table that is not the width of its columns
    /// (the spacing, borders and padding). `None` for a table without percentage columns.
    fn percent_columns(&mut self, id: NodeId, inputs: LayoutInput) -> Option<PercentColumns> {
        let (percents, lengths, cells) = match self.node(id).table.as_ref() {
            Some(structure) if structure.rows > 0 && structure.columns > 0 => (
                structure.column_percents.clone(),
                structure.column_lengths.clone(),
                structure.column_cells.clone(),
            ),
            _ => return None,
        };
        if !percents.iter().any(|percent| percent.is_some_and(|percent| percent > 0.0)) {
            return None;
        }
        // the natural widths of the columns: as wide as the widest cell of the column wants
        // (what the grid takes as the contribution of the cells that are in one column)
        let mut widths = vec![];
        for (index, column) in cells.iter().enumerate() {
            let mut width = lengths.get(index).copied().flatten().unwrap_or(0.0);
            for &cell in column {
                let size = self.compute_child_layout(
                    cell,
                    LayoutInput {
                        run_mode: RunMode::ComputeSize,
                        sizing_mode: SizingMode::InherentSize,
                        axis: RequestedAxis::Horizontal,
                        known_dimensions: Size::NONE,
                        known_dimensions_are_definite: Size { width: false, height: false },
                        parent_size: Size { width: None, height: None },
                        available_space: Size {
                            width: AvailableSpace::MaxContent,
                            height: AvailableSpace::MaxContent,
                        },
                        vertical_margins_are_collapsible: inputs.vertical_margins_are_collapsible,
                    },
                );
                width = width.max(size.size.width);
            }
            widths.push(width);
        }
        // the width of the table that is not the width of its columns: the spacing, which is
        // between the columns and at the edges, and the borders and padding of the table
        let node_style = &self.node(id).style;
        let spacing = node_style
            .gap
            .width
            .into_raw()
            .value()
            .max(0.0);
        let extras = spacing * (percents.len() + 1) as f32 + self.inline_extras(id).width;
        let total: f32 = percents.iter().flatten().sum();
        let others: f32 = widths.iter().zip(&percents).filter(|(_, percent)| percent.is_none()).map(|(width, _)| width).sum();
        let mut need = widths.iter().sum::<f32>();
        for (width, percent) in widths.iter().zip(&percents) {
            if let Some(percent) = percent.filter(|&percent| percent > 0.0) {
                need = need.max(width / percent);
            }
        }
        if total < 1.0 {
            need = need.max(others / (1.0 - total));
        }
        Some(PercentColumns { extras, max_width: need + extras })
    }

    /// Undoes what a layout has done to the tracks of the columns ([`Self::set_percent_tracks`],
    /// [`Self::compute_fixed_table_layout`]): the width that the content of the table wants does not depend on
    /// whether it was laid out before.
    fn reset_column_tracks(&mut self, id: NodeId) {
        let node = self.node_mut(id);
        let Some(table) = node.table.as_ref().filter(|table| node.style.grid_template_columns != table.column_tracks) else { return };
        node.style.grid_template_columns.clone_from(&table.column_tracks);
        node.show_columns();
    }

    /// Sets the widths of the columns with a percentage: as much as the percentage of `width`
    /// (the width of the columns together), or, without a width, the percentage that the grid
    /// resolves itself.
    fn set_percent_tracks(&mut self, id: NodeId, width: Option<f32>) {
        let Some(percents) = self.node(id).table.as_ref().map(|structure| structure.column_percents.clone()) else {
            return;
        };
        // If every column has a percentage, distribute any remaining space in
        // proportion to those percentages. Keep the original hints for intrinsic sizing.
        let total: f32 = percents.iter().flatten().sum();
        let distribute = total > 0.0 && total < 1.0 && percents.iter().all(Option::is_some);
        let node = self.node_mut(id);
        for (index, percent) in percents.iter().enumerate() {
            let Some(percent) = *percent else { continue };
            let percent = if distribute { percent / total } else { percent };
            let max = match width {
                Some(width) => MaxTrackSizingFunction::length(percent * width),
                None => MaxTrackSizingFunction::percent(percent),
            };
            // (the first track is the empty one at the edge)
            if let Some(track) = node.style.grid_template_columns.get_mut(index + 1) {
                *track = minmax(MinTrackSizingFunction::min_content(), max);
            }
        }
        node.show_columns();
    }

    /// Finds how far the content of a cell is moved down by `vertical-align`: the cell is as high
    /// as its row, and its content is at the top, in the middle or at the bottom of the cell.
    /// (`baseline` and the other values of the inline boxes count as `top`; the baselines of the
    /// cells in a row are not aligned.) Not in vertical text, where the block axis is horizontal.
    fn align_cell_content(&mut self, cell: NodeId) {
        self.node_mut(cell).content_shift = 0.0;
        let part = self.cell_alignment(cell);
        if part == 0.0 {
            return;
        }
        let extra = (self.node(cell).layout.size.height - self.natural_cell_height(cell)).max(0.0);
        self.node_mut(cell).content_shift = extra * part;
    }

    /// How much of the height that the content of a cell does not need is above it.
    pub(super) fn cell_alignment(&self, cell: NodeId) -> f32 {
        use crate::style::properties::computed::VerticalAlign;
        let node = self.node(cell);
        match self.computed_values.get(node.entity).map(|style| &style.box_.vertical_align) {
            _ if node.flow.is_vertical() => 0.0,
            Some(VerticalAlign::Middle) => 0.5,
            Some(VerticalAlign::Bottom) => 1.0,
            _ => 0.0,
        }
    }

    /// The height of a cell for its content alone: the one that its own `height` and its
    /// row would give is not what the content needs.
    pub(super) fn natural_cell_height(&mut self, cell: NodeId) -> f32 {
        let layout = self.node(cell).layout;
        let saved = self.node(cell).style.clone();
        {
            let node = self.node_mut(cell);
            node.style.size.height = auto();
            node.style.min_size.height = auto();
            node.style.max_size.height = auto();
            node.forget();
        }
        let natural = self
            .compute_child_layout(
                cell,
                LayoutInput {
                    run_mode: RunMode::ComputeSize,
                    sizing_mode: SizingMode::InherentSize,
                    axis: RequestedAxis::Vertical,
                    known_dimensions: Size { width: Some(layout.size.width), height: None },
                    known_dimensions_are_definite: Size { width: true, height: false },
                    parent_size: Size { width: Some(layout.size.width), height: None },
                    available_space: Size {
                        width: AvailableSpace::Definite(layout.size.width),
                        height: AvailableSpace::MaxContent,
                    },
                    vertical_margins_are_collapsible: Line::FALSE,
                },
            )
            .size
            .height;
        let node = self.node_mut(cell);
        node.style = saved;
        node.forget();
        natural
    }

    /// Gives the rows and row groups the boxes of their grid tracks and moves the cells into
    /// them.
    fn place_table_parts(&mut self, table: NodeId) {
        let Some(structure) = self.node_mut(table).table.take() else {
            return;
        };
        for &(cell, _) in &structure.cells {
            self.align_cell_content(cell);
        }
        let tracks = self.node(table).grid_tracks.clone().unwrap_or_default();
        let first_row_track = usize::from(structure.leading_row_track);
        // the rows and columns of the table are between the empty tracks at the edges
        let row_track = |row: usize| tracks.rows.get(first_row_track + row).copied();
        let left = tracks.columns.get(1).map_or(0.0, |track| track.start);
        let right = tracks
            .columns
            .get(structure.columns)
            .map_or(left, |track| track.end);
        let row_top = |row: usize| match row_track(row) {
            Some(track) => track.start,
            // the end of the last row
            None => row
                .checked_sub(1)
                .and_then(row_track)
                .map_or(0.0, |track| track.end),
        };
        let row_bottom = |end: usize| {
            end.checked_sub(1)
                .and_then(row_track)
                .map_or(row_top(end), |track| track.end)
        };

        // the location of the rows and groups relative to the table
        let mut locations: HashMap<NodeId, Point<f32>> = HashMap::default();
        for part in &structure.parts {
            let top = row_top(part.start);
            let bottom = if part.end > part.start {
                row_bottom(part.end)
            } else {
                top
            };
            let location = Point { x: left, y: top };
            let parent_location = part
                .parent
                .and_then(|parent| locations.get(&parent).copied())
                .unwrap_or(Point { x: 0.0, y: 0.0 });
            locations.insert(part.node, location);
            self.node_mut(part.node).layout = Layout {
                location: Point {
                    x: location.x - parent_location.x,
                    y: location.y - parent_location.y,
                },
                size: Size {
                    width: right - left,
                    height: bottom - top,
                },
                ..Layout::new()
            };
        }
        for &(cell, parent) in &structure.cells {
            let Some(parent_location) = parent.and_then(|parent| locations.get(&parent).copied()) else {
                continue;
            };
            let layout = &mut self.node_mut(cell).layout;
            layout.location.x -= parent_location.x;
            layout.location.y -= parent_location.y;
        }
        self.node_mut(table).table = Some(structure);
    }
}

/// What the percentage columns of a table ask of its width.
struct PercentColumns {
    /// The width of the table that is not the width of its columns.
    extras: f32,
    /// The width of the table when its columns get their share and the others the rest.
    max_width: f32,
}

/// The size of a column from the widths of its cells.
#[derive(Debug, Clone, Copy, Default)]
struct MinMaxTrack {
    length: Option<f32>,
    percent: Option<f32>,
}

impl MinMaxTrack {
    /// A column with a width is as wide as its widest cell (with that width), but at least as
    /// wide as its contents.
    fn track(&self) -> GridTemplateComponent<String> {
        let min = MinTrackSizingFunction::min_content();
        match (self.percent, self.length) {
            (Some(percent), _) => minmax(min, MaxTrackSizingFunction::percent(percent)),
            (None, Some(length)) => minmax(min, MaxTrackSizingFunction::length(length)),
            (None, None) => auto(),
        }
    }
}
