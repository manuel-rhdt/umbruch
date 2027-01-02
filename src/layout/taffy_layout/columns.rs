//! Multi-column containers.
//!
//! Taffy has no multi-column layout. A container with `column-count` or `column-width` is a leaf
//! for Taffy, like a paragraph: its width comes from its container, and its height from the
//! columns (see `docs/pagination.md`).
//!
//! - **The plan.** The columns are chosen by the kernel of `umbruch_paginate` from the flow of the
//!   content of the container ([`super::flow::Inner`]). The problem has the columns as its pages: as
//!   many as the container has, as wide as a column, and as high as the content needs (balanced)
//!   or as the container is, if it has a height. The extents and the lines are those of the
//!   content laid out for the width of a column ([`super::subtree`]). The plan is made once for a
//!   width and a height.
//! - **Fragments.** A container whose height is the one of its content is split over pages (it is an
//!   `Item::Container` of the flow of the document). The kernel asks the layout service for the
//!   fragment of it that fits in what is left of a page ([`fragment_plan`]): the columns of the
//!   fragment are chosen from the flow of the content like the columns of a container that is not
//!   split, but from the place where the fragment starts, and with the height that is available.
//!   The layout service keeps the plan of the fragment, and gives it to the page that has the fragment
//!   ([`super::fragmentainer`]). Where the container is laid out without a page (the
//!   galleys of the layout service), its height is not used, and it is not laid out.
//! - **The layout of the columns.** Once the pages are chosen, every column is laid out through
//!   a window ([`super::window`]) on the content of the container, with the container as a box
//!   without padding, border and margin that is as wide as a column. The layouts of the boxes in
//!   the window are copied for the column, because the next column lays out the same boxes
//!   again; the [`Writer`](super::Writer) puts them where the column is.
//!
//! - **Footnotes.** The notes that are called for in the content are at the bottom of the columns that have their calls, below
//!   the floats ([`super::notes`]). The kernel of the columns places them, as it does on a page.
//!
//! A column is to its content what a page is to the document, and a container in a container is split over
//! the columns of the outer one as a container is over pages: the kernel of the outer columns asks the same
//! question ([`LayoutService::fragment`]), and the columns of the inner fragment are in the column of the outer one
//! as they would be on a page.

use super::flow::Inner;
use super::fragmentainer::{Chosen, Flowing, Fragmentainer};
use super::paginate::FootnoteBox;
use super::service::{ColumnsAsked, ContainerEdges, TreeService};
use super::tree::{Content, LayoutNodes, UmbruchTree, calc};
use super::subtree::FloatBox;
use super::window::{Window, Windowed};
use crate::layout::inline::LineShape;
use crate::style::properties::computed::{ColumnWidth, GenericSize, PixelLength};
use crate::style::properties::specified::{ColumnCount, ColumnFill, Display};
use umbruch_paginate::{
    BoxRef, ColumnRoom, Columns, ContainerCut, Cut, FloatSide, FootnoteArea, FootnoteCall, FootnotePart, Fragment, FragmentPlan,
    LayoutService, NodeRef, ParId, ParLine, PendingNote, PlacedBox, PlacedFloat, Position, Room, Scope, plan_columns,
};
use rustc_hash::FxHashMap as HashMap;
use std::rc::Rc;
use taffy::geometry::{Line, Size};
use taffy::style::AvailableSpace;
use taffy::tree::{Layout, LayoutInput, NodeId, RunMode, SizingMode};
use taffy::{
    LayoutPartialTree, MaybeResolve, RequestedAxis, ResolveOrZero, compute_block_layout, compute_flexbox_layout, compute_grid_layout,
    compute_leaf_layout,
};

/// What a multi-column container knows about its columns (a part of its node).
#[derive(Debug, Default)]
pub(super) struct ColumnsNode {
    /// The flow of the content. It is made after the tree.
    pub inner: Option<Rc<Inner>>,
    /// Whether the container is split: it is a container item of the flow that it is in, the one of the
    /// document or the one of the content of another container.
    pub splittable: bool,
    /// Whether the floats of its content that are for the page are placed there: it is split over pages, and
    /// so is every container around it.
    pub hoists: bool,
    /// Whether one of the containers around it that it is split with has floats for its columns.
    pub floats_around: bool,
    /// Whether the content has boxes with `column-span: all` that span the columns. Such a
    /// container is not split over pages.
    pub spanned: bool,
    /// The plans, by the width of the content box and the height of it, if it is definite.
    plans: HashMap<(u32, Option<u32>, Option<u32>), Rc<ColumnPlan>>,
    /// The layouts of the columns of the last layout of the container. The last layout is the one
    /// that the layouts of the boxes around it are of, which a box that has a cached layout keeps.
    pub layouts: Option<Rc<ColumnLayouts>>,
}

/// The columns of a container for a width and a height. (A cell of a table row that is cut has one column,
/// see [`super::lanes`].)
#[derive(Debug)]
pub(super) struct ColumnPlan {
    /// The width of a column and the gap between two.
    pub width: f32,
    pub gap: f32,
    /// The block size of the content box of the container: the height of the columns, which is
    /// as much as the tallest of them needs, or the height of the container if it has one.
    pub height: f32,
    /// Whether the columns were filled in turn ([`Columns::in_turn`]).
    pub in_turn: bool,
    /// The columns that have content, in order. There can be fewer than the container can have.
    pub columns: Vec<Rc<Fragmentainer>>,
    /// The extent that the content of every column has, with its floats and footnotes.
    pub used: Vec<f32>,
    /// The floats of every column, in order.
    pub floats: Vec<Vec<(NodeId, FloatSide)>>,
    /// The footnotes of every column, in order: each with the part of it that is there.
    pub notes: Vec<Vec<(NodeId, Rc<Fragmentainer>)>>,
    /// The footnote area of a column, if the page has a style for it.
    pub note_area: Option<FootnoteBox>,
    /// The lines of columns, from the top: the content between two spanners. A container without
    /// spanners has one line, of all the columns and as high as the container.
    pub rows: Vec<ColumnRow>,
    /// The spanners, from the top, laid out for the width of the content box of the container.
    pub spanners: Vec<SpannerPlace>,
}

