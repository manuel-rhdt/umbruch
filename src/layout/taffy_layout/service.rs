//! The layout service: answers the questions of the pagination kernel.
//!
//! For a width of a page it lays out the whole box tree once, as a galley, and reads the extents
//! of the boxes and gaps of the flow from it (see [`super::flow`]). The lines of a paragraph are
//! what the line breaker makes of the paragraph for the width that the galley gave it, and of
//! the rest of it for the width of a page that continues it. Both are cached by the width that
//! was asked for. There are no width classes.
//!
//! A box that is laid out for a width of its own (a column, a table on a page of another width) is
//! asked for as a subtree ([`super::subtree`]): the box is laid out alone with a definite width
//! of its content box, and the extents and the lines inside it are read from that layout. The
//! answers are cached by the box and the width.
//!
//! The pages themselves are not laid out from the galleys. Once the pages are chosen, every page
//! is laid out for its own width and height ([`super::window`]).

use super::columns::ColumnPlan;
use super::flow::{Anchor, Flow};
use super::fragmentainer::{Fragmentainer, Part};
use super::lanes::RowSize;
use super::tree::{UmbruchTree, LineCut, lines_from, lines_until, variants_from};
use crate::layout::inline::{InlineView, LineShape};
use crate::style::properties::computed::PixelLength;
use rustc_hash::FxHashMap as HashMap;
use umbruch_paginate::{
    BoxRef, BreakLevel, ContainerCut, ContainerFloat, Cut, CutLists, FootnoteCall, FootnotePart, FootnotePolicy, Fragment, Item, Kernel,
    LayoutService, NodeRef, PageFragment, PageSpec, PageTable, ParId, ParLine, PlacedBox, PlacedFloat, Places, Position, Problem,
    Room, Scope,
};
use std::rc::Rc;
use taffy::geometry::Size;
use taffy::style::AvailableSpace;
use taffy::tree::NodeId;

/// The document laid out for one width of a page.
pub(super) struct Galley {
    root_margin: (f32, f32),
    /// The extents of the boxes and gaps of the flow.
    extents: Vec<f64>,
    /// The width and the indent that the lines of every paragraph were broken for.
    pub lines: HashMap<NodeId, (f32, f32)>,
    /// The floats beside the text, and the boxes beside them.
    pub geometry: Rc<super::beside::Geometry>,
    /// The containers that can be split over pages.
    containers: Containers,
}

/// What a container that is split over pages is in a galley: the width of its content box, and the
/// padding and the border at its top and at its bottom.
#[derive(Debug, Clone, Copy)]
pub(super) struct ContainerEdges {
    pub width: f32,
    pub top: f32,
    pub bottom: f32,
    /// How high the content is, for a cell that is not split.
    pub content: f32,
}

/// The containers of a flow for one layout of it.
#[derive(Default)]
pub(super) struct Containers {
    /// The size of the pages, or about the one of the columns, that the flow is on.
    pub page: (f32, f32),
    /// The edges of the containers, and of the cells of the table rows that can be split.
    pub edges: HashMap<NodeId, ContainerEdges>,
    /// The heights of these rows.
    pub rows: HashMap<NodeId, RowSize>,
    /// Where the grids and the flex containers can be cut.
    pub cuts: HashMap<NodeId, Rc<super::rows::RowCuts>>,
}

/// A box laid out for one width of its content box.
pub(super) struct Subtree {
    /// The block size of the content box of the root.
    pub content_extent: f64,
    /// The extents of the boxes and gaps of the flow inside the box.
    extents: HashMap<u32, f64>,
    /// The width and the indent that the lines of the paragraphs inside the box were broken for.
    pub lines: HashMap<NodeId, (f32, f32)>,
    /// The floats beside the text inside the box, and the boxes beside them.
    pub geometry: Rc<super::beside::Geometry>,
    pub(super) containers: Containers,
    /// The inline contexts of the paragraphs with `inline-block` boxes inside the box, as the
    /// boxes were sized for this width.
    inline_contexts: HashMap<NodeId, crate::layout::inline::ParagraphCopy>,
}

type NoteCuts = Rc<[(FootnotePart, bool)]>;

pub(super) struct TreeService<'t, 'a, 'w> {
    pub tree: &'t mut UmbruchTree<'a, 'w>,
    pub flow: &'t Flow,
    /// The height of the initial containing block of a galley.
    pub icb_height: f32,
    galleys: HashMap<u32, Rc<Galley>>,
    /// The heights of the boxes with floats in them, by the box and the width.
    pub(super) context_heights: HashMap<(u32, u32), f32>,
    /// The numbers of the shapes that the floats beside the text give the lines of paragraphs.
    shapes: HashMap<Vec<(i32, i32)>, u32>,
    /// The lines of a paragraph, by the paragraph, the cut, the width and the shape.
    lines: HashMap<(u32, Option<u32>, u32, u32), Rc<[ParLine]>>,
    /// The ways to break a paragraph, by the paragraph, the cut, the width, the shape and how many
    /// lines more or fewer are asked for.
    variants: HashMap<(u32, Option<u32>, u32, u32, u32), Vec<Rc<[ParLine]>>>,
    /// By the root and the content width that were asked for.
    subtrees: HashMap<(u32, u32), Rc<Subtree>>,
    subtree_lines: HashMap<(u32, u32, Option<u32>, u32, u32), Rc<[ParLine]>>,
    subtree_variants: HashMap<(u32, u32, Option<u32>, u32, u32, u32), Vec<Rc<[ParLine]>>>,
    /// Footnotes by paragraph, in call order. Each call belongs to the line that reaches
    /// its first character, regardless of which line breaking was chosen.
    footnotes: HashMap<ParId, Vec<(usize, FootnoteCall)>>,
    /// The calls of the footnotes in the text of a box (its entity), by the break point in front of
    /// them. The calls of the paragraphs of the flow are in `footnotes`, too.
    node_calls: HashMap<u32, Vec<(usize, FootnoteCall)>>,
    note_flows: HashMap<BoxRef, Rc<Flow>>,
    note_galleys: HashMap<(BoxRef, u32), Rc<Galley>>,
    note_cuts: HashMap<(BoxRef, u32, Position), NoteCuts>,
    /// The extent of a float on a page, by the float and the width of the page.
    floats: HashMap<(u32, u32), f64>,
    /// What the kernel was told about the fragments of the containers.
    fragments: HashMap<FragmentKey, Fragments>,
    /// The fragments of containers with columns that are the same in more rooms than the one that was asked about.
    known: HashMap<KnownKey, Vec<Known>>,
    /// The containers whose columns were asked about, by the container and the width of a column. (A cell of a
    /// table row that can be split is one with one column.)
    columns: HashMap<(u32, u32), ColumnsAsked>,
    /// Where the lanes of the table rows are at the cuts of the rows ([`super::lanes`]), and the places that they can
    /// be cut at, by container.
    pub(super) cut_lists: CutLists,
    pub(super) places: HashMap<NodeId, Rc<Places>>,
    /// The greatest offset that a container is cut at (0 if it is not known yet).
    pub(super) offsets: u32,
}

/// What is known about the columns of a container before its content is asked about.
#[derive(Debug, Clone, Copy)]
pub(super) struct ColumnsAsked {
    pub count: usize,
    /// How high the columns are, if the container has a height.
    pub height: Option<f32>,
    /// Whether they are as wide as they are because the container is beside floats.
    pub beside: bool,
    /// The size of the page or the column that the row is on, for a cell of it.
    pub page: Option<(f32, f32)>,
}

/// What the kernel asks about the fragments of a container with: the container, where the fragment
/// starts, what the container is laid out in (the box, and the bits of the width), the room, and whether it is
/// beside floats. (The room of a fresh page is 0 where it does not matter: only the rows of tables depend on it.)
type FragmentKey = (u32, Option<ContainerCut>, (Option<u32>, u32), (u64, u64, bool, bool), bool);

