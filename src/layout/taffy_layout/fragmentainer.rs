//! Fragmentainers: the pages, and the columns of the containers with columns.
//!
//! For the layout and for the writer a page and a column are the same thing. A [`Fragmentainer`] has a
//! part of a flow (the one of the document, or the one of the content of a container), which Taffy is shown
//! through a [`Window`], and it can start and end inside of containers that are split. What it has of
//! these is a [`Part`]: columns, which are fragmentainers again, or the lanes of a table row or of a grid or a flex container. So
//! a page is a tree of fragmentainers, as deep as the containers in it are.
//!
//! The kernel has chosen all of it. [`TreeService::fragmentainer`] makes a fragmentainer from what it chose, for
//! a page and for a column. Then [`UmbruchTree::enter`] lays the boxes out as the fragmentainer has them, and the
//! [`Writer`](super::Writer) places them.
//!
//! What is only true for pages is not here: the footnotes and the floats of a page, its name, and
//! the breaks to a left or a right page are matters of the loop over the pages, and the balancing of columns is
//! one of [`umbruch_paginate::plan_columns`].

use super::beside::Decisions;
use super::columns::{ColumnPlan, Snap};
use super::heights::Fitted;
use super::lines::LinesPlan;
use super::paginate;
use super::rows::{RowPart, RowsPlan};
use super::service::TreeService;
use super::table::{RowsBox, TableStructure};
use super::tree::{LayoutNodes, Node, node_id};
use super::window::{Leading, Window};
use crate::style::properties::specified::CaptionSide;
use rustc_hash::FxHashMap as HashMap;
use std::rc::Rc;
use taffy::tree::{Layout, NodeId};
use umbruch_paginate::{Beside, Choice, ContainerCut, Item, PageFragment, Position, Scope};

/// A page or a column.
#[derive(Debug)]
pub(super) struct Fragmentainer {
    /// The part of the flow that it has.
    pub window: Window,
    /// The height that its content was chosen for.
    pub block_size: f32,
    /// The ways to break its paragraphs that are not the first, by paragraph.
    pub variants: HashMap<NodeId, usize>,
    /// What it does because of the floats beside its text.
    pub decisions: Decisions,
    /// What it has of the containers in it that can be split.
    pub parts: HashMap<NodeId, Part>,
    /// The table rows in it that are split together, if they are cut: the part that they are in, and which of its rows each is.
    rows: HashMap<NodeId, (Rc<RowsPlan>, usize)>,
    /// The sizes of boxes that are the ones of the layout as a whole ([`super::flow::Fit`]).
    pub fitted: Rc<HashMap<NodeId, Fitted>>,
}

/// What a fragmentainer has of a container that can be split.
#[derive(Debug, Clone)]
pub(super) enum Part {
    /// The columns of a fragment of a container with columns.
    Columns(Rc<ColumnPlan>),
    /// The rows of a table that are split together, by the first of them, if they are cut. (Ones that are not have no part: they
    /// are there as a whole.)
    Rows(Rc<RowsPlan>),
    /// The items of a grid or a flex container that is cut.
    Lines(Rc<LinesPlan>),
}

impl Fragmentainer {
    /// One that has a window of a flow and splits nothing in it.
    pub fn whole(window: Window) -> Self {
        Fragmentainer {
            window,
            block_size: 0.0,
            variants: HashMap::default(),
            decisions: vec![],
            parts: HashMap::default(),
            rows: HashMap::default(),
            fitted: Rc::default(),
        }
    }

    /// What it has of a grid or a flex container, if the container is cut.
    pub fn lines(&self, id: NodeId) -> Option<&Rc<LinesPlan>> {
        match self.parts.get(&id) {
            Some(Part::Lines(plan)) => Some(plan),
            _ => None,
        }
    }

    pub fn columns(&self, id: NodeId) -> Option<&Rc<ColumnPlan>> {
        match self.parts.get(&id) {
            Some(Part::Columns(plan)) => Some(plan),
            _ => None,
        }
    }

    /// What it has of a table row and of the ones that are split together with it, if these are cut.
    pub fn row(&self, id: NodeId) -> Option<(&Rc<RowsPlan>, &RowPart)> {
        self.rows.get(&id).map(|(plan, row)| (plan, &plan.rows[*row]))
    }

    /// Whether rows of this height are repeated in it: they are not more than a quarter of it (CSS
    /// Tables 3, 6.2; the kernel has the same rule).
    pub fn repeats(&self, height: f32) -> bool {
        f64::from(height) * 4.0 <= f64::from(self.block_size)
    }
}

/// The boxes of a fragmentainer as they are laid out, for what it has of the tables: a table is laid out as a
/// whole, and the part of it is cut from the layout.
pub(super) struct Cutting<'c, 'w> {
    pub nodes: &'c LayoutNodes<'w>,
    pub within: &'c Fragmentainer,
    /// The layouts of the boxes that are not the ones that the nodes have.
    pub overlay: Option<&'c HashMap<NodeId, Snap>>,
}