/// A line of the columns of a container: the columns `first..first + count` of the plan, which
/// start `top` below the top of the content box and are `height` high.
#[derive(Debug, Clone, Copy)]
pub(super) struct ColumnRow {
    pub first: usize,
    pub count: usize,
    pub top: f32,
    pub height: f32,
    /// How high the columns are that the content was cut for: balanced ones can be less high than the container.
    pub cut: f32,
}

/// Where a spanner is: the top of its border box below the top of the content box of the
/// container, and the left margin and the width that it was laid out with (the width of the
/// content box of the container).
#[derive(Debug, Clone, Copy)]
pub(super) struct SpannerPlace {
    pub node: NodeId,
    /// The number of the columns of the lines in front of the spanner.
    pub columns_before: usize,
    pub top: f32,
    pub margin_left: f32,
    pub inline: f32,
}

impl ColumnLayouts {
    /// The last baseline of the container, below the top of its content box: the lowest one of its columns and its spanners.
    fn last_baseline(&self) -> Option<f32> {
        let columns = self.baselines.iter().enumerate().filter_map(|(index, baseline)| {
            let floats = self.floats[index].iter().filter(|placed| placed.side == FloatSide::Top);
            Some(self.plan.row_of(index).0.top + floats.map(|placed| placed.outer).sum::<f32>() + (*baseline)?)
        });
        let spanners = self.plan.spanners.iter().zip(&self.spanner_baselines);
        columns.chain(spanners.filter_map(|(place, baseline)| Some(place.top + (*baseline)?))).reduce(f32::max)
    }
}

impl ColumnPlan {
    /// The plan of no columns.
    pub(super) fn new(width: f32, gap: f32) -> Self {
        ColumnPlan { width, gap, height: 0.0, in_turn: false, columns: vec![], used: vec![], floats: vec![], notes: vec![], note_area: None, rows: vec![], spanners: vec![] }
    }

    /// Adds a line of the columns that were chosen, `top` below the top of the content box and as high as
    /// `height`.
    /// `fills`: the columns are filled in turn, and not balanced.
    fn push_line(&mut self, chosen: ChosenColumns, found: &FragmentPlan, nodes: &LayoutNodes<'_>, top: f32, height: f32, fills: bool) {
        let cut = if fills { height } else { height.min(found.height) };
        self.rows.push(ColumnRow { first: self.columns.len(), count: chosen.columns.len(), top, height, cut });
        self.columns.extend(chosen.columns);
        self.notes.extend(chosen.notes);
        self.used.extend_from_slice(&found.used);
        self.floats.extend(found.floats.iter().map(|boxes| boxes.iter().map(|&(float, side)| (nodes.id_for_box(float), side)).collect()));
    }

    /// How wide the footnotes of a column are.
    pub fn note_width(&self) -> f32 {
        self.note_area.as_ref().map_or(self.width, |area| area.measure.inline_size)
    }

    /// The line that a column is in, and its place in it.
    pub fn row_of(&self, column: usize) -> (&ColumnRow, usize) {
        let row = self
            .rows
            .iter()
            .find(|row| (row.first..row.first + row.count).contains(&column))
            .expect("every column is in a line");
        (row, column - row.first)
    }
}

/// The columns that the kernel has chosen, and the footnotes in each.
struct ChosenColumns {
    columns: Vec<Rc<Fragmentainer>>,
    notes: Vec<Vec<(NodeId, Rc<Fragmentainer>)>>,
}

/// What the layout of one box in a column found out, which the layout of the next column
/// overwrites.
#[derive(Debug, Clone)]
pub(super) struct Snap {
    pub layout: Layout,
    pub measured: Option<(f32, f32)>,
    pub content_shift: f32,
    /// Where the box around the rows is, if the box is a table.
    pub rows_box: super::table::RowsBox,
    pub shape: Vec<LineShape>,
    /// The boxes out of the flow that it is the containing block of.
    pub hoisted: Vec<NodeId>,
    /// The columns that the box has in the column, if it is a container with columns.
    pub columns: Option<Rc<ColumnLayouts>>,
    /// What there is of it, if it is a cell of a table row or an item of a flex or grid container that is cut.
    pub lane: Option<super::lanes::LaneLayout>,
}

impl Snap {
    pub fn of(node: &super::tree::Node) -> Self {
        Snap {
            layout: node.layout,
            measured: node.measured,
            content_shift: node.content_shift,
            rows_box: node.table.as_ref().map(|table| table.rows_box).unwrap_or_default(),
            shape: node.shape.clone(),
            hoisted: node.hoisted.clone(),
            columns: node.columns.as_ref().and_then(|columns| columns.layouts.clone()),
            lane: node.lane_layout().cloned(),
        }
    }
}

/// The layouts of the boxes of the columns of a container, by column.
#[derive(Debug)]
pub(super) struct ColumnLayouts {
    pub plan: Rc<ColumnPlan>,
    pub columns: Vec<HashMap<NodeId, Snap>>,
    /// The last baseline of the text of every column, below its top.
    baselines: Vec<Option<f32>>,
    /// The floats of every column, laid out for the width of a column.
    pub floats: Vec<Vec<super::PlacedFloat>>,
    /// The footnotes of every column (of `plan.notes`), with the layouts of the boxes in the part of each that is there.
    pub notes: Vec<Vec<(FloatBox, HashMap<NodeId, Snap>)>>,
    /// The layouts of the boxes of every spanner (of `plan.spanners`).
    pub spanners: Vec<HashMap<NodeId, Snap>>,
    /// The last baseline of every spanner, below its top.
    spanner_baselines: Vec<Option<f32>>,
    /// The spanners are written in one that cuts nothing.
    pub whole: Fragmentainer,
    /// The static positions in the part of a cell or an item ([`super::statics`]).
    pub unplaced: Vec<(NodeId, f32)>,
}