/// A [`FragmentKey`] without the room, but for the one of a fresh page and for whether page breaks count.
type KnownKey = (u32, Option<ContainerCut>, (Option<u32>, u32), (u64, bool), bool);

/// A fragment of a container that breaks no rule and is the same in all rooms that it fits in, up to the highest.
struct Known {
    highest: f64,
    fragment: Fragment,
    plan: Rc<ColumnPlan>,
}

impl Known {
    /// Whether it is the fragment for a room. (Where it only just fits, that is for the kernel to say. The
    /// last page or column has all that is left of the container.)
    fn holds(&self, room: Room) -> bool {
        let fits = self.fragment.used + 0.01 <= room.available && room.available <= self.highest;
        fits && (self.fragment.end.is_none() || !room.last)
    }
}

/// The answer to a question about the fragments of a container, and what the page that takes one of them has of the
/// container, if the fragment does not say it (it does for a grid, and for a table row that is not cut).
#[derive(Clone)]
pub(super) struct Fragments {
    pub list: Rc<[Fragment]>,
    pub parts: Rc<[Option<Part>]>,
}

/// How many items of a container are looked at together for a call of a footnote.
const ITEMS_AT_A_TIME: u32 = 16;

impl<'t, 'a, 'w> TreeService<'t, 'a, 'w> {
    /// The extent of a line of the first paragraph of a container with columns: by how much the
    /// room of a fragment is made less to find the fragments that end earlier. 0 if it has none.
    fn line_step(&mut self, container: NodeId, content_width: f32) -> f64 {
        let (_, width, _) = self.tree.column_geometry(container, content_width);
        let paragraph = self.tree.content_of(container).and_then(|inner| {
            inner.items.iter().find_map(|item| match item {
                Item::Paragraph { id, .. } => Some(*id),
                _ => None,
            })
        });
        let Some(paragraph) = paragraph else {
            return 0.0;
        };
        let root = self.tree.nodes.box_ref(container);
        let lines = LayoutService::lines_in(self, root, paragraph, None, width, &[]);
        lines.first().map_or(0.0, |line| line.extent)
    }

    /// The fragments that a container can have in the room of a page or of a column that it is laid
    /// out in (see [`LayoutService::fragment`]).
    fn fragments_of(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope, room: Room) -> Fragments {
        let id = self.tree.nodes.id_for_box(container);
        // (a grid or a flex container)
        if let Some(cuts) = self.row_cuts_in(scope, id) {
            // A cut is an offset in the layout for one width. The next page or column does not have the floats that this
            // one has beside the row, so a row that can be on it as a whole is not cut here.
            let last = room.last || (self.beside_floats(scope) && cuts.fits_whole(from));
            let room = Room { last, ..room };
            let list: Rc<[Fragment]> = Rc::from(super::rows::row_fragments(&cuts, from, room));
            return Fragments { parts: list.iter().map(|_| None).collect(), list };
        }
        if self.tree.node(id).is_split_row {
            return self.row_fragment(id, from, scope, room);
        }
        let edges = self.edges_in(scope, id).expect("the container is in the flow");
        let top = if from.is_none() { edges.top } else { 0.0 };
        let step = self.line_step(id, edges.width);
        let beside = self.beside_floats(scope);
        let inner = self.tree.content_of(id).expect("the content of a container with columns is a flow");
        let in_turn = scope.root.is_some() || inner.nests || self.tree.node(id).lane.is_some();
        let balances = self.tree.column_fill(id) != umbruch_paginate::ColumnFill::Auto;
        let fresh = if inner.has_rows { room.fresh.to_bits() } else { 0 };
        let key: KnownKey = (container.0, from, (scope.root.map(|root| root.0), scope.inline.to_bits()), (fresh, room.page_breaks), beside);
        let mut found: Vec<(Fragment, Rc<ColumnPlan>)> = vec![];
        // The fragment that fills the page, and fragments that end earlier, which the page can
        // take instead of it: a fragment that has an orphan or a widow, or a break that should be
        // avoided, is not the only one that the container can have.
        let earlier = if room.last { 0 } else { self.tree.earlier_fragments };
        for earlier in 0..=earlier {
            let available = room.available - f64::from(earlier) * step;
            if earlier > 0 && (step <= 0.0 || available - f64::from(top) <= step) {
                break;
            }
            let known = self.known.get(&key).and_then(|known| known.iter().find(|known| known.holds(room.with_available(available))));
            let (fragment, plan) = known.map(|known| (known.fragment, known.plan.clone())).unwrap_or_else(|| {
                let (fragment, plan) = super::columns::fragment_plan(self, id, edges, from, room.with_available(available), beside, in_turn);
                // Balanced columns are the same in every higher room, too, and columns that were filled in turn
                // in every room that they fit in and that is not higher than this one. (With containers in them this
                // is only about so: the height of the balanced ones is found by trying some.)
                let ends = fragment.end.is_none();
                let highest = if ends && balances { f64::INFINITY } else { available };
                // (the last page or column has all that is left, whether it has room for it or not)
                let fits = !room.last && fragment.used <= available;
                if inner.steady && fits && !fragment.breaks_a_rule() && (ends && balances || plan.in_turn) {
                    self.known.entry(key).or_default().push(Known { highest, fragment, plan: plan.clone() });
                }
                (fragment, plan)
            });
            if found.iter().any(|(other, _)| other.end == fragment.end) {
                continue;
            }
            // (where only floats go on, the fragment that fills the page has the most of them)
            if earlier > 0 && fragment.floats_left {
                continue;
            }
            let clean = !fragment.breaks_a_rule();
            found.push((fragment, plan));
            if in_turn && clean {
                break;
            }
        }
        // (in the order of growing content)
        found.sort_by(|(left, _), (right, _)| left.used.total_cmp(&right.used));
        let (list, parts): (Vec<_>, Vec<_>) = found.into_iter().map(|(fragment, plan)| (fragment, Some(Part::Columns(plan)))).unzip();
        Fragments { list: Rc::from(list), parts: Rc::from(parts) }
    }

    fn fragment_key(&self, container: BoxRef, from: Option<ContainerCut>, scope: Scope, room: Room) -> FragmentKey {
        let node = self.tree.node(self.tree.nodes.id_for_box(container));
        let has_rows = node.is_split_row || node.content().is_some_and(|inner| inner.has_rows);
        let fresh = if has_rows { room.fresh.to_bits() } else { 0 };
        let of_scope = (scope.root.map(|root| root.0), scope.inline.to_bits());
        (container.0, from, of_scope, (room.available.to_bits(), fresh, room.last, room.page_breaks), self.beside_floats(scope))
    }

    /// [`Self::fragments_of`], kept for the next time that it is asked about.
    pub(super) fn found(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope, room: Room) -> Fragments {
        let key = self.fragment_key(container, from, scope, room);
        if let Some(found) = self.fragments.get(&key) {
            return found.clone();
        }
        let found = self.fragments_of(container, from, scope, room);
        self.fragments.insert(key, found.clone());
        found
    }

    /// What the page or the column has of a container with columns or of a table row that the kernel has chosen the
    /// `fragment` for. (Nothing for a row that is not cut: the page has all of it.)
    pub(super) fn part_of(&mut self, fragment: &PageFragment) -> Option<Part> {
        let id = self.tree.nodes.id_for_box(fragment.container);
        if self.tree.node(id).is_split_row && fragment.from.is_none() && self.whole_row(id, fragment.scope, Some(fragment.room)).is_some() {
            return None;
        }
        let found = self.fragments.get(&self.fragment_key(fragment.container, fragment.from, fragment.scope, fragment.room))?;
        let index = found.list.iter().position(|way| way.end == fragment.end)?;
        found.parts.get(index).cloned().flatten()
    }