impl Cutting<'_, '_> {
    fn layout_of(&self, id: NodeId) -> &Layout {
        self.overlay.and_then(|overlay| overlay.get(&id)).map_or(&self.nodes[id].layout, |snap| &snap.layout)
    }

    /// Where the box around the rows of a table is in the layout of it.
    pub fn rows_box(&self, node: &Node) -> RowsBox {
        match self.overlay.and_then(|overlay| overlay.get(&node_id(node.entity))) {
            Some(snap) => snap.rows_box,
            None => node.table.as_ref().map(|table| table.rows_box).unwrap_or_default(),
        }
    }

    /// The part of a kid of a table or of a row group: where it starts and ends in the layout of the
    /// table, relative to the kid, and by how much it is higher in the fragmentainer.
    fn kid_part(&self, id: NodeId) -> (f32, f32, f32) {
        let kid = &self.nodes[id];
        let height = self.layout_of(id).size.height;
        if kid.span.as_ref().is_some_and(|span| span.is_of_table()) {
            self.fragment_parts(kid, height)
        } else if let Some(plan) = self.within.row(id).map(|(plan, _)| plan).filter(|plan| plan.first == id) {
            // (the first of the rows says it for all of them)
            (0.0, height, plan.height - self.rows_height(plan))
        } else {
            (0.0, height, 0.0)
        }
    }

    /// [`Self::table_fragment`] and by how much the rows that are cut make it higher.
    fn fragment_parts(&self, node: &Node, full: f32) -> (f32, f32, f32) {
        let window = &self.within.window;
        let Some(span) = node.span.as_ref() else {
            return (0.0, full, 0.0);
        };
        let has_items = |id: &NodeId| self.nodes[*id].span.as_ref().is_some_and(|span| window.has(span));
        let kids: Vec<NodeId> = span.kids.iter().copied().filter(has_items).collect();
        let (Some(&first), Some(&last)) = (kids.first(), kids.last()) else {
            // (a page of floats that is between two of its rows, or inside of one, has nothing of a table)
            let nothing = window.start == window.end && window.open_at_start(span);
            return (0.0, if nothing { 0.0 } else { full }, 0.0);
        };
        let extra: f32 = kids.iter().map(|&id| self.kid_part(id).2).sum();
        // A break between the captions of a table and its rows is outside of the box around the rows,
        // which has the border and the padding.
        let rows = node.table.as_ref().map(|table| (table, self.rows_box(node)));
        let starts_rows = rows.filter(|(table, _)| table.starts_in(window) && !table.captions(CaptionSide::Top).contains(&first));
        let ends_rows = rows.filter(|(table, _)| table.ends_in(window) && !table.captions(CaptionSide::Bottom).contains(&last));
        let top = match starts_rows {
            _ if !window.open_at_start(span) => 0.0,
            Some((_, rows)) => rows.top,
            None => {
                // (the margin of a caption behind a forced break is kept)
                let margin = match window.leading {
                    Leading::Gap(gap) if rows.is_some_and(|(table, _)| table.is_caption(first)) => gap,
                    _ => 0.0,
                };
                self.layout_of(first).location.y + self.kid_part(first).0 - margin
            }
        };
        let bottom = match ends_rows {
            _ if !window.open_at_end(span) => full,
            Some((_, rows)) => rows.bottom,
            None => self.layout_of(last).location.y + self.kid_part(last).1,
        };
        (top, bottom, extra)
    }

    /// The part of a table or a row group, as the top and the bottom of it relative to the top of the box.
    /// `full` is the height of the box as a whole. The rows that are cut have the height that their part
    /// has.
    pub fn table_fragment(&self, node: &Node, full: f32) -> (f32, f32) {
        let (top, bottom, extra) = self.fragment_parts(node, full);
        (top, bottom + extra)
    }

    /// The part of the box around the rows of a table, of which the page has a part that is open at its start
    /// and at its end or not. `None` if the page has only captions of the table.
    pub fn rows_part(&self, node: &Node, table: &TableStructure, open: (bool, bool)) -> Option<RowsPart> {
        let (window, rows) = (&self.within.window, self.rows_box(node));
        if open == (false, false) {
            return Some(RowsPart { above: rows.top, below: rows.full - rows.bottom, open });
        }
        if !table.has_rows_in(window) {
            return None;
        }
        let (top, bottom, _) = self.fragment_parts(node, rows.full);
        let open = (open.0 && !table.starts_in(window), open.1 && !table.ends_in(window));
        Some(RowsPart {
            above: if open.0 { 0.0 } else { rows.top - top },
            below: if open.1 { 0.0 } else { bottom - rows.bottom },
            open,
        })
    }

    /// By how much the part of a kid of a table is higher than the layout of it as a whole: what the boxes
    /// behind it are moved down by.
    pub fn part_extra(&self, id: NodeId) -> f32 {
        self.kid_part(id).2
    }