/// The window that Taffy is shown, to put it back.
pub(super) struct SavedWindow {
    fragmentainer: Option<Rc<Fragmentainer>>,
    windowed: Vec<NodeId>,
    styles: Vec<(NodeId, Option<taffy::Style>, Option<Box<taffy::Style>>, (Windowed, (bool, bool)))>,
}

/// The questions of the kernel about the content of a container, answered for the content laid
/// out for the width of a column.
///
/// (The floats and the footnotes of the content that are for the page are not answered for: the kernel of the page
/// asks about them, for the container as a whole. A cell of a table row has no footnotes of its own: the kernel of what the
/// row is in asks about them.)
struct InColumns<'s, 't, 'a, 'w> {
    service: &'s mut TreeService<'t, 'a, 'w>,
    root: BoxRef,
}

impl InColumns<'_, '_, '_, '_> {
    /// What the page is for the kernel is the content of the container, as wide as a column.
    fn scope(&self, scope: Scope) -> Scope {
        Scope { root: scope.root.or(Some(self.root)), ..scope }
    }
}

impl LayoutService for InColumns<'_, '_, '_, '_> {
    fn take_workspace(&mut self) -> umbruch_paginate::Workspace {
        super::service::take_workspace()
    }

    fn return_workspace(&mut self, workspace: umbruch_paginate::Workspace) {
        super::service::return_workspace(workspace);
    }

    fn extent(&mut self, node: NodeRef, inline: f32) -> f64 {
        self.service.extent_in(self.root, node, inline)
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        self.service.lines_in(self.root, par, from, inline, room)
    }

    fn place_float(&mut self, scope: Scope, float: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedFloat {
        self.service.place_float(self.scope(scope), float, placed, at)
    }

    fn place_box(&mut self, scope: Scope, node: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedBox {
        self.service.place_box(self.scope(scope), node, placed, at)
    }

    fn floats_in(&mut self, scope: Scope, node: BoxRef) -> Vec<PlacedFloat> {
        self.service.floats_in(self.scope(scope), node)
    }

    fn variants(&mut self, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat], extra: u32) -> Vec<Rc<[ParLine]>> {
        self.service.variants_in(self.root, par, from, inline, room, extra)
    }

    fn has_variants(&mut self, par: ParId) -> bool {
        self.service.has_variants(par)
    }

    fn variants_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat], extra: u32) -> Vec<Rc<[ParLine]>> {
        self.service.variants_in(root, par, from, inline, room, extra)
    }

    fn lines_to(&mut self, par: ParId, from: Option<Cut>, to: Cut, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        self.service.lines_to_in(self.root, par, from, to, inline, room)
    }

    fn lines_to_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, to: Cut, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        self.service.lines_to_in(root, par, from, to, inline, room)
    }

    fn float_extent(&mut self, float: BoxRef, inline: f32) -> f64 {
        self.service.float_extent(float, inline)
    }

    fn fragment(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope, room: Room) -> Rc<[Fragment]> {
        self.service.fragment(container, from, self.scope(scope), room)
    }

    fn kept_whole(&mut self, container: BoxRef, scope: Scope) -> Option<f64> {
        self.service.kept_whole(container, self.scope(scope))
    }

    fn content_extent(&mut self, root: BoxRef, inline: f32) -> f64 {
        self.service.content_extent(root, inline)
    }

    fn extent_in(&mut self, root: BoxRef, node: NodeRef, inline: f32) -> f64 {
        self.service.extent_in(root, node, inline)
    }

    fn lines_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        self.service.lines_in(root, par, from, inline, room)
    }

    fn footnote_calls(&self, par: ParId, from: Option<Cut>, to: Option<Cut>) -> Vec<FootnoteCall> {
        self.service.calls_of_paragraph(par, from, to, Some(self.root))
    }

    fn box_footnote_calls(&self, item: usize) -> Vec<FootnoteCall> {
        let tree = &self.service.tree;
        let leaf = tree.content_of(tree.nodes.id_for_box(self.root)).and_then(|inner| inner.leaves[item]);
        self.service.calls_of_leaf(leaf, Some(self.root))
    }

    fn container_footnote_calls(&mut self, container: BoxRef, from: Option<ContainerCut>, to: Option<ContainerCut>, scope: Scope) -> Vec<FootnoteCall> {
        self.service.calls_of_container(container, from, to, self.scope(scope), Some(self.root))
    }

    fn container_calls_footnotes(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope) -> bool {
        self.service.container_calls(container, from, self.scope(scope), Some(self.root))
    }

    fn footnote_part(&mut self, note: BoxRef, start: Position, inline: f32, available: f64, force: bool) -> Option<FootnotePart> {
        self.service.footnote_part(note, start, inline, available, force)
    }

    fn take_notes(&mut self, cut: ContainerCut) -> (Vec<PendingNote>, ContainerCut) {
        let TreeService { note_lists, notes, .. } = &mut *self.service;
        note_lists.take(cut, |note| notes.is_of(note, Some(self.root)))
    }

    fn leave_notes(&mut self, cut: ContainerCut, notes: &[PendingNote]) -> ContainerCut {
        self.service.note_lists.leave(cut, notes)
    }
}

impl UmbruchTree<'_, '_> {
    /// The value of `column-fill`. (The only column of a cell or an item is not balanced.)
    pub(super) fn column_fill(&self, id: NodeId) -> umbruch_paginate::ColumnFill {
        if self.node(id).columns.is_none() {
            return umbruch_paginate::ColumnFill::Auto;
        }
        let fill = self.computed_values.get(self.node(id).entity).map_or(ColumnFill::Balance, |style| style.layout.column_fill);
        match fill {
            ColumnFill::Balance => umbruch_paginate::ColumnFill::Balance,
            ColumnFill::BalanceAll => umbruch_paginate::ColumnFill::BalanceAll,
            ColumnFill::Auto => umbruch_paginate::ColumnFill::Auto,
        }
    }