    pub fn new(tree: &'t mut UmbruchTree<'a, 'w>, flow: &'t Flow, icb_height: f32) -> Self {
        TreeService {
            tree,
            flow,
            icb_height,
            galleys: HashMap::default(),
            shapes: HashMap::default(),
            context_heights: HashMap::default(),
            lines: HashMap::default(),
            variants: HashMap::default(),
            subtrees: HashMap::default(),
            subtree_lines: HashMap::default(),
            subtree_variants: HashMap::default(),
            fragments: HashMap::default(),
            known: HashMap::default(),
            columns: HashMap::default(),
            cut_lists: CutLists::default(),
            places: HashMap::default(),
            offsets: 0,
            floats: HashMap::default(),
            footnotes: HashMap::default(),
            node_calls: HashMap::default(),
            note_flows: HashMap::default(),
            note_galleys: HashMap::default(),
            note_cuts: HashMap::default(),
        }
    }

    /// Says what the columns of a container are where they are `inline` wide, before the content is asked about.
    pub(super) fn set_columns(&mut self, root: BoxRef, inline: f32, columns: ColumnsAsked) {
        self.columns.insert((root.0, inline.to_bits()), columns);
    }

    /// Whether what is asked about is less wide than the page or the column that it is on, because of the floats beside
    /// it. (The kernel asks about the box that is beside them, or the columns are the ones of a container that is.)
    pub(super) fn beside_floats(&self, scope: Scope) -> bool {
        let Some(root) = scope.root else { return false };
        match self.columns.get(&(root.0, scope.inline.to_bits())) {
            Some(columns) => columns.beside,
            None => !self.note_flows.contains_key(&root),
        }
    }

    pub fn set_footnotes(&mut self, notes: Vec<(specs::Entity, BoxRef)>) {
        if notes.is_empty() {
            return;
        }
        for &(_, note) in &notes {
            let node = self.tree.nodes.id_for_box(note);
            let flow = super::flow::extract_note(self.tree, node);
            self.note_flows.insert(note, Rc::new(flow));
        }
        let mut notes: HashMap<_, _> = notes.into_iter().collect();
        // (the text of any box: the cells of a table may have no paragraph of the flow)
        let ids: Vec<_> = self.tree.nodes.iter().map(|node| node.entity).collect();
        for entity in ids {
            if notes.is_empty() {
                break;
            }
            let Some(ifc) = self.tree.inline_ctxs.get(entity) else { continue };
            let calls: Vec<_> = ifc
                .elements
                .iter()
                .enumerate()
                .filter_map(|(index, call)| notes.remove(call).map(|body| (index, body)))
                .collect();
            if calls.is_empty() {
                continue;
            }

            // Match source positions rather than line numbers. A break at byte zero of the
            // call is in front of it. A break after the first character is behind it.
            let positions: Vec<_> = ifc
                .view(self.tree.break_points)
                .break_points
                .iter()
                .map(|point| (point.element as usize, point.char_index))
                .collect();
            let anchors = calls
                .into_iter()
                .map(|(index, body)| {
                    let after_call = positions.partition_point(|&position| position <= (index, 0));
                    use crate::style::properties::specified::FootnotePolicy as CssPolicy;
                    let node = self.tree.node(self.tree.nodes.id_for_box(body));
                    let policy = self.tree.computed_values.get(node.entity)
                        .map_or(CssPolicy::Auto, |style| style.page.footnote_policy);
                    let policy = match policy {
                        CssPolicy::Auto => FootnotePolicy::Auto,
                        CssPolicy::Line => FootnotePolicy::Line,
                        CssPolicy::Block => FootnotePolicy::Block,
                    };
                    (after_call, FootnoteCall { note: body, policy })
                })
                .collect();
            self.node_calls.insert(entity.id(), anchors);
        }
        for (par, &id) in self.flow.paragraphs.iter().enumerate() {
            if let Some(anchors) = self.node_calls.get(&self.tree.node(id).entity.id()) {
                self.footnotes.insert(ParId(par as u32), anchors.clone());
            }
        }
    }

    /// The calls of the footnotes in a box and its descendants, in the order of the document.
    fn subtree_calls(&self, id: NodeId, found: &mut Vec<FootnoteCall>) {
        if let Some(calls) = self.node_calls.get(&self.tree.node(id).entity.id()) {
            found.extend(calls.iter().map(|&(_, call)| call));
        }
        for child in self.tree.nodes.children(id) {
            self.subtree_calls(child, found);
        }
    }

    fn subtree_calls_of(&self, leaf: Option<NodeId>, found: &mut Vec<FootnoteCall>) {
        if let Some(id) = leaf {
            self.subtree_calls(id, found);
        }
    }

    /// The calls of the footnotes in the fragment of a grid, which is cut
    /// in the offsets `from` and `to` (the pieces of its items that end in between are on it).
    fn row_footnote_calls(
        &mut self,
        row: NodeId,
        from: Option<ContainerCut>,
        to: Option<ContainerCut>,
        scope: Scope,
    ) -> Vec<FootnoteCall> {
        let Some(cuts) = self.row_cuts_in(scope, row) else {
            return vec![];
        };
        let (start, end) = (from.map_or(0, ContainerCut::offset), to.map_or(cuts.height, ContainerCut::offset));
        let mut found = vec![];
        for cell in &cuts.cells {
            let first = cell.units.partition_point(|&(_, bottom)| bottom <= start);
            let last = cell.units.partition_point(|&(_, bottom)| bottom <= end);
            // (the end of the row has everything that is left)
            let last = if to.is_none() { cell.units.len() } else { last };
            // where the lines of a paragraph that are on the fragment start: after the line before
            let mut before = std::collections::HashMap::<u32, usize>::new();
            for (index, mark) in cell.marks.iter().enumerate() {
                if mark.paragraph != 0 {
                    let previous = before.get(&mark.paragraph).copied().unwrap_or(0);
                    before.insert(mark.paragraph, mark.to_break as usize);
                    if index < first || index >= last {
                        continue;
                    }
                    if let Some(calls) = self.node_calls.get(&(mark.paragraph - 1)) {
                        let to_break = mark.to_break as usize;
                        let last_line = mark.index + 1 == mark.count;
                        found.extend(calls.iter().filter(|&&(after_call, _)| {
                            (after_call > previous || (mark.index == 0 && after_call == 0))
                                && (after_call <= to_break || last_line)
                        }).map(|&(_, call)| call));
                    }
                } else if mark.whole != 0 && index >= first && index < last {
                    self.subtree_calls_of(self.node_of_entity(mark.whole - 1), &mut found);
                }
            }
        }
        found
    }

    /// The box of an entity (its number).
    fn node_of_entity(&self, entity: u32) -> Option<NodeId> {
        self.tree.nodes.iter().find(|node| node.entity.id() == entity).map(|node| super::tree::node_id(node.entity))
    }

    /// The floats of the page that the content of a container calls for, with the containers in it. The
    /// first of its items has the number `first` in the cuts of the container that is asked about.
    fn floats_of_page(&self, container: BoxRef, first: u32, found: &mut Vec<ContainerFloat>) {
        let Some(inner) = self.tree.content_of(self.tree.nodes.id_for_box(container)) else { return };
        let mut own = inner.hoisted.iter().peekable();
        let ends = inner.items.iter().enumerate().filter_map(|(item, entry)| match *entry {
            Item::Container { node, .. } => Some((item, Some(node))),
            _ => None,
        });
        for (item, inside) in ends.chain([(inner.items.len(), None)]) {
            // (the ones in front of the container)
            while let Some(&(node, side, anchor)) = own.next_if(|&&(_, _, anchor)| anchor as usize <= item) {
                let anchor = first + inner.numbering.number(anchor as usize);
                found.push(ContainerFloat { node: self.tree.nodes.box_ref(node), side, anchor });
            }
            if let Some(inside) = inside {
                self.floats_of_page(inside, first + inner.numbering.number(item) + 1, found);
            }
        }
    }