    /// How high the rows are together of which there is a part, in the layout of the table.
    fn rows_height(&self, plan: &RowsPlan) -> f32 {
        let last = self.layout_of(plan.last);
        last.location.y + last.size.height - self.layout_of(plan.first).location.y
    }

    /// How much further down a kid of a table is than the layout of the table has it, if it is one of several rows that are cut: more
    /// than what the boxes in front of it are higher by.
    pub fn row_shift(&self, id: NodeId) -> f32 {
        let Some((plan, row)) = self.within.row(id) else { return 0.0 };
        let y = self.layout_of(id).location.y - self.layout_of(plan.first).location.y;
        let extra = if plan.first == id { 0.0 } else { self.part_extra(plan.first) };
        row.place.map_or(0.0, |place| place.y) - y - extra
    }
}

/// The part of the box around the rows of a table on a page.
#[derive(Debug, Clone, Copy)]
pub(super) struct RowsPart {
    /// The height of the captions on the page above the box and below it.
    pub above: f32,
    pub below: f32,
    /// Whether the box goes on over the start and over the end of the page. (The table does so, too, if only
    /// captions of it are on the other page.)
    pub open: (bool, bool),
}

/// The flow that fragmentainers are chosen from.
#[derive(Clone, Copy)]
pub(super) struct Flowing<'f> {
    pub items: &'f [Item],
    pub leaves: &'f [Option<NodeId>],
    /// What the flow is laid out in: the container whose content it is (`None` for the document), and
    /// the width of a fragmentainer.
    pub scope: Scope,
}

/// What the kernel has chosen for a fragmentainer.
#[derive(Clone, Copy)]
pub(super) struct Chosen<'c> {
    pub start: Position,
    pub end: Position,
    pub block_size: f32,
    pub choices: &'c [Choice],
    pub beside: &'c [Beside],
    pub fragments: &'c [PageFragment],
}

impl TreeService<'_, '_, '_> {
    /// A page or a column, from what the kernel has chosen for it.
    pub fn fragmentainer(&mut self, flow: Flowing<'_>, chosen: Chosen<'_>) -> Fragmentainer {
        let Flowing { items, leaves, scope } = flow;
        // (what the kernel calls a page is a column if the flow is the one of a container)
        let inside = |found: Scope| Scope { root: found.root.or(scope.root), ..found };
        let container = scope.root.map(|root| self.tree.nodes.id_for_box(root));
        let mut window = paginate::window(items, leaves, container, chosen.start, chosen.end, |item| match items[item] {
            Item::Gap { node } => self.extent_of(scope, node) as f32,
            _ => 0.0,
        });
        let margin_outside = || container.and_then(|id| self.tree.content_of(id)).is_some_and(|inner| inner.margin_outside);
        if chosen.start == Position::Item(0) && margin_outside() {
            window.leading = Leading::Discard;
        }
        let variants = chosen
            .choices
            .iter()
            .filter_map(|choice| leaves.get(choice.item).copied().flatten().map(|node| (node, choice.variant)))
            .collect();
        let beside: Vec<Beside> = chosen.beside.iter().map(|entry| Beside { scope: inside(entry.scope), ..*entry }).collect();
        let decisions = self.decisions(items, &beside);
        let mut parts: HashMap<NodeId, Part> = chosen
            .fragments
            .iter()
            .filter_map(|fragment| {
                let fragment = PageFragment { scope: inside(fragment.scope), ..*fragment };
                Some((self.tree.nodes.id_for_box(fragment.container), self.part_of(&fragment)?))
            })
            .collect();
        // (a page of floats ends where it starts, so the kernel has chosen no fragment of the container that it is in)
        if let (true, Position::InContainer { item, cut }) = (chosen.start == chosen.end, chosen.start) {
            if let Some(id) = leaves[item] {
                parts.insert(id, self.empty_part(id, cut));
            }
        }
        let mut rows = HashMap::default();
        for part in parts.values() {
            if let Part::Rows(plan) = part {
                rows.extend(plan.rows.iter().enumerate().map(|(index, row)| (row.node, (plan.clone(), index))));
            }
        }
        let fitted = self.with_containers(scope, |containers| containers.fitted.clone());
        Fragmentainer { window, block_size: chosen.block_size, variants, decisions, parts, rows, fitted }
    }

    /// The part of a container that has nothing of its content: what a page of floats that is inside of the
    /// container (at `cut`) has. The box goes on there, as the ones around it do.
    fn empty_part(&self, id: NodeId, cut: ContainerCut) -> Part {
        let node = self.tree.node(id);
        if node.columns.is_some() {
            Part::Columns(Rc::new(ColumnPlan::new(0.0, 0.0)))
        } else if node.rows.is_some() {
            self.empty_rows(id, cut)
        } else {
            self.empty_lines()
        }
    }
}