    /// Finds the multi-column containers: boxes with block or inline content that have a
    /// `column-count` or a `column-width`. Not the root, not tables and not flex or grid
    /// containers, and not boxes with a vertical flow (a column is a fragmentainer of the block
    /// axis of a horizontal flow only).
    pub(super) fn mark_columns(&mut self, root: NodeId) {
        for index in 0..self.nodes.len() {
            let id = self.nodes.id_at(index);
            let node = self.node(id);
            if id == root || node.orthogonal || node.flow.is_vertical() {
                continue;
            }
            if !matches!(node.content, Content::Blocks | Content::Inline) {
                continue;
            }
            let Some(style) = self.computed_values.get(node.entity) else {
                continue;
            };
            if !matches!(style.box_.display, Display::Block | Display::ListItem | Display::InlineBlock) {
                continue;
            }
            if style.layout.column_count == ColumnCount::Auto && style.layout.column_width == ColumnWidth::Auto {
                continue;
            }
            self.node_mut(id).columns = Some(Box::default());
        }
    }

    /// The number of columns, their width and the gap between them, for a container whose
    /// content box is `content_width` wide.
    /// https://www.w3.org/TR/css-multicol-1/#pseudo-algorithm
    pub(super) fn column_geometry(&self, id: NodeId, content_width: f32) -> (usize, f32, f32) {
        if self.node(id).columns.is_none() {
            return (1, content_width, 0.0);
        }
        let content_width = PixelLength(content_width);
        let style = self.computed_values.get(self.node(id).entity);
        let (count, width, gap) = style.map_or((None, None, PixelLength::ZERO), |style| {
            let gap = match style.layout.column_gap {
                GenericSize::Auto | GenericSize::Keyword(_) => style.sizing.font_size,
                GenericSize::LengthPercentage(gap) => gap.absolute(content_width),
            };
            let count = match style.layout.column_count {
                ColumnCount::Auto => None,
                ColumnCount::Count(count) => Some(count),
            };
            let width = match style.layout.column_width {
                ColumnWidth::Auto => None,
                // (a column is not narrower than a pixel)
                ColumnWidth::Length(width) => Some(width.max(PixelLength::ONE)),
            };
            (count, width, gap.max(PixelLength::ZERO))
        });
        let units = |length: PixelLength| i64::from(length.to_subpixels());
        let fits = |width| ((units(content_width) + units(gap)) / (units(width) + units(gap))).max(1) as usize;
        let columns = match (count, width) {
            (Some(count), Some(width)) => count.min(fits(width)),
            (Some(count), None) => count,
            (None, Some(width)) => fits(width),
            (None, None) => 1,
        };
        let remaining = units(content_width).saturating_sub(units(gap).saturating_mul((columns - 1) as i64));
        let width = PixelLength::from_ratio(remaining.max(0), columns as i64);
        (columns, width.to_px(), gap.to_px())
    }

    /// Takes the window off the tree, to put it back with [`Self::restore_window`].
    pub(super) fn save_window(&mut self) -> SavedWindow {
        let styles = self
            .windowed
            .iter()
            .map(|&id| {
                let node = self.node(id);
                (id, node.window_style.clone(), node.window_item.clone(), (node.windowed, node.drops_margins))
            })
            .collect();
        let saved = SavedWindow {
            fragmentainer: self.fragmentainer.clone(),
            windowed: self.windowed.clone(),
            styles,
        };
        self.clear_window();
        saved
    }

    pub(super) fn restore_window(&mut self, saved: SavedWindow) {
        self.clear_window();
        for (id, style, item, windowed) in saved.styles {
            let node = self.node_mut(id);
            (node.window_style, node.window_item) = (style, item);
            (node.windowed, node.drops_margins) = windowed;
            node.window_cache = None;
        }
        self.windowed = saved.windowed;
        self.fragmentainer = saved.fragmentainer;
    }

    /// The columns of a container for a content box of the width, and of the height if it is
    /// definite. `limit` is the greatest height that the columns can have otherwise.
    fn plan_columns(&mut self, id: NodeId, content_width: f32, height: Option<f32>, limit: Option<f32>) -> Rc<ColumnPlan> {
        let key = (content_width.to_bits(), height.map(f32::to_bits), limit.map(f32::to_bits));
        if let Some(plan) = self.node(id).columns.as_ref().and_then(|columns| columns.plans.get(&key)) {
            return plan.clone();
        }
        let flow = self.flow.clone().expect("the flow is known when the columns are chosen");
        let icb_height = self.icb_height;
        // (the question about the content lay it out, and that takes the window off the tree)
        let saved = self.save_window();
        // (and the decisions of the page for the container itself)
        let node = self.node(id);
        let decided = (node.style.clone(), node.item_style.clone(), node.float_width, node.float_clear, node.float_gap);
        let plan = whole_plan(&mut TreeService::new(self, &flow, icb_height), id, content_width, height, limit);
        let node = self.node_mut(id);
        (node.style, node.item_style, node.float_width, node.float_clear, node.float_gap) = decided;
        self.restore_window(saved);
        let plan = Rc::new(plan);
        if let Some(columns) = self.node_mut(id).columns.as_mut() {
            columns.plans.insert(key, plan.clone());
        }
        plan
    }

    /// The height of a container with columns that is split over pages in a layout that is not of
    /// a page (see `compute_columns_layout`).
    const UNPLACED_HEIGHT: f32 = 0.01;