    /// The calls of the footnotes that are in the box of an item of a flow that is one piece (a
    /// row of a table).
    pub(super) fn calls_of_leaf(&self, leaf: Option<NodeId>) -> Vec<FootnoteCall> {
        let mut found = vec![];
        if let (false, Some(id)) = (self.node_calls.is_empty(), leaf) {
            self.subtree_calls(id, &mut found);
        }
        found
    }

    /// The part of a footnote that is on a page. (Nothing in it is split but its text.)
    pub fn note_part(&self, fragment: umbruch_paginate::FootnoteFragment, inline: f32) -> Fragmentainer {
        let flow = &self.note_flows[&fragment.note];
        let end = fragment.part.end.unwrap_or(Position::Item(flow.items.len()));
        Fragmentainer::whole(super::paginate::window(&flow.items, &flow.leaves, None, fragment.start, end, |item| match flow.items[item] {
            Item::Gap { node } => self.note_galleys[&(fragment.note, inline.to_bits())].extents[node.0 as usize] as f32,
            _ => 0.0,
        }))
    }

    fn note_cuts(&mut self, note: BoxRef, start: Position, inline: f32) -> NoteCuts {
        let width = inline.to_bits();
        if let Some(cuts) = self.note_cuts.get(&(note, width, start)) {
            return cuts.clone();
        }
        let flow = self.note_flows[&note].clone();
        let mut service = TreeService::new(self.tree, &flow, self.icb_height);
        let galley = if let Some(galley) = self.note_galleys.get(&(note, width)) {
            service.galleys.insert(width, galley.clone());
            galley.clone()
        } else {
            // Clear previous widths and fragments before measuring this footnote as a whole.
            service.tree.layout_float(flow.root, inline, self.icb_height);
            let galley = service.galley(inline);
            self.note_galleys.insert((note, width), galley.clone());
            galley
        };
        let pages = PageTable::uniform(PageSpec { inline_size: inline, block_size: f32::INFINITY });
        let problem = Problem::new(pages, flow.items.clone()).starting_at(start).with_page_limit(1).as_fragment();
        let mut kernel = Kernel::new(&problem, &mut service);
        let (top, bottom) = galley.root_margin;
        kernel.candidates(&kernel.first_page());
        let cuts: NoteCuts = kernel.listed().iter().map(|&fill| {
            let end = (!kernel.ends_document(&fill)).then(|| kernel.position(fill.end));
            let top = if start == Position::Item(0) { top } else { 0.0 };
            let bottom = if end.is_none() { bottom } else { 0.0 };
            let used = f64::from(fill.used) + f64::from(top) + f64::from(bottom);
            (FootnotePart { end, used }, !fill.breaks_a_rule())
        }).collect();
        self.note_cuts.insert((note, width, start), cuts.clone());
        cuts
    }

    #[cfg_attr(not(test), allow(dead_code))]
    /// The box of an entity, if it can be asked about as a subtree: a box of the flow.
    pub fn box_of(&self, entity: specs::Entity) -> Option<BoxRef> {
        let found = self.tree.nodes.iter().position(|node| node.entity == entity && node.span.is_some());
        found.map(|index| BoxRef(index as u32))
    }

    /// The number of subtrees that were laid out.
    #[allow(dead_code)]
    pub fn subtrees(&self) -> usize {
        self.subtrees.len()
    }

    /// The number of widths that the document was laid out for.
    pub fn galleys(&self) -> usize {
        self.galleys.len()
    }

    /// Runs `ask` with the containers of what is laid out in `scope`.
    pub(super) fn with_containers<R>(&mut self, scope: Scope, ask: impl FnOnce(&Containers) -> R) -> R {
        match scope.root {
            None => ask(&self.galley(scope.inline).containers),
            Some(root) => ask(&self.subtree(root, scope.inline).containers),
        }
    }

    pub(super) fn edges_in(&mut self, scope: Scope, container: NodeId) -> Option<ContainerEdges> {
        self.with_containers(scope, |containers| containers.edges.get(&container).copied())
    }

    /// How high a table row that can be split is as a whole.
    pub(super) fn row_size(&mut self, scope: Scope, row: NodeId) -> RowSize {
        self.with_containers(scope, |containers| containers.rows.get(&row).copied()).expect("the row is in the flow")
    }

    /// Says what the page is that a cell is on, before its content is asked about.
    pub(super) fn ask_lane(&mut self, cell: NodeId, inline: f32, scope: Scope) {
        let page = self.with_containers(scope, |containers| containers.page);
        let asked = ColumnsAsked { count: 1, height: Some(page.1), beside: self.beside_floats(scope), page: Some(page) };
        self.set_columns(self.tree.nodes.box_ref(cell), inline, asked);
    }

    /// The extent of a box or of a gap of the flow that is laid out in `scope`.
    pub(super) fn extent_of(&mut self, scope: Scope, node: NodeRef) -> f64 {
        match scope.root {
            None => self.extent(node, scope.inline),
            Some(root) => self.extent_in(root, node, scope.inline),
        }
    }

    /// Where a grid that is split over pages can be cut.
    pub(super) fn row_cuts_in(&mut self, scope: Scope, row: NodeId) -> Option<Rc<super::rows::RowCuts>> {
        self.with_containers(scope, |containers| containers.cuts.get(&row).cloned())
    }

    /// The flow that is laid out if a box is laid out alone ([`UmbruchTree::layout_scope`]): the one of its content, or
    /// else the one that it is in.
    pub(super) fn scope_below(&self, root: NodeId) -> Option<NodeId> {
        let node = self.tree.node(root);
        if node.content().is_some() { Some(root) } else { node.span.as_ref().and_then(|span| span.scope) }
    }

    /// The box `root` laid out with its content box `inline` wide.
    pub(super) fn subtree(&mut self, root: BoxRef, inline: f32) -> Rc<Subtree> {
        let key = (root.0, inline.to_bits());
        if let Some(subtree) = self.subtrees.get(&key) {
            return subtree.clone();
        }
        let root_id = self.tree.nodes.id_for_box(root);
        let scope = self.scope_below(root_id);
        // (what is kept of the layout of a cell alone is not what it is in the layout of its row: there the containers
        // with columns in it have a height)
        let in_cell = scope.is_some_and(|scope| self.tree.node(scope).lane.is_some());
        let nodes = if self.tree.side_floats || in_cell { self.tree.nodes_below(root_id) } else { vec![] };
        let hidden = self.tree.hide_floats(scope);
        let scope_before = std::mem::replace(&mut self.tree.layout_scope, scope);
        // (the box itself may be a float: with columns, or that is laid out on its own)
        self.tree.show_float(root_id);
        self.tree.reset_floats(&nodes);
        let inline_contexts = self.tree.layout_subtree(root_id, inline, self.icb_height, &self.flow.parents);
        let geometry = Rc::new(self.tree.measure_floats(root_id));
        let tree = &*self.tree;
        let mut tops = vec![f64::NAN; tree.nodes.len()];
        place(tree, root_id, 0.0, true, &mut tops);
        let content_extent = y(tree, &tops, Anchor::ContentBottom(root_id))
            - y(tree, &tops, Anchor::ContentTop(root_id));
        // the items of the box: its own, in the flow of the page or in the one of the content of a
        // container with columns that it is in, or the ones of its content, if it is such a container
        let content = tree.content_of(root_id);
        let around = scope.filter(|_| content.is_none()).and_then(|scope| tree.content_of(scope));
        let items: &[Item] = match (&content, &around) {
            (Some(inner), _) => &inner.items,
            (None, around) => {
                let span = tree.node(root_id).span.as_ref().expect("the root is part of the flow");
                let items = around.as_ref().map_or(&self.flow.items, |inner| &inner.items);
                &items[span.start as usize..span.end as usize]
            }
        };
        let mut extents = HashMap::default();
        let mut lines = HashMap::default();
        for item in items {
            match *item {
                Item::Box { node } | Item::Gap { node } | Item::FloatStart { gap: node, .. } => {
                    let (from, to) = self.flow.extents[node.0 as usize];
                    let extent = y(tree, &tops, to) - y(tree, &tops, from);
                    // (a gap at the edge of the box may be made from boxes around it)
                    if extent.is_finite() {
                        extents.insert(node.0, extent);
                    }
                }
                Item::Paragraph { id, .. } => {
                    let node = self.flow.paragraphs[id.0 as usize];
                    if tops[tree.nodes.slot(node)].is_nan() {
                        continue;
                    }
                    lines.insert(node, paragraph_width(tree, node));
                }
                _ => {}
            }
        }
        // (the header and footer rows that the columns repeat)
        for repeat in content.iter().flat_map(|inner| &inner.repeats) {
            let (from, to) = self.flow.extents[repeat.node.0 as usize];
            extents.insert(repeat.node.0, y(tree, &tops, to) - y(tree, &tops, from));
        }
        // What is small compared to a column is not cut. All columns of a container cut the same way, so it is not
        // the height of one of them that decides, but about the height that they have: if the container is on
        // one page, the content divided by their number.
        let asked = self.columns.get(&key);
        let column = asked.map(|columns| columns.height.unwrap_or(content_extent as f32 / columns.count as f32));
        let height = column.map_or(self.icb_height, |column| column.min(self.icb_height));
        let page = asked.and_then(|columns| columns.page).unwrap_or((inline, height));
        let in_columns = content.as_ref().or(around.as_ref()).is_some_and(|inner| inner.level == BreakLevel::Column);
        let containers = containers_of(self.tree, items, page, in_columns, &inline_contexts);
        let subtree = Rc::new(Subtree {
            content_extent,
            extents,
            lines,
            containers,
            geometry,
            inline_contexts,
        });
        self.tree.layout_scope = scope_before;
        self.tree.set_hidden(&hidden);
        self.tree.reset_floats(&nodes);
        self.subtrees.insert(key, subtree.clone());
        subtree
    }

    /// The number of a shape, for a cache. 0 is the one of the lines that have no floats beside them.
    fn shape_number(&mut self, shape: &[LineShape]) -> u32 {
        if shape.is_empty() {
            return 0;
        }
        let key: Vec<(i32, i32)> = shape.iter().map(|line| (line.offset.to_subpixels(), line.reduction.to_subpixels())).collect();
        let next = self.shapes.len() as u32 + 1;
        *self.shapes.entry(key).or_insert(next)
    }

    /// Runs `break_lines` with the inline context of a paragraph given the shape `shape`, and
    /// puts the shape that the context had back afterwards (the layout of a page sets it again).
    fn with_shape<R>(&mut self, node: NodeId, shape: Vec<LineShape>, break_lines: impl FnOnce(&mut Self) -> R) -> R {
        let entity = self.tree.node(node).entity;
        let before = self.tree.inline_ctxs.get_mut(entity).map(|ifc| std::mem::replace(&mut ifc.shape, shape));
        let result = break_lines(self);
        if let (Some(before), Some(ifc)) = (before, self.tree.inline_ctxs.get_mut(entity)) {
            ifc.shape = before;
        }
        result
    }

    /// The lines of a paragraph for a line width and an indent. A paragraph with `inline-block`
    /// boxes may be given the inline context that its boxes were sized for.
    fn paragraph_lines(
        &mut self,
        node: NodeId,
        from: Option<Cut>,
        to: Option<Cut>,
        (line_width, indent): (f32, f32),
        inline_context: Option<InlineView<'_>>,
    ) -> Rc<[ParLine]> {
        let tree = &mut *self.tree;
        let entity = tree.node(node).entity;
        let ifc = inline_context.or_else(|| tree.inline_ctxs.get(entity).map(|ifc| ifc.view(tree.break_points)));
        let Some(ifc) = ifc else {
            return Rc::from(vec![]);
        };
        // (the cache of the box tree does not know which boxes the context was sized for)
        let mut own_cache = HashMap::default();
        let cache = if inline_context.is_some() { &mut own_cache } else { &mut tree.lines };
        let from = from.map(LineCut::of);
        let (line_width, indent) = (PixelLength(line_width), PixelLength(indent));
        let lines = lines_from(
            cache,
            ifc,
            entity.id(),
            from,
            line_width,
            indent,
            tree.text_runs,
            tree.intrinsic_sizes,
            tree.aligns,
        );
        // (the lines of the part of the paragraph that ends at a cut that the paragraph is not
        // broken at are not kept: they are the lines of one page)
        let until;
        let lines: &[_] = match to {
            None => &lines,
            Some(to) => {
                until = lines_until(
                    &lines,
                    ifc,
                    from,
                    LineCut::of(to),
                    line_width,
                    indent,
                    tree.text_runs,
                    tree.intrinsic_sizes,
                    tree.aligns,
                );
                &until
            }
        };
        let limit = tree
            .computed_values
            .get(entity)
            .map_or(umbruch_paginate::HyphenLimit::None, |style| style.text.hyphenate_limit_last.page_end_limit());
        lines
            .iter()
            .map(|line| ParLine {
                hyphen_limit: hyphen_limit_of(ifc, line, limit),
                extent: line.height.to_px_f64(),
                end: LineCut { at: line.to_break, fitness: line.fitness }.cut(),
                demerits: line.demerits,
                badness: line.badness,
            })
            .collect()
    }

    /// The shape that the floats `room` give the lines of a paragraph from `from`. (Only the lines at the
    /// start of a paragraph have one: the rest of a paragraph is at the top of a page, and the floats in
    /// front of it are on the page before.)
    fn shape_from(&mut self, scope: Scope, node: NodeId, from: Option<Cut>, room: &[PlacedFloat]) -> Vec<LineShape> {
        if from.is_some() { vec![] } else { self.shape_in(scope, node, room) }
    }

    fn lines_of_subtree(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, to: Option<Cut>, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        let subtree = self.subtree(root, inline);
        let node = self.flow.paragraphs[par.0 as usize];
        let shape = self.shape_from(Scope { root: Some(root), inline }, node, from, room);
        let width = *subtree.lines.get(&node).expect("the paragraph is inside the subtree");
        match shaped(&subtree, node, &shape) {
            Some(context) => self.paragraph_lines(node, from, to, width, Some(context.view())),
            None => self.with_shape(node, shape, |service| service.paragraph_lines(node, from, to, width, None)),
        }
    }

    /// The ways to break a paragraph for a line width and an indent ([`variants_from`]).
    fn paragraph_variants(
        &mut self,
        node: NodeId,
        from: Option<Cut>,
        (line_width, indent): (f32, f32),
        extra: u32,
        inline_context: Option<InlineView<'_>>,
    ) -> Vec<Rc<[ParLine]>> {
        let tree = &mut *self.tree;
        let entity = tree.node(node).entity;
        // (a paragraph has at most the ways that its `looseness` allows)
        let extra = extra.min(tree.computed_values.get(entity).map_or(0, |style| style.page.looseness as u32));
        let ifc = inline_context.or_else(|| tree.inline_ctxs.get(entity).map(|ifc| ifc.view(tree.break_points)));
        let Some(ifc) = ifc else {
            return vec![Rc::from(vec![])];
        };
        let limit = tree
            .computed_values
            .get(entity)
            .map_or(umbruch_paginate::HyphenLimit::None, |style| style.text.hyphenate_limit_last.page_end_limit());
        let mut own_cache = HashMap::default();
        let cache = if inline_context.is_some() { &mut own_cache } else { &mut tree.lines };
        variants_from(
            cache,
            ifc,
            entity.id(),
            from.map(LineCut::of),
            PixelLength(line_width),
            PixelLength(indent),
            extra,
            tree.text_runs,
            tree.intrinsic_sizes,
            tree.aligns,
        )
        .iter()
        .map(|lines| {
            lines
                .iter()
                .map(|line| ParLine {
                    hyphen_limit: hyphen_limit_of(ifc, line, limit),
                    extent: line.height.to_px_f64(),
                    end: LineCut { at: line.to_break, fitness: line.fitness }.cut(),
                    demerits: line.demerits,
                    badness: line.badness,
                })
                .collect()
        })
        .collect()
    }