    /// Lays out a container with columns as a leaf: it is as wide as a block is, and as high as its
    /// columns.
    pub(super) fn compute_columns_layout(&mut self, id: NodeId, inputs: LayoutInput) -> taffy::LayoutOutput {
        let style = self.active_style(id).clone();
        // (one with a height is laid out as a whole where there is none of it on a page of its own: it is not split there)
        let is_whole = || self.node(id).is_own_lane() && self.fragmentainer.as_ref().is_none_or(|within| within.lines(id).is_none());
        let splittable = self.node(id).columns.as_ref().is_some_and(|columns| columns.splittable) && !is_whole();
        // (a table row that is not cut is laid out as a whole, and so are the containers in its cells)
        let scope = self.window().map_or(self.layout_scope, |window| window.scope);
        let is_item = self.node(id).span.as_ref().is_some_and(|span| span.scope == scope);
        if splittable && is_item {
            // A container that is split over pages has the height of its fragment on the page. In
            // a layout that is not of a page (the galley, which only gives extents) its height is
            // not used, and nothing in it is laid out.
            let plan = self.fragmentainer.as_ref().and_then(|within| within.columns(id)).cloned();
            let output = compute_leaf_layout(inputs, &style, calc, |_, available| Size {
                width: available.width.into_option().unwrap_or(self.fallback_line_width).max(0.0),
                // (the container has a height in a layout that is not of a page, too, though not its
                // own: with none, its margins would collapse through it, and the gap between it
                // and the box that follows it, which the paginator counts, would be lost)
                height: plan.as_ref().map_or(Self::UNPLACED_HEIGHT, |plan| plan.height),
            });
            if inputs.run_mode == RunMode::PerformLayout {
                if let Some(plan) = plan {
                    self.layout_columns(id, plan);
                }
            }
            return output;
        }
        // the height of the content box, if the container has a height of its own
        let definite = inputs.known_dimensions.height.is_some()
            || style.size.height.maybe_resolve(inputs.parent_size.height, calc).is_some();
        let limit = style.max_size.height.maybe_resolve(inputs.parent_size.height, calc).filter(|_| !definite).map(|limit| {
            let edges = style.padding.resolve_or_zero(inputs.parent_size.width, calc) + style.border.resolve_or_zero(inputs.parent_size.width, calc);
            let inner = if style.box_sizing == taffy::BoxSizing::BorderBox { limit - edges.vertical_axis_sum() } else { limit };
            inner.max(0.0)
        });
        let mut planned = None;
        let mut output = compute_leaf_layout(inputs, &style, calc, |_, available| {
            let width = available.width.into_option().unwrap_or(self.fallback_line_width).max(0.0);
            let height = available.height.into_option().filter(|_| definite).map(|height| height.max(0.0));
            let plan = self.plan_columns(id, width, height, limit);
            let size = Size { width, height: plan.height };
            planned = Some(plan);
            size
        });
        if inputs.run_mode == RunMode::PerformLayout {
            if let Some(plan) = planned {
                let edge = style.padding.resolve_or_zero(inputs.parent_size.width, calc).top
                    + style.border.resolve_or_zero(inputs.parent_size.width, calc).top;
                output.baselines.last = self.layout_columns(id, plan).map(|baseline| edge + baseline);
            }
        }
        output
    }

    /// Lays out every column of the plan, and keeps what it found out for the pass that writes
    /// the positions. Returns the last baseline, below the top of the content box.
    fn layout_columns(&mut self, id: NodeId, plan: Rc<ColumnPlan>) -> Option<f32> {
        let layouts = Rc::new(self.layout_in_columns(id, plan, None));
        let baseline = layouts.last_baseline();
        if let Some(node) = self.node_mut(id).columns.as_mut() {
            node.layouts = Some(layouts);
        }
        baseline
    }