    pub(super) fn galley(&mut self, inline: f32) -> Rc<Galley> {
        let key = inline.to_bits();
        if let Some(galley) = self.galleys.get(&key) {
            return galley.clone();
        }
        let icb_height = self.icb_height;
        let tree = &mut *self.tree;
        tree.clear_window();
        let nodes: Vec<NodeId> = if tree.side_floats { tree.nodes.ids().collect() } else { vec![] };
        let hidden = tree.hide_floats(None);
        let scope_before = tree.layout_scope.take();
        tree.reset_floats(&nodes);
        let root = self.flow.root;
        tree.layout_root(
            root,
            Size {
                width: AvailableSpace::Definite(inline),
                height: AvailableSpace::Definite(self.icb_height),
            },
        );
        let geometry = Rc::new(tree.measure_floats(root));
        let mut tops = vec![0.0f64; tree.nodes.len()];
        place(tree, root, 0.0, true, &mut tops);
        let extents: Vec<f64> = self
            .flow
            .extents
            .iter()
            .take(self.flow.page_extents)
            .map(|&(from, to)| y(tree, &tops, to) - y(tree, &tops, from))
            .collect();
        let lines = self
            .flow
            .paragraphs
            .iter()
            .take(self.flow.page_paragraphs)
            .filter_map(|&node| Some((node, tree.node(node).measured?)))
            .collect();
        // (what is small on the lowest page of this width is small on all of them)
        let lowest = tree.lowest_pages.iter().find(|page| page.inline_size == inline).map_or(icb_height, |page| page.block_size);
        let containers = containers_of(tree, &self.flow.items, (inline, lowest), false, &HashMap::default());
        let margin = tree.node(root).layout.margin;
        let galley = Rc::new(Galley { root_margin: (margin.top, margin.bottom), extents, lines, geometry, containers });
        tree.layout_scope = scope_before;
        tree.set_hidden(&hidden);
        tree.reset_floats(&nodes);
        self.galleys.insert(key, galley.clone());
        galley
    }
}

/// The width and the indent that the lines of a paragraph were broken for in the layout that the
/// tree has: the ones that the measure function was given, or else the width of its content box.
pub(super) fn paragraph_width(tree: &UmbruchTree, node: NodeId) -> (f32, f32) {
    tree.node(node).measured.unwrap_or_else(|| {
        let layout = &tree.node(node).layout;
        let edges = layout.border.horizontal_axis_sum() + layout.padding.horizontal_axis_sum();
        ((layout.size.width - edges).max(0.0), 0.0)
    })
}

/// The top of every box of the flow in the document, as the galley is laid out.
fn place(tree: &UmbruchTree, id: NodeId, parent: f64, is_root: bool, tops: &mut Vec<f64>) {
    let node = tree.node(id);
    // (the content area of the page starts above the margin of the root, which is an extent of its
    // own, see `extract_flow`)
    let top = if is_root { 0.0 } else { parent + f64::from(node.layout.location.y) };
    tops[tree.nodes.slot(id)] = top;
    // the boxes in a container with columns are in its own flow, if it is the root
    let content = if is_root { node.content_span() } else { None };
    if let Some(span) = content.or(node.span.as_ref()) {
        for &kid in &span.kids {
            place(tree, kid, top, false, tops);
        }
    }
}

/// The containers among the items that are split over pages, or over columns (`in_columns`): their edges, how high the
/// table rows are, and where the grids can be cut on pages of this size. The paragraphs with `inline-block` boxes have the `contexts` that they
/// were laid out with. (The layout of the boxes is the one of this width: the next one replaces it.)
fn containers_of(
    tree: &mut UmbruchTree,
    items: &[Item],
    page: (f32, f32),
    in_columns: bool,
    contexts: &HashMap<NodeId, crate::layout::inline::ParagraphCopy>,
) -> Containers {
    let mut containers = Containers { page, ..Containers::default() };
    let edges_of = |tree: &UmbruchTree, id: NodeId| {
        let layout = &tree.node(id).layout;
        let (border, padding) = (layout.border, layout.padding);
        ContainerEdges {
            width: (layout.size.width - border.horizontal_axis_sum() - padding.horizontal_axis_sum()).max(0.0),
            top: border.top + padding.top,
            bottom: border.bottom + padding.bottom,
            content: 0.0,
        }
    };
    for item in items {
        let Item::Container { node, .. } = *item else { continue };
        let id = tree.nodes.id_for_box(node);
        containers.edges.insert(id, edges_of(tree, id));
        if !tree.node(id).is_split_row {
            if tree.node(id).columns.is_none() {
                containers.cuts.insert(id, Rc::new(tree.row_cuts(id, page, in_columns, contexts)));
            }
            continue;
        }
        containers.rows.insert(id, RowSize::new(tree.node(id).layout.size.height, page, tree.has_forced_break(id)));
        for cell in tree.lanes_of(id).collect::<Vec<_>>() {
            let mut edges = edges_of(tree, cell);
            if tree.node(cell).content().is_none() {
                edges.content = (tree.natural_cell_height(cell) - edges.top - edges.bottom).max(0.0);
            }
            containers.edges.insert(cell, edges);
        }
    }
    containers
}

/// Whether the margins at the top and at the bottom of a box collapse with each other: there is nothing
/// in it. (The floats beside the text are not in the layout that this is asked about.)
fn collapses_through(tree: &UmbruchTree, id: NodeId) -> bool {
    let node = tree.node(id);
    let edges = node.layout.border.vertical_axis_sum() + node.layout.padding.vertical_axis_sum();
    node.layout.size.height == 0.0
        && edges == 0.0
        && matches!(node.content, super::tree::Content::Blocks | super::tree::Content::Inline)
        && node.columns.is_none()
        && !super::flow::starts_context(tree, id)
        && in_flow_children(tree, id).all(|child| collapses_through(tree, child))
}

/// The children of a box without the floats beside the text.
fn in_flow_children<'t>(tree: &'t UmbruchTree, id: NodeId) -> impl Iterator<Item = NodeId> + 't {
    tree.nodes.children(id).filter(|&child| {
        let style = &tree.node(child).style;
        !super::tree::node_is_out_of_flow(tree, child) && !style.float.is_floated() && style.display != taffy::Display::None
    })
}

/// Adds a margin to the ones that it collapses with: the largest and the most negative.
fn collapse(margins: &mut (f32, f32), margin: f32) {
    *margins = (margins.0.max(margin), margins.1.min(margin));
}

/// The margins of a box that they collapse through.
fn margins_through(tree: &UmbruchTree, id: NodeId, margins: &mut (f32, f32)) {
    let layout = &tree.node(id).layout;
    collapse(margins, layout.margin.top);
    collapse(margins, layout.margin.bottom);
    for child in in_flow_children(tree, id) {
        margins_through(tree, child, margins);
    }
}

/// The margin at the bottom of a box, with the ones that collapse with it inside.
fn margins_behind(tree: &UmbruchTree, id: NodeId, margins: &mut (f32, f32)) {
    let node = tree.node(id);
    collapse(margins, node.layout.margin.bottom);
    let open = node.layout.border.bottom == 0.0
        && node.layout.padding.bottom == 0.0
        && node.style.size.height.is_auto()
        && !super::flow::starts_context(tree, id);
    let Some(span) = node.span.as_ref().filter(|span| span.split && open) else { return };
    for &kid in span.kids.iter().rev().filter(|&&kid| !tree.is_flow_float(kid)) {
        if !collapses_through(tree, kid) {
            return margins_behind(tree, kid, margins);
        }
        margins_through(tree, kid, margins);
    }
}

/// The distance of a place from the top of the layout.
fn y(tree: &UmbruchTree, tops: &[f64], anchor: Anchor) -> f64 {
    let top = |id: NodeId| tops[tree.nodes.slot(id)];
    let height = |id: NodeId| f64::from(tree.node(id).layout.size.height);
    let rows_box = |id: NodeId| tree.node(id).table.as_ref().map(|table| table.rows_box).unwrap_or_default();
    let is_table = |id: NodeId| tree.node(id).content == super::tree::Content::Table;
    match anchor {
        Anchor::Top(id) => top(id),
        Anchor::Bottom(id) => top(id) + height(id),
        Anchor::MarginTop(id) => top(id) - f64::from(tree.node(id).layout.margin.top),
        Anchor::MarginBottom(id) => top(id) + height(id) + f64::from(tree.node(id).layout.margin.bottom),
        Anchor::Behind { before, parent } => {
            // the margins that collapse with each other in front of the float, and through how many
            // boxes they do
            let mut margins = (0.0f32, 0.0f32);
            let mut siblings: Vec<NodeId> = vec![];
            if before.is_some() {
                siblings.extend(in_flow_children(tree, parent).take_while(|&child| Some(child) != before).chain(before));
            }
            for id in siblings.into_iter().rev() {
                if !collapses_through(tree, id) {
                    margins_behind(tree, id, &mut margins);
                    return top(id) + height(id) + f64::from(margins.0 + margins.1);
                }
                margins_through(tree, id, &mut margins);
            }
            let layout = &tree.node(parent).layout;
            // (margins that collapse with the one of the parent are above it)
            let open = layout.border.top == 0.0 && layout.padding.top == 0.0 && !super::flow::starts_context(tree, parent);
            y(tree, tops, Anchor::ContentTop(parent)) + if open { 0.0 } else { f64::from(margins.0 + margins.1) }
        }
        Anchor::RowsTop(id) => top(id) + f64::from(rows_box(id).top),
        Anchor::RowsBottom(id) => top(id) + f64::from(rows_box(id).bottom),
        Anchor::ContentTop(id) if is_table(id) => {
            tree.row_kids(id).next().map_or_else(|| y(tree, tops, Anchor::RowsTop(id)), top)
        }
        Anchor::ContentBottom(id) if is_table(id) => {
            let last = tree.row_kids(id).next_back();
            last.map_or_else(|| y(tree, tops, Anchor::RowsBottom(id)), |last| top(last) + height(last))
        }
        Anchor::ContentTop(id) => {
            let layout = &tree.node(id).layout;
            top(id) + f64::from(layout.border.top + layout.padding.top)
        }
        Anchor::ContentBottom(id) => {
            let layout = &tree.node(id).layout;
            top(id) + height(id) - f64::from(layout.border.bottom + layout.padding.bottom)
        }
    }
}

thread_local! {
    /// The storage of the pagination kernels of the thread: a kernel borrows one while it works
    /// and gives it back, so that the next one does not allocate its own. (A kernel for columns
    /// works while the one for pages does, so there can be more than one.)
    static WORKSPACES: std::cell::RefCell<Vec<umbruch_paginate::Workspace>> = const { std::cell::RefCell::new(Vec::new()) };
}

pub(super) fn take_workspace() -> umbruch_paginate::Workspace {
    WORKSPACES.with_borrow_mut(Vec::pop).unwrap_or_default()
}

pub(super) fn return_workspace(workspace: umbruch_paginate::Workspace) {
    WORKSPACES.with_borrow_mut(|workspaces| workspaces.push(workspace));
}