    /// Lays out the content of a box in every column of the plan. The layout of the box itself stays.
    ///
    /// For a cell of a table row that is cut, or an item, `lane` is the room that there is above its content. Its only column is
    /// the cell itself, with its edges at the left and at the right. (A table is its own column, of which the window has a part.)
    pub(super) fn layout_in_columns(&mut self, id: NodeId, plan: Rc<ColumnPlan>, lane: Option<f32>) -> ColumnLayouts {
        let cell = self.node(id).layout;
        let saved = self.save_window();
        let mut columns = vec![];
        let mut baselines = vec![];
        // The floats of the columns are laid out on their own for the width of a column. (The
        // text of a column is laid out below its floats: the layout of the window does not know
        // them.)
        let icb_height = self.icb_height;
        let floats: Vec<Vec<super::PlacedFloat>> = plan
            .floats
            .iter()
            .map(|column| {
                column
                    .iter()
                    .map(|&(float, side)| {
                        let laid_out = self.layout_float(float, plan.width, icb_height);
                        super::PlacedFloat { id: float, side, margin: laid_out.margin, outer: laid_out.outer_height() }
                    })
                    .collect()
            })
            .collect();
        // (the decisions of the page for the container itself stay)
        let below: Vec<NodeId> = if self.side_floats { self.nodes_below(id).into_iter().filter(|&node| node != id).collect() } else { vec![] };
        let mut unplaced = vec![];
        for column in &plan.columns {
            self.enter(column.clone(), id, &below);
            let before = (lane.is_some() && !self.side_floats).then(|| self.snapshot(id));
            // the box of a column: as wide as a column, with nothing around it
            let mut style = self.node(id).style.clone();
            style.size = taffy::Size { width: taffy::Dimension::length(plan.width), height: taffy::Dimension::auto() };
            style.min_size = taffy::Size { width: taffy::style_helpers::auto(), height: taffy::style_helpers::auto() };
            style.max_size = taffy::Size { width: taffy::style_helpers::auto(), height: taffy::style_helpers::auto() };
            let zero = taffy::style::LengthPercentage::length(0.0);
            style.padding = taffy::Rect { left: zero, right: zero, top: zero, bottom: zero };
            style.border = taffy::Rect { left: zero, right: zero, top: zero, bottom: zero };
            let zero_auto = taffy::style::LengthPercentageAuto::length(0.0);
            style.margin = taffy::Rect { left: zero_auto, right: zero_auto, top: zero_auto, bottom: zero_auto };
            style.aspect_ratio = None;
            let mut width = plan.width;
            let is_table = self.node(id).content == Content::Table;
            match lane {
                Some(_) if is_table => width += (cell.padding + cell.border).horizontal_axis_sum(),
                Some(top) => {
                    let length = taffy::style::LengthPercentage::length;
                    style.size.width = taffy::Dimension::auto();
                    style.padding = taffy::Rect { left: length(cell.padding.left), right: length(cell.padding.right), top: length(top), bottom: zero };
                    style.border = taffy::Rect { left: length(cell.border.left), right: length(cell.border.right), top: zero, bottom: zero };
                    width += (cell.padding + cell.border).horizontal_axis_sum();
                }
                None => style.position = taffy::Position::Relative,
            }
            if !is_table {
                let node = self.node_mut(id);
                node.window_style = Some(style);
                node.windowed = Windowed::Changed;
                node.window_cache = None;
            }
            let column_inputs = LayoutInput {
                run_mode: RunMode::PerformLayout,
                sizing_mode: SizingMode::InherentSize,
                axis: RequestedAxis::Both,
                known_dimensions: Size { width: Some(width), height: None },
                known_dimensions_are_definite: Size { width: true, height: false },
                // (the height of the container is not what the percentages in the columns refer to:
                // the extents that the columns were chosen from were made without it)
                parent_size: Size { width: Some(width), height: None },
                available_space: Size {
                    width: AvailableSpace::Definite(width),
                    height: AvailableSpace::MaxContent,
                },
                vertical_margins_are_collapsible: Line::FALSE,
            };
            baselines.push(match (self.node(id).content, lane) {
                (_, Some(_)) => {
                    unplaced = self.layout_in_cell(id, column_inputs);
                    None
                }
                (Content::Inline, None) => self.compute_inline_layout(id, column_inputs).baselines.last,
                _ => {
                    compute_block_layout(self, id, column_inputs, None);
                    self.mirror_in(id, plan.width);
                    self.last_baseline_in(id)
                }
            });
            columns.push(self.snapshot(id));
            if let Some(before) = before {
                self.put_back(id, before);
            }
        }
        // The footnotes of the columns. A note can be in more than one column, and on more than one page.
        let mut notes = vec![];
        for column in &plan.notes {
            let mut placed = vec![];
            for (note, part) in column {
                let laid_out = self.layout_footnote(*note, plan.note_width(), part.clone());
                placed.push((laid_out, self.snapshot(*note)));
            }
            notes.push(placed);
        }
        // the spanners, each laid out on its own for the width of the container
        let mut spanners = vec![];
        let mut spanner_baselines = vec![];
        for place in &plan.spanners {
            self.layout_spanner(place.node, place.inline, icb_height);
            spanner_baselines.push(self.last_baseline(place.node));
            spanners.push(self.snapshot(place.node));
        }
        self.restore_window(saved);
        ColumnLayouts { plan, columns, baselines, floats, notes, spanners, spanner_baselines, whole: Fragmentainer::whole(Window::over(0, u32::MAX)), unplaced }
    }

    /// Lays out the part of the content of a cell that is in the window, with the out-of-flow boxes that the cell is the
    /// containing block of. The others are given back if they are at their static positions.
    fn layout_in_cell(&mut self, id: NodeId, inputs: LayoutInput) -> Vec<(NodeId, f32)> {
        // (the ones that another part of the content has are not in this one)
        self.node_mut(id).hoisted.clear();
        let mut output = match self.node(id).content {
            Content::Inline => self.compute_inline_layout(id, inputs),
            // (the layout of the table as a whole, and the part of it, with the rows that are cut)
            Content::Table => {
                let output = self.compute_child_layout(id, inputs);
                self.node_mut(id).layout.size.height = output.size.height;
                return self.unplaced(&output);
            }
            _ => {
                let output = match self.node(id).style.display {
                    // (an item that is a stack itself)
                    taffy::Display::Flex => {
                        self.set_table_bases(id, inputs);
                        self.lay_out_items(id, inputs, |tree| compute_flexbox_layout(tree, id, inputs))
                    }
                    taffy::Display::Grid => self.lay_out_items(id, inputs, |tree| compute_grid_layout(tree, id, inputs)),
                    _ => compute_block_layout(self, id, inputs, None),
                };
                self.mirror_children(id, output.size.width, inputs.parent_size.width);
                output
            }
        };
        self.adjust_static_positions(id, &mut output, inputs.parent_size.width);
        self.lay_out_positioned(id, &mut output);
        self.mirror_hoisted(id, output.size.width);
        self.unplaced(&output)
    }

    /// Mirrors the in-flow children of a right-to-left container with columns in a column that
    /// is `width` wide (see `Node::mirror_rtl`, [`UmbruchTree::mirror_children`]).
    fn mirror_in(&mut self, id: NodeId, width: f32) {
        if !self.node(id).mirror_rtl {
            return;
        }
        for child in self.window_children(id).collect::<Vec<_>>() {
            let node = self.node_mut(child);
            if node.style.position.is_out_of_flow() || node.style.display == taffy::Display::None {
                continue;
            }
            node.layout.location.x = width - node.layout.location.x - node.layout.size.width;
            let margin = &mut node.layout.margin;
            std::mem::swap(&mut margin.left, &mut margin.right);
        }
    }