impl LayoutService for TreeService<'_, '_, '_> {
    fn take_workspace(&mut self) -> umbruch_paginate::Workspace {
        take_workspace()
    }

    fn return_workspace(&mut self, workspace: umbruch_paginate::Workspace) {
        return_workspace(workspace);
    }

    fn extent(&mut self, node: NodeRef, page_inline: f32) -> f64 {
        self.galley(page_inline).extents[node.0 as usize]
    }

    fn lines(&mut self, par: ParId, from: Option<Cut>, page_inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        let galley = self.galley(page_inline);
        let node = self.flow.paragraphs[par.0 as usize];
        let shape = self.shape_from(Scope { root: None, inline: page_inline }, node, from, room);
        let key = (par.0, from.map(|cut| cut.0), page_inline.to_bits(), self.shape_number(&shape));
        if let Some(lines) = self.lines.get(&key) {
            return lines.clone();
        }
        let width = galley.lines.get(&node).copied().unwrap_or_else(|| paragraph_width(self.tree, node));
        let lines = self.with_shape(node, shape, |service| service.paragraph_lines(node, from, None, width, None));
        self.lines.insert(key, lines.clone());
        lines
    }

    fn variants(
        &mut self,
        par: ParId,
        from: Option<Cut>,
        page_inline: f32,
        room: &[PlacedFloat],
        extra: u32,
    ) -> Vec<Rc<[ParLine]>> {
        let galley = self.galley(page_inline);
        let node = self.flow.paragraphs[par.0 as usize];
        let shape = self.shape_from(Scope { root: None, inline: page_inline }, node, from, room);
        let key = (par.0, from.map(|cut| cut.0), page_inline.to_bits(), self.shape_number(&shape), extra);
        if let Some(variants) = self.variants.get(&key) {
            return variants.clone();
        }
        let width = galley.lines.get(&node).copied().unwrap_or_else(|| paragraph_width(self.tree, node));
        let variants = self.with_shape(node, shape, |service| service.paragraph_variants(node, from, width, extra, None));
        self.variants.insert(key, variants.clone());
        variants
    }

    /// (a paragraph has the ways that its `looseness` allows: [`paragraph_variants`](Self::paragraph_variants))
    fn has_variants(&mut self, par: ParId) -> bool {
        let entity = self.tree.node(self.flow.paragraphs[par.0 as usize]).entity;
        self.tree.computed_values.get(entity).is_some_and(|style| style.page.looseness != 0)
    }

    fn variants_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat], extra: u32) -> Vec<Rc<[ParLine]>> {
        let subtree = self.subtree(root, inline);
        let node = self.flow.paragraphs[par.0 as usize];
        let shape = self.shape_from(Scope { root: Some(root), inline }, node, from, room);
        let key = (root.0, par.0, from.map(|cut| cut.0), inline.to_bits(), self.shape_number(&shape), extra);
        if let Some(variants) = self.subtree_variants.get(&key) {
            return variants.clone();
        }
        let width = *subtree.lines.get(&node).expect("the paragraph is inside the subtree");
        let variants = match shaped(&subtree, node, &shape) {
            Some(context) => self.paragraph_variants(node, from, width, extra, Some(context.view())),
            None => self.with_shape(node, shape, |service| service.paragraph_variants(node, from, width, extra, None)),
        };
        self.subtree_variants.insert(key, variants.clone());
        variants
    }

    fn lines_to(&mut self, par: ParId, from: Option<Cut>, to: Cut, page_inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        let galley = self.galley(page_inline);
        let node = self.flow.paragraphs[par.0 as usize];
        let shape = self.shape_from(Scope { root: None, inline: page_inline }, node, from, room);
        let width = galley.lines.get(&node).copied().unwrap_or_else(|| paragraph_width(self.tree, node));
        self.with_shape(node, shape, |service| service.paragraph_lines(node, from, Some(to), width, None))
    }

    fn lines_to_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, to: Cut, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        self.lines_of_subtree(root, par, from, Some(to), inline, room)
    }

    fn place_float(&mut self, scope: Scope, float: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedFloat {
        self.place_float_on(scope, float, placed, at)
    }

    fn place_box(&mut self, scope: Scope, node: BoxRef, placed: &[PlacedFloat], at: f64) -> PlacedBox {
        self.place_box_on(scope, node, placed, at)
    }

    fn floats_in(&mut self, scope: Scope, node: BoxRef) -> Vec<PlacedFloat> {
        self.floats_in_box(scope, node)
    }

    fn fragment(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope, room: Room) -> Rc<[Fragment]> {
        let id = self.tree.nodes.id_for_box(container);
        if self.tree.node(id).is_split_row && from.is_none() {
            if let Some(whole) = self.whole_row(id, scope, Some(room)) {
                return Rc::from([whole]);
            }
        }
        self.found(container, from, scope, room).list
    }

    fn kept_whole(&mut self, container: BoxRef, scope: Scope) -> Option<f64> {
        let id = self.tree.nodes.id_for_box(container);
        if !self.tree.node(id).is_split_row {
            return None;
        }
        self.whole_row(id, scope, None).map(|whole| whole.used)
    }

    fn footnote_calls(&self, par: ParId, from: Option<Cut>, to: Option<Cut>) -> Vec<FootnoteCall> {
        let Some(calls) = self.footnotes.get(&par) else { return vec![] };
        // (a call is on the line that reaches its first character: behind `from`, and up to `to`)
        let behind = |cut: Option<Cut>, otherwise: usize| {
            cut.map_or(otherwise, |cut| calls.partition_point(|&(after_call, _)| after_call <= LineCut::of(cut).at))
        };
        let (first, last) = (behind(from, 0), behind(to, calls.len()));
        calls[first..last.max(first)].iter().map(|&(_, call)| call).collect()
    }

    fn box_footnote_calls(&self, item: usize) -> Vec<FootnoteCall> {
        self.calls_of_leaf(self.flow.leaves.get(item).copied().flatten())
    }

    fn container_footnote_calls(
        &mut self,
        container: BoxRef,
        from: Option<ContainerCut>,
        to: Option<ContainerCut>,
        scope: Scope,
    ) -> Vec<FootnoteCall> {
        if self.node_calls.is_empty() {
            return vec![];
        }
        let id = self.tree.nodes.id_for_box(container);
        let Some(inner) = self.tree.content_of(id) else {
            let is_table_row = self.tree.node(id).is_split_row;
            return if is_table_row { self.lane_calls(id, from, to, scope) } else { self.row_footnote_calls(id, from, to, scope) };
        };
        let mut found = vec![];
        // only the items that the fragment has a part of: (a call is on the fragment that has the
        // line that it is on, as in a paragraph of the page)
        let start = from.map_or(Position::Item(0), |cut| inner.numbering.position(cut));
        let end = to.map_or(Position::Item(inner.items.len()), |cut| inner.numbering.position(cut));
        let last = match end {
            Position::Item(item) => item,
            Position::InParagraph { item, .. } | Position::InContainer { item, .. } => item + 1,
        };
        for (item, entry) in inner.items.iter().enumerate().take(last).skip(start.item()) {
            // (the cuts of the item, if the fragment starts or ends in it)
            let cut_in_paragraph = |position: Position| match position {
                Position::InParagraph { item: cut_item, cut } if cut_item == item => Some(cut),
                _ => None,
            };
            let cut_in_container = |position: Position| match position {
                Position::InContainer { item: cut_item, cut } if cut_item == item => Some(cut),
                _ => None,
            };
            match *entry {
                Item::Paragraph { id: par, .. } => {
                    found.extend(self.footnote_calls(par, cut_in_paragraph(start), cut_in_paragraph(end)));
                }
                // (a box that is one piece: its calls are with it)
                Item::Box { .. } => self.subtree_calls_of(inner.leaves[item], &mut found),
                Item::Container { node, .. } => {
                    let edges = self.edges_in(scope, id).expect("the container is in the flow");
                    let (_, inline, _) = self.tree.column_geometry(id, edges.width);
                    let scope = Scope { root: Some(container), inline };
                    found.extend(self.container_footnote_calls(node, cut_in_container(start), cut_in_container(end), scope));
                }
                _ => {}
            }
        }
        found
    }

    fn container_calls_footnotes(&mut self, container: BoxRef, from: Option<ContainerCut>, scope: Scope) -> bool {
        if self.node_calls.is_empty() {
            return false;
        }
        let id = self.tree.nodes.id_for_box(container);
        let items = self.tree.content_of(id).map_or(0, |inner| inner.numbering.len());
        // the calls of a few items at a time: the first ones are enough, if there are any
        let mut start = from;
        let mut end = from.map_or(0, |cut| cut.item);
        while end + ITEMS_AT_A_TIME < items {
            end += ITEMS_AT_A_TIME;
            let cut = ContainerCut::at_item(end as usize);
            if !self.container_footnote_calls(container, start, Some(cut), scope).is_empty() {
                return true;
            }
            start = Some(cut);
        }
        !self.container_footnote_calls(container, start, None, scope).is_empty()
    }

    fn footnote_part(&mut self, note: BoxRef, start: Position, inline: f32, available: f64, force: bool) -> Option<FootnotePart> {
        let cuts = self.note_cuts(note, start, inline);
        cuts.iter().rev()
            .find(|(part, legal)| *legal && part.used <= available + 0.001)
            .or_else(|| {
                force.then(|| cuts.iter().rev().find(|(part, _)| part.used <= available + 0.001)
                    .or_else(|| cuts.first())).flatten()
            })
            .map(|(part, _)| *part)
    }

    fn container_floats(&mut self, container: BoxRef) -> Rc<[ContainerFloat]> {
        let mut found = vec![];
        self.floats_of_page(container, 0, &mut found);
        found.into()
    }

    fn float_extent(&mut self, float: BoxRef, page_inline: f32) -> f64 {
        let key = (float.0, page_inline.to_bits());
        if let Some(&extent) = self.floats.get(&key) {
            return extent;
        }
        let id = self.tree.nodes.id_for_box(float);
        let extent = f64::from(self.tree.layout_float(id, page_inline, self.icb_height).outer_height());
        self.floats.insert(key, extent);
        extent
    }

    fn content_extent(&mut self, root: BoxRef, inline: f32) -> f64 {
        self.subtree(root, inline).content_extent
    }

    fn extent_in(&mut self, root: BoxRef, node: NodeRef, inline: f32) -> f64 {
        let subtree = self.subtree(root, inline);
        *subtree.extents.get(&node.0).expect("the box or the gap is inside the subtree")
    }

    fn lines_in(&mut self, root: BoxRef, par: ParId, from: Option<Cut>, inline: f32, room: &[PlacedFloat]) -> Rc<[ParLine]> {
        let node = self.flow.paragraphs[par.0 as usize];
        let shape = self.shape_from(Scope { root: Some(root), inline }, node, from, room);
        let key = (root.0, par.0, from.map(|cut| cut.0), inline.to_bits(), self.shape_number(&shape));
        if let Some(lines) = self.subtree_lines.get(&key) {
            return lines.clone();
        }
        let lines = self.lines_of_subtree(root, par, from, None, inline, room);
        self.subtree_lines.insert(key, lines.clone());
        lines
    }
}

/// The inline context of a paragraph whose boxes were sized for the width of a subtree, with a shape.
fn shaped(subtree: &Subtree, node: NodeId, shape: &[LineShape]) -> Option<crate::layout::inline::ParagraphCopy> {
    let mut context = subtree.inline_contexts.get(&node)?.clone();
    context.context.shape = shape.to_vec();
    Some(context)
}

/// Where the line should not be the last of a page or a column: `limit` (what
/// `hyphenate-limit-last` of the paragraph says) if the line ends in a hyphen.
fn hyphen_limit_of(
    ifc: InlineView<'_>,
    line: &crate::layout::inline::MeasuredLine,
    limit: umbruch_paginate::HyphenLimit,
) -> umbruch_paginate::HyphenLimit {
    if limit != umbruch_paginate::HyphenLimit::None && ifc.break_points[line.to_break].hyphen() {
        limit
    } else {
        umbruch_paginate::HyphenLimit::None
    }
}