    /// The layouts of the boxes that Taffy has just laid out in the window.
    pub(super) fn snapshot(&self, id: NodeId) -> HashMap<NodeId, Snap> {
        let mut snaps = HashMap::default();
        let mut stack = vec![id];
        // (a table is laid out as a whole: the rows that are in another column are left out, but for the ones
        // that every column repeats)
        let mut repeated = vec![];
        let elsewhere = |id: NodeId| {
            let (window, span) = (self.window(), self.node(id).span.as_ref());
            window.zip(span).is_some_and(|(window, span)| span.anchored.is_none() && !window.has(span))
        };
        while let Some(id) = stack.pop() {
            let node = self.node(id);
            snaps.insert(id, Snap::of(node));
            stack.extend(self.window_children(id).filter(|&child| node.content != Content::Blocks || !elsewhere(child)));
            stack.extend(node.hoisted.iter().copied());
            if let Some(table) = &node.table {
                stack.extend(table.boxes.iter().copied().filter(|&part| !elsewhere(part)));
                repeated.extend([self.repeated_header(id), self.repeated_footer(id)].into_iter().flatten());
            }
        }
        repeated.retain(|id| !snaps.contains_key(id));
        while let Some(id) = repeated.pop() {
            let node = self.node(id);
            snaps.insert(id, Snap::of(node));
            repeated.extend(self.nodes.children(id).chain(node.hoisted.iter().copied()));
            repeated.extend(node.table.iter().flat_map(|table| table.boxes.iter().copied()));
        }
        snaps
    }
}

/// The storage of the plans that the kernel writes: a plan is turned into a [`ColumnPlan`] at once, and its
/// storage serves the next one. (The plans of the containers in a container are made while its own is, so
/// there can be more than one.)
fn with_plan<R>(run: impl FnOnce(&mut FragmentPlan) -> R) -> R {
    thread_local! {
        static PLANS: std::cell::RefCell<Vec<FragmentPlan>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let mut found = PLANS.with_borrow_mut(Vec::pop).unwrap_or_default();
    let result = run(&mut found);
    PLANS.with_borrow_mut(|plans| plans.push(found));
    result
}

/// A container whose columns are chosen.
struct Container<'s, 't, 'a, 'w> {
    service: &'s mut TreeService<'t, 'a, 'w>,
    root: BoxRef,
    inner: Rc<Inner>,
    columns: Columns,
    /// The gap between two columns.
    gap: f32,
    /// See [`ColumnPlan::note_area`].
    note_area: Option<FootnoteBox>,
}

impl<'s, 't, 'a, 'w> Container<'s, 't, 'a, 'w> {
    /// How high one column is that has all of the content from `from` on, if there may be floats in it. (The height of the
    /// content is without them otherwise.)
    fn height_with_floats(&mut self, length: usize, from: Option<ContainerCut>) -> f32 {
        if !self.service.tree.side_floats {
            return 0.0;
        }
        let fill = std::mem::replace(&mut self.columns.fill, umbruch_paginate::ColumnFill::Auto);
        let height = with_plan(|found| {
            self.choose(length, from, ColumnRoom::Fixed((1 << 24) as f32), found);
            found.used.first().copied().unwrap_or(0.0)
        });
        self.columns.fill = fill;
        height
    }

    /// `height` is the height of the columns, if the container has one. `beside`: whether the container is as
    /// wide as it is because of the floats beside it. `in_turn`: see [`Columns::in_turn`].
    fn new(service: &'s mut TreeService<'t, 'a, 'w>, id: NodeId, content_width: f32, height: Option<f32>, beside: bool, in_turn: bool) -> Self {
        let tree = &*service.tree;
        let (count, inline, gap) = tree.column_geometry(id, content_width);
        let inner = tree.content_of(id).expect("the content of a container with columns is a flow");
        let root = tree.nodes.box_ref(id);
        let has_notes = service.notes.has(Some(root));
        let note_area = if has_notes { service.notes.column_area(inline, service.icb_height) } else { None };
        let footnote_area = has_notes.then(|| match &note_area {
            Some(area) => area.measure,
            None => FootnoteArea { inline_size: inline, ..FootnoteArea::default() },
        });
        let columns = Columns { count, inline, fill: tree.column_fill(id), in_turn, footnote_area };
        if tree.node(id).columns.is_some() {
            service.set_columns(root, inline, ColumnsAsked { count, height, beside, page: None });
        }
        Container { service, root, inner, columns, gap, note_area }
    }

    /// Chooses the columns that have the first `length` items of the content from `from` on.
    fn choose(&mut self, length: usize, from: Option<ContainerCut>, room: ColumnRoom, found: &mut FragmentPlan) -> ChosenColumns {
        let Container { root, ref inner, columns, .. } = *self;
        let variants = self.service.tree.variants_config;
        let content = umbruch_paginate::Content { items: &inner.items[..length], repeats: &inner.repeats, numbering: &inner.numbering };
        plan_columns(&mut InColumns { service: self.service, root }, content, columns, from, room, variants, found);
        let flow = Flowing { items: &inner.items, leaves: &inner.leaves, scope: Scope { root: Some(root), inline: columns.inline } };
        // The end of a line in front of a spanner is behind the break that stands in its place: a column
        // ends in front of the item behind the break that ends it, which the break is not part of.
        let behind = |end: Position| match end {
            Position::Item(item) if item >= length && length < inner.items.len() => Position::Item(length + 1),
            end => end,
        };
        let mut fragmentainers = vec![];
        for (index, &(start, end)) in found.columns.iter().enumerate() {
            let chosen = Chosen {
                start,
                end: behind(end),
                block_size: found.block_size,
                choices: found.choices.get(index),
                beside: found.beside.get(index),
                fragments: found.fragments.get(index),
            };
            let mut column = self.service.fragmentainer(flow, chosen);
            // (even where the break is the last item of the content)
            column.window.end = column.window.end.min(length as u32);
            fragmentainers.push(Rc::new(column));
        }
        let inline = columns.footnote_area.map_or(columns.inline, |area| area.inline_size);
        let notes = found.notes.iter().map(|column| {
            let part = |note: &umbruch_paginate::FootnoteFragment| {
                (self.service.tree.nodes.id_for_box(note.note), Rc::new(self.service.note_part(*note, inline)))
            };
            column.iter().map(part).collect()
        });
        ChosenColumns { columns: fragmentainers, notes: notes.collect() }
    }
}

/// Chooses the columns of a container that is not split, or of the row that it is, from its content. The
/// spanners split the content into lines of columns, which are balanced each on their
/// own; the spanners are between them, laid out for the width of the container
/// (`content_width`). With a height of the container, the last line has what the lines and the
/// spanners in front of it leave; and with a `limit`, the columns of it are no higher than that. (Columns that are filled in
/// turn are as high as they can be.)
fn whole_plan(service: &mut TreeService<'_, '_, '_>, id: NodeId, content_width: f32, height: Option<f32>, limit: Option<f32>) -> ColumnPlan {
    let mut container = Container::new(service, id, content_width, height, false, false);
    let (inner, columns) = (container.inner.clone(), container.columns);
    let mut plan = ColumnPlan { note_area: container.note_area.clone(), ..ColumnPlan::new(columns.inline, container.gap) };
    // The lines and the spanners, from the top. The margins of two spanners that have no line
    // between them collapse; a line starts a formatting context, so nothing else collapses.
    let mut top = 0.0f32;
    // the bottom margin of the spanner in front, if nothing is behind it yet
    let mut open_margin: Option<f32> = None;
    let mut start = 0;
    let lines = inner.spanners.iter().map(|&(at, node)| (at as usize, Some(node))).chain([(inner.items.len(), None)]);
    for (end, spanner) in lines {
        if end > start {
            top += open_margin.take().unwrap_or(0.0);
            let from = (start > 0).then(|| inner.numbering.cut(Position::Item(start)));
            // with a height, the last line is as high as the rest of the container
            let line_height = height.filter(|_| spanner.is_none()).map(|height| (height - top).max(0.0));
            let line_limit = limit.filter(|_| spanner.is_none()).map(|limit| (limit - top).max(0.0));
            let fills = spanner.is_none() && container.service.tree.column_fill(id) == umbruch_paginate::ColumnFill::Auto;
            let room = match line_height.or(line_limit.filter(|_| fills)) {
                Some(height) => ColumnRoom::Fixed(height),
                None => {
                    let content = container.service.content_height(container.root, columns.inline);
                    ColumnRoom::Content { content: content.max(container.height_with_floats(end, from)) }
                }
            };
            top += with_plan(|found| {
                let mut chosen = container.choose(end, from, room, found);
                let limit = line_limit.filter(|&limit| found.height > limit);
                if let Some(limit) = limit.filter(|_| !fills) {
                    chosen = container.choose(end, from, ColumnRoom::Fixed(limit), found);
                }
                // (what does not fit is below the last column)
                let height = line_height.or(limit).unwrap_or(found.height);
                plan.push_line(chosen, found, &container.service.tree.nodes, top, height, fills);
                height
            });
        }
        if let Some(node) = spanner {
            let tree = &mut *container.service.tree;
            let laid_out = tree.layout_spanner(node, content_width, tree.icb_height);
            let margin_top = laid_out.margin.top;
            top += match open_margin.take() {
                Some(before) => collapse(before, margin_top),
                None => margin_top,
            };
            plan.spanners.push(SpannerPlace { node, columns_before: plan.columns.len(), top, margin_left: laid_out.margin.left, inline: content_width });
            top += laid_out.size.height;
            open_margin = Some(laid_out.margin.bottom);
        }
        start = end + 1;
    }
    top += open_margin.unwrap_or(0.0);
    plan.height = height.unwrap_or(top);
    plan
}

/// Two margins that collapse: the largest of the positive ones and the most negative of the
/// negative ones, added.
fn collapse(a: f32, b: f32) -> f32 {
    a.max(b).max(0.0) + a.min(b).min(0.0)
}

/// The fragment of a container that starts at `from` and has the `room` on a page or in a column, as
/// the layout service answers the kernel about it, and its columns. `edges` are the ones that the container
/// has where it is laid out: the fragment has the padding and the border at the top if the container starts in it,
/// and the ones at the bottom if it ends in it. `beside`: whether it is beside floats. `in_turn`: see
/// [`Columns::in_turn`].
pub(super) fn fragment_plan(
    service: &mut TreeService<'_, '_, '_>,
    id: NodeId,
    edges: ContainerEdges,
    from: Option<ContainerCut>,
    room: Room,
    beside: bool,
    in_turn: bool,
) -> (Fragment, Rc<ColumnPlan>) {
    let mut container = Container::new(service, id, edges.width, None, beside, in_turn);
    let length = container.inner.items.len();
    let top = if from.is_none() { edges.top } else { 0.0 };
    let available = room.available as f32 - top;
    with_plan(|found| {
        let of_columns = ColumnRoom::Fragment { available, fresh: room.fresh as f32, bottom: edges.bottom, page_breaks: room.page_breaks };
        let mut columns = container.choose(length, from, of_columns, found);
        if room.last && found.end.is_some() {
            columns = container.choose(length, from, ColumnRoom::Fixed((available - edges.bottom).max(0.0)), found);
        }
        let mut plan = ColumnPlan { note_area: container.note_area.clone(), ..ColumnPlan::new(container.columns.inline, container.gap) };
        plan.push_line(columns, found, &container.service.tree.nodes, 0.0, found.height, true);
        (plan.height, plan.in_turn) = (found.height, found.in_turn);
        let bottom = if found.end.is_none() { edges.bottom } else { 0.0 };
        let fragment = Fragment {
            end: found.end,
            used: f64::from(found.height + top + bottom),
            end_kind: found.end_kind,
            end_level: found.end_level,
            floats_left: found.floats_left,
            orphan_violation: found.orphan_violation,
            widow_violation: found.widow_violation,
            avoid_violation: found.avoid_violation,
            footnotes: found.footnotes,
        };
        (fragment, Rc::new(plan))
    })
}
